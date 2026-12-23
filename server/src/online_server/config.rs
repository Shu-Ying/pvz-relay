use std::{env, fs, io, net::SocketAddr, path::PathBuf, time::Duration};

use ring::digest::{Digest, SHA256, digest};
use serde::Deserialize;
use subtle::ConstantTimeEq;

use super::{protocol::VersionManifest, spectate::Limits};

const DEFAULT_HOSTED_ROOMS: usize = 200;
const MAX_HOSTED_ROOMS: usize = 512;
use std::path::Path;
use crate::room_service::chat;
const MAX_VERSION_FILE_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(default)]
struct FileSettings {
    cloud_save_enabled: bool,
    speedrun_leaderboard_enabled: Option<bool>,
    profile_sync_enabled: Option<bool>,
    qq_avatar_enabled: Option<bool>,
    avatar_cache_max_entries: usize,
    avatar_cache_max_bytes: usize,
    avatar_cache_ttl_sec: u64,
    cloud_save_base_url: Option<String>,
    cloud_save_bearer_token: Option<String>,
    cloud_save_timeout_ms: u64,
    chat_words: Option<PathBuf>,
    chat_threshold: u32,
    bind: SocketAddr,
    max_rooms: usize,
    server_password: Option<String>,
    spectate_enabled: bool,
    coop_enabled: bool,
    coop_pair_bytes_per_sec: u64,
    coop_60hz_max_pairs: usize,
    coop_30hz_max_pairs: usize,
    // Hot-reloaded every five seconds. Zero means unlimited; rates are bytes/s.
    spectate_soft_bytes_per_sec: u64,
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
            cloud_save_enabled: false,
            speedrun_leaderboard_enabled: None,
            profile_sync_enabled: None,
            qq_avatar_enabled: None,
            avatar_cache_max_entries: 512,
            avatar_cache_max_bytes: 16 * 1024 * 1024,
            avatar_cache_ttl_sec: 86_400,
            cloud_save_base_url: None,
            cloud_save_bearer_token: None,
            cloud_save_timeout_ms: 3000,
            chat_words: None,
            chat_threshold: 3,
            bind: ([127, 0, 0, 1], 8765).into(),
            max_rooms: DEFAULT_HOSTED_ROOMS,
            server_password: None,
            spectate_enabled: false,
            coop_enabled: true,
            coop_pair_bytes_per_sec: 0,
            coop_60hz_max_pairs: 12,
            coop_30hz_max_pairs: 30,
            spectate_soft_bytes_per_sec: 0,
            spectate_per_viewer_bytes_per_sec: 0,
            spectate_global_bytes_per_sec: 0,
            spectate_publish_bytes_per_sec: 0,
            spectate_publish_max_fps: 60,
            empty_room_ttl_seconds: 30,
            version_file: None,
        }
    }
}

pub(super) struct Settings {
    pub speedrun: Option<super::cloud_save_client::Client>,
    pub cloud: Option<super::cloud_save_client::Client>,
    pub profile_sync_enabled: bool,
    pub qq_avatar_enabled: bool,
    pub avatar_cache_max_entries: usize,
    pub avatar_cache_max_bytes: usize,
    pub avatar_cache_ttl: Duration,
    pub bind: SocketAddr,
    pub max_rooms: usize,
    pub empty_room_ttl: Duration,
    pub spectate: Option<Limits>,
    pub coop_pair_rate: Option<u64>,
    pub frame_budget_rate: u64,
    pub pair_thresholds: [usize; 2],
    pub spectator_soft_rate: u64,
    pub version_path: Option<PathBuf>,
    password: Option<Digest>,
}

pub(super) fn discover(dir: &Path) -> io::Result<PathBuf> {
    for extension in ["yaml", "yml", "json"] {
        let path = dir.join(format!("pvz-relay-server.{extension}"));
        if path.try_exists()? {
            if extension == "json" {
                eprintln!(
                    "INFO loading legacy JSON {}; migration to YAML is optional",
                    path.display()
                );
            }
            return Ok(path);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "no pvz-relay-server.yaml, .yml or .json in {}",
            dir.display()
        ),
    ))
}

