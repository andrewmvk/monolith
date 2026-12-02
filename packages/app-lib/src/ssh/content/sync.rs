//! Reconciles the local database with the manifest on the server.
//!
//! The database is the source of truth. The manifest is a mirror that lets
//! other computers see the same flags, so it is adopted only when it is
//! newer than what this computer last synced and this computer has nothing
//! of its own to push; in every other case it is rewritten.
use super::manifest::RemoteManifest;

/// The revisions this computer knows about for one server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalRevisions {
    /// The revision of the latest change made here.
    pub revision: u64,
    /// The revision of the manifest this computer last read or wrote.
    pub synced: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAction {
    Nothing,
    /// Take the flags from the manifest, which another computer changed.
    Adopt,
    /// Write the manifest from the database, as this revision.
    Rewrite {
        revision: u64,
    },
    /// The server has no manifest, so the numbering starts again: the
    /// manifest is written as revision 1 with a new generation.
    Restart,
}

/// Decides what to do with the manifest when the content tab opens or
/// before a change is made. `has_entries` says whether there is anything to
/// record at all, so that a server without content is left untouched.
pub fn plan_sync(
    local: LocalRevisions,
    remote: &RemoteManifest,
    has_entries: bool,
) -> SyncAction {
    let next = |remote_revision: u64| SyncAction::Rewrite {
        revision: local.revision.max(local.synced).max(remote_revision) + 1,
    };
    match remote {
        RemoteManifest::Unsupported => SyncAction::Nothing,
        RemoteManifest::Missing | RemoteManifest::Corrupt => {
            if has_entries || local.revision > local.synced {
                SyncAction::Restart
            } else {
                SyncAction::Nothing
            }
        }
        RemoteManifest::Present(manifest) => {
            let remote_revision = manifest.revision;
            if local.revision > local.synced || remote_revision < local.synced {
                next(remote_revision)
            } else if remote_revision > local.synced {
                SyncAction::Adopt
            } else {
                SyncAction::Nothing
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::manifest::{MANIFEST_FORMAT, Manifest};
    use super::*;
    use chrono::DateTime;

    fn present(revision: u64) -> RemoteManifest {
        RemoteManifest::Present(Manifest {
            format: MANIFEST_FORMAT,
            revision,
            generation: None,
            updated_at: DateTime::from_timestamp(0, 0).unwrap(),
            loader: None,
            loader_version: None,
            game_version: None,
            modpack: None,
            entries: Vec::new(),
        })
    }

    fn local(revision: u64, synced: u64) -> LocalRevisions {
        LocalRevisions { revision, synced }
    }

    #[test]
    fn an_unchanged_manifest_needs_nothing() {
        assert_eq!(
            plan_sync(local(4, 4), &present(4), true),
            SyncAction::Nothing
        );
    }

    #[test]
    fn a_newer_manifest_is_adopted_when_nothing_is_pending_here() {
        assert_eq!(
            plan_sync(local(4, 4), &present(7), true),
            SyncAction::Adopt
        );
        assert_eq!(
            plan_sync(local(0, 0), &present(1), false),
            SyncAction::Adopt
        );
    }

    #[test]
    fn local_changes_win_over_a_newer_manifest() {
        assert_eq!(
            plan_sync(local(5, 4), &present(7), true),
            SyncAction::Rewrite { revision: 8 }
        );
    }

    #[test]
    fn pending_local_changes_are_pushed() {
        assert_eq!(
            plan_sync(local(5, 4), &present(4), true),
            SyncAction::Rewrite { revision: 6 }
        );
    }

    #[test]
    fn an_older_manifest_is_replaced() {
        assert_eq!(
            plan_sync(local(6, 6), &present(2), true),
            SyncAction::Rewrite { revision: 7 }
        );
    }

    #[test]
    fn a_missing_or_corrupt_manifest_restarts_the_numbering() {
        assert_eq!(
            plan_sync(local(0, 0), &RemoteManifest::Missing, true),
            SyncAction::Restart
        );
        assert_eq!(
            plan_sync(local(3, 3), &RemoteManifest::Corrupt, true),
            SyncAction::Restart
        );
    }

    #[test]
    fn a_server_without_content_is_not_written_to() {
        assert_eq!(
            plan_sync(local(0, 0), &RemoteManifest::Missing, false),
            SyncAction::Nothing
        );
        assert_eq!(
            plan_sync(local(0, 0), &RemoteManifest::Corrupt, false),
            SyncAction::Nothing
        );
    }

    #[test]
    fn a_manifest_from_a_newer_monolith_is_never_touched() {
        assert_eq!(
            plan_sync(local(3, 1), &RemoteManifest::Unsupported, true),
            SyncAction::Nothing
        );
    }
}
