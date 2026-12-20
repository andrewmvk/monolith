use super::config_bundle::{ConfigBundleRef, MAX_ZIP_BYTES, hash_bytes};
use super::update::{MAX_DESCRIPTOR_BYTES, UpdateDescriptor};
use crate::ErrorKind;
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use futures::StreamExt;
use reqwest::Method;
use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;

const RAW_BASE_URL: Option<&str> = option_env!("MONOLITH_UPDATE_URL");
const REQUEST_CONTEXT: &str = "monolith-update-v1";
const DOCUMENT_CONTEXT: &str = "monolith-update-v1-doc";
const PUBLIC_KEY_BYTES: usize = 32;
const ID_BYTES: usize = 16;
const KEY_HEADER: &str = "X-Monolith-Key";
const TIMESTAMP_HEADER: &str = "X-Monolith-Timestamp";
const SIGNATURE_HEADER: &str = "X-Monolith-Signature";
const DOCUMENT_SIGNATURE_HEADER: &str = "X-Monolith-Doc-Signature";
const BUNDLE_HEADER: &str = "X-Monolith-Bundle";
const TRY_AGAIN_LATER: &str =
    "the update service did not answer, try again later";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateService {
    pub id: String,
    pub public_key: String,
}

fn failed(message: impl Into<String>) -> crate::Error {
    ErrorKind::InviteUpdateFailed(message.into()).into()
}

fn encode(bytes: &[u8]) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn document_message(id: &str, body: &[u8]) -> String {
    format!("{DOCUMENT_CONTEXT}\n{id}\n{}", sha256_hex(body))
}

fn request_message(
    method: &str,
    path: &str,
    timestamp: i64,
    body: &[u8],
) -> String {
    format!(
        "{REQUEST_CONTEXT}\n{method}\n{path}\n{timestamp}\n{}",
        sha256_hex(body)
    )
}

impl UpdateService {
    pub fn for_public_key(key: &[u8]) -> Self {
        Self {
            id: encode(&Sha256::digest(key)[..ID_BYTES]),
            public_key: encode(key),
        }
    }

    fn key_bytes(&self) -> Option<Vec<u8>> {
        BASE64_URL_SAFE_NO_PAD
            .decode(&self.public_key)
            .ok()
            .filter(|key| key.len() == PUBLIC_KEY_BYTES)
    }

    pub fn is_valid(&self) -> bool {
        self.key_bytes()
            .is_some_and(|key| Self::for_public_key(&key) == *self)
    }

    fn verify(&self, message: &[u8], signature: &str) -> bool {
        let (Some(key), Ok(signature)) =
            (self.key_bytes(), BASE64_URL_SAFE_NO_PAD.decode(signature))
        else {
            return false;
        };
        UnparsedPublicKey::new(&ED25519, key)
            .verify(message, &signature)
            .is_ok()
    }

    pub fn check_document(&self, body: &[u8], signature: &str) -> bool {
        self.is_valid()
            && self
                .verify(document_message(&self.id, body).as_bytes(), signature)
    }
}

pub struct PublishKey(Ed25519KeyPair);

impl PublishKey {
    pub fn generate() -> crate::Result<(Self, SecretString)> {
        let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| failed("a key for publishing could not be made"))?;
        let encoded = SecretString::from(encode(document.as_ref()));
        let key = Self::from_encoded(&encoded)?;
        Ok((key, encoded))
    }

    pub fn from_encoded(encoded: &SecretString) -> crate::Result<Self> {
        let bytes = BASE64_URL_SAFE_NO_PAD
            .decode(encoded.expose_secret())
            .map_err(|_| failed("the key for publishing is damaged"))?;
        Ed25519KeyPair::from_pkcs8(&bytes)
            .map(Self)
            .map_err(|_| failed("the key for publishing is damaged"))
    }

    pub fn service(&self) -> UpdateService {
        UpdateService::for_public_key(self.0.public_key().as_ref())
    }

    fn sign(&self, message: &[u8]) -> String {
        encode(self.0.sign(message).as_ref())
    }

    pub fn sign_document(&self, body: &[u8]) -> String {
        self.sign(document_message(&self.service().id, body).as_bytes())
    }
}

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(20))
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("monolith-launcher/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("client configuration should be valid")
});

static BASE_URL: LazyLock<Option<String>> =
    LazyLock::new(|| RAW_BASE_URL.and_then(normalize_base_url));

