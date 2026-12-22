//! Putting an invite on top of the modpack it is built on. The invite only
//! carries what the owner changed, so the pack the player installs is made
//! here: the files of the modpack, without what the owner removed or
//! replaced, and then the files of the invite.
use crate::ErrorKind;
use crate::api::pack::install_from::{PackDependency, PackFile, PackFormat};
use crate::ssh::content::pack::INDEX_ENTRY;
use std::collections::{HashMap, HashSet};
use std::io::{BufReader, BufWriter, Read, Seek};
use std::path::Path;

const MAX_INDEX_BYTES: u64 = 32 * 1024 * 1024;
const OVERRIDE_ROOTS: [&str; 3] =
    ["overrides/", "client-overrides/", "server-overrides/"];

fn invalid(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteInvalid(message.into()).into()
}

/// The path of a file with the suffix of switched off files taken away, so
/// that a file and its switched off copy are one.
pub(crate) fn active(path: &str) -> &str {
    path.strip_suffix(".disabled").unwrap_or(path)
}

/// Where an archive entry ends up in the instance.
fn carried_path(entry: &str) -> Option<&str> {
    OVERRIDE_ROOTS
        .iter()
        .find_map(|root| entry.strip_prefix(root))
}

fn read_index<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    what: &str,
) -> crate::Result<PackFormat> {
    let entry = archive
        .by_name(INDEX_ENTRY)
        .map_err(|_| invalid(format!("{what} is not a valid modpack")))?;
    if entry.size() > MAX_INDEX_BYTES {
        return Err(invalid(format!("{what} lists too many files")));
    }
    let mut bytes = Vec::new();
    entry.take(MAX_INDEX_BYTES).read_to_end(&mut bytes)?;
    serde_json::from_slice(&bytes)
        .map_err(|_| invalid(format!("{what} is not a valid modpack")))
}

fn open(
    path: &Path,
    what: &str,
) -> crate::Result<zip::ZipArchive<BufReader<std::fs::File>>> {
    let file = std::fs::File::open(path)?;
    zip::ZipArchive::new(BufReader::new(file))
        .map_err(|_| invalid(format!("{what} is not a valid modpack")))
}

/// The index of the pack made of `base` with `overlay` on top: the files of
/// the modpack that were not removed or replaced, then the files of the
/// invite. The game and the loader are the invite's, which is what the
/// server runs.
fn merge_indexes(
    base: PackFormat,
    overlay: &PackFormat,
    removed: &HashSet<&str>,
) -> PackFormat {
    let replaced: HashSet<&str> = overlay
        .files
        .iter()
        .map(|file| active(file.path.as_str()))
        .collect();
    let mut files: Vec<PackFile> = base
        .files
        .into_iter()
        .filter(|file| {
            let path = active(file.path.as_str());
            !removed.contains(path) && !replaced.contains(path)
        })
        .collect();
    files.extend(overlay.files.iter().cloned());
    files.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
    let dependencies: HashMap<PackDependency, String> =
        if overlay.dependencies.is_empty() {
            base.dependencies
        } else {
            overlay.dependencies.clone()
        };
    PackFormat {
        files,
        dependencies,
        ..overlay.clone()
    }
}

