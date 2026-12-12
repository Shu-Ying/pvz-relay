use std::{
    io::{self, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use flate2::{Compression, write::GzEncoder};

use crate::game_config::GameConfig;

#[derive(Default)]
pub(super) struct Store {
    path: Option<PathBuf>,
    current: Mutex<Option<Arc<GameConfig>>>,
    last_error: Mutex<Option<String>>,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            ..Self::default()
        }
    }

    pub fn current_hash(&self) -> String {
        self.current.lock().unwrap().clone().unwrap_or_else(GameConfig::empty)
            .hash().chars().take(8).collect()
    }

    pub fn latest(&self) -> Arc<GameConfig> {
        let mut current = self.current.lock().unwrap();
        if let Some(path) = &self.path {
            match GameConfig::from_file(path) {
                Ok(config) => {
                    if current
                        .as_ref()
                        .is_none_or(|previous| previous.hash() != config.hash())
                    {
                        *current = Some(Arc::new(config));
                    }
                    *self.last_error.lock().unwrap() = None;
                }
                Err(error) => {
                    if error.kind() != io::ErrorKind::NotFound || current.is_some() {
                        let message = format!("{}: {error}", path.display());
                        let mut previous = self.last_error.lock().unwrap();
                        if previous.as_ref() != Some(&message) {
                            eprintln!("game config reload rejected: {message}");
                            *previous = Some(message);
                        }
                    }
                }
            }
        }
        current.clone().unwrap_or_else(GameConfig::empty)
    }
}

pub(super) fn gzip(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(bytes)?;
    encoder.finish()
}
