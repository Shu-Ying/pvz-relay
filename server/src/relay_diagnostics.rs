use std::time::{SystemTime, UNIX_EPOCH};

pub fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

pub fn diagnostic_tag(value: &str) -> u64 {
    let hash = ring::digest::digest(&ring::digest::SHA256, value.as_bytes());
    let mut tag = [0; 8];
    tag.copy_from_slice(&hash.as_ref()[..8]);
    u64::from_be_bytes(tag)
}