fn decode(path: &Path, source: &str, unknown: &mut Vec<String>) -> io::Result<FileSettings> {
    let mut warn = |key: serde_ignored::Path<'_>| unknown.push(key.to_string());
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        let mut de = serde_json::Deserializer::from_str(source);
        let settings =
            serde_ignored::deserialize(&mut de, &mut warn).map_err(|e| invalid(e.to_string()))?;
        de.end().map_err(|e| invalid(e.to_string()))?;
        if !unknown.is_empty() {
            let document = serde_json::from_str(source).map_err(|e| invalid(format!("{e}")))?;
            expand_unknown(&document, unknown);
        }
        Ok(settings)
    } else {
        let settings =
            serde_ignored::deserialize(serde_yaml_ng::Deserializer::from_str(source), &mut warn)
                .map_err(yaml_error)?;
        // YAML treats empty documents as default structs and coerces numbers into
        // strings. Neither is safe when replacing a running configuration.
        let document: serde_yaml_ng::Value = serde_yaml_ng::from_str(source).map_err(yaml_error)?;
        expand_unknown(&document, unknown);
        let map = document
            .as_mapping()
            .ok_or_else(|| invalid("expected a YAML mapping at line 1, column 1"))?;
        for key in [
            "server_password",
            "cloud_save_bearer_token",
            "cloud_save_base_url",
            "chat_words",
            "version_file",
        ] {
            if map.get(key).is_some_and(|v| !v.is_null() && !v.is_string()) {
                return Err(located(
                    source,
                    invalid(format!("{key} must be a string or null")),
                ));
            }
        }
        Ok(settings)
    }
}

// serde_ignored reports the first unrecognized key and skips the entire subtree.
// Include nested names in diagnostics without ever printing scalar values.
fn expand_unknown(document: &serde_yaml_ng::Value, keys: &mut Vec<String>) {
    fn visit(value: &serde_yaml_ng::Value, path: &str, keys: &mut Vec<String>) {
        if let Some(map) = value.as_mapping() {
            for (key, child) in map {
                if let Some(name) = key.as_str() {
                    let nested = format!("{path}.{name}");
                    visit(child, &nested, keys);
                    keys.push(nested);
                }
            }
        } else if let Some(items) = value.as_sequence() {
            for (index, child) in items.iter().enumerate() {
                visit(child, &format!("{path}[{index}]"), keys);
            }
        }
    }
    for i in 0..keys.len() {
        let key = keys[i].clone();
        if let Some(value) = document.get(key.as_str()) {
            visit(value, &key, keys);
        }
    }
}

fn yaml_error(error: serde_yaml_ng::Error) -> io::Error {
    let message = error.to_string();
    if message.contains(" at line ") {
        return invalid(message);
    }
    let position = error.location().map_or((1, 1), |p| (p.line(), p.column()));
    invalid(format!(
        "{message} at line {}, column {}",
        position.0, position.1
    ))
}

// Range checks run after deserialization, when serde no longer retains source marks.
fn located(source: &str, error: io::Error) -> io::Error {
    let message = error.to_string();
    let field = message.split_whitespace().next().unwrap_or_default();
    for (i, line) in source.lines().enumerate() {
        for (offset, _) in line.match_indices(field) {
            let before = line[..offset].trim_end_matches(['"', '\'']).trim_end();
            let after = line[offset + field.len()..]
                .trim_start_matches(['"', '\''])
                .trim_start();
            if (before.is_empty() || before.ends_with(['{', ','])) && after.starts_with(':') {
                return invalid(format!(
                    "{message} at line {}, column {}",
                    i + 1,
                    line[..offset].chars().count() + 1
                ));
            }
        }
    }
    if field == "coop_30hz_max_pairs" {
        return located(
            source,
            invalid("coop_60hz_max_pairs must be below coop_30hz_max_pairs"),
        );
    }
    error
}

