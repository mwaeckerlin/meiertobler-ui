use meiertobler_ui::{app, build, settings::Settings, spawn_background};
use std::net::SocketAddr;

/// The port inside the container; a port mapping changes it from outside.
const LISTEN: &str = "0.0.0.0:8080";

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
    let (state, recorder) = match build(settings).await {
        Ok(built) => built,
        Err(error) => {
            eprintln!("meiertobler-ui cannot start: {error}");
            std::process::exit(2);
        }
    };
    tracing::info!(
        device = %state.settings.device_url,
        recorder = state.store.is_some(),
        "meiertobler-ui listens on {LISTEN}"
    );
    spawn_background(state.clone(), recorder);
    let listener = match tokio::net::TcpListener::bind(LISTEN).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("meiertobler-ui cannot listen on {LISTEN}: {error}");
            std::process::exit(2);
        }
    };
    let service = app::router(state).into_make_service_with_connect_info::<SocketAddr>();
    if let Err(error) = axum::serve(listener, service).with_graceful_shutdown(shutdown()).await {
        eprintln!("meiertobler-ui stopped: {error}");
        std::process::exit(1);
    }
}

async fn shutdown() {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}
