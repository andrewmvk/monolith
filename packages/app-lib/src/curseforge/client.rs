//! The CurseForge API client: typed calls, retry with backoff and error
//! mapping. It talks to the CurseForge API with a key, which goes into a
//! request header and nowhere else, or to a proxy worker that holds the key
//! and needs none.
use super::MINECRAFT_GAME_ID;
use super::key::{Access, ApiKey};
use super::model::{
    Category, Envelope, File, FingerprintMatches, Mod, Pagination,
};
use crate::ErrorKind;
use bytes::Bytes;
use parking_lot::Mutex;
use reqwest::{Method, StatusCode, header};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// The body of `POST /v1/mods`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModsRequest<'a> {
    mod_ids: &'a [u32],
    filter_pc_only: bool,
}

/// The body of `POST /v1/mods/files`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FilesRequest<'a> {
    file_ids: &'a [u32],
}

/// The body of `POST /v1/fingerprints/{game}`.
#[derive(Serialize)]
struct FingerprintsRequest<'a> {
    fingerprints: &'a [u32],
}

const API_BASE_URL: &str = "https://api.curseforge.com";

const MAX_CONCURRENT_REQUESTS: usize = 4;
const CACHE_TTL: Duration = Duration::from_secs(120);
const CACHE_CAPACITY: usize = 256;
const MAX_PAGE_SIZE: u64 = 50;
/// The API serves no result past this position: `index + pageSize <= 10000`.
pub(crate) const MAX_RESULT_WINDOW: u64 = 10_000;
const MAX_FILE_PAGES: u64 = 8;

/// How failed requests are retried.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RetryPolicy {
    pub attempts: u32,
    pub base_delay: Duration,
    pub max_retry_after: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            attempts: 4,
            base_delay: Duration::from_millis(500),
            max_retry_after: Duration::from_secs(15),
        }
    }
}

/// Values that were read a short while ago, up to a fixed number of them.
struct TtlCache<K, V> {
    entries: Mutex<HashMap<K, (Instant, V)>>,
}

impl<K: Eq + Hash, V: Clone> TtlCache<K, V> {
    fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn get(&self, key: &K) -> Option<V> {
        let mut entries = self.entries.lock();
        match entries.get(key) {
            Some((stored, value)) if stored.elapsed() < CACHE_TTL => {
                Some(value.clone())
            }
            Some(_) => {
                entries.remove(key);
                None
            }
            None => None,
        }
    }

    fn insert(&self, key: K, value: V) {
        let mut entries = self.entries.lock();
        if entries.len() >= CACHE_CAPACITY {
            entries.retain(|_, (stored, _)| stored.elapsed() < CACHE_TTL);
        }
        if entries.len() >= CACHE_CAPACITY {
            entries.clear();
        }
        entries.insert(key, (Instant::now(), value));
    }

    /// The values of `keys` that are cached, and the keys that are not.
    fn split(&self, keys: &[K]) -> (Vec<V>, Vec<K>)
    where
        K: Copy,
    {
        let mut found = Vec::new();
        let mut missing = Vec::new();
        for key in keys {
            match self.get(key) {
                Some(value) => found.push(value),
                None => missing.push(*key),
            }
        }
        (found, missing)
    }
}

/// Why a request did not give an answer.
enum Failure {
    Fatal(crate::Error),
    Retry {
        error: crate::Error,
        retry_after: Option<Duration>,
    },
}

pub(crate) struct CurseForgeClient {
    http: reqwest::Client,
    base_url: String,
    key: Option<ApiKey>,
    retry: RetryPolicy,
    limiter: Semaphore,
    responses: TtlCache<String, Bytes>,
    mods: TtlCache<u32, Mod>,
    files: TtlCache<u32, File>,
}

impl fmt::Debug for CurseForgeClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CurseForgeClient")
            .field("base_url", &self.base_url)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

static SHARED: LazyLock<Option<Arc<CurseForgeClient>>> = LazyLock::new(|| {
    let client = match Access::from_build()? {
        Access::Proxy(url) => {
            CurseForgeClient::proxied(&url, true, RetryPolicy::default())
        }
        Access::Key(key) => CurseForgeClient::new(
            API_BASE_URL,
            key,
            true,
            RetryPolicy::default(),
        ),
    };
    client.ok().map(Arc::new)
});

