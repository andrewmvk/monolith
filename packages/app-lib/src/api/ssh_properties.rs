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

/// The text of the file for a change, and whether the file exists. A file
/// that is not valid UTF-8 is refused, since writing it back could damage the
/// text that cannot be shown.
async fn read_text(id: &str) -> crate::Result<(bool, String)> {
    match read(id).await? {
        Some(bytes) => {
            let text =
                String::from_utf8(bytes).map_err(|_| ErrorKind::SshNotUtf8)?;
            Ok((true, text))
        }
        None => Ok((false, String::new())),
    }
}

async fn write_text(id: &str, text: &str) -> crate::Result<()> {
    with_client(id, Retry::Safe, |client| {
        let bytes = text.as_bytes();
        async move { client.write_file(PROPERTIES_FILE, bytes).await }
    })
    .await?;
    crate::api::pack_history::note_server_written(
        id,
        &[PROPERTIES_FILE.to_owned()],
    )
    .await;
    Ok(())
}

/// Applies `patch` to the current file and returns the properties after it.
/// A file that is not valid UTF-8 is refused, since writing it back could
/// damage the text that cannot be shown.
#[tracing::instrument(skip(patch))]
pub async fn patch(
    id: &str,
    patch: PropertiesPatch,
) -> crate::Result<ServerProperties> {
    let (_, text) = read_text(id).await?;
    let mut file = PropertiesFile::parse(&text);
    file.apply(&patch)?;

    let updated = file.to_text();
    if updated != text {
        write_text(id, &updated).await?;
    }
    Ok(file.to_server_properties())
}

/// Gives a server that has no RCON password one, and turns RCON on, so the
/// console and the stop button work without a setup step. A server that has
/// no `server.properties` yet, as after a fresh install, gets the file. A
/// password that is already there is left alone, and the file is read once, so
/// a password that appears meanwhile is not replaced.
#[tracing::instrument]
pub(crate) async fn ensure_rcon_password(id: &str) -> crate::Result<()> {
    setup_rcon(id, false).await
}

/// Like [`ensure_rcon_password`], for the start of a server, and only when
/// the server has no `server.properties` yet: it has never run, so nothing
/// the owner set can be replaced. A server that has run keeps its file as it
/// is, which is how RCON that the owner turned off stays off, and every start
/// after the first finds the password that was written before.
#[tracing::instrument]
pub(crate) async fn ensure_rcon_on_first_start(id: &str) -> crate::Result<()> {
    setup_rcon(id, true).await
}

async fn setup_rcon(id: &str, only_without_file: bool) -> crate::Result<()> {
    let (exists, text) = read_text(id).await?;
    if only_without_file && exists {
        return Ok(());
    }
    match with_rcon_setup(&text)? {
        Some(updated) => write_text(id, &updated).await,
        None => Ok(()),
    }
}

/// `text` with RCON turned on and a random password, or `None` when it has a
/// password already.
fn with_rcon_setup(text: &str) -> crate::Result<Option<String>> {
    let mut file = PropertiesFile::parse(text);
    let Some(setup) = file.rcon_setup() else {
        return Ok(None);
    };
    file.apply(&setup)?;
    Ok(Some(file.to_text()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_without_a_file_gets_one_with_rcon_on() {
        let text = with_rcon_setup("").unwrap().expect("a file is made");
        let file = PropertiesFile::parse(&text);
        assert_eq!(file.get("enable-rcon"), Some("true"));
        assert_eq!(file.get("rcon.password").map(str::len), Some(24));
    }

    #[test]
    fn a_file_keeps_its_other_values_and_an_existing_password() {
        let generated = "#Minecraft server properties\nmotd=Hi\nenable-rcon=false\nrcon.password=\n";
        let text = with_rcon_setup(generated).unwrap().unwrap();
        let file = PropertiesFile::parse(&text);
        assert_eq!(file.get("motd"), Some("Hi"));
        assert_eq!(file.get("enable-rcon"), Some("true"));
        assert!(file.get("rcon.password").is_some_and(|p| p.len() == 24));

        assert!(with_rcon_setup(&text).unwrap().is_none());
        let owners = "enable-rcon=false\nrcon.password=mine\n";
        assert!(with_rcon_setup(owners).unwrap().is_none());
    }
}
