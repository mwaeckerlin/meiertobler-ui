//! The history store and the recorder against a real database server. TEST_DATABASE_URL names
//! a database of its own for this run; the tests empty it. Run with --test-threads=1.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use catalogue::graphs::{Series, Timing, Timings, recorded_series};
use catalogue::{Catalogue, Unit};
use http_body_util::BodyExt;
use meiertobler_ui::app::{AppState, discover_units, router};
use meiertobler_ui::device::{Credentials, Device};
use meiertobler_ui::recorder::{
    Actor, BUCKET, ChangeFilter, ChangeKey, EXTERNAL_ACTOR, LocalSave, Origin, Resolution, SERVICE_UNIT, SETTINGS_UNIT, Scope, SettingItem, SignIn, Store,
    WriteOutcome, read_settings, sample, settings_units, unix_now,
};
use meiertobler_ui::settings::Settings;
use meiertobler_ui::trust::DeviceTrust;
use serde_json::{Value, json};
use smartguard_fake::{FakeConfig, Fault, FaultKind, start_local};
use sqlx::{AssertSqlSafe, Row};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const DAY: i64 = 86400;

/// A reading a minute, every one stored: the tests that insert every reading themselves.
const EVERY_ROUND: Timing = Timing { interval: 60, keepalive: 60 };

/// A reading a minute, stored on change and at least every 15 minutes, as by default.
const TIMING: Timing = Timing { interval: 60, keepalive: 900 };

fn url() -> String {
    std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL names the test database")
}

fn days(n: i64) -> Duration {
    Duration::from_secs((n * DAY) as u64)
}

#[tokio::test]
async fn raw_samples_aggregation_and_retention() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let start = 100 * DAY;
    for i in 0..30 {
        store.insert(start + i * 60, &[("s".into(), Some(i as f64)), ("gap".into(), None)]).await.unwrap();
    }
    let now = start + 40 * 60;
    let raw = store.history(&["s".into(), "gap".into()], start, now, now, Some(days(30)), 1000, &EVERY_ROUND).await.unwrap();
    assert_eq!(raw.resolution, Resolution::Raw);
    assert_eq!(raw.series["s"].len(), 30);
    assert_eq!(raw.series["s"][3].v, Some(3.0));
    assert_eq!(raw.series["gap"][0].v, None);

    store.maintain(now, Some(days(30)), Some(days(3650)), EVERY_ROUND).await.unwrap();
    let h = store.history(&["s".into()], start - 3 * DAY, now, now, Some(days(30)), 1000, &EVERY_ROUND).await.unwrap();
    assert_eq!(h.resolution, Resolution::Aggregate);
    let a = &h.series["s"];
    assert_eq!(a.len(), 2, "two complete buckets of 15 minutes");
    assert_eq!((a[0].min, a[0].v, a[0].max), (Some(0.0), Some(7.0), Some(14.0)));
    assert_eq!((a[1].min, a[1].v, a[1].max), (Some(15.0), Some(22.0), Some(29.0)));
    assert_eq!(a[0].t, start + BUCKET / 2);

    store.maintain(now, Some(days(30)), Some(days(3650)), EVERY_ROUND).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (60, 4), "a second run aggregates no bucket twice");

    let later = start + 31 * DAY;
    store.maintain(later, Some(days(30)), Some(days(3650)), EVERY_ROUND).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (0, 4), "raw samples leave after the raw retention");
    let old = store.history(&["s".into()], start, start + DAY, later, Some(days(30)), 1000, &EVERY_ROUND).await.unwrap();
    assert_eq!(old.resolution, Resolution::Aggregate);
    assert_eq!(old.series["s"].len(), 2);

    store.maintain(start + 11 * 365 * DAY, Some(days(30)), Some(days(3650)), EVERY_ROUND).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (0, 0), "aggregates leave after the aggregate retention");
}

#[tokio::test]
async fn aggregate_view_includes_the_latest_samples() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let start = 200 * DAY;
    store.insert(start + 60, &[("e".into(), Some(1.0))]).await.unwrap();
    store.maintain(start + 1000, Some(days(30)), Some(days(3650)), EVERY_ROUND).await.unwrap();
    store.insert(start + 1000, &[("e".into(), Some(5.0))]).await.unwrap();
    let h = store.history(&["e".into()], start - 3 * DAY, start + 1100, start + 1100, Some(days(30)), 1000, &EVERY_ROUND).await.unwrap();
    assert_eq!(h.resolution, Resolution::Aggregate);
    let points: Vec<(i64, Option<f64>)> = h.series["e"].iter().map(|p| (p.t, p.v)).collect();
    assert_eq!(points, vec![(start + 90, Some(1.0)), (start + 120, None), (start + 1050, Some(5.0))]);
    store.clear().await.unwrap();
}

#[tokio::test]
async fn chart_gaps_survive_thinning_retention_and_a_reconnect_without_reinterpreting_old_aggregates() {
    let store = Store::connect(&url()).await.unwrap();
    store.clear().await.unwrap();
    drop(store);
    let db = raw_database().await;
    let start = 100 * DAY;
    // Two replicas open a version-2 database with a genuine old aggregate, concurrently.
    statement(&db, "ALTER TABLE history_aggregate DROP COLUMN coverage_runs").await;
    statement(&db, "UPDATE history_meta SET amount = 2 WHERE name = 'schema_version'").await;
    let sql = format!("INSERT INTO history_aggregate (series,bucket,vmin,vavg,vmax,n) VALUES ('controller/1115',{},1,3,5,2)", start - 2 * BUCKET);
    statement(&db, &sql).await;
    let database_url = url();
    let (first, second) = tokio::join!(Store::connect(&database_url), Store::connect(&database_url));
    let store = first.unwrap();
    drop(second.unwrap());
    let slow = Timing { interval: 300, keepalive: 300 };
    let fast = Timing { interval: 3, keepalive: 3 };
    let unit = "controller/1115";
    for (offset, reading) in [(0, Some(2.0)), (300, Some(2.0)), (600, Some(2.0)), (603, Some(2.0)),
                              (660, Some(8.0)), (663, None), (666, Some(12.0))] {
        store.insert_changed(start + offset, &[(unit.into(), reading)], if offset < 600 { &slow } else { &fast }).await.unwrap();
    }
    let report = store.history(&[unit.into()], start, start + 670, start + 670, None, 5, &fast).await.unwrap();
    assert_eq!(report.series[unit].iter().map(|p| p.v).collect::<Vec<_>>(), [Some(2.0), None, Some(8.0), None, Some(12.0)]);
    let keys = [unit.into()];
    let strict = store.history_in_window(&keys, start + 660, start + 666, start + 670, None, 100, &fast, true).await.unwrap();
    assert_eq!(strict.series[unit].iter().map(|p| p.v).collect::<Vec<_>>(), [Some(8.0), None], "a reading at the exclusive end belongs to the next period");
    let later = start + 10 * DAY;
    store.maintain(later, Some(days(1)), None, fast).await.unwrap();
    assert_eq!(store.counts().await.unwrap().0, 0);
    drop(store);
    let store = Store::connect(&url()).await.unwrap();
    let report = store.history(&[unit.into()], start - 3 * DAY, start + BUCKET, later, Some(days(1)), 100, &fast).await.unwrap();
    let points = &report.series[unit];
    assert_eq!(points.iter().map(|p| (p.t - start, p.v)).collect::<Vec<_>>(),
               [(-1350, Some(3.0)), (-900, None), (303, Some(2.0)), (606, None), (661, Some(8.0)), (663, None), (667, Some(12.0))]);
    assert_eq!((points[0].min, points[0].max), (Some(1.0), Some(5.0)));
    assert_eq!((points[4].min, points[4].max), (Some(8.0), Some(8.0)));
    let query = |a, b| store.history_in_window(&keys, start + a, start + b, later, Some(days(1)), 1, &fast, true);
    let old_part = query(-2 * BUCKET + 1, -BUCKET).await.unwrap();
    assert!(old_part.series[unit].iter().all(|p| p.v.is_none()), "a partial historical quarter cannot establish an operating state");
    let old_full = query(-2 * BUCKET, -BUCKET).await.unwrap();
    assert_eq!((old_full.series[unit][0].min, old_full.series[unit][0].max), (Some(1.0), Some(5.0)));
    let inside = query(300, 665).await.unwrap();
    let chosen: Vec<_> = inside.series[unit].iter().filter(|p| p.v.is_some()).map(|p| (p.min, p.max)).collect();
    assert_eq!(chosen, [(Some(8.0), Some(8.0))], "bounds apply before thinning, including to a stored run that began before the period");
    assert!(inside.incomplete.contains(unit), "even a one-point budget retains evidence of missing or excluded intervals");
    let coverage: Vec<Option<String>> = sqlx::query("SELECT coverage_runs FROM history_aggregate ORDER BY bucket")
        .fetch_all(&db).await.unwrap().iter().map(|r| r.try_get(0).unwrap()).collect();
    assert!(coverage[0].is_none(), "the old aggregate remains unchanged");
    let details: Value = serde_json::from_str(coverage[1].as_deref().unwrap()).unwrap();
    assert_eq!(details[1], json!({"start": start + 660, "end": start + 663, "min": 8.0, "avg": 8.0, "max": 8.0}));
    store.clear().await.unwrap();
}

#[tokio::test]
async fn schema_survives_a_reconnect() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    store.insert(5, &[("x".into(), Some(3.5))]).await.unwrap();
    drop(store);
    let again = Store::connect(&url()).await.expect("database again");
    let h = again.history(&["x".into()], 0, 10, 10, Some(days(30)), 1000, &EVERY_ROUND).await.unwrap();
    assert_eq!(h.series["x"][0].v, Some(3.5));
    again.clear().await.unwrap();
}

/// The variables that name the test database the way the service reads it: `MYSQL_*` or
/// `POSTGRES_*`, with the password in the variable or in the file of the given directory.
fn database_variables(password_file: Option<&std::path::Path>) -> Vec<(String, String)> {
    let parsed = reqwest::Url::parse(&url()).unwrap();
    let prefix = if parsed.scheme().starts_with("postgres") { "POSTGRES" } else { "MYSQL" };
    let host = match parsed.port() {
        Some(port) => format!("{}:{port}", parsed.host_str().unwrap()),
        None => parsed.host_str().unwrap().to_owned(),
    };
    let password = parsed.password().expect("TEST_DATABASE_URL holds the password").to_owned();
    let name = if prefix == "MYSQL" { "MYSQL_DATABASE" } else { "POSTGRES_DB" };
    let mut variables = vec![
        (format!("{prefix}_HOST"), host),
        (name.to_owned(), parsed.path().trim_start_matches('/').to_owned()),
        (format!("{prefix}_USER"), parsed.username().to_owned()),
    ];
    match password_file {
        Some(file) => variables.push((format!("{prefix}_PASSWORD_FILE"), file.display().to_string())),
        None => variables.push((format!("{prefix}_PASSWORD"), password)),
    }
    variables
}

#[tokio::test]
async fn password_from_its_own_secret_file() {
    let password = reqwest::Url::parse(&url()).unwrap().password().expect("TEST_DATABASE_URL holds the password").to_owned();
    let directory = std::env::temp_dir().join(format!("meiertobler-ui-db-{}", meiertobler_ui::session::random_token()));
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("database_password");
    std::fs::write(&file, format!("{password}\n")).unwrap();
    for from_file in [Some(file.as_path()), None] {
        let variables = database_variables(from_file);
        let settings = Settings::from_lookup(|n| variables.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone())).unwrap();
        let database = settings.database.expect("the variables name a database");
        let secret = match &database.password_file {
            Some(file) => meiertobler_ui::recorder::read_secret(file).unwrap(),
            None => database.password.as_ref().unwrap().0.clone(),
        };
        let store = Store::connect(&database.address(&secret).unwrap()).await.expect("the password opens the database");
        store.insert(7, &[("p".into(), Some(1.0))]).await.unwrap();
        store.clear().await.unwrap();
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

#[tokio::test]
async fn recorder_samples_the_fake_into_history() {
    let fake = start_local(FakeConfig {
        username: "recorder".into(),
        password: "Recorder-Secret-1!".into(),
        tls_name: "4242".into(),
        slow: Duration::from_secs(5),
    })
    .await
    .unwrap();
    let map = [
        ("SMARTGUARD_URL", format!("https://127.0.0.1:{}", fake.device_address.port())),
        ("SMARTGUARD_CERT_SHA256", fake.state.leaf_sha256.clone()),
        ("SMARTGUARD_MIN_GAP", "0ms".into()),
    ];
    let settings = Settings::from_lookup(|n| map.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone())).unwrap();
    let trust = DeviceTrust::new(settings.cert_sha256);
    let device = Device::new(&settings.device_url, trust, settings.operating.device_timeout, settings.operating.min_gap).unwrap();
    let store = Store::connect(&url()).await.unwrap();
    store.clear().await.unwrap();
    let state = Arc::new(AppState::new(settings, device, Some(store)));
    let credentials = Credentials { username: "recorder".into(), password: "Recorder-Secret-1!".into() };

    let discovery = discover_units(&state, &credentials).await.unwrap();
    let series = recorded_series(Catalogue::embedded(), &discovery.enabled());
    assert!(series.contains(&Series::new(Unit::sub(1007, 1), 1049)));
    assert!(!series.iter().any(|s| s.unit == Unit::sub(1, 3)), "a disabled circuit is not recorded");
    assert_eq!(sample(&state, &credentials, discovery.serial, &series).await.unwrap(), series.len());

    let login = Request::post("/api/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "username": "recorder", "password": "Recorder-Secret-1!" }).to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(login).await.unwrap();
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let now = unix_now();
    let uri = format!("/api/history?series=controller/1115,1/2/1002,1007/1/1050&from={}&to={}", now - 600, now + 5);
    let response = router(state.clone())
        .oneshot(Request::get(&uri).header(header::COOKIE, &cookie).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["resolution"], "raw");
    assert!(body["series"]["controller/1115"][0]["v"].is_f64(), "{body}");
    assert!(body["series"]["1/2/1002"][0]["v"].is_null(), "a missing sensor is a gap");
    assert!(body["series"]["1007/1/1050"][0]["v"].is_f64());
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn scoped_change_metadata_excludes_other_origins_and_datapoints() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let (unit, datapoint) = ("1/1", 5201);
    let physical = ChangeKey { unit: unit.into(), datapoint };
    let local = ChangeKey { unit: SETTINGS_UNIT.into(), datapoint: 0 };
    let actor = Actor::device("installer");
    store.observe_setting(100, unit, datapoint, &json!(20)).await.unwrap();
    store.observe_setting(160, unit, datapoint, &json!(21)).await.unwrap().unwrap();
    store.save_settings(180, &dialog_save(&[("HISTORY_MAX_POINTS", Some("900"), "1000", "900")]), &actor).await.unwrap().unwrap();

    assert_eq!(store.change_metadata(Some(Scope::Device)).await.unwrap(), (vec![physical.clone()], vec![Origin::Outside]));
    assert_eq!(store.change_metadata(Some(Scope::Local)).await.unwrap(), (vec![local.clone()], vec![Origin::Tool]));
    assert_eq!(store.change_metadata(None).await.unwrap(), (vec![physical.clone(), local], vec![Origin::Outside, Origin::Tool]));
    let device = ChangeFilter { scope: Some(Scope::Device), ..ChangeFilter::default() };
    let (entries, total) = store.changes(&device, 0).await.unwrap();
    assert_eq!(total, 1);
    assert_eq!(entries[0].origin, Origin::Outside);

    store.record_write(220, unit, datapoint, &json!(22), &json!(22), &actor, WriteOutcome::Confirmed).await.unwrap().unwrap();
    assert_eq!(store.change_metadata(Some(Scope::Device)).await.unwrap(), (vec![physical], vec![Origin::Outside, Origin::Tool]));
}

#[tokio::test]
async fn settings_history_and_change_log() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let (unit, dp) = ("1/1", 5201);
    assert_eq!(store.observe_setting(100, unit, dp, &json!(20.0)).await.unwrap(), None, "the first read is no change");
    assert_eq!(store.observe_setting(160, unit, dp, &json!(20)).await.unwrap(), None, "an unchanged value adds nothing");
    let all = ChangeFilter::default();
    assert_eq!(store.changes(&all, 0).await.unwrap().1, 0);

    let outside = store.observe_setting(220, unit, dp, &json!(21.5)).await.unwrap().expect("a new value is a change");
    assert_eq!((outside.origin, outside.after, outside.at, outside.username.clone()), (Origin::Outside, Some(160), 220, None));
    assert_eq!((outside.old.clone(), outside.new.clone()), (Some(json!(20.0)), json!(21.5)));
    assert_eq!((outside.actor.as_str(), outside.sign_in, outside.scope), (EXTERNAL_ACTOR, None, Scope::Device), "a change seen by the recorder is <external>");

    let tool = store.record_write(300, unit, dp, &json!(22.0), &json!(22.0), &Actor::device("installer"), WriteOutcome::Confirmed).await.unwrap().expect("a write is a change");
    assert_eq!((tool.origin, tool.after, tool.username.as_deref()), (Origin::Tool, None, Some("installer")));
    assert_eq!((tool.actor.as_str(), tool.sign_in, tool.subject.clone()), ("installer", Some(SignIn::Device), None));
    assert_eq!(tool.old, Some(json!(21.5)));
    // a read the recorder took before the write and stores after it is older than the write
    assert_eq!(store.observe_setting(290, unit, dp, &json!(21.5)).await.unwrap(), None);
    assert_eq!(store.observe_setting(360, unit, dp, &json!(22.0)).await.unwrap(), None, "the write is not logged a second time");
    assert_eq!(store.record_write(400, unit, dp, &json!(22.0), &json!(22.0), &Actor::device("installer"), WriteOutcome::Confirmed).await.unwrap(), None, "writing the same value is no change");

    let (entries, total) = store.changes(&all, 0).await.unwrap();
    assert_eq!(total, 2);
    assert_eq!(entries.iter().map(|c| c.origin).collect::<Vec<_>>(), vec![Origin::Tool, Origin::Outside], "newest first");
    assert_eq!(entries[1].actor, EXTERNAL_ACTOR, "read back, the change from outside is <external>");
    let of = |unit: &str, datapoint: Option<u32>| ChangeFilter { unit: Some(unit.into()), datapoint, ..ChangeFilter::default() };
    assert_eq!(store.changes(&of(unit, Some(dp)), 0).await.unwrap().1, 2);
    assert_eq!(store.changes(&of("1/2", None), 0).await.unwrap().1, 0);
    assert_eq!(store.changes(&all, 1).await.unwrap().0.len(), 0, "the second page is empty");
    let origin = |origin: Origin| ChangeFilter { origin: Some(origin), ..ChangeFilter::default() };
    assert_eq!(store.changes(&origin(Origin::Outside), 0).await.unwrap().0, vec![entries[1].clone()], "only the change from outside");
    assert_eq!(store.changes(&origin(Origin::Tool), 0).await.unwrap().0, vec![entries[0].clone()], "only the write through this tool");
    assert_eq!(store.change_metadata(None).await.unwrap(), (vec![ChangeKey { unit: unit.into(), datapoint: dp }], vec![Origin::Outside, Origin::Tool]));
    assert_eq!(store.latest_changes(unit).await.unwrap(), vec![tool]);

    store.observe_setting(500, "2/1", 3106, &json!(true)).await.unwrap();
    let boolean = store.observe_setting(560, "2/1", 3106, &json!(false)).await.unwrap().expect("a switch is a change");
    assert_eq!(boolean.new, json!(false));

    // kept without limit unless a retention is set
    store.maintain(10 * DAY, None, None, EVERY_ROUND).await.unwrap();
    assert_eq!(store.changes(&all, 0).await.unwrap().1, 3);
    store.prune_changes(530 + 5 * DAY, days(5)).await.unwrap();
    let (left, _) = store.changes(&all, 0).await.unwrap();
    assert_eq!(left.iter().map(|c| c.at).collect::<Vec<_>>(), vec![560], "entries older than the retention leave");
    store.clear().await.unwrap();
}

#[tokio::test]
async fn retention_is_unlimited_without_a_setting() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    store.insert(60, &[("u".into(), Some(1.0))]).await.unwrap();
    store.maintain(20 * 365 * DAY, None, None, EVERY_ROUND).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (1, 1), "raw samples and aggregates stay, the aggregation still runs");
    store.clear().await.unwrap();
}

/// One save of the dialog alone, as `settings_api` hands it to the store.
fn dialog_save(values: &[(&str, Option<&str>, &str, &str)]) -> LocalSave<'static> {
    LocalSave {
        operating: values.iter().map(|(name, value, _, _)| (name.to_string(), value.map(str::to_owned))).collect(),
        items: values.iter().map(|(name, _, old, new)| SettingItem::value(SERVICE_UNIT, name, Some(json!(old)), Some(json!(new)))).collect(),
        ..LocalSave::default()
    }
}

#[tokio::test]
async fn one_save_of_the_dialog_stores_every_value_and_logs_one_entry() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let installer = Actor::device("installer");
    let change = store
        .save_settings(100, &dialog_save(&[("RECORDER_INTERVAL", Some("10s"), "60s", "10s"), ("CHANGES_RETENTION", Some("5y"), "", "5y")]), &installer)
        .await
        .unwrap()
        .expect("a save with changed settings is an entry");
    assert_eq!((change.unit.as_str(), change.scope, change.username.as_deref(), change.at), (SETTINGS_UNIT, Scope::Local, Some("installer"), 100));
    let values = store.dialog_values().await.unwrap();
    assert_eq!((values.get("RECORDER_INTERVAL").map(String::as_str), values.get("CHANGES_RETENTION").map(String::as_str)), (Some("10s"), Some("5y")));
    store.save_settings(130, &dialog_save(&[("RECORDER_INTERVAL", None, "10s", "60s")]), &installer).await.unwrap();
    assert!(!store.dialog_values().await.unwrap().contains_key("RECORDER_INTERVAL"), "a reset lets the variable apply");
    let local = ChangeFilter { scope: Some(Scope::Local), ..ChangeFilter::default() };
    let (entries, total) = store.changes(&local, 0).await.unwrap();
    assert_eq!(total, 2, "one entry per save, not per setting: {entries:?}");
    let items = |i: usize| entries[i].items.clone().unwrap().iter().map(|item| (item.setting.clone(), item.old.clone(), item.new.clone())).collect::<Vec<_>>();
    assert_eq!(items(0), vec![("RECORDER_INTERVAL".to_string(), Some(json!("10s")), Some(json!("60s")))]);
    assert_eq!(items(1), vec![("RECORDER_INTERVAL".to_string(), Some(json!("60s")), Some(json!("10s"))), ("CHANGES_RETENTION".to_string(), Some(json!("")), Some(json!("5y")))]);
    assert_eq!(store.changes(&ChangeFilter { scope: Some(Scope::Device), ..ChangeFilter::default() }, 0).await.unwrap().1, 0, "no local save is a change of the heat pump");
    // a save without a changed setting writes no entry
    assert_eq!(store.save_settings(140, &LocalSave::default(), &installer).await.unwrap(), None);
    assert_eq!(store.changes(&local, 0).await.unwrap().1, 2);
    store.clear().await.unwrap();
}

/// The router with a store and the fake behind it, logged in as `recorder`.
async fn logged_in(extra: &[(&str, &str)]) -> (smartguard_fake::Fake, Arc<AppState>, String, String) {
    let fake = start_local(FakeConfig {
        username: "recorder".into(),
        password: "Recorder-Secret-1!".into(),
        tls_name: "4242".into(),
        slow: Duration::from_secs(5),
    })
    .await
    .unwrap();
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let (state, cookie, csrf) = restarted(&fake, extra).await;
    (fake, state, cookie, csrf)
}

async fn call(state: &Arc<AppState>, cookie: &str, csrf: &str, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder().method(method).uri(uri).header(header::COOKIE, cookie).header("x-csrf-token", csrf);
    let request = match body {
        Some(b) => request.header(header::CONTENT_TYPE, "application/json").body(Body::from(b.to_string())),
        None => request.body(Body::empty()),
    }
    .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn writes_through_the_tool_and_changes_outside_reach_the_change_log() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let credentials = Credentials { username: "recorder".into(), password: "Recorder-Secret-1!".into() };
    let discovery = discover_units(&state, &credentials).await.unwrap();
    let units = settings_units(&discovery.enabled());
    assert!(units.contains(&Unit::sub(1, 1)) && units.contains(&Unit::Controller));
    assert_eq!(read_settings(&state, &credentials, discovery.serial, &units).await.unwrap(), 0, "the first round only stores");

    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 23.5 }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["confirmed"], true);
    assert!(body["change_log_error"].is_null(), "{body}");
    assert_eq!(read_settings(&state, &credentials, discovery.serial, &units).await.unwrap(), 0, "the write is not seen again as outside");

    fake.panel(Unit::sub(1, 1), 5202, json!(7.5));
    assert_eq!(read_settings(&state, &credentials, discovery.serial, &units).await.unwrap(), 1);

    let (status, log) = call(&state, &cookie, &csrf, "GET", "/api/changes", None).await;
    assert_eq!(status, StatusCode::OK, "{log}");
    assert_eq!(log["total"], 2, "{log}");
    let outside = &log["entries"][0];
    assert_eq!((outside["datapoint"].as_u64(), outside["origin"].as_str(), outside["new"].as_f64()), (Some(5202), Some("outside"), Some(7.5)));
    assert!(outside["username"].is_null() && outside["after"].is_i64(), "{outside}");
    let tool = &log["entries"][1];
    assert_eq!((tool["datapoint"].as_u64(), tool["origin"].as_str(), tool["username"].as_str()), (Some(5201), Some("tool"), Some("recorder")));
    assert_eq!(tool["new"].as_f64(), Some(23.5));

    let (_, latest) = call(&state, &cookie, &csrf, "GET", "/api/changes/latest?unit=1/1", None).await;
    assert_eq!(latest["entries"].as_array().map(Vec::len), Some(2), "{latest}");
    let (_, filtered) = call(&state, &cookie, &csrf, "GET", "/api/changes?unit=1/1&datapoint=5201", None).await;
    assert_eq!(filtered["total"], 1);
    assert_eq!(filtered["keys"].as_array().map(Vec::len), Some(2), "the filters offer what the log holds");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn the_settings_dialog_takes_precedence_and_can_be_switched_off() {
    let (_fake, state, cookie, csrf) = logged_in(&[("RECORDER_INTERVAL", "30s"), ("SESSION_IDLE_TIMEOUT", "30m")]).await;
    let (status, view) = call(&state, &cookie, &csrf, "GET", "/api/operating", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["enabled"], true);
    let field = |view: &Value, name: &str| view["fields"].as_array().unwrap().iter().find(|f| f["name"] == name).cloned().unwrap();
    assert_eq!((field(&view, "RECORDER_INTERVAL")["value"].clone(), field(&view, "RECORDER_INTERVAL")["source"].clone()), (json!("30s"), json!("variable")));
    assert_eq!(field(&view, "CHANGES_RETENTION")["source"], "default");

    // a refusal is a code with the setting and its bounds, which the interface translates
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": "0s" }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("setting_below_minimum")), "the dialog checks like the variables");
    assert_eq!(body["params"], json!({ "setting": "RECORDER_INTERVAL", "value": "0s", "min": "1s", "max": "1d" }));
    let refused = |name: &'static str, value: &'static str| {
        let (state, cookie, csrf) = (state.clone(), cookie.clone(), csrf.clone());
        async move { call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": name, "value": value }))).await.1["code"].clone() }
    };
    // no value locks the users out or stops the device requests
    assert_eq!(refused("SESSION_IDLE_TIMEOUT", "0s").await, "setting_below_minimum");
    assert_eq!(refused("SESSION_MAX_AGE", "10m").await, "setting_max_age_below_idle", "the variable sets the idle timeout to 30m");
    assert_eq!(refused("SMARTGUARD_TIMEOUT", "1ms").await, "setting_below_minimum");
    assert_eq!(refused("SMARTGUARD_MIN_GAP", "1000y").await, "setting_above_maximum");
    assert_eq!(refused("CHANGES_RETENTION", "1s").await, "setting_below_minimum");
    assert_eq!(refused("RECORDER_RAW_RETENTION", "1h").await, "setting_below_minimum");
    assert_eq!(refused("HISTORY_MAX_POINTS", "many").await, "setting_not_number");
    assert_eq!(refused("SETTINGS_INTERVAL", "often").await, "setting_not_duration");
    assert!(state.store.as_ref().unwrap().dialog_values().await.unwrap().is_empty(), "no refused value is stored");
    let (status, _) = call(&state, &cookie, "wrong", "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": "5s" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a change needs the CSRF token");

    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": "5s" }))).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(field(&view, "RECORDER_INTERVAL")["source"], "dialog");
    assert_eq!(state.operating().recorder_interval, Duration::from_secs(5), "in effect without a restart");
    let (_, recorder) = call(&state, &cookie, &csrf, "GET", "/api/recorder", None).await;
    assert_eq!(recorder["interval_seconds"], 5.0);
    call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": "SMARTGUARD_TIMEOUT", "value": "3s" }))).await;
    assert_eq!(state.device.timing().0, Duration::from_secs(3), "the device takes the new timeout");

    let (_, view) = call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": null }))).await;
    assert_eq!(field(&view, "RECORDER_INTERVAL")["source"], "variable");
    assert_eq!(state.operating().recorder_interval, Duration::from_secs(30));
    let (_, log) = call(&state, &cookie, &csrf, "GET", "/api/changes?unit=settings", None).await;
    assert_eq!(log["total"], 3, "{log}");
    // newest first: the reset, the timeout, the first interval; each request one entry with its setting
    let item = |i: usize| log["entries"][i]["items"][0].clone();
    assert_eq!((item(0)["setting"].as_str(), log["entries"][0]["username"].as_str(), log["entries"][0]["scope"].as_str()), (Some("RECORDER_INTERVAL"), Some("recorder"), Some("local")));
    assert_eq!((item(0)["old"].as_str(), item(0)["new"].as_str()), (Some("5s"), Some("30s")), "{log}");
    assert_eq!((item(1)["setting"].as_str(), item(1)["old"].as_str(), item(1)["new"].as_str()), (Some("SMARTGUARD_TIMEOUT"), Some("10s"), Some("3s")));
    assert_eq!((item(2)["old"].as_str(), item(2)["new"].as_str()), (Some("30s"), Some("5s")));

    // a session without limits: the default of the absolute timeout, and an empty field saved over the variable
    assert_eq!((field(&view, "SESSION_MAX_AGE")["value"].clone(), field(&view, "SESSION_MAX_AGE")["source"].clone()), (json!(""), json!("default")));
    assert_eq!(state.operating().session_max_age, None);
    assert_eq!(state.operating().session_idle, Some(Duration::from_secs(1800)));
    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": "SESSION_IDLE_TIMEOUT", "value": "" }))).await;
    assert_eq!(status, StatusCode::OK, "an empty value is no limit: {view}");
    assert_eq!((field(&view, "SESSION_IDLE_TIMEOUT")["value"].clone(), field(&view, "SESSION_IDLE_TIMEOUT")["source"].clone()), (json!(""), json!("dialog")));
    assert_eq!(state.operating().session_idle, None, "in effect without a restart");
    let (status, _) = call(&state, &cookie, &csrf, "GET", "/api/session", None).await;
    assert_eq!(status, StatusCode::OK, "the session goes on");
    assert_eq!(refused("SESSION_MAX_AGE", "30s").await, "setting_below_minimum", "a set limit keeps its minimum");

    // switched off: the stored values are ignored and the API refuses changes
    let (_fake, off, off_cookie, off_csrf) = logged_in(&[("RECORDER_INTERVAL", "30s"), ("SETTINGS_DIALOG", "false")]).await;
    off.store.as_ref().unwrap().save_settings(unix_now(), &dialog_save(&[("RECORDER_INTERVAL", Some("7s"), "30s", "7s")]), &Actor::device("recorder")).await.unwrap();
    let stored = off.store.as_ref().unwrap().dialog_values().await.unwrap();
    off.apply_dialog(stored).unwrap();
    assert_eq!(off.operating().recorder_interval, Duration::from_secs(30), "only the variables apply");
    let (status, body) = call(&off, &off_cookie, &off_csrf, "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": "5s" }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("settings_dialog_off")));
    let (_, view) = call(&off, &off_cookie, &off_csrf, "GET", "/api/operating", None).await;
    assert_eq!((view["enabled"].clone(), view["reason"].clone()), (json!(false), json!("dialog_off")));
    off.store.as_ref().unwrap().clear().await.unwrap();
}

