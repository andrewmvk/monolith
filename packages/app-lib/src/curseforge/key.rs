//! The CurseForge API key and how it is kept out of sight.
use secrecy::{ExposeSecret, SecretString};
use std::fmt;

const REDACTED: &str = "<redacted>";

/// The API key, as given at build time through `CURSEFORGE_API_KEY`.
const BUILD_TIME_KEY: Option<&str> = option_env!("CURSEFORGE_API_KEY");

/// A key that is never printed: its `Debug` says `<redacted>`.
#[derive(Clone)]
pub(crate) struct ApiKey(SecretString);

impl ApiKey {
    pub(crate) fn new(value: &str) -> Option<Self> {
        let value = value.trim();
        (!value.is_empty()).then(|| Self(SecretString::from(value.to_owned())))
    }

    /// The key this build was made with, when it was given one.
    pub(crate) fn from_build() -> Option<Self> {
        BUILD_TIME_KEY.and_then(Self::new)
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

/// Whether this build can use CurseForge.
pub(crate) fn available() -> bool {
    ApiKey::from_build().is_some()
}
