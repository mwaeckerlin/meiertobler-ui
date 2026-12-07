//! The system page queues an export, polls its progress, then downloads the completed file.

use super::{CHANNEL_CHUNKS, Selection, Started, browser_preferences, post_headers, post_token, read_form, run};
use crate::app::{AppState, ErrorBody, session, session_activity};
use crate::error::ApiError;
use crate::session::{Active, random_token};
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::{FutureExt, stream};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, mpsc, oneshot};
use tokio::time::Instant;

const RETENTION: Duration = Duration::from_secs(3600);
const TRANSFER_CHUNK: usize = 64 * 1024;

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Stage { Idle, Waiting, Running, Ready, Downloading, Downloaded, Failed }

#[derive(Clone, Serialize)]
struct Progress {
    state: Stage,
    phase: &'static str,
    id: Option<String>,
    completed: u64,
    total: Option<u64>,
    bytes: u64,
    file: Option<String>,
    error: Option<ErrorBody>,
    refused: Vec<&'static str>,
    areas: Vec<&'static str>,
    csv: bool,
}

impl Progress {
    fn idle() -> Self {
        Self { state: Stage::Idle, phase: "waiting", id: None, completed: 0, total: None, bytes: 0, file: None, error: None, refused: Vec::new(), areas: Vec::new(), csv: false }
    }
}

struct Record {
    progress: Progress,
    content: Option<Arc<AsyncMutex<File>>>,
    expires: Option<Instant>,
}

pub(super) struct Job(Mutex<Record>);

impl Job {
    fn new(selection: Selection, refused: Vec<&'static str>) -> Self {
        let progress = Progress { state: Stage::Waiting, id: Some(random_token()), areas: selection.codes(), csv: selection.csv, refused, ..Progress::idle() };
        Self(Mutex::new(Record { progress, content: None, expires: None }))
    }

    fn snapshot(&self) -> Progress { self.0.lock().expect("export progress").progress.clone() }

    pub(super) fn phase(&self, name: &'static str, total: Option<u64>) {
        let mut record = self.0.lock().expect("export progress");
        record.progress.state = Stage::Running;
        record.progress.phase = name;
        record.progress.completed = 0;
        record.progress.total = total;
    }

    pub(super) fn advance(&self, amount: u64) {
        self.0.lock().expect("export progress").progress.completed += amount;
    }
}

#[derive(Default)]
pub(crate) struct Jobs(Mutex<HashMap<String, Arc<Job>>>);

impl Jobs {
    fn get(&self, session_id: &str) -> Option<Arc<Job>> {
        self.0.lock().expect("export jobs").get(session_id).cloned()
    }

    /// A double click or a second tab sees the same pending job. The session cookie stays private.
    fn register(&self, session_id: &str, selection: Selection, previous: Option<&str>, database: bool) -> Result<(Arc<Job>, bool), ApiError> {
        let mut jobs = self.0.lock().expect("export jobs");
        if let Some(job) = jobs.get(session_id) {
            let progress = job.snapshot();
            if progress.id.as_deref() != previous || matches!(progress.state, Stage::Waiting | Stage::Running | Stage::Downloading) {
                return Ok((job.clone(), false));
            }
        }
        let refused = if database { Vec::new() } else { selection.without_database()?.1 };
        let job = Arc::new(Job::new(selection, refused));
        jobs.insert(session_id.to_owned(), job.clone());
        Ok((job, true))
    }
}

pub async fn status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Result<Response, ApiError> {
    let mut progress = Progress::idle();
    session_activity(&state, &headers, |session_id| {
        if let Some(job) = state.export_jobs.get(session_id) { progress = job.snapshot(); }
        matches!(progress.state, Stage::Waiting | Stage::Running | Stage::Downloading)
    })?;
    Ok(Json(progress).into_response())
}

#[derive(Serialize)]
struct Accepted {
    #[serde(flatten)]
    progress: Progress,
    created: bool,
}

pub async fn start(State(state): State<Arc<AppState>>, request: Request) -> Result<Response, ApiError> {
    let active = post_headers(&state, request.headers())?;
    let (_, form) = read_form(&state, request).await?;
    post_token(&active, &form)?;
    let selection = form.selection()?;
    let browser = browser_preferences(form.prefs.as_deref())?;
    let (job, is_new) = state.export_jobs.register(&active.id, selection, form.previous.as_deref(), state.store.is_some())?;
    let accepted = job.snapshot();
    if is_new {
        tokio::spawn(work(state, active, selection, browser, job));
    }
    Ok((StatusCode::ACCEPTED, Json(Accepted { progress: accepted, created: is_new })).into_response())
}

fn file_error(error: io::Error) -> ApiError {
    tracing::error!(%error, "export file I/O failed");
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "export_file", "cannot read or write the export file", json!({"detail":error.to_string()}))
}

