use std::{
    env, fs, io,
    net::{Ipv4Addr, SocketAddrV4},
    ops::RangeInclusive,
};

use serde::Deserialize;
use turn::auth::prepare_realm;

const FILE_NAME: &str = "pvz-turn.json";

pub(super) struct Settings {
    pub(super) listen: SocketAddrV4,
    pub(super) public_ip: Ipv4Addr,
    pub(super) relay_ports: RangeInclusive<u16>,
    pub(super) realm: String,
    pub(super) secret: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileSettings {
    #[serde(default = "default_bind_ip")]
    bind_ip: String,
    #[serde(default = "default_listen_port")]
    listen_port: u16,
    public_ip: Option<String>,
    #[serde(default = "default_relay_port_min")]
    relay_port_min: u16,
    #[serde(default = "default_relay_port_max")]
    relay_port_max: u16,
    realm: Option<String>,
    secret: Option<String>,
}

fn default_bind_ip() -> String {
    "0.0.0.0".to_owned()
}

fn default_listen_port() -> u16 {
    3478
}

fn default_relay_port_min() -> u16 {
    49160
}

fn default_relay_port_max() -> u16 {
    49200
}

impl Settings {
    pub(super) fn load() -> io::Result<Self> {
        let path = env::current_exe()?.with_file_name(FILE_NAME);
        let contents = fs::read(&path).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", path.display()))
        })?;
        Self::parse(&contents)
            .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
    }

    fn parse(contents: &[u8]) -> io::Result<Self> {
        let contents = contents.strip_prefix(b"\xef\xbb\xbf").unwrap_or(contents);
        let settings: FileSettings = serde_json::from_slice(contents).map_err(|error| {
            // A deserialization error can contain an unredacted configuration value.
            invalid(format!(
                "invalid configuration at line {}, column {}",
                error.line(),
                error.column()
            ))
        })?;

        let bind_ip: Ipv4Addr = settings
            .bind_ip
            .parse()
            .ok()
            .filter(|ip: &Ipv4Addr| !ip.is_multicast() && !ip.is_broadcast())
            .ok_or_else(|| invalid("bind_ip must be a local IPv4 address or 0.0.0.0"))?;
        let public_ip: Ipv4Addr = settings
            .public_ip
            .ok_or_else(|| invalid("public_ip is required"))?
            .parse()
            .ok()
            .filter(|ip| is_public_ipv4(*ip))
            .ok_or_else(|| invalid("public_ip must be a public unicast IPv4 address"))?;
        if settings.listen_port == 0 {
            return Err(invalid("listen_port must be nonzero"));
        }
        if settings.relay_port_min == 0 || settings.relay_port_max == 0 {
            return Err(invalid("relay_port_min and relay_port_max must be nonzero"));
        }
        if settings.relay_port_min > settings.relay_port_max {
            return Err(invalid(
                "relay_port_min must be less than or equal to relay_port_max",
            ));
        }
        let relay_ports = settings.relay_port_min..=settings.relay_port_max;
        if relay_ports.contains(&settings.listen_port) {
            return Err(invalid("listen_port must be outside the relay port range"));
        }

        let realm = settings.realm.ok_or_else(|| invalid("realm is required"))?;
        if realm.trim().is_empty() {
            return Err(invalid("realm must be nonempty"));
        }
        let realm = prepare_realm(&realm)
            .map_err(|_| invalid("realm must be a valid TURN realm shorter than 128 characters"))?;
        let secret = settings
            .secret
            .ok_or_else(|| invalid("secret is required"))?;
        if secret.trim().is_empty() {
            return Err(invalid("secret must be nonempty"));
        }

        Ok(Self {
            listen: SocketAddrV4::new(bind_ip, settings.listen_port),
            public_ip,
            relay_ports,
            realm,
            secret,
        })
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_documentation() {
        return false;
    }
    match ip.octets() {
        [192, 0, 0, 9 | 10] => true,
        [0 | 224..=255, ..]
        | [100, 64..=127, ..]
        | [192, 0, 0, _]
        | [192, 88, 99, _]
        | [198, 18..=19, ..] => false,
        _ => true,
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_defaults_and_preserves_the_secret() {
        let settings = Settings::parse(
            b"\xef\xbb\xbf{\"public_ip\":\"8.8.4.4\",\"realm\":\"turn.example.test\",\"secret\":\" secret \"}",
        )
        .unwrap();
        assert_eq!(
            settings.listen,
            SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 3478)
        );
        assert_eq!(settings.public_ip, Ipv4Addr::new(8, 8, 4, 4));
        assert_eq!(settings.relay_ports, 49160..=49200);
        assert_eq!(settings.realm, "turn.example.test");
        assert_eq!(settings.secret, " secret ");
    }

    #[test]
    fn rejects_bad_configuration_with_sanitized_errors() {
        let valid = r#""public_ip":"8.8.4.4","realm":"turn.example.test","secret":"secret""#;
        for (extra, field) in [
            (r#""bind_ip":"::1""#, "bind_ip"),
            (r#""listen_port":0"#, "listen_port"),
            (r#""listen_port":49160"#, "listen_port"),
            (r#""relay_port_max":0"#, "relay_port_max"),
            (r#""relay_port_min":49201"#, "relay_port_min"),
            (r#""never-log-this":"never-log-this""#, "line 1"),
        ] {
            let json = format!("{{{valid},{extra}}}");
            let error = Settings::parse(json.as_bytes()).err().unwrap().to_string();
            assert!(error.contains(field), "{error}");
            assert!(!error.contains("never-log-this"));
        }
        assert!(
            Settings::parse(
                br#"{"public_ip":"203.0.113.1","realm":"turn.example.test","secret":"test"}"#
            )
            .is_err()
        );
        assert!(
            Settings::parse(br#"{"public_ip":"8.8.4.4","realm":"turn.example.test","secret":" "}"#)
                .is_err()
        );
        assert!(Settings::parse(br#"{"public_ip":"8.8.4.4","secret":"test"}"#).is_err());
        assert!(Settings::parse(br#"{"realm":"turn.example.test","secret":"test"}"#).is_err());
    }
}
