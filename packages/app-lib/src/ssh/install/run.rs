//! Downloading a server jar, checking it and replacing the one on the server.
use super::resolve::is_not_found;
use super::source::JarSource;
use crate::ErrorKind;
use crate::ssh::content::progress::TransferReporter;
use crate::ssh::sftp::{ProgressCallback, SftpClient, local_error};
use crate::util::fetch;
use async_trait::async_trait;
use futures::StreamExt;
use std::path::Path;
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

/// Gets the bytes of a jar onto this computer. A trait so that tests never
/// reach the network.
#[async_trait]
pub trait JarDownloader: Send + Sync {
    /// Writes the file of `source` to `destination`, reporting the bytes
    /// written so far through `on_bytes`.
    async fn download(
        &self,
        source: &JarSource,
        destination: &Path,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
        cancel: &CancellationToken,
    ) -> crate::Result<()>;
}

/// Downloads over HTTPS from the source the jar was resolved from.
pub struct HttpDownloader;

#[async_trait]
impl JarDownloader for HttpDownloader {
    async fn download(
        &self,
        source: &JarSource,
        destination: &Path,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
        cancel: &CancellationToken,
    ) -> crate::Result<()> {
        let response = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(ErrorKind::SshCancelled.into()),
            response = crate::util::fetch::REQWEST_CLIENT.get(&source.url).send() => response?,
        };
        let response = response.error_for_status().map_err(|error| {
            let error: crate::Error = error.into();
            if is_not_found(&error) {
                ErrorKind::SshInstallUnavailable(source.name.clone()).into()
            } else {
                error
            }
        })?;

        let mut file = tokio::fs::File::create(destination)
            .await
            .map_err(local_error)?;
        let mut stream = response.bytes_stream();
        let mut done = 0u64;
        loop {
            let chunk = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(ErrorKind::SshCancelled.into()),
                chunk = stream.next() => chunk,
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk?;
            file.write_all(&chunk).await.map_err(local_error)?;
            done += chunk.len() as u64;
            on_bytes(done);
        }
        file.flush().await.map_err(local_error)?;
        Ok(())
    }
}

/// Downloads `source`, checks its checksum and replaces `jar_name` in the
/// server's folder with it. The jar is written under a temporary name and
/// renamed over the old one, so the server never has half a jar. Nothing on
/// the server changes when the download fails, is cancelled or does not match
/// its checksum.
pub async fn install_jar(
    client: &SftpClient,
    downloader: &dyn JarDownloader,
    source: &JarSource,
    jar_name: &str,
    progress: ProgressCallback,
    cancel: &CancellationToken,
) -> crate::Result<u64> {
    let work = tempfile::tempdir().map_err(local_error)?;
    let local = work.path().join("server.jar");
    let hint = source.size.unwrap_or(0);
    let report = TransferReporter::new(progress, hint * 2, 1);
    report.file_started(jar_name);

    let download_report = report.clone();
    downloader
        .download(
            source,
            &local,
            &move |done| download_report.emit(done, false),
            cancel,
        )
        .await?;
    if cancel.is_cancelled() {
        return Err(ErrorKind::SshCancelled.into());
    }
    if let Some(expected) = &source.sha1 {
        let (_, actual) = fetch::sha1_file_async(&local).await?;
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(
                ErrorKind::SshInstallChecksum { algorithm: "SHA-1" }.into()
            );
        }
    }

    let bytes = client
        .upload_file_as(&local, jar_name, report.file_callback(hint), cancel)
        .await?;
    report.file_done(hint * 2);
    Ok(bytes)
}

/// Whether the server already has one of `files`, which is how an
/// installation that was only recorded is told from one that was done.
pub async fn has_any_file(
    client: &SftpClient,
    files: &[String],
) -> crate::Result<bool> {
    for file in files {
        if client.file_status(file).await?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a modpack install has to put the server jar on the server: when
/// the user asked for it, unless the same platform is recorded and its start
/// file is there.
pub fn needs_server_install(
    install_server: bool,
    platform_unchanged: bool,
    start_file_present: bool,
) -> bool {
    install_server && !(platform_unchanged && start_file_present)
}
