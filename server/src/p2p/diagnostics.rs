use std::{
    fmt,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use crate::relay_diagnostics::unix_millis;

const MAX_LOG_BYTES: u64 = 512 * 1024;

#[derive(Clone)]
pub struct Diagnostics(&'static Log);

struct Log {
    path: PathBuf,
    role: &'static str,
    file: Mutex<Option<File>>,
}

impl Diagnostics {
    pub fn new(config_path: &str, role: &'static str) -> Self {
        // A Windows room service can host multiple rooms in the same process.
        static LOG: OnceLock<Log> = OnceLock::new();
        let file_name = if role == "windows" {
            "relay-network-join.log"
        } else {
            "relay-network.log"
        };
        Self(LOG.get_or_init(|| Log {
            path: Path::new(config_path).with_file_name(file_name),
            role,
            file: Mutex::new(None),
        }))
    }

    pub fn write(&self, event: fmt::Arguments<'_>) {
        let Ok(mut current) = self.0.file.lock() else {
            return;
        };
        if current.as_ref().is_none_or(|file| {
            file.metadata()
                .is_ok_and(|info| info.len() >= MAX_LOG_BYTES)
        }) {
            let Ok(file) = File::create(&self.0.path) else {
                return;
            };
            *current = Some(file);
        }
        if let Some(file) = current.as_mut() {
            let line = format!(
                "{} role={} pid={} {event}\n",
                unix_millis(),
                self.0.role,
                std::process::id()
            );
            let _ = file.write_all(line.as_bytes());
        }
    }
}
