//! The modpack a server is built on, as far as an invite is concerned: the
//! invite names it and carries only what the owner changed against it, which
//! the history of the modpack knows.
use super::modpack_history::{SshWorkspace, content_items};
use crate::api::pack_history::{
    LinkedPack, OwnerKind, OwnerRef, baseline_is_current, read_server_changes,
};
use crate::api::ssh_files::with_client;
use crate::invite::base::{Modifications, modifications};
use crate::invite::manifest::{InviteModpack, are_removed_paths_valid};
use crate::ssh::content::model::{SOURCE_CURSEFORGE, SOURCE_MODRINTH};
use crate::ssh::content::reconcile::Entry;
use crate::ssh::manager::Retry;
use crate::state::State;
use crate::state::modpack_history::active_history;
use crate::state::ssh_servers::{SshModpackSource, SshServer};
use std::collections::BTreeSet;

/// The modpack of a server and what the owner changed against it.
pub(super) struct BaseExport {
    pub modpack: InviteModpack,
    pub changes: Modifications,
}

impl BaseExport {
    /// The paths of the modpack that players do not get, in the order the
    /// invite lists them.
    pub fn removed(&self) -> Vec<String> {
        self.changes
            .removed
            .iter()
            .filter(|path| are_removed_paths_valid(std::slice::from_ref(path)))
            .cloned()
            .collect()
    }
}

/// What an invite can name of the modpack a server is linked to: a pack
/// from CurseForge or Modrinth that the players' apps can download.
fn named_modpack(server: &SshServer) -> Option<InviteModpack> {
    let link = server.modpack.as_ref()?;
    let source = match link.source {
        SshModpackSource::Curseforge => SOURCE_CURSEFORGE,
        SshModpackSource::Modrinth => SOURCE_MODRINTH,
        SshModpackSource::File => return None,
    };
    let modpack = InviteModpack {
        source: source.to_owned(),
        project_id: link.project_id.clone()?,
        version_id: link.version_id.clone()?,
        name: link.name.clone(),
    };
    modpack.is_valid().then_some(modpack)
}

/// What the owner changed against the modpack the server is linked to, or
/// `None` when it has none that an invite can name or the history has no
/// record of it, in which case the invite carries what it can by itself.
pub(super) async fn resolve(
    state: &State,
    server: &SshServer,
    entries: &[Entry],
) -> crate::Result<Option<BaseExport>> {
    let Some(modpack) = named_modpack(server) else {
        return Ok(None);
    };
    Ok(owner_changes(state, server, entries)
        .await?
        .map(|changes| BaseExport { modpack, changes }))
}

/// The files players share that the owner changed against the modpack of the
/// server, also when it is one that an invite cannot name.
pub(super) async fn changed_files(
    state: &State,
    server: &SshServer,
    entries: &[Entry],
) -> crate::Result<Option<BTreeSet<String>>> {
    Ok(owner_changes(state, server, entries)
        .await?
        .map(|changes| changes.files))
}

async fn owner_changes(
    state: &State,
    server: &SshServer,
    entries: &[Entry],
) -> crate::Result<Option<Modifications>> {
    let Some(link) = server.modpack.as_ref() else {
        return Ok(None);
    };
    let owner = OwnerRef {
        kind: OwnerKind::SshServer,
        id: server.id.clone(),
    };
    let linked = LinkedPack::from(link);
    let Some(history) = active_history(&owner, &state.pool).await? else {
        return Ok(None);
    };
    if history.version.is_none()
        || !linked.is_pack_of(&history.identity)
        || !baseline_is_current(&history, &linked)
    {
        tracing::info!(
            "the history of {} is not the one of its modpack, so the invite does not build on it",
            server.id
        );
        return Ok(None);
    }

    let content = content_items(entries);
    let changes = with_client(&server.id, Retry::Safe, |client| {
        let (history, content) = (&history, &content);
        async move {
            let workspace = SshWorkspace::new(client.clone(), content.clone());
            let (baseline, mine) =
                read_server_changes(history, &workspace, &state.pool).await?;
            let mut changes = modifications(&baseline, &mine);
            let mut gone = BTreeSet::new();
            for path in &changes.files_gone {
                if matches!(client.file_status(path).await, Ok(None)) {
                    gone.insert(path.clone());
                }
            }
            changes.files_gone = gone;
            Ok(changes)
        }
    })
    .await?;
    let mut changes = changes;
    let gone = std::mem::take(&mut changes.files_gone);
    changes.removed.extend(gone);
    Ok(Some(changes))
}
