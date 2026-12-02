//! Reading inside a jar on the server.
use super::{
    BlockingRemoteFile, SftpClient, TRANSFER_BUFFER_BYTES, archive_error,
    normalize_relative, sftp_err,
};
use crate::ErrorKind;
use std::io::Read;
use tokio::runtime::Handle;
use zip::ZipArchive;
use zip::result::ZipError;

impl SftpClient {
    /// Reads one entry of a zip or jar on the server, without downloading the
    /// archive: only its central directory and the entry are read. Returns
    /// `None` when the entry does not exist. Entries over `max_len` bytes are
    /// refused with [`ErrorKind::SshFileTooLarge`], and a file that is not a
    /// zip is an [`ErrorKind::SshArchiveInvalid`].
    pub async fn read_zip_entry(
        &self,
        archive: &str,
        entry: &str,
        max_len: u64,
    ) -> crate::Result<Option<Vec<u8>>> {
        let display = normalize_relative(archive)?;
        let path = self.confine(archive, true).await?;
        let file = self.sftp.open(path).await.map_err(sftp_err(&display))?;
        let reader = BlockingRemoteFile {
            handle: Handle::current(),
            file,
        };
        let entry = entry.to_owned();
        tokio::task::spawn_blocking(move || {
            let mut zip = ZipArchive::new(std::io::BufReader::with_capacity(
                TRANSFER_BUFFER_BYTES / 4,
                reader,
            ))
            .map_err(archive_error)?;
            let mut found = match zip.by_name(&entry) {
                Ok(found) => found,
                Err(ZipError::FileNotFound) => return Ok(None),
                Err(error) => return Err(archive_error(error)),
            };
            let size = found.size();
            if size > max_len {
                return Err(
                    ErrorKind::SshFileTooLarge { size, max: max_len }.into()
                );
            }
            let mut contents = Vec::with_capacity(size as usize);
            (&mut found)
                .take(max_len.saturating_add(1))
                .read_to_end(&mut contents)
                .map_err(archive_error)?;
            Ok(Some(contents))
        })
        .await?
    }
}
