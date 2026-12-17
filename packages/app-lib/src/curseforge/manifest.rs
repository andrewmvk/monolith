//! The `manifest.json` of a CurseForge modpack: the game version and loader
//! it needs, the files to download and the folder whose contents are copied
//! over the game folder.
use crate::error::input_error;
use serde::Deserialize;

pub(crate) const MANIFEST_NAME: &str = "manifest.json";
const DEFAULT_OVERRIDES: &str = "overrides";
const MANIFEST_TYPE: &str = "minecraftModpack";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawManifest {
    #[serde(default)]
    manifest_type: Option<String>,
    minecraft: RawMinecraft,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    files: Vec<RawFile>,
    #[serde(default)]
    overrides: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawMinecraft {
    version: String,
    #[serde(default, rename = "modLoaders")]
    mod_loaders: Vec<RawLoader>,
}

#[derive(Debug, Deserialize)]
struct RawLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Debug, Deserialize)]
struct RawFile {
    #[serde(rename = "projectID")]
    project_id: u32,
    #[serde(rename = "fileID")]
    file_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackFile {
    pub project_id: u32,
    pub file_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackLoader {
    /// `forge`, `fabric`, `quilt` or `neoforge`.
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackManifest {
    pub name: String,
    pub version: String,
    pub game_version: String,
    pub loader: Option<PackLoader>,
    pub files: Vec<PackFile>,
    /// The folder of the archive whose contents go over the game folder.
    pub overrides: String,
}

pub(crate) fn invalid(reason: &str) -> crate::Error {
    input_error(format!("this is not a CurseForge modpack: {reason}"))
}

/// Splits `forge-47.2.0` into the loader and its version.
fn parse_loader(id: &str) -> Option<PackLoader> {
    let (name, version) = id.split_once('-')?;
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "forge" | "fabric" | "quilt" | "neoforge").then(
        || PackLoader {
            name,
            version: version.to_owned(),
        },
    )
}

fn safe_folder(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains(':')
        && name.split('/').all(|part| !part.is_empty() && part != "..")
}

pub(crate) fn parse(bytes: &[u8]) -> crate::Result<PackManifest> {
    let raw: RawManifest = serde_json::from_slice(bytes)
        .map_err(|_| invalid("manifest.json could not be read"))?;
    if let Some(kind) = &raw.manifest_type
        && kind != MANIFEST_TYPE
    {
        return Err(invalid("manifest.json is of another kind"));
    }
    if raw.minecraft.version.trim().is_empty() {
        return Err(invalid("it names no Minecraft version"));
    }
    let overrides = raw
        .overrides
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| DEFAULT_OVERRIDES.to_owned());
    if !safe_folder(&overrides) {
        return Err(invalid("its overrides folder is not a plain folder"));
    }
    let loader = raw
        .minecraft
        .mod_loaders
        .iter()
        .filter(|loader| loader.primary)
        .chain(raw.minecraft.mod_loaders.iter())
        .find_map(|loader| parse_loader(&loader.id));
    Ok(PackManifest {
        name: raw.name,
        version: raw.version,
        game_version: raw.minecraft.version,
        loader,
        files: raw
            .files
            .into_iter()
            .map(|file| PackFile {
                project_id: file.project_id,
                file_id: file.file_id,
            })
            .collect(),
        overrides,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"{
        "minecraft": {
            "version": "1.20.1",
            "modLoaders": [
                {"id": "forge-47.2.0", "primary": false},
                {"id": "fabric-0.15.7", "primary": true}
            ]
        },
        "manifestType": "minecraftModpack",
        "manifestVersion": 1,
        "name": "Pack",
        "version": "1.2",
        "author": "someone",
        "files": [
            {"projectID": 10, "fileID": 100, "required": true},
            {"projectID": 11, "fileID": 110},
            {"projectID": 12, "fileID": 120}
        ],
        "overrides": "overrides"
    }"#;

    #[test]
    fn reads_the_game_version_loader_and_files() {
        let manifest = parse(MANIFEST.as_bytes()).unwrap();
        assert_eq!(manifest.game_version, "1.20.1");
        assert_eq!(
            manifest.loader,
            Some(PackLoader {
                name: "fabric".to_owned(),
                version: "0.15.7".to_owned()
            })
        );
        assert_eq!(manifest.files.len(), 3);
        assert_eq!(manifest.overrides, "overrides");
    }

    #[test]
    fn refuses_a_manifest_of_another_kind_or_with_a_bad_overrides_folder() {
        assert!(
            parse(
                br#"{"minecraft":{"version":"1.20.1"},"manifestType":"other"}"#
            )
            .is_err()
        );
        assert!(
            parse(br#"{"minecraft":{"version":"1.20.1"},"overrides":"../x"}"#)
                .is_err()
        );
        assert!(parse(b"not json").is_err());
        assert!(parse(br#"{"minecraft":{"version":" "}}"#).is_err());
    }

    #[test]
    fn a_pack_without_a_known_loader_has_none() {
        let manifest = parse(
            br#"{"minecraft":{"version":"1.20.1","modLoaders":[{"id":"cauldron-1","primary":true}]}}"#,
        )
        .unwrap();
        assert_eq!(manifest.loader, None);
        assert_eq!(manifest.overrides, "overrides");
    }
}