fn recorder_login() -> Credentials {
    Credentials { username: "recorder".into(), password: "Recorder-Secret-1!".into() }
}

/// The change log of one datapoint, newest first.
async fn log_of(state: &Arc<AppState>, cookie: &str, csrf: &str, unit: &str, datapoint: u32) -> Value {
    call(state, cookie, csrf, "GET", &format!("/api/changes?unit={unit}&datapoint={datapoint}"), None).await.1
}

/// A connection of its own to the test database, for statements the store does not offer.
async fn raw_database() -> sqlx::AnyPool {
    sqlx::any::install_default_drivers();
    sqlx::AnyPool::connect(&url()).await.expect("database")
}

#[tokio::test]
async fn a_write_names_the_value_it_replaces_on_the_device() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let discovery = discover_units(&state, &recorder_login()).await.unwrap();
    let units = settings_units(&discovery.enabled());
    read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap();
    // the panel sets 22 after the last settings round; the user then writes the value stored before
    fake.panel(Unit::sub(1, 1), 5201, json!(22.0));
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 17.5 }))).await;
    assert_eq!((status, body["confirmed"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    let log = log_of(&state, &cookie, &csrf, "1/1", 5201).await;
    assert_eq!(log["total"], 2, "the change on the panel and the write: {log}");
    let entry = |i: usize| log["entries"][i].clone();
    assert_eq!((entry(0)["origin"].clone(), entry(0)["old"].clone(), entry(0)["new"].clone(), entry(0)["username"].clone()), (json!("tool"), json!(22.0), json!(17.5), json!("recorder")));
    assert_eq!((entry(1)["origin"].clone(), entry(1)["old"].clone(), entry(1)["new"].clone()), (json!("outside"), json!(17.5), json!(22.0)));
    // the next write replaces the value the device holds
    call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 25.0 }))).await;
    let log = log_of(&state, &cookie, &csrf, "1/1", 5201).await;
    assert_eq!((log["total"].clone(), log["entries"][0]["old"].clone(), log["entries"][0]["new"].clone()), (json!(3), json!(17.5), json!(25.0)));
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn writes_the_device_does_not_confirm_are_logged_with_their_user() {
    let (fake, state, cookie, csrf) = logged_in(&[("SMARTGUARD_TIMEOUT", "1s")]).await;
    let discovery = discover_units(&state, &recorder_login()).await.unwrap();
    let units = settings_units(&discovery.enabled());
    read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap();

    // the device reports another value than it was sent, as a device that rounds does
    fake.force(Unit::sub(1, 1), 5202, json!(9.0));
    let (_, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5202", Some(json!({ "value": 12.5 }))).await;
    assert_eq!(body["confirmed"], false, "{body}");
    let log = log_of(&state, &cookie, &csrf, "1/1", 5202).await;
    let write = log["entries"][0].clone();
    assert_eq!((write["origin"].clone(), write["username"].clone(), write["outcome"].clone()), (json!("tool"), json!("recorder"), json!("differs")), "{log}");
    assert_eq!((write["new"].clone(), write["requested"].clone()), (json!(9.0), json!(12.5)));
    assert_eq!(read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap(), 0, "the reported value is not logged again as outside");

    // the device takes the value, but its read-back times out
    fake.add_fault(Fault { kind: FaultKind::SlowReadback, path: Some("/1/1/datapoints/5203".into()), method: Some("GET".into()) });
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5203", Some(json!({ "value": 2.5 }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["confirmed"], false, "{body}");
    assert_eq!(body["readback_error"]["code"], "device_timeout", "{body}");
    assert_eq!(fake.value(Unit::sub(1, 1), 5203), Some(json!(2.5)));
    fake.clear_faults();
    let log = log_of(&state, &cookie, &csrf, "1/1", 5203).await;
    let write = log["entries"][0].clone();
    assert_eq!((write["origin"].clone(), write["username"].clone(), write["outcome"].clone()), (json!("tool"), json!("recorder"), json!("readback_failed")), "{log}");
    assert_eq!((write["new"].clone(), write["requested"].clone()), (json!(2.5), json!(2.5)));
    assert_eq!(read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap(), 0, "the value sent is the value the device holds");
    let outside = log_of(&state, &cookie, &csrf, "1/1", 5203).await["entries"].as_array().unwrap().iter().filter(|e| e["origin"] == "outside").count();
    assert_eq!(outside, 0, "no write appears as a change from outside");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_write_missing_from_the_change_log_says_so_without_the_database_error() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let database = raw_database().await;
    sqlx::query("DROP TABLE change_log").execute(&database).await.unwrap();
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 23.0 }))).await;
    assert_eq!((status, body["confirmed"].as_bool(), body["change_log_failed"].as_bool()), (StatusCode::OK, Some(true), Some(true)), "{body}");
    assert_eq!(body["change_log_unavailable"], false, "the database is configured, but the write was not logged");
    let text = body.to_string().to_lowercase();
    assert!(!text.contains("exist") && !text.contains("relation") && !text.contains("sql"), "no database error reaches the browser: {body}");
    // the next start creates the table again
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_settings_round_and_a_write_at_the_same_time_log_the_write_once() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let discovery = discover_units(&state, &recorder_login()).await.unwrap();
    let units = vec![Unit::sub(1, 1)];
    read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap();
    fake.clear_requests();
    // the round holds the settings lock while its read of 5201 waits for the slow device
    fake.add_fault(Fault { kind: FaultKind::Slow, path: Some("/1/1/datapoints/5201".into()), method: Some("GET".into()) });
    let round = {
        let (state, units, serial) = (state.clone(), units.clone(), discovery.serial);
        tokio::spawn(async move { read_settings(&state, &recorder_login(), serial, &units).await })
    };
    let arrived_5201 = || fake.arrivals().iter().filter(|(m, p)| m == "GET" && p.ends_with("/1/1/datapoints/5201")).count();
    for _ in 0..200 {
        if arrived_5201() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(arrived_5201(), 1, "the round waits for 5201");
    assert!(fake.requests().iter().all(|r| !r.path.ends_with("/1/1/datapoints/5201")), "5201 has not answered yet");
    fake.clear_faults();
    // the write starts while the round waits for 5201, and goes on after the round stored it
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 23.5 }))).await;
    assert_eq!((status, body["confirmed"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    assert_eq!(round.await.unwrap().unwrap(), 0, "the round saw no change");
    let arrivals = fake.arrivals();
    let first_post = arrivals.iter().position(|(m, _)| m == "POST").expect("the write reached the device");
    let round_read = arrivals.iter().position(|(m, p)| m == "GET" && p.ends_with("/1/1/datapoints/5201")).unwrap();
    assert!(round_read < first_post, "the write waited for the round");
    let log = log_of(&state, &cookie, &csrf, "1/1", 5201).await;
    assert_eq!(log["total"], 1, "the write once, and no change from outside: {log}");
    assert_eq!((log["entries"][0]["origin"].clone(), log["entries"][0]["old"].clone(), log["entries"][0]["new"].clone()), (json!("tool"), json!(17.5), json!(23.5)));
    state.store.as_ref().unwrap().clear().await.unwrap();
}

/// The changed energy settings of every save, newest first, each with the user of its save.
async fn energy_log(state: &Arc<AppState>, cookie: &str, csrf: &str) -> Vec<Value> {
    let (status, log) = call(state, cookie, csrf, "GET", "/api/changes?scope=local", None).await;
    assert_eq!(status, StatusCode::OK, "{log}");
    let mut items = Vec::new();
    for entry in log["entries"].as_array().unwrap() {
        for item in entry["items"].as_array().into_iter().flatten().filter(|item| item["part"] == "energy") {
            let mut item = item.clone();
            item["username"] = entry["username"].clone();
            items.push(item);
        }
    }
    items
}

/// A household tariff: 30 Rp./kWh from 07:00 to 20:00 on working days, 10 Rp./kWh otherwise,
/// VAT included, 31 CHF a month, and the heat pump assignment given.
fn tariff(pool: Option<&str>) -> Value {
    json!({
        "periods": [{
            "valid_from": "2026-01-01", "name": "Test", "time_of_use": true,
            "components": [{ "name": "Energie", "price": 30.0, "price_low": 10.0 }],
            "high_windows": [{ "days": [1, 2, 3, 4, 5], "from": "07:00", "to": "20:00" }],
            "low_dates": [], "fees": [{ "name": "Grundpreis", "amount": 31.0, "interval": "month" }],
            "vat_included": true, "vat_percent": 8.1
        }],
        "fee_allocation": { "mode": "energy" },
        "assignment": { "pool_circuit": pool, "hot_water_rise": 3.0, "heater_buffer_kw": null, "heater_hot_water_kw": null }
    })
}

#[tokio::test]
async fn energy_costs_per_consumer_from_the_history_through_the_api() {
    use meiertobler_ui::energy::zurich::{midnight, parse_date};
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    // Wednesday 2026-01-07, 06:00 to 08:00 local time: 6 kW while circuit 50 heats and circuit 60 is in standby.
    let start = midnight(parse_date("2026-01-07").unwrap()) + 6 * 3600;
    for t in (start..start + 2 * 3600).step_by(60) {
        store.insert(t, &[("1007/1/1049".into(), Some(6.0)), ("1/1/5003".into(), Some(1.0)), ("1/2/5003".into(), Some(0.0))]).await.unwrap();
    }
    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(tariff(None))).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["settings"]["periods"][0]["valid_from"], "2026-01-01");
    assert!(view["templates"].as_array().is_some_and(|t| t.len() >= 3), "{view}");

    let report = |uri: &'static str| {
        let (state, cookie, csrf) = (state.clone(), cookie.clone(), csrf.clone());
        async move { call(&state, &cookie, &csrf, "GET", uri, None).await }
    };
    // before the hourly run the buckets come straight from the raw samples
    let (status, live) = report("/api/energy/report?from=2026-01-07&to=2026-01-07&step=hour").await;
    assert_eq!(status, StatusCode::OK, "{live}");
    store.advance_energy(unix_now(), state.operating().timing()).await.unwrap();
    let (_, stored) = report("/api/energy/report?from=2026-01-07&to=2026-01-07&step=hour").await;
    // before the first run the projection is fitted to the day alone, after it to the stored year
    let measured = |body: &Value| {
        let mut total = body["report"]["total"].clone();
        let projected = ["projected_seconds", "projected_kwh", "projected_chf"];
        for key in projected {
            for consumer in total["consumers"].as_object_mut().unwrap().values_mut() {
                consumer.as_object_mut().unwrap().remove(key);
            }
            total.as_object_mut().unwrap().remove(key);
        }
        total
    };
    assert_eq!(measured(&live), measured(&stored), "stored and computed buckets agree");
    let total = &stored["report"]["total"];
    let heating = &total["consumers"]["circuit_1_1"];
    let near = |value: &Value, expected: f64| (value.as_f64().unwrap_or(f64::NAN) - expected).abs() < 1e-6;
    // 06:00 to 07:00 low tariff, 07:00 to 08:00 high tariff, 1 CHF of the monthly fee for the day
    assert!(near(&heating["kwh"], 12.0) && near(&heating["low_kwh"], 6.0) && near(&heating["high_kwh"], 6.0), "{total}");
    assert!(near(&heating["energy_chf"], 2.40) && near(&heating["fee_chf"], 1.0) && near(&total["chf"], 3.40), "{total}");
    assert_eq!(total["covered"], 7200, "{total}");
    assert_eq!(stored["report"]["rows"].as_array().map(Vec::len), Some(24));
    // A dashboard selection can cut both end quarters. Its daily rows contain only the
    // selected seconds, even after the raw samples have been rolled into quarter hours.
    let (since, until) = (start + 7 * 60, start + 94 * 60);
    let exact = format!("/api/energy/report?since={since}&until={until}&step=day");
    let (status, partial) = call(&state, &cookie, &csrf, "GET", &exact, None).await;
    assert_eq!(status, StatusCode::OK, "{partial}");
    let r = &partial["report"];
    assert_eq!(r["step"], "day");
    assert_eq!(r["rows"].as_array().unwrap().len(), 1);
    assert_eq!(r["rows"][0]["start"], since);
    assert_eq!(r["rows"][0]["end"], until);
    assert_eq!(r["total"]["covered"], until - since);
    assert!(near(&r["total"]["kwh"], 8.7), "{partial}");
    let (_, daily) = report("/api/energy/report?from=2026-01-01&to=2026-01-31").await;
    assert_eq!((daily["report"]["step"].as_str(), daily["report"]["rows"].as_array().map(Vec::len)), (Some("day"), Some(31)), "a month is shown per day");

    // a period without recording, before the first tariff, has no energy; the first tariff's monthly fee of 31 CHF is assumed for it
    let (_, empty) = report("/api/energy/report?from=2025-06-01&to=2025-06-30").await;
    assert!(near(&empty["report"]["total"]["kwh"], 0.0) && near(&empty["report"]["total"]["chf"], 31.0) && empty["report"]["total"]["covered"] == 0, "{empty}");
    assert_eq!(empty["report"]["assumed_from"], "2026-01-01", "{empty}");
    // a projection reaches at most a hundred years past now
    let (status, body) = report("/api/energy/report?from=2026-01-01&to=2200-12-31&step=year").await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("energy_too_far_ahead")), "{body}");

    // the range and the step are checked
    let (status, body) = report("/api/energy/report?from=2026-01-08&to=2026-01-07").await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("energy_bad_range")));
    let (_, body) = report("/api/energy/report?from=2026-02-30&to=2026-03-01").await;
    assert_eq!(body["code"], "energy_bad_range");
    let (_, body) = report("/api/energy/report?from=2026-01-01&to=2026-01-02&step=week").await;
    assert_eq!(body["code"], "energy_bad_step");
    for until in ["5", "abc"] {
        let (status, body) = call(&state, &cookie, &csrf, "GET", &format!("/api/energy/report?until={until}"), None).await;
        assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("energy_bad_range")), "{until}: {body}");
    }
    for query in ["since=12345", "since=12345&until=12345", "since=12345&until=12344"] {
        let (status, body) = call(&state, &cookie, &csrf, "GET", &format!("/api/energy/report?{query}"), None).await;
        assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("energy_bad_range")), "{query}: {body}");
    }

    // a refused value names its place, and nothing is stored
    let mut wrong = tariff(None);
    wrong["periods"][0]["high_windows"][0]["from"] = json!("07:10");
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(wrong)).await;
    assert_eq!((status, body["code"].as_str(), body["params"]["field"].as_str()), (StatusCode::BAD_REQUEST, Some("energy_not_quarter_hour"), Some("period/2026-01-01/window/1/from")));
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(json!({ "periods": "none" }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("energy_invalid_document")));
    let (status, _) = call(&state, &cookie, "wrong", "POST", "/api/energy/settings", Some(tariff(None))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a change needs the CSRF token");
    assert_eq!(store.energy_settings().periods[0].high_windows[0].from, "07:00");

    // every changed value is in the one entry of its save, with its user
    let (_, entries) = call(&state, &cookie, &csrf, "GET", "/api/changes?scope=local", None).await;
    assert_eq!(entries["total"], 1, "one save, one entry: {entries}");
    assert_eq!((entries["entries"][0]["unit"].as_str(), entries["entries"][0]["username"].as_str()), (Some("settings"), Some("recorder")), "{entries}");
    let log = energy_log(&state, &cookie, &csrf).await;
    assert!(log.len() >= 5, "{log:?}");
    assert!(log.iter().any(|e| e["setting"] == "period/2026-01-01/component/1/price" && e["new"] == 30.0), "{log:?}");

    // An obsolete pool-circuit request has no effect on recorded consumption.
    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(tariff(Some("1/1")))).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(store.energy.recalculating.load(std::sync::atomic::Ordering::Relaxed), 0);
    let (_, again) = report("/api/energy/report?from=2026-01-07&to=2026-01-07&step=day").await;
    let consumers = &again["report"]["total"]["consumers"];
    assert!(near(&consumers["circuit_1_1"]["kwh"], 12.0) && consumers.get("pool").is_none(), "{again}");

    let mut settings = tariff(None);
    settings["assignment"]["heat_limit"] = json!(13.0);
    settings["assignment"]["cool_limit"] = json!(21.5);
    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(settings)).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (status, configured) = report("/api/energy/report?from=2026-01-07&to=2026-01-07&step=day").await;
    assert_eq!(status, StatusCode::OK, "{configured}");
    for code in ["circuit_1_1", "circuit_1_2"] {
        let baseline = &configured["report"]["projection"]["circuit_inputs"][code];
        assert_eq!((baseline["heat_limit"].as_f64(), baseline["cool_limit"].as_f64()), (Some(13.0), Some(21.5)));
    }
    let (status, scenario) = report("/api/energy/report?from=2026-01-07&to=2026-01-07&step=day&circuit=circuit_1_1&cool_limit=14").await;
    assert_eq!(status, StatusCode::OK, "a single override uses the saved heating limit of 13°C: {scenario}");

    // the settings survive a new start of the service
    let reopened = Store::connect(&url()).await.unwrap();
    assert_eq!(reopened.energy_settings(), store.energy_settings());
    store.clear().await.unwrap();
}

#[tokio::test]
async fn a_city_tariff_and_the_values_changed_after_it_are_stored() {
    use catalogue::tariffs::{DATA_VERSION, TemplateChoice, apply, sheets};
    use meiertobler_ui::energy::EnergySettings;
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    // the form: Winterthur, KlimaBronze with high and low tariff, then the high price changed by hand
    let mut settings: EnergySettings = serde_json::from_value(tariff(None)).unwrap();
    let sheet = sheets().iter().find(|s| s.city == "Winterthur" && !s.single()).unwrap();
    let choice = TemplateChoice { tariff: sheet.tariff_profile.clone(), product: "KlimaBronze".into(), ..TemplateChoice::city("Winterthur") };
    apply(&mut settings.periods[0], &choice).unwrap();
    settings.periods[0].components[0].price = 14.3;
    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(serde_json::to_value(&settings).unwrap())).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    // what another browser reads
    let (_, again) = call(&state, &cookie, &csrf, "GET", "/api/energy/settings", None).await;
    let period = &again["settings"]["periods"][0];
    assert_eq!((period["template"]["city"].as_str(), period["template"]["product"].as_str()), (Some("Winterthur"), Some("KlimaBronze")), "{again}");
    assert_eq!(period["template"]["data"], DATA_VERSION);
    assert!(period["template"]["source"].as_str().is_some_and(|s| s.starts_with("https://stadtwerk.winterthur.ch/")), "{period}");
    assert_eq!((period["components"][0]["price"].as_f64(), period["components"][0]["price_low"].as_f64()), (Some(14.3), Some(13.5)));
    assert_eq!(period["fees"][0]["amount"], 31.0, "the template leaves the fee");
    assert_eq!(Store::connect(&url()).await.unwrap().energy_settings(), store.energy_settings(), "the database holds the same");
    let log = energy_log(&state, &cookie, &csrf).await;
    assert!(log.iter().any(|e| e["setting"] == "period/2026-01-01/template/product" && e["new"] == "KlimaBronze"), "{log:?}");
    // a change of the utility or the source alone is stored and logged too
    let mut moved = settings.clone();
    if let Some(template) = moved.periods[0].template.as_mut() {
        template.utility = "Stadtwerk Winterthur (Test)".into();
        template.source = "https://stadtwerk.winterthur.ch/test".into();
    }
    let (status, _) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(serde_json::to_value(&moved).unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    let reread = Store::connect(&url()).await.unwrap().energy_settings();
    let template = reread.periods[0].template.clone().unwrap();
    assert_eq!((template.utility.as_str(), template.source.as_str()), ("Stadtwerk Winterthur (Test)", "https://stadtwerk.winterthur.ch/test"));
    let log = energy_log(&state, &cookie, &csrf).await;
    for field in ["utility", "source"] {
        let setting = format!("period/2026-01-01/template/{field}");
        assert!(log.iter().any(|e| e["setting"] == setting.as_str() && e["username"] == "recorder"), "{field}: {log:?}");
    }
    // a value longer than a column of the log stays complete in the entry
    let long = "https://stadtwerk.winterthur.ch/".to_owned() + &"x".repeat(600);
    let mut far = moved.clone();
    if let Some(template) = far.periods[0].template.as_mut() {
        template.source = long.clone();
    }
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(serde_json::to_value(&far).unwrap())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let log = energy_log(&state, &cookie, &csrf).await;
    assert!(log.iter().any(|e| e["setting"] == "period/2026-01-01/template/source" && e["new"] == long.as_str()), "the whole value: {log:?}");
    call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(serde_json::to_value(&moved).unwrap())).await;
    // back to entering by hand: the values stay, the tariff is no longer named
    settings.periods[0].template = None;
    let (status, _) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(serde_json::to_value(&settings).unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    let (_, manual) = call(&state, &cookie, &csrf, "GET", "/api/energy/settings", None).await;
    assert!(manual["settings"]["periods"][0]["template"].is_null(), "{manual}");
    assert_eq!(manual["settings"]["periods"][0]["components"][0]["price"], 14.3);
    store.clear().await.unwrap();
}

/// The service on the fake and the database as they are, as after a restart, logged in as `recorder`.
async fn restarted(fake: &smartguard_fake::Fake, extra: &[(&str, &str)]) -> (Arc<AppState>, String, String) {
    let mut map: Vec<(String, String)> = vec![
        ("SMARTGUARD_URL".into(), format!("https://127.0.0.1:{}", fake.device_address.port())),
        ("SMARTGUARD_CERT_SHA256".into(), fake.state.leaf_sha256.clone()),
        ("SMARTGUARD_MIN_GAP".into(), "0ms".into()),
    ];
    map.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let settings = Settings::from_lookup(|n| map.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone())).unwrap();
    let trust = DeviceTrust::new(settings.cert_sha256);
    let device = Device::new(&settings.device_url, trust, settings.operating.device_timeout, settings.operating.min_gap).unwrap();
    let state = Arc::new(AppState::new(settings, device, Some(Store::connect(&url()).await.unwrap())));
    let login = Request::post("/api/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "username": "recorder", "password": "Recorder-Secret-1!" }).to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(login).await.unwrap();
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let body: Value = serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let csrf = body["csrf"].as_str().unwrap().to_owned();
    (state, cookie, csrf)
}

/// Two hours of 6 kW while circuit 50 heats and circuit 60 is in standby, one sample a minute.
async fn two_hours_of_heating(store: &Store, start: i64) {
    for t in (start..start + 2 * 3600).step_by(60) {
        store.insert(t, &[("1007/1/1049".into(), Some(6.0)), ("1/1/5003".into(), Some(1.0)), ("1/2/5003".into(), Some(0.0))]).await.unwrap();
    }
}

/// The kWh of circuit 50 on the local day of `t`.
async fn house_kwh(state: &Arc<AppState>, cookie: &str, csrf: &str, t: i64) -> f64 {
    use meiertobler_ui::energy::zurich::{format_date, local_day};
    let day = format_date(local_day(t));
    let (status, body) = call(state, cookie, csrf, "GET", &format!("/api/energy/report?from={day}&to={day}&step=day"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["report"]["total"]["consumers"]["circuit_1_1"]["kwh"].as_f64().unwrap_or(0.0)
}

#[tokio::test]
async fn the_hourly_maintenance_stores_the_energy_of_samples_before_the_raw_retention_deletes_them() {
    let (fake, state, cookie, csrf) = logged_in(&[("RECORDER_RAW_RETENTION", "30d")]).await;
    let store = state.store.as_ref().unwrap();
    use meiertobler_ui::energy::zurich::{local_day, midnight};
    let now = unix_now();
    // 10:00 local time, so the two hours stay on one local day
    let morning = |t: i64| midnight(local_day(t)) + 10 * 3600;
    let old = morning(now - 40 * DAY);
    two_hours_of_heating(store, old).await;

    // the energy cannot be stored: the maintenance fails and deletes no sample
    sqlx::query("DROP TABLE energy_quarter").execute(&raw_database().await).await.unwrap();
    meiertobler_ui::recorder::maintain(&state).await;
    let (raw, aggregates) = store.counts().await.unwrap();
    assert_eq!(raw, 360, "all three series of samples older than the retention stay");
    assert!(aggregates > 0, "the aggregation runs all the same");
    assert!(
        matches!(state.recorder_status.lock().unwrap().last_error, Some(meiertobler_ui::recorder::RecorderError::Database { .. })),
        "the failure is the state of the recorder"
    );
    Store::connect(&url()).await.unwrap();

    // the real maintenance: the old samples leave, their energy stays
    let recent = morning(now - 10 * DAY);
    two_hours_of_heating(store, recent).await;
    meiertobler_ui::recorder::maintain(&state).await;
    assert_eq!(store.counts().await.unwrap().0, 360, "only the three series of samples of ten days ago are left");
    assert!((house_kwh(&state, &cookie, &csrf, old).await - 12.0).abs() < 1e-6, "the energy of 40 days ago stays");

    // a restart with a shorter retention: the samples of ten days ago leave too, their energy stays
    let (again, again_cookie, again_csrf) = restarted(&fake, &[("RECORDER_RAW_RETENTION", "5d")]).await;
    // while a recalculation holds the energy lock, the maintenance waits for nothing and deletes no
    // sample: those of ten days ago stay
    let again_store = again.store.as_ref().unwrap();
    let (recalculated, ()) = tokio::join!(again_store.recalculate_energy(again.operating().timing(), unix_now()), meiertobler_ui::recorder::maintain(&again));
    recalculated.unwrap();
    assert_eq!(again_store.counts().await.unwrap().0, 360, "no sample leaves beside a recalculation");
    meiertobler_ui::recorder::maintain(&again).await;
    assert_eq!(again.store.as_ref().unwrap().counts().await.unwrap().0, 0, "no sample is left");
    assert!((house_kwh(&again, &again_cookie, &again_csrf, recent).await - 12.0).abs() < 1e-6, "the energy of ten days ago stays");
    assert!((house_kwh(&again, &again_cookie, &again_csrf, old).await - 12.0).abs() < 1e-6, "the energy of 40 days ago stays");
    again.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn two_changes_of_the_energy_settings_at_once_log_each_other_in_order() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let price = |p: f64| {
        let mut settings = tariff(None);
        settings["periods"][0]["components"][0]["price"] = json!(p);
        settings
    };
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(price(10.0))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // both changes read the settings in effect while the other one is under way
    let (b, c) = tokio::join!(
        call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(price(11.0))),
        call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(price(12.0))),
    );
    assert_eq!((b.0, c.0), (StatusCode::OK, StatusCode::OK), "{} {}", b.1, c.1);
    let log = energy_log(&state, &cookie, &csrf).await;
    let prices: Vec<&Value> = log.iter().filter(|e| e["setting"] == "period/2026-01-01/component/1/price").collect();
    assert_eq!(prices.len(), 3, "{log:?}");
    // newest first: each change names the value of the change before it as the old one
    assert_eq!(prices[0]["old"], prices[1]["new"], "{log:?}");
    assert_eq!(prices[1]["old"], json!(10.0), "{log:?}");
    assert!(prices[2]["old"].is_null() && prices[2]["new"] == json!(10.0), "{log:?}");
    // the newest value is in effect, in memory and in the database
    let newest = prices[0]["new"].as_f64();
    assert_eq!(Some(store.energy_settings().periods[0].components[0].price), newest);
    assert_eq!(Store::connect(&url()).await.unwrap().energy_settings(), store.energy_settings());
    store.clear().await.unwrap();
}


async fn fake_device() -> smartguard_fake::Fake {
    fake_device_for("recorder").await
}

async fn fake_device_for(username: &str) -> smartguard_fake::Fake {
    start_local(FakeConfig {
        username: username.into(),
        password: "Recorder-Secret-1!".into(),
        tls_name: "4242".into(),
        slow: Duration::from_secs(5),
    })
    .await
    .unwrap()
}

/// The service as `build` makes it from the variables and starts it; no variable gives the
/// recorder a login, so it waits for the first sign-in.
async fn started(fake: &smartguard_fake::Fake, data: &std::path::Path, extra: &[(&str, &str)]) -> Arc<AppState> {
    let mut map: Vec<(String, String)> = vec![
        ("SMARTGUARD_URL".into(), format!("https://127.0.0.1:{}", fake.device_address.port())),
        ("SMARTGUARD_CERT_SHA256".into(), fake.state.leaf_sha256.clone()),
        ("SMARTGUARD_MIN_GAP".into(), "0ms".into()),
        ("DATA_DIR".into(), data.display().to_string()),
    ];
    map.extend(database_variables(None));
    map.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let settings = Settings::from_lookup(|n| map.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone())).unwrap();
    let state = meiertobler_ui::build(settings).await.expect("the service starts");
    meiertobler_ui::spawn_background(state.clone());
    state
}

async fn sign_in(state: &Arc<AppState>, password: &str) -> (StatusCode, String, String) {
    sign_in_as(state, "recorder", password).await
}

