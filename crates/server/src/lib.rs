pub mod app;
pub mod device;
pub use catalogue::energy;
pub mod energy_api;
pub mod error;
pub mod export;
mod live;
pub mod metrics;
pub mod oidc;
pub mod operating;
pub mod recorder;
pub mod session;
pub mod settings;
pub mod settings_api;
pub mod trust;
pub mod vault;
pub mod view_api;

use std::sync::Arc;

/// Builds the state from the settings: trust, device client, the optional SmartGuard login of the
/// service, OpenID Connect, the bearer token of `/metrics` and, where a database is set, the
/// history store with the stored login of the recorder.
pub async fn build(settings: settings::Settings) -> Result<Arc<app::AppState>, String> {
    let metrics_token = match &settings.metrics {
        Some(metrics) => Some(metrics::read_token(&metrics.token_file)?),
        None => None,
    };
    for name in &settings.removed_variables {
        tracing::warn!("{name} no longer has any effect and is ignored");
    }
    if settings.device_url.starts_with("https://") && settings.cert_sha256.is_none() {
        tracing::warn!("the certificate of the SmartGuard is not checked, every certificate is trusted; set SMARTGUARD_CERT_SHA256 to check it");
    }
    let trust = trust::DeviceTrust::new(settings.cert_sha256);
    let device = device::Device::new(&settings.device_url, trust, settings.operating.device_timeout, settings.operating.min_gap)?;
    let login = match (&settings.recorder_username_file, &settings.recorder_password_file) {
        (Some(user), Some(password)) => Some(device::Credentials {
            username: recorder::read_secret(user)?,
            password: recorder::read_secret(password)?,
        }),
        _ => None,
    };
    let url = settings.database.as_ref().map(settings::DatabaseVariables::resolve_address).transpose()?;
    // the database opens whenever it is set, with or without a login for the recorder
    let store = match url {
        Some(url) => Some(recorder::Store::connect(&url).await.map_err(|e| e.to_string())?),
        None => {
            tracing::info!("no history is recorded: no database is set (MYSQL_HOST)");
            None
        }
    };
    let (vault, vault_problem) = match (&store, &login) {
        (Some(_), None) => match vault::Vault::open(&settings.data_dir) {
            Ok(vault) => (Some(vault), None),
            Err(error) => {
                tracing::warn!(%error, code = error.code, "no login can be stored for the recorder; DATA_DIR ({}) must be a writable volume for the container user", settings.data_dir.display());
                (None, Some(error.code))
            }
        },
        _ => (None, None),
    };
    let oidc = match &settings.oidc {
        Some(oidc) => Some(oidc::Oidc::new(oidc.clone(), settings.public_url.as_deref().unwrap_or_default(), &settings.base_path)?),
        None => None,
    };
    let mut state = app::AppState::new(settings, device, store);
    state.oidc = oidc;
    state.metrics_token = metrics_token;
    state.vault = vault;
    state.vault_problem = vault_problem;
    if let (Some(_), Some(login)) = (&state.store, &login) {
        state.set_secrets_login(login.clone());
    }
    state.device_login = login;
    state.load_stored_login().await.map_err(|e| e.to_string())?;
    live_server::operating::initialize_dialog(
        state.settings.settings_dialog,
        state.store.as_ref().map(|store| store.dialog_values()),
        |stored| operating::usable_dialog(&state.settings.variables, stored),
        |dialog| state.apply_dialog(dialog),
    ).await?;
    Ok(Arc::new(state))
}

/// Starts device observations and the session sweep. The recorder also stores them if a database is configured.
pub fn spawn_background(state: Arc<app::AppState>) {
    if state.store.is_some() {
        tokio::spawn(recorder::run(state.clone()));
    }
    tokio::spawn(recorder::observe_live(state.clone()));
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            ticker.tick().await;
            state.sessions.sweep();
        }
    });
}
