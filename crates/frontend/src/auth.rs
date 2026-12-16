//! OpenID Connect navigation for this application's base path.

use crate::state::{base, url};
use ui_kit::oidc::BrowserOidc;

pub(crate) fn browser() -> BrowserOidc {
    BrowserOidc::new("meiertobler-ui", base(), url("auth/login"))
}
