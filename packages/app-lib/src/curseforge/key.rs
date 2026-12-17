//! How this build reaches CurseForge, and how a key is kept out of sight.
//!
//! A release build never holds the API key: it talks to the CurseForge proxy
//! worker given by the `MONOLITH_CURSEFORGE_URL` build variable, which keeps
//! the key as a secret and adds it to the requests. A debug build can also
//! take the key itself from `CURSEFORGE_API_KEY`, to work without a worker.
use secrecy::{ExposeSecret, SecretString};
use std::fmt;

const REDACTED: &str = "<redacted>";

/// The key for debug builds. Release builds do not read the variable, so the
/// key is not compiled into them even when it is in `.env`.
#[cfg(debug_assertions)]
const BUILD_TIME_KEY: Option<&str> = option_env!("CURSEFORGE_API_KEY");
#[cfg(not(debug_assertions))]
const BUILD_TIME_KEY: Option<&str> = None;

const BUILD_TIME_PROXY: Option<&str> = option_env!("MONOLITH_CURSEFORGE_URL");

/// A key that is never printed: its `Debug` says `<redacted>`.
#[derive(Clone)]
pub(crate) struct ApiKey(SecretString);

impl ApiKey {
    pub(crate) fn new(value: &str) -> Option<Self> {
        let value = value.trim();
        (!value.is_empty()).then(|| Self(SecretString::from(value.to_owned())))
    }

    /// For the one place that puts the key in a request header.
    pub(crate) fn expose(&self) -> &str {
        self.0.expose_secret()
    }

    /// `text` without any occurrence of the key.
    pub(crate) fn redact(&self, text: &str) -> String {
        text.replace(self.expose(), REDACTED)
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

/// What this build uses to reach CurseForge.
#[derive(Debug)]
pub(crate) enum Access {
    /// The address of the proxy worker, which holds the key.
    Proxy(String),
    Key(ApiKey),
}

impl Access {
    /// The proxy of this build when it has one, else its key.
    pub(crate) fn from_build() -> Option<Self> {
        Self::from_parts(BUILD_TIME_PROXY, BUILD_TIME_KEY)
    }

    fn from_parts(proxy: Option<&str>, key: Option<&str>) -> Option<Self> {
        proxy
            .and_then(normalize_proxy_url)
            .map(Self::Proxy)
            .or_else(|| key.and_then(ApiKey::new).map(Self::Key))
    }
}

/// The address of the proxy as an `https` URL without a trailing slash, or
/// `None` when it is empty or not an `https` address.
fn normalize_proxy_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let host = match trimmed.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return None,
        None => trimmed,
    };
    let host = host.trim_end_matches('/');
    (!host.is_empty()
        && !host.contains(char::is_whitespace)
        && !host.contains("://"))
    .then(|| format!("https://{host}"))
}

/// Whether this build can use CurseForge.
pub(crate) fn available() -> bool {
    Access::from_build().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proxy_address_is_made_https_and_trimmed() {
        let host = "monolith-curseforge.example.workers.dev";
        let expected = Some(format!("https://{host}"));
        assert_eq!(normalize_proxy_url(host), expected);
        assert_eq!(normalize_proxy_url(&format!("https://{host}/")), expected);
        assert_eq!(normalize_proxy_url(&format!("  {host}\n")), expected);
    }

    #[test]
    fn a_proxy_address_that_is_not_https_is_refused() {
        assert_eq!(normalize_proxy_url("http://example.workers.dev"), None);
        assert_eq!(normalize_proxy_url(""), None);
        assert_eq!(normalize_proxy_url("https://"), None);
        assert_eq!(normalize_proxy_url("exa mple.dev"), None);
    }

    #[test]
    fn the_proxy_wins_over_a_key() {
        let both = Access::from_parts(Some("p.example.dev"), Some("KEY"));
        assert!(
            matches!(both, Some(Access::Proxy(url)) if url == "https://p.example.dev")
        );
        let key = Access::from_parts(None, Some(" KEY "));
        assert!(matches!(key, Some(Access::Key(_))));
        let unusable = Access::from_parts(Some("http://p.example.dev"), None);
        assert!(unusable.is_none());
        assert!(Access::from_parts(None, None).is_none());
        assert!(Access::from_parts(Some(""), Some("  ")).is_none());
    }
}