async fn sign_in_as(state: &Arc<AppState>, username: &str, password: &str) -> (StatusCode, String, String) {
    let login = Request::post("/api/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "username": username, "password": password }).to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(login).await.unwrap();
    let status = response.status();
    let cookie = response.headers().get(header::SET_COOKIE).and_then(|c| c.to_str().ok()).unwrap_or_default().split(';').next().unwrap().to_owned();
    let body: Value = serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap_or(Value::Null);
    (status, cookie, body["csrf"].as_str().unwrap_or_default().to_owned())
}

/// Waits up to 30 s for the recorder to store samples; the number of raw samples it reached.
async fn recorded(state: &Arc<AppState>, more_than: i64) -> i64 {
    let mut seen = 0;
    for _ in 0..300 {
        seen = state.store.as_ref().unwrap().counts().await.unwrap().0;
        if seen > more_than {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    seen
}

async fn login_state(state: &Arc<AppState>, cookie: &str, csrf: &str) -> Value {
    call(state, cookie, csrf, "GET", "/api/recorder", None).await.1["login"].clone()
}

fn data_directory(name: &str) -> std::path::PathBuf {
    let directory = std::env::temp_dir().join(format!("meiertobler-ui-data-{name}-{}", meiertobler_ui::session::random_token()));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

#[tokio::test]
async fn the_first_sign_in_starts_the_recording_and_the_login_survives_a_restart() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let data = data_directory("first");
    let state = started(&fake, &data, &[]).await;
    assert!(state.store.is_some(), "the database opens with no login for the recorder");
    assert_eq!(state.recorder_login_view()["state"], "waiting");
    assert_eq!(state.store.as_ref().unwrap().counts().await.unwrap().0, 0, "nothing is recorded before a sign-in");

    let (status, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(login_state(&state, &cookie, &csrf).await, json!({ "state": "recording", "user": "recorder", "source": "stored" }));
    let first = recorded(&state, 0).await;
    assert!(first > 0, "the recorder started with the sign-in");

    // the database holds the password only encrypted, and the change log names the user only
    let (user, sealed) = state.store.as_ref().unwrap().recorder_login().await.unwrap().expect("the login is stored");
    assert_eq!(user, "recorder");
    assert!(!sealed.contains("Recorder-Secret-1!"), "{sealed}");
    let log = call(&state, &cookie, &csrf, "GET", "/api/changes?unit=service", None).await.1;
    assert_eq!(log["total"], 1, "{log}");
    // one entry: the user names, and that the password changed, never the password itself
    let entry = &log["entries"][0];
    assert_eq!(entry["setting"], "recorder_login", "{log}");
    assert_eq!(entry["items"][0], json!({ "part": "service", "setting": "recorder_login", "old": null, "new": "recorder", "secret": false }), "{log}");
    assert_eq!(entry["items"][1], json!({ "part": "service", "setting": "recorder_password", "old": null, "new": null, "secret": true }), "{log}");
    assert!(!log.to_string().contains("Recorder-Secret"), "{log}");
    let key = std::fs::read_to_string(data.join("recorder.key")).unwrap();
    assert_eq!(key.trim().len(), 64, "a key of 32 bytes in the data directory");

    // a second sign-in changes nothing while the stored login works
    let (status, ..) = sign_in(&state, "Recorder-Secret-1!").await;
    assert_eq!(status, StatusCode::OK);
    let log = call(&state, &cookie, &csrf, "GET", "/api/changes?unit=service", None).await.1;
    assert_eq!(log["total"], 1, "{log}");

    // the restart: a second service over the same database and data directory records without any sign-in
    let restarted = started(&fake, &data, &[]).await;
    assert_eq!(restarted.recorder_login_view(), json!({ "state": "recording", "user": "recorder", "source": "stored" }));
    let mut round = None;
    for _ in 0..300 {
        round = restarted.recorder_status.lock().unwrap().last_round;
        if round.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(round.is_some(), "the restarted recorder completes a round with nobody signed in");
    restarted.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

#[tokio::test]
async fn a_refused_stored_login_pauses_until_the_next_sign_in_and_can_be_removed() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let data = data_directory("refused");
    // a login stored with the key of this installation, whose password the device does not know
    let vault = meiertobler_ui::vault::Vault::open(&data).unwrap();
    let store = Store::connect(&url()).await.unwrap();
    let sealed = vault.seal("recorder", "an-old-password");
    store.set_recorder_login(unix_now(), None, Some(("recorder", sealed.as_str())), &Actor::device("recorder")).await.unwrap();
    drop(store);
    let state = started(&fake, &data, &[]).await;
    let mut view = state.recorder_login_view();
    for _ in 0..100 {
        if view["state"] == "paused" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        view = state.recorder_login_view();
    }
    assert_eq!(view, json!({ "state": "paused", "user": "recorder", "source": "stored" }), "the device refused the stored login");
    assert_eq!(state.store.as_ref().unwrap().counts().await.unwrap().0, 0);

    let (status, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(login_state(&state, &cookie, &csrf).await["state"], "recording", "the sign-in renewed the login");
    assert!(recorded(&state, 0).await > 0);
    let log = call(&state, &cookie, &csrf, "GET", "/api/changes?unit=service", None).await.1;
    let renewed = &log["entries"][0]["items"];
    assert_eq!((renewed[0]["old"].clone(), renewed[0]["new"].clone(), renewed[1]["secret"].clone()), (json!("recorder"), json!("recorder"), json!(true)), "the same user, a new password: {log}");

    // removing the stored login stops the recording until the next sign-in
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/recorder/login/clear", None).await;
    assert_eq!((status, body["login"]["state"].clone()), (StatusCode::OK, json!("waiting")), "{body}");
    assert!(state.store.as_ref().unwrap().recorder_login().await.unwrap().is_none());
    let (status, body) = call(&state, &cookie, "wrong", "POST", "/api/recorder/login/clear", None).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::FORBIDDEN, json!("csrf")), "{body}");
    state.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

#[tokio::test]
async fn the_recording_goes_on_after_a_logout_an_expired_session_and_a_refused_sign_in() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let data = data_directory("logout");
    let state = started(&fake, &data, &[("RECORDER_INTERVAL", "1s")]).await;
    let (status, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
    assert_eq!(status, StatusCode::OK);
    // the recorder stores a reading on change and at its keepalive, so the rounds are counted, not the samples
    let mut seen = first_round(&state).await.expect("the sign-in started the recording");
    let recording = json!({ "state": "recording", "user": "recorder", "source": "stored" });

    // the logout ends the session and nothing of the recording
    let (status, _) = call(&state, &cookie, &csrf, "POST", "/api/logout", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state.sessions.count(), 0, "nobody is signed in");
    assert_eq!(state.recorder_login_view(), recording);
    assert!(state.store.as_ref().unwrap().recorder_login().await.unwrap().is_some(), "the stored login stays");
    let after = next_round(&state, seen).await;
    assert!(after > seen, "a new round after the logout: {seen} then {after}");
    seen = after;

    // an expired session ends without the recording; the timeout is set below its minimum of the dialog, so the test needs no minute
    let (_, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
    state.sessions.set_timeouts(Some(Duration::from_millis(50)), None);
    tokio::time::sleep(Duration::from_millis(150)).await;
    state.sessions.sweep();
    let (status, body) = call(&state, &cookie, &csrf, "GET", "/api/session", None).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::UNAUTHORIZED, Some("session_expired")), "{body}");
    assert_eq!(state.recorder_login_view(), recording);
    let after = next_round(&state, seen).await;
    assert!(after > seen, "a new round after the expiry: {seen} then {after}");
    seen = after;
    state.sessions.set_timeouts(None, None);

    // a sign-in the SmartGuard refuses changes nothing of the recorder's login
    let (status, ..) = sign_in(&state, "a-wrong-password").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(state.recorder_login_view(), recording);
    let after = next_round(&state, seen).await;
    assert!(after > seen, "a new round after the refused sign-in: {seen} then {after}");
    state.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

/// Waits up to 30 s until the recorder has completed a round later than `after`; the time of the newest round.
async fn next_round(state: &Arc<AppState>, after: i64) -> i64 {
    let mut round = after;
    for _ in 0..300 {
        round = state.recorder_status.lock().unwrap().last_round.unwrap_or(after);
        if round > after {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    round
}

/// Waits up to 30 s until the recorder of the service has completed a round.
async fn first_round(state: &Arc<AppState>) -> Option<i64> {
    let mut round = None;
    for _ in 0..300 {
        round = state.recorder_status.lock().unwrap().last_round;
        if round.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    round
}

#[tokio::test]
async fn a_user_name_of_the_longest_accepted_length_is_stored_and_records_after_a_restart() {
    // the login form accepts 256 bytes; the password is as long as accepted too
    long_user_name("u".repeat(256), "p".repeat(256), "longest").await;
}

#[tokio::test]
async fn a_user_name_of_control_characters_escapes_to_the_widest_change_log_entry() {
    // 256 control characters become 256 * 6 + 2 characters of JSON text in the change log
    long_user_name("\u{1}".repeat(256), "p".repeat(256), "controls").await;
}

async fn long_user_name(user: String, password: String, name: &str) {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = start_local(FakeConfig { username: user.clone(), password: password.clone(), tls_name: "4242".into(), slow: Duration::from_secs(5) }).await.unwrap();
    let data = data_directory(name);
    let state = started(&fake, &data, &[]).await;
    let (status, cookie, csrf) = sign_in_as(&state, &user, &password).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(login_state(&state, &cookie, &csrf).await["state"], "recording");
    assert!(first_round(&state).await.is_some(), "the recorder reads with the 256 byte login");
    let log = call(&state, &cookie, &csrf, "GET", "/api/changes?unit=service", None).await.1;
    assert_eq!(log["total"], 1, "the change log takes the long user name: {log}");

    let restarted = started(&fake, &data, &[]).await;
    assert_eq!(restarted.recorder_login_view()["state"], "recording", "the stored login survives the restart");
    assert_eq!(restarted.recorder_login_view()["user"], json!(user));
    assert!(first_round(&restarted).await.is_some(), "the restarted recorder reads with the stored login");
    restarted.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

#[tokio::test]
async fn a_data_directory_without_a_usable_key_is_reported_and_no_sign_in_claims_recording() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let root = data_directory("unusable");
    let damaged = root.join("damaged");
    std::fs::create_dir(&damaged).unwrap();
    std::fs::write(damaged.join("recorder.key"), "abcd").unwrap();
    let unreadable = root.join("unreadable");
    std::fs::create_dir_all(unreadable.join("recorder.key")).unwrap();
    for (directory, reason) in [(root.join("absent"), "directory_missing"), (damaged, "key_invalid"), (unreadable, "key_unreadable")] {
        // the database opens whatever the key storage is
        let state = started(&fake, &directory, &[]).await;
        assert!(state.store.is_some(), "{reason}: the database opens");
        let expected = json!({ "state": "unavailable", "reason": reason, "user": null, "source": null });
        assert_eq!(state.recorder_login_view(), expected);
        let (status, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
        assert_eq!(status, StatusCode::OK, "{reason}: the sign-in itself works");
        assert_eq!(login_state(&state, &cookie, &csrf).await, expected, "{reason}: the status stays and does not claim recording");
        assert!(state.store.as_ref().unwrap().recorder_login().await.unwrap().is_none(), "{reason}: nothing is stored");
        assert_eq!(state.store.as_ref().unwrap().counts().await.unwrap().0, 0, "{reason}: nothing is recorded");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[tokio::test]
async fn a_stored_login_that_cannot_be_decrypted_is_replaced_by_the_next_sign_in() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let data = data_directory("foreign-key");
    // the key of this installation exists and is valid; the stored login was sealed with another key
    meiertobler_ui::vault::Vault::open(&data).unwrap();
    let store = Store::connect(&url()).await.unwrap();
    let foreign = meiertobler_ui::vault::Vault::with_key(&[9u8; 32]).seal("recorder", "Recorder-Secret-1!");
    store.set_recorder_login(unix_now(), None, Some(("recorder", foreign.as_str())), &Actor::device("recorder")).await.unwrap();
    drop(store);
    let state = started(&fake, &data, &[]).await;
    assert_eq!(state.recorder_login_view()["state"], "waiting", "a valid key and an unreadable login wait for a sign-in");
    let (status, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(login_state(&state, &cookie, &csrf).await["state"], "recording");
    assert!(recorded(&state, 0).await > 0, "the sign-in recovered the recording");
    let (user, sealed) = state.store.as_ref().unwrap().recorder_login().await.unwrap().unwrap();
    let key = std::fs::read_to_string(data.join("recorder.key")).unwrap();
    assert_eq!(user, "recorder");
    assert!(!sealed.is_empty() && sealed != foreign, "the stored login now belongs to the key of this installation: {key:?}");
    state.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

#[tokio::test]
async fn a_database_that_refuses_the_login_row_is_reported_and_the_session_stays() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let data = data_directory("refusing-database");
    let state = started(&fake, &data, &[]).await;
    // the table disappears after the start, so the insert of the sign-in fails
    sqlx::query("DROP TABLE recorder_login").execute(&raw_database().await).await.unwrap();
    let (status, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
    assert_eq!(status, StatusCode::OK, "the sign-in itself works");
    let expected = json!({ "state": "unavailable", "reason": "login_not_stored", "user": null, "source": null });
    assert_eq!(state.recorder_login_view(), expected);
    let (status, session) = call(&state, &cookie, &csrf, "GET", "/api/session", None).await;
    assert_eq!(status, StatusCode::OK, "the session stays: {session}");
    assert!(!state.recorder_login_view().to_string().contains("Recorder-Secret"));
    // the next connection creates the table again
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

#[tokio::test]
async fn a_database_of_a_newer_version_is_refused_before_any_table_or_column_changes() {
    let store = Store::connect(&url()).await.unwrap();
    store.clear().await.unwrap();
    store.insert(5, &[("x".into(), Some(3.5))]).await.unwrap();
    drop(store);
    let database = raw_database().await;
    let postgres = url().starts_with("postgres");
    let widen = if postgres {
        "ALTER TABLE change_log ALTER COLUMN username TYPE VARCHAR(2000)"
    } else {
        "ALTER TABLE change_log MODIFY username VARCHAR(2000) NULL"
    };
    let width = if postgres {
        "SELECT character_maximum_length::bigint FROM information_schema.columns WHERE table_schema = current_schema() AND table_name = 'change_log' AND column_name = 'username'"
    } else {
        "SELECT CAST(character_maximum_length AS SIGNED) FROM information_schema.columns WHERE table_schema = DATABASE() AND table_name = 'change_log' AND column_name = 'username'"
    };
    sqlx::query(widen).execute(&database).await.unwrap();
    let newer = meiertobler_ui::recorder::SCHEMA_VERSION + 1;
    sqlx::query(AssertSqlSafe(format!("UPDATE history_meta SET amount = {newer} WHERE name = 'schema_version'"))).execute(&database).await.unwrap();
    let refused = Store::connect(&url()).await.err().expect("a database of a newer version is refused");
    assert!(refused.message.contains("newer than this program"), "{refused}");
    let read = |sql: &'static str| async move { sqlx::query(sql).fetch_one(&raw_database().await).await.unwrap().get::<i64, _>(0) };
    assert_eq!(read(width).await, 2000, "the column kept its width");
    assert_eq!(read("SELECT COUNT(*) FROM history_raw").await, 1, "the history is still there");
    assert_eq!(read("SELECT amount FROM history_meta WHERE name = 'schema_version'").await, newer, "the version is unchanged");
    // back to the version of this program: the next start sets the width of this program, 1600
    sqlx::query(AssertSqlSafe(format!("UPDATE history_meta SET amount = {} WHERE name = 'schema_version'", meiertobler_ui::recorder::SCHEMA_VERSION)))
        .execute(&database)
        .await
        .unwrap();
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    assert_eq!(read(width).await, 1600);
}

#[tokio::test]
async fn users_with_a_nul_character_or_a_leading_quote_stay_distinct_and_old_rows_read_unchanged() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    // a database from before the column `username_encoding`: the column is gone, and the rows of
    // that time hold their names exactly as stored, among them one that looks like JSON text
    let database = raw_database().await;
    sqlx::query("ALTER TABLE change_log DROP COLUMN username_encoding").execute(&database).await.unwrap();
    for (id, user) in [("00000000000000000001-legacy", "installer"), ("00000000000000000002-legacy", "\"quoted\"")] {
        sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO change_log (change_id, unit, datapoint, setting, changed_at, old_reading, new_reading, origin, username) VALUES ('{id}', 'service', 0, 'RECORDER_INTERVAL', 1, '\"60s\"', '\"30s\"', 'tool', '{user}')"
        )))
        .execute(&database)
        .await
        .unwrap();
    }
    // the next start adds the column and keeps the old rows
    let store = Store::connect(&url()).await.unwrap();
    let users: Vec<String> = vec!["a\u{0}b".to_string(), "a\u{fffd}b".to_string(), "\"quoted\"".to_string(), "\u{1}".repeat(256)];
    for (i, user) in users.iter().enumerate() {
        let sealed = format!("sealed-{i}");
        store.set_recorder_login(10 + i as i64, None, Some((user.as_str(), sealed.as_str())), &Actor::device(user)).await.unwrap();
    }
    let (entries, total) = store.changes(&ChangeFilter { unit: Some("service".into()), ..ChangeFilter::default() }, 0).await.unwrap();
    let mut expected: Vec<String> = users.clone();
    expected.extend(["installer".to_string(), "\"quoted\"".to_string()]);
    expected.sort();
    assert_eq!(total, expected.len() as i64);
    let mut actors: Vec<String> = entries.iter().map(|c| c.username.clone().unwrap()).collect();
    actors.sort();
    assert_eq!(actors, expected, "every actor reads back exactly as stored or as it signed in; both quoted names keep their quotes");
    // a row from before the sign-in and the items were recorded reads as before, a local setting of this tool
    let legacy = entries.iter().find(|c| c.username.as_deref() == Some("installer")).unwrap();
    assert_eq!(
        (legacy.actor.as_str(), legacy.sign_in, legacy.subject.clone(), legacy.items.clone(), legacy.scope, legacy.origin),
        ("installer", None, None, None, Scope::Local, Origin::Tool)
    );
    assert_eq!((legacy.setting.as_deref(), legacy.old.clone(), legacy.new.clone()), (Some("RECORDER_INTERVAL"), Some(json!("60s")), json!("30s")));
    store.clear().await.unwrap();
}

#[tokio::test]
async fn the_view_saved_by_the_overview_is_one_entry_its_layout_only_for_its_owner_and_the_visits_none() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let view = |level: &str, layout: Value| json!({ "level": level, "layout": layout });
    let entries = |state: Arc<AppState>, cookie: String, csrf: String| async move { call(&state, &cookie, &csrf, "GET", "/api/changes?scope=local", None).await.1 };
    // what the overview keeps by itself writes no entry: the visits, the format, a level never chosen
    let (status, _) = call(&state, &cookie, &csrf, "POST", "/api/view", Some(view("standard", json!({ "version": 1, "visits": 1 })))).await;
    assert_eq!(status, StatusCode::OK);
    call(&state, &cookie, &csrf, "POST", "/api/view", Some(view("standard", json!({ "version": 1, "visits": 2, "series_off": { "outdoor": ["controller/1115"] } })))).await;
    assert_eq!(entries(state.clone(), cookie.clone(), csrf.clone()).await["total"], 0, "visits and chart switches alone are no entry");
    assert_eq!(state.store.as_ref().unwrap().user_view("device:recorder").await.unwrap().map(|v| v.layout.contains("\"visits\":2")), Some(true), "but they are stored");
    // Values and charts share one order. Moving cards and hiding one is a single layout change.
    let arranged = json!({ "version": 3, "visits": 2, "hidden": ["outdoor"],
        "order": {"dashboard": ["chart:outdoor", "grid", "value:1/1/5003"]} });
    let (saved, body) = call(&state, &cookie, &csrf, "POST", "/api/view", Some(view("standard", arranged.clone()))).await;
    assert_eq!(saved, StatusCode::OK, "{body}");
    let (read, reloaded) = call(&state, &cookie, &csrf, "GET", "/api/view", None).await;
    assert_eq!(read, StatusCode::OK, "{reloaded}");
    assert_eq!(reloaded["layout"], arranged, "all card types and their positions survive a reload");
    call(&state, &cookie, &csrf, "POST", "/api/view", Some(view("expert", arranged.clone()))).await;
    let log = entries(state.clone(), cookie.clone(), csrf.clone()).await;
    assert_eq!(log["total"], 2, "{log}");
    assert_eq!(log["entries"][0]["items"], json!([{ "part": "view", "setting": "level", "old": "standard", "new": "expert", "secret": false }]), "{log}");
    assert_eq!(log["entries"][1]["items"][0]["setting"], "layout", "{log}");
    assert_eq!(log["entries"][1]["items"][0]["new"], arranged, "the owner reads his overview: {log}");
    // another user reads only that the overview changed
    let other = state.sessions.create_for(recorder_login(), 42424242, "Anna Muster".into(), Some("other-subject".into()), None, false);
    let theirs = entries(state.clone(), format!("sid={}", other.id), other.csrf.clone()).await;
    assert_eq!(theirs["entries"][1]["items"][0], json!({ "part": "view", "setting": "layout", "old": null, "new": null, "secret": true }), "{theirs}");
    assert_eq!(theirs["entries"][0]["items"][0]["new"], "expert", "the level stays readable");
    // the newest entry of the part answers the same way: the layout for its owner, masked for the other
    call(&state, &cookie, &csrf, "POST", "/api/view", Some(view("expert", json!({ "version": 1, "visits": 2, "hidden": ["outdoor", "grid"] })))).await;
    let latest = |cookie: String, csrf: String| {
        let state = state.clone();
        async move { call(&state, &cookie, &csrf, "GET", "/api/changes/latest?unit=settings", None).await }
    };
    let (status, own) = latest(cookie.clone(), csrf.clone()).await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert_eq!(own["entries"][0]["items"][0]["new"]["hidden"], json!(["outdoor", "grid"]), "the owner reads his overview: {own}");
    let (status, other_latest) = latest(format!("sid={}", other.id), other.csrf.clone()).await;
    assert_eq!(status, StatusCode::OK, "{other_latest}");
    assert_eq!(other_latest["entries"][0]["items"][0], json!({ "part": "view", "setting": "layout", "old": null, "new": null, "secret": true }), "{other_latest}");
    assert!(!other_latest.to_string().contains("grid"), "no part of the overview reaches the other user: {other_latest}");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_change_of_this_tool_without_a_stored_user_is_no_change_from_outside() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    sqlx::query(
        "INSERT INTO change_log (change_id, unit, datapoint, changed_at, old_reading, new_reading, origin) VALUES ('00000000000000000001-nouser', '1/1', 5201, 1, '20.0', '21.0', 'tool')",
    )
    .execute(&raw_database().await)
    .await
    .unwrap();
    let (_, log) = call(&state, &cookie, &csrf, "GET", "/api/changes", None).await;
    let entry = &log["entries"][0];
    assert_eq!((entry["origin"].as_str(), entry["actor"].as_str(), entry["username"].clone(), entry["scope"].as_str()), (Some("tool"), Some(""), Value::Null, Some("device")), "{log}");
    assert_eq!(call(&state, &cookie, &csrf, "GET", "/api/changes?origin=outside", None).await.1["total"], 0);
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_save_the_database_fails_part_way_leaves_every_setting_as_it_was() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    // the table of the energy settings is gone: the save fails after the operating values were written in its transaction
    sqlx::query("DROP TABLE energy_settings").execute(&raw_database().await).await.unwrap();
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/settings", Some(json!({ "operating": { "HISTORY_MAX_POINTS": "600" }, "energy": tariff(None) }))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let store = state.store.as_ref().unwrap();
    assert!(store.dialog_values().await.unwrap().is_empty(), "the operating value is rolled back with the transaction");
    assert_eq!(state.operating().history_max_points, 1000, "and not in effect");
    assert_eq!(store.energy_settings(), meiertobler_ui::energy::EnergySettings::default());
    assert_eq!(store.changes(&ChangeFilter::default(), 0).await.unwrap().1, 0, "no entry");
    // the next start creates the table again
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn docker_secrets_exclude_the_stored_login() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let data = data_directory("secrets");
    let user_file = data.join("username");
    let password_file = data.join("password");
    std::fs::write(&user_file, "recorder\n").unwrap();
    std::fs::write(&password_file, "Recorder-Secret-1!\n").unwrap();
    let state = started(
        &fake,
        &data,
        &[("SMARTGUARD_USERNAME_FILE", user_file.to_str().unwrap()), ("SMARTGUARD_PASSWORD_FILE", password_file.to_str().unwrap())],
    )
    .await;
    assert!(recorded(&state, 0).await > 0, "the secrets start the recording at once");
    let (status, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(login_state(&state, &cookie, &csrf).await, json!({ "state": "recording", "user": "recorder", "source": "secrets" }));
    assert!(state.store.as_ref().unwrap().recorder_login().await.unwrap().is_none(), "no sign-in is stored beside the secrets");
    assert!(!data.join("recorder.key").exists(), "no key is made where the secrets give the login");
    state.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

#[tokio::test]
async fn the_secret_file_login_records_without_a_writable_data_directory() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let secrets = data_directory("secrets-only");
    let user_file = secrets.join("username");
    let password_file = secrets.join("password");
    std::fs::write(&user_file, "recorder\n").unwrap();
    std::fs::write(&password_file, "Recorder-Secret-1!\n").unwrap();
    // a path below a regular file: no directory can exist or be created there
    let unwritable = user_file.join("data");
    let state = started(
        &fake,
        &unwritable,
        &[("SMARTGUARD_USERNAME_FILE", user_file.to_str().unwrap()), ("SMARTGUARD_PASSWORD_FILE", password_file.to_str().unwrap())],
    )
    .await;
    assert!(state.vault.is_none() && state.vault_problem.is_none(), "the key of the data directory is never opened beside the secrets");
    assert!(recorded(&state, 0).await > 0, "the service starts and records");
    assert!(!unwritable.exists());
    state.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&secrets).unwrap();
}

#[tokio::test]
async fn with_metrics_the_recorder_stores_the_fault_inputs_and_setpoints_and_reports_its_write() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let data = data_directory("metrics");
    let (user_file, password_file, token_file) = (data.join("username"), data.join("password"), data.join("token"));
    std::fs::write(&user_file, "recorder\n").unwrap();
    std::fs::write(&password_file, "Recorder-Secret-1!\n").unwrap();
    std::fs::write(&token_file, "Metrics-Token-7391\n").unwrap();
    let state = started(
        &fake,
        &data,
        &[
            ("SMARTGUARD_USERNAME_FILE", user_file.to_str().unwrap()),
            ("SMARTGUARD_PASSWORD_FILE", password_file.to_str().unwrap()),
            ("METRICS_PORT", "8619"),
            ("METRICS_TOKEN_FILE", token_file.to_str().unwrap()),
        ],
    )
    .await;
    assert!(recorded(&state, 0).await > 0, "the recorder stores its first round");
    let database = raw_database().await;
    for series in ["controller/1004", "controller/1005", "controller/1006", "1007/1/1026"] {
        let stored: i64 = sqlx::query(AssertSqlSafe(format!("SELECT COUNT(*) FROM history_raw WHERE series = '{series}'"))).fetch_one(&database).await.unwrap().get(0);
        assert!(stored > 0, "{series} is stored in the history");
    }
    // the write time is noted right after the commit the count above saw; up to 30 s on a loaded machine
    let mut text = String::new();
    let mut write = None;
    for _ in 0..300 {
        let request = Request::get("/metrics").header(header::AUTHORIZATION, "Bearer Metrics-Token-7391").body(Body::empty()).unwrap();
        let response = meiertobler_ui::metrics::router(state.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        text = String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
        write = text.lines().find_map(|l| l.strip_prefix("meiertobler_recorder_last_write_timestamp_seconds ")).and_then(|v| v.parse::<i64>().ok());
        if write.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(write.is_some_and(|t| t > 0), "the database accepted a round:\n{text}");
    assert!(text.lines().any(|l| l == "meiertobler_recorder_errors_total{source=\"database\"} 0"), "{text}");
    state.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

#[tokio::test]
async fn a_database_of_version_1_0_0_opens_with_its_history() {
    let database = raw_database().await;
    for table in ["change_log", "settings_history", "operating_settings", "history_meta", "history_raw", "history_aggregate", "recorder_timing", "energy_quarter", "energy_settings"] {
        sqlx::query(AssertSqlSafe(format!("DROP TABLE IF EXISTS {table}"))).execute(&database).await.unwrap();
    }
    // the schema and data 1.0.0 leaves behind
    for statement in [
        "CREATE TABLE history_raw (series VARCHAR(64) NOT NULL, t BIGINT NOT NULL, v DOUBLE PRECISION, PRIMARY KEY (series, t))",
        "CREATE TABLE history_aggregate (series VARCHAR(64) NOT NULL, bucket BIGINT NOT NULL, vmin DOUBLE PRECISION, vavg DOUBLE PRECISION, vmax DOUBLE PRECISION, n BIGINT NOT NULL, PRIMARY KEY (series, bucket))",
        "CREATE TABLE history_meta (name VARCHAR(64) NOT NULL PRIMARY KEY, amount BIGINT NOT NULL)",
        "INSERT INTO history_meta (name, amount) VALUES ('schema_version', 1), ('aggregated_until', 0)",
        "INSERT INTO history_raw (series, t, v) VALUES ('controller/1115', 1000, 4.5), ('controller/1115', 1060, 5.0)",
        "INSERT INTO history_aggregate (series, bucket, vmin, vavg, vmax, n) VALUES ('controller/1115', 0, 3.0, 4.25, 6.0, 10)",
    ] {
        sqlx::query(statement).execute(&database).await.unwrap();
    }
    let store = Store::connect(&url()).await.expect("a 1.0.0 database opens");
    let history = store.history(&["controller/1115".into()], 0, 2000, 2000, None, 1000, &EVERY_ROUND).await.unwrap();
    let values: Vec<Option<f64>> = history.series["controller/1115"].iter().map(|p| p.v).collect();
    assert_eq!(values, vec![Some(4.5), Some(5.0)], "the history of 1.0.0 stays");
    let version: i64 = sqlx::query("SELECT amount FROM history_meta WHERE name = 'schema_version'").fetch_one(&database).await.unwrap().get(0);
    assert_eq!(version, meiertobler_ui::recorder::SCHEMA_VERSION);
    let old = sqlx::query("SELECT vmin, vavg, vmax, n, coverage_runs FROM history_aggregate WHERE bucket = 0")
        .fetch_one(&database).await.unwrap();
    assert_eq!((old.get::<f64, _>(0), old.get::<f64, _>(1), old.get::<f64, _>(2), old.get::<i64, _>(3)), (3.0, 4.25, 6.0, 10));
    assert!(old.get::<Option<String>, _>(4).is_none(), "version 1 recorded no sub-quarter coverage");
    assert!(store.observe_setting(100, "1/1", 5201, &json!(20.0)).await.unwrap().is_none(), "the settings history of 1.0.1 works");
    store.save_settings(100, &dialog_save(&[("RECORDER_INTERVAL", Some("10s"), "60s", "10s")]), &Actor::device("recorder")).await.unwrap();
    assert_eq!(store.changes(&ChangeFilter::default(), 0).await.unwrap().1, 1, "the change log works");
    // the samples of 1.0.0 were stored every round; the timing of the recorder applies after them
    store.insert_changed(3000, &[("controller/1115".into(), Some(5.0))], &TIMING).await.unwrap();
    let timings = Store::connect(&url()).await.unwrap().timings(TIMING);
    assert_eq!((timings.at(1000), timings.at(3000)), (Timing { interval: 60, keepalive: 60 }, TIMING));
    store.clear().await.unwrap();
}

/// The times of the stored samples of one series.
async fn stored_times(series: &str) -> Vec<i64> {
    sqlx::query(AssertSqlSafe(format!("SELECT t FROM history_raw WHERE series = '{series}' ORDER BY t")))
        .fetch_all(&raw_database().await)
        .await
        .unwrap()
        .iter()
        .map(|r| r.get::<i64, _>(0))
        .collect()
}

#[tokio::test]
async fn equal_readings_are_stored_once_and_again_after_the_keepalive() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let start = 300 * DAY;
    let five_minutes = Timing { interval: 60, keepalive: 300 };
    let reading = |v: Option<f64>| vec![("k".to_owned(), v)];
    let mut written = 0;
    for i in 0..10 {
        written += store.insert_changed(start + i * 60, &reading(Some(4.0)), &five_minutes).await.unwrap();
    }
    assert_eq!(written, 2, "ten equal readings: the first, and the one a keepalive later");
    assert_eq!(stored_times("k").await, vec![start, start + 300]);
    assert_eq!(store.insert_changed(start + 600, &reading(Some(5.0)), &five_minutes).await.unwrap(), 1, "a change is stored at once");
    assert_eq!(store.insert_changed(start + 660, &reading(None), &five_minutes).await.unwrap(), 1, "a missing value is a change");
    assert_eq!(store.insert_changed(start + 720, &reading(None), &five_minutes).await.unwrap(), 0, "and stays one");
    assert_eq!(store.insert_changed(start + 780, &reading(Some(5.0)), &five_minutes).await.unwrap(), 1, "the value after it is a change again");
    assert_eq!(stored_times("k").await, vec![start, start + 300, start + 600, start + 660, start + 780]);
    store.clear().await.unwrap();
}

#[tokio::test]
async fn a_restart_compares_the_readings_with_the_values_stored_before_it() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let start = 310 * DAY;
    let round = |a: f64| vec![("a".to_owned(), Some(a)), ("b".to_owned(), None)];
    assert_eq!(store.insert_changed(start, &round(1.0), &TIMING).await.unwrap(), 2);
    assert_eq!(store.insert_changed(start + 60, &round(2.0), &TIMING).await.unwrap(), 1);
    drop(store);
    let again = Store::connect(&url()).await.expect("database again");
    assert_eq!(again.insert_changed(start + 120, &round(2.0), &TIMING).await.unwrap(), 0, "the values and the timing stored before the restart are known");
    assert_eq!(again.insert_changed(start + 180, &round(3.0), &TIMING).await.unwrap(), 1, "a change after the restart is stored");
    // a round a minute; the keepalive counts from the samples stored before the restart: b at the start, a at start + 180
    let mut written = 0;
    for t in (start + 240..=start + 900).step_by(60) {
        written += again.insert_changed(t, &round(3.0), &TIMING).await.unwrap();
    }
    assert_eq!(written, 1, "b a keepalive after its sample");
    assert_eq!(stored_times("b").await, vec![start, start + 900]);
    assert_eq!(stored_times("a").await, vec![start, start + 60, start + 180]);
    // a changed keepalive is recorded with its time and stores every series once more
    let hour = Timing { interval: 60, keepalive: 3600 };
    assert_eq!(again.insert_changed(start + 960, &round(3.0), &hour).await.unwrap(), 2);
    let reopened = Store::connect(&url()).await.expect("database again");
    assert_eq!(reopened.timings(EVERY_ROUND), Timings::new(vec![(start, TIMING), (start + 960, hour)], EVERY_ROUND));
    again.clear().await.unwrap();
    assert_eq!(again.insert_changed(start + 1020, &round(3.0), &TIMING).await.unwrap(), 2, "after emptying the history every series is new");
    again.clear().await.unwrap();
}

#[tokio::test]
async fn a_bucket_without_a_stored_sample_gets_the_value_held_into_it() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let start = 330 * DAY;
    let half_hour = Timing { interval: 60, keepalive: 1800 };
    // a reading a minute for 100 minutes: 20 for 40 minutes, then 22
    for i in 0..100 {
        let value = if i < 40 { 20.0 } else { 22.0 };
        store.insert_changed(start + i * 60, &[("h".into(), Some(value))], &half_hour).await.unwrap();
    }
    assert_eq!(stored_times("h").await, vec![start, start + 1800, start + 2400, start + 4200], "the first reading, the keepalives and the change");
    // the recorder still runs: half a minute after the last reading
    let now = start + 6000 + 30;

    // the raw view has a point every minute, as when every reading was stored, up to the present
    let raw = store.history(&["h".into()], start, now, now, None, 1000, &half_hour).await.unwrap();
    assert_eq!(raw.resolution, Resolution::Raw);
    let points: Vec<(i64, Option<f64>)> = raw.series["h"].iter().map(|p| (p.t - start, p.v)).collect();
    let every_minute: Vec<(i64, Option<f64>)> = (0..=6000).step_by(60).map(|t| (t, Some(if t < 2400 { 20.0 } else { 22.0 }))).collect();
    assert_eq!(points, every_minute);

    // the second and the fourth quarter hour hold a value without a stored sample; the quarter
    // hours from the last 31 minutes, in which a sample may still hold on, are not stored yet
    store.maintain(now, None, None, half_hour).await.unwrap();
    let h = store.history(&["h".into()], start - 3 * DAY, now, now, None, 1000, &half_hour).await.unwrap();
    assert_eq!(h.resolution, Resolution::Aggregate);
    let buckets: Vec<(i64, Option<f64>, Option<f64>, Option<f64>)> = h.series["h"].iter().map(|p| (p.t - start - BUCKET / 2, p.min, p.v, p.max)).collect();
    let mixed = (20.0 * 600.0 + 22.0 * 300.0) / 900.0;
    assert_eq!(buckets.len(), 7, "four stored quarter hours and three from the raw samples: {buckets:?}");
    assert_eq!(buckets[0], (0, Some(20.0), Some(20.0), Some(20.0)));
    assert_eq!(buckets[1], (900, Some(20.0), Some(20.0), Some(20.0)));
    assert_eq!((buckets[2].0, buckets[2].1, buckets[2].3), (1800, Some(20.0), Some(22.0)));
    assert!((buckets[2].2.unwrap() - mixed).abs() < 1e-9, "the average weighs each value by its time: {buckets:?}");
    assert_eq!(buckets[3], (2700, Some(22.0), Some(22.0), Some(22.0)));
    for (i, bucket) in buckets.iter().enumerate().skip(4).take(2) {
        assert_eq!(*bucket, (900 * i as i64, Some(22.0), Some(22.0), Some(22.0)), "the value held into the newest quarter hours");
    }
    assert_eq!(buckets[6], ((5400 + 6030) / 2 - BUCKET / 2, Some(22.0), Some(22.0), Some(22.0)),
               "the open quarter is shown in the middle of its recorded portion");
    let counts: Vec<(i64, i64)> = sqlx::query("SELECT bucket, n FROM history_aggregate WHERE series = 'h' ORDER BY bucket")
        .fetch_all(&raw_database().await)
        .await
        .unwrap()
        .iter()
        .map(|r| (r.get::<i64, _>(0) - start, r.get::<i64, _>(1)))
        .collect();
    assert_eq!(counts, vec![(0, 1), (900, 0), (1800, 2), (2700, 0)], "n counts the stored values");
    store.clear().await.unwrap();
}

/// The stored buckets up to the settled time and the report of the local day `day` at `now`.
async fn energy_at(store: &Store, now: i64, day: i64) -> meiertobler_ui::energy::Report {
    store.advance_energy(now, TIMING).await.unwrap();
    store.energy_report(day, day, meiertobler_ui::energy::Step::Hour, now, TIMING, &[]).await.unwrap()
}

#[tokio::test]
async fn a_completed_pause_survives_retention_and_weights_raw_and_stored_intervals_equally() {
    let store = Store::connect(&url()).await.unwrap();
    store.clear().await.unwrap();
    let first = 330 * DAY;
    let heating = |power, temp1, temp2| vec![
        ("1007/1/1049".into(), Some(power)), ("1/1/5003".into(), Some(1.0)), ("1/2/5003".into(), Some(1.0)),
        ("1/1/1001".into(), Some(temp1)), ("1/2/1001".into(), Some(temp2)),
    ];
    for i in 0..20 {
        let duration = (i - 4_i64).clamp(0, 10) as f64;
        let power = if (4..14).contains(&i) { 0.0 } else { 6.0 };
        store.insert(first + 60 * i, &heating(power, 40.0 - 0.2 * duration, 30.0 - 0.1 * duration)).await.unwrap();
    }
    // Run normal maintenance after the calibration readings have aged past retention.
    let live = first + 3 * DAY;
    store.maintain(live, Some(days(1)), None, TIMING).await.unwrap();
    assert!(store.energy_samples(&["1/1/1001".into()], first, live).await.unwrap().is_empty());
    let archived = sqlx::query("SELECT t, a, b FROM energy_pause ORDER BY t").fetch_all(&raw_database().await).await.unwrap();
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].get::<i64, _>(0), first + 14 * 60);
    assert!((archived[0].get::<f64, _>(1) - 12.0).abs() < 1e-8);
    assert!((archived[0].get::<f64, _>(2) - 6.0).abs() < 1e-8);
    for i in 0..60 {
        store.insert(live + 60 * i, &heating(6.0, 40.0, 30.0)).await.unwrap();
    }
    let end = live + 3600;
    for now in [end, end + 3 * 3600] {
        store.advance_energy(now, TIMING).await.unwrap();
        for offset in [0, 7 * 60] {
            let report = store.energy_report_window(live + offset..end, meiertobler_ui::energy::Step::Hour, now, TIMING, &[]).await.unwrap();
            let hours = (3600 - offset) as f64 / 3600.0;
            assert!((report.total.consumers["circuit_1_1"].kwh - 4.0 * hours).abs() < 1e-8);
            assert!((report.total.consumers["circuit_1_2"].kwh - 2.0 * hours).abs() < 1e-8);
            assert!((report.total.kwh - 6.0 * hours).abs() < 1e-8);
        }
    }
    store.clear().await.unwrap();
}

#[tokio::test]
async fn a_rolling_energy_gap_uses_the_earlier_swiss_hour_before_and_after_archiving() {
    use meiertobler_ui::energy::{Step, zurich};

    let store = Store::connect(&url()).await.unwrap();
    store.clear().await.unwrap();
    let hour = 3600;
    let day = zurich::parse_date("2026-10-26").unwrap();
    let missing = zurich::midnight(day) + 7 * hour;
    let previous = zurich::midnight(day - 7) + 7 * hour;
    let measured = missing + hour;
    let measured_zero = measured + hour;
    let now = measured_zero + 2 * hour;
    // 07:00 local time one week earlier precedes the winter-time change. The same UTC hour has a different reading.
    assert_eq!(missing - (previous + hour), 7 * DAY);
    for (start, power) in [(previous, 6.0), (previous + hour, 10.0), (previous + 2 * hour, 7.0), (measured, 9.0), (measured_zero, 0.0)] {
        for elapsed in (0..hour).step_by(60) {
            store.insert(start + elapsed, &[("1007/1/1049".into(), Some(power)), ("1007/1/1154".into(), Some(4.0))]).await.unwrap();
        }
        if start == previous + 2 * hour || start == measured_zero {
            store.insert(start + hour, &[("1007/1/1049".into(), None)]).await.unwrap();
        }
    }
    assert_eq!(store.energy_until().await.unwrap(), None);
    for archived in [false, true] {
        if archived {
            store.advance_energy(now, TIMING).await.unwrap();
            assert!(store.energy_until().await.unwrap().is_some());
        }
        let report = store.energy_report_window(now - DAY..now, Step::Hour, now, TIMING, &[]).await.unwrap();
        let gap = report.rows.iter().find(|row| row.start == missing).unwrap();
        assert_eq!((gap.kwh, gap.covered, gap.projected_seconds), (0.0, 0, hour));
        assert!((gap.projected_kwh - 6.0).abs() < 1e-8, "archived: {archived}, gap: {gap:?}");
        let observed = report.rows.iter().find(|row| row.start == measured).unwrap();
        assert!((observed.kwh - 9.0).abs() < 1e-8);
        assert_eq!((observed.covered, observed.projected_seconds), (hour, 0));
        let zero = report.rows.iter().find(|row| row.start == measured_zero).unwrap();
        assert_eq!((zero.kwh, zero.covered, zero.projected_kwh, zero.projected_seconds), (0.0, hour, 0.0, 0));
    }
    store.clear().await.unwrap();
}

#[tokio::test]
async fn the_energy_of_samples_stored_on_change_equals_that_of_every_reading() {
    use meiertobler_ui::energy::zurich::{local_day, midnight};
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let start = midnight(local_day(320 * DAY)) + 10 * 3600;
    // two hours of readings a minute: 6 kW for 50 minutes, nothing for 20, then 3 kW; circuit 50
    // heats throughout, circuit 60 cools from the second hour on
    let rounds: Vec<(i64, Vec<(String, Option<f64>)>)> = (0..120)
        .map(|i| {
            let power = if i < 50 { 6.0 } else if i < 70 { 0.0 } else { 3.0 };
            let circuit_60 = if i < 60 { 0.0 } else { 2.0 };
            (start + i * 60, vec![("1007/1/1049".to_owned(), Some(power)), ("1/1/5003".to_owned(), Some(1.0)), ("1/2/5003".to_owned(), Some(circuit_60))])
        })
        .collect();
    // the recorder still runs: the report is asked a minute after the last reading
    let now = start + 2 * 3600;
    let day = local_day(start);
    for (t, round) in &rounds {
        store.insert(*t, round).await.unwrap();
    }
    let every = energy_at(&store, now, day).await;
    store.clear().await.unwrap();
    let mut written = 0;
    for (t, round) in &rounds {
        written += store.insert_changed(*t, round, &TIMING).await.unwrap();
    }
    // power: 6 kW at 0, 15, 30, 45 minutes, 0 at 50 and 65, 3 kW at 70, 85, 100, 115; each circuit every 15 minutes
    assert_eq!(written, 26, "only changes and keepalives are stored");
    let held = energy_at(&store, now, day).await;
    let kwh = |row: &meiertobler_ui::energy::ReportRow, consumer: &str| row.consumers.get(consumer).map_or(0.0, |c| c.kwh);
    let projected = |row: &meiertobler_ui::energy::ReportRow, consumer: &str| row.consumers.get(consumer).map_or(0.0, |c| c.projected_kwh);
    // The first 50 minutes identify circuit 50. Its confirmed measurements supply the comparison
    // for the later unresolved interval and the same report's projection.
    assert!((every.total.kwh - 7.5).abs() < 1e-6, "{:?}", every.total);
    assert!((kwh(&every.total, "circuit_1_1") - 7.5).abs() < 1e-6, "{:?}", every.total);
    for consumer in ["circuit_1_2", "heating", "cooling", "other"] {
        assert!(kwh(&every.total, consumer).abs() < 1e-6, "{consumer}: {:?}", every.total);
    }
    assert!(every.total.projected_kwh > 27.5);
    assert!(!every.total.has_unknown_pump_use(true));
    assert!((projected(&every.total, "circuit_1_1") - every.total.projected_kwh).abs() < 1e-6);
    assert_eq!(every.rows.len(), held.rows.len());
    for (a, b) in every.rows.iter().chain([&every.total]).zip(held.rows.iter().chain([&held.total])) {
        assert_eq!((a.seconds, a.covered), (b.seconds, b.covered), "the same coverage");
        assert!((a.projected_chf - b.projected_chf).abs() < 1e-9);
        for consumer in ["circuit_1_1", "circuit_1_2", "circuit_1_3", "heating", "hot_water", "pool", "cooling", "other"] {
            assert!((kwh(a, consumer) - kwh(b, consumer)).abs() < 1e-9, "{consumer}: {} against {}", kwh(a, consumer), kwh(b, consumer));
            assert!((projected(a, consumer) - projected(b, consumer)).abs() < 1e-9, "{consumer}: {} against {}", projected(a, consumer), projected(b, consumer));
        }
    }
    store.clear().await.unwrap();
}

#[tokio::test]
async fn with_a_reading_a_day_no_bucket_after_the_settled_time_becomes_final() {
    use meiertobler_ui::energy::Consumer;
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let daily = Timing { interval: DAY, keepalive: 900 };
    let start = 340 * DAY;
    let heating = |kw: f64| vec![("1007/1/1049".to_owned(), Some(kw)), ("1/1/5003".to_owned(), Some(1.0)), ("1/2/5003".to_owned(), Some(0.0))];
    store.insert(start, &heating(6.0)).await.unwrap();
    // the maintenance an hour after the first reading, with a raw retention of a day
    let first = start + 3600;
    store.maintain(first, Some(days(1)), None, daily).await.unwrap();
    let until = store.energy_until().await.unwrap().expect("the watermark is set");
    assert!(until <= first - daily.hold(), "no bucket a later reading may reach is final: {until}");
    // the next reading arrives a day later and still counts
    store.insert(start + DAY, &heating(3.0)).await.unwrap();
    let later = start + 4 * DAY;
    store.maintain(later, Some(days(1)), None, daily).await.unwrap();
    store.advance_energy(later, daily).await.unwrap();
    assert!(store.energy_until().await.unwrap().unwrap() <= later, "no bucket after the present is final");
    let rows = store.energy_rows(start - DAY, start + 3 * DAY).await.unwrap();
    let kwh = |from: i64, to: i64| rows.iter().filter(|r| r.bucket >= from && r.bucket < to && r.consumer == Consumer::Circuit1).map(|r| r.amount).sum::<f64>();
    assert!((kwh(start, start + DAY) - 144.0).abs() < 1e-6, "the first reading holds until the second: {}", kwh(start, start + DAY));
    assert!((kwh(start + DAY, start + 2 * DAY) - 72.0).abs() < 1e-6, "the second reading holds one interval: {}", kwh(start + DAY, start + 2 * DAY));
    store.clear().await.unwrap();
}

#[tokio::test]
async fn changing_the_hot_water_rise_rebuilds_retained_compressor_pauses() {
    use meiertobler_ui::energy::Consumer;
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let now = unix_now();
    let start = (now - 4 * 3600).div_euclid(BUCKET) * BUCKET;
    for minute in 0_i64..=60 {
        let pause = (4..14).contains(&minute);
        let elapsed = (minute - 4).clamp(0, 10) as f64;
        store.insert(start + minute * 60, &[
            ("1007/1/1049".into(), Some(if pause { 0. } else { 6. })),
            ("1/1/5003".into(), Some(1.)), ("1/2/5003".into(), Some(1.)),
            ("1/1/1001".into(), Some(45. - 0.2 * elapsed)), ("1/2/1001".into(), Some(35. - 0.1 * elapsed)),
            ("3/1/1001".into(), Some(40. + 0.04 * elapsed)),
        ]).await.unwrap();
    }
    store.advance_energy(now, EVERY_ROUND).await.unwrap();
    let db = sqlx::AnyPool::connect(&url()).await.unwrap();
    let pause_end = start + 14 * 60;
    assert_eq!(sqlx::query("SELECT t FROM energy_pause").fetch_one(&db).await.unwrap().get::<i64, _>(0), pause_end);
    // This pause has no remaining raw readings. Its two equal rates must survive.
    let older = start - DAY;
    statement(&db, &format!("INSERT INTO energy_pause (t, a, b, c) VALUES ({older}, 1, 1, NULL)")).await;
    let mut settings = tariff(None);
    settings["assignment"]["hot_water_rise"] = json!(2.0);
    let (status, response) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(settings)).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    tokio::time::timeout(Duration::from_secs(30), async {
        while store.energy.recalculating.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    assert_eq!(count_of(&db, "energy_pause").await, 1);
    assert_eq!(sqlx::query("SELECT t FROM energy_pause").fetch_one(&db).await.unwrap().get::<i64, _>(0), older);
    let rows = store.energy_rows(start + 1800, start + 2700).await.unwrap();
    for circuit in [Consumer::Circuit1, Consumer::Circuit2] {
        let amount: f64 = rows.iter().filter(|r| r.consumer == circuit).map(|r| r.amount).sum();
        assert!((amount - 0.75).abs() < 1e-8, "{circuit:?}: {amount}");
    }
    store.clear().await.unwrap();
}

#[tokio::test]
async fn a_recalculation_waits_until_the_raw_retention_has_deleted_the_samples_whose_energy_it_stored() {
    use meiertobler_ui::energy::Consumer;
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let now = 400 * DAY;
    let old = now - 40 * DAY + 10 * 3600;
    two_hours_of_heating(&store, old).await;
    two_hours_of_heating(&store, now - 10 * DAY + 10 * 3600).await;
    let deletion = store.prepare_raw_deletion(now, now - 30 * DAY, TIMING).await.unwrap().expect("no other run holds the energy lock");
    assert!(deletion.before > old + 2 * 3600 && deletion.before <= now - 30 * DAY, "the samples of 40 days ago may leave");
    let stored = store.energy_rows(old - DAY, old + DAY).await.unwrap();
    let heating: f64 = stored.iter().filter(|r| r.consumer == Consumer::Circuit1).map(|r| r.amount).sum();
    assert!((heating - 12.0).abs() < 1e-6, "{heating}");
    // a recalculation that starts between storing the energy and deleting the samples waits
    let recalculation = store.recalculate_energy(TIMING, now);
    tokio::pin!(recalculation);
    assert!(tokio::time::timeout(Duration::from_millis(300), &mut recalculation).await.is_err(), "the recalculation waits for the deletion");
    store.finish_maintenance(now, Ok(Some(deletion)), None, TIMING).await.unwrap();
    assert_eq!(store.counts().await.unwrap().0, 360, "the three series of samples of 40 days ago left, those of 10 days ago stay");
    recalculation.await.unwrap();
    assert_eq!(store.energy_rows(old - DAY, old + DAY).await.unwrap(), stored, "the energy of the deleted samples stays");
    store.clear().await.unwrap();
}

fn near(value: &Value, expected: f64) -> bool {
    (value.as_f64().unwrap_or(f64::NAN) - expected).abs() < 1e-6
}

/// The energy report of the local days `from` to `to` through the interface.
async fn energy_report(state: &Arc<AppState>, cookie: &str, csrf: &str, from: i64, to: i64) -> Value {
    use meiertobler_ui::energy::zurich::format_date;
    let uri = format!("/api/energy/report?from={}&to={}&step=day", format_date(from), format_date(to));
    let (status, body) = call(state, cookie, csrf, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["report"].clone()
}

#[tokio::test]
async fn the_circuits_get_their_energy_and_the_time_between_the_recordings_a_projection() {
    use meiertobler_ui::energy::zurich::{local_day, midnight};
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let (status, _) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(tariff(None))).await;
    assert_eq!(status, StatusCode::OK);
    // two days a week ago, each with two hours from 10:00 local time of 6 kW while circuits 50 and
    // 60 heat, with 5 K and 3 K between flow and return, at 20 °C outdoors, where no heating
    // degree hours exist; nothing recorded in between
    let first = local_day(unix_now()) - 7;
    for day in [first, first + 1] {
        let start = midnight(day) + 10 * 3600;
        for t in (start..start + 2 * 3600).step_by(60) {
            let round: Vec<(String, Option<f64>)> = [
                ("controller/1115", 20.0),
                ("1007/1/1049", 6.0),
                ("1/1/5003", 1.0),
                ("1/2/5003", 1.0),
                ("1/1/1001", 35.0),
                ("1/1/1002", 30.0),
                ("1/2/1001", 33.0),
                ("1/2/1002", 30.0),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), Some(value)))
            .collect();
            store.insert(t, &round).await.unwrap();
        }
    }
    let report = energy_report(&state, &cookie, &csrf, first, first + 1).await;
    let total = &report["total"];
    let consumers = &total["consumers"];
    assert!(near(&total["shared_kwh"], 0.0) && consumers.get("heating").is_none(), "{total}");
    assert!(near(&consumers["circuit_1_1"]["kwh"], 15.0) && near(&consumers["circuit_1_2"]["kwh"], 9.0), "the measured spreads imply 5:3 at equal flow: {total}");
    assert_eq!(report["circuits_unknown"], false, "{report}");
    let listed: Vec<&str> = report["consumers"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(listed.starts_with(&["circuit_1_1", "circuit_1_2"]) && !listed.contains(&"heating"), "{listed:?}");
    // Four recorded hours without heating degree hours: the shared mean power covers the remaining time.
    let seconds = total["seconds"].as_i64().unwrap();
    let missing = seconds - 4 * 3600;
    let hours = missing as f64 / 3600.0;
    assert_eq!(total["projected_seconds"].as_i64(), Some(missing), "{total}");
    let projection = &report["projection"];
    assert_eq!((projection["methods"]["circuit_1_1"].as_str(), projection["methods"]["circuit_1_2"].as_str()), (Some("mean"), Some("mean")), "{projection}");
    assert!(near(&consumers["circuit_1_1"]["projected_kwh"], 3.75 * hours) && near(&consumers["circuit_1_2"]["projected_kwh"], 2.25 * hours), "{total}");
    assert!(near(&total["shared_projected_kwh"], 0.0), "{total}");
    assert!(near(&total["projected_kwh"], 6.0 * hours), "{total}");
    assert!(near(&projection["share"], missing as f64 / seconds as f64), "{projection}");
    assert!(projection["range_kwh"].is_null() && projection["range_chf"].is_null(), "four hours give no uncertainty: {projection}");
    assert!(total["projected_chf"].as_f64().is_some_and(|chf| chf > 0.0) && near(&total["kwh"], 24.0), "{total}");
    // the costs stay those of the measured energy and the fees; the projected cost stands beside them
    let circuit1 = consumers["circuit_1_1"]["energy_chf"].as_f64().unwrap();
    let circuit2 = consumers["circuit_1_2"]["energy_chf"].as_f64().unwrap();
    assert!(circuit1 > 0.0 && (3.0 * circuit1 - 5.0 * circuit2).abs() < 1e-6);
    let energy_chf = circuit1 + circuit2;
    assert!(energy_chf <= 24.0 * 0.30 + 1e-6 && near(&total["chf"], energy_chf + total["fees_chf"].as_f64().unwrap()), "{total}");
    store.clear().await.unwrap();
}

/// The authenticated overview and the daily report read the same meter and operating states.
#[tokio::test]
async fn the_signed_in_overview_and_cost_report_assign_only_measured_circuit_operation() {
    use meiertobler_ui::energy::zurich::{format_date, local_day, midnight};
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let reader = state.sessions.create_for(recorder_login(), smartguard_fake::SERIAL, "reader".into(), Some("reader-subject".into()), None, false);
    let reader_cookie = format!("sid={}", reader.id);
    let day = local_day(unix_now()) - 14;
    let start = midnight(day) + 12 * 3600;
    let day_report = format!("/api/energy/report?from={0}&to={0}&step=day", format_date(day));
    let overview = format!("/api/energy/report?until={}", midnight(day + 1));
    // Physical addresses are deliberately out of order. A missing status belongs to a
    // discovered participant; an explicit zero identifies an inactive circuit.
    type CircuitCase<'a> = (u32, &'a [(u32, Option<f64>)], Option<u32>, &'a [u32]);
    let cases: &[CircuitCase] = &[
        (1007, &[(3, Some(1.0))], Some(3), &[]),
        (1007, &[(2, Some(1.0)), (1, Some(0.0))], Some(2), &[]),
        (1007, &[(3, Some(0.0)), (1, Some(1.0)), (2, Some(1.0))], None, &[1, 2]),
        (1004, &[(2, None), (3, Some(0.0)), (1, Some(1.0))], None, &[1, 2]),
        (1007, &[(2, None), (3, Some(0.0)), (1, Some(1.0))], None, &[]),
        (1007, &[(1, Some(0.0)), (2, Some(0.0)), (3, Some(1.0))], Some(3), &[]),
    ];
    for &(model, states, owner, possible) in cases {
        store.clear().await.unwrap();
        let purpose_unknown = owner.is_none() && possible.is_empty();
        let keys: Vec<_> = states.iter().map(|(address, _)| format!("1/{address}/5003")).collect();
        // With no completed discovery, these readings are inputs to the raw calculation.
        // They do not also establish which units can be used for the topology fallback.
        state.recorder_status.lock().unwrap().series = if purpose_unknown { Vec::new() } else { keys.clone() };
        let enabled: Vec<_> = states.iter().map(|&(address, _)| Unit::sub(1,address)).collect();
        store.note_energy_units(&enabled);
        let power = format!("{model}/1/1049");
        for t in (start..start + 900).step_by(60) {
            let mut values = vec![(power.clone(), Some(6.0))];
            // Only model 1004 in this fixture reports the heating state at 1154.
            if model == 1004 { values.push(("1004/1/1154".into(), Some(2.0))); }
            for ((_, value), key) in states.iter().zip(&keys) { values.push((key.clone(), *value)); }
            store.insert(t, &values).await.unwrap();
        }
        store.insert(start + 900, &[(power, None)]).await.unwrap();
        for (url, who) in [(&day_report, &cookie), (&overview, &reader_cookie)] {
            let (status, response) = call(&state, who, &csrf, "GET", url, None).await;
            assert_eq!(status, StatusCode::OK, "{response}");
            let report = &response["report"];
            let total = &report["total"];
            assert!(near(&total["kwh"], 1.5), "6 kW for fifteen minutes: {total}");
            assert!(near(&total["shared_kwh"], 0.0), "model {model}, {states:?}: {total}");
            let assigned: f64 = total["consumers"].as_object().unwrap().values().filter_map(|cost| cost["kwh"].as_f64()).sum();
            assert!((assigned - if purpose_unknown { 0.0 } else { 1.5 }).abs() < 1e-9, "model {model}, {states:?}: {total}");
            assert!(total["consumers"].get("other").is_none() && total["consumers"].get("pump_total").is_none(), "{total}");
            assert!(report.get("circuit_model").is_none() && report.get("circuit_models").is_none());
            for &(address, _) in states {
                let amount = &total["consumers"][format!("circuit_1_{address}")];
                let assigned = if owner == Some(address) { 1.5 } else if possible.contains(&address) { 1.5 / possible.len() as f64 } else { 0.0 };
                assert!(near(&amount["kwh"], assigned), "{states:?}: {amount}");
                let possible_kwh = amount["possible_kwh"].as_f64().unwrap_or_default();
                assert_eq!(possible_kwh, 0.0, "{states:?}: {amount}");
                assert!(amount.get("modelled_kwh").is_none() && amount.get("modelled_chf").is_none());
            }
        }
        if purpose_unknown {
            state.recorder_status.lock().unwrap().series = keys;
            for archived in [false, true] {
                if archived {
                    store.advance_energy(unix_now(), TIMING).await.unwrap();
                    let database = raw_database().await;
                    sqlx::query(AssertSqlSafe(format!("UPDATE energy_quarter SET consumer = 'other' WHERE bucket = {start}")))
                        .execute(&database).await.unwrap();
                    assert_eq!(store.energy_rows(start, start + 900).await.unwrap()[0].storage_code(), "other");
                }
                for (url, who) in [(&day_report, &cookie), (&overview, &reader_cookie)] {
                    let (status, response) = call(&state, who, &csrf, "GET", url, None).await;
                    assert_eq!(status, StatusCode::OK, "{response}");
                    let total = &response["report"]["total"];
                    assert!(near(&total["kwh"], 1.5), "{total}");
                    let consumers = &total["consumers"];
                    assert!(near(&consumers["circuit_1_1"]["kwh"], 0.75), "{consumers}");
                    assert!(near(&consumers["circuit_1_2"]["kwh"], 0.75), "{consumers}");
                    assert!(near(&consumers["circuit_1_3"]["kwh"], 0.0), "the third circuit was in standby: {consumers}");
                }
            }
            assert_eq!(store.energy_rows(start, start + 900).await.unwrap()[0].storage_code(), "other");
        }
    }
    store.clear().await.unwrap();
}

/// The stored kWh of one consumer in the buckets of `[from, to)`.
async fn stored_kwh(store: &Store, from: i64, to: i64, consumer: meiertobler_ui::energy::Consumer) -> f64 {
    store.energy_rows(from, to).await.unwrap().iter().filter(|r| r.consumer == consumer).map(|r| r.amount).sum()
}

/// The version of the calculation the stored buckets come from.
async fn calculation_version() -> Option<i64> {
    sqlx::query("SELECT amount FROM history_meta WHERE name = 'energy_calculation'")
        .fetch_optional(&raw_database().await)
        .await
        .unwrap()
        .map(|r| r.get::<i64, _>(0))
}

#[test]
fn recorder_start_discovers_the_topology_before_upgrading_old_energy_buckets() {
    use meiertobler_ui::energy::Consumer;
    use meiertobler_ui::energy::zurich::{local_day, midnight};
    use meiertobler_ui::recorder::ENERGY_CALCULATION;
    {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let (fake, state, _, _) = logged_in(&[]).await;
            let store = state.store.as_ref().unwrap();
            let now = unix_now();
            let recent = midnight(local_day(now) - 2) + 10 * 3600;
            // This legacy fixture deliberately lacks the second circuit's state until the real discovery.
            for t in (recent..recent + 2 * 3600).step_by(60) {
                store.insert(t, &[("1007/1/1049".into(), Some(6.0)), ("1/1/5003".into(), Some(1.0))]).await.unwrap();
            }
            store.advance_energy(now, TIMING).await.unwrap();
            assert!((stored_kwh(store, recent, recent + 7200, Consumer::Circuit1).await - 12.0).abs() < 1e-6);
            assert_eq!(calculation_version().await, None);
            // The existing fake's delayed controller config exposes the cold-start ordering.
            let client = reqwest::Client::new();
            client.post(format!("http://{}/_fake/faults", fake.control_address)).json(&Fault { kind: FaultKind::Slow, path: Some(Unit::Controller.config_path(42424242)), method: Some("GET".into()) }).send().await.unwrap().error_for_status().unwrap();
            state.set_secrets_login(recorder_login());
            let running = tokio::spawn(meiertobler_ui::recorder::run(state.clone()));
            tokio::time::timeout(Duration::from_secs(60), async {
                while calculation_version().await != Some(ENERGY_CALCULATION) { tokio::time::sleep(Duration::from_millis(20)).await; }
            }).await.expect("the upgrade completes after the actual discovery");
            assert!(state.recorder_status.lock().unwrap().series.iter().any(|key| key == "1/2/5003"), "the actual enabled second circuit was discovered");
            assert!((stored_kwh(store, recent, recent + 7200, Consumer::PumpTotal).await - 12.0).abs() < 1e-6);
            assert!(!store.energy_rows(recent, recent + 7200).await.unwrap().iter().any(|row| row.consumer == Consumer::Other));
            assert_eq!(stored_kwh(store, recent, recent + 7200, Consumer::Circuit1).await, 0.0);
            running.abort();
            let _ = running.await;
        });
        // Dropping this runtime cancels detached maintenance/settings work before database cleanup.
    }
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        Store::connect(&url()).await.unwrap().clear().await.unwrap();
    });
}

#[tokio::test]
async fn the_stored_energy_is_computed_again_once_and_buckets_without_samples_keep_heating_and_cooling() {
    use meiertobler_ui::energy::Consumer;
    use meiertobler_ui::energy::zurich::{local_day, midnight};
    use meiertobler_ui::recorder::ENERGY_CALCULATION;
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let database = raw_database().await;
    // without stored buckets only the version is recorded
    assert_eq!(calculation_version().await, None);
    assert!(!store.upgrade_energy(TIMING, unix_now()).await.unwrap());
    assert_eq!(calculation_version().await, Some(ENERGY_CALCULATION));
    // what an older version stored: two hours of circuit 50 as heating, and buckets of heating and
    // cooling 40 days ago whose samples the raw retention deleted
    let now = unix_now();
    let recent = midnight(local_day(now) - 3) + 10 * 3600;
    store.insert(recent - 2 * DAY, &[("controller/1115".into(), Some(5.0))]).await.unwrap();
    two_hours_of_heating(store, recent).await;
    store.advance_energy(now, TIMING).await.unwrap();
    let old = midnight(local_day(now) - 40) + 10 * 3600;
    for (consumer, amount) in [("heating", 1.5), ("cooling", 0.5)] {
        sqlx::query(AssertSqlSafe(format!("INSERT INTO energy_quarter (bucket, consumer, amount, covered) VALUES ({old}, '{consumer}', {amount}, 900)")))
            .execute(&database)
            .await
            .unwrap();
    }
    let as_heating = "UPDATE energy_quarter SET consumer = 'heating' WHERE consumer = 'circuit_1_1'";
    sqlx::query(as_heating).execute(&database).await.unwrap();
    sqlx::query("DELETE FROM history_meta WHERE name = 'energy_calculation'").execute(&database).await.unwrap();
    let recent_kwh = |consumer: Consumer| stored_kwh(store, recent - DAY, recent + DAY, consumer);
    assert!((recent_kwh(Consumer::Heating).await - 12.0).abs() < 1e-6);
    // the start computes the buckets with samples again and records the version after it
    assert!(store.upgrade_energy(TIMING, now).await.unwrap(), "the buckets of the older version are computed again");
    assert_eq!(calculation_version().await, Some(ENERGY_CALCULATION));
    assert!((recent_kwh(Consumer::Circuit1).await - 12.0).abs() < 1e-6 && recent_kwh(Consumer::Heating).await == 0.0);
    // Old-format buckets retain the operating purpose in storage. The report can still
    // apportion the energy across both known circuits in the absence of historical measurements.
    let report = energy_report(&state, &cookie, &csrf, local_day(old), local_day(old)).await;
    assert!(near(&report["total"]["shared_kwh"], 0.0), "{report}");
    for circuit in ["circuit_1_1", "circuit_1_2"] {
        assert!(near(&report["total"]["consumers"][circuit]["kwh"], 1.0), "{report}");
    }
    assert!((stored_kwh(store, old, old + 900, Consumer::Heating).await - 1.5).abs() < 1e-6);
    assert!((stored_kwh(store, old, old + 900, Consumer::Cooling).await - 0.5).abs() < 1e-6);
    // a later start finds the version and computes nothing again
    sqlx::query(as_heating).execute(&database).await.unwrap();
    assert!(!store.upgrade_energy(TIMING, now).await.unwrap());
    assert!((recent_kwh(Consumer::Heating).await - 12.0).abs() < 1e-6, "the buckets stay as stored");
    store.clear().await.unwrap();
    assert_eq!(calculation_version().await, None, "emptying the history removes the version");
}

#[tokio::test]
async fn version_five_hot_water_keeps_old_energy_when_only_the_heater_history_survives() {
    use meiertobler_ui::energy::Consumer;
    let (_fake, state, _, _) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let db = raw_database().await;
    let now = unix_now();
    let bucket = (now - 2 * DAY).div_euclid(900) * 900;
    for t in (bucket - 600..bucket + 2700 + 600).step_by(60) {
        let mut readings = vec![("3/1/4191".into(), Some(1.0))];
        if (bucket + 900..bucket + 1380).contains(&t) || (bucket + 1800..bucket + 2700).contains(&t) {
            readings.push(("1007/1/1049".into(), Some(6.0)));
        } else if t == bucket + 1380 || t == bucket + 2700 {
            readings.push(("1007/1/1049".into(), None));
        }
        if t >= bucket + 1500 {
            readings.push(("3/1/1001".into(), Some(42.0 + (t - bucket - 1500) as f64 / 300.0)));
        }
        store.insert(t, &readings).await.unwrap();
    }
    store.advance_energy(now, TIMING).await.unwrap();
    for (at, previous_kwh) in [(bucket, 1.25), (bucket + 900, 1.25), (bucket + 1800, 1.5)] {
        sqlx::query(AssertSqlSafe(format!("DELETE FROM energy_quarter WHERE bucket = {at} AND consumer IN ('other', 'pump_total')"))).execute(&db).await.unwrap();
        for (consumer, amount) in [("other", 0.0), ("hot_water", previous_kwh)] {
            sqlx::query(AssertSqlSafe(format!("INSERT INTO energy_quarter (bucket, consumer, amount, covered) VALUES ({at}, '{consumer}', {amount}, 900)")))
                .execute(&db).await.unwrap();
        }
    }
    sqlx::query("INSERT INTO history_meta (name,amount) VALUES ('energy_calculation',5)").execute(&db).await.unwrap();
    assert!(store.upgrade_energy(TIMING, now).await.unwrap());
    for at in [bucket, bucket + 900] {
        assert!((stored_kwh(store, at, at + 900, Consumer::HotWater).await - 1.25).abs() < 1e-6);
        assert_eq!(stored_kwh(store, at, at + 900, Consumer::Other).await, 0.0);
    }
    assert_eq!(stored_kwh(store, bucket + 1800, bucket + 2700, Consumer::HotWater).await, 0.0);
    assert!((stored_kwh(store, bucket + 1800, bucket + 2700, Consumer::PumpTotal).await - 1.5).abs() < 1e-6);
    assert!(!store.upgrade_energy(TIMING, now).await.unwrap());
    store.clear().await.unwrap();
}

#[tokio::test]
async fn a_report_prefers_retained_raw_assignments_without_rewriting_the_archived_total() {
    use meiertobler_ui::energy::{Consumer, QUARTER, Step};
    let (_fake, state, _, _) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let db = raw_database().await;
    let now = unix_now();
    let bucket = (now - 2 * DAY).div_euclid(QUARTER) * QUARTER;
    let circuit = Unit::sub(1, 1);
    store.note_energy_units(&[circuit]);
    for t in (bucket..bucket + QUARTER).step_by(60) {
        store.insert(t, &[("1007/1/1049".into(), Some(6.0)), ("1/1/5003".into(), Some(1.0))]).await.unwrap();
    }
    store.insert(bucket + QUARTER, &[("1007/1/1049".into(), Some(0.0))]).await.unwrap();
    store.advance_energy(now, TIMING).await.unwrap();
    for (code, amount, mismatch_amount) in [("other", 1.0, 2.0), ("pump_total", 1.5, 2.5), ("pump_total@1", 1.5, 2.5)] {
        sqlx::query(AssertSqlSafe(format!("DELETE FROM energy_quarter WHERE bucket = {bucket}"))).execute(&db).await.unwrap();
        for (source, kwh) in [(Consumer::Circuit1.code(), 0.5), (code, amount)] {
            sqlx::query(AssertSqlSafe(format!("INSERT INTO energy_quarter (bucket,consumer,amount,covered) VALUES ({bucket},'{source}',{kwh},{QUARTER})"))).execute(&db).await.unwrap();
        }
        let archived = store.energy_rows(bucket, bucket + QUARTER).await.unwrap();
        assert_eq!(archived.iter().find(|row| row.storage_code() == code).unwrap().amount, amount);
        let range = bucket..bucket + QUARTER;
        let report = store.energy_report_window(range.clone(), Step::Hour, now, TIMING, &[circuit]).await.unwrap();
        assert!((report.total.consumers[Consumer::Circuit1.code()].kwh - 1.5).abs() < 1e-9);
        assert!((report.total.kwh - 1.5).abs() < 1e-9);
        assert_eq!(report.total.covered, QUARTER);
        assert_eq!(store.energy_rows(bucket, bucket + QUARTER).await.unwrap(), archived);

        sqlx::query(AssertSqlSafe(format!("UPDATE energy_quarter SET amount = {mismatch_amount} WHERE bucket = {bucket} AND consumer = '{code}'"))).execute(&db).await.unwrap();
        let mismatch = store.energy_report_window(range, Step::Hour, now, TIMING, &[circuit]).await.unwrap();
        assert!((mismatch.total.kwh - 2.5).abs() < 1e-9, "incomplete raw data cannot override the archived total");
        assert!(!mismatch.total.consumers.contains_key(Consumer::Other.code()));
        assert!(!mismatch.total.consumers.contains_key(Consumer::PumpTotal.code()));
    }
    store.clear().await.unwrap();
}

#[tokio::test]
async fn archived_pump_total_uses_confirmed_circuits_and_hot_water_only_in_the_report() {
    use meiertobler_ui::energy::{Consumer, QUARTER};
    use meiertobler_ui::energy::zurich::{local_day, midnight};
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let enabled = discover_units(&state, &recorder_login()).await.unwrap().enabled();
    assert!(enabled.contains(&Unit::sub(3, 1)), "the installation includes a hot-water tank");
    let circuits: Vec<_> = enabled.iter().filter_map(|&unit| Consumer::of_circuit(unit)).collect();
    assert!(!circuits.is_empty());
    store.note_energy_units(&enabled);
    state.recorder_status.lock().unwrap().series = catalogue::graphs::recorded_series(catalogue::Catalogue::embedded(), &enabled)
        .into_iter().map(|series| series.key()).collect();
    let now = unix_now();
    let day = local_day(now) - 2;
    let bucket = midnight(day) + 10 * 3600;
    for t in (bucket..bucket + QUARTER).step_by(60) {
        store.insert(t, &[("1007/1/1049".into(), Some(6.0))]).await.unwrap();
    }
    store.insert(bucket + QUARTER, &[("1007/1/1049".into(), Some(0.0))]).await.unwrap();
    store.advance_energy(now, TIMING).await.unwrap();
    let archived = store.energy_rows(bucket, bucket + QUARTER).await.unwrap();
    assert_eq!(archived.len(), 1, "{archived:?}");
    assert_eq!((archived[0].consumer, archived[0].covered), (Consumer::PumpTotal, QUARTER));
    assert!((archived[0].amount - 1.5).abs() < 1e-9);

    let report = energy_report(&state, &cookie, &csrf, day, day).await;
    let total = &report["total"];
    assert!(near(&total["kwh"], 1.5), "{total}");
    let consumers = total["consumers"].as_object().unwrap();
    let expected = 1.5 / (circuits.len() + 1) as f64;
    for consumer in circuits.into_iter().chain(std::iter::once(Consumer::HotWater)) {
        assert!(near(&consumers[consumer.code()]["kwh"], expected), "{consumers:?}");
    }
    for absent in [Consumer::Other, Consumer::PumpTotal, Consumer::HeaterBuffer, Consumer::HeaterHotWater] {
        assert!(!consumers.contains_key(absent.code()), "{consumers:?}");
    }
    assert_eq!(store.energy_rows(bucket, bucket + QUARTER).await.unwrap(), archived);
    store.clear().await.unwrap();
}

#[tokio::test]
async fn a_historical_report_uses_matching_archive_hours_outside_the_normal_fit() {
    use meiertobler_ui::energy::zurich::{local_day, midnight};
    use meiertobler_ui::energy::{Consumer, QUARTER, Step};
    let (_fake, state, _, _) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    store.clear().await.unwrap();
    let db = raw_database().await;
    let now = unix_now();
    let day = local_day(now) - 500;
    let at = |day| midnight(day) + 15 * 3600;
    let target = at(day);
    let local_hour = meiertobler_ui::energy::zurich::local(target).rem_euclid(DAY) / 3600;
    let same_hour = |day| (midnight(day)..midnight(day + 1)).step_by(3600)
        .find(|t| meiertobler_ui::energy::zurich::local(*t).rem_euclid(DAY) / 3600 == local_hour).unwrap();
    sqlx::query(AssertSqlSafe(format!("INSERT INTO history_meta (name,amount) VALUES ('energy_until',{now})")))
        .execute(&db).await.unwrap();
    let record = |bucket, consumer: Consumer| {
        sqlx::query(AssertSqlSafe(format!("INSERT INTO energy_quarter (bucket,consumer,amount,covered) VALUES ({bucket},'{}',2,{QUARTER})", consumer.code())))
    };
    record(target, Consumer::Other).execute(&db).await.unwrap();
    record(same_hour(day - 365), Consumer::Circuit1).execute(&db).await.unwrap();
    record(same_hour(day - 365) - 3600, Consumer::HotWater).execute(&db).await.unwrap();
    let circuits = [Unit::sub(1, 1), Unit::sub(1, 2)];
    let report = |target| store.energy_report_window(target..target + QUARTER, Step::Hour, now, TIMING, &circuits);
    let result = report(target).await.unwrap();
    assert_eq!(result.total.consumers[Consumer::Circuit1.code()].kwh, 2.0);
    assert_eq!(result.total.kwh, 2.0);
    assert_eq!(result.total.covered, QUARTER);
    assert!(!result.total.has_unknown_pump_use(false));

    record(same_hour(day - 7), Consumer::Circuit2).execute(&db).await.unwrap();
    let result = report(target).await.unwrap();
    assert_eq!(result.total.consumers[Consumer::Circuit2.code()].kwh, 2.0);
    assert_eq!(store.energy_rows(target, target + QUARTER).await.unwrap()[0].consumer, Consumer::Other);

    // The known hot-water share cannot provide evidence for the rest, which is limited to both
    // circuits. The matching archive hour therefore selects circuit 2 ahead of equal shares.
    let mixed = target + QUARTER;
    for (code, kwh) in [("pump_total@3", 2.0), ("hot_water", 0.5)] {
        sqlx::query(AssertSqlSafe(format!("INSERT INTO energy_quarter (bucket,consumer,amount,covered) VALUES ({mixed},'{code}',{kwh},{QUARTER})")))
            .execute(&db).await.unwrap();
    }
    let stored = store.energy_rows(mixed, mixed + QUARTER).await.unwrap();
    let result = report(mixed).await.unwrap();
    assert_eq!(result.total.kwh, 2.0);
    assert_eq!(result.total.consumers[Consumer::HotWater.code()].kwh, 0.5);
    assert_eq!(result.total.consumers[Consumer::Circuit2.code()].kwh, 1.5);
    assert_eq!(result.total.consumers[Consumer::Circuit1.code()].kwh, 0.0);
    assert_eq!(store.energy_rows(mixed, mixed + QUARTER).await.unwrap(), stored);
    store.clear().await.unwrap();
}

#[tokio::test]
async fn the_energy_settings_list_real_circuits_and_shared_energy_remains_unassigned() {
    use meiertobler_ui::energy::Consumer;
    use meiertobler_ui::energy::zurich::{local_day, midnight};
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let (status, view) = call(&state, &cookie, &csrf, "GET", "/api/energy/settings", None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["consumers"], json!(["hot_water", "heater_buffer", "heater_hot_water"]), "no circuit is known yet");
    let mut fees = tariff(None);
    fees["fee_allocation"] = json!({"mode":"fixed","shares":{"circuit_1_1":100.0}});
    let (status, _) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(fees)).await;
    assert_eq!(status, StatusCode::OK);
    let day = catalogue::energy::zurich::parse_date("2026-01-07").unwrap();
    let empty = energy_report(&state, &cookie, &csrf, day, day).await;
    let empty: meiertobler_ui::energy::Report = serde_json::from_value(empty).unwrap();
    assert_eq!((empty.total.covered, empty.total.projected_seconds), (0, 0));
    assert!(empty.allocation_missing(Consumer::Circuit1));
    assert_eq!(empty.row_cost(&empty.total, Consumer::Circuit1, false), Some(1.0));
    let chart: f64 = empty.rows.iter().filter_map(|row| empty.row_cost(row, Consumer::Circuit1, false)).sum();
    assert!((chart - empty.total.consumers["circuit_1_1"].chf).abs() < 1e-9);
    let (status, _) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(json!(meiertobler_ui::energy::EnergySettings::default()))).await;
    assert_eq!(status, StatusCode::OK);
    // circuit 50 had a pool sensor and lost it, circuit 60 has one, circuit 70 never had one; one
    // hour of 6 kW while circuits 50 and 60 heat, each with 3 K between flow and return
    let start = midnight(local_day(unix_now()) - 2) + 10 * 3600;
    store.insert(start - DAY, &[("1/1/5804".into(), Some(1.0)), ("1/2/5804".into(), Some(0.0)), ("1/3/5804".into(), Some(0.0))]).await.unwrap();
    for t in (start..start + 3600).step_by(60) {
        let round: Vec<(String, Option<f64>)> = [
            ("1007/1/1049", 6.0),
            ("1/1/5003", 1.0),
            ("1/2/5003", 1.0),
            ("1/1/5804", 0.0),
            ("1/2/5804", 1.0),
            ("1/1/1001", 35.0),
            ("1/1/1002", 32.0),
            ("1/2/1001", 33.0),
            ("1/2/1002", 30.0),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), Some(value)))
        .collect();
        store.insert(t, &round).await.unwrap();
    }
    let (status, view) = call(&state, &cookie, &csrf, "GET", "/api/energy/settings", None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let circuits_known = json!(["circuit_1_1", "circuit_1_2", "hot_water", "heater_buffer", "heater_hot_water"]);
    assert_eq!(view["consumers"], circuits_known, "the circuits with a stored state");
    // a stored fixed share naming the heating whose circuit is unknown keeps it selectable
    let mut settings = tariff(Some("auto"));
    settings["fee_allocation"] = json!({ "mode": "fixed", "shares": { "heating": 100.0 } });
    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(settings.clone())).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["consumers"], json!(["circuit_1_1", "circuit_1_2", "heating", "hot_water", "heater_buffer", "heater_hot_water"]), "{view}");
    settings["fee_allocation"] = json!({ "mode": "fixed", "shares": { "other": 100.0 } });
    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(settings.clone())).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["consumers"], json!(["circuit_1_1", "circuit_1_2", "hot_water", "other", "heater_buffer", "heater_hot_water"]), "{view}");
    assert_eq!(view["settings"]["fee_allocation"]["shares"]["other"], 100.0);
    // so does a share naming circuit 70, which has no stored state
    settings["fee_allocation"] = json!({ "mode": "fixed", "shares": { "circuit_1_3": 40.0, "hot_water": 60.0 } });
    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(settings.clone())).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["consumers"], json!(["circuit_1_1", "circuit_1_2", "circuit_1_3", "hot_water", "heater_buffer", "heater_hot_water"]), "{view}");
    settings["fee_allocation"] = json!({ "mode": "energy" });
    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/energy/settings", Some(settings)).await;
    assert_eq!((status, &view["consumers"]), (StatusCode::OK, &circuits_known), "{view}");
    // The equal measured spreads give equal shares, regardless of pool-sensor configuration.
    let report = energy_report(&state, &cookie, &csrf, local_day(start), local_day(start)).await;
    let consumers = &report["total"]["consumers"];
    assert!(near(&report["total"]["shared_kwh"], 0.0) && near(&consumers["circuit_1_1"]["kwh"], 3.0) && near(&consumers["circuit_1_2"]["kwh"], 3.0), "{report}");
    assert_eq!(report["circuits_unknown"], false);
    assert!(near(&report["total"]["kwh"], 6.0));
    store.note_energy_units(&[Unit::sub(1, 1), Unit::sub(1, 2), Unit::sub(1, 3)]);
    let missing = energy_report(&state, &cookie, &csrf, local_day(start), local_day(start)).await;
    assert!(missing["total"]["consumers"].get("other").is_none() && missing["total"]["consumers"].get("pump_total").is_none(), "{missing}");
    assert!(near(&missing["total"]["kwh"], 6.0));
    store.clear().await.unwrap();
}