/// Writes at `output` the pack that `overlay` makes of `base`. A file of
/// `base` is left out when `removed` names it, or when `overlay` has a file
/// for the same path, whichever way each lists it.
pub fn compose(
    base: &Path,
    overlay: &Path,
    removed: &[String],
    output: &Path,
) -> crate::Result<()> {
    let mut base = open(base, "the modpack the invite is built on")?;
    let mut overlay = open(overlay, "the invite")?;
    let base_index =
        read_index(&mut base, "the modpack the invite is built on")?;
    let overlay_index = read_index(&mut overlay, "the invite")?;
    let removed: HashSet<&str> =
        removed.iter().map(|path| active(path)).collect();

    let mut replaced: HashSet<String> = overlay_index
        .files
        .iter()
        .map(|file| active(file.path.as_str()).to_owned())
        .collect();
    for position in 0..overlay.len() {
        let entry = overlay.by_index_raw(position)?;
        if let Some(path) = entry.name().ok().as_deref().and_then(carried_path)
        {
            replaced.insert(active(path).to_owned());
        }
    }

    let file = std::fs::File::create(output)?;
    let mut writer = zip::ZipWriter::new(BufWriter::new(file));
    for position in 0..base.len() {
        let entry = base.by_index_raw(position)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.into_owned();
        if name == INDEX_ENTRY {
            continue;
        }
        if let Some(path) = carried_path(&name) {
            let path = active(path);
            if removed.contains(path) || replaced.contains(path) {
                continue;
            }
        }
        writer.raw_copy_file(entry)?;
    }
    for position in 0..overlay.len() {
        let entry = overlay.by_index_raw(position)?;
        if entry.is_dir() || entry.name()? == INDEX_ENTRY {
            continue;
        }
        writer.raw_copy_file(entry)?;
    }

    let index = merge_indexes(base_index, &overlay_index, &removed);
    writer.start_file(INDEX_ENTRY, zip::write::SimpleFileOptions::default())?;
    std::io::Write::write_all(
        &mut writer,
        &serde_json::to_vec_pretty(&index)?,
    )?;
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::pack::install_from::PackFileHash;
    use std::io::Write;

    fn pack_file(path: &str) -> PackFile {
        PackFile {
            path: path.to_owned().try_into().unwrap(),
            hashes: HashMap::from([
                (PackFileHash::Sha1, "a".repeat(40)),
                (PackFileHash::Sha512, "b".repeat(128)),
            ]),
            env: None,
            downloads: vec![format!("https://cdn.modrinth.com/data/{path}")],
            file_size: 1,
        }
    }

    fn index(name: &str, files: &[&str], game: &str) -> PackFormat {
        PackFormat {
            game: "minecraft".to_owned(),
            format_version: 1,
            version_id: "1".to_owned(),
            name: name.to_owned(),
            summary: None,
            files: files.iter().map(|path| pack_file(path)).collect(),
            dependencies: HashMap::from([(
                PackDependency::Minecraft,
                game.to_owned(),
            )]),
        }
    }

    fn write_pack(
        dir: &Path,
        name: &str,
        index: &PackFormat,
        entries: &[(&str, &str)],
    ) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut writer =
            zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, text) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(text.as_bytes()).unwrap();
        }
        writer.start_file(INDEX_ENTRY, options).unwrap();
        writer
            .write_all(&serde_json::to_vec(index).unwrap())
            .unwrap();
        writer.finish().unwrap();
        path
    }

    fn entries_of(path: &Path) -> Vec<(String, String)> {
        let mut archive = open(path, "pack").unwrap();
        let mut found = Vec::new();
        for position in 0..archive.len() {
            let mut entry = archive.by_index(position).unwrap();
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            found.push((entry.name().unwrap().into_owned(), text));
        }
        found.sort();
        found
    }

    #[test]
    fn the_invite_is_put_on_top_of_the_modpack() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_pack(
            dir.path(),
            "base.mrpack",
            &index(
                "Pack",
                &["mods/kept.jar", "mods/removed.jar", "mods/replaced.jar"],
                "1.21.1",
            ),
            &[
                ("overrides/config/pack.toml", "pack"),
                ("overrides/config/edited.toml", "pack"),
                ("overrides/kubejs/assets/a.png", "png"),
                ("overrides/config/removed.toml", "old"),
                ("monolith-curseforge.json", "{}"),
            ],
        );
        let overlay = write_pack(
            dir.path(),
            "invite.mrpack",
            &index("Server", &["mods/replaced.jar", "mods/mine.jar"], "1.21.1"),
            &[
                ("overrides/config/edited.toml", "mine"),
                ("monolith-server.json", "{}"),
            ],
        );
        let output = dir.path().join("out.mrpack");

        compose(
            &base,
            &overlay,
            &[
                "mods/removed.jar".to_owned(),
                "config/removed.toml".to_owned(),
            ],
            &output,
        )
        .unwrap();

        let mut archive = open(&output, "pack").unwrap();
        let composed = read_index(&mut archive, "pack").unwrap();
        let listed: Vec<&str> = composed
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(
            listed,
            ["mods/kept.jar", "mods/mine.jar", "mods/replaced.jar"]
        );
        assert_eq!(composed.name, "Server");
        let names: Vec<(String, String)> = entries_of(&output)
            .into_iter()
            .filter(|(name, _)| name != INDEX_ENTRY)
            .collect();
        assert_eq!(
            names,
            [
                ("monolith-curseforge.json".to_owned(), "{}".to_owned()),
                ("monolith-server.json".to_owned(), "{}".to_owned()),
                ("overrides/config/edited.toml".to_owned(), "mine".to_owned()),
                ("overrides/config/pack.toml".to_owned(), "pack".to_owned()),
                ("overrides/kubejs/assets/a.png".to_owned(), "png".to_owned()),
            ]
        );
    }

    #[test]
    fn a_switched_off_file_and_its_active_name_are_one() {
        let removed: HashSet<&str> = HashSet::from(["mods/a.jar"]);
        let mut overlay = index("Server", &["mods/b.jar.disabled"], "1.21.1");
        overlay.files.truncate(1);
        let base =
            index("Pack", &["mods/a.jar.disabled", "mods/b.jar"], "1.20.1");
        let merged = merge_indexes(base, &overlay, &removed);
        let listed: Vec<&str> =
            merged.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(listed, ["mods/b.jar.disabled"]);
        assert_eq!(merged.dependencies[&PackDependency::Minecraft], "1.21.1");
    }

    #[test]
    fn something_that_is_not_a_modpack_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let broken = dir.path().join("broken.mrpack");
        std::fs::write(&broken, b"not a zip").unwrap();
        let overlay = write_pack(
            dir.path(),
            "invite.mrpack",
            &index("Server", &[], "1.21.1"),
            &[],
        );
        let result =
            compose(&broken, &overlay, &[], &dir.path().join("out.mrpack"));
        assert!(result.is_err());
    }
}
