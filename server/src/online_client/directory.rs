use std::{
    collections::BTreeSet,
    ffi::c_char,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use serde::Deserialize;
use tokio::time::{Instant, timeout};
use url::Url;

use super::{
    game_config::atomic_write,
    net::{
        Code, Endpoint, INVALID_RESPONSE, Query, TIMEOUT, get_json, log_target, text_from_c,
        valid_token, websocket_endpoint,
    },
    settings::{METADATA_ORIGIN, metadata_host, normalize_address},
    update::{read_body_limited, read_http_head},
};

#[path="emojis.rs"]
mod emojis;
const MAX_BYTES: usize = 64 * 1024;
const MAX_NODES: usize = 32;
static LAST_GOOD: Mutex<Option<Vec<Endpoint>>> = Mutex::new(None);

#[derive(Deserialize)]
struct Directory {
    servers: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    name: String,
    http_base: String,
    ws_base: Option<String>,
    #[serde(default)]
    default: bool,
}

fn base(input: &str, websocket: bool) -> Option<Url> {
    let input = input.trim().trim_end_matches('/');
    let scheme = input.split_once("://")?.0;
    if !(if websocket {
        scheme.eq_ignore_ascii_case("ws") || scheme.eq_ignore_ascii_case("wss")
    } else {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    }) {
        return None;
    }
    let base = normalize_address(input, true).ok()?;
    (!metadata_host(&base)).then_some(base)
}

fn parse(bytes: &[u8]) -> Result<Vec<Endpoint>, Code> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let directory: Directory = serde_json::from_slice(bytes).map_err(|_| INVALID_RESPONSE)?;
    let mut ids = BTreeSet::new();
    let mut addresses = BTreeSet::new();
    let mut nodes = Vec::new();
    for entry in directory.servers {
        let Ok(node) = serde_json::from_value::<Node>(entry) else {
            continue;
        };
        if !valid_token(&node.id) {
            continue;
        }
        let Some(http) = base(&node.http_base, false) else {
            continue;
        };
        let ws = match node.ws_base {
            Some(value) => match base(&value, true) {
                Some(ws) => ws,
                None => continue,
            },
            None => http.clone(),
        };
        if ids.contains(&node.id) || addresses.contains(http.as_str()) {
            continue;
        }
        ids.insert(node.id.clone());
        addresses.insert(http.as_str().to_owned());
        let name = node.name.trim();
        // Directory labels are displayed and logged verbatim. Exclude URL and IP punctuation.
        let name = if !name.is_empty()
            && name.len() <= 128
            && name.chars().all(|ch| {
                ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '(' | ')' | '（' | '）')
            }) {
            name.to_owned()
        } else {
            node.id.clone()
        };
        nodes.push((
            node.default,
            Endpoint {
                http,
                ws,
                id: node.id,
                name,
                source: "remote_servers_json",
            },
        ));
    }
    if let Some(preferred) = nodes.iter().position(|(preferred, _)| *preferred) {
        nodes[..=preferred].rotate_right(1);
    }
    nodes.truncate(MAX_NODES);
    if nodes.is_empty() {
        return Err(INVALID_RESPONSE);
    }
    Ok(nodes.into_iter().map(|(_, node)| node).collect())
}

fn cached(path: Option<&Path>) -> Option<Vec<Endpoint>> {
    let cached = LAST_GOOD.lock().ok()?.clone();
    let mut nodes = cached.or_else(|| {
        let mut bytes = Vec::new();
        fs::File::open(path?)
            .ok()?
            .take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() <= MAX_BYTES)
            .then(|| parse(&bytes).ok())
            .flatten()
    })?;
    for node in &mut nodes {
        node.source = "cached_servers_json";
    }
    Some(nodes)
}

