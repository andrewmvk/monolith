use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// What the owner of a server has given players of its config files so far.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigPublication {
    /// The files that went out with an invite or an update. One that is back
    /// to what the modpack has still goes out, so that players get it back.
    #[serde(default, alias = "selected")]
    pub published: BTreeSet<String>,
    #[serde(default)]
    pub bundle_published: bool,
    /// Files the owner does not give players, as paths on the server.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub private: BTreeSet<String>,
}

impl ConfigPublication {
    pub fn parse(json: Option<&str>) -> Self {
        json.and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> crate::Result<String> {
        Ok(serde_json::to_string(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_publication_round_trips_and_a_saved_selection_is_read() {
        let old = r#"{"selected":["a.toml"],"reviewed":["a.toml","b.toml"],"bundle_published":true}"#;
        let publication = ConfigPublication::parse(Some(old));
        assert_eq!(
            publication.published.iter().collect::<Vec<_>>(),
            ["a.toml"]
        );
        assert!(publication.bundle_published);
        let json = publication.to_json().unwrap();
        assert_eq!(ConfigPublication::parse(Some(&json)), publication);
        assert_eq!(
            ConfigPublication::parse(Some("{")),
            ConfigPublication::default()
        );
    }
}
