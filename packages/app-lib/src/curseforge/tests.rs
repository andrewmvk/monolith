use super::client::{CurseForgeClient, RetryPolicy, SearchParams};
use super::download::{
    self, ALLOWED_DOWNLOAD_HOSTS, download_from, is_allowed_download_url,
};
use super::key::ApiKey;
use super::model::File;
use super::provider::CurseForgeProvider;
use super::*;
use crate::ErrorKind;
use modrinth_content_management::{
    ContentType, ResolutionPreferences, ResolveContentRequest, VersionType,
    resolve_content,
};
use parking_lot::Mutex;
use sha2::Digest;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const TEST_KEY: &str = "TESTKEY-0123456789abcdef";

#[derive(Debug, Clone)]
struct Recorded {
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn json(status: u16, body: &str) -> Self {
        Self {
            status,
            headers: vec![(
                "content-type".to_owned(),
                "application/json".to_owned(),
            )],
            body: body.as_bytes().to_vec(),
        }
    }

    fn bytes(body: &[u8]) -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: body.to_vec(),
        }
    }
}

struct Mock {
    address: SocketAddr,
    requests: Arc<Mutex<Vec<Recorded>>>,
}

impl Mock {
    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    fn count(&self) -> usize {
        self.requests.lock().len()
    }
}

async fn serve(
    handler: impl Fn(&Recorded) -> Reply + Send + Sync + 'static,
) -> Mock {
    crate::install_crypto_provider();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let handler = Arc::new(handler);
    let log = requests.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let handler = handler.clone();
            let log = log.clone();
            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0_u8; 4096];
                let header_end = loop {
                    let read = stream.read(&mut chunk).await.unwrap_or(0);
                    if read == 0 {
                        return;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                    if let Some(position) = buffer
                        .windows(4)
                        .position(|window| window == b"\r\n\r\n")
                    {
                        break position + 4;
                    }
                };
                let head =
                    String::from_utf8_lossy(&buffer[..header_end]).to_string();
                let mut lines = head.lines();
                let request_line = lines.next().unwrap_or_default();
                let path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                let headers: HashMap<String, String> = lines
                    .filter_map(|line| line.split_once(':'))
                    .map(|(name, value)| {
                        (
                            name.trim().to_ascii_lowercase(),
                            value.trim().to_owned(),
                        )
                    })
                    .collect();
                let length: usize = headers
                    .get("content-length")
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0);
                while buffer.len() < header_end + length {
                    let read = stream.read(&mut chunk).await.unwrap_or(0);
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                }
                let body =
                    String::from_utf8_lossy(&buffer[header_end..]).to_string();
                let recorded = Recorded {
                    path,
                    headers,
                    body,
                };
                let reply = handler(&recorded);
                log.lock().push(recorded);
                let mut response = format!(
                    "HTTP/1.1 {} Status\r\ncontent-length: {}\r\nconnection: close\r\n",
                    reply.status,
                    reply.body.len()
                );
                for (name, value) in &reply.headers {
                    let _ = write!(response, "{name}: {value}\r\n");
                }
                response.push_str("\r\n");
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.write_all(&reply.body).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    Mock { address, requests }
}

fn fast_retry() -> RetryPolicy {
    RetryPolicy {
        attempts: 3,
        base_delay: Duration::from_millis(1),
        max_retry_after: Duration::from_millis(5),
    }
}

fn client(base_url: &str) -> CurseForgeClient {
    crate::install_crypto_provider();
    CurseForgeClient::new(
        base_url,
        ApiKey::new(TEST_KEY).unwrap(),
        false,
        fast_retry(),
    )
    .unwrap()
}

#[test]
fn the_class_ids_and_names_round_trip() {
    for kind in ProjectKind::ALL {
        assert_eq!(ProjectKind::from_class_id(kind.class_id()), Some(kind));
        assert_eq!(ProjectKind::from_name(kind.name()), Some(kind));
    }
    assert_eq!(ProjectKind::Mod.class_id(), 6);
    assert_eq!(ProjectKind::Modpack.class_id(), 4471);
    assert_eq!(ProjectKind::ResourcePack.class_id(), 12);
    assert_eq!(ProjectKind::Shader.class_id(), 6552);
    assert_eq!(ProjectKind::DataPack.class_id(), 6945);
    assert_eq!(ProjectKind::Plugin.class_id(), 5);
}