fn normalize_base_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let host = match trimmed.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return None,
        None => trimmed,
    };
    let host = host.trim_end_matches('/');
    (!host.is_empty()
        && !host.contains(char::is_whitespace)
        && !host.contains("://"))
    .then(|| format!("https://{host}"))
}

fn base_url() -> Option<&'static str> {
    BASE_URL.as_deref()
}

pub fn is_configured() -> bool {
    base_url().is_some()
}

fn endpoint(base: &str, id: &str, route: &str) -> crate::Result<url::Url> {
    url::Url::parse(&format!("{base}/v1/{id}/{route}"))
        .map_err(|_| failed("the address of the update service is not valid"))
}

fn network_error(error: reqwest::Error) -> crate::Error {
    failed(error.without_url().to_string())
}

/// What a publication does to the config files the update service holds
/// next to the update.
pub enum BundleChange {
    Keep,
    Replace(Vec<u8>),
    Drop,
}

async fn signed_write(
    key: &PublishKey,
    body: Vec<u8>,
    document_signature: String,
    bundle_header: Option<String>,
) -> crate::Result<()> {
    let base = base_url().ok_or_else(|| {
        failed("this build of Monolith has no update service set up")
    })?;
    let service = key.service();
    let url = endpoint(base, &service.id, "update")?;
    let timestamp = chrono::Utc::now().timestamp();
    let signature = key.sign(
        request_message(Method::PUT.as_str(), url.path(), timestamp, &body)
            .as_bytes(),
    );
    let mut request = CLIENT
        .put(url)
        .timeout(Duration::from_secs(60))
        .header(KEY_HEADER, &service.public_key)
        .header(TIMESTAMP_HEADER, timestamp.to_string())
        .header(SIGNATURE_HEADER, signature)
        .header(DOCUMENT_SIGNATURE_HEADER, document_signature)
        .body(body);
    if let Some(value) = bundle_header {
        request = request.header(BUNDLE_HEADER, value);
    }
    let response = request.send().await.map_err(network_error)?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(failed(TRY_AGAIN_LATER))
    }
}

/// Publishes an update and, in the same request, what happens to its config
/// files, so players never see an update that points at files that are gone.
pub async fn publish_update(
    key: &PublishKey,
    document: Vec<u8>,
    bundle: BundleChange,
) -> crate::Result<()> {
    if document.len() > MAX_DESCRIPTOR_BYTES {
        return Err(failed("the update information is too large"));
    }
    let signature = key.sign_document(&document);
    let (body, bundle_header) = match bundle {
        BundleChange::Keep => (document, None),
        BundleChange::Drop => (document, Some("none".to_owned())),
        BundleChange::Replace(archive) => {
            if archive.is_empty() || archive.len() > MAX_ZIP_BYTES {
                return Err(failed(
                    "the config files are too large to publish",
                ));
            }
            let header = archive.len().to_string();
            let mut body = document;
            body.extend_from_slice(&archive);
            (body, Some(header))
        }
    };
    signed_write(key, body, signature, bundle_header).await
}

fn signed_descriptor(
    service: &UpdateService,
    body: &[u8],
    signature: Option<&str>,
) -> crate::Result<UpdateDescriptor> {
    if !signature
        .is_some_and(|signature| service.check_document(body, signature))
    {
        return Err(failed("the update is not signed by the owner"));
    }
    UpdateDescriptor::parse(body)
}

fn interpret(
    service: &UpdateService,
    status: u16,
    signature: Option<&str>,
    body: &[u8],
) -> crate::Result<Option<UpdateDescriptor>> {
    match status {
        404 => Ok(None),
        200..=299 => signed_descriptor(service, body, signature).map(Some),
        _ => Err(failed(TRY_AGAIN_LATER)),
    }
}

/// The update an owner published for the invite, or `None` when there is
/// none. An update that is not signed by the owner, or that belongs to
/// another invite, is an error.
pub async fn fetch_update(
    service: &UpdateService,
    invite_id: &str,
    timeout: Duration,
) -> crate::Result<Option<UpdateDescriptor>> {
    let Some(descriptor) = fetch_signed_update(service, timeout).await? else {
        return Ok(None);
    };
    if descriptor.invite_id != invite_id {
        return Err(failed("the update is for another server"));
    }
    Ok(Some(descriptor))
}