pub(super) struct Candidate {
    pub settings: Settings,
    pub filter: chat::Filter,
}

impl Candidate {
    pub fn read(path: &Path) -> io::Result<Self> {
        fs::read_to_string(path)
            .and_then(|text| {
                let source = text.trim_start_matches('\u{feff}');
                let mut unknown = Vec::new();
                let file = decode(path, source, &mut unknown)?;
                if !unknown.is_empty() {
                    eprintln!(
                        "WARN {}: unknown configuration keys: {:?}",
                        path.display(),
                        unknown
                    );
                }
                let words = file.chat_words.clone();
                let threshold = file.chat_threshold;
                let settings = Settings::validate(file).map_err(|e| located(source, e))?;
                let filter = chat::prepare(
                    path.parent().unwrap_or(Path::new(".")),
                    words.as_deref(),
                    threshold,
                )
                .map_err(|e| {
                    located(
                        source,
                        invalid(format!("chat_words could not load dictionary: {e}")),
                    )
                })?;
                Ok(Self { settings, filter })
            })
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
    }
}

impl Settings {
    #[cfg(test)]
    pub(super) fn parse(contents: &[u8]) -> io::Result<Self> {
        let text = std::str::from_utf8(contents).map_err(|e| invalid(e.to_string()))?;
        Self::validate(decode(
            Path::new("test.json"),
            text.trim_start_matches('\u{feff}'),
            &mut Vec::new(),
        )?)
    }

