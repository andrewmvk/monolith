use crate::ErrorKind;
use crate::ssh::sftp::{
    EntryKind, ProgressCallback, RemoteEntry, SftpClient, is_protected_path,
};
use std::future::Future;
use tokio_util::sync::CancellationToken;

pub const MONOLITH_FOLDER: &str = ".monolith";

const KEPT_NAMES: [&str; 11] = [
    MONOLITH_FOLDER,
    "server.properties",
    "eula.txt",
    "ops.json",
    "ops.txt",
    "whitelist.json",
    "white-list.txt",
    "banned-players.json",
    "banned-players.txt",
    "banned-ips.json",
    "banned-ips.txt",
];

const NOT_BACKED_UP: [&str; 3] = ["logs", "crash-reports", "cache"];

/// Whether a fresh install leaves a top-level item of the server alone: the
/// state Monolith keeps, the settings, the EULA, the lists of operators,
/// whitelist and bans, and what backups and shares already treat as the
/// host's own.
pub fn is_kept(name: &str) -> bool {
    KEPT_NAMES.contains(&name) || is_protected_path(name)
}

/// The top-level items a fresh install removes. Links are never touched.
pub fn deletion_targets(entries: &[RemoteEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| entry.kind != EntryKind::Symlink)
        .filter(|entry| !is_kept(&entry.name))
        .map(|entry| entry.name.clone())
        .collect()
}

/// Whether the removal needs a safety backup: logs, crash reports and caches
/// are not part of one.
pub fn needs_backup(targets: &[String]) -> bool {
    targets
        .iter()
        .any(|target| !NOT_BACKED_UP.contains(&target.as_str()))
}

pub fn refuse_when_running(running: bool) -> crate::Result<()> {
    if running {
        Err(ErrorKind::SshServerRunning.into())
    } else {
        Ok(())
    }
}

/// Removes everything a fresh install replaces. `backup` runs first, with
/// the names that are about to go; when it fails, nothing is deleted.
/// Returns how many items were removed.
pub async fn wipe<B, Fut>(
    client: &SftpClient,
    backup: B,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<usize>
where
    B: FnOnce(Vec<String>) -> Fut,
    Fut: Future<Output = crate::Result<()>>,
{
    let targets = deletion_targets(&client.list("/").await?);
    if targets.is_empty() {
        return Ok(0);
    }
    if needs_backup(&targets) {
        backup(targets.clone()).await?;
    }
    for target in &targets {
        client
            .delete(target, true, progress.clone(), cancel)
            .await?;
    }
    Ok(targets.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: EntryKind) -> RemoteEntry {
        RemoteEntry {
            name: name.to_owned(),
            path: format!("/{name}"),
            kind,
            size: None,
            modified: 0,
            created: 0,
            permissions: None,
            target: None,
        }
    }

    #[test]
    fn settings_lists_and_monolith_state_are_kept() {
        for name in [
            ".monolith",
            "server.properties",
            "eula.txt",
            "ops.json",
            "ops.txt",
            "whitelist.json",
            "white-list.txt",
            "banned-players.json",
            "banned-players.txt",
            "banned-ips.json",
            "banned-ips.txt",
            ".ssh",
            ".monolith-tmp-abc",
            "a.jar.monolith-part",
        ] {
            assert!(is_kept(name), "{name}");
        }
        for name in [
            "world",
            "logs",
            "mods",
            "config",
            "server.jar",
            "start.sh",
            "usercache.json",
            "Server.properties",
        ] {
            assert!(!is_kept(name), "{name}");
        }
    }

    #[test]
    fn the_world_and_everything_old_is_removed() {
        let level =
            crate::ssh::content::model::safe_level_name(Some("my world"));
        let entries = [
            entry(".monolith", EntryKind::Directory),
            entry("server.properties", EntryKind::File),
            entry("eula.txt", EntryKind::File),
            entry("ops.json", EntryKind::File),
            entry(&level, EntryKind::Directory),
            entry(&format!("{level}_nether"), EntryKind::Directory),
            entry("logs", EntryKind::Directory),
            entry("crash-reports", EntryKind::Directory),
            entry("mods", EntryKind::Directory),
            entry("config", EntryKind::Directory),
            entry("fabric-server-launch.jar", EntryKind::File),
            entry("start.sh", EntryKind::File),
        ];
        let targets = deletion_targets(&entries);
        assert!(targets.contains(&level));
        assert!(targets.contains(&format!("{level}_nether")));
        for gone in [
            "logs",
            "crash-reports",
            "mods",
            "config",
            "fabric-server-launch.jar",
            "start.sh",
        ] {
            assert!(targets.iter().any(|target| target == gone), "{gone}");
        }
        for kept in [".monolith", "server.properties", "eula.txt", "ops.json"] {
            assert!(!targets.iter().any(|target| target == kept), "{kept}");
        }
    }

    #[test]
    fn links_are_never_touched() {
        let entries = [
            entry("worlds", EntryKind::Symlink),
            entry("world", EntryKind::Directory),
        ];
        assert_eq!(deletion_targets(&entries), ["world"]);
    }

    #[test]
    fn only_logs_and_caches_need_no_backup() {
        let list = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        assert!(!needs_backup(&list(&["logs", "crash-reports", "cache"])));
        assert!(!needs_backup(&[]));
        assert!(needs_backup(&list(&["logs", "world"])));
    }

    #[test]
    fn a_running_server_blocks_the_install() {
        assert!(refuse_when_running(false).is_ok());
        let error = refuse_when_running(true).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<ErrorKind>(),
            Some(ErrorKind::SshServerRunning)
        ));
    }
}
