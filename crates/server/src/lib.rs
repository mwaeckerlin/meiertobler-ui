pub mod app;
pub mod device;
pub mod error;
pub mod oidc;
pub mod operating;
pub mod recorder;
pub mod session;
pub mod settings;
pub mod trust;

use std::sync::Arc;

/// Builds the state from the settings: trust, device client, the SmartGuard login of the service,
/// OpenID Connect and, where both a database and that login are configured, the history store.
pub async fn build(settings: settings::Settings) -> Result<(Arc<app::AppState>, Option<device::Credentials>), String> {
    let trust = trust::DeviceTrust::from_files(settings.ca_file.as_deref(), settings.cert_sha256, &settings.tls_name)?;
    let device = device::Device::new(&settings.device_url, trust, settings.operating.device_timeout, settings.operating.min_gap)?;
    let login = match (&settings.recorder_username_file, &settings.recorder_password_file) {
        (Some(user), Some(password)) => Some(device::Credentials {
            username: recorder::read_secret(user)?,
            password: recorder::read_secret(password)?,
        }),
        _ => None,
    };
    let url = recorder::database_url(
        settings.database_url.clone().map(|secret| secret.0),
        settings.database_url_file.as_deref(),
        settings.database_password_file.as_deref(),
    )?;
    let store = match (url, &login) {
        (Some(url), Some(_)) => Some(recorder::Store::connect(&url).await.map_err(|e| e.to_string())?),
        (Some(_), None) => {
            tracing::warn!("no history is recorded: a database is set, SMARTGUARD_USERNAME_FILE and SMARTGUARD_PASSWORD_FILE are not");
            None
        }
        (None, Some(_)) => {
            tracing::info!("no history is recorded: no database is set (DATABASE_URL or DATABASE_URL_FILE)");
            None
        }
        (None, None) => None,
    };
    let oidc = match &settings.oidc {
        Some(oidc) => Some(oidc::Oidc::new(oidc.clone(), settings.public_url.as_deref().unwrap_or_default(), &settings.base_path)?),
        None => None,
    };
    let recorder = store.as_ref().and(login.clone());
    let mut state = app::AppState::new(settings, device, store);
    state.oidc = oidc;
    state.device_login = login;
    // the stored values of the settings dialog take precedence over the variables
    if let (true, Some(store)) = (state.dialog_enabled(), &state.store) {
        let stored = store.dialog_values().await.map_err(|e| e.to_string())?;
        // a stored value that no longer fits the variables is left out, so the service still starts
        let (dialog, dropped) = operating::usable_dialog(&state.settings.variables, stored);
        for (setting, value, reason) in dropped {
            tracing::warn!(%setting, %value, %reason, "a stored value of the settings dialog is ignored");
        }
        let operating = state.apply_dialog(dialog).map_err(|e| e.0)?;
        tracing::info!(?operating, "operating settings with the values of the settings dialog");
    } else if !state.settings.settings_dialog {
        tracing::info!("SETTINGS_DIALOG is off: only the variables apply");
    }
    Ok((Arc::new(state), recorder))
}

/// Starts the recorder and the session sweep beside the given state.
pub fn spawn_background(state: Arc<app::AppState>, recorder: Option<device::Credentials>) {
    if let Some(credentials) = recorder {
        tokio::spawn(recorder::run(state.clone(), credentials));
    }
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            ticker.tick().await;
            state.sessions.sweep();
        }
    });
}
