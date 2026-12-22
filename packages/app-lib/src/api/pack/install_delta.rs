//! Brings an instance to another version of its pack by changing only the
//! files that differ.
use super::install_from::{
    CreatePackDescription, CreatePackFile, PackFile, PackFileHash,
    set_instance_information,
};
use super::install_mrpack::MrpackZipReader;
use crate::api::instance::synced_servers::{
    MODPACK_SERVER_PATHS, capture_modpack_server_override,
};
use crate::api::instance::{
    GameOptionsPackSource, capture_game_options_pack_base,
};
use crate::data::ProjectType;
use crate::install::{
    InstallPhaseDetails, InstallPhaseId, InstallProgress,
    InstallProgressReporter,
};
use crate::invite::compose::active;
use crate::invite::delta::PackDelta;
use crate::ssh::content::pack_io::read_index;
use crate::state::content_store::{
    StoredFileHandle, hash_file, is_managed_content_path,
};
use crate::state::instances::ContentSourceKind;
use crate::state::instances::commands::{
    ContentOrigin, InstallContent, install_stored_file, list_project_files,
    remove_project,
};
use crate::state::{CachedEntry, EditInstance, InstanceLink, State};
use crate::util::fetch::{
    DownloadMeta, DownloadReason, DownloadedFile, fetch_content_file,
};
use crate::util::io;
use futures::StreamExt;
use std::collections::HashMap;
use std::path::Path;

const DOWNLOAD_CONCURRENCY: usize = 4;
const OVERRIDE_ROOTS: [&str; 2] = ["overrides/", "client-overrides/"];
/// The files a pack sets default options with, the one that counts first.
const OPTIONS_SOURCES: [(&str, GameOptionsPackSource); 8] = [
    (
        "client-overrides/options.txt",
        GameOptionsPackSource::ClientOverrides,
    ),
    ("overrides/options.txt", GameOptionsPackSource::Overrides),
    (
        "client-overrides/config/yosbr/options.txt",
        GameOptionsPackSource::ClientOverridesYosbr,
    ),
    (
        "overrides/config/yosbr/options.txt",
        GameOptionsPackSource::OverridesYosbr,
    ),
    (
        "client-overrides/config/defaultoptions/options.txt",
        GameOptionsPackSource::ClientOverridesDefaultOptions,
    ),
    (
        "client-overrides/config/defaultoptions/keybindings.txt",
        GameOptionsPackSource::ClientOverridesDefaultOptions,
    ),
    (
        "overrides/config/defaultoptions/options.txt",
        GameOptionsPackSource::OverridesDefaultOptions,
    ),
    (
        "overrides/config/defaultoptions/keybindings.txt",
        GameOptionsPackSource::OverridesDefaultOptions,
    ),
];

struct Target<'a> {
    instance_id: &'a str,
    /// The folder of the instance among the instances.
    folder: String,
    state: &'a State,
}