    fn validate(settings: FileSettings) -> io::Result<Self> {
        if settings.chat_threshold == 0 {
            return Err(invalid("chat_threshold must be positive"));
        }
        if settings
            .chat_words
            .as_ref()
            .is_some_and(|p| p.as_os_str().is_empty())
        {
            return Err(invalid("chat_words must not be empty"));
        }
        if settings.bind.port() == 0 {
            return Err(invalid("bind port must be nonzero"));
        }
        if !(1..=MAX_HOSTED_ROOMS).contains(&settings.max_rooms) {
            return Err(invalid("max_rooms must be between 1 and 512"));
        }
        if !(1..=3600).contains(&settings.empty_room_ttl_seconds) {
            return Err(invalid("empty_room_ttl_seconds must be between 1 and 3600"));
        }
        let frame_budget_rate = settings.spectate_global_bytes_per_sec;
        let pair_thresholds = [settings.coop_60hz_max_pairs, settings.coop_30hz_max_pairs];
        if pair_thresholds[0] == 0 {
            return Err(invalid("coop_60hz_max_pairs must be positive"));
        }
        if pair_thresholds[0] >= pair_thresholds[1] {
            return Err(invalid(
                "coop_30hz_max_pairs must exceed coop_60hz_max_pairs",
            ));
        }
        if settings.coop_enabled {
            let coop_frame_bytes = (crate::coop::MAX_FRAME + 4) as u64;
            for (name, rate) in [
                ("coop_pair_bytes_per_sec", settings.coop_pair_bytes_per_sec),
                ("spectate_global_bytes_per_sec", frame_budget_rate),
            ] {
                if rate != 0 && rate < coop_frame_bytes {
                    return Err(invalid(format!(
                        "{name} must be zero or at least {coop_frame_bytes} when co-op is enabled"
                    )));
                }
            }
        }
        let limits = Limits {
            publisher_bytes: settings.spectate_publish_bytes_per_sec,
            publisher_fps: settings.spectate_publish_max_fps,
            viewer_bytes: settings.spectate_per_viewer_bytes_per_sec,
            global_bytes: frame_budget_rate,
        };
        if !(1..=60).contains(&limits.publisher_fps) {
            return Err(invalid("spectate_publish_max_fps must be between 1 and 60"));
        }
        if settings.spectate_enabled && limits.max_frame_bytes() == 0 {
            let key = if limits.viewer_bytes != 0
                && limits.viewer_bytes <= super::spectate::FRAME_HEADER as u64
            {
                "spectate_per_viewer_bytes_per_sec"
            } else {
                "spectate_global_bytes_per_sec"
            };
            return Err(invalid(format!(
                "{key} must fit the frame header and payload"
            )));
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
        if version_path
            .as_ref()
            .is_some_and(|path| !path.is_absolute())
        {
            return Err(invalid("version_file must be an absolute path"));
        }
        let cloud_enabled = env::var("PVZ_CLOUD_SAVE_ENABLED")
            .map_or(settings.cloud_save_enabled, |v| {
                matches!(v.as_str(), "true" | "1")
            });
        let speedrun_enabled = env::var("PVZ_SPEEDRUN_ENABLED")
            .ok()
            .map(|v| matches!(v.as_str(), "true" | "1"))
            .or(settings.speedrun_leaderboard_enabled)
            .unwrap_or(cloud_enabled);
        let upstream = super::cloud_save_client::Client::new(
            cloud_enabled || speedrun_enabled,
            env::var("PVZ_CLOUD_SAVE_BASE_URL")
                .ok()
                .or(settings.cloud_save_base_url),
            env::var("PVZ_CLOUD_SAVE_BEARER_TOKEN")
                .ok()
                .or(settings.cloud_save_bearer_token),
            env::var("PVZ_CLOUD_SAVE_TIMEOUT_MS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(settings.cloud_save_timeout_ms),
        );
        let cloud = upstream.clone().filter(|_| cloud_enabled);
        let speedrun = upstream.filter(|_| speedrun_enabled);
        let profile_sync_override = env::var("PVZ_PROFILE_SYNC_ENABLED")
            .ok()
            .and_then(|v| match v.as_str() {
                "true" | "1" => Some(true),
                "false" | "0" => Some(false),
                _ => None,
            })
            .or(settings.profile_sync_enabled);
        let profile_sync_enabled =
            profile_sync_override.unwrap_or(cloud_enabled) && cloud.is_some();
        let qq_avatar_override = env::var("PVZ_QQ_AVATAR_ENABLED")
            .ok()
            .and_then(|v| match v.as_str() {
                "true" | "1" => Some(true),
                "false" | "0" => Some(false),
                _ => None,
            })
            .or(settings.qq_avatar_enabled);
        let qq_avatar_enabled = qq_avatar_override.unwrap_or(cloud_enabled) && cloud.is_some();
        let avatar_cache_max_entries = env::var("PVZ_AVATAR_CACHE_MAX_ENTRIES")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(settings.avatar_cache_max_entries);
        let avatar_cache_max_bytes = env::var("PVZ_AVATAR_CACHE_MAX_BYTES")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(settings.avatar_cache_max_bytes);
        let avatar_cache_ttl_sec = env::var("PVZ_AVATAR_CACHE_TTL_SEC")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(settings.avatar_cache_ttl_sec);
        for (key, zero) in [
            ("avatar_cache_max_entries", avatar_cache_max_entries == 0),
            ("avatar_cache_max_bytes", avatar_cache_max_bytes == 0),
            ("avatar_cache_ttl_sec", avatar_cache_ttl_sec == 0),
        ] {
            if zero {
                return Err(invalid(format!("{key} must be positive")));
            }
        }
        Ok(Self {
            speedrun,
            cloud,
            profile_sync_enabled,
            qq_avatar_enabled,
            avatar_cache_max_entries,
            avatar_cache_max_bytes,
            avatar_cache_ttl: Duration::from_secs(avatar_cache_ttl_sec),
            bind: settings.bind,
            // Accept older configurations (including 32) without exceeding the service ceiling.
            max_rooms: settings.max_rooms,
            empty_room_ttl: Duration::from_secs(settings.empty_room_ttl_seconds),
            spectate: settings.spectate_enabled.then_some(limits),
            coop_pair_rate: settings
                .coop_enabled
                .then_some(settings.coop_pair_bytes_per_sec),
            frame_budget_rate,
            pair_thresholds,
            spectator_soft_rate: settings.spectate_soft_bytes_per_sec,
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
