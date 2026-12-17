//! The `server.properties` file of saved SSH servers.
//!
//! The file is read and rewritten whole, but only the properties that
//! change are touched, and the write is atomic.
use crate::ErrorKind;
use crate::api::ssh_files::{MAX_TEXT_FILE_BYTES, with_client};
use crate::ssh::manager::Retry;
use crate::ssh::properties::PropertiesFile;

pub use crate::ssh::properties::{PropertiesPatch, ServerProperties};

/// The properties file, relative to the server's remote root.
pub const PROPERTIES_FILE: &str = "server.properties";

/// Reads the parsed properties file, or `None` when the server has not
/// created one yet. Bytes that are not UTF-8 are replaced, which is fine
/// for reading but is why [`patch`] refuses such a file.
pub(crate) async fn load(id: &str) -> crate::Result<Option<PropertiesFile>> {
    Ok(read(id)
        .await?
        .map(|bytes| PropertiesFile::parse(&String::from_utf8_lossy(&bytes))))
}

async fn read(id: &str) -> crate::Result<Option<Vec<u8>>> {
    let read = with_client(id, Retry::Safe, |client| async move {
        client
            .read_limited(PROPERTIES_FILE, MAX_TEXT_FILE_BYTES)
            .await
    })
    .await;
    match read {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) => match error.downcast_ref::<ErrorKind>() {
            Some(ErrorKind::SshPathNotFound(_)) => Ok(None),
            _ => Err(error),
        },
    }
}

/// The properties of a server. A server that has not started yet has no
/// file, which is the same as having no properties.
#[tracing::instrument]
pub async fn get(id: &str) -> crate::Result<ServerProperties> {
    Ok(load(id)
        .await?
        .map(|file| file.to_server_properties())
        .unwrap_or_default())
}

/// Applies `patch` to the current file and returns the properties after it.
/// A file that is not valid UTF-8 is refused, since writing it back could
/// damage the text that cannot be shown.
#[tracing::instrument(skip(patch))]
pub async fn patch(
    id: &str,
    patch: PropertiesPatch,
) -> crate::Result<ServerProperties> {
    let text = match read(id).await? {
        Some(bytes) => {
            String::from_utf8(bytes).map_err(|_| ErrorKind::SshNotUtf8)?
        }
        None => String::new(),
    };
    let mut file = PropertiesFile::parse(&text);
    file.apply(&patch)?;

    let updated = file.to_text();
    if updated != text {
        with_client(id, Retry::Safe, |client| {
            let bytes = updated.as_bytes();
            async move { client.write_file(PROPERTIES_FILE, bytes).await }
        })
        .await?;
        crate::api::pack_history::note_server_written(
            id,
            &[PROPERTIES_FILE.to_owned()],
        )
        .await;
    }
    Ok(file.to_server_properties())
}

/// Gives a server that has no RCON password one, and turns RCON on, so the
/// console and the stop button work without a setup step. A password that is
/// already there is left alone.
#[tracing::instrument]
pub(crate) async fn ensure_rcon_password(id: &str) -> crate::Result<()> {
    let setup = match load(id).await? {
        Some(file) => file.rcon_setup(),
        None => PropertiesFile::parse("").rcon_setup(),
    };
    if let Some(setup) = setup {
        patch(id, setup).await?;
    }
    Ok(())
}
