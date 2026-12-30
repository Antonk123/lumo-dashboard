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
pub fn safe_url(input: &str) -> Option<String> {
    let url = url::Url::parse(input).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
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
            "//example.test/",
        ] {
            assert_eq!(super::safe_url(bad), None);
        }
    }
}