/// The read-only container has its writable data volume. On hosts without one, use the system
/// temporary directory. Unlink the private file immediately so closing its last handle removes it.
async fn temporary(directory: &std::path::Path) -> io::Result<File> {
    let path = directory.join(format!("meiertobler-export-{}", random_token()));
    let mut options = File::options();
    options.create_new(true).read(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    let file = options.open(&path).await?;
    tokio::fs::remove_file(&path).await?;
    Ok(file)
}

async fn generate(state: Arc<AppState>, active: Active, selection: Selection, browser: Value, job: Arc<Job>) -> Result<(File, String), ApiError> {
    let permit = state.export_slots.clone().acquire_owned().await.map_err(|_| ApiError::internal("the export queue was closed"))?;
    state.sessions.touch(&active.id).map_err(|_| ApiError::no_session())?;
    job.phase(if selection.current { "device" } else { "database" }, None);
    let mut file = match temporary(&state.settings.data_dir).await {
        Ok(file) => file,
        Err(_) => temporary(&std::env::temp_dir()).await.map_err(file_error)?,
    };
    let (chunks, mut body) = mpsc::channel(CHANNEL_CHUNKS);
    let (initialized, ready) = oneshot::channel();
    let producer = run(state, active, selection, permit, chunks, initialized, browser, Some(job.clone()));
    let collect = async move {
        let Started { file: name, .. } = ready.await.map_err(|_| ApiError::internal("the export ended before it started"))??;
        while let Some(chunk) = body.recv().await {
            let bytes = chunk.map_err(|e| super::ExportError::new(e.to_string()).api())?;
            file.write_all(&bytes).await.map_err(file_error)?;
            job.0.lock().expect("export progress").progress.bytes += bytes.len() as u64;
        }
        file.flush().await.map_err(file_error)?;
        Ok((file, name))
    };
    let ((), result) = tokio::join!(producer, collect);
    result
}

async fn work(state: Arc<AppState>, active: Active, selection: Selection, browser: Value, job: Arc<Job>) {
    let session_id = active.id.clone();
    let result = AssertUnwindSafe(generate(state.clone(), active, selection, browser, job.clone())).catch_unwind().await
        .unwrap_or_else(|_| Err(ApiError::internal("the export task stopped unexpectedly")));
    {
        let mut record = job.0.lock().expect("export progress");
        match result {
            Ok((file, name)) => {
                record.content = Some(Arc::new(AsyncMutex::new(file)));
                record.progress.file = Some(name);
                record.progress.state = Stage::Ready;
                record.progress.phase = "complete";
            }
            Err(error) => {
                record.progress.state = Stage::Failed;
                record.progress.error = Some(ErrorBody::from(error));
            }
        }
        record.expires = Some(Instant::now() + RETENTION);
    }
    let weak_state = Arc::downgrade(&state);
    drop(state);
    let weak_job = Arc::downgrade(&job);
    drop(job);
    let mut wait = RETENTION;
    loop {
        tokio::time::sleep(wait).await;
        let (Some(state), Some(job)) = (weak_state.upgrade(), weak_job.upgrade()) else { return };
        let mut jobs = state.export_jobs.0.lock().expect("export jobs");
        if !jobs.get(&session_id).is_some_and(|current| Arc::ptr_eq(current, &job)) { return; }
        let deadline = job.0.lock().expect("export progress").expires;
        wait = deadline.map_or(RETENTION, |end| end.saturating_duration_since(Instant::now()));
        if wait.is_zero() {
            jobs.remove(&session_id);
            return;
        }
    }
}

struct Transfer {
    file: OwnedMutexGuard<File>,
    job: Arc<Job>,
    size: u64,
    sent: u64,
}

impl Drop for Transfer {
    fn drop(&mut self) {
        let mut record = self.job.0.lock().expect("export progress");
        let complete = self.sent == self.size;
        record.progress.state = if complete { Stage::Downloaded } else { Stage::Ready };
        record.progress.phase = if complete { "complete" } else { "interrupted" };
        record.expires = Some(Instant::now() + RETENTION);
    }
}

pub async fn file(State(state): State<Arc<AppState>>, headers: HeaderMap, Path(id): Path<String>, method: axum::http::Method) -> Result<Response, ApiError> {
    let active = session(&state, &headers)?;
    let missing = || ApiError::new(StatusCode::NOT_FOUND, "bad_request", "this export is unavailable", json!({}));
    let (mut transfer, name) = {
        let jobs = state.export_jobs.0.lock().expect("export jobs");
        let job = jobs.get(&active.id).ok_or_else(missing)?;
        let mut record = job.0.lock().expect("export progress");
        if record.progress.id.as_deref() != Some(id.as_str()) { return Err(missing()); }
        if method == axum::http::Method::HEAD {
            let name = record.progress.file.as_deref().ok_or_else(missing)?;
            return Ok((attachment_headers(name, record.progress.bytes), Body::empty()).into_response());
        }
        if !matches!(record.progress.state, Stage::Ready | Stage::Downloaded) { return Err(super::busy()); }
        let content = record.content.clone().ok_or_else(missing)?;
        let file = content.try_lock_owned().map_err(|_| super::busy())?;
        let name = record.progress.file.clone().ok_or_else(missing)?;
        let size = record.progress.bytes;
        record.progress.state = Stage::Downloading;
        record.progress.phase = "transfer";
        record.progress.completed = 0;
        record.progress.total = Some(size);
        record.expires = None;
        (Transfer { file, job: job.clone(), size, sent: 0 }, name)
    };
    transfer.file.rewind().await.map_err(file_error)?;
    let size = transfer.size;
    let chunks = stream::try_unfold(transfer, |mut transfer| async move {
        if transfer.sent == transfer.size { return Ok::<_, io::Error>(None); }
        let mut buffer = vec![0; (transfer.size - transfer.sent).min(TRANSFER_CHUNK as u64) as usize];
        let read = transfer.file.read(&mut buffer).await?;
        if read == 0 { return Err(io::Error::from(io::ErrorKind::UnexpectedEof)); }
        buffer.truncate(read);
        transfer.sent += read as u64;
        transfer.job.0.lock().expect("export progress").progress.completed = transfer.sent;
        Ok(Some((Bytes::from(buffer), transfer)))
    });
    Ok((attachment_headers(&name, size), Body::from_stream(chunks)).into_response())
}

fn attachment_headers(name: &str, size: u64) -> [(header::HeaderName, String); 3] {
    let mime = if name.ends_with(".zip") { "application/zip" } else { "application/json" };
    [(header::CONTENT_TYPE, mime.to_owned()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")), (header::CONTENT_LENGTH, size.to_string())]
}
