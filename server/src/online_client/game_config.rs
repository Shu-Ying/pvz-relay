use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use flate2::read::GzDecoder;
use tokio::{
    io::{AsyncWriteExt, BufReader},
    time::timeout,
};
use url::Position;

use crate::game_config::{GameConfig, MAX_BYTES, hex};

use super::{
    net::{Code, INVALID_RESPONSE, TIMEOUT, UNAVAILABLE, Endpoint, connect, log_target, retired},
    update::{HttpHead, read_body_limited, read_http_head},
};

pub(super) struct Cache {
    directory: Option<PathBuf>,
}

impl Cache {
    pub fn new(path: Option<PathBuf>, address: &Endpoint) -> Self {
        let digest = ring::digest::digest(
            &ring::digest::SHA256,
            address.http.origin().ascii_serialization().as_bytes(),
        );
        Self {
            directory: path.map(|root| root.join(hex(digest.as_ref()))),
        }
    }

    fn load(&self, name: &str) -> Option<GameConfig> {
        let path = self.directory.as_ref()?.join(name);
        let config = GameConfig::from_file(&path).ok()?;
        let mut hash = Vec::new();
        fs::File::open(path.with_extension("sha256"))
            .ok()?
            .take(65)
            .read_to_end(&mut hash)
            .ok()?;
        (config.hash().as_bytes() == hash).then_some(config)
    }

    fn save(&self, name: &str, config: &GameConfig) {
        let Some(directory) = &self.directory else {
            return;
        };
        if fs::create_dir_all(directory).is_err() {
            return;
        }
        let path = directory.join(name);
        // An interrupted write leaves either a valid pair or a cache miss.
        if atomic_write(&path, config.bytes()).is_ok() {
            let _ = atomic_write(&path.with_extension("sha256"), config.hash().as_bytes());
        }
    }

    pub async fn refresh(&self, address: &Endpoint) {
        let cached = self.load("game_config.json");
        if let Ok(Some(config)) = fetch(address, None, cached.as_ref(), None).await {
            self.save("game_config.json", &config);
        }
    }

    pub async fn room(&self, address: &Endpoint, id: &str, expected: &str) -> Result<GameConfig, Code> {
        if !valid_hash(expected) {
            return Err(INVALID_RESPONSE);
        }
        for filename in ["game_config.json", "room_game_config.json"] {
            if let Some(config) = self
                .load(filename)
                .filter(|config| config.hash() == expected)
            {
                return Ok(config);
            }
        }
        let config = fetch(address, Some(id), None, Some(expected))
            .await?
            .ok_or(INVALID_RESPONSE)?;
        self.save("room_game_config.json", &config);
        Ok(config)
    }
}

pub(super) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temporary = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = fs::write(&temporary, bytes).and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

async fn fetch(
    address: &Endpoint,
    room: Option<&str>,
    cached: Option<&GameConfig>,
    expected: Option<&str>,
) -> Result<Option<GameConfig>, Code> {
    timeout(Duration::from_secs(4), async {
        let endpoint = address.http.join("/config").map_err(|_| UNAVAILABLE)?;
        let authority = &endpoint[Position::BeforeHost..Position::AfterPort];
        let target = room.map_or_else(|| "/config".to_owned(), |id| format!("/config?room={id}"));
        let conditional = cached.map_or_else(String::new, |config| format!("If-None-Match: \"{}\"\r\n", config.hash()));
        let request = format!(
            "GET {target} HTTP/1.1\r\nHost: {authority}\r\n{conditional}Accept-Encoding: gzip\r\nConnection: close\r\n\r\n"
        );
        log_target("Connect", &endpoint, Some(address), "");
        let mut socket = connect(&address.http).await?;
        socket.write_all(request.as_bytes()).await.map_err(|_| UNAVAILABLE)?;
        let mut reader = BufReader::new(socket);
        let HttpHead { status, length, chunked, config_hash, gzip, .. } = read_http_head(&mut reader).await?;
        if retired(address, &endpoint, status) {
            return Err("SERVER_RETIRED");
        }
        match status {
            408 | 504 => return Err(TIMEOUT),
            429 | 500 | 502 | 503 => return Err(UNAVAILABLE),
            _ => {}
        }
        let hash = config_hash.filter(|hash| valid_hash(hash)).ok_or(INVALID_RESPONSE)?;
        if status == 304 && cached.is_some_and(|config| config.hash() == hash) {
            return Ok(None);
        }
        if status != 200 || expected.is_some_and(|expected| expected != hash) {
            return Err(INVALID_RESPONSE);
        }
        let body = read_body_limited(&mut reader, length, chunked, MAX_BYTES + 4096).await?;
        let config = if gzip {
            let mut json = Vec::new();
            GzDecoder::new(body.as_slice()).take((MAX_BYTES + 1) as u64)
                .read_to_end(&mut json).map_err(|_| INVALID_RESPONSE)?;
            GameConfig::parse(&json).map_err(|_| INVALID_RESPONSE)?
        } else {
            // A reverse proxy may already have removed the content encoding.
            GameConfig::parse(&body).map_err(|_| INVALID_RESPONSE)?
        };
        if config.hash() != hash {
            return Err(INVALID_RESPONSE);
        }
        Ok(Some(config))
    }).await.map_err(|_| TIMEOUT)?
}
