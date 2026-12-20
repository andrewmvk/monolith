//! `monolith-server.json`, the entry an invite adds to a plain `.mrpack`.
//! Other launchers ignore it, so an invite is still a modpack for them.
use super::service::UpdateService;
use crate::ErrorKind;
use crate::ssh::content::model::{SOURCE_CURSEFORGE, SOURCE_MODRINTH};
use crate::ssh::content::pack::{is_invite_path, valid_entry_path};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MANIFEST_ENTRY: &str = "monolith-server.json";
pub const MANIFEST_FORMAT: u32 = 1;
/// A hostile archive cannot make the app read a huge entry.
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

const MAX_NAME_CHARS: usize = 100;
const MAX_ADDRESS_CHARS: usize = 255;
const MAX_ID_CHARS: usize = 64;
const MAX_REQUIRES: usize = 64;
const MAX_LINK_PATH_CHARS: usize = 512;
const MAX_REMOVED: usize = 10_000;

/// A file of an invite that is linked instead of carried: it is downloaded
/// from `url`, which is one of the hosts packs may be downloaded from.
/// Without a `url` the author of the file does not allow downloads from
/// elsewhere, so the player gets it from `page_url` by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedItem {
    /// `modrinth` or `curseforge`.
    pub source: String,
    /// Where the file ends up, relative to the instance.
    pub path: String,
    pub name: String,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub url: Option<String>,
    pub page_url: Option<String>,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub size: u64,
    /// `both` or `client`.
    pub side: String,
    /// The projects this file needs to work. Older invites do not say, which
    /// leaves what they bring in without a dependency label.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    /// The file was put on the server as something another file needs, not
    /// because the owner chose it. Older invites do not say.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dependency: bool,
}

impl LinkedItem {
    /// The item with its page address dropped unless it is on the CurseForge
    /// website, so an invite cannot send a player to any other site.
    pub fn with_trusted_page_url(mut self) -> Self {
        self.page_url = self
            .page_url
            .filter(|url| crate::curseforge::download::is_page_address(url));
        self
    }
}

/// How one file of an invite relates to the others: the project it belongs
/// to, the projects it needs and whether it came in as a dependency. The
/// pack itself carries none of this, and the diff of an update needs it to
/// tell a dependency from a mod the owner chose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemLinks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dependency: bool,
}

impl ItemLinks {
    pub fn is_empty(&self) -> bool {
        self.project_id.is_none()
            && self.requires.is_empty()
            && !self.dependency
    }

    fn is_valid(&self) -> bool {
        let id_ok = |id: &str| id.len() <= MAX_ID_CHARS && !has_control(id);
        self.project_id.as_deref().is_none_or(id_ok)
            && self.requires.len() <= MAX_REQUIRES
            && self.requires.iter().all(|id| id_ok(id))
    }
}

impl From<&LinkedItem> for ItemLinks {
    fn from(item: &LinkedItem) -> Self {
        Self {
            project_id: item.project_id.clone(),
            requires: item.requires.clone(),
            dependency: item.dependency,
        }
    }
}

/// The modpack an invite is built on. The invite does not carry what the
/// modpack provides: the player's app downloads the modpack from its site by
/// these ids, and then applies what the invite carries on top of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteModpack {
    /// `curseforge` or `modrinth`.
    pub source: String,
    pub project_id: String,
    pub version_id: String,
    pub name: String,
}

fn is_modrinth_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_CHARS
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

impl InviteModpack {
    /// Whether the ids are well formed for the site they name, so nothing
    /// but a project and a file of that site can be asked for.
    pub fn is_valid(&self) -> bool {
        let ids_ok = match self.source.as_str() {
            SOURCE_CURSEFORGE => {
                crate::curseforge::parse_id(&self.project_id).is_some()
                    && crate::curseforge::parse_id(&self.version_id).is_some()
            }
            SOURCE_MODRINTH => {
                is_modrinth_id(&self.project_id)
                    && is_modrinth_id(&self.version_id)
            }
            _ => false,
        };
        ids_ok
            && !self.name.trim().is_empty()
            && self.name.chars().count() <= MAX_NAME_CHARS
            && !has_control(&self.name)
    }
}