#[tokio::test]
async fn legacy_energy_chart_keys_do_not_block_reading_or_saving_a_profile() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let store = state.store.as_ref().unwrap();
    let database = raw_database().await;
    let layout = json!({
        "chart_series": {"cost": ["report/chf/other", "report/chf/total"]},
        "chart_x": {"cost": "report/kwh/other"},
        "labels": {"report/chf/other": "Alt", "report/chf/total": "Strom"}
    });
    let raw = layout.to_string();
    let identity = "device:recorder";
    let key = meiertobler_ui::recorder::user_key(identity);
    sqlx::query(AssertSqlSafe(format!(
        "INSERT INTO user_view (user_key, view_level, layout, changed_at) VALUES ('{key}', 'standard', '{raw}', 1)"
    ))).execute(&database).await.unwrap();
    let (status, profile) = call(&state, &cookie, &csrf, "GET", "/api/view", None).await;
    let expected = json!({
        "chart_series": {"cost": ["report/chf/total"]},
        "chart_x": {"cost": null},
        "labels": {"report/chf/total": "Strom"}
    });
    assert_eq!(status, StatusCode::OK, "{profile}");
    assert_eq!(profile["layout"], expected);
    assert_eq!(store.user_view(identity).await.unwrap().unwrap().layout, raw, "reading a profile leaves the stored document untouched");

    let (status, saved) = call(&state, &cookie, &csrf, "POST", "/api/view", Some(json!({ "level": "expert", "layout": layout }))).await;
    assert_eq!((status, &saved["layout"]), (StatusCode::OK, &expected), "{saved}");
    let stored = store.user_view(identity).await.unwrap().unwrap();
    assert_eq!(serde_json::from_str::<Value>(&stored.layout).unwrap(), expected);
    store.clear().await.unwrap();
}

