use meiertobler_ui::settings::{Settings, WEB_PORT, loggable_url};
use meiertobler_ui::{app, build, metrics, spawn_background};
use std::future::IntoFuture;
use std::net::SocketAddr;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let settings = match Settings::from_env() {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("meiertobler-ui cannot start: {error}");
            std::process::exit(2);
        }
    };
    let state = match build(settings).await {
        Ok(built) => built,
        Err(error) => {
            eprintln!("meiertobler-ui cannot start: {error}");
            std::process::exit(2);
        }
    };
    let settings = &state.settings;
    let listen = format!("0.0.0.0:{WEB_PORT}");
    let address = settings.public_url.as_deref().map_or_else(|| listen.clone(), |url| format!("{}{}", loggable_url(url), settings.base_path));
    tracing::info!(device = %loggable_url(&settings.device_url), "open {address}; the service listens on {listen} inside the container");
    tracing::info!("{}", history_state(&state));
    let listener = bind(&listen, "").await;
    let metrics_listener = match &settings.metrics {
        Some(metrics) => {
            let listen = format!("0.0.0.0:{}", metrics.port);
            tracing::info!("the metrics answer on {listen}/metrics inside the container, with the bearer token of METRICS_TOKEN_FILE");
            Some(bind(&listen, " (METRICS_PORT)").await)
        }
        None => None,
    };
    spawn_background(state.clone());
    let (stop, stopped) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        shutdown().await;
        let _ = stop.send(true);
    });
    let web = axum::serve(listener, app::router(state.clone()).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(until_stopped(stopped.clone()))
        .into_future();
    let result = match metrics_listener {
        Some(listener) => {
            let metrics = axum::serve(listener, metrics::router(state)).with_graceful_shutdown(until_stopped(stopped)).into_future();
            tokio::try_join!(web, metrics).map(|_| ())
        }
        None => web.await,
    };
    if let Err(error) = result {
        eprintln!("meiertobler-ui stopped: {error}");
        std::process::exit(1);
    }
}

async fn bind(listen: &str, setting: &str) -> tokio::net::TcpListener {
    match tokio::net::TcpListener::bind(listen).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("meiertobler-ui cannot listen on {listen}{setting}: {error}");
            std::process::exit(2);
        }
    }
}

/// One line that says whether the history is recorded and, if not, what is missing.
fn history_state(state: &app::AppState) -> &'static str {
    match (state.store.is_some(), state.recorder_credentials().is_some()) {
        (false, _) => "the history is not recorded: no database, set MYSQL_HOST",
        (true, true) => "the history is recorded in the database",
        (true, false) if state.vault_problem.is_some() => "the history is not recorded: DATA_DIR is no usable volume for the key, so no sign-in can become the login of the recorder",
        (true, false) => "the history is recorded after the first sign-in: the recorder takes over the login of the user who signs in",
    }
}

async fn until_stopped(mut stopped: tokio::sync::watch::Receiver<bool>) {
    let _ = stopped.wait_for(|stop| *stop).await;
}

async fn shutdown() {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}