impl Target<'_> {
    /// Takes away what the change replaces or drops. A file that is not
    /// content and was edited since it was installed is left alone.
    async fn remove_old(&self, delta: &PackDelta) -> crate::Result<()> {
        let installed =
            list_project_files(self.instance_id, self.state).await?;
        for (path, sha512) in &delta.remove {
            if is_managed_content_path(path) {
                for file in installed
                    .iter()
                    .filter(|file| active(&file.relative_path) == active(path))
                {
                    remove_project(
                        self.instance_id,
                        &file.relative_path,
                        self.state,
                    )
                    .await?;
                }
                continue;
            }
            if delta.put.contains(path) {
                continue;
            }
            let local = self
                .state
                .content_store
                .instance_path(&self.folder, path)
                .await?;
            let untouched = hash_file(&local)
                .await
                .is_ok_and(|hashes| hashes.sha512.eq_ignore_ascii_case(sha512));
            if untouched {
                io::remove_file(&local).await?;
            }
        }
        Ok(())
    }

    async fn put_listed(
        &self,
        file: &PackFile,
        downloaded: DownloadedFile,
        origin: Option<ContentOrigin<'_>>,
    ) -> crate::Result<()> {
        let path = file.path.as_str();
        if !is_managed_content_path(path) {
            let destination = self
                .state
                .content_store
                .instance_path(&self.folder, path)
                .await?;
            downloaded
                .copy_to(&destination, &self.state.io_semaphore)
                .await?;
            return Ok(());
        }
        let stored = downloaded.store_file(&self.state.content_store).await?;
        self.put_content(path, &stored, origin).await
    }

    async fn put_content(
        &self,
        path: &str,
        stored_file: &StoredFileHandle,
        origin: Option<ContentOrigin<'_>>,
    ) -> crate::Result<()> {
        let project_type = ProjectType::get_from_parent_folder(path)
            .ok_or_else(|| {
                crate::error::input_error("unsupported content path")
            })?;
        install_stored_file(
            self.instance_id,
            InstallContent {
                requested_path: path,
                stored_file,
                project_type,
                source_kind: ContentSourceKind::ImportedModpack,
                origin,
                enabled_override: None,
                previous_path: None,
            },
            self.state,
        )
        .await?;
        Ok(())
    }

    async fn put_carried(
        &self,
        reader: &mut MrpackZipReader,
        position: usize,
        path: &str,
    ) -> crate::Result<()> {
        let store = &self.state.content_store;
        let io = &self.state.io_semaphore;
        if is_managed_content_path(path) {
            let (file, temporary) = store.temporary().await?;
            drop(file);
            reader.extract_entry(position, &temporary, io, None).await?;
            let stored = store.store_file(&temporary).await?;
            return self.put_content(path, &stored, None).await;
        }
        let destination = store.instance_path(&self.folder, path).await?;
        reader
            .extract_entry(position, &destination, io, None)
            .await?;
        Ok(())
    }
}