/// The client of this build, or [`ErrorKind::CurseForgeUnavailable`] when the
/// build has neither a proxy nor a key.
pub(crate) fn shared() -> crate::Result<Arc<CurseForgeClient>> {
    SHARED
        .clone()
        .ok_or_else(|| ErrorKind::CurseForgeUnavailable.into())
}

/// What a search asks for.
#[derive(Debug, Clone, Default)]
pub(crate) struct SearchParams {
    pub class_id: u32,
    pub query: Option<String>,
    pub category_ids: Vec<u32>,
    pub game_versions: Vec<String>,
    pub loader_types: Vec<u8>,
    pub sort_field: u8,
    pub ascending: bool,
    pub index: u64,
    pub page_size: u64,
}

impl CurseForgeClient {
    /// A client that sends `key` to the CurseForge API at `base_url`.
    pub(crate) fn new(
        base_url: &str,
        key: ApiKey,
        https_only: bool,
        retry: RetryPolicy,
    ) -> crate::Result<Self> {
        Self::build(base_url, Some(key), https_only, retry)
    }

    /// A client for the proxy worker at `base_url`, which adds the key.
    pub(crate) fn proxied(
        base_url: &str,
        https_only: bool,
        retry: RetryPolicy,
    ) -> crate::Result<Self> {
        Self::build(base_url, None, https_only, retry)
    }

