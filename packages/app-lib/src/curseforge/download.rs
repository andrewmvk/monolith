//! Downloading files from CurseForge: only from its own hosts, without the
//! API key, and only once the hash the API gave for the file matches.
use super::client::CurseForgeClient;
use super::model::{File, HASH_MD5, HASH_SHA1, Mod};
use crate::ErrorKind;
use crate::util::content_hash::{ContentHasher, encode_hex, temporary_file};
use crate::util::fetch::FetchProgressFn;
use reqwest::redirect;
use sha2::Digest;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use url::Url;

/// The hosts CurseForge serves files from.
pub(crate) const ALLOWED_DOWNLOAD_HOSTS: [&str; 3] = [
    "edge.forgecdn.net",
    "mediafilez.forgecdn.net",
    "media.forgecdn.net",
];

const MAX_REDIRECTS: usize = 3;

/// Whether a file may be downloaded from `url`.
pub(crate) fn is_allowed_download_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| ALLOWED_DOWNLOAD_HOSTS.contains(&host))
}

/// Whether `address`, which is not parsed, starts with the address of one of
/// the hosts CurseForge serves files from.
pub(crate) fn is_allowed_download_address(address: &str) -> bool {
    address.strip_prefix("https://").is_some_and(|rest| {
        ALLOWED_DOWNLOAD_HOSTS.iter().any(|host| {
            rest.strip_prefix(host)
                .is_some_and(|path| path.starts_with('/'))
        })
    })
}

/// Whether `address` is a page of the CurseForge website.
pub(crate) fn is_page_address(address: &str) -> bool {
    Url::parse(address).is_ok_and(|url| {
        url.scheme() == "https"
            && matches!(
                url.host_str(),
                Some("www.curseforge.com" | "curseforge.com")
            )
    })
}

static DOWNLOAD_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    download_client(true).expect("client configuration should be valid")
});

