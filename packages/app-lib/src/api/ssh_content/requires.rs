//! What a file of a server needs to work, as its site says: the projects of
//! its required dependencies.
use crate::curseforge;
use crate::state::{CachedEntry, DependencyType, State, Version};
use std::collections::HashMap;

pub(super) fn curseforge_requires(
    file: &curseforge::model::File,
) -> Vec<String> {
    file.dependencies
        .iter()
        .filter(|dependency| {
            dependency.relation_type == curseforge::model::RELATION_REQUIRED
        })
        .map(|dependency| curseforge::prefixed_id(dependency.mod_id))
        .collect()
}

pub(super) fn modrinth_requires(version: &Version) -> Vec<String> {
    version
        .dependencies
        .iter()
        .filter(|dependency| {
            matches!(dependency.dependency_type, DependencyType::Required)
        })
        .filter_map(|dependency| dependency.project_id.clone())
        .collect()
}

/// The projects the Modrinth versions of the pack need, by version. A
/// version that cannot be looked up is left out, so what it brings in is
/// not labelled instead of labelled wrongly.
pub(super) async fn modrinth_requirements(
    state: &State,
    version_ids: &[&str],
) -> HashMap<String, Vec<String>> {
    if version_ids.is_empty() {
        return HashMap::new();
    }
    match CachedEntry::get_version_many(
        version_ids,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await
    {
        Ok(versions) => versions
            .into_iter()
            .map(|version| {
                let needed = modrinth_requires(&version);
                (version.id, needed)
            })
            .collect(),
        Err(error) => {
            tracing::warn!("could not read what the content needs: {error}");
            HashMap::new()
        }
    }
}
