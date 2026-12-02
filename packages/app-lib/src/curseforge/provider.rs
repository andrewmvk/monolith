//! CurseForge as the version source of the shared dependency resolver, which
//! is the one Modrinth installs go through.
use super::client::CurseForgeClient;
use super::convert::{project_kind, resolver_version};
use super::{ProjectKind, parse_id};
use crate::ErrorKind;
use async_trait::async_trait;
use modrinth_content_management::{ContentMetadataProvider, Error, Version};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) struct CurseForgeProvider {
    client: Arc<CurseForgeClient>,
    /// The Minecraft versions to ask CurseForge for files of. Without any, a
    /// project's most recent files are read, whatever their version.
    game_versions: Vec<String>,
    kinds: HashMap<u32, Option<ProjectKind>>,
}

fn provider_error(error: &crate::Error) -> Error {
    Error::Provider(error.to_string())
}

fn is_not_found(error: &crate::Error) -> bool {
    matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::CurseForgeNotFound(_))
    )
}

impl CurseForgeProvider {
    pub(crate) fn new(
        client: Arc<CurseForgeClient>,
        game_versions: Vec<String>,
    ) -> Self {
        Self {
            client,
            game_versions,
            kinds: HashMap::new(),
        }
    }

    async fn kind_of(
        &mut self,
        mod_id: u32,
    ) -> Result<Option<ProjectKind>, Error> {
        if let Some(kind) = self.kinds.get(&mod_id) {
            return Ok(*kind);
        }
        let project = self
            .client
            .get_mod(mod_id)
            .await
            .map_err(|error| provider_error(&error))?;
        let kind = project_kind(&project);
        self.kinds.insert(mod_id, kind);
        Ok(kind)
    }
}

#[async_trait]
impl ContentMetadataProvider for CurseForgeProvider {
    async fn get_version(
        &mut self,
        version_id: &str,
    ) -> Result<Option<Version>, Error> {
        let Some(file_id) = parse_id(version_id) else {
            return Ok(None);
        };
        let files = match self.client.get_files_by_ids(&[file_id]).await {
            Ok(files) => files,
            Err(error) if is_not_found(&error) => return Ok(None),
            Err(error) => return Err(provider_error(&error)),
        };
        let Some(file) = files.into_iter().next() else {
            return Ok(None);
        };
        let kind = self.kind_of(file.mod_id).await?;
        Ok(Some(resolver_version(&file, kind)))
    }

    async fn get_project_versions(
        &mut self,
        project_id: &str,
    ) -> Result<Vec<Version>, Error> {
        let Some(mod_id) = parse_id(project_id) else {
            return Ok(Vec::new());
        };
        let kind = self.kind_of(mod_id).await?;
        let queries: Vec<Option<String>> = if self.game_versions.is_empty() {
            vec![None]
        } else {
            self.game_versions.iter().cloned().map(Some).collect()
        };
        let mut seen = HashSet::new();
        let mut versions = Vec::new();
        for game_version in queries {
            let files = self
                .client
                .get_files(mod_id, game_version.as_deref())
                .await
                .map_err(|error| provider_error(&error))?;
            for file in files.iter().filter(|file| file.is_usable()) {
                if seen.insert(file.id) {
                    versions.push(resolver_version(file, kind));
                }
            }
        }
        Ok(versions)
    }
}
