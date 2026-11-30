use std::{
    net::SocketAddr,
    time::{SystemTime, UNIX_EPOCH},
};

use turn::{
    Error,
    auth::{AuthHandler, generate_auth_key},
};

use crate::turn_credentials::TurnCredentialKey;

pub struct TurnAuth(TurnCredentialKey);

impl TurnAuth {
    pub fn new(secret: &[u8]) -> Self {
        Self(TurnCredentialKey::new(secret))
    }

    fn key_at(&self, username: &str, realm: &str, now: u64) -> Result<Vec<u8>, Error> {
        let (expiry, suffix) = username.split_once(':').ok_or_else(invalid_username)?;
        if expiry.is_empty()
            || !expiry.bytes().all(|byte| byte.is_ascii_digit())
            || suffix.is_empty()
        {
            return Err(invalid_username());
        }
        let expiry: u64 = expiry.parse().map_err(|_| invalid_username())?;
        if expiry <= now {
            return Err(Error::Other("expired TURN username".into()));
        }

        Ok(generate_auth_key(
            username,
            realm,
            &self.0.password(username),
        ))
    }
}

impl AuthHandler for TurnAuth {
    fn auth_handle(
        &self,
        username: &str,
        realm: &str,
        _src_addr: SocketAddr,
    ) -> Result<Vec<u8>, Error> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        // The TURN server verifies the request's MESSAGE-INTEGRITY against this key.
        self.key_at(username, realm, now)
    }
}

fn invalid_username() -> Error {
    Error::Other("invalid TURN username".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_expired_usernames_at_the_expiry_second() {
        let auth = TurnAuth::new(b"test-secret");
        let username = "1000:nonce-host";
        assert!(auth.key_at(username, "turn.example.test", 999).is_ok());
        for now in [1000, 1001] {
            assert!(auth.key_at(username, "turn.example.test", now).is_err());
        }
    }

    #[test]
    fn rejects_malformed_usernames() {
        let auth = TurnAuth::new(b"test-secret");
        for username in [
            "1000",
            "1000:",
            ":host",
            "+1000:host",
            "18446744073709551616:host",
        ] {
            assert!(
                auth.key_at(username, "turn.example.test", 999).is_err(),
                "{username}"
            );
        }
    }
}