async fn load(path: Option<PathBuf>) -> Result<String, Code> {
    let url = Url::parse(METADATA_ORIGIN)
        .expect("metadata URL")
        .join("/servers.json")
        .expect("static path");
    let started = Instant::now();
    let mut status = 0;
    let response = timeout(Duration::from_secs(5), async {
        let mut reader = get_json(&url).await?;
        let head = read_http_head(&mut reader).await?;
        status = head.status;
        if status != 200 {
            return Err("HTTP_STATUS");
        }
        let bytes = read_body_limited(&mut reader, head.length, head.chunked, MAX_BYTES).await?;
        let nodes = parse(&bytes)?;
        Ok((bytes, nodes))
    })
    .await
    .unwrap_or(Err(TIMEOUT));
    let count = response.as_ref().map_or(0, |(_, nodes)| nodes.len());
    let reason = response.as_ref().err().copied().unwrap_or("OK");
    log_target(
        "FetchList",
        &url,
        None,
        &format!(
            " status={status} elapsed_ms={} nodes={count} reason={reason}",
            started.elapsed().as_millis()
        ),
    );
    let nodes = match response {
        Ok((bytes, nodes)) => {
            if let Ok(mut last) = LAST_GOOD.lock() {
                *last = Some(nodes.clone());
            }
            if let Some(path) = &path {
                let saved = path.parent().is_none_or(|parent| {
                    parent.as_os_str().is_empty() || fs::create_dir_all(parent).is_ok()
                }) && atomic_write(path, &bytes).is_ok();
                if !saved {
                    log_target("FetchList", &url, None, " reason=CACHE_WRITE_FAILED");
                }
            }
            nodes
        }
        Err(_) => cached(path.as_deref()).ok_or("OFFICIAL_LIST_UNAVAILABLE")?,
    };
    let mut output = String::from("OK\n");
    for node in nodes {
        let ws = websocket_endpoint(&node.ws, "/")?;
        use std::fmt::Write;
        writeln!(
            output,
            "{} {} {} {} {}",
            node.id,
            crate::game_config::hex(node.name.as_bytes()),
            node.http.origin().ascii_serialization(),
            ws.origin().ascii_serialization(),
            if node.source == "remote_servers_json" {
                1
            } else {
                2
            }
        )
        .expect("string writer");
    }
    Ok(output)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_directory_open(path: *const c_char) -> *mut Query {
    let path = unsafe { text_from_c(path) }
        .ok()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    Box::into_raw(Box::new(
        Query::spawn(load(path)).unwrap_or_else(Query::failure),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_invalid_nodes_orders_default_and_normalizes_both_origins() {
        let nodes = parse(br#"{"servers":[
            {"id":"invalid","name":"Invalid","http_base":""},
            {"id":"second","name":"Second","http_base":"https://relay.example/","ws_base":"ws://127.0.0.1:8766///"},
            {"id":"first","name":"First","http_base":"http://198.51.100.10:8765///","default":true}
        ]}"#).unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].id, "first");
        assert_eq!(
            nodes[0].http.join("/health").unwrap().as_str(),
            "http://198.51.100.10:8765/health"
        );
        assert_eq!(
            websocket_endpoint(&nodes[0].ws, "/game").unwrap().as_str(),
            "ws://198.51.100.10:8765/game"
        );
        assert_eq!(
            websocket_endpoint(&nodes[1].ws, "/coop/frame")
                .unwrap()
                .as_str(),
            "ws://127.0.0.1:8766/coop/frame"
        );
        let upper = parse(br#"{"servers":[
            {"id":"up","name":"Up","http_base":"HTTP://198.51.100.10:8765","ws_base":"WS://127.0.0.1:8766"}
        ]}"#).unwrap();
        assert_eq!(upper.len(), 1);
        assert_eq!(upper[0].http.scheme(), "http");
        assert_eq!(upper[0].ws.scheme(), "http");
    }

    #[test]
    fn invalid_directory_leaves_last_good_file_usable() {
        let path =
            std::env::temp_dir().join(format!("pvz-servers-{:032x}.json", rand::random::<u128>()));
        assert!(cached(None).is_none());
        atomic_write(
            &path,
            br#"{"servers":[{"id":"cached","name":"Cached","http_base":"http://127.0.0.1:8765"}]}"#,
        )
        .unwrap();
        assert!(parse(b"broken").is_err());
        assert!(parse(br#"{"servers":[]}"#).is_err());
        let nodes = cached(Some(&path)).unwrap();
        assert_eq!(nodes[0].id, "cached");
        assert_eq!(nodes[0].source, "cached_servers_json");
        fs::remove_file(path).unwrap();
    }
}
