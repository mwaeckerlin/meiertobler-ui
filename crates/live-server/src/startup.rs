use std::collections::BTreeMap;

use serde_json::json;

const INDEX: &str = include_str!("startup.html");
const BOOT: &[u8] = include_bytes!("boot.js");

pub fn asset<Language: Copy>(
    path: &str,
    base: &str,
    brand: &str,
    icon: &str,
    language_key: &str,
    languages: impl IntoIterator<Item = (&'static str, Language)>,
    translate: impl Fn(Language, &str) -> String,
) -> Option<(&'static str, Vec<u8>)> {
    if path == "boot.js" {
        return Some(("boot.js", BOOT.to_vec()));
    }
    if path != "index.html" && path != base.trim_start_matches('/') && path.contains('.') {
        return None;
    }
    let labels = languages.into_iter().map(|(code, lang)| (code, json!({
        "loading": translate(lang, "app.starting"),
        "failed": translate(lang, "app.start_failed"),
        "retry": translate(lang, "ui.view.retry"),
    }))).collect::<BTreeMap<_, _>>();
    let html = INDEX
        .replace("__BASE__", &escape(base))
        .replace("__BRAND__", &escape(brand))
        .replace("__ICON__", &escape(icon))
        .replace("__LANGUAGE_KEY__", &escape(language_key))
        .replace("__STARTUP_LANGUAGES__", &json!(labels).to_string().replace('<', "\\u003c"));
    Some(("index.html", html.into_bytes()))
}

fn escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::asset;

    #[test]
    fn serves_startup_at_the_root_of_a_dotted_base_path() {
        let read = |path| asset(path, "/pool.v1/", "VistaPool", "mrw-pool.png", "pool.language",
            [("de", ())], |(), key| key.to_owned());
        let (name, body) = read("pool.v1/").expect("the app root serves the startup page");
        assert_eq!(name, "index.html");
        let body = String::from_utf8(body).unwrap();
        assert!(body.contains(r#"<base href="/pool.v1/">"#));
        assert!(body.contains(r#"src="mrw-pool.png""#));
        assert_eq!(read("system").unwrap().1, body.into_bytes());
        assert!(read("missing.asset").is_none());
    }
}
