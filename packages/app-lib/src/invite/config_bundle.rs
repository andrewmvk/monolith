use super::manifest::is_sha512;
use crate::ErrorKind;
use crate::error::input_error;
use crate::ssh::content::pack::{EXECUTABLE_EXTENSIONS, extension_of};
use crate::ssh::remote_path::validate_entry_name;
use crate::util::content_hash::encode_hex;
use path_util::SafeRelativeUtf8UnixPathBuf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Cursor, Read, Write};

pub const CONFIG_ROOT: &str = "config";
pub const BUNDLE_FORMAT: u32 = 1;
/// The config text of a large modpack is a few megabytes and compresses five
/// to ten times, so these limits leave room without letting one owner fill
/// the update service.
pub const MAX_FILES: usize = 500;
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_ZIP_BYTES: usize = 3 * 1024 * 1024;
const MAX_PATH_CHARS: usize = 240;

const TEXT_EXTENSIONS: [&str; 14] = [
    "toml",
    "json",
    "json5",
    "jsonc",
    "properties",
    "cfg",
    "txt",
    "yaml",
    "yml",
    "conf",
    "ini",
    "snbt",
    "xml",
    "hocon",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigFileRef {
    pub path: String,
    pub size: u64,
    pub sha512: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigBundleRef {
    pub format: u32,
    pub sha512: String,
    pub zip_size: u64,
    pub file_count: u64,
    pub total_size: u64,
    pub files: Vec<ConfigFileRef>,
}

fn invalid(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteUpdateFailed(message.into()).into()
}

pub fn has_text_extension(path: &str) -> bool {
    extension_of(path).is_some_and(|extension| {
        TEXT_EXTENSIONS.contains(&extension.as_str())
            && !EXECUTABLE_EXTENSIONS.contains(&extension.as_str())
    })
}

fn is_plain_segment(segment: &str) -> bool {
    validate_entry_name(segment).is_ok()
        && !segment.ends_with(['.', ' '])
        && !segment.chars().any(|c| {
            c.is_control()
                || matches!(c, ':' | '\\' | '*' | '?' | '"' | '<' | '>' | '|')
        })
}

pub fn is_config_path(path: &str) -> bool {
    path.len() <= MAX_PATH_CHARS
        && SafeRelativeUtf8UnixPathBuf::try_from(path.to_owned()).is_ok()
        && path.split('/').all(is_plain_segment)
        && has_text_extension(path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Eligibility {
    Ok,
    TooLarge,
    NotText,
    Unreadable,
}

fn is_text_char(c: char) -> bool {
    !c.is_control() || matches!(c, '\t' | '\n' | '\r' | '\u{c}')
}

pub fn inspect_text(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.trim_start_matches('\u{feff}')
        .chars()
        .all(is_text_char)
        .then_some(text)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

pub fn hash_bytes(bytes: &[u8]) -> String {
    encode_hex(Sha512::digest(bytes).as_slice())
}

impl ConfigBundleRef {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.format != BUNDLE_FORMAT {
            return Err(
                "the config files were published by a different version of Monolith",
            );
        }
        let damaged = "the config files are damaged";
        if self.files.is_empty()
            || self.files.len() > MAX_FILES
            || self.file_count != self.files.len() as u64
        {
            return Err(damaged);
        }
        let mut paths = BTreeSet::new();
        let mut total = 0u64;
        for file in &self.files {
            if !is_config_path(&file.path)
                || !is_sha512(&file.sha512)
                || file.size > MAX_FILE_BYTES
                || !paths.insert(file.path.as_str())
            {
                return Err(damaged);
            }
            total += file.size;
        }
        if total != self.total_size || total > MAX_TOTAL_BYTES {
            return Err(damaged);
        }
        let zip_size = usize::try_from(self.zip_size).map_err(|_| damaged)?;
        if !is_sha512(&self.sha512) || zip_size == 0 || zip_size > MAX_ZIP_BYTES
        {
            return Err(damaged);
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct BuiltBundle {
    pub reference: ConfigBundleRef,
    pub archive: Vec<u8>,
}

pub fn build(mut files: Vec<BundleFile>) -> crate::Result<BuiltBundle> {
    if files.is_empty() {
        return Err(input_error("no config files are selected"));
    }
    if files.len() > MAX_FILES {
        return Err(input_error(format!(
            "at most {MAX_FILES} config files can be published"
        )));
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut refs = Vec::with_capacity(files.len());
    let mut total = 0u64;
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    let mut previous: Option<&str> = None;
    for file in &files {
        let size = file.bytes.len() as u64;
        if !is_config_path(&file.path) || previous == Some(file.path.as_str()) {
            return Err(input_error(format!(
                "{} cannot be published as a config file",
                file.path
            )));
        }
        previous = Some(&file.path);
        if size > MAX_FILE_BYTES {
            return Err(input_error(format!("{} is too large", file.path)));
        }
        if inspect_text(&file.bytes).is_none() {
            return Err(input_error(format!(
                "{} is not a text file",
                file.path
            )));
        }
        total += size;
        if total > MAX_TOTAL_BYTES {
            return Err(input_error(
                "the selected config files are too large to publish together",
            ));
        }
        writer
            .start_file(file.path.as_str(), options)
            .map_err(|error| input_error(error.to_string()))?;
        writer.write_all(&file.bytes)?;
        refs.push(ConfigFileRef {
            path: file.path.clone(),
            size,
            sha512: hash_bytes(&file.bytes),
        });
    }
    let archive = writer
        .finish()
        .map_err(|error| input_error(error.to_string()))?
        .into_inner();
    if archive.len() > MAX_ZIP_BYTES {
        return Err(input_error(
            "the selected config files are too large to publish together",
        ));
    }
    let sha512 = hash_bytes(&archive);
    let reference = ConfigBundleRef {
        format: BUNDLE_FORMAT,
        sha512,
        zip_size: archive.len() as u64,
        file_count: refs.len() as u64,
        total_size: total,
        files: refs,
    };
    reference
        .validate()
        .map_err(|reason| input_error(reason.to_owned()))?;
    Ok(BuiltBundle { reference, archive })
}

pub fn read(
    archive: &[u8],
    reference: &ConfigBundleRef,
    wanted: Option<&BTreeSet<String>>,
) -> crate::Result<Vec<BundleFile>> {
    reference
        .validate()
        .map_err(|reason| invalid(reason.to_owned()))?;
    if archive.len() as u64 != reference.zip_size
        || hash_bytes(archive) != reference.sha512
    {
        return Err(invalid("the config files do not match their checksum"));
    }
    let listed: HashMap<&str, &ConfigFileRef> = reference
        .files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    let mut zip = zip::ZipArchive::new(Cursor::new(archive))
        .map_err(|_| invalid("the config files are damaged"))?;
    if zip.len() != reference.files.len() {
        return Err(invalid("the config files are damaged"));
    }
    let mut found = BTreeMap::new();
    let mut total = 0u64;
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|_| invalid("the config files are damaged"))?;
        let name = entry
            .name()
            .map_err(|_| invalid("the config files are damaged"))?
            .into_owned();
        let Some(file) = listed.get(name.as_str()) else {
            return Err(invalid("the config files are damaged"));
        };
        if !entry.is_file()
            || entry.encrypted()
            || entry.size() > file.size
            || found.contains_key(&file.path)
        {
            return Err(invalid("the config files are damaged"));
        }
        if wanted.is_some_and(|wanted| !wanted.contains(&file.path)) {
            found.insert(file.path.clone(), None);
            continue;
        }
        let mut bytes = Vec::new();
        (&mut entry)
            .take(file.size + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid("the config files are damaged"))?;
        total += bytes.len() as u64;
        if bytes.len() as u64 != file.size
            || total > MAX_TOTAL_BYTES
            || hash_bytes(&bytes) != file.sha512
            || inspect_text(&bytes).is_none()
        {
            return Err(invalid(format!(
                "{} does not match what the update lists",
                file.path
            )));
        }
        found.insert(
            file.path.clone(),
            Some(BundleFile {
                path: file.path.clone(),
                bytes,
            }),
        );
    }
    Ok(found.into_values().flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> BundleFile {
        BundleFile {
            path: path.to_owned(),
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn reference_of(
        archive: &[u8],
        entries: &[(&str, &[u8])],
    ) -> ConfigBundleRef {
        ConfigBundleRef {
            format: BUNDLE_FORMAT,
            sha512: hash_bytes(archive),
            zip_size: archive.len() as u64,
            file_count: entries.len() as u64,
            total_size: entries.iter().map(|(_, b)| b.len() as u64).sum(),
            files: entries
                .iter()
                .map(|(path, bytes)| ConfigFileRef {
                    path: (*path).to_owned(),
                    size: bytes.len() as u64,
                    sha512: hash_bytes(bytes),
                })
                .collect(),
        }
    }

    #[test]
    fn only_plain_relative_text_paths_are_config_paths() {
        for good in [
            "jei/jei-client.toml",
            "sodium-options.json",
            "xaero/minimap.txt",
            "a.b/c.cfg",
        ] {
            assert!(is_config_path(good), "{good}");
        }
        for bad in [
            "",
            "/etc/passwd.txt",
            "../x.toml",
            "a/../x.toml",
            "a/./x.toml",
            "C:/x.toml",
            "C:x.toml",
            "a\\b.toml",
            "a//b.toml",
            "x.jar",
            "x.sh",
            "x",
            ".toml",
            "a/b.toml.",
            "a/b .toml ",
            "con.toml",
            "nul.txt",
            "a/b:stream.toml",
            "a/b\u{0}.toml",
            "a/b\n.toml",
            "a/b?.toml",
        ] {
            assert!(!is_config_path(bad), "{bad:?}");
        }
        assert!(!is_config_path(&format!("{}.toml", "a".repeat(300))));
    }

    #[test]
    fn binary_content_is_told_by_inspection_not_by_name() {
        assert!(inspect_text(b"key = 1\r\n\tother = \"\xc3\xa9\"\n").is_some());
        assert!(inspect_text("\u{feff}a=b".as_bytes()).is_some());
        assert!(inspect_text(b"").is_some());
        assert!(inspect_text(b"PK\x03\x04\x00\x00").is_none());
        assert!(inspect_text(b"a\x00b").is_none());
        assert!(inspect_text(b"\xff\xfe\x00\x01").is_none());
        assert!(inspect_text(b"\x1b[31mred").is_none());
    }

    #[test]
    fn a_bundle_round_trips_and_is_deterministic() {
        let files = vec![
            file("jei/jei-client.toml", "a = 1\n"),
            file("sodium-options.json", "{}\n"),
        ];
        let first = build(files.clone()).unwrap();
        let second = build(files.into_iter().rev().collect()).unwrap();
        assert_eq!(first.reference, second.reference);
        assert_eq!(first.reference.files[0].path, "jei/jei-client.toml");
        assert_eq!(first.reference.file_count, 2);
        assert_eq!(first.reference.total_size, 9);
        assert!(first.reference.validate().is_ok());

        assert_eq!(first.reference.zip_size, first.archive.len() as u64);
        assert_eq!(first.reference.sha512, hash_bytes(&first.archive));
        let read = read(&first.archive, &first.reference, None).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].bytes, b"a = 1\n");
    }

    #[test]
    fn a_large_bundle_is_one_zip_under_the_cap() {
        let mut state = 7u64;
        let noise: String = (0..1_900_000)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                char::from(b'a' + ((state >> 33) % 26) as u8)
            })
            .collect();
        let files: Vec<BundleFile> = (0..2)
            .map(|index| file(&format!("big{index}.txt"), &noise))
            .collect();
        let built = build(files).unwrap();
        assert!(built.archive.len() <= MAX_ZIP_BYTES);
        assert_eq!(
            read(&built.archive, &built.reference, None).unwrap().len(),
            2
        );
    }

    #[test]
    fn building_refuses_binary_unsafe_large_and_duplicate_files() {
        assert!(build(Vec::new()).is_err());
        assert!(build(vec![file("../a.toml", "a")]).is_err());
        assert!(build(vec![file("a.jar", "a")]).is_err());
        assert!(
            build(vec![BundleFile {
                path: "a.toml".to_owned(),
                bytes: vec![0, 1, 2],
            }])
            .is_err()
        );
        assert!(build(vec![file("a.toml", "x"), file("a.toml", "y")]).is_err());
        let big = "a".repeat(MAX_FILE_BYTES as usize + 1);
        assert!(build(vec![file("a.toml", &big)]).is_err());
        let many: Vec<BundleFile> = (0..=MAX_FILES)
            .map(|index| file(&format!("f{index}.toml"), "a"))
            .collect();
        assert!(build(many).is_err());
    }

    #[test]
    fn reading_checks_the_archive_against_the_listing() {
        let entries: [(&str, &[u8]); 2] =
            [("a.toml", b"a = 1\n"), ("b/c.json", b"{}")];
        let archive = zip_of(&entries);
        let reference = reference_of(&archive, &entries);
        assert!(reference.validate().is_ok());
        assert_eq!(read(&archive, &reference, None).unwrap().len(), 2);

        let wanted = BTreeSet::from(["b/c.json".to_owned()]);
        let some = read(&archive, &reference, Some(&wanted)).unwrap();
        assert_eq!(some.len(), 1);
        assert_eq!(some[0].path, "b/c.json");

        let mut other = reference.clone();
        other.sha512 = "0".repeat(128);
        assert!(read(&archive, &other, None).is_err());

        let mut lying = reference;
        lying.files[0].sha512 = hash_bytes(b"other");
        assert!(read(&archive, &lying, None).is_err());
    }

    #[test]
    fn an_archive_with_other_entries_than_listed_is_refused() {
        let listed: [(&str, &[u8]); 1] = [("a.toml", b"a")];
        let archive = zip_of(&[("a.toml", b"a"), ("b.toml", b"b")]);
        let reference = reference_of(&archive, &listed);
        assert!(read(&archive, &reference, None).is_err());

        let traversal: [(&str, &[u8]); 1] = [("../evil.toml", b"a")];
        let archive = zip_of(&traversal);
        let mut reference = reference_of(&archive, &listed);
        reference.sha512 = hash_bytes(&archive);
        reference.zip_size = archive.len() as u64;
        assert!(read(&archive, &reference, None).is_err());

        let renamed: [(&str, &[u8]); 1] = [("other.toml", b"a")];
        let archive = zip_of(&renamed);
        let reference = reference_of(&archive, &listed);
        assert!(read(&archive, &reference, None).is_err());
    }

    #[test]
    fn an_entry_that_expands_past_its_listed_size_is_refused() {
        let bomb = vec![b'a'; 4 * 1024 * 1024];
        let archive = zip_of(&[("a.toml", &bomb)]);
        let listed: [(&str, &[u8]); 1] = [("a.toml", b"a")];
        let reference = reference_of(&archive, &listed);
        assert!(archive.len() < 100_000);
        assert!(read(&archive, &reference, None).is_err());
    }

    #[test]
    fn the_descriptor_side_caps_are_enforced() {
        let entries: [(&str, &[u8]); 1] = [("a.toml", b"a")];
        let archive = zip_of(&entries);
        let good = reference_of(&archive, &entries);
        assert!(good.validate().is_ok());

        let mut bad = good.clone();
        bad.format = 2;
        assert!(bad.validate().is_err());

        let mut bad = good.clone();
        bad.files[0].path = "../a.toml".to_owned();
        assert!(bad.validate().is_err());

        let mut bad = good.clone();
        bad.files.push(bad.files[0].clone());
        bad.file_count = 2;
        bad.total_size = 2;
        assert!(bad.validate().is_err());

        let mut bad = good.clone();
        bad.files[0].size = MAX_FILE_BYTES + 1;
        bad.total_size = MAX_FILE_BYTES + 1;
        assert!(bad.validate().is_err());

        let mut bad = good.clone();
        bad.total_size += 1;
        assert!(bad.validate().is_err());

        let mut bad = good.clone();
        bad.zip_size = MAX_ZIP_BYTES as u64 + 1;
        assert!(bad.validate().is_err());

        let mut bad = good;
        bad.zip_size = 0;
        assert!(bad.validate().is_err());
    }
}
