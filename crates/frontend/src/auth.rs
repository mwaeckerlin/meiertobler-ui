//! OpenID Connect navigation for this application's base path.

use ui_kit::oidc::BrowserOidc;

pub(crate) fn browser() -> BrowserOidc {
    BrowserOidc::for_app("meiertobler-ui")
}
