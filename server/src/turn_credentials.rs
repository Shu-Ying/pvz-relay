use base64::{Engine, engine::general_purpose::STANDARD};
use ring::hmac;

pub struct TurnCredentialKey(hmac::Key);

impl TurnCredentialKey {
    pub fn new(secret: &[u8]) -> Self {
        Self(hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret))
    }

    pub fn password(&self, username: &str) -> String {
        let signature = hmac::sign(&self.0, username.as_bytes());
        STANDARD.encode(signature.as_ref())
    }
}