    fn build(
        base_url: &str,
        key: Option<ApiKey>,
        https_only: bool,
        retry: RetryPolicy,
    ) -> crate::Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(45))
            .redirect(reqwest::redirect::Policy::none())
            .https_only(https_only)
            .user_agent(concat!(
                "monolith-launcher/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|_| {
                ErrorKind::CurseForgeRequest(
                    "the HTTP client could not be created".to_owned(),
                )
            })?;
        Ok(Self {
            http,
            base_url: base_url.trim_end_matches('/').to_owned(),
            key,
            retry,
            limiter: Semaphore::new(MAX_CONCURRENT_REQUESTS),
            responses: TtlCache::new(),
            mods: TtlCache::new(),
            files: TtlCache::new(),
        })
    }

    fn cache_key(path: &str, query: &[(&str, String)]) -> String {
        let mut query: Vec<_> = query.iter().collect();
        query.sort();
        let query = query
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("&");
        format!("{path}?{query}")
    }

    fn delay(&self, attempt: u32, retry_after: Option<Duration>) -> Duration {
        let backoff = self.retry.base_delay * 2_u32.saturating_pow(attempt);
        let jitter =
            Duration::from_millis(u64::from(rand::random::<u8>() % 100));
        retry_after.map_or(backoff, |wait| wait.min(self.retry.max_retry_after))
            + jitter
    }

    fn describe(&self, text: &str) -> String {
        self.key
            .as_ref()
            .map_or_else(|| text.to_owned(), |key| key.redact(text))
    }

    /// One request. It holds a slot of the limiter only while it runs.
    async fn send_once(
        &self,
        method: &Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&[u8]>,
        what: &str,
    ) -> Result<Bytes, Failure> {
        let _permit = self.limiter.acquire().await.map_err(|_| {
            Failure::Fatal(
                ErrorKind::CurseForgeRequest(
                    "the client was closed".to_owned(),
                )
                .into(),
            )
        })?;
        let mut request = self
            .http
            .request(method.clone(), format!("{}{path}", self.base_url))
            .header(header::ACCEPT, "application/json")
            .query(query);
        if let Some(key) = &self.key {
            request = request.header("x-api-key", key.expose());
        }
        if let Some(body) = body {
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.to_vec());
        }
        let response =
            request.send().await.map_err(|error| Failure::Retry {
                error: ErrorKind::CurseForgeRequest(
                    self.describe(&error.without_url().to_string()),
                )
                .into(),
                retry_after: None,
            })?;
        let status = response.status();
        if status.is_success() {
            return response.bytes().await.map_err(|error| {
                Failure::Fatal(
                    ErrorKind::CurseForgeRequest(
                        self.describe(&error.without_url().to_string()),
                    )
                    .into(),
                )
            });
        }
        match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                Err(Failure::Fatal(ErrorKind::CurseForgeKeyRejected.into()))
            }
            StatusCode::NOT_FOUND => Err(Failure::Fatal(
                ErrorKind::CurseForgeNotFound(what.to_owned()).into(),
            )),
            StatusCode::TOO_MANY_REQUESTS => Err(Failure::Retry {
                error: ErrorKind::CurseForgeRateLimited.into(),
                retry_after: response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().parse::<u64>().ok())
                    .map(Duration::from_secs),
            }),
            status if status.is_server_error() => Err(Failure::Retry {
                error: ErrorKind::CurseForgeRequest(format!(
                    "the service answered with status {}",
                    status.as_u16()
                ))
                .into(),
                retry_after: None,
            }),
            status => Err(Failure::Fatal(
                ErrorKind::CurseForgeRequest(format!(
                    "the service answered with status {}",
                    status.as_u16()
                ))
                .into(),
            )),
        }
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&[u8]>,
        what: &str,
    ) -> crate::Result<Bytes> {
        let attempts = self.retry.attempts.max(1);
        let mut attempt = 0;
        loop {
            match self.send_once(&method, path, query, body, what).await {
                Ok(bytes) => return Ok(bytes),
                Err(Failure::Fatal(error)) => return Err(error),
                Err(Failure::Retry { error, retry_after }) => {
                    attempt += 1;
                    if attempt >= attempts {
                        return Err(error);
                    }
                    tokio::time::sleep(self.delay(attempt - 1, retry_after))
                        .await;
                }
            }
        }
    }

    fn parse<T: DeserializeOwned>(&self, body: &Bytes) -> crate::Result<T> {
        serde_json::from_slice(body).map_err(|_| {
            ErrorKind::CurseForgeRequest(
                "the service sent an unexpected response".to_owned(),
            )
            .into()
        })
    }

    async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
        what: &str,
    ) -> crate::Result<T> {
        let key = Self::cache_key(path, query);
        if let Some(body) = self.responses.get(&key) {
            return self.parse(&body);
        }
        let body = self.send(Method::GET, path, query, None, what).await?;
        let parsed = self.parse(&body)?;
        self.responses.insert(key, body);
        Ok(parsed)
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
        what: &str,
    ) -> crate::Result<T> {
        let body = serde_json::to_vec(body)?;
        let response = self
            .send(Method::POST, path, &[], Some(&body), what)
            .await?;
        self.parse(&response)
    }

    /// One page of search results, and how many there are in all.
    pub(crate) async fn search(
        &self,
        params: &SearchParams,
    ) -> crate::Result<(Vec<Mod>, Pagination)> {
        let page_size = params.page_size.clamp(1, MAX_PAGE_SIZE);
        let index = params
            .index
            .min(MAX_RESULT_WINDOW.saturating_sub(page_size));
        let mut query = vec![
            ("gameId", MINECRAFT_GAME_ID.to_string()),
            ("classId", params.class_id.to_string()),
            ("sortField", params.sort_field.to_string()),
            (
                "sortOrder",
                if params.ascending { "asc" } else { "desc" }.to_owned(),
            ),
            ("index", index.to_string()),
            ("pageSize", page_size.to_string()),
        ];
        if let Some(text) = params.query.as_deref().map(str::trim)
            && !text.is_empty()
        {
            query.push(("searchFilter", text.to_owned()));
        }
        match params.category_ids.as_slice() {
            [] => {}
            [one] => query.push(("categoryId", one.to_string())),
            many => query.push(("categoryIds", json_array(many))),
        }
        match params.game_versions.as_slice() {
            [] => {}
            [one] => query.push(("gameVersion", one.clone())),
            many => query.push(("gameVersions", json_array(many))),
        }
        if !params.game_versions.is_empty() {
            match params.loader_types.as_slice() {
                [] => {}
                [one] => query.push(("modLoaderType", one.to_string())),
                many => query.push(("modLoaderTypes", json_array(many))),
            }
        }
        let envelope: Envelope<Vec<Mod>> =
            self.get("/v1/mods/search", &query, "the search").await?;
        Ok((envelope.data, envelope.pagination.unwrap_or_default()))
    }

    pub(crate) async fn get_mod(&self, mod_id: u32) -> crate::Result<Mod> {
        if let Some(project) = self.mods.get(&mod_id) {
            return Ok(project);
        }
        let body = self
            .send(
                Method::GET,
                &format!("/v1/mods/{mod_id}"),
                &[],
                None,
                &format!("project {mod_id}"),
            )
            .await?;
        let envelope: Envelope<Mod> = self.parse(&body)?;
        self.mods.insert(mod_id, envelope.data.clone());
        Ok(envelope.data)
    }

    pub(crate) async fn get_mods(
        &self,
        mod_ids: &[u32],
    ) -> crate::Result<Vec<Mod>> {
        let (mut found, missing) = self.mods.split(mod_ids);
        if !missing.is_empty() {
            let envelope: Envelope<Vec<Mod>> = self
                .post(
                    "/v1/mods",
                    &ModsRequest {
                        mod_ids: &missing,
                        filter_pc_only: false,
                    },
                    "the projects",
                )
                .await?;
            for project in envelope.data {
                self.mods.insert(project.id, project.clone());
                found.push(project);
            }
        }
        Ok(found)
    }

    /// The files of a mod, newest first, for one game version when given.
    /// Mods with a very long history are cut off after a few pages.
    pub(crate) async fn get_files(
        &self,
        mod_id: u32,
        game_version: Option<&str>,
    ) -> crate::Result<Vec<File>> {
        let mut files = Vec::new();
        let mut index = 0_u64;
        for _ in 0..MAX_FILE_PAGES {
            let mut query = vec![
                ("index", index.to_string()),
                ("pageSize", MAX_PAGE_SIZE.to_string()),
            ];
            if let Some(game_version) = game_version {
                query.push(("gameVersion", game_version.to_owned()));
            }
            let envelope: Envelope<Vec<File>> = self
                .get(
                    &format!("/v1/mods/{mod_id}/files"),
                    &query,
                    &format!("the files of project {mod_id}"),
                )
                .await?;
            let received = envelope.data.len() as u64;
            files.extend(envelope.data);
            let total = envelope.pagination.map_or(0, |page| page.total_count);
            index += received;
            if received == 0
                || index >= total
                || index + MAX_PAGE_SIZE > MAX_RESULT_WINDOW
            {
                break;
            }
        }
        Ok(files)
    }

    pub(crate) async fn get_files_by_ids(
        &self,
        file_ids: &[u32],
    ) -> crate::Result<Vec<File>> {
        let (mut found, missing) = self.files.split(file_ids);
        if !missing.is_empty() {
            let envelope: Envelope<Vec<File>> = self
                .post(
                    "/v1/mods/files",
                    &FilesRequest { file_ids: &missing },
                    "the files",
                )
                .await?;
            for file in envelope.data {
                self.files.insert(file.id, file.clone());
                found.push(file);
            }
        }
        Ok(found)
    }

    /// The download address the API gives for a file whose listing has none.
    pub(crate) async fn download_url(
        &self,
        mod_id: u32,
        file_id: u32,
    ) -> crate::Result<String> {
        let envelope: Envelope<String> = self
            .get(
                &format!("/v1/mods/{mod_id}/files/{file_id}/download-url"),
                &[],
                &format!("the download of file {file_id}"),
            )
            .await?;
        Ok(envelope.data)
    }

    /// The description of a project, as HTML.
    pub(crate) async fn description(
        &self,
        mod_id: u32,
    ) -> crate::Result<String> {
        let envelope: Envelope<String> = self
            .get(
                &format!("/v1/mods/{mod_id}/description"),
                &[],
                &format!("the description of project {mod_id}"),
            )
            .await?;
        Ok(envelope.data)
    }

    /// The categories of a class of content.
    pub(crate) async fn categories(
        &self,
        class_id: u32,
    ) -> crate::Result<Vec<Category>> {
        let envelope: Envelope<Vec<Category>> = self
            .get(
                "/v1/categories",
                &[
                    ("gameId", MINECRAFT_GAME_ID.to_string()),
                    ("classId", class_id.to_string()),
                ],
                "the categories",
            )
            .await?;
        Ok(envelope.data)
    }

    /// The files CurseForge knows by their fingerprints.
    pub(crate) async fn fingerprint_matches(
        &self,
        fingerprints: &[u32],
    ) -> crate::Result<FingerprintMatches> {
        if fingerprints.is_empty() {
            return Ok(FingerprintMatches::default());
        }
        let envelope: Envelope<FingerprintMatches> = self
            .post(
                &format!("/v1/fingerprints/{MINECRAFT_GAME_ID}"),
                &FingerprintsRequest { fingerprints },
                "the fingerprints",
            )
            .await?;
        Ok(envelope.data)
    }
}

fn json_array<T: Serialize>(values: &[T]) -> String {
    serde_json::to_string(values).unwrap_or_else(|_| "[]".to_owned())
}