#[tokio::test]
async fn the_room_temperature_shift_reaches_the_device_and_the_change_log() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let discovery = discover_units(&state, &recorder_login()).await.unwrap();
    let units = settings_units(&discovery.enabled());
    read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap();
    fake.clear_requests();

    // both circuits in use, the shift for heating and for cooling, each from the 0.0 K of the fake
    for (unit, id, value) in [("1/1", 5203, 1.5), ("1/2", 5203, -0.5), ("1/1", 5204, 2.0)] {
        let (status, body) = call(&state, &cookie, &csrf, "POST", &format!("/api/units/{unit}/datapoints/{id}"), Some(json!({ "value": value }))).await;
        assert_eq!((status, body["confirmed"].as_bool()), (StatusCode::OK, Some(true)), "{unit} {id}: {body}");
        assert_eq!(fake.value(Unit::parse(unit).unwrap(), id), Some(json!(value)), "{unit} {id}: the device holds the value");
        let log = log_of(&state, &cookie, &csrf, unit, id).await;
        assert_eq!(log["total"], 1, "{unit} {id}: {log}");
        let entry = &log["entries"][0];
        assert_eq!(
            (entry["origin"].clone(), entry["username"].clone(), entry["old"].clone(), entry["new"].clone()),
            (json!("tool"), json!("recorder"), json!(0.0), json!(value)),
            "{unit} {id}: {log}"
        );
        assert!(entry["at"].as_i64().is_some_and(|at| at > 0), "{unit} {id}: the entry has its time: {log}");
    }
    let sent: Vec<(String, Value)> = fake
        .requests()
        .into_iter()
        .filter(|r| r.method == "POST")
        .map(|r| (r.path, serde_json::from_str(r.body.as_deref().unwrap_or("null")).unwrap()))
        .collect();
    assert_eq!(
        sent,
        vec![
            (format!("/api/v1/1001/{}/1/1/datapoints/5203", discovery.serial), json!({ "value": 1.5 })),
            (format!("/api/v1/1001/{}/1/2/datapoints/5203", discovery.serial), json!({ "value": -0.5 })),
            (format!("/api/v1/1001/{}/1/1/datapoints/5204", discovery.serial), json!({ "value": 2.0 })),
        ],
        "the value in K reaches the device as it is"
    );

    // beyond the documented range of −5 to +5 K nothing reaches the device or the log
    fake.clear_requests();
    for (value, reason) in [(5.5, "above_maximum"), (-5.5, "below_minimum")] {
        let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5203", Some(json!({ "value": value }))).await;
        assert_eq!((status, body["code"].as_str(), body["params"]["reason"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("validation"), Some(reason)), "{body}");
    }
    assert_eq!(fake.value(Unit::sub(1, 1), 5203), Some(json!(1.5)), "the refused values changed nothing");

    // without a session or without the token of the session no write is accepted
    let (status, body) = call(&state, "sid=forged", &csrf, "POST", "/api/units/1/1/datapoints/5203", Some(json!({ "value": 3.0 }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::UNAUTHORIZED, Some("no_session")), "{body}");
    let (status, body) = call(&state, &cookie, "wrong", "POST", "/api/units/1/1/datapoints/5203", Some(json!({ "value": 3.0 }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("csrf")), "{body}");
    assert!(fake.requests().iter().all(|r| r.method != "POST"), "no refused write reached the device");
    assert_eq!(fake.value(Unit::sub(1, 1), 5203), Some(json!(1.5)));
    assert_eq!(log_of(&state, &cookie, &csrf, "1/1", 5203).await["total"], 1, "the refused writes left no entry");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn one_save_of_the_settings_page_stores_every_part_atomically_and_logs_one_entry() {
    let (fake, state, cookie, csrf) = logged_in(&[("RECORDER_INTERVAL", "30s")]).await;
    let store = state.store.as_ref().unwrap();
    let posts_before = fake.requests().iter().filter(|r| r.method == "POST").count();
    let save = |body: Value| {
        let (state, cookie, csrf) = (state.clone(), cookie.clone(), csrf.clone());
        async move { call(&state, &cookie, &csrf, "POST", "/api/settings", Some(body)).await }
    };

    // one valid and two refused operating values, a refused energy document and a refused level:
    // nothing is stored, and every refused setting is named
    let mut wrong_tariff = tariff(None);
    wrong_tariff["periods"][0]["components"][0]["price"] = json!(5000.0);
    wrong_tariff["periods"][0]["high_windows"][0]["from"] = json!("07:10");
    let (status, body) = save(json!({
        "operating": { "SMARTGUARD_TIMEOUT": "3s", "RECORDER_INTERVAL": "0s", "HISTORY_MAX_POINTS": "many" },
        "energy": wrong_tariff,
        "view": { "level": "wizard", "layout": {} },
    }))
    .await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("settings_refused")), "{body}");
    let named: Vec<(String, String)> = body["params"]["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["code"].as_str().unwrap().to_owned(), e["params"]["setting"].as_str().or(e["params"]["field"].as_str()).or(e["params"]["value"].as_str()).unwrap_or_default().to_owned()))
        .collect();
    assert_eq!(
        named,
        vec![
            ("setting_not_number".to_string(), "HISTORY_MAX_POINTS".to_string()),
            ("setting_below_minimum".to_string(), "RECORDER_INTERVAL".to_string()),
            ("energy_out_of_range".to_string(), "period/2026-01-01/component/1/price".to_string()),
            ("energy_not_quarter_hour".to_string(), "period/2026-01-01/window/1/from".to_string()),
            ("view_bad_level".to_string(), "wizard".to_string()),
        ],
        "{body}"
    );
    assert!(store.dialog_values().await.unwrap().is_empty(), "the valid value of the refused save is not stored either");
    assert_eq!(state.device.timing().0, Duration::from_secs(10), "and not in effect");
    assert_eq!(store.energy_settings(), meiertobler_ui::energy::EnergySettings::default(), "no energy setting is stored");
    assert!(store.user_view("device:recorder").await.unwrap().is_none(), "no view is stored");
    assert_eq!(call(&state, &cookie, &csrf, "GET", "/api/changes", None).await.1["total"], 0, "a refused save leaves no entry");

    // the corrected save: every part in one transaction, one entry with every changed setting
    let layout = json!({ "version": 1, "hidden": ["outdoor"] });
    let (status, body) = save(json!({
        "operating": { "SMARTGUARD_TIMEOUT": "3s", "RECORDER_INTERVAL": null, "HISTORY_MAX_POINTS": "500" },
        "energy": tariff(None),
        "view": { "level": "expert", "layout": layout },
    }))
    .await;
    assert_eq!((status, body["saved"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    assert_eq!(state.device.timing().0, Duration::from_secs(3), "in effect without a restart");
    assert_eq!(store.dialog_values().await.unwrap().get("HISTORY_MAX_POINTS").map(String::as_str), Some("500"));
    assert_eq!(store.energy_settings().periods.len(), 1);
    assert_eq!(store.user_view("device:recorder").await.unwrap().map(|v| v.level), Some("expert".to_string()));
    let (_, log) = call(&state, &cookie, &csrf, "GET", "/api/changes", None).await;
    assert_eq!(log["total"], 1, "one save, one entry: {log}");
    let entry = &log["entries"][0];
    assert_eq!(
        (entry["unit"].as_str(), entry["scope"].as_str(), entry["origin"].as_str(), entry["username"].as_str(), entry["sign_in"].as_str()),
        (Some("settings"), Some("local"), Some("tool"), Some("recorder"), Some("device")),
        "{entry}"
    );
    let items = entry["items"].as_array().unwrap();
    let of = |part: &str| items.iter().filter(|i| i["part"] == part).map(|i| i["setting"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(of("service"), vec!["HISTORY_MAX_POINTS", "SMARTGUARD_TIMEOUT"], "RECORDER_INTERVAL had no stored value, so its reset changes nothing: {entry}");
    assert!(of("energy").len() >= 5, "{entry}");
    assert_eq!(of("view"), vec!["level", "layout"], "{entry}");
    let timeout = items.iter().find(|i| i["setting"] == "SMARTGUARD_TIMEOUT").unwrap();
    assert_eq!((timeout["old"].clone(), timeout["new"].clone()), (json!("10s"), json!("3s")), "the values in effect before and after");
    let view_layout = items.iter().find(|i| i["setting"] == "layout").unwrap();
    assert_eq!((view_layout["old"].clone(), view_layout["new"].clone()), (Value::Null, layout.clone()), "the whole overview");
    assert_eq!(fake.requests().iter().filter(|r| r.method == "POST").count(), posts_before, "no local setting reaches the heat pump");

    // the same values again change nothing and write no entry
    let (status, body) = save(json!({ "operating": { "HISTORY_MAX_POINTS": "500" }, "energy": tariff(None), "view": { "level": "expert", "layout": layout } })).await;
    assert_eq!((status, body["saved"].as_bool()), (StatusCode::OK, Some(false)), "{body}");
    assert_eq!(call(&state, &cookie, &csrf, "GET", "/api/changes", None).await.1["total"], 1);

    // the filters keep the local settings apart from the heat pump
    let (_, device) = call(&state, &cookie, &csrf, "GET", "/api/changes?scope=device", None).await;
    assert_eq!(device["total"], 0, "{device}");
    assert_eq!(device["keys"], json!([]), "{device}");
    assert_eq!(device["origins"], json!([]), "{device}");
    let (_, local) = call(&state, &cookie, &csrf, "GET", "/api/changes?scope=local&origin=tool", None).await;
    assert_eq!(local["total"], 1, "{local}");
    assert_eq!(local["keys"], json!([{ "unit": SETTINGS_UNIT, "datapoint": 0 }]), "{local}");
    assert_eq!(local["origins"], json!(["tool"]), "{local}");
    let (status, body) = call(&state, &cookie, &csrf, "GET", "/api/changes?scope=house", None).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_request")), "{body}");
    let (status, _) = call(&state, &cookie, "wrong", "POST", "/api/settings", Some(json!({ "operating": { "HISTORY_MAX_POINTS": "600" } }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a save needs the CSRF token");
    store.clear().await.unwrap();
}

#[tokio::test]
async fn a_user_without_the_right_saves_only_his_view_and_the_operating_part_is_refused_whole() {
    let (_fake, state, _, _) = logged_in(&[]).await;
    let credentials = recorder_login();
    let reader = state.sessions.create_for(credentials, 42424242, "reader".into(), Some("reader-subject".into()), None, false);
    let cookie = format!("sid={}", reader.id);
    let (status, body) = call(&state, &cookie, &reader.csrf, "POST", "/api/settings", Some(json!({ "operating": { "HISTORY_MAX_POINTS": "600" }, "view": { "level": "beginner", "layout": {} } }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("settings_forbidden")), "{body}");
    assert!(state.store.as_ref().unwrap().user_view("oidc:reader-subject").await.unwrap().is_none(), "the view of a refused save is not stored either");
    let (status, body) = call(&state, &cookie, &reader.csrf, "POST", "/api/settings", Some(json!({ "view": { "level": "beginner", "layout": {} } }))).await;
    assert_eq!((status, body["saved"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    let entry = body["change"].clone();
    assert_eq!((entry["username"].as_str(), entry["sign_in"].as_str(), entry["subject"].as_str()), (Some("reader"), Some("oidc"), Some("reader-subject")), "{entry}");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_device_write_names_the_device_user_or_the_sso_user_with_the_subject_of_the_provider() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let discovery = discover_units(&state, &recorder_login()).await.unwrap();
    read_settings(&state, &recorder_login(), discovery.serial, &settings_units(&discovery.enabled())).await.unwrap();
    // the SmartGuard login of the device user
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 21.0 }))).await;
    assert_eq!((status, body["confirmed"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    // an OpenID Connect sign-in writes with the SmartGuard login of the service and its own name
    let sso = state.sessions.create_for(recorder_login(), discovery.serial, "Anna Muster".into(), Some("f3a1-subject".into()), Some("id-token".into()), true);
    let (status, body) = call(&state, &format!("sid={}", sso.id), &sso.csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 22.5 }))).await;
    assert_eq!((status, body["confirmed"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    assert_eq!(fake.value(Unit::sub(1, 1), 5201), Some(json!(22.5)));
    let log = log_of(&state, &cookie, &csrf, "1/1", 5201).await;
    assert_eq!(log["total"], 2, "{log}");
    let pick = |i: usize| {
        let e = &log["entries"][i];
        (e["actor"].clone(), e["username"].clone(), e["sign_in"].clone(), e["subject"].clone(), e["scope"].clone(), e["old"].clone(), e["new"].clone(), e["outcome"].clone())
    };
    assert_eq!(pick(0), (json!("Anna Muster"), json!("Anna Muster"), json!("oidc"), json!("f3a1-subject"), json!("device"), json!(21.0), json!(22.5), json!("confirmed")), "{log}");
    assert_eq!(pick(1), (json!("recorder"), json!("recorder"), json!("device"), Value::Null, json!("device"), json!(17.5), json!(21.0), json!("confirmed")), "{log}");
    assert!(!log.to_string().contains("id-token"), "the ID token of the session stays out of the log: {log}");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_value_changed_on_the_device_is_logged_as_external_with_the_span_of_the_two_reads() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let discovery = discover_units(&state, &recorder_login()).await.unwrap();
    let units = settings_units(&discovery.enabled());
    let before = unix_now();
    read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap();
    // the panel of the device, not this tool, changes the value
    fake.panel(Unit::sub(1, 1), 5202, json!(8.5));
    assert_eq!(read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap(), 1, "the next round sees the change");
    let (_, log) = call(&state, &cookie, &csrf, "GET", "/api/changes?origin=outside", None).await;
    assert_eq!(log["total"], 1, "{log}");
    let entry = &log["entries"][0];
    assert_eq!(
        (entry["actor"].as_str(), entry["origin"].as_str(), entry["scope"].as_str(), entry["new"].as_f64(), entry["username"].clone(), entry["sign_in"].clone()),
        (Some("<external>"), Some("outside"), Some("device"), Some(8.5), Value::Null, Value::Null),
        "{entry}"
    );
    let (after, at) = (entry["after"].as_i64().unwrap(), entry["at"].as_i64().unwrap());
    assert!(before <= after && after < at, "only the span between the last read of the old value and the first of the new one is known: {entry}");
    assert_eq!(call(&state, &cookie, &csrf, "GET", "/api/changes?origin=tool", None).await.1["total"], 0, "no change of this tool");
    assert_eq!(call(&state, &cookie, &csrf, "GET", "/api/changes?scope=local", None).await.1["total"], 0, "no local setting");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn no_password_token_or_session_secret_reaches_any_entry_of_the_change_log() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let data = data_directory("secrets");
    let state = started(&fake, &data, &[]).await;
    // the sign-in stores the recorder login, a write and a save of the settings page follow
    let (status, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
    assert_eq!(status, StatusCode::OK);
    let (_, sealed) = state.store.as_ref().unwrap().recorder_login().await.unwrap().expect("the sign-in stored the login");
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 19.5 }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/settings", Some(json!({ "operating": { "HISTORY_MAX_POINTS": "700" } }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/recorder/login/clear", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let key = std::fs::read_to_string(data.join("recorder.key")).unwrap().trim().to_owned();
    let secrets = [
        ("the password", "Recorder-Secret-1!".to_owned()),
        ("the encrypted password", sealed),
        ("the key of the data directory", key),
        ("the CSRF token", csrf.clone()),
        ("the session", cookie.trim_start_matches("sid=").to_owned()),
    ];
    // every text column of every row, read past the store
    let rows = sqlx::query("SELECT unit, setting, old_reading, new_reading, username, requested_reading, actor_identity, items FROM change_log").fetch_all(&raw_database().await).await.unwrap();
    assert!(rows.len() >= 4, "the sign-in, the write, the save and the removal: {}", rows.len());
    for row in &rows {
        let text: String = (0..8).filter_map(|i| row.try_get::<Option<String>, _>(i).ok().flatten()).collect::<Vec<_>>().join(" ");
        for (what, secret) in &secrets {
            assert!(!text.contains(secret.as_str()), "{what} in the change log: {text}");
        }
    }
    state.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

/// What `GET /api/export` answered: status and headers, the bytes of the body up to its end or to
/// the error that broke it off, and that error.
struct Download {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    bytes: Vec<u8>,
    error: Option<String>,
}

/// The answer of the export as far as its headers; the body is not read yet, so the export waits
/// on its full channel with its snapshot open.
async fn start_download(state: &Arc<AppState>, cookie: &str, uri: &str) -> axum::response::Response {
    let request = Request::get(uri).header(header::COOKIE, cookie).body(Body::empty()).unwrap();
    router(state.clone()).oneshot(request).await.unwrap()
}

async fn finish_download(response: axum::response::Response) -> Download {
    let (parts, mut body) = response.into_parts();
    let (mut bytes, mut error) = (Vec::new(), None);
    while let Some(frame) = body.frame().await {
        match frame {
            Ok(frame) => {
                if let Ok(data) = frame.into_data() {
                    bytes.extend_from_slice(&data);
                }
            }
            Err(e) => {
                error = Some(e.to_string());
                break;
            }
        }
    }
    Download { status: parts.status, headers: parts.headers, bytes, error }
}

/// The export of the areas in `query`, for example `areas=series,log&csv=1`.
async fn download(state: &Arc<AppState>, cookie: &str, query: &str) -> Download {
    finish_download(start_download(state, cookie, &format!("/api/export?{query}")).await).await
}

/// The text as the value of a form field.
fn form_encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A POST of a form to `route` with the session cookie; `site` is the value of `Sec-Fetch-Site` a browser would send.
async fn post_with(state: &Arc<AppState>, route: &str, cookie: &str, fields: &[(&str, &str)], site: Option<&str>) -> Download {
    let body = fields.iter().map(|(k, v)| format!("{}={}", form_encoded(k), form_encoded(v))).collect::<Vec<_>>().join("&");
    let mut request = Request::post(route).header(header::COOKIE, cookie).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(site) = site {
        request = request.header("sec-fetch-site", site);
    }
    finish_download(router(state.clone()).oneshot(request.body(Body::from(body)).unwrap()).await.unwrap()).await
}

/// The same POST with the header `Content-Length` that a browser sends; `post_with` sends none, so the length is known only by reading.
async fn post_declared(state: &Arc<AppState>, route: &str, cookie: &str, fields: &[(&str, &str)]) -> Download {
    let body = fields.iter().map(|(k, v)| format!("{}={}", form_encoded(k), form_encoded(v))).collect::<Vec<_>>().join("&");
    let request = Request::post(route)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::CONTENT_LENGTH, body.len())
        .body(Body::from(body))
        .unwrap();
    finish_download(router(state.clone()).oneshot(request).await.unwrap()).await
}

/// The download of the page: a POST of a form to `/api/export`.
async fn post_download(state: &Arc<AppState>, cookie: &str, fields: &[(&str, &str)]) -> Download {
    post_with(state, "/api/export", cookie, fields, None).await
}

const EVERYTHING: &str = "areas=current,series,log,config";
const SERIES_AND_CSV: &str = "areas=series&csv=1";

/// The JSON file of a complete download.
fn json_of(download: &Download) -> Value {
    assert_eq!(download.status, StatusCode::OK, "{}", String::from_utf8_lossy(&download.bytes));
    assert_eq!(download.error, None, "the download ended with an error");
    assert_eq!(download.headers[header::CONTENT_TYPE], "application/json");
    serde_json::from_slice(&download.bytes).expect("the file is JSON")
}

/// The files of a complete ZIP download, read by the `zip` crate, which checks every checksum.
fn zip_files(download: &Download) -> BTreeMap<String, Vec<u8>> {
    assert_eq!(download.status, StatusCode::OK, "{}", String::from_utf8_lossy(&download.bytes));
    assert_eq!(download.error, None, "the download ended with an error");
    assert_eq!(download.headers[header::CONTENT_TYPE], "application/zip");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(download.bytes.clone())).expect("a valid ZIP archive");
    (0..archive.len())
        .map(|i| {
            let mut file = archive.by_index(i).unwrap();
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut file, &mut data).unwrap();
            (file.name().unwrap().into_owned(), data)
        })
        .collect()
}

/// The records of a CSV file as the service writes it: a byte order mark, semicolons, CR LF, and
/// quotation marks around a text that needs them.
fn csv_records(bytes: &[u8]) -> Vec<Vec<String>> {
    let text = std::str::from_utf8(bytes).expect("UTF-8");
    let text = text.strip_prefix('\u{feff}').expect("the byte order mark");
    let (mut records, mut record, mut field, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            (true, '"') => quoted = false,
            (true, c) => field.push(c),
            (false, '"') => quoted = true,
            (false, ';') => record.push(std::mem::take(&mut field)),
            (false, '\r') => {}
            (false, '\n') => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            (false, c) => field.push(c),
        }
    }
    records
}

/// The rows of a table of an area of the JSON file by column name.
fn table_rows(export: &Value, area: &str, table: &str) -> Vec<BTreeMap<String, Value>> {
    let t = &export[area]["tables"][table];
    let names: Vec<&str> = t["columns"].as_array().unwrap_or_else(|| panic!("{area}/{table} is not in the file")).iter().map(|c| c["name"].as_str().unwrap()).collect();
    t["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| names.iter().zip(row.as_array().unwrap()).map(|(name, value)| ((*name).to_owned(), value.clone())).collect())
        .collect()
}

async fn count_of(database: &sqlx::AnyPool, table: &str) -> i64 {
    sqlx::query(AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}"))).fetch_one(database).await.unwrap().try_get(0).unwrap()
}

async fn statement(database: &sqlx::AnyPool, sql: &str) {
    sqlx::query(AssertSqlSafe(sql.to_owned())).execute(database).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
}

const SERIES_TABLES: [&str; 7] = ["history_raw", "history_aggregate", "history_meta", "recorder_timing", "energy_quarter", "energy_pause", "energy_model_topology"];
const LOG_TABLES: [&str; 2] = ["settings_history", "change_log"];
const CONFIG_TABLES: [&str; 3] = ["operating_settings", "energy_settings", "user_view"];

/// A history with every kind of row: readings with missing values, a series with no unit and a
/// newest sample without a value, aggregates, a device write, saved settings, a tariff, a view, and
/// estimated energy of a heat pump consumer and of an immersion heater.
async fn filled(state: &Arc<AppState>, cookie: &str, csrf: &str, start: i64) {
    let store = state.store.as_ref().unwrap();
    for i in 0..12 {
        store
            .insert(start + i * 60, &[("controller/1115".into(), Some(i as f64 / 2.0)), ("1/1/5003".into(), if i % 4 == 0 { None } else { Some(1.0) })])
            .await
            .unwrap();
    }
    store.insert(start + 11 * 60 + 1, &[("1/1/1002".into(), None)]).await.unwrap();
    store.maintain(start + 3600, None, None, EVERY_ROUND).await.unwrap();
    let (status, body) = call(state, cookie, csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 21.0 }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(state, cookie, csrf, "POST", "/api/settings", Some(json!({ "operating": { "HISTORY_MAX_POINTS": "600" } }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(state, cookie, csrf, "POST", "/api/energy/settings", Some(tariff(None))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(state, cookie, csrf, "POST", "/api/view", Some(json!({ "level": "expert", "layout": { "version": 1, "visits": 1, "hidden": ["grid"] } }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let database = raw_database().await;
    statement(&database, "DELETE FROM energy_model_topology").await;
    statement(&database, &format!("INSERT INTO energy_pause (t, a, b, c) VALUES ({start}, 1.5, 0.0, NULL)")).await;
    statement(&database, &format!("INSERT INTO energy_model_topology (id, signature, since_time) VALUES (1, 'test-circuit-configuration', {start})")).await;
    for (bucket, consumer, amount) in [(start, "hot_water", "0.25"), (start + 900, "circuit_1_1", "1.5"), (start + 900, "heater_hot_water", "0.5")] {
        statement(&database, &format!("INSERT INTO energy_quarter (bucket, consumer, amount, covered) VALUES ({bucket}, '{consumer}', {amount}, 900)")).await;
    }
}

#[tokio::test]
async fn every_choice_is_one_json_file_that_holds_only_the_chosen_areas() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    let tables = |area: &str| -> Vec<&'static str> {
        match area {
            "series" => SERIES_TABLES.to_vec(),
            "log" => LOG_TABLES.to_vec(),
            "config" => CONFIG_TABLES.to_vec(),
            _ => Vec::new(),
        }
    };
    for areas in [vec!["current"], vec!["series"], vec!["log"], vec!["config"], vec!["current", "config"], vec!["series", "log", "config"], vec!["current", "series", "log", "config"]] {
        let answer = download(&state, &cookie, &format!("areas={}", areas.join(","))).await;
        let export = json_of(&answer);
        let disposition = answer.headers[header::CONTENT_DISPOSITION].to_str().unwrap();
        assert!(disposition.starts_with("attachment; filename=\"meiertobler-export-") && disposition.ends_with(".json\""), "{disposition}");
        assert_eq!(answer.headers[header::CACHE_CONTROL], "no-store");
        let mut keys: Vec<&str> = export.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut expected: Vec<&str> = ["format", "header", "integrity", "schema_version"].into_iter().chain(areas.iter().copied()).collect();
        expected.sort_unstable();
        assert_eq!(keys, expected, "{areas:?}");
        assert_eq!(export["header"]["selection"], json!({ "areas": areas, "csv": false }));
        assert_eq!(export["integrity"]["complete"], true);
        // nothing of an area that was not chosen, also not through the header
        let text = String::from_utf8_lossy(&answer.bytes);
        for area in ["series", "log", "config"].into_iter().filter(|a| !areas.contains(a)) {
            for table in tables(area).into_iter().filter(|t| *t != "user_view") {
                assert!(!text.contains(&format!("\"{table}\"")), "{table} in the file of {areas:?}");
            }
        }
        let mut listed: Vec<&str> = export["header"]["tables"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        let mut wanted: Vec<&str> = areas.iter().flat_map(|a| tables(a)).collect();
        listed.sort_unstable();
        wanted.sort_unstable();
        assert_eq!(listed, wanted, "{areas:?}");
        for table in &listed {
            let area = areas.iter().find(|a| tables(a).contains(table)).unwrap();
            assert_eq!(export["integrity"]["rows"][*table], export[*area]["tables"][*table]["rows"].as_array().unwrap().len(), "{table}");
        }
    }
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn the_time_series_hold_every_stored_row_with_their_units_and_their_explanations() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let start = 1_700_000_040;
    filled(&state, &cookie, &csrf, start).await;
    let database = raw_database().await;
    let export = json_of(&download(&state, &cookie, "areas=series").await);
    let series = &export["series"];
    assert_eq!(series["tables"].as_object().unwrap().len(), SERIES_TABLES.len());
    for table in SERIES_TABLES {
        let counted = count_of(&database, table).await;
        assert_eq!(table_rows(&export, "series", table).len() as i64, counted, "{table}");
        let listed = export["header"]["tables"].as_array().unwrap().iter().find(|t| t["name"] == table).unwrap();
        assert_eq!(listed["rows"].as_i64(), Some(counted), "{table}");
    }
    // the first and the last time are the database minimum and maximum, and the rows at both ends are in the file
    let (first, last): (i64, i64) = {
        let row = sqlx::query("SELECT MIN(t), MAX(t) FROM history_raw").fetch_one(&database).await.unwrap();
        (row.try_get(0).unwrap(), row.try_get(1).unwrap())
    };
    assert_eq!((first, last), (start, start + 11 * 60 + 1));
    let listed = export["header"]["tables"].as_array().unwrap().iter().find(|t| t["name"] == "history_raw").unwrap().clone();
    assert_eq!((listed["earliest"].as_i64(), listed["latest"].as_i64()), (Some(first), Some(last)));
    assert_eq!((listed["earliest_iso"].as_str(), listed["latest_iso"].as_str()), (Some("2023-11-14T22:14:00+00:00"), Some("2023-11-14T22:25:01+00:00")));
    let raw = table_rows(&export, "series", "history_raw");
    assert_eq!((raw.iter().map(|r| r["t"].as_i64().unwrap()).min(), raw.iter().map(|r| r["t"].as_i64().unwrap()).max()), (Some(first), Some(last)));
    // a missing reading is a null and nothing else; a stored value is unchanged
    let missing: Vec<_> = raw.iter().filter(|r| r["series"] == "1/1/5003" && r["v"].is_null()).collect();
    assert_eq!(missing.len(), 3, "the readings 0, 4 and 8 are missing");
    assert_eq!(raw.iter().find(|r| r["series"] == "controller/1115" && r["t"] == start + 60).unwrap()["v"], json!(0.5));
    assert!(raw.iter().any(|r| r["series"] == "1/1/1002" && r["v"].is_null()));
    // the energy rows name their unit: kWh for a heat pump consumer, hours for an immersion heater
    let energy = table_rows(&export, "series", "energy_quarter");
    let pauses = table_rows(&export, "series", "energy_pause");
    assert_eq!(pauses.len(), 1);
    assert_eq!(pauses[0]["t"], start);
    assert_eq!(pauses[0]["t_iso"], "2023-11-14T22:14:00+00:00");
    assert_eq!(pauses[0]["a"], 1.5);
    assert_eq!(pauses[0]["b"], 0.0);
    assert!(pauses[0]["c"].is_null());
    let topology = table_rows(&export, "series", "energy_model_topology");
    assert_eq!(topology.len(), 1);
    assert_eq!(topology[0]["signature"], "test-circuit-configuration");
    assert_eq!(topology[0]["since_time"], start);
    assert!(!topology[0].contains_key("id"));
    let unit = |consumer: &str| energy.iter().find(|r| r["consumer"] == consumer).unwrap()["amount_unit"].clone();
    assert_eq!((unit("hot_water"), unit("circuit_1_1"), unit("heater_hot_water")), (json!("kWh"), json!("kWh"), json!("h")));
    let consumers: BTreeMap<String, Value> = series["consumers"].as_array().unwrap().iter().map(|c| (c["consumer"].as_str().unwrap().to_owned(), c["amount_unit"].clone())).collect();
    assert_eq!(consumers["heater_hot_water"], "h");
    // the series dictionary: a series with a unit, one without a unit (no physical unit, not a missing value)
    let dictionary: BTreeMap<String, Value> = series["series_dictionary"].as_array().unwrap().iter().map(|s| (s["series"].as_str().unwrap().to_owned(), s.clone())).collect();
    let catalogue = Catalogue::embedded();
    assert_eq!(dictionary["controller/1115"]["name"], json!(catalogue.find(Unit::Controller, 1115).unwrap().name));
    assert_eq!(dictionary["controller/1115"]["unit"], json!(catalogue.find(Unit::Controller, 1115).unwrap().unit));
    assert!(dictionary["1/1/5003"]["unit"].is_null() && dictionary["1/1/5003"]["catalogue_known"] == true, "no unit is not a missing datapoint");
    let unit_note = export["header"]["explanations"]["unit_null"].as_str().unwrap();
    assert!(unit_note.contains("no physical unit") && unit_note.contains("Reading availability is recorded separately"), "{unit_note}");
    // the descriptions of the columns say what the sources say
    let notes: BTreeMap<String, String> = {
        let column = |table: &str| export["series"]["tables"][table]["columns"].as_array().unwrap().clone();
        [("history_raw", "t"), ("history_aggregate", "n"), ("energy_quarter", "covered")]
            .into_iter()
            .map(|(table, name)| (format!("{table}.{name}"), column(table).into_iter().find(|c| c["name"] == name).unwrap()["note"].as_str().unwrap().to_owned()))
            .collect()
    };
    assert_eq!(notes["history_raw.t"], "Time of the stored sample. Its validity depends on the recorder_timing periods and the next observation; a gap can end validity before the next stored sample.");
    assert_eq!(notes["history_aggregate.n"], "Number of stored non-null samples in this bucket. Zero can mean a held earlier value or no usable value; inspect vmin, vavg and vmax.");
    let exported_aggregates = table_rows(&export, "series", "history_aggregate");
    assert!(exported_aggregates.iter().any(|row| row["coverage_runs"].as_array().is_some_and(|runs| !runs.is_empty())),
            "the JSON export contains the observed portions of a partial quarter");
    assert_eq!(notes["energy_quarter.covered"], "Seconds of the bucket covered by known input values: power for heat-pump consumers, switching state for electric heating elements.");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

/// A round of the recorder as the monitor holds it: what each series read gave.
fn round() -> std::collections::BTreeMap<Series, meiertobler_ui::metrics::Observation> {
    use meiertobler_ui::metrics::Observation;
    [
        (Series::new(Unit::Controller, 1115), Observation::Value(5.5)),
        (Series::new(Unit::sub(1, 1), 5003), Observation::Value(1.0)),
        (Series::new(Unit::sub(1, 1), 1002), Observation::Missing),
        (Series::new(Unit::sub(1, 2), 1002), Observation::Failed),
    ]
    .into_iter()
    .collect()
}

#[tokio::test]
async fn system_lists_only_recorded_unconnected_and_unsupported_points_without_reading_the_device() {
    use meiertobler_ui::device::DeviceError;
    use smartguard_fake::{Fault, FaultKind};

    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let requests = format!("http://{}/_fake/requests", fake.control_address);
    let client = reqwest::Client::new();
    fake.force(Unit::sub(1, 1), 1002, json!(-273.15));
    fake.force(Unit::sub(1, 2), 1002, Value::Null);
    fake.add_fault(Fault { kind: FaultKind::NotFound, path: Some("/datapoints/1101".into()), method: None });
    client.post(format!("http://{}/_fake/status", fake.control_address))
        .json(&json!({"unit": "1/1", "id": 5804, "status": 416}))
        .send().await.unwrap().error_for_status().unwrap();
    let credentials = recorder_login();
    let serial = 42424242;
    let before = unix_now();
    for (unit, id) in [(Unit::Controller, 1115), (Unit::sub(1, 1), 5003), (Unit::sub(1, 1), 1002), (Unit::sub(1, 2), 1002)] {
        state.device.get_value(&credentials, &unit.datapoint_path(serial, id)).await.unwrap();
    }
    assert_eq!(state.device.get_value(&credentials, &Unit::Controller.datapoint_path(serial, 1101)).await.unwrap_err(), DeviceError::NotFound);
    assert_eq!(state.device.get_value(&credentials, &Unit::sub(1, 1).datapoint_path(serial, 5804)).await.unwrap_err(), DeviceError::NotAvailable);
    let after = unix_now();
    client.delete(&requests).send().await.unwrap().error_for_status().unwrap();

    let (status, inactive) = call(&state, &cookie, &csrf, "GET", "/api/units/inactive", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(inactive.as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), ["1/1/1002", "1/1/5804"]);
    for at in inactive.as_object().unwrap().values() {
        assert!((before..=after).contains(&at.as_i64().unwrap()), "{inactive}");
    }
    let called: Vec<Value> = client.get(requests).send().await.unwrap().json().await.unwrap();
    assert!(called.is_empty());
}

#[tokio::test]
async fn current_exports_every_readable_point_of_the_discovered_parts_once_and_keeps_each_answer() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let control = format!("http://{}", fake.control_address);
    let client = reqwest::Client::new();
    let credentials = recorder_login();
    let identity = state.device.get(&credentials, meiertobler_ui::app::IDENTITY_PATH).await.unwrap();
    let versions = state.device.get(&credentials, meiertobler_ui::app::VERSIONS_PATH).await.unwrap();
    client.post(format!("{control}/_fake/values")).json(&json!({"unit":"1007/1","id":1114,"value":73})).send().await.unwrap().error_for_status().unwrap();
    client.post(format!("{control}/_fake/status")).json(&json!({"unit":"1/1","id":1002,"status":416})).send().await.unwrap().error_for_status().unwrap();
    client.delete(format!("{control}/_fake/requests")).send().await.unwrap().error_for_status().unwrap();
    let (_, checked) = call(&state, &cookie, &csrf, "GET", "/api/export/check?areas=current", None).await;
    assert_eq!(checked["available"], true);
    let untouched: Vec<Value> = client.get(format!("{control}/_fake/requests")).send().await.unwrap().json().await.unwrap();
    assert!(untouched.is_empty(), "the availability check sends no device request");
    let exported = json_of(&download(&state, &cookie, "areas=current").await);
    let current = &exported["current"];
    for (name, expected) in [("identity", identity), ("versions", versions)] {
        let document = &current["device"][name];
        assert_eq!(document["state"], "value");
        assert_eq!(document["raw"], expected, "the complete device document is retained");
        assert_eq!(serde_json::from_str::<Value>(document["raw_text"].as_str().unwrap()).unwrap(), expected);
        assert_eq!(document["http_status"], 200);
        assert!(document["requested_at"].as_i64().unwrap() <= document["received_at"].as_i64().unwrap());
    }
    let enabled = current["discovery"]["units"].as_array().unwrap().iter().filter(|unit| unit["config"]["enabled"] == true).filter_map(|unit| Unit::parse(unit["key"].as_str().unwrap())).filter(|unit| *unit != Unit::Controller);
    let wanted: std::collections::BTreeSet<String> = std::iter::once(Unit::Controller).chain(enabled).flat_map(|unit| Catalogue::embedded().datapoints_of(unit).map(move |dp| Series::new(unit, dp.id).key())).collect();
    let rows = current["observations"].as_array().unwrap();
    let got: std::collections::BTreeSet<String> = rows.iter().map(|row| row["series"].as_str().unwrap().to_owned()).collect();
    assert_eq!(got, wanted, "all readable catalogue points of every enabled discovered part");
    assert_eq!(rows.len(), got.len(), "one result per point");
    let mode = rows.iter().find(|row| row["series"] == "1007/1/1114").unwrap();
    assert_eq!((mode["raw"]["value"].clone(), mode["raw_value"].clone(), mode["reading"]["value"].clone(), mode["value"].clone()), (json!(73), json!(73), json!(73), json!(73)), "the mode stays an uninterpreted integer");
    let absent = rows.iter().find(|row| row["series"] == "1/1/1002").unwrap();
    assert_eq!((absent["state"].as_str(), absent["error"]["code"].as_str()), (Some("failed"), Some("device_not_available")));
    assert!(rows.iter().any(|row| row["series"] == "1/1/5201" && row["state"] == "value"), "a point failure does not omit later points");
    let begin = current["capture_started_at"].as_i64().unwrap();
    let end = current["capture_finished_at"].as_i64().unwrap();
    assert!(begin <= end);
    for row in rows {
        let from = row["requested_at"].as_i64().unwrap();
        let to = row["received_at"].as_i64().unwrap();
        assert!(begin <= from && from <= to && to <= end, "each response has its own interval: {row}");
    }
    let requests: Vec<Value> = client.get(format!("{control}/_fake/requests")).send().await.unwrap().json().await.unwrap();
    assert!(requests.iter().all(|request| request["method"] == "GET"), "the capture makes no device write");
    for path in [meiertobler_ui::app::IDENTITY_PATH, meiertobler_ui::app::VERSIONS_PATH] {
        assert_eq!(requests.iter().filter(|request| request["path"] == path).count(), 1, "one document read per download: {path}");
    }
    for series in wanted {
        let series = Series::parse(&series).unwrap();
        let path = series.unit.datapoint_path(42424242, series.id);
        let times = requests.iter().filter(|request| request["path"] == path).count();
        assert_eq!(times, if series.unit == Unit::Controller && series.id == 1101 { 2 } else { 1 }, "{path}: discovery reads identification once before the point capture");
    }
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn fresh_current_redacts_credentials_in_raw_json_raw_text_and_discovery() {
    let (fake, state, cookie, _) = logged_in(&[]).await;
    let client = reqwest::Client::new();
    let control = format!("http://{}", fake.control_address);
    client.post(format!("{control}/_fake/values")).json(&json!({"unit":"controller","id":1115,"value":{"token":"FOREIGN-RAW-TOKEN","key":"FOREIGN-RAW-KEY","value":4}})).send().await.unwrap().error_for_status().unwrap();
    client.post(format!("{control}/_fake/config")).json(&json!({"unit":"1/1","config":{"enabled":true,"label":"Test","password":"FOREIGN-CONFIG-PASSWORD","key":"FOREIGN-CONFIG-KEY"}})).send().await.unwrap().error_for_status().unwrap();
    client.post(format!("{control}/_fake/config")).json(&json!({"unit":"1/3","config":{"enabled":false,"label":"Disabled circuit"}})).send().await.unwrap().error_for_status().unwrap();
    client.post(format!("{control}/_fake/faults")).json(&Fault { kind: FaultKind::NotFound, path: Some(meiertobler_ui::app::VERSIONS_PATH.into()), method: Some("GET".into()) }).send().await.unwrap().error_for_status().unwrap();
    let file = download(&state, &cookie, "areas=current").await;
    let exported = json_of(&file);
    let text = String::from_utf8(file.bytes).unwrap();
    for forbidden in ["FOREIGN-RAW-TOKEN", "FOREIGN-RAW-KEY", "FOREIGN-CONFIG-PASSWORD", "FOREIGN-CONFIG-KEY", "Recorder-Secret-1!", cookie.trim_start_matches("sid=")] {
        assert!(!text.contains(forbidden), "a credential leaked through a raw or derived representation");
    }
    let rows = exported["current"]["observations"].as_array().unwrap();
    let outside = rows.iter().find(|row| row["series"] == "controller/1115").unwrap();
    assert_eq!(outside["state"], "invalid");
    assert_eq!(outside["raw"]["value"]["token"], "<redacted>");
    assert!(outside["raw_text"].as_str().unwrap().contains("<redacted>"));
    let units = exported["current"]["discovery"]["units"].as_array().unwrap();
    let wanted: Vec<String> = std::iter::once(Unit::Controller).chain(catalogue::FIXED_UNITS).chain(catalogue::HEAT_PUMP_INSTANCES.map(|instance| Unit::sub(1007, instance))).map(|unit| unit.key()).collect();
    assert_eq!(units.iter().map(|unit| unit["key"].as_str().unwrap().to_owned()).collect::<Vec<_>>(), wanted, "typed part identities survive raw secret redaction");
    let disabled = units.iter().find(|unit| unit["key"] == "1/3").unwrap();
    assert_eq!((disabled["config"]["label"].as_str(), disabled["config"]["enabled"].as_bool()), (Some("Disabled circuit"), Some(false)));
    let enabled = units.iter().find(|unit| unit["key"] == "1/1").unwrap();
    assert_eq!((enabled["config"]["label"].as_str(), enabled["config"]["enabled"].as_bool()), (Some("Test"), Some(true)));
    assert_eq!(enabled["config"]["raw"]["key"], "<redacted>");
    assert_eq!(exported["current"]["device"]["versions"]["state"], "failed");
    assert_eq!(exported["current"]["device"]["versions"]["error"]["code"], "device_not_found");
    assert_eq!(exported["current"]["device"]["identity"]["state"], "value");
    assert!(rows.iter().any(|row| row["series"] == "1007/1/1114" && row["state"] == "value"), "a local document failure preserves the remaining device reads");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_global_current_read_failure_stops_device_requests_and_names_every_unattempted_point() {
    let (fake, state, cookie, _) = logged_in(&[("SMARTGUARD_TIMEOUT", "1s")]).await;
    let control = format!("http://{}", fake.control_address);
    let client = reqwest::Client::new();
    client.post(format!("{control}/_fake/faults")).json(&Fault { kind: FaultKind::Slow, path: Some("/datapoints/1115".into()), method: Some("GET".into()) }).send().await.unwrap().error_for_status().unwrap();
    client.delete(format!("{control}/_fake/requests")).send().await.unwrap().error_for_status().unwrap();
    let exported = json_of(&download(&state, &cookie, "areas=current").await);
    let current = &exported["current"];
    let rows = current["observations"].as_array().unwrap();
    assert_eq!(current["all_attempted"], false);
    assert_eq!(current["stopped"]["code"], "device_timeout");
    let stopped = rows.iter().position(|row| row["series"] == "controller/1115").unwrap();
    assert_eq!(rows[stopped]["state"], "failed");
    assert!(rows[stopped + 1..].iter().all(|row| row["state"] == "not_attempted" && row["requested_at"].is_null() && row["raw"].is_null()), "every later planned point is explicit and unattempted");
    let requests: Vec<Value> = client.get(format!("{control}/_fake/requests")).send().await.unwrap().json().await.unwrap();
    assert!(requests.iter().all(|request| !request["path"].as_str().unwrap().ends_with("/datapoints/5201")), "no later point request follows the timeout");
    assert_eq!(json_of(&download(&state, &cookie, "areas=config").await)["integrity"]["complete"], true);
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn unavailable_current_discovery_keeps_the_selected_stored_areas_and_the_earlier_monitor_round() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    let prior = unix_now() - 30;
    state.monitor.round_read(prior, round());
    let client = reqwest::Client::new();
    client.post(format!("http://{}/_fake/drop", fake.control_address)).json(&json!({"count":2,"path":"/config"})).send().await.unwrap().error_for_status().unwrap();
    let exported = json_of(&download(&state, &cookie, EVERYTHING).await);
    assert_eq!(exported["integrity"]["complete"], true, "a failed fresh capture does not discard retained data");
    assert_eq!(exported["current"]["capture_state"], "failed");
    assert_eq!(exported["current"]["capture_error"]["code"], "device_unreachable");
    assert_eq!(exported["current"]["observations"], json!([]), "the earlier round is never substituted as fresh data");
    assert_eq!(exported["current"]["recorder_snapshot"]["round"]["last_successful_round"], prior);
    assert_eq!(exported["current"]["recorder_snapshot"]["observations"].as_array().unwrap().len(), 4);
    assert!(!table_rows(&exported, "series", "history_raw").is_empty());
    assert!(!table_rows(&exported, "log", "change_log").is_empty());
    assert!(!table_rows(&exported, "config", "operating_settings").is_empty());
    assert!(exported["config"]["effective_operating"].as_array().unwrap().len() > 5);
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_refused_device_login_still_refuses_the_download_and_invalidates_its_session() {
    let (fake, state, cookie, _) = logged_in(&[]).await;
    let client = reqwest::Client::new();
    client.post(format!("http://{}/_fake/faults", fake.control_address)).json(&Fault { kind: FaultKind::Unauthorized, path: Some("/datapoints/1115".into()), method: Some("GET".into()) }).send().await.unwrap().error_for_status().unwrap();
    let refused = download(&state, &cookie, EVERYTHING).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    let error: Value = serde_json::from_slice(&refused.bytes).unwrap();
    assert_eq!(error["code"], "device_login_refused");
    client.delete(format!("http://{}/_fake/faults", fake.control_address)).send().await.unwrap().error_for_status().unwrap();
    assert_eq!(download(&state, &cookie, "areas=config").await.status, StatusCode::UNAUTHORIZED, "removing the device fault does not restore a refused session");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_current_download_cancelled_while_waiting_for_the_device_releases_its_slot_without_more_reads() {
    use std::future::Future;
    use std::task::Poll;
    let (fake, state, cookie, _) = logged_in(&[]).await;
    let client = reqwest::Client::new();
    let control = format!("http://{}", fake.control_address);
    client.post(format!("{control}/_fake/faults")).json(&Fault { kind: FaultKind::Slow, path: Some("/datapoints/1115".into()), method: Some("GET".into()) }).send().await.unwrap().error_for_status().unwrap();
    client.delete(format!("{control}/_fake/requests")).send().await.unwrap().error_for_status().unwrap();
    let credentials = recorder_login();
    let path = Unit::Controller.datapoint_path(42424242, 1115);
    let mut occupied = Box::pin(state.device.get(&credentials, &path));
    futures_util::future::poll_fn(|cx| { assert!(occupied.as_mut().poll(cx).is_pending()); Poll::Ready(()) }).await;
    let mut pending = Box::pin(start_download(&state, &cookie, "/api/export?areas=current,config"));
    futures_util::future::poll_fn(|cx| { assert!(pending.as_mut().poll(cx).is_pending()); Poll::Ready(()) }).await;
    assert_eq!(state.export_slots.available_permits(), 0);
    tokio::task::yield_now().await;
    drop(pending);
    tokio::time::timeout(Duration::from_secs(5), async {
        while state.export_slots.available_permits() != 1 { tokio::task::yield_now().await; }
    }).await.expect("the cancelled capture releases its place while the unrelated device request still owns the lock");
    occupied.await.unwrap();
    let requests: Vec<Value> = client.get(format!("{control}/_fake/requests")).send().await.unwrap().json().await.unwrap();
    assert_eq!(requests.len(), 1, "only the unrelated request reaches the device; the cancelled capture sends none");
    assert!(requests[0]["path"].as_str().unwrap().ends_with("/datapoints/1115"));
    assert_eq!(json_of(&download(&state, &cookie, "areas=config").await)["integrity"]["complete"], true);
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn the_current_readings_are_the_last_round_of_the_recorder_with_value_missing_and_failed() {
    use meiertobler_ui::device::DeviceError;
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    // before the first round the file says so, and the stored samples are no current state
    let before = json_of(&download(&state, &cookie, "areas=current").await);
    assert_eq!(before["current"]["recorder_snapshot"]["round"]["state"], "none");
    assert!(before["current"]["recorder_snapshot"]["round"]["message"].as_str().unwrap().contains("No round"), "{}", before["current"]["recorder_snapshot"]["round"]);
    assert_eq!(before["current"]["recorder_snapshot"]["observations"], json!([]), "no empty fake: nothing from the stored samples");
    assert!(before["current"]["recorder_snapshot"]["recorder"].get("series").is_some(), "the state of the recorder");
    // a round: each observation keeps its state
    let t = unix_now() - 20;
    state.monitor.round_read(t, round());
    let export = json_of(&download(&state, &cookie, "areas=current").await);
    let current = &export["current"]["recorder_snapshot"];
    assert_eq!((current["round"]["state"].as_str(), current["round"]["last_successful_round"].as_i64()), (Some("read"), Some(t)));
    assert!(current["round"]["age_seconds"].as_i64().unwrap() >= 20 && current["round"]["last_successful_round_iso"].as_str().is_some());
    let observations: BTreeMap<String, Value> = current["observations"].as_array().unwrap().iter().map(|o| (o["series"].as_str().unwrap().to_owned(), o.clone())).collect();
    assert_eq!(observations.keys().map(String::as_str).collect::<Vec<_>>(), vec!["1/1/1002", "1/1/5003", "1/2/1002", "controller/1115"]);
    let outdoor = &observations["controller/1115"];
    assert_eq!((outdoor["state"].as_str(), outdoor["value"].as_f64(), outdoor["t"].as_i64()), (Some("value"), Some(5.5), Some(t)));
    assert_eq!(outdoor["unit"], json!(Catalogue::embedded().find(Unit::Controller, 1115).unwrap().unit));
    assert_eq!(outdoor["stale"], false, "a round of 20 seconds ago is not stale");
    let no_unit = &observations["1/1/5003"];
    assert!(no_unit["unit"].is_null() && no_unit["value"].as_f64() == Some(1.0) && no_unit["state"] == "value", "a value without a physical unit is a value");
    assert_eq!((observations["1/1/1002"]["state"].as_str(), observations["1/1/1002"]["value"].is_null()), (Some("missing"), true));
    assert_eq!((observations["1/2/1002"]["state"].as_str(), observations["1/2/1002"]["value"].is_null()), (Some("failed"), true), "missing and failed stay apart");
    let text = String::from_utf8_lossy(&serde_json::to_vec(&export).unwrap()).into_owned();
    assert!(!text.contains("history_raw") && !text.contains("operating_settings") && !text.contains("change_log"), "no table of another area");
    // an old round is stale
    state.monitor.round_read(1_700_000_000, round());
    let old = json_of(&download(&state, &cookie, "areas=current").await);
    assert!(old["current"]["recorder_snapshot"]["observations"].as_array().unwrap().iter().all(|o| o["stale"] == true));
    // a failed round has no readings and says so
    state.monitor.round_failed(&DeviceError::Unauthorized);
    let failed = json_of(&download(&state, &cookie, "areas=current").await);
    assert_eq!((failed["current"]["recorder_snapshot"]["round"]["state"].as_str(), failed["current"]["recorder_snapshot"]["observations"].clone()), (Some("failed"), json!([])));
    assert_eq!(failed["current"]["recorder_snapshot"]["round"]["last_successful_round"], 1_700_000_000);
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn the_log_keeps_events_and_observation_intervals_apart_and_every_event_is_in_it() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    let database = raw_database().await;
    // more events than a page of the change log holds
    for n in 0..60 {
        statement(
            &database,
            &format!("INSERT INTO change_log (change_id, unit, datapoint, changed_at, new_reading, origin) VALUES ('seed-{n:04}', '1/1', 5202, {}, '20.5', 'outside')", 1_700_000_100 + n),
        )
        .await;
    }
    let export = json_of(&download(&state, &cookie, "areas=log").await);
    assert_eq!(export["log"]["tables"].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), vec!["change_log", "settings_history"]);
    let events = table_rows(&export, "log", "change_log");
    assert_eq!(events.len() as i64, count_of(&database, "change_log").await);
    assert!(events.len() > 60);
    assert!(events.iter().any(|r| r["change_id"] == "seed-0059"), "an event of the last page is in the file");
    let write = events.iter().find(|r| r["unit"] == "1/1" && r["datapoint"] == 5201).expect("the device write");
    assert_eq!((write["username"].as_str(), write["origin"].as_str(), write["actor_identity"].as_str(), write["outcome"].as_str()), (Some("recorder"), Some("tool"), Some("device:recorder"), Some("confirmed")));
    assert_eq!(write["new_reading"], json!(21.0));
    let intervals = table_rows(&export, "log", "settings_history");
    assert_eq!(intervals.len() as i64, count_of(&database, "settings_history").await);
    assert!(intervals[0].contains_key("since") && intervals[0].contains_key("seen") && !intervals[0].contains_key("change_id"));
    // the saves of the settings are events of the log although the configuration is not chosen
    assert!(events.iter().any(|r| r["unit"] == "settings"));
    // only the datapoints of the log have a dictionary entry, nothing of the time series
    let dictionary: Vec<&str> = export["log"]["series_dictionary"].as_array().unwrap().iter().map(|s| s["series"].as_str().unwrap()).collect();
    assert!(dictionary.contains(&"1/1/5201") && dictionary.contains(&"1/1/5202"), "{dictionary:?}");
    assert!(!dictionary.contains(&"controller/1115") && !dictionary.contains(&"1/1/5003"), "{dictionary:?}");
    assert!(export.get("series").is_none() && export.get("config").is_none());
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn the_user_configuration_holds_the_values_the_tariffs_the_effective_settings_and_only_the_own_view() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    let other = state.sessions.create_for(recorder_login(), 42424242, "Anna Muster".into(), Some("other-subject".into()), None, false);
    let (status, body) = call(&state, &format!("sid={}", other.id), &other.csrf, "POST", "/api/view", Some(json!({ "level": "beginner", "layout": { "version": 1, "visits": 1, "hidden": ["outdoor"] } }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let export = json_of(&download(&state, &cookie, "areas=config").await);
    let operating = table_rows(&export, "config", "operating_settings");
    assert_eq!((operating[0]["name"].as_str(), operating[0]["username"].as_str()), (Some("HISTORY_MAX_POINTS"), Some("recorder")));
    let effective: BTreeMap<String, Value> = export["config"]["effective_operating"].as_array().unwrap().iter().map(|f| (f["name"].as_str().unwrap().to_owned(), f.clone())).collect();
    assert!(effective["HISTORY_MAX_POINTS"]["value"].to_string().contains("600"), "the value in effect: {}", effective["HISTORY_MAX_POINTS"]);
    assert_eq!(effective["HISTORY_MAX_POINTS"]["dialog"], "600");
    assert!(!effective["RECORDER_INTERVAL"]["source"].is_null() && effective["RECORDER_INTERVAL"]["source"] != effective["HISTORY_MAX_POINTS"]["source"], "each value names its source");
    let energy = table_rows(&export, "config", "energy_settings");
    let names: Vec<&str> = energy.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["options", "period:2026-01-01"]);
    assert_eq!(energy[1]["document"]["components"][0]["name"], "Energie");
    let view = table_rows(&export, "config", "user_view");
    assert_eq!(view.len(), 1, "only the view of the user who exports");
    assert!(view[0]["layout"].to_string().contains("grid") && !view[0]["layout"].to_string().contains("outdoor"));
    assert!(!view[0].contains_key("user_key"));
    // Without supplied browser settings, the export explicitly reports source not_provided.
    assert_eq!(export["config"]["browser_preferences"], json!({ "source": "not_provided" }));
    // the settings the page passes are exported as they are after the strict check
    // the page posts them as a form, with the token of the session as a field
    let prefs = r#"{"language":"fr","view":{"level":"expert","layout":{"hidden":["grid"]}}}"#;
    let passed = json_of(&post_download(&state, &cookie, &[("areas", "config"), ("prefs", prefs), ("csrf", &csrf)]).await);
    assert_eq!(passed["config"]["browser_preferences"], json!({ "source": "browser", "language": "fr", "view": { "level": "expert", "layout": { "hidden": ["grid"] } } }));
    // a GET carries no settings of a browser: a prefs parameter in the address is not read
    let ignored = json_of(&download(&state, &cookie, &format!("areas=config&prefs={}", form_encoded(prefs))).await);
    assert_eq!(ignored["config"]["browser_preferences"], json!({ "source": "not_provided" }));
    // a manipulated parameter is refused before anything streams, and nothing of it is exported
    let refused = post_download(&state, &cookie, &[("areas", "config"), ("prefs", "{\"language\":\"xx\"}"), ("csrf", &csrf)]).await;
    let body: Value = serde_json::from_slice(&refused.bytes).unwrap();
    assert_eq!((refused.status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("export_bad_preferences")), "{body}");
    // the POST needs the token of the session in its body, and a request the browser marks as cross-site is refused
    for (what, fields, site) in [("no token", vec![("areas", "config")], None), ("a wrong token", vec![("areas", "config"), ("csrf", "wrong")], None), ("cross-site", vec![("areas", "config"), ("csrf", csrf.as_str())], Some("cross-site"))] {
        let answer = post_with(&state, "/api/export", &cookie, &fields, site).await;
        let body: Value = serde_json::from_slice(&answer.bytes).unwrap();
        assert_eq!((answer.status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("csrf")), "{what}: {body}");
        let answer = post_with(&state, "/api/export/check", &cookie, &fields, site).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{what} on the check");
    }
    let checked = post_with(&state, "/api/export/check", &cookie, &[("areas", "config"), ("prefs", prefs), ("csrf", &csrf)], None).await;
    assert_eq!(checked.status, StatusCode::OK, "the check takes the body that the download sends");
    let text = String::from_utf8_lossy(&serde_json::to_vec(&export).unwrap()).into_owned();
    assert!(!text.contains("recorder_login") || export["header"]["excluded"].to_string().contains("recorder_login"), "the credential table is named only as excluded");
    assert!(!export["config"]["tables"].as_object().unwrap().contains_key("recorder_login"));
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn the_time_series_with_csv_are_the_one_archive_and_the_log_stays_in_the_json() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let start = 1_700_000_040;
    filled(&state, &cookie, &csrf, start).await;
    let database = raw_database().await;
    for query in [SERIES_AND_CSV, "areas=series,log,config&csv=1"] {
        let answer = download(&state, &cookie, query).await;
        let files = zip_files(&answer);
        let disposition = answer.headers[header::CONTENT_DISPOSITION].to_str().unwrap();
        assert!(disposition.starts_with("attachment; filename=\"meiertobler-export-") && disposition.ends_with(".zip\""), "{disposition}");
        let stem = disposition.trim_start_matches("attachment; filename=\"").trim_end_matches(".zip\"").to_owned();
        let mut names: Vec<String> = files.keys().cloned().collect();
        names.sort();
        let mut expected: Vec<String> = SERIES_TABLES.iter().map(|t| format!("{t}.csv")).chain([format!("{stem}.json")]).collect();
        expected.sort();
        assert_eq!(names, expected, "the JSON file and one CSV file per table of the time series, and no other file: {query}");
        let export: Value = serde_json::from_slice(&files[&format!("{stem}.json")]).unwrap();
        assert_eq!(export["header"]["selection"]["csv"], true);
        assert_eq!(export["integrity"]["complete"], true);
        for table in SERIES_TABLES {
            let counted = count_of(&database, table).await;
            let csv = csv_records(&files[&format!("{table}.csv")]);
            assert_eq!(csv.len() as i64 - 1, counted, "{table}.csv has the rows of the table");
            assert_eq!(table_rows(&export, "series", table).len() as i64, counted, "{table} in the JSON file");
        }
        assert_eq!(query.contains("log"), export.get("log").is_some(), "the log is in the JSON file and in no CSV file");
        assert!(!files.keys().any(|n| n.contains("change_log") || n.contains("settings_history") || n.to_lowercase().contains("readme")));
        let raw = csv_records(&files["history_raw.csv"]);
        assert_eq!(raw[0], vec!["series", "t", "t_iso", "v"]);
        assert!(raw.iter().any(|r| r[0] == "1/1/5003" && r[3].is_empty()), "a missing reading is an empty field");
        assert_eq!(raw.iter().find(|r| r[0] == "controller/1115" && r[1] == (start + 60).to_string()).unwrap()[3], "0.5", "decimal point");
        let energy = csv_records(&files["energy_quarter.csv"]);
        assert_eq!(energy[0], vec!["bucket", "bucket_iso", "consumer", "amount", "amount_unit", "covered"]);
        assert!(energy.iter().any(|r| r[2] == "heater_hot_water" && r[4] == "h") && energy.iter().any(|r| r[2] == "hot_water" && r[4] == "kWh"));
        let pauses = csv_records(&files["energy_pause.csv"]);
        assert_eq!(pauses[0], vec!["t", "t_iso", "a", "b", "c"]);
        let pause = &pauses[1];
        assert_eq!(pause[0], start.to_string());
        assert_eq!(pause[1], "2023-11-14T22:14:00+00:00");
        assert_eq!(pause[2].parse::<f64>().unwrap(), 1.5);
        assert_eq!(pause[3].parse::<f64>().unwrap(), 0.0);
        assert!(pause[4].is_empty());
        // the archive as another program reads it: streamed entries have a data descriptor and the ZIP64 fields of their local header
        let bytes = &answer.bytes;
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 45, "version needed: ZIP64");
        assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]) & 0x0008, 0x0008, "sizes follow in a data descriptor");
        let (name, extra) = (usize::from(u16::from_le_bytes([bytes[26], bytes[27]])), usize::from(u16::from_le_bytes([bytes[28], bytes[29]])));
        assert!(extra >= 4 && u16::from_le_bytes([bytes[30 + name], bytes[31 + name]]) == 1, "a ZIP64 extra field in the local header");
    }
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn an_unusable_choice_is_refused_with_its_code_and_nothing_is_read() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    for (query, code) in [
        ("", "export_empty_selection"),
        ("areas=", "export_empty_selection"),
        ("csv=1", "export_empty_selection"),
        ("areas=current,log,config&csv=1", "export_csv_needs_series"),
        ("areas=current&csv=true", "export_csv_needs_series"),
        ("areas=everything", "export_unknown_area"),
        ("areas=series,tables", "export_unknown_area"),
    ] {
        for route in ["/api/export", "/api/export/check"] {
            let refused = finish_download(start_download(&state, &cookie, &format!("{route}?{query}")).await).await;
            let body: Value = serde_json::from_slice(&refused.bytes).unwrap();
            assert_eq!((refused.status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some(code)), "{route}?{query}: {body}");
        }
    }
    assert_eq!(state.export_slots.available_permits(), meiertobler_ui::export::MAX_RUNNING, "a refused choice takes no place");
    // the same choices with csv switched off are served, and `check` says which file to expect
    let (status, checked) = call(&state, &cookie, &csrf, "GET", "/api/export/check?areas=series&csv=1", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(checked["file"].as_str().unwrap().ends_with(".zip"));
    let (_, checked) = call(&state, &cookie, &csrf, "GET", "/api/export/check?areas=series,log", None).await;
    assert!(checked["file"].as_str().unwrap().ends_with(".json"), "{checked}");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_row_written_after_the_snapshot_is_not_in_the_export_and_the_recording_is_not_held_up() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let start = 1_700_000_040;
    filled(&state, &cookie, &csrf, start).await;
    let database = raw_database().await;
    let (raw_before, energy_before) = (count_of(&database, "history_raw").await, count_of(&database, "energy_quarter").await);
    // the headers are out, so the snapshot is taken and the counts are made; nobody reads the body, so the export waits
    let response = start_download(&state, &cookie, &format!("/api/export?{SERIES_AND_CSV}")).await;
    assert_eq!(response.status(), StatusCode::OK);
    state.store.as_ref().unwrap().insert(start + 100 * 60, &[("controller/1115".into(), Some(99.0))]).await.unwrap();
    statement(&database, &format!("INSERT INTO energy_quarter (bucket, consumer, amount, covered) VALUES ({}, 'hot_water', 0.5, 900)", start + 1800)).await;
    let answer = finish_download(response).await;
    let files = zip_files(&answer);
    assert_eq!(count_of(&database, "history_raw").await, raw_before + 1, "the new sample is in the database");
    assert_eq!(count_of(&database, "energy_quarter").await, energy_before + 1);
    let raw = csv_records(&files["history_raw.csv"]);
    assert_eq!(raw.len() as i64 - 1, raw_before, "history_raw.csv holds the rows of the snapshot");
    assert!(!raw.iter().any(|r| r[1] == (start + 100 * 60).to_string() || r[3] == "99"));
    assert_eq!(csv_records(&files["energy_quarter.csv"]).len() as i64 - 1, energy_before, "nor is the bucket of energy");
    let json_name = files.keys().find(|n| n.ends_with(".json")).unwrap().clone();
    let export: Value = serde_json::from_slice(&files[&json_name]).unwrap();
    assert_eq!(table_rows(&export, "series", "history_raw").len() as i64, raw_before);
    // the next export sees the new rows
    let again = json_of(&download(&state, &cookie, "areas=series").await);
    assert_eq!(table_rows(&again, "series", "history_raw").len() as i64, raw_before + 1);
    state.store.as_ref().unwrap().clear().await.unwrap();
}

/// Ends every other connection of the user of the test database: the database server loses them.
async fn lose_the_other_connections(database: &sqlx::AnyPool) {
    if url().starts_with("postgres") {
        statement(
            database,
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE usename = current_user AND datname = current_database() AND pid <> pg_backend_pid()",
        )
        .await;
        return;
    }
    let rows = sqlx::query("SELECT CAST(id AS SIGNED) FROM information_schema.processlist WHERE user = SUBSTRING_INDEX(USER(), '@', 1) AND id <> CONNECTION_ID()")
        .fetch_all(database)
        .await
        .unwrap();
    for row in rows {
        let id: i64 = row.try_get(0).unwrap();
        let _ = sqlx::query(AssertSqlSafe(format!("KILL {id}"))).execute(database).await;
    }
}

async fn wait_for_the_place(state: &Arc<AppState>) {
    for _ in 0..50 {
        if state.export_slots.available_permits() == meiertobler_ui::export::MAX_RUNNING {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the export did not give its place back");
}

#[tokio::test]
async fn a_database_connection_lost_during_the_export_cuts_the_json_and_the_archive_off() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    // a JSON file: ten tables, so the export waits in front of the sixth and the others are still to be read
    let response = start_download(&state, &cookie, "/api/export?areas=series,log,config").await;
    assert_eq!(response.status(), StatusCode::OK, "the headers are out before the first table is read");
    lose_the_other_connections(&raw_database().await).await;
    let broken = finish_download(response).await;
    assert!(broken.error.as_deref().is_some_and(|e| !e.is_empty()), "the body ends with an error, so the browser shows a failed download");
    assert!(broken.bytes.starts_with(b"{\"format\""), "a part of the file came out before the failure");
    assert!(serde_json::from_slice::<Value>(&broken.bytes).is_err(), "the part is no valid JSON, and has no integrity record");
    assert!(!String::from_utf8_lossy(&broken.bytes).contains("\"integrity\""));
    wait_for_the_place(&state).await;
    // an archive: the central directory is written only at the end
    let response = start_download(&state, &cookie, &format!("/api/export?{SERIES_AND_CSV}")).await;
    assert_eq!(response.status(), StatusCode::OK);
    lose_the_other_connections(&raw_database().await).await;
    let broken = finish_download(response).await;
    assert!(broken.error.is_some());
    assert!(broken.bytes.starts_with(b"PK"));
    assert!(zip::ZipArchive::new(std::io::Cursor::new(broken.bytes)).is_err(), "without its central directory the part is no ZIP file");
    wait_for_the_place(&state).await;
    assert!(json_of(&download(&state, &cookie, EVERYTHING).await)["integrity"]["complete"] == true, "the pool recovered: the next export is complete");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_table_the_database_cannot_read_ends_the_export_before_it_streams_with_the_cause() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    let database = raw_database().await;
    statement(&database, "ALTER TABLE history_aggregate RENAME TO history_aggregate_unread").await;
    let refused = download(&state, &cookie, "areas=series").await;
    let (_, unaffected) = call(&state, &cookie, &csrf, "GET", "/api/export/check?areas=config", None).await;
    let config = download(&state, &cookie, "areas=config").await;
    statement(&database, "ALTER TABLE history_aggregate_unread RENAME TO history_aggregate").await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE, "an ordinary JSON answer, because nothing was streamed yet");
    let body: Value = serde_json::from_slice(&refused.bytes).unwrap();
    assert_eq!(body["code"], "export_database", "{body}");
    assert!(body["params"]["detail"].as_str().unwrap().contains("history_aggregate"), "the cause names the table: {body}");
    assert_eq!(unaffected["available"], true);
    assert_eq!(json_of(&config)["integrity"]["complete"], true, "an area that does not read the table is not affected");
    assert_eq!(json_of(&download(&state, &cookie, "areas=series").await)["integrity"]["complete"], true, "with the table back the export works");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn one_export_runs_at_a_time() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    let first = start_download(&state, &cookie, &format!("/api/export?{SERIES_AND_CSV}")).await;
    assert_eq!(first.status(), StatusCode::OK);
    for route in ["/api/export", "/api/export/check"] {
        let second = finish_download(start_download(&state, &cookie, &format!("{route}?{SERIES_AND_CSV}")).await).await;
        assert_eq!(second.status, StatusCode::CONFLICT, "{route}: a second export is refused before any file is streamed");
        let body: Value = serde_json::from_slice(&second.bytes).unwrap();
        assert_eq!((second.status, body["code"].as_str()), (StatusCode::CONFLICT, Some("export_busy")), "{route}: {body}");
    }
    let files = zip_files(&finish_download(first).await);
    assert_eq!(files.len(), SERIES_TABLES.len() + 1, "one JSON document and one CSV per table");
    for table in SERIES_TABLES {
        assert!(files.contains_key(&format!("{table}.csv")), "missing {table} in the first export");
    }
    let (_, document) = files.iter().find(|(name, _)| name.ends_with(".json")).expect("export JSON");
    assert_eq!(serde_json::from_slice::<Value>(document).unwrap()["integrity"]["complete"], true);
    wait_for_the_place(&state).await;
    assert!(json_of(&download(&state, &cookie, "areas=current").await)["integrity"]["complete"] == true, "and the place is free again");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn the_export_needs_a_session_and_shows_another_user_only_what_the_interface_shows() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    for route in ["/api/export?areas=log", "/api/export/check?areas=log"] {
        let none = finish_download(start_download(&state, "sid=nothing", route).await).await;
        assert_eq!(none.status, StatusCode::UNAUTHORIZED, "{route}");
        assert_eq!(serde_json::from_slice::<Value>(&none.bytes).unwrap()["code"], "no_session");
    }
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/view", Some(json!({ "level": "expert", "layout": { "version": 1, "visits": 1, "hidden": ["grid"] } }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // a user without the right to change settings exports like any other signed-in user
    let other = state.sessions.create_for(recorder_login(), 42424242, "Anna Muster".into(), Some("other-subject".into()), None, false);
    let other_cookie = format!("sid={}", other.id);
    let (status, body) = call(&state, &other_cookie, &other.csrf, "POST", "/api/view", Some(json!({ "level": "beginner", "layout": { "version": 1, "visits": 1, "hidden": ["outdoor"] } }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mine = json_of(&download(&state, &cookie, "areas=log,config").await);
    let theirs = json_of(&download(&state, &other_cookie, "areas=log,config").await);
    let items = |export: &Value, identity: &str| {
        table_rows(export, "log", "change_log").into_iter().filter(|r| r["actor_identity"] == identity).map(|r| r["items"].to_string()).collect::<Vec<_>>().join(" ")
    };
    assert_eq!((table_rows(&mine, "log", "change_log").len(), table_rows(&theirs, "log", "change_log").len()), (2, 2), "the change history of both users is in both files");
    assert!(items(&mine, "device:recorder").contains("grid") && !items(&mine, "oidc:other-subject").contains("outdoor"), "the user reads his own arrangement and not the other one");
    assert!(items(&theirs, "oidc:other-subject").contains("outdoor") && !items(&theirs, "device:recorder").contains("grid"));
    assert!(items(&theirs, "device:recorder").contains("\"secret\":true") && items(&theirs, "device:recorder").contains("\"expert\""), "the mark that it changed, and the level, stay");
    let (my_view, their_view) = (table_rows(&mine, "config", "user_view"), table_rows(&theirs, "config", "user_view"));
    assert_eq!((my_view.len(), their_view.len()), (1, 1));
    assert_eq!((my_view[0]["view_level"].as_str(), their_view[0]["view_level"].as_str()), (Some("expert"), Some("beginner")));
    assert!(!my_view[0]["layout"].to_string().contains("outdoor") && !their_view[0]["layout"].to_string().contains("grid"));
    let hash = meiertobler_ui::recorder::user_key("device:recorder");
    assert!(!String::from_utf8_lossy(&serde_json::to_vec(&theirs).unwrap()).contains(&hash), "no file holds the hash of an identity");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn an_audit_item_that_cannot_be_projected_safely_never_reaches_the_file_raw() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    let database = raw_database().await;
    // events of another user, of an unknown user and of an owner that cannot be read, with items of every shape
    let seeds: [(&str, Option<&str>, &str); 7] = [
        // the stored owner has no JSON quotes: its raw text equals the identity of the caller, which proves nothing
        ("seed-broken-own", Some("device:recorder"), "[{\"part\":\"view\",\"setting\":\"layout\",\"old\":null,\"new\":{\"hidden\":[\"PRIVATEMARK7\"]},\"secret\":false}]"),
        ("seed-shape", Some("\"oidc:other\""), "{\"layout\":{\"hidden\":[\"PRIVATEMARK1\"]}}"),
        ("seed-broken", Some("\"oidc:other\""), "[{\"part\":\"view\",\"setting\":\"layout\",\"new\":{\"hidden\":[\"PRIVATEMARK2\"]}"),
        ("seed-nobody", None, "[{\"part\":\"view\",\"setting\":\"layout\",\"old\":null,\"new\":{\"hidden\":[\"PRIVATEMARK3\"]},\"secret\":false}]"),
        ("seed-unreadable-owner", Some("not json"), "[{\"part\":\"view\",\"setting\":\"layout\",\"old\":null,\"new\":{\"hidden\":[\"PRIVATEMARK4\"]},\"secret\":false}]"),
        ("seed-other-items", Some("\"oidc:other\""), "[{\"unexpected\":\"PRIVATEMARK5\"}]"),
        ("seed-scalar", Some("\"oidc:other\""), "\"PRIVATEMARK6\""),
    ];
    for (n, (id, identity, items)) in seeds.iter().enumerate() {
        let identity = identity.map_or("NULL".to_owned(), |i| format!("'{i}'"));
        statement(
            &database,
            &format!(
                "INSERT INTO change_log (change_id, unit, datapoint, changed_at, new_reading, origin, username, username_encoding, actor_identity, items) VALUES ('{id}', 'settings', 0, {}, 'null', 'tool', '\"anna\"', 'json', {identity}, '{items}')",
                1_700_000_200 + n
            ),
        )
        .await;
    }
    let answer = download(&state, &cookie, "areas=current,series,log,config&csv=1").await;
    let files = zip_files(&answer);
    for (name, data) in &files {
        assert!(!String::from_utf8_lossy(data).contains("PRIVATEMARK"), "{name} holds a marker of another user's layout");
    }
    let json_name = files.keys().find(|n| n.ends_with(".json")).unwrap().clone();
    let export: Value = serde_json::from_slice(&files[&json_name]).unwrap();
    let events = table_rows(&export, "log", "change_log");
    for (id, _, _) in &seeds {
        let event = events.iter().find(|r| r["change_id"] == *id).unwrap_or_else(|| panic!("{id} stays an event of the log"));
        assert_eq!((event["username"].as_str(), event["origin"].as_str()), (Some("anna"), Some("tool")), "{id}: its actor stays");
        assert!(event["changed_at"].as_i64().unwrap() >= 1_700_000_200, "{id}: its time stays");
        assert!(event["items"].to_string().contains("\"secret\":true"), "{id}: every item that cannot be shown is a mark: {}", event["items"]);
    }
    assert_eq!(events.iter().find(|r| r["change_id"] == "seed-shape").unwrap()["items"][0]["setting"], "unreadable");
    // the own layout and a readable item stay
    let own = events.iter().find(|r| r["unit"] == "settings" && r["actor_identity"] == "device:recorder" && !r["change_id"].as_str().unwrap().starts_with("seed-") && r["items"].to_string().contains("\"layout\"")).unwrap();
    assert!(own["items"].to_string().contains("grid"), "the user reads his own arrangement");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

/// Holds the slot of `SNAPSHOT_GATE` for one case and empties it when the case ends, by a return or by a panic.
#[cfg(feature = "test-support")]
struct GateGuard;

#[cfg(feature = "test-support")]
impl GateGuard {
    fn set(reached: tokio::sync::oneshot::Sender<()>, released: tokio::sync::oneshot::Receiver<()>) -> GateGuard {
        *meiertobler_ui::export::SNAPSHOT_GATE.lock().unwrap_or_else(|e| e.into_inner()) = Some((reached, released));
        GateGuard
    }
}

#[cfg(feature = "test-support")]
impl Drop for GateGuard {
    fn drop(&mut self) {
        *meiertobler_ui::export::SNAPSHOT_GATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Without the feature the case cannot run: the run fails loudly instead of leaving it out.
#[cfg(not(feature = "test-support"))]
#[test]
fn the_store_tests_are_built_with_the_feature_test_support() {
    panic!("build the store tests with --features test-support: the case of the snapshot gate needs it");
}

#[cfg(feature = "test-support")]
#[tokio::test]
async fn the_configuration_of_one_export_is_the_state_of_its_snapshot_when_a_save_comes_in_meanwhile() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    // the export is held after its snapshot has read and before the effective values are derived: a real save comes in exactly there
    let (reached_sender, reached) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    // the guard empties the slot of the gate when this case ends, also after a failed assertion; the sender `release` is dropped
    // then too, which ends the wait of the export, so the following cases go on
    let _gate = GateGuard::set(reached_sender, released);
    let running = tokio::spawn({
        let (state, cookie) = (state.clone(), cookie.clone());
        async move { finish_download(start_download(&state, &cookie, "/api/export?areas=config").await).await }
    });
    tokio::time::timeout(Duration::from_secs(60), reached).await.expect("the export reached the point after its snapshot in time").expect("the export reached the point after its snapshot");
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/settings", Some(json!({ "operating": { "HISTORY_MAX_POINTS": "700" } }))).await;
    assert_eq!(status, StatusCode::OK, "the save is not held up by the export: {body}");
    assert_eq!(state.dialog_values().get("HISTORY_MAX_POINTS").map(String::as_str), Some("700"), "the running service has the new value, so the two sources differ");
    release.send(()).unwrap();
    let export = json_of(&running.await.unwrap());
    let stored = table_rows(&export, "config", "operating_settings");
    let effective: BTreeMap<String, Value> = export["config"]["effective_operating"].as_array().unwrap().iter().map(|f| (f["name"].as_str().unwrap().to_owned(), f.clone())).collect();
    assert_eq!(stored.iter().find(|r| r["name"] == "HISTORY_MAX_POINTS").unwrap()["setting_value"], "600", "the stored row is the one of the snapshot");
    assert_eq!(effective["HISTORY_MAX_POINTS"]["dialog"], "600", "the effective value comes from the same snapshot, not from the save that came in meanwhile");
    assert!(effective["HISTORY_MAX_POINTS"]["value"].to_string().contains("600"), "{}", effective["HISTORY_MAX_POINTS"]);
    // the next export sees the save, in the rows and in the effective values alike
    let again = json_of(&download(&state, &cookie, "areas=config").await);
    let stored = table_rows(&again, "config", "operating_settings");
    assert_eq!(stored.iter().find(|r| r["name"] == "HISTORY_MAX_POINTS").unwrap()["setting_value"], "700");
    let field = again["config"]["effective_operating"].as_array().unwrap().iter().find(|f| f["name"] == "HISTORY_MAX_POINTS").unwrap().clone();
    assert_eq!(field["dialog"], "700");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn items_far_over_the_byte_budget_are_written_row_by_row_complete_and_a_closed_download_frees_the_place() {
    use meiertobler_ui::export::{FLUSH_BYTES, PEAK_PENDING};
    use std::sync::atomic::Ordering;
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    filled(&state, &cookie, &csrf, 1_700_000_040).await;
    let database = raw_database().await;
    let size = 700_000;
    let ids = ["seed-large-1", "seed-large-2", "seed-large-3", "seed-large-4"];
    for (n, id) in ids.iter().enumerate() {
        let items = format!("[{{\"part\":\"service\",\"setting\":\"LARGE\",\"old\":null,\"new\":\"{}\",\"secret\":false}}]", "a".repeat(size));
        statement(
            &database,
            &format!(
                "INSERT INTO change_log (change_id, unit, datapoint, changed_at, new_reading, origin, username, username_encoding, actor_identity, items) VALUES ('{id}', 'settings', 0, {}, 'null', 'tool', '\"anna\"', 'json', NULL, '{items}')",
                1_700_000_300 + n
            ),
        )
        .await;
    }
    PEAK_PENDING.store(0, Ordering::SeqCst);
    let export = json_of(&download(&state, &cookie, "areas=log").await);
    let events = table_rows(&export, "log", "change_log");
    for id in ids {
        let event = events.iter().find(|r| r["change_id"] == id).unwrap_or_else(|| panic!("{id} is in the file"));
        assert_eq!(event["items"][0]["new"].as_str().unwrap().len(), size, "{id} is complete");
    }
    assert_eq!(export["integrity"]["complete"], true);
    let record = size + 4096;
    let peak = PEAK_PENDING.load(Ordering::SeqCst);
    assert!(peak <= FLUSH_BYTES + record, "the buffer held {peak} bytes: more than its budget {FLUSH_BYTES} and one record of about {record}");
    assert!(peak >= size, "the measurement saw the large records: {peak}");
    // the cut-off case: the client closes the download after its headers; the export ends and gives its place back
    let response = start_download(&state, &cookie, "/api/export?areas=log").await;
    assert_eq!(response.status(), StatusCode::OK);
    drop(response);
    wait_for_the_place(&state).await;
    assert_eq!(json_of(&download(&state, &cookie, "areas=log").await)["integrity"]["complete"], true, "the next export runs");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_round_that_arrives_after_the_export_started_is_never_newer_than_the_capture_time() {
    let fake = fake_device().await;
    let map = [
        ("SMARTGUARD_URL", format!("https://127.0.0.1:{}", fake.device_address.port())),
        ("SMARTGUARD_CERT_SHA256", fake.state.leaf_sha256.clone()),
        ("SMARTGUARD_MIN_GAP", "0ms".into()),
    ];
    let settings = Settings::from_lookup(|n| map.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone())).unwrap();
    let device = Device::new(&settings.device_url, DeviceTrust::new(settings.cert_sha256.clone()), settings.operating.device_timeout, settings.operating.min_gap).unwrap();
    let state = Arc::new(AppState::new(settings, device, None));
    // the export started at 1_000_000; the recorder round that arrived while it counted its tables is newer
    let export_started = 1_000_000;
    let round_time = export_started + 2;
    state.monitor.round_read(round_time, round());
    let operating = state.operating();
    let current = meiertobler_ui::export::current_value(&state, || {
        // A later round arrives when the capture clock is read; the export must already own the earlier snapshot.
        state.monitor.round_read(round_time + 4, round());
        round_time + 3
    }, &operating);
    assert_eq!(current["captured_at"], round_time + 3, "the capture time is named");
    assert_eq!(current["round"]["age_seconds"], 3, "the age is measured against the capture time, not against the start of the export");
    assert_eq!(current["round"]["last_successful_round"], round_time, "the time of the sensor round is not overwritten");
    for observation in current["observations"].as_array().unwrap() {
        assert_eq!((observation["t"].as_i64(), observation["age_seconds"].as_i64()), (Some(round_time), Some(3)));
        assert!(observation["age_seconds"].as_i64().unwrap() >= 0, "never negative, and never clamped to get there");
    }
    // the old derivation measured against the start of the export and gave a negative age here
    assert!(export_started - round_time < 0);
}

#[tokio::test]
async fn a_view_the_browser_keeps_has_no_size_limit_and_a_body_over_the_setting_names_the_limit() {
    let (_fake, state, cookie, csrf) = logged_in(&[("EXPORT_MAX_BODY_BYTES", "400000")]).await;
    // Three temperature series per chart, enough charts to exceed the stored overview limit.
    let custom: serde_json::Map<String, Value> =
        (1..=1500).map(|n| (format!("custom:{n}"), json!(["controller/1115", "1/1/1001", "1/1/1002"]))).collect();
    let added: Vec<_> = (1..=1500).map(|n| format!("custom:{n}")).collect();
    let layout = json!({ "version": 1, "hidden": ["grid"], "custom": custom, "added": added });
    assert!(layout.to_string().len() > meiertobler_ui::view_api::MAX_LAYOUT_BYTES, "over the limit of a stored view");
    let prefs = json!({ "language": "de", "view": { "level": "standard", "layout": layout } }).to_string();
    let answer = json_of(&post_download(&state, &cookie, &[("areas", "config"), ("prefs", &prefs), ("csrf", &csrf)]).await);
    assert_eq!(answer["config"]["browser_preferences"]["view"]["layout"], layout, "exported whole, value by value");
    // the same body checks as well
    assert_eq!(post_with(&state, "/api/export/check", &cookie, &[("areas", "config"), ("prefs", &prefs), ("csrf", &csrf)], None).await.status, StatusCode::OK);
    // a view that the service stores is still limited, as before
    let too_large = json!({ "level": "standard", "layout": layout });
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/view", Some(too_large)).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::PAYLOAD_TOO_LARGE, Some("view_too_large")), "{body}");
    // a body over the setting is refused with the limit named: once with the header `Content-Length` (`post_declared`, refused before any byte is read)
    // and once without it (`post_with`, refused when the bytes read pass the limit)
    let huge = json!({ "view": { "layout": { "x": "z".repeat(450_000) } } }).to_string();
    let fields = [("areas", "config"), ("prefs", huge.as_str()), ("csrf", csrf.as_str())];
    for route in ["/api/export", "/api/export/check", "/api/export/jobs"] {
        for (how, refused) in [("declared", post_declared(&state, route, &cookie, &fields).await), ("by its size", post_with(&state, route, &cookie, &fields, None).await)] {
            let body: Value = serde_json::from_slice(&refused.bytes).unwrap();
            assert_eq!((refused.status, body["code"].as_str(), body["params"]["max"].as_u64()), (StatusCode::PAYLOAD_TOO_LARGE, Some("export_too_large"), Some(400_000)), "{route} {how}: {body}");
        }
    }
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_post_without_a_session_or_from_another_site_is_refused_before_its_body_is_read() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (_fake, state, cookie, _csrf) = logged_in(&[("EXPORT_MAX_BODY_BYTES", "3000000")]).await;
    // a body that never ends and counts how often the service asks for more of it
    let polled = Arc::new(AtomicUsize::new(0));
    let endless = |polled: &Arc<AtomicUsize>| {
        Body::from_stream(futures_util::stream::unfold(polled.clone(), |polled| async move {
            polled.fetch_add(1, Ordering::SeqCst);
            Some((Ok::<_, std::io::Error>(axum::body::Bytes::from(vec![b'a'; 1 << 20])), polled))
        }))
    };
    for route in ["/api/export", "/api/export/check"] {
        // no session, an unknown session, and a session of a request the browser marks as cross-site
        let cases: [(&str, Option<&str>, Option<&str>, StatusCode, &str); 3] = [
            ("no session", None, None, StatusCode::UNAUTHORIZED, "no_session"),
            ("an unknown session", Some("sid=unknown"), None, StatusCode::UNAUTHORIZED, "no_session"),
            ("cross-site", Some(cookie.as_str()), Some("cross-site"), StatusCode::FORBIDDEN, "csrf"),
        ];
        for (what, session, site, status, code) in cases {
            polled.store(0, Ordering::SeqCst);
            let mut request = Request::post(route).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
            if let Some(session) = session {
                request = request.header(header::COOKIE, session);
            }
            if let Some(site) = site {
                request = request.header("sec-fetch-site", site);
            }
            let answer = finish_download(router(state.clone()).oneshot(request.body(endless(&polled)).unwrap()).await.unwrap()).await;
            let body: Value = serde_json::from_slice(&answer.bytes).unwrap();
            assert_eq!((answer.status, body["code"].as_str()), (status, Some(code)), "{route} {what}: {body}");
            assert_eq!(polled.load(Ordering::SeqCst), 0, "{route} {what}: the service did not read a byte of the body");
        }
        // A declared oversized body is rejected without polling its stream.
        polled.store(0, Ordering::SeqCst);
        let request = Request::post(route)
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::CONTENT_LENGTH, state.settings.export_body_limit + 1)
            .body(endless(&polled))
            .unwrap();
        let answer = finish_download(router(state.clone()).oneshot(request).await.unwrap()).await;
        let body: Value = serde_json::from_slice(&answer.bytes).unwrap();
        assert_eq!((answer.status, body["code"].as_str()), (StatusCode::PAYLOAD_TOO_LARGE, Some("export_too_large")), "{route} declared oversized body: {body}");
        assert_eq!(polled.load(Ordering::SeqCst), 0, "{route}: the declared length is checked before reading");
        // The same body with a session and no declared length is read up to the limit.
        polled.store(0, Ordering::SeqCst);
        let request = Request::post(route).header(header::COOKIE, &cookie).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(endless(&polled)).unwrap();
        let answer = finish_download(router(state.clone()).oneshot(request).await.unwrap()).await;
        let body: Value = serde_json::from_slice(&answer.bytes).unwrap();
        assert_eq!((answer.status, body["code"].as_str()), (StatusCode::PAYLOAD_TOO_LARGE, Some("export_too_large")), "{route} with a session: {body}");
        assert!(polled.load(Ordering::SeqCst) >= 3, "{route}: with a session the body is read up to the limit");
    }
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn without_a_database_only_the_areas_that_need_none_are_served_and_the_others_are_refused_with_their_code() {
    let fake = fake_device().await;
    let map = [
        ("SMARTGUARD_URL", format!("https://127.0.0.1:{}", fake.device_address.port())),
        ("SMARTGUARD_CERT_SHA256", fake.state.leaf_sha256.clone()),
        ("SMARTGUARD_MIN_GAP", "0ms".into()),
    ];
    let settings = Settings::from_lookup(|n| map.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone())).unwrap();
    let device = Device::new(&settings.device_url, DeviceTrust::new(settings.cert_sha256.clone()), settings.operating.device_timeout, settings.operating.min_gap).unwrap();
    let state = Arc::new(AppState::new(settings, device, None));
    let active = state.sessions.create(recorder_login(), 42424242, "recorder".into(), None, true);
    let cookie = format!("sid={}", active.id);
    // the areas that need the database are refused, on both routes
    for query in ["areas=series", "areas=log", "areas=series,log&csv=1"] {
        for route in ["/api/export", "/api/export/check"] {
            let refused = finish_download(start_download(&state, &cookie, &format!("{route}?{query}")).await).await;
            let body: Value = serde_json::from_slice(&refused.bytes).unwrap();
            assert_eq!((refused.status, body["code"].as_str()), (StatusCode::CONFLICT, Some("export_no_database")), "{route}?{query}: {body}");
        }
    }
    // the current readings: before the first round the file says so; a recorder round of the service without a database does not exist, so a round is put in as the recorder would
    let none = json_of(&download(&state, &cookie, "areas=current").await);
    assert_eq!((none["current"]["recorder_snapshot"]["round"]["state"].as_str(), none["current"]["recorder_snapshot"]["observations"].clone()), (Some("none"), json!([])));
    assert!(none["header"]["database"].is_null() && none["header"]["snapshot"].is_null());
    let t = unix_now() - 5;
    state.monitor.round_read(t, round());
    let read = json_of(&download(&state, &cookie, "areas=current").await);
    assert_eq!(read["current"]["recorder_snapshot"]["observations"].as_array().unwrap().len(), 4);
    // the configuration: the effective operating settings, and no stored part
    let config = json_of(&download(&state, &cookie, "areas=config").await);
    assert!(config["config"]["effective_operating"].as_array().unwrap().len() > 5);
    assert_eq!(config["config"]["stored"], "no_database");
    assert!(config["config"].get("tables").is_none());
    assert_eq!(config["header"]["tables"], json!([]));
    // a mixed choice: what needs the database is named as unavailable, and the file is one JSON, with no CSV
    let mixed = download(&state, &cookie, "areas=current,series,log,config&csv=1").await;
    let export = json_of(&mixed);
    assert_eq!(export["header"]["requested"], json!({ "areas": ["current", "series", "log", "config"], "csv": true }));
    assert_eq!(export["header"]["selection"], json!({ "areas": ["current", "config"], "csv": false }));
    assert_eq!(export["header"]["unavailable"], json!([{ "area": "series", "reason": "no_database" }, { "area": "log", "reason": "no_database" }]));
    assert!(export.get("series").is_none() && export.get("log").is_none());
    assert!(mixed.headers[header::CONTENT_DISPOSITION].to_str().unwrap().ends_with(".json\""));
    let (status, checked) = call(&state, &cookie, &active.csrf, "GET", "/api/export/check?areas=current,series", None).await;
    assert_eq!((status, checked["refused"].clone()), (StatusCode::OK, json!(["series"])));
}

#[tokio::test]
async fn no_password_key_or_token_reaches_any_file_and_the_credential_table_is_excluded_completely() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let fake = fake_device().await;
    let data = data_directory("export-secrets");
    let state = started(&fake, &data, &[]).await;
    let (status, cookie, csrf) = sign_in(&state, "Recorder-Secret-1!").await;
    assert_eq!(status, StatusCode::OK);
    let (_, sealed) = state.store.as_ref().unwrap().recorder_login().await.unwrap().expect("the sign-in stored the login");
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/settings", Some(json!({ "operating": { "HISTORY_MAX_POINTS": "700" } }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(recorded(&state, 0).await > 0, "the recorder stored samples");
    let key = std::fs::read_to_string(data.join("recorder.key")).unwrap().trim().to_owned();
    let database_password = reqwest::Url::parse(&url()).unwrap().password().unwrap().to_owned();
    let answer = download(&state, &cookie, &format!("{EVERYTHING}&csv=1")).await;
    let files = zip_files(&answer);
    let secrets = [
        ("the password", "Recorder-Secret-1!".to_owned()),
        ("the encrypted password", sealed),
        ("the key of the data directory", key),
        ("the CSRF token", csrf.clone()),
        ("the session", cookie.trim_start_matches("sid=").to_owned()),
        ("the password of the database", database_password),
    ];
    for (name, data) in &files {
        let text = String::from_utf8_lossy(data);
        for (what, secret) in &secrets {
            assert!(!text.contains(secret.as_str()), "{what} in {name}");
        }
    }
    let json_name = files.keys().find(|n| n.ends_with(".json")).unwrap().clone();
    let export: Value = serde_json::from_slice(&files[&json_name]).unwrap();
    // no table of the credential, no column of it, and no file for it; its columns are named as excluded
    for area in ["series", "log", "config"] {
        assert!(!export[area]["tables"].as_object().unwrap().contains_key("recorder_login"), "{area}");
    }
    assert!(!files.keys().any(|n| n.contains("recorder_login")));
    let excluded: Vec<String> = export["header"]["excluded"].as_array().unwrap().iter().map(|e| format!("{}.{}", e["table"].as_str().unwrap(), e["column"].as_str().unwrap())).collect();
    for column in ["slot", "username", "sealed_password", "changed_at"] {
        assert!(excluded.contains(&format!("recorder_login.{column}")), "{column}");
    }
    assert!(excluded.contains(&"user_view.user_key".to_owned()));
    let columns: Vec<String> = SERIES_TABLES
        .iter()
        .flat_map(|t| export["series"]["tables"][*t]["columns"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>())
        .collect();
    assert!(!columns.iter().any(|c| c.contains("password") || c == "slot" || c == "user_key"));
    let log_columns: Vec<&str> = export["log"]["tables"]["change_log"]["columns"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(!log_columns.contains(&"username_encoding"));
    state.store.as_ref().unwrap().clear().await.unwrap();
    std::fs::remove_dir_all(&data).unwrap();
}

#[tokio::test]
async fn an_empty_database_exports_every_selected_area_with_its_header_and_no_rows() {
    let (_fake, state, cookie, _) = logged_in(&[]).await;
    let database = raw_database().await;
    let export = json_of(&download(&state, &cookie, EVERYTHING).await);
    for table in SERIES_TABLES.iter().map(|t| ("series", *t)).chain(LOG_TABLES.iter().map(|t| ("log", *t))).chain(CONFIG_TABLES.iter().map(|t| ("config", *t))) {
        let counted = count_of(&database, table.1).await;
        assert_eq!(table_rows(&export, table.0, table.1).len() as i64, counted, "{}", table.1);
        assert!(!export[table.0]["tables"][table.1]["columns"].as_array().unwrap().is_empty(), "{} has its columns", table.1);
        let listed = export["header"]["tables"].as_array().unwrap().iter().find(|t| t["name"] == table.1).unwrap();
        assert_eq!(listed["rows"].as_i64(), Some(counted));
        if !["history_meta", "energy_settings"].contains(&table.1) {
            assert_eq!(counted, 0, "{} has no row after the history was removed", table.1);
            assert!(listed["earliest"].is_null() && listed["latest"].is_null() && listed["earliest_iso"].is_null(), "{}: no time without a row", table.1);
        }
    }
    assert_eq!(export["current"]["recorder_snapshot"]["observations"], json!([]), "no recorder sample, no recorder observation");
    assert_eq!(export["series"]["series_dictionary"], json!([]));
    assert!(export["config"]["effective_operating"].as_array().unwrap().len() > 5, "the effective settings do not depend on stored rows");
    assert_eq!(export["integrity"]["complete"], true);
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn the_columns_of_the_database_are_the_columns_the_export_decided_on() {
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
    let database = raw_database().await;
    let postgres = url().starts_with("postgres");
    let (name, column, schema) = if postgres { ("table_name::text", "column_name::text", "current_schema()") } else { ("CAST(table_name AS CHAR)", "CAST(column_name AS CHAR)", "DATABASE()") };
    let rows = sqlx::query(AssertSqlSafe(format!("SELECT {name}, {column} FROM information_schema.columns WHERE table_schema = {schema}"))).fetch_all(&database).await.unwrap();
    let mut live: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in rows {
        live.entry(row.try_get::<String, _>(0).unwrap().to_lowercase()).or_default().push(row.try_get::<String, _>(1).unwrap().to_lowercase());
    }
    for table in meiertobler_ui::export::TABLES.iter() {
        let mut decided: Vec<String> = table.columns.iter().map(|c| c.name.to_owned()).collect();
        decided.sort();
        let mut found = live.get(table.name).unwrap_or_else(|| panic!("the database has no table {}", table.name)).clone();
        found.sort();
        assert_eq!(found, decided, "{}: a column without a decision in TABLES, or a decision without a column", table.name);
    }
}
