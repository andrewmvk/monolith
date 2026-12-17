//! Putting CurseForge content on a server: the same resolver and the same
//! folder rules as Modrinth content, with CurseForge as the version source.
use super::install::{no_version_error, run_resolver, target_preferences};
use super::{ContentKind, ResolveContentPlan, ResolveRequest};
use crate::curseforge::ProjectKind;
use crate::curseforge::client::{self, CurseForgeClient};
use crate::curseforge::convert::project_kind;
use crate::curseforge::model::{File, Mod};
use crate::curseforge::provider::CurseForgeProvider;
use crate::curseforge::require_id;
use crate::error::input_error;
use crate::ssh::remote_path::validate_entry_name;
use crate::state::ssh_servers::SshServer;
use std::sync::Arc;

/// A CurseForge file that is going to be put on a server.
pub(super) struct Item {
    pub file: File,
    pub project: Mod,
    pub kind: ContentKind,
}

pub(super) async fn resolve(
    server: &SshServer,
    request: ResolveRequest,
) -> crate::Result<ResolveContentPlan> {
    let client = client::shared()?;
    let target = target_preferences(server, request.content_type)?;
    let mut game_versions = target.game_versions.clone();
    for version in &request.selected.game_versions {
        if !game_versions.contains(version) {
            game_versions.push(version.clone());
        }
    }
    let provider = CurseForgeProvider::new(client.clone(), game_versions);
    run_resolver(provider, request, target, |project_id| async move {
        no_compatible_version(&client, server, &project_id).await
    })
    .await
}

async fn no_compatible_version(
    client: &Arc<CurseForgeClient>,
    server: &SshServer,
    project_id: &str,
) -> crate::Error {
    let project = match require_id(project_id) {
        Ok(mod_id) => client.get_mod(mod_id).await.ok(),
        Err(_) => None,
    };
    let uses_loader = project.as_ref().is_none_or(|project| {
        matches!(
            project_kind(project),
            Some(ProjectKind::Mod | ProjectKind::Plugin)
        )
    });
    let name =
        project.map_or_else(|| project_id.to_owned(), |project| project.name);
    no_version_error(&name, server, uses_loader)
}

/// Looks up what a version id stands for and which folder it belongs in.
pub(super) async fn prepare(version_id: &str) -> crate::Result<Item> {
    let client = client::shared()?;
    let file_id = require_id(version_id)?;
    let file = client
        .get_files_by_ids(&[file_id])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| {
            input_error(format!("version {version_id} was not found"))
        })?;
    let project = client.get_mod(file.mod_id).await?;
    let kind = project_kind(&project)
        .and_then(ContentKind::from_project_kind)
        .ok_or_else(|| {
            input_error(format!(
                "{} cannot be installed on a server as content",
                project.name
            ))
        })?;
    validate_entry_name(&file.file_name)?;
    Ok(Item {
        file,
        project,
        kind,
    })
}
