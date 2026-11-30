use std::{
    env, fs, io,
    net::{IpAddr, Ipv6Addr, SocketAddr},
};

use serde::{Deserialize, Deserializer};

use super::ice::IceConfig;

const FILE_NAME: &str = "pvz-relay-signaling.json";
const MAX_ICE_URLS: usize = 4;

pub(super) struct Settings {
    pub bind: SocketAddr,
    pub trusted_proxy: Option<IpAddr>,
    pub ice: IceConfig,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileSettings {
    #[serde(default = "default_bind")]
    bind: SocketAddr,
    trusted_proxy: Option<IpAddr>,
    #[serde(default)]
    stun_urls: Vec<String>,
    #[serde(default, deserialize_with = "read_turn")]
    turn: Option<Option<TurnSettings>>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TurnSettings {
    urls: Vec<String>,
    secret: String,
}

fn default_bind() -> SocketAddr {
    ([127, 0, 0, 1], 8765).into()
}

fn read_turn<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<TurnSettings>>, D::Error> {
    // A missing key uses the default. An explicit null disables TURN.
    Option::deserialize(deserializer).map(Some)
}

impl Settings {
    pub fn load() -> io::Result<Self> {
        let path = env::current_exe()?.with_file_name(FILE_NAME);
        let contents = fs::read(&path).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", path.display()))
        })?;
        Self::parse(&contents)
            .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
    }

    pub(super) fn parse(contents: &[u8]) -> io::Result<Self> {
        let contents = contents.strip_prefix(b"\xef\xbb\xbf").unwrap_or(contents);
        let settings: FileSettings = serde_json::from_slice(contents).map_err(|error| {
            // The parser's full error can include a value from the configuration.
            invalid(format!(
                "invalid configuration at line {}, column {}",
                error.line(),
                error.column()
            ))
        })?;
        let turn = settings
            .turn
            .ok_or_else(|| invalid("turn is required (use null to disable TURN)"))?;

        if settings.stun_urls.len() > MAX_ICE_URLS
            || settings
                .stun_urls
                .iter()
                .any(|url| !valid_ice_url(url, "stun:", false))
        {
            return Err(invalid("stun_urls must contain up to four STUN/UDP URLs"));
        }
        let ice = if let Some(turn) = turn {
            if turn.secret.trim().is_empty() {
                return Err(invalid("turn.secret must be nonempty"));
            }
            if turn.urls.is_empty()
                || turn.urls.len() > MAX_ICE_URLS
                || turn
                    .urls
                    .iter()
                    .any(|url| !valid_ice_url(url, "turn:", true))
            {
                return Err(invalid("turn.urls must contain one to four TURN/UDP URLs"));
            }
            IceConfig::with_turn(settings.stun_urls, turn.urls, turn.secret.as_bytes())
        } else {
            IceConfig::with_stun(settings.stun_urls)
        };
        Ok(Self {
            bind: settings.bind,
            trusted_proxy: settings.trusted_proxy.map(|ip| ip.to_canonical()),
            ice,
        })
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn valid_ice_url(url: &str, scheme: &str, allow_transport: bool) -> bool {
    if url.len() > 256 || !url.bytes().all(|byte| byte.is_ascii_graphic()) {
        return false;
    }
    let Some(address) = url.strip_prefix(scheme) else {
        return false;
    };
    let authority = if allow_transport {
        address.strip_suffix("?transport=udp").unwrap_or(address)
    } else {
        address
    };

    if let Some(bracketed) = authority.strip_prefix('[') {
        return bracketed.split_once(']').is_some_and(|(host, suffix)| {
            host.parse::<Ipv6Addr>().is_ok()
                && (suffix.is_empty() || suffix.strip_prefix(':').is_some_and(valid_port))
        });
    }
    let (host, port) = authority
        .split_once(':')
        .map_or((authority, None), |(host, port)| (host, Some(port)));
    host.strip_suffix('.')
        .unwrap_or(host)
        .split('.')
        .all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
        && port.is_none_or(valid_port)
}

fn valid_port(port: &str) -> bool {
    port.bytes().all(|byte| byte.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|n| n != 0)
}
