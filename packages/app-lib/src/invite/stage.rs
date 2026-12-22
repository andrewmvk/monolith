//! Keeping a copy of an invite that the app owns. What the player reviews
//! is what gets installed: the copy cannot change in between, which the
//! file the player picked could.
use crate::ssh::sftp::local_error;
use crate::util::content_hash::hash_file;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const MAX_NAME_CHARS: usize = 80;
/// Long enough to try a failed install again.
const KEEP_FOR: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedPack {
    pub path: PathBuf,
    pub sha512: String,
}

/// A name that is safe to use for a file, ending in `.mrpack`.
pub fn pack_file_name(hint: &str) -> String {
    let stem = hint.strip_suffix(".mrpack").unwrap_or(hint);
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(MAX_NAME_CHARS)
        .collect();
    let stem = stem.trim().trim_matches('.');
    if stem.is_empty() {
        "invite.mrpack".to_owned()
    } else {
        format!("{stem}.mrpack")
    }
}

/// Copies the file at `source` to a folder named after its hash, so the
/// same invite is kept once.
pub async fn stage_file(
    source: &Path,
    name_hint: &str,
    invites_dir: &Path,
) -> crate::Result<StagedPack> {
    let hashes = hash_file(source).await.map_err(local_error)?;
    let folder = invites_dir.join(&hashes.sha512[..24]);
    let path = folder.join(pack_file_name(name_hint));
    if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
        tokio::fs::create_dir_all(&folder)
            .await
            .map_err(local_error)?;
        let partial = folder.join(".partial");
        tokio::fs::copy(source, &partial)
            .await
            .map_err(local_error)?;
        tokio::fs::rename(&partial, &path)
            .await
            .map_err(local_error)?;
    }
    Ok(StagedPack {
        path,
        sha512: hashes.sha512,
    })
}

/// Whether `path` is a copy that [`stage_file`] made.
pub fn is_staged(path: &Path, invites_dir: &Path) -> bool {
    match (dunce::canonicalize(path), dunce::canonicalize(invites_dir)) {
        (Ok(path), Ok(invites_dir)) => path.starts_with(invites_dir),
        _ => false,
    }
}

/// Removes a copy once it is installed.
pub async fn remove_staged(path: &Path) {
    if let Some(folder) = path.parent()
        && let Err(error) = tokio::fs::remove_dir_all(folder).await
    {
        tracing::warn!("could not remove {}: {error}", folder.display());
    }
}

/// Removes the copies that were made long ago and never installed.
pub async fn remove_old(invites_dir: &Path) {
    let Ok(mut entries) = tokio::fs::read_dir(invites_dir).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let old = entry
            .metadata()
            .await
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| {
                SystemTime::now().duration_since(modified).ok()
            })
            .is_some_and(|age| age > KEEP_FOR);
        if old {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_made_safe() {
        assert_eq!(pack_file_name("My Server.mrpack"), "My Server.mrpack");
        assert_eq!(pack_file_name("a/b\\c:d"), "a_b_c_d.mrpack");
        assert_eq!(pack_file_name("..."), "invite.mrpack");
        assert_eq!(pack_file_name(""), "invite.mrpack");
        assert!(pack_file_name(&"x".repeat(500)).len() <= MAX_NAME_CHARS + 7);
    }

    #[tokio::test]
    async fn the_same_invite_is_kept_once() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("in.mrpack");
        tokio::fs::write(&source, b"bytes").await.unwrap();
        let invites = dir.path().join("invites");

        let first = stage_file(&source, "in.mrpack", &invites).await.unwrap();
        let second = stage_file(&source, "in.mrpack", &invites).await.unwrap();

        assert_eq!(first, second);
        assert_eq!(tokio::fs::read(&first.path).await.unwrap(), b"bytes");
        assert_eq!(std::fs::read_dir(&invites).unwrap().count(), 1);
    }
}
