//! `update.json`, the small self-contained file an owner publishes to the
//! update service. It lists every linked file of a revision, so no pack has to
//! be hosted: the player's app builds the update from it. See
//! [`super::service`] for how it is fetched and verified.
use super::config_bundle::ConfigBundleRef;
use super::manifest::{
    InviteModpack, LinkedItem, are_removed_paths_valid, is_sha512,
    is_valid_address,
};
use super::read::{InstalledPack, InviteFile};
use crate::ErrorKind;
use crate::api::ssh_content::ALLOWED_DOWNLOAD_PREFIXES;
use crate::curseforge::download::is_allowed_download_address;
use serde::{Deserialize, Serialize};

pub const UPDATE_FORMAT: u32 = 1;
pub const MAX_DESCRIPTOR_BYTES: usize = 1024 * 1024;
const MAX_ITEMS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateDescriptor {
    pub format: u32,
    pub invite_id: String,
    pub revision: u64,
    /// The icon of the modpack the server runs, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    pub game_version: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    /// The address players join with. Files published before it existed
    /// have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Every linked file of this revision, Modrinth and CurseForge.
    pub items: Vec<LinkedItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_bundle: Option<ConfigBundleRef>,
    /// The modpack the server is built on, when it has one. `items` then
    /// only lists what the owner changed against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modpack: Option<InviteModpack>,
    /// The paths of the modpack's files that players do not get.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

fn invalid(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteUpdateFailed(message.into()).into()
}

/// Whether the places a pack's files may be downloaded from include `url`.
pub fn is_allowed_download(url: &str) -> bool {
    ALLOWED_DOWNLOAD_PREFIXES
        .iter()
        .any(|prefix| url.starts_with(prefix))
        || is_allowed_download_address(url)
}

impl UpdateDescriptor {
    pub fn parse(bytes: &[u8]) -> crate::Result<Self> {
        if bytes.len() > MAX_DESCRIPTOR_BYTES {
            return Err(invalid("the update information is too large"));
        }
        let descriptor: Self = serde_json::from_slice(bytes)
            .map_err(|_| invalid("the update information is damaged"))?;
        if descriptor.format != UPDATE_FORMAT {
            return Err(invalid(
                "the update was published by a different version of Monolith",
            ));
        }
        if descriptor
            .address
            .as_deref()
            .is_some_and(|address| !is_valid_address(address))
        {
            return Err(invalid(
                "the server address in the update is not valid",
            ));
        }
        if descriptor.items.len() > MAX_ITEMS {
            return Err(invalid("the update information is damaged"));
        }
        for item in &descriptor.items {
            item.check().map_err(|reason| {
                invalid(format!("{}: {reason}", item.name))
            })?;
        }
        if descriptor
            .modpack
            .as_ref()
            .is_some_and(|modpack| !modpack.is_valid())
            || !are_removed_paths_valid(&descriptor.removed)
        {
            return Err(invalid("the update information is damaged"));
        }
        if let Some(bundle) = &descriptor.config_bundle {
            bundle
                .validate()
                .map_err(|reason| invalid(reason.to_owned()))?;
        }
        Ok(descriptor)
    }

    /// What the instance holds once the update is installed.
    pub fn installed_pack(&self) -> InstalledPack {
        InstalledPack {
            game_version: self.game_version.clone(),
            loader: self.loader.clone(),
            loader_version: self.loader_version.clone(),
            files: self
                .items
                .iter()
                .filter(|item| item.url.is_some())
                .map(InviteFile::from_item)
                .collect(),
        }
    }
}

impl LinkedItem {
    /// Whether the file can be fetched and verified, or is one to get by
    /// hand.
    pub fn check(&self) -> Result<(), &'static str> {
        if !super::read::is_safe_pack_path(&self.path) {
            return Err("its path is not allowed");
        }
        let Some(url) = &self.url else {
            return Ok(());
        };
        if !is_allowed_download(url) {
            return Err("it is downloaded from a host that is not allowed");
        }
        if self.sha1.is_none() || !self.sha512.as_deref().is_some_and(is_sha512)
        {
            return Err("it has no checksum to verify it");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invite::config_bundle;

    fn item(path: &str, url: Option<&str>) -> LinkedItem {
        LinkedItem {
            source: "modrinth".to_owned(),
            path: path.to_owned(),
            name: "a.jar".to_owned(),
            project_id: Some("p".to_owned()),
            version_id: Some("v".to_owned()),
            url: url.map(str::to_owned),
            page_url: None,
            sha1: Some("a".repeat(40)),
            sha512: Some("b".repeat(128)),
            size: 3,
            side: "both".to_owned(),
            requires: Vec::new(),
            dependency: false,
        }
    }

    fn descriptor(items: Vec<LinkedItem>) -> UpdateDescriptor {
        UpdateDescriptor {
            format: UPDATE_FORMAT,
            invite_id: "0123456789abcdef".to_owned(),
            revision: 5,
            icon_url: None,
            game_version: Some("1.21.1".to_owned()),
            loader: Some("fabric".to_owned()),
            loader_version: Some("0.16.0".to_owned()),
            address: Some("play.example.com:25566".to_owned()),
            items,
            config_bundle: None,
            modpack: None,
            removed: Vec::new(),
        }
    }

    fn parse(value: &UpdateDescriptor) -> crate::Result<UpdateDescriptor> {
        UpdateDescriptor::parse(&serde_json::to_vec(value).unwrap())
    }

    #[test]
    fn a_descriptor_round_trips_and_is_checked() {
        let value = descriptor(vec![item(
            "mods/a.jar",
            Some("https://cdn.modrinth.com/data/p/versions/v/a.jar"),
        )]);
        assert_eq!(parse(&value).unwrap(), value);

        let mut other = value;
        other.format = 9;
        assert!(parse(&other).is_err());
        assert!(UpdateDescriptor::parse(b"{").is_err());
        assert!(
            UpdateDescriptor::parse(&vec![b' '; MAX_DESCRIPTOR_BYTES + 1])
                .is_err()
        );
    }

    #[test]
    fn the_modpack_and_the_removed_paths_are_optional_and_checked() {
        let value = descriptor(Vec::new());
        let text = serde_json::to_string(&value).unwrap();
        assert!(!text.contains("modpack") && !text.contains("removed"));

        let mut based = descriptor(Vec::new());
        based.modpack = Some(InviteModpack {
            source: "curseforge".to_owned(),
            project_id: "cf:1".to_owned(),
            version_id: "cf:2".to_owned(),
            name: "Pack".to_owned(),
        });
        based.removed = vec!["mods/old.jar".to_owned()];
        assert_eq!(parse(&based).unwrap(), based);

        let mut bad = based.clone();
        bad.removed = vec!["saves/level.dat".to_owned()];
        assert!(parse(&bad).is_err());
        let mut bad = based;
        bad.modpack.as_mut().unwrap().project_id = "x".to_owned();
        assert!(parse(&bad).is_err());
    }

    #[test]
    fn the_address_is_optional_and_checked() {
        let mut value = descriptor(Vec::new());
        value.address = None;
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(
            !String::from_utf8(bytes.clone())
                .unwrap()
                .contains("address")
        );
        assert_eq!(UpdateDescriptor::parse(&bytes).unwrap().address, None);

        let old_file = br#"{"format":1,"invite_id":"0123456789abcdef","revision":1,"game_version":null,"loader":null,"loader_version":null,"items":[]}"#;
        assert_eq!(UpdateDescriptor::parse(old_file).unwrap().address, None);

        for address in ["bad host", "", "mc.example.com:99999"] {
            let mut bad = descriptor(Vec::new());
            bad.address = Some(address.to_owned());
            assert!(parse(&bad).is_err(), "{address}");
        }
    }

    #[test]
    fn a_descriptor_with_an_address_stays_far_below_the_cap() {
        let value = descriptor(Vec::new());
        assert!(serde_json::to_vec(&value).unwrap().len() < 1024);
    }

    #[test]
    fn items_must_come_from_allowed_hosts_with_checksums() {
        let bad = |item: LinkedItem| parse(&descriptor(vec![item])).is_err();
        assert!(bad(item("mods/a.jar", Some("https://example.com/a.jar"))));
        assert!(bad(item(
            "mods/a.jar",
            Some("http://cdn.modrinth.com/data/p/a.jar")
        )));
        assert!(bad(item(
            "../mods/a.jar",
            Some("https://cdn.modrinth.com/data/p/a.jar")
        )));
        let mut unchecked =
            item("mods/a.jar", Some("https://cdn.modrinth.com/data/p/a.jar"));
        unchecked.sha512 = None;
        assert!(bad(unchecked));
        let manual = item("mods/a.jar", None);
        assert!(parse(&descriptor(vec![manual])).is_ok());
    }

    #[test]
    fn what_an_item_requires_is_optional_and_carried_to_the_installed_file() {
        let old = br#"{"format":1,"invite_id":"0123456789abcdef","revision":5,
            "game_version":null,"loader":null,"loader_version":null,
            "items":[{"source":"modrinth","path":"mods/a.jar","name":"a.jar",
            "project_id":"p","version_id":"v","url":null,"page_url":null,
            "sha1":null,"sha512":null,"size":3,"side":"both"}]}"#;
        let parsed = UpdateDescriptor::parse(old).unwrap();
        assert!(parsed.items[0].requires.is_empty());

        let mut needy = item(
            "mods/a.jar",
            Some("https://cdn.modrinth.com/data/p/versions/v/a.jar"),
        );
        needy.requires = vec!["lib".to_owned()];
        needy.dependency = true;
        let value = descriptor(vec![needy]);
        assert_eq!(parse(&value).unwrap(), value);
        assert_eq!(
            value.installed_pack().files[0].requires,
            vec!["lib".to_owned()]
        );
        assert!(value.installed_pack().files[0].dependency);
    }

    fn bundle() -> ConfigBundleRef {
        let built = config_bundle::build(vec![config_bundle::BundleFile {
            path: "jei/jei-client.toml".to_owned(),
            bytes: b"a = 1
"
            .to_vec(),
        }])
        .unwrap();
        built.reference
    }

    #[test]
    fn a_descriptor_may_carry_a_config_bundle_that_is_checked() {
        let mut value = descriptor(Vec::new());
        value.config_bundle = Some(bundle());
        assert_eq!(parse(&value).unwrap(), value);

        let mut damaged = value;
        damaged.config_bundle.as_mut().unwrap().files[0].path =
            "../x.toml".to_owned();
        assert!(parse(&damaged).is_err());

        let without = serde_json::to_string(&descriptor(Vec::new())).unwrap();
        assert!(!without.contains("config_bundle"));
        assert!(
            UpdateDescriptor::parse(without.as_bytes())
                .unwrap()
                .config_bundle
                .is_none()
        );
    }

    #[test]
    fn a_descriptor_with_a_large_bundle_listing_fits_the_cap() {
        let files: Vec<config_bundle::BundleFile> = (0
            ..config_bundle::MAX_FILES)
            .map(|index| config_bundle::BundleFile {
                path: format!(
                    "mod-with-a-long-folder-name/sub/config-{index}.toml"
                ),
                bytes: format!(
                    "value = {index}
"
                )
                .into_bytes(),
            })
            .collect();
        let mut value = descriptor(Vec::new());
        value.config_bundle =
            Some(config_bundle::build(files).unwrap().reference);
        let text = serde_json::to_vec_pretty(&value).unwrap();
        assert!(text.len() < MAX_DESCRIPTOR_BYTES / 2, "{}", text.len());
        assert!(UpdateDescriptor::parse(&text).is_ok());
    }

    #[test]
    fn manual_items_are_not_installed_files() {
        let value = descriptor(vec![
            item(
                "mods/a.jar",
                Some("https://edge.forgecdn.net/files/1/2/a.jar"),
            ),
            item("mods/b.jar", None),
        ]);
        let installed = value.installed_pack();
        assert_eq!(installed.files.len(), 1);
        assert_eq!(installed.files[0].path, "mods/a.jar");
    }

    #[test]
    fn download_hosts_are_the_allowed_ones() {
        assert!(is_allowed_download("https://cdn.modrinth.com/data/x/y.jar"));
        assert!(is_allowed_download(
            "https://edge.forgecdn.net/files/1/2/a.jar"
        ));
        assert!(!is_allowed_download("https://cdn.modrinth.com.evil.com/x"));
        assert!(!is_allowed_download("https://example.com/x.jar"));
        for address in [
            "https://edge.forgecdn.net.evil.com/a.jar",
            "https://edge.forgecdn.net@evil.com/a.jar",
            "https://edge.forgecdn.net",
            "http://edge.forgecdn.net/a.jar",
        ] {
            assert!(!is_allowed_download(address), "{address}");
        }
    }
}
