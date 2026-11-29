use smartguard_fake::{FakeConfig, start};
use std::time::Duration;

/// https device port and http control port inside the container.
const DEVICE: &str = "0.0.0.0:8443";
const CONTROL: &str = "0.0.0.0:8081";
/// Directory of the volume the test CA and the certificate fingerprint are written to.
const TRUST_DIR: &str = "/trust";

fn required(name: &str) -> String {
    std::env::var(name).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| {
        eprintln!("smartguard-fake needs {name}");
        std::process::exit(2);
    })
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().init();
    let slow = std::env::var("FAKE_SLOW_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(30.0);
    let config = FakeConfig {
        username: required("FAKE_USERNAME"),
        password: required("FAKE_PASSWORD"),
        tls_name: std::env::var("FAKE_TLS_NAME").unwrap_or_else(|_| "6151".into()),
        slow: Duration::from_secs_f64(slow),
    };
    let device = tokio::net::TcpListener::bind(DEVICE).await.expect("device port");
    let control = tokio::net::TcpListener::bind(CONTROL).await.expect("control port");
    let fake = start(config, device, control).await.unwrap_or_else(|e| {
        eprintln!("smartguard-fake cannot start: {e}");
        std::process::exit(2);
    });
    let dir = std::path::Path::new(TRUST_DIR);
    for (name, content) in [("ca.pem", fake.state.ca_pem.clone()), ("leaf.sha256", fake.state.leaf_sha256.clone())] {
        if let Err(e) = std::fs::write(dir.join(name), content) {
            eprintln!("smartguard-fake cannot write {}: {e}", dir.join(name).display());
            std::process::exit(2);
        }
    }
    tracing::info!(device = DEVICE, control = CONTROL, "smartguard-fake serves");
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}
