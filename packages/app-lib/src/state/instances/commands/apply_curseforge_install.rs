//! Putting CurseForge content into an instance. It goes through the same
//! resolver and the same install path as other content, as a local file: the
//! instance content model knows Modrinth projects only, so these files show
//! what they say about themselves.
use super::apply_content_install::{
    InstanceInstallProjectRequest, release_channel_to_resolver,
    resolve_content_scope, resolver_error, target_preferences,
};
use super::content_mutation::{InstallContent, install_stored_file};
use super::list_content::get_installed_project_ids_for_instance;
use crate::ErrorKind;
use crate::curseforge::client::{self, CurseForgeClient};
use crate::curseforge::convert::project_kind;
use crate::curseforge::provider::CurseForgeProvider;
use crate::curseforge::{ProjectKind, download, prefixed_id, require_id};
use crate::state::instances::ContentSourceKind;
use crate::state::instances::adapters::sqlite::content_rows;
use crate::state::{ProjectType, State};
use modrinth_content_management::{
    Error as ResolveError, ResolutionPreferences, ResolveContentPlan,
    ResolveContentRequest, ResolvedContent,
};
use std::sync::Arc;

fn project_type(kind: ProjectKind) -> Option<ProjectType> {
    match kind {
        ProjectKind::Mod => Some(ProjectType::Mod),
        ProjectKind::DataPack => Some(ProjectType::DataPack),
        ProjectKind::ResourcePack => Some(ProjectType::ResourcePack),
        ProjectKind::Shader => Some(ProjectType::ShaderPack),
        ProjectKind::Modpack | ProjectKind::Plugin => None,
    }
}

pub(crate) async fn resolve_curseforge_plan(
    instance_id: &str,
    request: InstanceInstallProjectRequest,
    state: &State,
) -> crate::Result<ResolveContentPlan> {
    let client = client::shared()?;
    let scope = resolve_content_scope(instance_id, None, &state.pool).await?;
    let content_set =
        content_rows::get_content_set(&scope.content_set_id, &state.pool)
            .await?
            .ok_or_else(|| {
                ErrorKind::InputError(format!(
                    "unknown content set {}",
                    scope.content_set_id
                ))
            })?;
    let content_type = request.content_type;
    let target = target_preferences(
        content_set.game_version,
        content_set.loader,
        content_type,
    );
    let mut game_versions = target.game_versions.clone();
    for version in &request.selected.game_versions {
        if !game_versions.contains(version) {
            game_versions.push(version.clone());
        }
    }
    let existing_project_ids =
        get_installed_project_ids_for_instance(instance_id, None, state)
            .await?;
    let provider = CurseForgeProvider::new(client, game_versions);
    modrinth_content_management::resolve_content(
        provider,
        ResolveContentRequest {
            project_id: request.project_id,
            version_id: request.version_id,
            content_type,
            selected: ResolutionPreferences {
                game_versions: request.selected.game_versions,
                loaders: request.selected.loaders,
            },
            target,
            existing_project_ids,
            update_channel: Some(release_channel_to_resolver(
                scope.instance.update_channel,
            )),
        },
    )
    .await
    .map_err(|error| match error {
        ResolveError::NoCompatibleVersion(project_id) => ErrorKind::InputError(
            format!("{project_id} has no version for this instance"),
        )
        .into(),
        error => resolver_error(error),
    })
}

async fn install_one(
    instance_id: &str,
    client: &Arc<CurseForgeClient>,
    content: &ResolvedContent,
    state: &State,
) -> crate::Result<String> {
    let file_id = require_id(&content.version_id)?;
    let file = client
        .get_files_by_ids(&[file_id])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| {
            ErrorKind::InputError(format!(
                "version {} was not found",
                content.version_id
            ))
        })?;
    let project = client.get_mod(file.mod_id).await?;
    let project_type = project_kind(&project)
        .and_then(project_type)
        .ok_or_else(|| {
            ErrorKind::InputError(format!(
                "{} cannot be installed into an instance as content",
                project.name
            ))
        })?;
    if !path_util::is_safe_file_name(&file.file_name) {
        return Err(ErrorKind::InputError(
            "invalid project filename".to_owned(),
        )
        .into());
    }
    let downloaded = download::download(client, &file, &project, None).await?;
    let stored_file = state
        .content_store
        .import_file(&downloaded.path, state)
        .await?;
    let path = install_stored_file(
        instance_id,
        InstallContent {
            requested_path: &format!(
                "{}/{}",
                project_type.get_folder(),
                file.file_name
            ),
            stored_file: &stored_file,
            project_type,
            source_kind: ContentSourceKind::Local,
            origin: None,
            enabled_override: None,
            previous_path: None,
        },
        state,
    )
    .await?;
    if let Some(installed) = content_rows::get_instance_file_by_relative_path(
        instance_id,
        &path,
        &state.pool,
    )
    .await?
    {
        content_rows::record_curseforge_file(
            &installed.id,
            &prefixed_id(project.id),
            &state.pool,
        )
        .await?;
    }
    Ok(path)
}

/// What was installed from a plan, and what has to be downloaded from the
/// CurseForge site by hand.
pub(crate) struct CurseForgeInstalled {
    pub paths: Vec<String>,
    /// The files that were left out, each with the page to get it from.
    pub manual: Vec<String>,
}

/// Downloads and installs what a plan names. What CurseForge only lets
/// people download from its site is left out and reported with the rest.
pub(crate) async fn install_curseforge_plan(
    instance_id: &str,
    plan: &ResolveContentPlan,
    state: &State,
) -> crate::Result<CurseForgeInstalled> {
    let client = client::shared()?;
    let mut paths = Vec::new();
    let mut manual = Vec::new();
    for content in std::iter::once(&plan.primary).chain(&plan.dependencies) {
        match install_one(instance_id, &client, content, state).await {
            Ok(path) => paths.push(path),
            Err(error) => match error.downcast_ref::<ErrorKind>() {
                Some(ErrorKind::CurseForgeManualDownload { items }) => {
                    manual.push(items.clone());
                }
                _ => return Err(error),
            },
        }
    }
    Ok(CurseForgeInstalled { paths, manual })
}