#[test]
fn ids_carry_a_prefix_that_tells_the_source() {
    assert_eq!(prefixed_id(123), "cf:123");
    assert_eq!(parse_id("cf:123"), Some(123));
    assert_eq!(parse_id("AABBCCDD"), None);
    assert_eq!(parse_id("cf:abc"), None);
    assert!(is_curseforge_id("cf:9"));
    assert!(!is_curseforge_id("P7dR8mSH"));
    assert!(require_id("P7dR8mSH").is_err());
}

#[test]
fn an_empty_key_is_no_key() {
    assert!(ApiKey::new("").is_none());
    assert!(ApiKey::new("   ").is_none());
    assert!(ApiKey::new(" abc ").is_some());
}

#[test]
fn the_client_never_shows_its_key() {
    let client = client("http://127.0.0.1:9");
    let shown = format!("{client:?} {client:#?}");
    assert!(!shown.contains(TEST_KEY));
    assert!(shown.contains("redacted"));
    let key = ApiKey::new(TEST_KEY).unwrap();
    assert!(!format!("{key:?}").contains(TEST_KEY));
    assert_eq!(key.redact(&format!("a {TEST_KEY} b")), "a <redacted> b");
}

#[tokio::test]
async fn error_messages_never_contain_the_key() {
    let mock = serve(|request| {
        let echoed = request
            .headers
            .get("x-api-key")
            .cloned()
            .unwrap_or_default();
        match request.path.as_str() {
            path if path.starts_with("/v1/mods/1") => {
                Reply::json(403, &format!(r#"{{"error":"{echoed}"}}"#))
            }
            path if path.starts_with("/v1/mods/2") => {
                Reply::json(500, &format!(r#"{{"error":"{echoed}"}}"#))
            }
            path if path.starts_with("/v1/mods/3") => {
                Reply::json(400, &format!(r#"{{"error":"{echoed}"}}"#))
            }
            path if path.starts_with("/v1/mods/4") => {
                Reply::json(200, &format!("not json {echoed}"))
            }
            _ => Reply::json(429, &format!(r#"{{"error":"{echoed}"}}"#)),
        }
    })
    .await;
    let client = client(&mock.url());

    for mod_id in [1, 2, 3, 4, 5] {
        let error = client.get_mod(mod_id).await.unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(TEST_KEY), "{shown}");
    }
    let unreachable = self::client("http://127.0.0.1:1");
    let error = unreachable.get_mod(1).await.unwrap_err();
    assert!(!format!("{error} {error:?}").contains(TEST_KEY));
}

#[tokio::test]
async fn statuses_map_to_specific_errors() {
    let mock = serve(|request| match request.path.as_str() {
        "/v1/mods/401" => Reply::json(401, "{}"),
        "/v1/mods/404" => Reply::json(404, "{}"),
        "/v1/mods/429" => Reply::json(429, "{}"),
        _ => Reply::json(503, "{}"),
    })
    .await;
    let client = client(&mock.url());
    let kind = |error: crate::Error| error.downcast::<ErrorKind>().unwrap();
    assert!(matches!(
        kind(client.get_mod(401).await.unwrap_err()),
        ErrorKind::CurseForgeKeyRejected
    ));
    assert!(matches!(
        kind(client.get_mod(404).await.unwrap_err()),
        ErrorKind::CurseForgeNotFound(_)
    ));
    assert!(matches!(
        kind(client.get_mod(429).await.unwrap_err()),
        ErrorKind::CurseForgeRateLimited
    ));
    assert!(matches!(
        kind(client.get_mod(500).await.unwrap_err()),
        ErrorKind::CurseForgeRequest(_)
    ));
}

#[tokio::test]
async fn limited_requests_are_retried() {
    let attempts = Arc::new(Mutex::new(0));
    let counter = attempts.clone();
    let mock = serve(move |_| {
        let mut attempts = counter.lock();
        *attempts += 1;
        if *attempts < 3 {
            Reply {
                status: 429,
                headers: vec![("retry-after".to_owned(), "0".to_owned())],
                body: b"{}".to_vec(),
            }
        } else {
            Reply::json(200, r#"{"data":{"id":7,"name":"Seven"}}"#)
        }
    })
    .await;
    let project = client(&mock.url()).get_mod(7).await.unwrap();
    assert_eq!(project.name, "Seven");
    assert_eq!(mock.count(), 3);
}

#[tokio::test]
async fn the_key_is_never_sent_to_another_host_by_a_redirect() {
    let elsewhere = serve(|_| Reply::json(200, r#"{"data":{"id":1}}"#)).await;
    let target = format!("{}/stolen", elsewhere.url());
    let first = serve(move |_| Reply {
        status: 302,
        headers: vec![("location".to_owned(), target.clone())],
        body: Vec::new(),
    })
    .await;

    let result = client(&first.url()).get_mod(1).await;

    assert!(result.is_err());
    assert_eq!(first.count(), 1);
    assert_eq!(elsewhere.count(), 0);
}

#[tokio::test]
async fn requests_carry_the_key_in_the_header_only() {
    let mock = serve(|_| Reply::json(200, r#"{"data":{"id":7}}"#)).await;
    client(&mock.url()).get_mod(7).await.unwrap();
    let requests = mock.requests.lock();
    assert_eq!(requests[0].headers["x-api-key"], TEST_KEY);
    assert!(!requests[0].path.contains(TEST_KEY));
    assert!(!requests[0].body.contains(TEST_KEY));
}

#[tokio::test]
async fn a_proxied_client_sends_no_key_and_still_reads_answers() {
    let mock = serve(|request| match request.path.as_str() {
        "/v1/mods/7" => Reply::json(200, r#"{"data":{"id":7,"name":"Seven"}}"#),
        _ => Reply::json(403, r#"{"error":"nope"}"#),
    })
    .await;
    let proxied =
        CurseForgeClient::proxied(&mock.url(), false, fast_retry()).unwrap();

    assert_eq!(proxied.get_mod(7).await.unwrap().name, "Seven");
    assert!(!mock.requests.lock()[0].headers.contains_key("x-api-key"));

    let error = proxied.get_mod(8).await.unwrap_err();
    assert!(matches!(
        error.downcast::<ErrorKind>().unwrap(),
        ErrorKind::CurseForgeKeyRejected
    ));
    assert!(format!("{proxied:?}").contains("key: None"));
}

#[tokio::test]
async fn identical_reads_are_answered_from_memory() {
    let mock = serve(|_| Reply::json(200, r#"{"data":{"id":7}}"#)).await;
    let client = client(&mock.url());
    client.get_mod(7).await.unwrap();
    client.get_mod(7).await.unwrap();
    assert_eq!(mock.count(), 1);
}

fn query_of(path: &str) -> HashMap<String, String> {
    url::Url::parse(&format!("http://x{path}"))
        .unwrap()
        .query_pairs()
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect()
}

#[tokio::test]
async fn searches_are_clamped_to_the_pages_the_api_serves() {
    let mock = serve(|_| {
        Reply::json(
            200,
            r#"{"data":[{"id":1,"name":"A","classId":6}],"pagination":{"index":0,"pageSize":50,"resultCount":1,"totalCount":1}}"#,
        )
    })
    .await;
    let client = client(&mock.url());
    let (hits, page) = client
        .search(&SearchParams {
            class_id: ProjectKind::Mod.class_id(),
            query: Some(" sodium ".to_owned()),
            category_ids: vec![406],
            game_versions: vec!["1.20.1".to_owned()],
            loader_types: vec![4],
            sort_field: 6,
            ascending: false,
            index: 9_990,
            page_size: 100,
        })
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(page.total_count, 1);

    let query = query_of(&mock.requests.lock()[0].path);
    assert_eq!(query["gameId"], "432");
    assert_eq!(query["classId"], "6");
    assert_eq!(query["searchFilter"], "sodium");
    assert_eq!(query["categoryId"], "406");
    assert_eq!(query["gameVersion"], "1.20.1");
    assert_eq!(query["modLoaderType"], "4");
    assert_eq!(query["sortField"], "6");
    assert_eq!(query["sortOrder"], "desc");
    assert_eq!(query["pageSize"], "50");
    assert_eq!(query["index"], "9950");
}

#[tokio::test]
async fn the_loader_is_only_sent_with_a_game_version() {
    let mock = serve(|_| Reply::json(200, r#"{"data":[]}"#)).await;
    client(&mock.url())
        .search(&SearchParams {
            class_id: 6,
            loader_types: vec![4],
            page_size: 20,
            ..SearchParams::default()
        })
        .await
        .unwrap();
    let query = query_of(&mock.requests.lock()[0].path);
    assert!(!query.contains_key("modLoaderType"));
    assert!(!query.contains_key("modLoaderTypes"));
}

#[tokio::test]
async fn files_are_read_page_by_page() {
    let mock = serve(|request| {
        let query = query_of(&request.path);
        match query["index"].as_str() {
            "0" => Reply::json(
                200,
                &format!(
                    r#"{{"data":[{}],"pagination":{{"index":0,"pageSize":50,"resultCount":50,"totalCount":51}}}}"#,
                    (1..=50)
                        .map(|id| format!(r#"{{"id":{id},"modId":9}}"#))
                        .collect::<Vec<_>>()
                        .join(",")
                ),
            ),
            _ => Reply::json(
                200,
                r#"{"data":[{"id":51,"modId":9}],"pagination":{"index":50,"pageSize":50,"resultCount":1,"totalCount":51}}"#,
            ),
        }
    })
    .await;
    let files = client(&mock.url())
        .get_files(9, Some("1.20.1"))
        .await
        .unwrap();
    assert_eq!(files.len(), 51);
    assert_eq!(mock.count(), 2);
    assert_eq!(
        query_of(&mock.requests.lock()[0].path)["gameVersion"],
        "1.20.1"
    );
}

fn file(body: &[u8]) -> File {
    let sha1 = sha1_smol::Sha1::from(body).digest().to_string();
    serde_json::from_value(serde_json::json!({
        "id": 5, "modId": 9, "fileName": "a.jar", "fileLength": body.len(),
        "hashes": [{"value": sha1, "algo": 1}],
    }))
    .unwrap()
}

#[test]
fn only_curseforge_hosts_over_https_may_be_downloaded_from() {
    for host in ALLOWED_DOWNLOAD_HOSTS {
        let url =
            url::Url::parse(&format!("https://{host}/files/1/a.jar")).unwrap();
        assert!(is_allowed_download_url(&url));
        let plain = url::Url::parse(&format!("http://{host}/a.jar")).unwrap();
        assert!(!is_allowed_download_url(&plain));
    }
    for other in [
        "https://example.com/a.jar",
        "https://forgecdn.net.evil.com/a.jar",
        "https://edge.forgecdn.net.evil.com/a.jar",
        "https://cdn.modrinth.com/a.jar",
    ] {
        assert!(!is_allowed_download_url(&url::Url::parse(other).unwrap()));
    }
}

#[tokio::test]
async fn a_download_is_checked_against_its_hash_and_carries_no_key() {
    let body = b"jar bytes".to_vec();
    let expected = body.clone();
    let mock = serve(move |_| Reply::bytes(&expected)).await;
    let url = format!("{}/files/a.jar", mock.url());

    let downloaded =
        download_from(&download::test_client(), &url, &file(&body), None)
            .await
            .unwrap();

    assert_eq!(std::fs::read(&downloaded.path).unwrap(), body);
    assert_eq!(downloaded.size, body.len() as u64);
    assert_eq!(
        downloaded.sha1,
        sha1_smol::Sha1::from(&body[..]).digest().to_string()
    );
    assert_eq!(downloaded.sha512.len(), sha2::Sha512::output_size() * 2);
    let requests = mock.requests.lock();
    assert!(!requests[0].headers.contains_key("x-api-key"));
}

#[tokio::test]
async fn a_download_that_does_not_match_its_hash_is_refused() {
    let mock = serve(|_| Reply::bytes(b"something else")).await;
    let url = format!("{}/files/a.jar", mock.url());

    let error = download_from(
        &download::test_client(),
        &url,
        &file(b"jar bytes"),
        None,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::CurseForgeChecksum { .. })
    ));
}

#[tokio::test]
async fn a_download_that_fails_on_the_server_is_tried_again() {
    let body = b"jar bytes".to_vec();
    let served = body.clone();
    let attempts = Arc::new(Mutex::new(0));
    let counter = attempts.clone();
    let mock = serve(move |_| {
        let mut attempts = counter.lock();
        *attempts += 1;
        if *attempts < 3 {
            Reply::json(503, "{}")
        } else {
            Reply::bytes(&served)
        }
    })
    .await;
    let url = format!("{}/files/a.jar", mock.url());

    let downloaded =
        download_from(&download::test_client(), &url, &file(&body), None)
            .await
            .unwrap();

    assert_eq!(std::fs::read(&downloaded.path).unwrap(), body);
    assert_eq!(mock.count(), 3);
}

#[tokio::test]
async fn a_download_that_is_refused_is_not_tried_again() {
    let mock = serve(|_| Reply::json(404, "{}")).await;
    let url = format!("{}/files/a.jar", mock.url());

    let error = download_from(
        &download::test_client(),
        &url,
        &file(b"jar bytes"),
        None,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::CurseForgeRequest(_))
    ));
    assert_eq!(mock.count(), 1);
}

#[tokio::test]
async fn an_address_lookup_that_fails_is_not_a_manual_download() {
    let mock = serve(|_| Reply::json(500, "{}")).await;
    let client = client(&mock.url());
    let project: super::model::Mod =
        serde_json::from_value(serde_json::json!({"id": 9})).unwrap();
    let locked: File = serde_json::from_value(serde_json::json!({
        "id": 5, "modId": 9, "downloadUrl": null
    }))
    .unwrap();

    let error = download::download(&client, &locked, &project, None)
        .await
        .unwrap_err();

    assert!(matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::CurseForgeRequest(_))
    ));
}

#[tokio::test]
async fn a_file_without_a_download_address_needs_a_manual_download() {
    let mock = serve(|request| {
        if request.path.contains("download-url") {
            Reply::json(403, "{}")
        } else {
            Reply::json(
                200,
                r#"{"data":{"id":9,"name":"Locked","slug":"locked","classId":6,"links":{"websiteUrl":"https://www.curseforge.com/minecraft/mc-mods/locked"}}}"#,
            )
        }
    })
    .await;
    let client = client(&mock.url());
    let project = client.get_mod(9).await.unwrap();
    let locked: File = serde_json::from_value(serde_json::json!({
        "id": 5, "modId": 9, "downloadUrl": null
    }))
    .unwrap();

    let error = download::download(&client, &locked, &project, None)
        .await
        .unwrap_err();

    let message = error.to_string();
    assert!(message.contains("manual download"));
    assert!(message.contains("Locked"));
    assert!(message.contains(
        "https://www.curseforge.com/minecraft/mc-mods/locked/files/5"
    ));
}

#[tokio::test]
async fn a_download_address_outside_curseforge_is_refused() {
    let mock = serve(|_| Reply::json(200, "{}")).await;
    let client = client(&mock.url());
    let project: super::model::Mod =
        serde_json::from_value(serde_json::json!({"id": 9})).unwrap();
    let elsewhere: File = serde_json::from_value(serde_json::json!({
        "id": 5, "modId": 9, "downloadUrl": "https://example.com/a.jar"
    }))
    .unwrap();

    let error = download::download(&client, &elsewhere, &project, None)
        .await
        .unwrap_err();

    assert!(error.to_string().contains("not one of its hosts"));
    assert_eq!(mock.count(), 0);
}

async fn catalog() -> Mock {
    let files = |mod_id: u32| match mod_id {
        100 => {
            r#"[
            {"id":1002,"modId":100,"fileDate":"2024-03-02T00:00:00Z","releaseType":1,
             "gameVersions":["1.20.1","Fabric"],
             "dependencies":[{"modId":200,"relationType":3},{"modId":300,"relationType":2}]},
            {"id":1001,"modId":100,"fileDate":"2024-03-01T00:00:00Z","releaseType":1,
             "gameVersions":["1.20.1","Forge"],"dependencies":[]}
        ]"#
        }
        200 => {
            r#"[
            {"id":2002,"modId":200,"fileDate":"2024-02-02T00:00:00Z","releaseType":3,
             "gameVersions":["1.20.1","Fabric"],"dependencies":[]},
            {"id":2001,"modId":200,"fileDate":"2024-02-01T00:00:00Z","releaseType":1,
             "gameVersions":["1.20.1","Fabric"],"dependencies":[]}
        ]"#
        }
        _ => "[]",
    };
    let handle = move |request: &Recorded| -> Reply {
        let path = request.path.split('?').next().unwrap();
        if let Some(rest) = path.strip_prefix("/v1/mods/")
            && let Some(id) = rest.strip_suffix("/files")
        {
            let body = files(id.parse().unwrap());
            return Reply::json(200, &format!(r#"{{"data":{body}}}"#));
        }
        if path == "/v1/mods/files" {
            let wanted: serde_json::Value =
                serde_json::from_str(&request.body).unwrap();
            let id = wanted["fileIds"][0].as_u64().unwrap();
            let mod_id = id / 10;
            let body = files(mod_id as u32);
            let all: Vec<serde_json::Value> =
                serde_json::from_str(body).unwrap();
            let found: Vec<_> =
                all.into_iter().filter(|file| file["id"] == id).collect();
            return Reply::json(
                200,
                &serde_json::json!({"data": found}).to_string(),
            );
        }
        if let Some(id) = path.strip_prefix("/v1/mods/") {
            return Reply::json(
                200,
                &format!(
                    r#"{{"data":{{"id":{id},"name":"Mod {id}","classId":6}}}}"#
                ),
            );
        }
        Reply::json(404, "{}")
    };
    serve(handle).await
}

fn request(project: &str, file: Option<&str>) -> ResolveContentRequest {
    ResolveContentRequest {
        project_id: project.to_owned(),
        version_id: file.map(str::to_owned),
        content_type: ContentType::Mod,
        selected: ResolutionPreferences::default(),
        target: ResolutionPreferences {
            game_versions: vec!["1.20.1".to_owned()],
            loaders: vec!["fabric".to_owned()],
        },
        existing_project_ids: Vec::new(),
        update_channel: Some(VersionType::Release),
    }
}

#[tokio::test]
async fn resolving_a_curseforge_mod_picks_its_loader_and_required_dependencies()
{
    let mock = catalog().await;
    let provider = CurseForgeProvider::new(
        Arc::new(client(&mock.url())),
        vec!["1.20.1".to_owned()],
    );

    let plan = resolve_content(provider, request("cf:100", None))
        .await
        .unwrap();

    assert_eq!(plan.primary.project_id, "cf:100");
    assert_eq!(plan.primary.version_id, "cf:1002");
    assert_eq!(plan.dependencies.len(), 1);
    assert_eq!(plan.dependencies[0].project_id, "cf:200");
    assert_eq!(plan.dependencies[0].version_id, "cf:2001");
}

#[tokio::test]
async fn a_chosen_file_is_resolved_with_its_dependencies() {
    let mock = catalog().await;
    let provider = CurseForgeProvider::new(
        Arc::new(client(&mock.url())),
        vec!["1.20.1".to_owned()],
    );

    let plan = resolve_content(provider, request("cf:100", Some("cf:1002")))
        .await
        .unwrap();

    assert_eq!(plan.primary.version_id, "cf:1002");
    assert_eq!(plan.dependencies[0].project_id, "cf:200");
}

#[test]
fn files_list_their_game_versions_and_loaders_separately() {
    let (versions, loaders) = convert::split_game_versions(&[
        "1.20.1".to_owned(),
        "1.20".to_owned(),
        "Fabric".to_owned(),
        "NeoForge".to_owned(),
        "Client".to_owned(),
        "Java 17".to_owned(),
    ]);
    assert_eq!(versions, vec!["1.20.1", "1.20"]);
    assert_eq!(loaders, vec!["fabric", "neoforge"]);
}

#[test]
fn files_without_a_loader_of_their_own_get_the_one_of_their_kind() {
    let pack: File = serde_json::from_value(serde_json::json!({
        "id": 1, "modId": 2, "gameVersions": ["1.20.1"]
    }))
    .unwrap();
    let (_, loaders) =
        convert::file_loaders(&pack, Some(ProjectKind::DataPack));
    assert_eq!(loaders, vec!["datapack"]);
    let (_, loaders) =
        convert::file_loaders(&pack, Some(ProjectKind::ResourcePack));
    assert_eq!(loaders, vec!["minecraft"]);
    let (_, loaders) = convert::file_loaders(&pack, Some(ProjectKind::Mod));
    assert!(loaders.is_empty());
}

#[test]
fn relation_types_map_to_dependency_types() {
    let file: File = serde_json::from_value(serde_json::json!({
        "id": 1, "modId": 2,
        "dependencies": [
            {"modId": 3, "relationType": 3},
            {"modId": 4, "relationType": 2},
            {"modId": 5, "relationType": 5},
            {"modId": 6, "relationType": 1},
            {"modId": 7, "relationType": 6}
        ]
    }))
    .unwrap();
    let version = convert::resolver_version(&file, None);
    let kinds: Vec<_> = version
        .dependencies
        .iter()
        .map(|dependency| dependency.dependency_type)
        .collect();
    use modrinth_content_management::DependencyType::*;
    assert_eq!(
        kinds,
        vec![Required, Optional, Incompatible, Embedded, Embedded]
    );
}

#[tokio::test]
async fn files_are_identified_by_their_fingerprints() {
    let mock = serve(|request| {
        let sent: serde_json::Value =
            serde_json::from_str(&request.body).unwrap();
        assert_eq!(request.path, "/v1/fingerprints/432");
        assert_eq!(sent["fingerprints"], serde_json::json!([111, 222]));
        Reply::json(
            200,
            r#"{"data":{"isCacheBuilt":true,"exactMatches":[
                {"id":100,"file":{"id":1002,"modId":100,"fileFingerprint":111,"gameVersions":["1.20.1"]},"latestFiles":[]}
            ],"unmatchedFingerprints":[222]}}"#,
        )
    })
    .await;

    let matches = client(&mock.url())
        .fingerprint_matches(&[111, 222])
        .await
        .unwrap();

    assert_eq!(matches.exact_matches.len(), 1);
    assert_eq!(matches.exact_matches[0].file.mod_id, 100);
    assert_eq!(matches.exact_matches[0].file.file_fingerprint, 111);
}

#[tokio::test]
async fn nothing_is_asked_when_there_is_nothing_to_identify() {
    let mock = serve(|_| Reply::json(200, "{}")).await;
    let client = client(&mock.url());
    assert!(
        client
            .fingerprint_matches(&[])
            .await
            .unwrap()
            .exact_matches
            .is_empty()
    );
    assert!(client.get_mods(&[]).await.unwrap().is_empty());
    assert_eq!(mock.count(), 0);
}

#[tokio::test]
async fn projects_and_files_are_read_once_in_a_short_while() {
    let mock = serve(|request| {
        if request.path == "/v1/mods" {
            Reply::json(200, r#"{"data":[{"id":7,"name":"Seven"}]}"#)
        } else {
            Reply::json(200, r#"{"data":[{"id":70,"modId":7}]}"#)
        }
    })
    .await;
    let client = client(&mock.url());
    assert_eq!(client.get_mods(&[7]).await.unwrap().len(), 1);
    assert_eq!(client.get_mods(&[7]).await.unwrap().len(), 1);
    assert_eq!(client.get_files_by_ids(&[70]).await.unwrap().len(), 1);
    assert_eq!(client.get_files_by_ids(&[70]).await.unwrap().len(), 1);
    assert_eq!(mock.count(), 2);
}

fn search_page(from: u64, count: u64, total: u64) -> String {
    let mods = (from + 1..=from + count)
        .map(|id| {
            let tags = match id % 5 {
                0 => r#"["Client","Fabric","1.20.1"]"#,
                1 => r#"["1.20.1","Server"]"#,
                2 => r#"["Client","Server","Forge"]"#,
                _ => r#"["Fabric","1.20.1"]"#,
            };
            format!(
                r#"{{"id":{id},"name":"M{id}","classId":6,"latestFiles":[{{"id":{id},"modId":{id},"gameVersions":{tags}}}]}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"data":[{mods}],"pagination":{{"index":{from},"pageSize":{count},"resultCount":{count},"totalCount":{total}}}}}"#
    )
}

fn environment_request(
    filter: crate::api::curseforge_content::EnvironmentFilter,
    offset: u64,
) -> crate::api::curseforge_content::CurseForgeSearchRequest {
    crate::api::curseforge_content::CurseForgeSearchRequest {
        project_type: "mod".to_owned(),
        query: None,
        category_ids: Vec::new(),
        game_versions: Vec::new(),
        loaders: Vec::new(),
        environment: Some(filter),
        sort: "downloads".to_owned(),
        offset,
        limit: 10,
    }
}

#[test]
fn the_environment_of_a_project_comes_from_the_tags_of_its_latest_files() {
    let project = |files: &str| -> model::Mod {
        serde_json::from_str(&format!(r#"{{"id":1,"latestFiles":{files}}}"#))
            .unwrap()
    };
    let tagged = |tags: &str| {
        convert::mod_environment(&project(&format!(
            r#"[{{"id":2,"modId":1,"gameVersions":{tags}}}]"#
        )))
    };
    use convert::ModEnvironment::{Both, Client, Server};
    assert_eq!(tagged(r#"["Client","Neoforge","26.3"]"#), Some(Client));
    assert_eq!(tagged(r#"["1.20.1","Forge","Server"]"#), Some(Server));
    assert_eq!(tagged(r#"["Client","Fabric","Server"]"#), Some(Both));
    assert_eq!(tagged(r#"["Fabric","1.20.1"]"#), None);
    let split = project(
        r#"[{"id":2,"modId":1,"gameVersions":["Client"]},{"id":3,"modId":1,"gameVersions":["Server"]}]"#,
    );
    assert_eq!(convert::mod_environment(&split), Some(Both));
    assert_eq!(convert::mod_environment(&project("[]")), None);
}

#[tokio::test]
async fn the_environment_narrows_the_page_that_was_read() {
    use crate::api::curseforge_content::{EnvironmentFilter, search_with};
    let mock = serve(|request| {
        let query = query_of(&request.path);
        let index: u64 = query["index"].parse().unwrap();
        let size: u64 = query["pageSize"].parse().unwrap();
        Reply::json(200, &search_page(index, size, 400))
    })
    .await;
    let client = client(&mock.url());

    let page =
        search_with(&client, environment_request(EnvironmentFilter::Client, 0))
            .await
            .unwrap();

    let ids: Vec<_> = page.hits.iter().map(|hit| hit.id.as_str()).collect();
    assert_eq!(ids, vec!["cf:2", "cf:5", "cf:7", "cf:10"]);
    assert_eq!(mock.count(), 1);
    assert_eq!(page.total_hits, 400);
}