fn download_client(restrict_hosts: bool) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .https_only(restrict_hosts)
        .redirect(redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= MAX_REDIRECTS {
                attempt.error("too many redirects")
            } else if !restrict_hosts || is_allowed_download_url(attempt.url())
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .user_agent(concat!("monolith-launcher/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// A verified download in a temporary file, which goes away with this value.
#[derive(Debug)]
pub(crate) struct DownloadedFile {
    pub path: tempfile::TempPath,
    pub url: String,
    pub size: u64,
    pub sha1: String,
    pub sha512: String,
}

/// The page of a file on the CurseForge website, for what has to be
/// downloaded by hand.
pub(crate) fn file_page_url(project: &Mod, file_id: u32) -> String {
    format!(
        "{}/files/{file_id}",
        project.page_url().trim_end_matches('/')
    )
}

/// The address to download a file from, or the way to download it by hand.
/// Only an empty address or the answer `403` says that the author blocks the
/// file: any other error is passed on.
async fn download_address(
    client: &CurseForgeClient,
    file: &File,
    project: &Mod,
) -> crate::Result<String> {
    if let Some(url) =
        file.download_url.as_deref().filter(|url| !url.is_empty())
    {
        return Ok(url.to_owned());
    }
    match client.download_url(file.mod_id, file.id).await {
        Ok(url) if !url.is_empty() => Ok(url),
        Ok(_) => Err(manual_download(file, project)),
        Err(error)
            if matches!(
                error.downcast_ref::<ErrorKind>(),
                Some(ErrorKind::CurseForgeKeyRejected)
            ) =>
        {
            Err(manual_download(file, project))
        }
        Err(error) => Err(error),
    }
}

fn manual_download(file: &File, project: &Mod) -> crate::Error {
    ErrorKind::CurseForgeManualDownload {
        items: format!(
            "{} ({})",
            project.name,
            file_page_url(project, file.id)
        ),
    }
    .into()
}

/// Downloads a file of a project and checks it against its hashes.
pub(crate) async fn download(
    client: &CurseForgeClient,
    file: &File,
    project: &Mod,
    progress: Option<&mut FetchProgressFn<'_>>,
) -> crate::Result<DownloadedFile> {
    let address = download_address(client, file, project).await?;
    let url = Url::parse(&address).map_err(|_| {
        ErrorKind::CurseForgeRequest(
            "CurseForge gave an invalid download address".to_owned(),
        )
    })?;
    if !is_allowed_download_url(&url) {
        return Err(ErrorKind::CurseForgeRequest(
            "CurseForge gave a download address that is not one of its hosts"
                .to_owned(),
        )
        .into());
    }
    download_from(&DOWNLOAD_CLIENT, url.as_str(), file, progress).await
}

/// How often a download is tried, as often as downloads from Modrinth are.
const DOWNLOAD_ATTEMPTS: usize = 3;

pub(crate) async fn download_from(
    http: &reqwest::Client,
    url: &str,
    file: &File,
    mut progress: Option<&mut FetchProgressFn<'_>>,
) -> crate::Result<DownloadedFile> {
    let mut attempt = 1;
    loop {
        match download_once(http, url, file, progress.as_deref_mut()).await {
            Err(Failure::Retry(_)) if attempt < DOWNLOAD_ATTEMPTS => {
                attempt += 1;
            }
            Ok(downloaded) => return Ok(downloaded),
            Err(Failure::Retry(error) | Failure::Fatal(error)) => {
                return Err(error);
            }
        }
    }
}

/// Why a download did not finish: a dropped connection, a server error or a
/// file that does not match its hash may work on another try.
enum Failure {
    Retry(crate::Error),
    Fatal(crate::Error),
}

impl From<crate::Error> for Failure {
    fn from(error: crate::Error) -> Self {
        Self::Fatal(error)
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Fatal(error.into())
    }
}

fn transport_failure(error: reqwest::Error) -> Failure {
    Failure::Retry(
        ErrorKind::CurseForgeRequest(error.without_url().to_string()).into(),
    )
}

async fn download_once(
    http: &reqwest::Client,
    url: &str,
    file: &File,
    mut progress: Option<&mut FetchProgressFn<'_>>,
) -> Result<DownloadedFile, Failure> {
    use futures::StreamExt;

    let response = http.get(url).send().await.map_err(transport_failure)?;
    let status = response.status();
    if !status.is_success() {
        let error = ErrorKind::CurseForgeRequest(format!(
            "the download failed with status {}",
            status.as_u16()
        ))
        .into();
        return Err(if status.is_server_error() {
            Failure::Retry(error)
        } else {
            Failure::Fatal(error)
        });
    }
    let total = response.content_length().unwrap_or(file.file_length);
    let (mut output, path) = temporary_file(None).await?;
    let mut sha512 = ContentHasher::default();
    let mut sha1 = sha1_smol::Sha1::new();
    let mut md5 = <md5::Md5 as Digest>::new();
    let mut size = 0_u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) =
        crate::install::control::download_step(stream.next()).await?
    {
        let chunk = chunk.map_err(transport_failure)?;
        output.write_all(&chunk).await?;
        sha512.update(&chunk);
        sha1.update(&chunk);
        Digest::update(&mut md5, &chunk);
        size += chunk.len() as u64;
        if let Some(progress) = progress.as_mut() {
            progress(size, total).await?;
        }
    }
    output.sync_all().await?;
    drop(output);

    let sha1 = sha1.digest().to_string();
    let md5 = encode_hex(Digest::finalize(md5).as_slice());
    verify(file, &sha1, &md5).map_err(Failure::Retry)?;
    Ok(DownloadedFile {
        path,
        url: url.to_owned(),
        size,
        sha1,
        sha512: sha512.finish(size).sha512,
    })
}

fn verify(file: &File, sha1: &str, md5: &str) -> crate::Result<()> {
    if let Some(expected) = file.hash(HASH_SHA1) {
        if !expected.eq_ignore_ascii_case(sha1) {
            return Err(
                ErrorKind::CurseForgeChecksum { algorithm: "SHA-1" }.into()
            );
        }
    } else if let Some(expected) = file.hash(HASH_MD5)
        && !expected.eq_ignore_ascii_case(md5)
    {
        return Err(ErrorKind::CurseForgeChecksum { algorithm: "MD5" }.into());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_client() -> reqwest::Client {
    download_client(false).expect("client configuration should be valid")
}
