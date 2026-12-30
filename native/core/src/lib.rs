//! Shared representation sent in the initial document. Never serialize credentials or session tokens.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub needs_setup: bool,
    pub user: Option<User>,
}
#[derive(Serialize, Deserialize)]
pub struct User {
    pub username: String,
    pub role: Role,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    User,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Initial {
    pub session: Session,
    pub dashboard: Value,
    pub etag: String,
    pub metrics: Value,
    pub feed: Value,
}

#[cfg(not(target_arch = "wasm32"))]
pub fn safe_url(input: &str) -> Option<String> {
    let url = url::Url::parse(input).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
}

#[cfg(target_arch = "wasm32")]
pub fn safe_url(input: &str) -> Option<String> {
    let url = web_sys::Url::new(input).ok()?;
    (matches!(url.protocol().as_str(), "http:" | "https:")
        && url.username().is_empty()
        && url.password().is_empty())
    .then(|| url.href())
}

pub fn url_hostname(input: &str) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        url::Url::parse(input)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::Url::new(input)
            .map(|url| url.hostname())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn links() {
        assert_eq!(
            super::safe_url("https://example.test").as_deref(),
            Some("https://example.test/")
        );
        for bad in [
            "javascript:void(0)",
            "http://user@example.test",
            "https://:password@example.test/",
            "//example.test/",
        ] {
            assert_eq!(super::safe_url(bad), None);
        }
    }

    #[test]
    fn link_and_hostname_preserve_the_normalized_address() {
        let url = "HTTPS://Bücher.example.test:8443/album/å%20b?x=✓&y=%2F#é";
        assert_eq!(
            super::safe_url(url).as_deref(),
            Some("https://xn--bcher-kva.example.test:8443/album/%C3%A5%20b?x=%E2%9C%93&y=%2F#%C3%A9")
        );
        assert_eq!(super::url_hostname(url), "xn--bcher-kva.example.test");
        assert_eq!(
            super::url_hostname("http://[2001:db8::1]:8080/"),
            "[2001:db8::1]"
        );
        assert!(super::url_hostname("//example.test/").is_empty());
    }
}