async fn fetch_signed_update(
    service: &UpdateService,
    timeout: Duration,
) -> crate::Result<Option<UpdateDescriptor>> {
    let Some(base) = base_url() else {
        return Ok(None);
    };
    let response = CLIENT
        .get(endpoint(base, &service.id, "update")?)
        .timeout(timeout)
        .send()
        .await
        .map_err(network_error)?;
    let status = response.status().as_u16();
    if !(200..=299).contains(&status) {
        return interpret(service, status, None, &[]);
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_DESCRIPTOR_BYTES as u64)
    {
        return Err(failed("the update information is too large"));
    }
    let signature = response
        .headers()
        .get(SIGNATURE_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(network_error)?;
        if body.len() + chunk.len() > MAX_DESCRIPTOR_BYTES {
            return Err(failed("the update information is too large"));
        }
        body.extend_from_slice(&chunk);
    }
    interpret(service, status, signature.as_deref(), &body)
}

async fn get_bundle_bytes(
    service: &UpdateService,
    timeout: Duration,
) -> crate::Result<Option<Vec<u8>>> {
    let Some(base) = base_url() else {
        return Ok(None);
    };
    let response = CLIENT
        .get(endpoint(base, &service.id, "bundle")?)
        .timeout(timeout)
        .send()
        .await
        .map_err(network_error)?;
    let status = response.status().as_u16();
    if status == 404 {
        return Ok(None);
    }
    if !(200..=299).contains(&status) {
        return Err(failed(TRY_AGAIN_LATER));
    }
    let too_large = || failed("the config files are too large");
    if response
        .content_length()
        .is_some_and(|length| length > MAX_ZIP_BYTES as u64)
    {
        return Err(too_large());
    }
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(network_error)?;
        if body.len() + chunk.len() > MAX_ZIP_BYTES {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

fn verified_archive(
    archive: Vec<u8>,
    reference: &ConfigBundleRef,
) -> Option<Vec<u8>> {
    (archive.len() as u64 == reference.zip_size
        && hash_bytes(&archive) == reference.sha512)
        .then_some(archive)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedBundle {
    pub reference: ConfigBundleRef,
    pub archive: Vec<u8>,
}

async fn fetch_or_recover<Fetch, FetchFuture, Fresh, FreshFuture>(
    reference: &ConfigBundleRef,
    fetch: Fetch,
    fresh: Fresh,
) -> crate::Result<FetchedBundle>
where
    Fetch: Fn(ConfigBundleRef) -> FetchFuture,
    FetchFuture: Future<Output = crate::Result<Option<Vec<u8>>>>,
    Fresh: FnOnce() -> FreshFuture,
    FreshFuture: Future<Output = crate::Result<Option<ConfigBundleRef>>>,
{
    if let Some(archive) = fetch(reference.clone()).await? {
        return Ok(FetchedBundle {
            reference: reference.clone(),
            archive,
        });
    }
    let newest = fresh()
        .await?
        .ok_or_else(|| failed("the owner no longer publishes config files"))?;
    let archive = fetch(newest.clone())
        .await?
        .ok_or_else(|| failed("the config files are no longer published"))?;
    Ok(FetchedBundle {
        reference: newest,
        archive,
    })
}

pub async fn fetch_bundle(
    service: &UpdateService,
    invite_id: &str,
    reference: &ConfigBundleRef,
    timeout: Duration,
) -> crate::Result<FetchedBundle> {
    fetch_or_recover(
        reference,
        |reference| async move {
            Ok(get_bundle_bytes(service, timeout)
                .await?
                .and_then(|archive| verified_archive(archive, &reference)))
        },
        move || async move {
            let descriptor = fetch_update(service, invite_id, timeout)
                .await?
                .ok_or_else(|| {
                failed("the owner no longer publishes updates")
            })?;
            Ok(descriptor.config_bundle)
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invite::update::UPDATE_FORMAT;

    fn document() -> Vec<u8> {
        serde_json::to_vec_pretty(&UpdateDescriptor {
            format: UPDATE_FORMAT,
            invite_id: "0123456789abcdef".to_owned(),
            revision: 3,
            icon_url: None,
            game_version: Some("1.21.1".to_owned()),
            loader: None,
            loader_version: None,
            address: None,
            items: Vec::new(),
            config_bundle: None,
            modpack: None,
            removed: Vec::new(),
        })
        .unwrap()
    }

    #[test]
    fn the_service_address_is_made_https_and_trimmed() {
        let host = "monolith-update-worker.example.workers.dev";
        let expected = Some(format!("https://{host}"));
        assert_eq!(normalize_base_url(host), expected);
        assert_eq!(normalize_base_url(&format!("https://{host}")), expected);
        assert_eq!(normalize_base_url(&format!("https://{host}/")), expected);
        assert_eq!(normalize_base_url(&format!("{host}//")), expected);
        assert_eq!(
            normalize_base_url(&format!("  https://{host}\n")),
            expected
        );
        assert_eq!(normalize_base_url(&format!("  {host} ")), expected);
    }

    #[test]
    fn a_service_address_that_is_not_https_is_refused() {
        assert_eq!(normalize_base_url("http://example.workers.dev"), None);
        assert_eq!(normalize_base_url("ftp://example.workers.dev"), None);
        assert_eq!(normalize_base_url(""), None);
        assert_eq!(normalize_base_url("   "), None);
        assert_eq!(normalize_base_url("https://"), None);
        assert_eq!(normalize_base_url("/"), None);
        assert_eq!(normalize_base_url("exa mple.dev"), None);
    }

    #[test]
    fn a_key_gets_a_stable_id_from_its_public_key() {
        let (key, _) = PublishKey::generate().unwrap();
        let service = key.service();
        assert_eq!(service.id.len(), 22);
        assert_eq!(service.public_key.len(), 43);
        assert!(service.is_valid());
        assert_eq!(
            service,
            UpdateService::for_public_key(
                &BASE64_URL_SAFE_NO_PAD.decode(&service.public_key).unwrap()
            )
        );
        let (other, _) = PublishKey::generate().unwrap();
        assert_ne!(other.service().id, service.id);
    }

    #[test]
    fn a_stored_key_gives_the_same_service_back() {
        let (key, encoded) = PublishKey::generate().unwrap();
        let restored = PublishKey::from_encoded(&encoded).unwrap();
        assert_eq!(restored.service(), key.service());
        assert!(
            PublishKey::from_encoded(&SecretString::from("not a key")).is_err()
        );
    }

    #[test]
    fn an_id_that_is_not_the_hash_of_the_key_is_not_valid() {
        let (key, _) = PublishKey::generate().unwrap();
        let (other, _) = PublishKey::generate().unwrap();
        let mut service = key.service();
        service.id = other.service().id;
        assert!(!service.is_valid());
        let mut short = key.service();
        short.public_key.pop();
        assert!(!short.is_valid());
        let mut odd = key.service();
        odd.public_key.push('=');
        assert!(!odd.is_valid());
    }

    #[test]
    fn a_signed_document_is_accepted_and_a_changed_one_is_not() {
        let (key, _) = PublishKey::generate().unwrap();
        let service = key.service();
        let body = document();
        let signature = key.sign_document(&body);

        assert!(service.check_document(&body, &signature));
        let mut tampered = body.clone();
        tampered[10] ^= 1;
        assert!(!service.check_document(&tampered, &signature));
        assert!(!service.check_document(&body, ""));
        assert!(!service.check_document(&body, "AAAA"));
    }

    #[test]
    fn a_document_signed_with_another_key_is_not_accepted() {
        let (key, _) = PublishKey::generate().unwrap();
        let (other, _) = PublishKey::generate().unwrap();
        let body = document();
        assert!(
            !key.service()
                .check_document(&body, &other.sign_document(&body))
        );
    }

    #[test]
    fn a_request_signature_covers_method_path_time_and_body() {
        let (key, _) = PublishKey::generate().unwrap();
        let service = key.service();
        let message =
            request_message("PUT", "/v1/abc/update", 1_800_000_000, b"x");
        assert_eq!(
            message,
            format!(
                "monolith-update-v1\nPUT\n/v1/abc/update\n1800000000\n{}",
                sha256_hex(b"x")
            )
        );
        let signature = key.sign(message.as_bytes());
        assert!(service.verify(message.as_bytes(), &signature));
        let other =
            request_message("PUT", "/v1/abc/update", 1_800_000_001, b"x");
        assert!(!service.verify(other.as_bytes(), &signature));
    }

    #[test]
    fn the_sha256_is_lowercase_hex() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn endpoints_follow_the_routes_of_the_worker() {
        let url = endpoint("https://u.example.dev", "abc", "update").unwrap();
        assert_eq!(url.as_str(), "https://u.example.dev/v1/abc/update");
        assert_eq!(url.path(), "/v1/abc/update");
    }

    #[test]
    fn a_missing_update_is_not_an_error() {
        let (key, _) = PublishKey::generate().unwrap();
        assert!(interpret(&key.service(), 404, None, &[]).unwrap().is_none());
    }

    #[test]
    fn only_a_correctly_signed_update_is_read() {
        let (key, _) = PublishKey::generate().unwrap();
        let service = key.service();
        let body = document();
        let signature = key.sign_document(&body);

        let read = interpret(&service, 200, Some(&signature), &body).unwrap();
        assert_eq!(read.unwrap().revision, 3);

        assert!(interpret(&service, 200, None, &body).is_err());
        let mut tampered = body.clone();
        tampered[10] ^= 1;
        assert!(interpret(&service, 200, Some(&signature), &tampered).is_err());
        let (other, _) = PublishKey::generate().unwrap();
        assert!(
            interpret(&other.service(), 200, Some(&signature), &body).is_err()
        );
    }

    fn bundle_of(text: &str) -> (ConfigBundleRef, Vec<u8>) {
        let built = crate::invite::config_bundle::build(vec![
            crate::invite::config_bundle::BundleFile {
                path: "a.toml".to_owned(),
                bytes: text.as_bytes().to_vec(),
            },
        ])
        .unwrap();
        (built.reference, built.archive)
    }

    #[test]
    fn a_bundle_is_accepted_only_when_hash_and_size_match_the_signed_list() {
        let (reference, archive) = bundle_of("a = 1");
        assert_eq!(
            verified_archive(archive.clone(), &reference),
            Some(archive.clone())
        );
        let mut changed = archive.clone();
        changed[0] ^= 1;
        assert_eq!(verified_archive(changed, &reference), None);
        let mut longer = archive;
        longer.push(0);
        assert_eq!(verified_archive(longer, &reference), None);
        assert_eq!(verified_archive(Vec::new(), &reference), None);
    }

    #[tokio::test]
    async fn a_bundle_that_is_there_is_fetched_once_without_asking_again() {
        let (wanted, _) = bundle_of("a = 1");
        let fetched = std::cell::Cell::new(0);
        let found = fetch_or_recover(
            &wanted,
            |_| {
                fetched.set(fetched.get() + 1);
                async { Ok(Some(b"archive".to_vec())) }
            },
            || async { panic!("the descriptor is not read again") },
        )
        .await
        .unwrap();
        assert_eq!(found.reference, wanted);
        assert_eq!(found.archive, b"archive".to_vec());
        assert_eq!(fetched.get(), 1);
    }

    #[tokio::test]
    async fn an_old_bundle_is_replaced_by_the_newest_one() {
        let (stale, _) = bundle_of("a = 1");
        let (newest, _) = bundle_of("a = 2");
        let asked = std::cell::RefCell::new(Vec::new());
        let found = fetch_or_recover(
            &stale,
            |reference| {
                asked.borrow_mut().push(reference.sha512.clone());
                let there = reference.sha512 == newest.sha512;
                async move { Ok(there.then(|| b"newest".to_vec())) }
            },
            || async { Ok(Some(newest.clone())) },
        )
        .await
        .unwrap();
        assert_eq!(found.reference, newest);
        assert_eq!(
            asked.into_inner(),
            vec![stale.sha512.clone(), newest.sha512.clone()]
        );
    }

    #[tokio::test]
    async fn recovery_is_tried_once_and_fails_when_nothing_is_published() {
        let (stale, _) = bundle_of("a = 1");
        let attempts = std::cell::Cell::new(0);
        let still_gone = fetch_or_recover(
            &stale,
            |_| {
                attempts.set(attempts.get() + 1);
                async { Ok(None) }
            },
            || async { Ok(Some(stale.clone())) },
        )
        .await;
        assert!(still_gone.is_err());
        assert_eq!(attempts.get(), 2);

        let dropped = fetch_or_recover(
            &stale,
            |_| async { Ok(None) },
            || async { Ok(None) },
        )
        .await;
        assert!(dropped.is_err());
    }

    #[test]
    fn other_statuses_are_errors() {
        let (key, _) = PublishKey::generate().unwrap();
        assert!(interpret(&key.service(), 500, None, &[]).is_err());
        assert!(interpret(&key.service(), 429, None, &[]).is_err());
    }
}
