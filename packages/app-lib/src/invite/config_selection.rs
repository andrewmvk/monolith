use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigSelection {
    #[serde(default)]
    pub selected: BTreeSet<String>,
    #[serde(default)]
    pub reviewed: BTreeSet<String>,
    #[serde(default)]
    pub bundle_published: bool,
}

impl ConfigSelection {
    pub fn parse(json: Option<&str>) -> Self {
        json.and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> crate::Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn is_new(&self, path: &str) -> bool {
        !self.reviewed.is_empty() && !self.reviewed.contains(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_selection_round_trips_and_garbage_is_empty() {
        let mut selection = ConfigSelection::default();
        selection.selected.insert("a.toml".to_owned());
        selection.bundle_published = true;
        let json = selection.to_json().unwrap();
        assert_eq!(ConfigSelection::parse(Some(&json)), selection);
        assert_eq!(
            ConfigSelection::parse(Some("{")),
            ConfigSelection::default()
        );
        assert_eq!(ConfigSelection::parse(None), ConfigSelection::default());
    }

    #[test]
    fn files_are_new_only_after_a_first_review() {
        let mut selection = ConfigSelection::default();
        assert!(!selection.is_new("a.toml"));
        selection.reviewed.insert("a.toml".to_owned());
        assert!(!selection.is_new("a.toml"));
        assert!(selection.is_new("b.toml"));
    }

    #[test]
    fn a_selection_saved_with_chunks_is_still_read() {
        let old = r#"{"selected":["a.toml"],"published_chunks":["x.b64"]}"#;
        let selection = ConfigSelection::parse(Some(old));
        assert_eq!(selection.selected.len(), 1);
        assert!(!selection.bundle_published);
    }
}