/// Whether a list of paths of the modpack that players lose is one an
/// invite may carry.
pub fn are_removed_paths_valid(removed: &[String]) -> bool {
    removed.len() <= MAX_REMOVED
        && removed.iter().all(|path| {
            path.len() <= MAX_LINK_PATH_CHARS
                && !has_control(path)
                && valid_entry_path(path)
                && is_invite_path(path)
        })
}

/// The CurseForge files among `items`, which an invite links and never
/// carries.
pub fn curseforge_items(items: &[LinkedItem]) -> Vec<LinkedItem> {
    items
        .iter()
        .filter(|item| item.source == SOURCE_CURSEFORGE)
        .cloned()
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteManifest {
    pub format: u32,
    pub server_name: String,
    /// What players type in Minecraft to join, as saved with the server.
    pub address: String,
    pub game_version: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    /// Tells the invites of one server apart from those of others.
    pub invite_id: String,
    /// The content revision of the server this pack was made from.
    pub revision: u64,
    /// The icon of the modpack the server runs, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    /// The update service the owner publishes to, with the key that signs
    /// what it serves. Absent when the owner has no update service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_service: Option<UpdateService>,
    /// The SHA-512 of every file the archive carries instead of linking.
    #[serde(default)]
    pub embedded: BTreeMap<String, String>,
    /// The CurseForge content, which is never carried: it is linked, or
    /// to be downloaded by hand when its author does not allow links.
    #[serde(default)]
    pub curseforge: Vec<LinkedItem>,
    /// What the files of the pack are to each other, by their path in it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, ItemLinks>,
    /// The modpack the invite is built on, when the server has one. The
    /// invite then lists and carries what the owner changed against it, and
    /// lists everything when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modpack: Option<InviteModpack>,
    /// The paths of the modpack's files that the owner removed or switched
    /// off, which players do not get.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

const ICON_PREFIXES: [&str; 2] =
    ["https://cdn.modrinth.com/", "https://media.forgecdn.net/"];

/// Whether `url` is a place the icon of a modpack may be fetched from.
pub fn is_allowed_icon(url: &str) -> bool {
    ICON_PREFIXES.iter().any(|prefix| url.starts_with(prefix))
}

fn invalid(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteInvalid(message.into()).into()
}

fn has_control(text: &str) -> bool {
    text.chars().any(char::is_control)
}

/// Whether `text` is a SHA-512 as lowercase hex.
pub fn is_sha512(text: &str) -> bool {
    text.len() == 128
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether `address` is one players can join: a host with an optional port,
/// without spaces or control characters.
pub fn is_valid_address(address: &str) -> bool {
    let address = address.trim();
    !address.is_empty()
        && address.len() <= MAX_ADDRESS_CHARS
        && !address.chars().any(|c| c.is_whitespace() || c.is_control())
        && crate::api::server_address::parse_server_address(address).is_ok()
}

impl InviteManifest {
    /// Reads and checks a manifest. `bytes` must already be within
    /// [`MAX_MANIFEST_BYTES`].
    pub fn parse(bytes: &[u8]) -> crate::Result<Self> {
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(invalid("the invite information is too large"));
        }
        let manifest: Self = serde_json::from_slice(bytes)
            .map_err(|_| invalid("the invite information is damaged"))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> crate::Result<()> {
        if self.format != MANIFEST_FORMAT {
            return Err(invalid(
                "this invite was made by a different version of Monolith",
            ));
        }
        let name = self.server_name.trim();
        if name.is_empty()
            || name.chars().count() > MAX_NAME_CHARS
            || has_control(name)
        {
            return Err(invalid("the server name in the invite is not valid"));
        }
        if !is_valid_address(&self.address) {
            return Err(invalid(
                "the server address in the invite is not valid",
            ));
        }
        if self.invite_id.len() < 8
            || self.invite_id.len() > 64
            || !self
                .invite_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(invalid("the invite id is not valid"));
        }
        for text in [
            self.game_version.as_deref(),
            self.loader.as_deref(),
            self.loader_version.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if text.len() > MAX_NAME_CHARS || has_control(text) {
                return Err(invalid("the invite information is damaged"));
            }
        }
        if self
            .update_service
            .as_ref()
            .is_some_and(|service| !service.is_valid())
        {
            return Err(invalid(
                "the update service in the invite is not valid",
            ));
        }
        if self.embedded.values().any(|hash| !is_sha512(hash)) {
            return Err(invalid("the invite information is damaged"));
        }
        if self.links.iter().any(|(path, links)| {
            path.len() > MAX_LINK_PATH_CHARS
                || has_control(path)
                || !links.is_valid()
        }) {
            return Err(invalid("the invite information is damaged"));
        }
        if self
            .modpack
            .as_ref()
            .is_some_and(|modpack| !modpack.is_valid())
        {
            return Err(invalid(
                "the modpack named in the invite is not valid",
            ));
        }
        if !are_removed_paths_valid(&self.removed) {
            return Err(invalid("the invite information is damaged"));
        }
        Ok(())
    }

    pub fn to_bytes(&self) -> crate::Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invite::service::PublishKey;

    #[test]
    fn a_manual_download_page_must_be_on_the_curseforge_website() {
        let page = |url: &str| LinkedItem {
            source: "curseforge".to_owned(),
            path: "mods/a.jar".to_owned(),
            name: "a.jar".to_owned(),
            project_id: None,
            version_id: None,
            url: None,
            page_url: Some(url.to_owned()),
            sha1: None,
            sha512: None,
            size: 1,
            side: "both".to_owned(),
            requires: Vec::new(),
            dependency: false,
        };
        let kept = |url: &str| page(url).with_trusted_page_url().page_url;
        assert!(
            kept("https://www.curseforge.com/minecraft/mc-mods/a/files/1")
                .is_some()
        );
        for url in [
            "https://evil.example/a",
            "http://www.curseforge.com/a",
            "https://www.curseforge.com.evil.example/a",
            "https://www.curseforge.com@evil.example/a",
            "javascript:alert(1)",
        ] {
            assert!(kept(url).is_none(), "{url}");
        }
    }

    fn service() -> UpdateService {
        PublishKey::generate().unwrap().0.service()
    }

    fn sample() -> InviteManifest {
        InviteManifest {
            format: MANIFEST_FORMAT,
            server_name: "My server".to_owned(),
            address: "play.example.com:25566".to_owned(),
            game_version: Some("1.21.1".to_owned()),
            loader: Some("fabric".to_owned()),
            loader_version: Some("0.16.0".to_owned()),
            invite_id: "0123456789abcdef".to_owned(),
            revision: 3,
            icon_url: None,
            update_service: Some(service()),
            embedded: BTreeMap::new(),
            curseforge: Vec::new(),
            links: BTreeMap::new(),
            modpack: None,
            removed: Vec::new(),
        }
    }

    #[test]
    fn a_manifest_round_trips() {
        let mut manifest = sample();
        manifest
            .embedded
            .insert("overrides/config/a.toml".to_owned(), "a".repeat(128));
        let parsed = InviteManifest::parse(&manifest.to_bytes().unwrap());
        assert_eq!(parsed.unwrap(), manifest);
    }

    #[test]
    fn links_round_trip_and_older_manifests_have_none() {
        let mut manifest = sample();
        manifest.links.insert(
            "mods/malilib.jar".to_owned(),
            ItemLinks {
                project_id: Some("GcWjdA9I".to_owned()),
                requires: Vec::new(),
                dependency: true,
            },
        );
        let parsed = InviteManifest::parse(&manifest.to_bytes().unwrap());
        assert_eq!(parsed.unwrap(), manifest);

        let older = serde_json::to_string(&sample()).unwrap();
        assert!(!older.contains("links"));
        assert!(
            InviteManifest::parse(older.as_bytes())
                .unwrap()
                .links
                .is_empty()
        );
    }

    #[test]
    fn links_with_odd_text_are_refused() {
        let mut manifest = sample();
        manifest.links.insert(
            "mods/a.jar".to_owned(),
            ItemLinks {
                project_id: Some("bad\nid".to_owned()),
                ..ItemLinks::default()
            },
        );
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn a_manifest_without_an_update_service_is_valid() {
        let mut manifest = sample();
        manifest.update_service = None;
        let json = serde_json::to_string(&manifest).unwrap();
        assert!(!json.contains("update_service"));
        assert!(InviteManifest::parse(json.as_bytes()).is_ok());
    }

    #[test]
    fn the_link_of_an_older_invite_is_ignored() {
        let mut value = serde_json::to_value(sample()).unwrap();
        value["update_url"] = "https://example.com/u.json".into();
        value.as_object_mut().unwrap().remove("update_service");
        let parsed = InviteManifest::parse(value.to_string().as_bytes());
        assert_eq!(parsed.unwrap().update_service, None);
    }

    #[test]
    fn an_invalid_manifest_is_refused() {
        let reject = |change: &dyn Fn(&mut InviteManifest)| {
            let mut manifest = sample();
            change(&mut manifest);
            assert!(manifest.validate().is_err());
        };
        reject(&|m| m.format = 2);
        reject(&|m| m.server_name = "  ".to_owned());
        reject(&|m| m.server_name = "a\nb".to_owned());
        reject(&|m| m.address = "bad host".to_owned());
        reject(&|m| m.address = String::new());
        reject(&|m| m.invite_id = "short".to_owned());
        reject(&|m| m.invite_id = "has spaces in it!".to_owned());
        reject(&|m| {
            m.update_service = Some(UpdateService {
                id: service().id,
                public_key: service().public_key,
            });
        });
        reject(&|m| {
            m.update_service = Some(UpdateService {
                id: "x".to_owned(),
                public_key: "y".to_owned(),
            });
        });
        reject(&|m| {
            m.embedded
                .insert("overrides/a".to_owned(), "short".to_owned());
        });
        assert!(InviteManifest::parse(b"not json").is_err());
    }

    fn base() -> InviteModpack {
        InviteModpack {
            source: "curseforge".to_owned(),
            project_id: "cf:925200".to_owned(),
            version_id: "cf:6000000".to_owned(),
            name: "All the Mods 10".to_owned(),
        }
    }

    #[test]
    fn the_modpack_an_invite_is_built_on_round_trips() {
        let mut manifest = sample();
        manifest.modpack = Some(base());
        manifest.removed =
            vec!["mods/old.jar".to_owned(), "config/gone.toml".to_owned()];
        let parsed = InviteManifest::parse(&manifest.to_bytes().unwrap());
        assert_eq!(parsed.unwrap(), manifest);
    }

    #[test]
    fn an_invite_without_a_modpack_still_reads() {
        let older = serde_json::to_string(&sample()).unwrap();
        assert!(!older.contains("modpack"));
        assert!(!older.contains("removed"));
        let parsed = InviteManifest::parse(older.as_bytes()).unwrap();
        assert_eq!(parsed.modpack, None);
        assert!(parsed.removed.is_empty());
    }

    #[test]
    fn the_modpack_and_the_removed_paths_are_checked() {
        let reject = |change: &dyn Fn(&mut InviteManifest)| {
            let mut manifest = sample();
            manifest.modpack = Some(base());
            change(&mut manifest);
            assert!(manifest.validate().is_err());
        };
        reject(&|m| m.modpack.as_mut().unwrap().source = "other".to_owned());
        reject(&|m| m.modpack.as_mut().unwrap().project_id = "123".to_owned());
        reject(&|m| {
            m.modpack.as_mut().unwrap().version_id = "cf:abc".to_owned();
        });
        reject(&|m| m.modpack.as_mut().unwrap().name = "a\nb".to_owned());
        reject(&|m| {
            m.modpack = Some(InviteModpack {
                source: "modrinth".to_owned(),
                project_id: "../x".to_owned(),
                version_id: "abc".to_owned(),
                name: "Pack".to_owned(),
            });
        });
        reject(&|m| m.removed = vec!["../mods/a.jar".to_owned()]);
        reject(&|m| m.removed = vec!["saves/world/level.dat".to_owned()]);
        reject(&|m| m.removed = vec!["mods/a\n.jar".to_owned()]);

        let mut modrinth = sample();
        modrinth.modpack = Some(InviteModpack {
            source: "modrinth".to_owned(),
            project_id: "P7dR8mSH".to_owned(),
            version_id: "aBcDeFgH".to_owned(),
            name: "Fabulously Optimized".to_owned(),
        });
        assert!(modrinth.validate().is_ok());
    }

    #[test]
    fn a_manifest_over_the_size_cap_is_refused() {
        let big = vec![b' '; MAX_MANIFEST_BYTES as usize + 1];
        assert!(InviteManifest::parse(&big).is_err());
    }
}
