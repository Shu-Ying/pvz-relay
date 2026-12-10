use std::{env, fs, io, net::SocketAddr, path::PathBuf, time::Duration};

use ring::digest::{Digest, SHA256, digest};
use serde::Deserialize;
use subtle::ConstantTimeEq;

use super::{protocol::VersionManifest, spectate::Limits};

const FILE_NAME: &str = "pvz-relay-server.json";
const MAX_VERSION_FILE_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FileSettings {
    bind: SocketAddr,
    max_rooms: usize,
    server_password: Option<String>,
    spectate_enabled: bool,
    coop_enabled: bool,
    coop_pair_bytes_per_sec: u64,
    spectate_per_viewer_bytes_per_sec: u64,
    spectate_global_bytes_per_sec: u64,
    spectate_publish_bytes_per_sec: u64,
    spectate_publish_max_fps: u32,
    empty_room_ttl_seconds: u64,
    version_file: Option<String>,
}

impl Default for FileSettings {
    fn default() -> Self {
        Self {
            bind: ([127, 0, 0, 1], 8765).into(),
            max_rooms: 32,
            server_password: None,
            spectate_enabled: false,
            coop_enabled: true,
            coop_pair_bytes_per_sec: 96 * 1024,
            spectate_per_viewer_bytes_per_sec: 128 * 1024,
            spectate_global_bytes_per_sec: 1024 * 1024,
            spectate_publish_bytes_per_sec: 128 * 1024,
            spectate_publish_max_fps: 60,
            empty_room_ttl_seconds: 30,
            version_file: None,
        }
    }
}

pub(super) struct Settings {
    pub bind: SocketAddr,
    pub max_rooms: usize,
    pub empty_room_ttl: Duration,
    pub spectate: Option<Limits>,
    pub coop_pair_rate: Option<u64>,
    pub frame_budget_rate: u64,
    pub version_path: Option<PathBuf>,
    password: Option<Digest>,
}

impl Settings {
    pub fn load() -> io::Result<Self> {
        let exe = env::current_exe()?;
        let path = exe.with_file_name(FILE_NAME);
        fs::read(&path)
            .and_then(|contents| Self::parse(&contents))
            .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
    }

    pub(super) fn parse(contents: &[u8]) -> io::Result<Self> {
        let contents = contents.strip_prefix(b"\xef\xbb\xbf").unwrap_or(contents);
        let settings: FileSettings = serde_json::from_slice(contents).map_err(|error| {
            invalid(format!(
                "invalid configuration at line {}, column {}",
                error.line(),
                error.column()
            ))
        })?;
        if settings.bind.port() == 0 {
            return Err(invalid("bind port must be nonzero"));
        }
        if !(1..=256).contains(&settings.max_rooms) {
            return Err(invalid("max_rooms must be between 1 and 256"));
        }
        if !(1..=3600).contains(&settings.empty_room_ttl_seconds) {
            return Err(invalid("empty_room_ttl_seconds must be between 1 and 3600"));
        }
        if !(90 * 1024..=100 * 1024).contains(&settings.coop_pair_bytes_per_sec) {
            return Err(invalid("coop_pair_bytes_per_sec must be between 90 and 100 KiB/s"));
        }
        let frame_budget_rate = if settings.coop_enabled {
            settings.spectate_global_bytes_per_sec.min(1024 * 1024)
        } else {
            settings.spectate_global_bytes_per_sec
        };
        let limits = Limits {
            publisher_bytes: settings.spectate_publish_bytes_per_sec,
            publisher_fps: settings.spectate_publish_max_fps,
            viewer_bytes: settings.spectate_per_viewer_bytes_per_sec,
            global_bytes: frame_budget_rate,
        };
        if limits.viewer_bytes == 0 || limits.global_bytes == 0 || limits.publisher_bytes == 0 {
            return Err(invalid("spectate bandwidth limits must be nonzero"));
        }
        if !(1..=60).contains(&limits.publisher_fps) {
            return Err(invalid("spectate_publish_max_fps must be between 1 and 60"));
        }
        if settings.spectate_enabled && limits.max_frame_bytes() == 0 {
            return Err(invalid(
                "spectate egress limits must fit the frame header and payload",
            ));
        }
        if settings.server_password.as_ref().is_some_and(|password| {
            password.trim().is_empty()
                || password.len() > 128
                || password.chars().any(char::is_control)
        }) {
            return Err(invalid(
                "server_password must contain 1–128 UTF-8 bytes and no control characters",
            ));
        }
        let version_path = settings.version_file.map(PathBuf::from);
        if version_path.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err(invalid("version_file must be an absolute path"));
        }
        Ok(Self {
            bind: settings.bind,
            max_rooms: settings.max_rooms,
            empty_room_ttl: Duration::from_secs(settings.empty_room_ttl_seconds),
            spectate: settings.spectate_enabled.then_some(limits),
            coop_pair_rate: settings.coop_enabled.then_some(settings.coop_pair_bytes_per_sec),
            frame_budget_rate,
            version_path,
            password: settings
                .server_password
                .map(|password| digest(&SHA256, password.as_bytes())),
        })
    }

    pub fn read_version_manifest(&self) -> io::Result<VersionManifest> {
        let Some(path) = &self.version_path else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "version.json path is not configured",
            ));
        };
        let contents = fs::read(path)?;
        if contents.len() > MAX_VERSION_FILE_BYTES {
            return Err(invalid("version.json exceeds size limit"));
        }
        let contents = contents.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&contents);
        let manifest: VersionManifest = serde_json::from_slice(contents).map_err(|error| {
            invalid(format!(
                "invalid version.json at line {}, column {}",
                error.line(),
                error.column()
            ))
        })?;
        if manifest.min_protocol > super::protocol::VERSION {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "version.json requires a newer protocol than this server supports",
            ));
        }
        Ok(manifest)
    }

    pub fn min_protocol(&self) -> u32 {
        self.read_version_manifest()
            .map(|manifest| manifest.min_protocol)
            .unwrap_or(0)
    }

    pub fn requires_password(&self) -> bool {
        self.password.is_some()
    }

    pub fn permits(&self, password: Option<&str>) -> bool {
        self.password.as_ref().is_none_or(|expected| {
            password.is_some_and(|password| {
                bool::from(
                    expected
                        .as_ref()
                        .ct_eq(digest(&SHA256, password.as_bytes()).as_ref()),
                )
            })
        })
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
