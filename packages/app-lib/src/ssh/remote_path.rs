//! Remote POSIX paths as the UI supplies them.
//!
//! The UI only ever sees paths relative to the server's remote root, written
//! with `/` separators. These helpers turn them into absolute remote paths and
//! refuse anything that would leave the root. They never touch the local
//! filesystem and never use `PathBuf`.
use crate::ErrorKind;
use crate::ssh::validation::{MAX_REMOTE_PATH_LEN, join_remote_path};

/// The longest file name most servers accept.
const MAX_ENTRY_NAME_BYTES: usize = 255;

pub(crate) fn invalid(reason: &'static str) -> crate::Error {
    ErrorKind::SshInvalidPath(reason).into()
}

/// Checks a single file or folder name: no separators, no NUL bytes, not `.`
/// or `..`.
pub fn validate_entry_name(name: &str) -> crate::Result<&str> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(invalid("a name must not be empty, '.' or '..'"));
    }
    if name.contains(['/', '\0']) {
        return Err(invalid("a name must not contain '/' or null bytes"));
    }
    if name.len() > MAX_ENTRY_NAME_BYTES {
        return Err(invalid("a name is too long"));
    }
    Ok(name)
}

/// Splits a UI path into its segments, dropping empty and `.` segments and
/// rejecting `..`, null bytes and over-long paths.
pub fn segments(relative: &str) -> crate::Result<Vec<&str>> {
    if relative.len() > MAX_REMOTE_PATH_LEN {
        return Err(invalid("the path is too long"));
    }
    if relative.contains('\0') {
        return Err(invalid("the path must not contain null bytes"));
    }

    let mut parts = Vec::new();
    for segment in relative.split('/') {
        match segment {
            "" | "." => {}
            ".." => return Err(invalid("the path must not contain '..'")),
            segment => {
                if segment.len() > MAX_ENTRY_NAME_BYTES {
                    return Err(invalid("a name is too long"));
                }
                parts.push(segment);
            }
        }
    }
    Ok(parts)
}

/// Normalizes a UI path to `/a/b` form, with `/` for the root itself.
pub fn normalize_relative(relative: &str) -> crate::Result<String> {
    Ok(format!("/{}", segments(relative)?.join("/")))
}

/// Joins a UI path onto the absolute remote root.
pub fn resolve(root: &str, relative: &str) -> crate::Result<String> {
    let parts = segments(relative)?;
    Ok(parts
        .into_iter()
        .fold(root.to_owned(), |path, part| join_remote_path(&path, part)))
}

/// Joins a folder and a name, both in UI form.
pub fn join_relative(directory: &str, name: &str) -> crate::Result<String> {
    let name = validate_entry_name(name)?;
    let directory = normalize_relative(directory)?;
    Ok(join_remote_path(&directory, name))
}

/// Joins a path relative to the server's folder and a file name. The server's
/// folder itself is the empty path.
pub(crate) fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Splits an absolute or normalized path into its parent and last segment.
/// The root has no parent.
pub fn split_parent(path: &str) -> Option<(&str, &str)> {
    let trimmed = path.trim_end_matches('/');
    let index = trimmed.rfind('/')?;
    let name = &trimmed[index + 1..];
    if name.is_empty() {
        return None;
    }
    let parent = if index == 0 { "/" } else { &trimmed[..index] };
    Some((parent, name))
}

/// Whether `path` is `root` or lies below it. Both must be absolute and
/// normalized, as returned by the server's `realpath`.
pub fn is_within(root: &str, path: &str) -> bool {
    if root == "/" {
        return path.starts_with('/');
    }
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_relative_paths() {
        assert_eq!(normalize_relative("").unwrap(), "/");
        assert_eq!(normalize_relative("/").unwrap(), "/");
        assert_eq!(normalize_relative("mods").unwrap(), "/mods");
        assert_eq!(normalize_relative("/mods//a.jar/").unwrap(), "/mods/a.jar");
        assert_eq!(normalize_relative("./mods/./x").unwrap(), "/mods/x");
    }

    #[test]
    fn rejects_traversal_and_null_bytes() {
        for path in ["..", "/..", "a/../b", "a/..", "../etc", "a\0b"] {
            assert!(
                normalize_relative(path).is_err(),
                "{path:?} should be rejected"
            );
        }
        assert!(normalize_relative(&"a/".repeat(3000)).is_err());
        assert!(normalize_relative(&"a".repeat(300)).is_err());
    }

    #[test]
    fn resolves_below_the_root() {
        assert_eq!(resolve("/srv/mc", "/").unwrap(), "/srv/mc");
        assert_eq!(
            resolve("/srv/mc", "mods/a.jar").unwrap(),
            "/srv/mc/mods/a.jar"
        );
        assert_eq!(resolve("/", "mods").unwrap(), "/mods");
        assert!(resolve("/srv/mc", "../other").is_err());
    }

    #[test]
    fn validates_entry_names() {
        assert_eq!(
            validate_entry_name("server.properties").unwrap(),
            "server.properties"
        );
        assert_eq!(validate_entry_name("a b").unwrap(), "a b");
        assert_eq!(validate_entry_name("back\\slash").unwrap(), "back\\slash");
        for name in ["", ".", "..", "a/b", "a\0b", &"a".repeat(256)] {
            assert!(validate_entry_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn joins_and_splits() {
        assert_eq!(join_relative("/", "a").unwrap(), "/a");
        assert_eq!(join_relative("mods/", "a.jar").unwrap(), "/mods/a.jar");
        assert!(join_relative("mods", "a/b").is_err());

        assert_eq!(split_parent("/a/b"), Some(("/a", "b")));
        assert_eq!(split_parent("/a"), Some(("/", "a")));
        assert_eq!(split_parent("/"), None);
    }

    #[test]
    fn detects_containment() {
        assert!(is_within("/srv/mc", "/srv/mc"));
        assert!(is_within("/srv/mc", "/srv/mc/a"));
        assert!(!is_within("/srv/mc", "/srv/mcx"));
        assert!(!is_within("/srv/mc", "/srv"));
        assert!(is_within("/", "/anything"));
    }
}
