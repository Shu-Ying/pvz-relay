use std::{env, fs, io};

use serde::{Deserialize, Serialize};
use webrtc::{
    ice::url::{ProtoType, SchemeType, Url},
    ice_transport::ice_server::RTCIceServer,
};

use super::diagnostics::Diagnostics;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Path {
    Direct,
    Relay,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Default,
    RelayOnly,
    StunOnly,
}

#[derive(Clone, Deserialize)]
pub(super) struct IceServer {
    #[serde(deserialize_with = "ice_urls")]
    urls: Vec<String>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    credential: String,
}

fn ice_urls<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Urls {
        One(String),
        Many(Vec<String>),
    }

    Ok(match Urls::deserialize(deserializer)? {
        Urls::One(url) => vec![url],
        Urls::Many(urls) => urls,
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FileConfig {
    app_version: Option<String>,
    ice_servers: Vec<IceServer>,
    mode: Mode,
}

pub(super) struct Config {
    pub app_version: String,
    pub log: Diagnostics,
    ice_servers: Vec<IceServer>,
    mode: Mode,
}

impl Config {
    pub fn load(path: &str, log: Diagnostics) -> io::Result<Self> {
        let mut file = if path.is_empty() {
            FileConfig::default()
        } else {
            match fs::read(path) {
                Ok(contents) => serde_json::from_slice(&contents).map_err(invalid)?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => FileConfig::default(),
                Err(error) => return Err(error),
            }
        };
        if let Ok(json) = env::var("PVZ_RELAY_ICE_SERVERS") {
            file.ice_servers = serde_json::from_str(&json).map_err(invalid)?;
        }
        if let Ok(mode) = env::var("PVZ_RELAY_P2P_MODE") {
            file.mode = match mode.as_str() {
                "default" => Mode::Default,
                "relay_only" => Mode::RelayOnly,
                "stun_only" => Mode::StunOnly,
                _ => return Err(invalid("invalid P2P mode")),
            };
        }
        let app_version = env::var("PVZ_RELAY_APP_VERSION")
            .ok()
            .or(file.app_version)
            .or_else(|| option_env!("PVZ_RELAY_BUILD_VERSION").map(str::to_owned))
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
        if app_version.is_empty() {
            return Err(invalid("empty P2P app_version"));
        }
        Ok(Self {
            app_version,
            log,
            ice_servers: file.ice_servers,
            mode: file.mode,
        })
    }

    pub fn paths(&self) -> &[Path] {
        match self.mode {
            Mode::Default => &[Path::Direct, Path::Relay],
            Mode::RelayOnly => &[Path::Relay],
            Mode::StunOnly => &[Path::Direct],
        }
    }

    pub fn ice_servers(&self, path: Path, assigned: &[IceServer]) -> Vec<RTCIceServer> {
        let collect = |servers: &[IceServer]| -> Vec<RTCIceServer> {
            servers
                .iter()
                .filter_map(|server| {
                    let urls: Vec<_> = server
                        .urls
                        .iter()
                        .filter(|url| {
                            let Ok(url) = Url::parse_url(url) else {
                                return false;
                            };
                            // The pinned ICE backend gathers STUN and TURN candidates over UDP.
                            url.proto == ProtoType::Udp
                                && match path {
                                    Path::Direct => url.scheme == SchemeType::Stun,
                                    Path::Relay => url.scheme == SchemeType::Turn,
                                }
                        })
                        .cloned()
                        .collect();
                    if urls.is_empty()
                        || (path == Path::Relay
                            && (server.username.is_empty() || server.credential.is_empty()))
                    {
                        return None;
                    }
                    Some(RTCIceServer {
                        urls,
                        username: server.username.clone(),
                        credential: server.credential.clone(),
                    })
                })
                .collect()
        };
        let mut servers = collect(&self.ice_servers);
        if servers.is_empty() {
            servers = collect(assigned);
        }
        if servers.is_empty() && path == Path::Direct {
            servers.push(RTCIceServer {
                urls: vec!["stun:stun.l.google.com:19302".to_owned()],
                ..Default::default()
            });
        }
        servers
    }
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error.to_string())
}
