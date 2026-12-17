//! Putting the files of a zip on this computer back on the server.
use super::{
    Extraction, ProgressCallback, SftpClient, TRANSFER_BUFFER_BYTES, Tracker,
    archive_error, local_error, plan_archive,
};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use zip::ZipArchive;

/// What a restore put on the server.
#[derive(Debug, Default)]
pub struct RestoreOutcome {
    pub files: u64,
    pub bytes: u64,
    /// The files of the archive, relative to the server's folder.
    pub paths: Vec<String>,
    /// The folders of the archive, relative to the server's folder.
    pub directories: Vec<String>,
}

impl SftpClient {
    /// Writes the entries of the zip at `archive` into the server's folder.
    /// Each file is written under a temporary name and renamed over the one
    /// it replaces, so none is ever left half written. Archives with an
    /// absolute path, a `..` or a symbolic link are refused before anything
    /// is written, and entries for the credentials or the state of Monolith
    /// are left out.
    pub async fn restore_archive(
        self: &Arc<Self>,
        archive: &Path,
        progress: ProgressCallback,
        cancel: &CancellationToken,
    ) -> crate::Result<RestoreOutcome> {
        let plan = {
            let archive = archive.to_path_buf();
            tokio::task::spawn_blocking(move || {
                let file =
                    std::fs::File::open(&archive).map_err(local_error)?;
                let mut zip =
                    ZipArchive::new(std::io::BufReader::with_capacity(
                        TRANSFER_BUFFER_BYTES,
                        file,
                    ))
                    .map_err(archive_error)?;
                plan_archive(&mut zip, true)
            })
            .await??
        };

        let tracker = Tracker::new(progress, plan.bytes, plan.files);
        let extraction = Extraction {
            client: self.clone(),
            handle: Handle::current(),
            tracker: tracker.clone(),
            cancel: cancel.clone(),
            target: self.root.clone(),
            target_display: "/".to_owned(),
            skip: HashSet::new(),
            restore: true,
        };
        let file = std::fs::File::open(archive).map_err(local_error)?;
        tokio::task::spawn_blocking(move || extraction.run(file)).await??;
        tracker.finish();

        let mut outcome = RestoreOutcome {
            files: plan.files,
            bytes: plan.bytes,
            ..RestoreOutcome::default()
        };
        for entry in plan.entries {
            let path = entry.components.join("/");
            if entry.is_directory {
                outcome.directories.push(path);
            } else {
                outcome.paths.push(path);
            }
        }
        Ok(outcome)
    }
}