/// Applies `delta` with the files that the pack at `pack` lists or carries.
pub(crate) async fn apply_pack_delta(
    instance_id: &str,
    pack: &Path,
    delta: &PackDelta,
    reporter: InstallProgressReporter,
    state: &State,
) -> crate::Result<CreatePackFile> {
    let file = CreatePackFile::Path(pack.to_path_buf());
    let mut reader = MrpackZipReader::new(&file).await?;
    let index = read_index(&mut reader).await?;
    let metadata = crate::api::instance::get(instance_id)
        .await?
        .ok_or_else(|| crate::error::input_error("unknown instance"))?;
    let target = Target {
        instance_id,
        folder: metadata.instance.path.clone(),
        state,
    };
    let listed: Vec<&PackFile> = index
        .files
        .iter()
        .filter(|file| {
            delta.put.contains(file.path.as_str()) && !file.downloads.is_empty()
        })
        .collect();
    let carried: Vec<(usize, String)> = OVERRIDE_ROOTS
        .iter()
        .flat_map(|root| {
            reader.entries().iter().enumerate().filter_map(
                move |(position, entry)| {
                    let path = entry.name.strip_prefix(root)?;
                    delta
                        .put
                        .contains(path)
                        .then(|| (position, path.to_owned()))
                },
            )
        })
        .collect();

    let total = (listed.len() + carried.len()) as u64;
    let mut done = 0;
    let report = async |phase: InstallPhaseId, current: u64| {
        reporter
            .update(
                phase,
                Some(InstallProgress {
                    current,
                    total,
                    secondary: None,
                }),
                InstallPhaseDetails::Empty,
            )
            .await
    };
    report(InstallPhaseId::DownloadingContent, done).await?;

    let sha1s: Vec<&str> = listed
        .iter()
        .filter_map(|file| file.hashes.get(&PackFileHash::Sha1))
        .map(String::as_str)
        .collect();
    let known: HashMap<String, _> = CachedEntry::get_file_many(
        &sha1s,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    .into_iter()
    .map(|file| (file.hash.clone(), file))
    .collect();
    let meta = DownloadMeta {
        reason: DownloadReason::Update,
        game_version: metadata.applied_content_set.game_version.clone(),
        loader: metadata.applied_content_set.loader.as_str().to_owned(),
        dependent_on: None,
    };

    let mut downloads = Vec::new();
    for file in listed {
        let meta = &meta;
        downloads.push(async move {
            let mirrors: Vec<&str> =
                file.downloads.iter().map(String::as_str).collect();
            let downloaded = fetch_content_file(
                state,
                &mirrors,
                file.hashes.get(&PackFileHash::Sha512).map(String::as_str),
                Some(u64::from(file.file_size)),
                Some(meta),
                None,
            )
            .await?;
            Ok::<_, crate::Error>((file, downloaded))
        });
    }
    let mut downloads =
        futures::stream::iter(downloads).buffer_unordered(DOWNLOAD_CONCURRENCY);
    let mut ready = Vec::new();
    while let Some(downloaded) = downloads.next().await {
        ready.push(downloaded?);
        done += 1;
        report(InstallPhaseId::DownloadingContent, done).await?;
    }
    drop(downloads);

    target.remove_old(delta).await?;
    for (file, downloaded) in ready {
        let origin = file
            .hashes
            .get(&PackFileHash::Sha1)
            .and_then(|sha1| known.get(sha1))
            .map(|file| ContentOrigin {
                project_id: &file.project_id,
                version_id: &file.version_id,
            });
        target.put_listed(file, downloaded, origin).await?;
    }
    for (position, path) in carried {
        target.put_carried(&mut reader, position, &path).await?;
        done += 1;
        report(InstallPhaseId::ExtractingOverrides, done).await?;
    }

    let filename = pack
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    if delta.platform {
        let description = CreatePackDescription {
            icon: None,
            override_title: Some(metadata.instance.name.clone()),
            project_id: None,
            version_id: None,
            instance_id: instance_id.to_owned(),
            source_filename: filename,
        };
        set_instance_information(
            instance_id.to_owned(),
            &description,
            &index.name,
            Some(&index.version_id),
            &index.dependencies,
            false,
            &state.directories,
        )
        .await?;
    } else if let InstanceLink::ImportedModpack {
        project_id,
        version_id,
        name,
        ..
    } = metadata.link
    {
        crate::api::instance::edit(
            instance_id,
            EditInstance {
                link: Some(InstanceLink::ImportedModpack {
                    project_id,
                    version_id,
                    name,
                    version_number: Some(index.version_id.clone()),
                    filename,
                }),
                ..EditInstance::default()
            },
        )
        .await?;
    }
    take_over_settings(instance_id, &reader, delta).await?;
    crate::api::instance::reconcile_instance_after_pack_update(instance_id)
        .await?;
    if delta.platform {
        crate::launcher::install_minecraft_for_instance_id_with_reporter(
            instance_id,
            false,
            Some(reporter.clone()),
            state,
        )
        .await?;
    }
    reporter.clear_context().await?;
    Ok(file)
}

/// Tells the settings that instances share about new defaults and a new server
/// list of the pack.
async fn take_over_settings(
    instance_id: &str,
    reader: &MrpackZipReader,
    delta: &PackDelta,
) -> crate::Result<()> {
    let carries = |name: &str| {
        reader.entries().iter().any(|entry| entry.name == name)
            && OVERRIDE_ROOTS
                .iter()
                .filter_map(|root| name.strip_prefix(root))
                .any(|path| delta.put.contains(path))
    };
    if let Some((_, source)) =
        OPTIONS_SOURCES.iter().find(|(name, _)| carries(name))
        && let Err(error) =
            capture_game_options_pack_base(instance_id, Some(*source)).await
    {
        tracing::warn!(
            "the new default options of the modpack could not be read: {error}"
        );
    }
    if let Some(path) = MODPACK_SERVER_PATHS
        .into_iter()
        .find(|path| delta.put.contains(*path))
    {
        capture_modpack_server_override(instance_id, Some(path)).await?;
    }
    Ok(())
}
