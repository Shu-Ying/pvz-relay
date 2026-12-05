use std::{
    fmt::Write as _,
    io::{self, Read},
    sync::Arc,
};

use serde_json::Value;

pub const MAX_BYTES: usize = 128 * 1024;

pub fn config_path() -> io::Result<std::path::PathBuf> {
    match std::env::var_os("PVZ_GAME_CONFIG") {
        Some(path) => Ok(path.into()),
        None => Ok(std::env::current_exe()?.with_file_name("game_config.json")),
    }
}

pub struct GameConfig {
    json: Vec<u8>,
    hash: String,
    values: Value,
}

impl GameConfig {
    pub fn empty() -> Arc<Self> {
        Arc::new(Self::parse(b"{}").expect("empty game configuration"))
    }

    pub fn parse(json: &[u8]) -> io::Result<Self> {
        let json = json.strip_prefix(b"\xef\xbb\xbf").unwrap_or(json);
        if json.len() > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "game config too large",
            ));
        }
        let values: Value = serde_json::from_slice(json)?;
        if !values.is_object() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "game config must be an object",
            ));
        }
        // Compact the document once so formatting changes do not affect its identity.
        let json = serde_json::to_vec(&values)?;
        if json.len() > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "compacted game config too large",
            ));
        }
        let hash = hex(ring::digest::digest(&ring::digest::SHA256, &json).as_ref());
        Ok(Self { json, hash, values })
    }

    pub fn from_file(path: &std::path::Path) -> io::Result<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take((MAX_BYTES + 4) as u64)
            .read_to_end(&mut bytes)?;
        Self::parse(&bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.json
    }
    pub fn hash(&self) -> &str {
        &self.hash
    }

    pub fn value(&self, path: &[&str]) -> Option<&Value> {
        path.iter()
            .try_fold(&self.values, |value, key| value.get(*key))
    }

    pub fn int(&self, path: &[&str], default: i32, min: i32, max: i32) -> i32 {
        self.value(path)
            .and_then(Value::as_i64)
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| (min..=max).contains(n))
            .unwrap_or(default)
    }

    pub fn float(&self, path: &[&str], default: f32, min: f32, max: f32) -> f32 {
        self.value(path)
            .and_then(Value::as_f64)
            .map(|n| n as f32)
            .filter(|n| (min..=max).contains(n))
            .unwrap_or(default)
    }

    pub fn boolean(&self, path: &[&str], default: bool) -> bool {
        self.value(path).and_then(Value::as_bool).unwrap_or(default)
    }

    pub fn seat_opening_sun(&self, seat_index: usize) -> i32 {
        let base = self.int(&["openingSun", "base"], 50, 0, 1000);
        let step = self.int(&["openingSun", "seatStep"], 25, 0, 1000);
        base + seat_index.min(3) as i32 * step
    }

    pub fn reserve_sun_cap(&self) -> i32 {
        self.int(&["openingSun", "hexCap"], 300, 0, 5000)
    }

    pub fn reserve_initial_sun(&self, tier: u8) -> i32 {
        let tier = tier.clamp(1, 3);
        self.int(&["perks", "reserve", "qualityPercents", &tier.to_string()],
            i32::from(tier) * 50, 0, 1000)
    }

    pub fn blind_box_health(&self) -> i32 {
        self.int(&["blind_box", "shell_health"], 75, 1, 100_000)
    }

    pub fn wire(&self) -> String {
        let mut wire = format!("GAMECFG {} {}\n", self.hash, self.json.len());
        for chunk in self.json.chunks(480) {
            writeln!(wire, "GAMECFG_DATA {}", hex(chunk)).expect("string writer");
        }
        wire
    }
}

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("string writer");
    }
    out
}

#[cfg(feature = "online-client")]
mod client_api {
    use super::*;
    use std::{
        ffi::{CStr, c_char},
        slice,
    };

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn pvz_game_config_open(
        data: *const u8,
        len: usize,
        expected_hash: *const c_char,
    ) -> *mut GameConfig {
        if data.is_null() || expected_hash.is_null() || len > MAX_BYTES {
            return std::ptr::null_mut();
        }
        let expected = unsafe { CStr::from_ptr(expected_hash) }.to_bytes();
        let Ok(config) = GameConfig::parse(unsafe { slice::from_raw_parts(data, len) }) else {
            return std::ptr::null_mut();
        };
        if config.hash().as_bytes() != expected
            || config.bytes() != unsafe { slice::from_raw_parts(data, len) }
        {
            return std::ptr::null_mut();
        }
        Box::into_raw(Box::new(config))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn pvz_game_config_free(config: *mut GameConfig) {
        if !config.is_null() {
            drop(unsafe { Box::from_raw(config) });
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn pvz_game_config_number(
        config: *const GameConfig,
        path: *const u8,
        len: usize,
        default: f64,
        min: f64,
        max: f64,
        kind: u8,
    ) -> f64 {
        let Some(config) = (unsafe { config.as_ref() }) else {
            return default;
        };
        let Ok(path) = std::str::from_utf8(unsafe { slice::from_raw_parts(path, len) }) else {
            return default;
        };
        let keys: Vec<_> = path.split('.').collect();
        let Some(value) = config.value(&keys) else {
            return default;
        };
        let result = match kind {
            0 => value.as_i64().map(|value| value as f64),
            1 => value.as_f64(),
            2 => value.as_bool().map(|value| if value { 1.0 } else { 0.0 }),
            _ => None,
        };
        result
            .filter(|value| (min..=max).contains(value))
            .unwrap_or(default)
    }
}
