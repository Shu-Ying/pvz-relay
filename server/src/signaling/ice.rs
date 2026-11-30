use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use pvz_relay::turn_credentials::TurnCredentialKey;
use ring::rand::{SecureRandom, SystemRandom};

use super::protocol::{IceServer, Path};

const TURN_TTL_SECONDS: u64 = 900;

#[derive(Default)]
pub(super) struct IceConfig {
    stun_urls: Vec<String>,
    turn: Option<TurnConfig>,
}

struct TurnConfig {
    urls: Vec<String>,
    key: TurnCredentialKey,
}

impl IceConfig {
    pub fn with_stun(stun_urls: Vec<String>) -> Self {
        Self {
            stun_urls,
            turn: None,
        }
    }

    pub fn with_turn(stun_urls: Vec<String>, turn_urls: Vec<String>, secret: &[u8]) -> Self {
        Self {
            stun_urls,
            turn: Some(TurnConfig {
                urls: turn_urls,
                key: TurnCredentialKey::new(secret),
            }),
        }
    }

    pub fn issues_turn(&self, paths: &[Path]) -> bool {
        paths.contains(&Path::Relay) && self.turn.is_some()
    }

    pub fn for_join(
        &self,
        paths: &[Path],
        issue_turn: bool,
    ) -> Result<(Vec<IceServer>, Vec<IceServer>), ()> {
        let mut host = Vec::new();
        if paths.contains(&Path::Direct) && !self.stun_urls.is_empty() {
            host.push(IceServer {
                urls: self.stun_urls.clone(),
                username: String::new(),
                credential: String::new(),
            });
        }
        let mut guest = host.clone();
        if let Some(turn) = self.turn.as_ref().filter(|_| issue_turn) {
            let expiry = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| ())?
                .as_secs()
                + TURN_TTL_SECONDS;
            let mut nonce = [0_u8; 16];
            SystemRandom::new().fill(&mut nonce).map_err(|_| ())?;
            let id = URL_SAFE_NO_PAD.encode(nonce);
            host.push(turn.issue(format!("{expiry}:{id}-host")));
            guest.push(turn.issue(format!("{expiry}:{id}-guest")));
        }
        Ok((host, guest))
    }
}

impl TurnConfig {
    fn issue(&self, username: String) -> IceServer {
        IceServer {
            urls: self.urls.clone(),
            credential: self.key.password(&username),
            username,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_password_uses_standard_padded_base64_over_the_full_username() {
        let turn = TurnConfig {
            urls: Vec::new(),
            key: TurnCredentialKey::new(b"test-secret "),
        };
        let server = turn.issue("1700000000:AAAAAAAAAAAAAAAAAAAAAA-host".to_owned());
        assert_eq!(server.credential, "fWdxY1ZDbpBsB1cDjcy/lNw5dIs=");
    }
}
