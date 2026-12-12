use std::{
    collections::BTreeSet,
    ffi::{CStr, c_char},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    net::IpAddr,
    path::Path,
    sync::Mutex,
};

use serde::{Deserialize, Serialize};
use url::{Host, Url};

type ConfigError = &'static str;
pub(super) const METADATA_ORIGIN: &str = "https://pvz.diuse.work";
pub(super) fn metadata_host(address: &Url) -> bool {
    address.host_str().is_some_and(|host| {
        METADATA_ORIGIN.strip_prefix("https://") == Some(host.trim_end_matches('.'))
    })
}

const MAX_SERVERS: usize = 32;
const MAX_FILE_BYTES: u64 = 64 * 1024;
static STORE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ServerList {
    servers: Vec<Server>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Server {
    name: String,
    address: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    allow_insecure: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    server_password: Option<String>,
}

pub(super) fn normalize_address(input: &str, allow_insecure: bool) -> Result<Url, ConfigError> {
    let input = input.trim();
    if input.is_empty()
        || input.len() > 512
        || input.starts_with('/')
        || input
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '\\' | '@'))
    {
        return Err("INVALID_SERVER");
    }
    let base = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    let mut url = Url::parse(&base).map_err(|_| "INVALID_SERVER")?;
    let scheme = match url.scheme() {
        "https" | "wss" => "https",
        "http" | "ws" => "http",
        _ => return Err("INVALID_SERVER"),
    };
    let host = url.host().ok_or("INVALID_SERVER")?;
    if url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err("INVALID_SERVER");
    }
    let local = match host {
        Host::Ipv4(ip) => private_ip(ip.into()),
        Host::Ipv6(ip) => private_ip(ip.into()),
        Host::Domain(_) => false,
    };
    if scheme == "http" && !local && !allow_insecure {
        return Err("INSECURE");
    }
    url.set_scheme(scheme).map_err(|_| "INVALID_SERVER")?;
    if url.origin().ascii_serialization().len() > 512 {
        return Err("INVALID_SERVER");
    }
    Ok(url)
}

pub(super) fn private_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unique_local() || ip.is_loopback() || ip.is_unicast_link_local(),
    }
}

fn canonical(input: &str, allow_insecure: bool) -> Result<String, ConfigError> {
    Ok(normalize_address(input, allow_insecure)?
        .origin()
        .ascii_serialization())
}

fn valid_password(password: &str) -> bool {
    password.len() <= 128 && !password.trim().is_empty() && !password.chars().any(char::is_control)
}

impl Server {
    fn validate(&mut self) -> Result<(), ConfigError> {
        self.address = canonical(&self.address, self.allow_insecure)?;
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() || self.name.len() > 128 || self.name.chars().any(char::is_control)
        {
            return Err("INVALID_NAME");
        }
        if self
            .server_password
            .as_deref()
            .is_some_and(|password| !valid_password(password))
        {
            return Err("INVALID_PASSWORD");
        }
        Ok(())
    }
}

impl ServerList {
    fn load(path: &Path) -> Result<Self, ConfigError> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    servers: Vec::new(),
                });
            }
            Err(_) => return Err("CONFIG"),
        };
        let mut contents = Vec::new();
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut contents)
            .map_err(|_| "CONFIG")?;
        if contents.len() as u64 > MAX_FILE_BYTES {
            return Err("CONFIG");
        }
        let contents = contents.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&contents);
        let mut list: Self = serde_json::from_slice(contents).map_err(|_| "CONFIG")?;
        if list.servers.len() > MAX_SERVERS {
            return Err("SERVER_LIMIT");
        }
        let mut addresses = BTreeSet::new();
        for server in &mut list.servers {
            server.validate()?;
            if !addresses.insert(server.address.as_str()) {
                return Err("SERVER_EXISTS");
            }
        }
        list.servers.retain(|server| !metadata_host(&Url::parse(&server.address).expect("validated origin")));
        Ok(list)
    }

    fn store(&self, path: &Path) -> Result<(), ConfigError> {
        let parent = path.parent().ok_or("CONFIG")?;
        fs::create_dir_all(parent).map_err(|_| "CONFIG")?;
        let temporary = parent.join(format!(
            ".relay-servers-{:032x}.tmp",
            rand::random::<u128>()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temporary).map_err(|_| "CONFIG")?;
        let result = (|| -> io::Result<()> {
            serde_json::to_writer_pretty(&mut file, self)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
            return Err("CONFIG");
        }
        Ok(())
    }

    fn save_entry(&mut self, previous: &str, mut server: Server) -> Result<String, ConfigError> {
        server.validate()?;
        if metadata_host(&Url::parse(&server.address).map_err(|_| "INVALID_SERVER")?) {
            return Err("SERVER_RETIRED");
        }
        let existing = if previous.is_empty() {
            None
        } else {
            Some(
                self.servers
                    .iter()
                    .position(|server| server.address == previous)
                    .ok_or("NOT_FOUND")?,
            )
        };
        if self.servers.iter().enumerate().any(|(index, candidate)| {
            Some(index) != existing && candidate.address == server.address
        }) {
            return Err("SERVER_EXISTS");
        }
        let address = server.address.clone();
        if let Some(existing) = existing {
            self.servers[existing] = server;
        } else {
            if self.servers.len() == MAX_SERVERS {
                return Err("SERVER_LIMIT");
            }
            self.servers.push(server);
        }
        Ok(address)
    }
}

fn valid_room(room: &str) -> bool {
    room.len() == 32
        && room
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn parse_invite(text: &str, allow_insecure: bool) -> Result<(String, String), ConfigError> {
    let text = text.trim();
    if text.len() > 2048 || text.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err("INVALID_INVITE");
    }
    let invite = Url::parse(text).map_err(|_| "INVALID_INVITE")?;
    if invite.scheme() != "pvz-relay"
        || invite.host_str() != Some("join")
        || !invite.path().is_empty()
        || invite.fragment().is_some()
        || invite.port().is_some()
        || !invite.username().is_empty()
        || invite.password().is_some()
    {
        return Err("INVALID_INVITE");
    }
    let mut address = None;
    let mut room = None;
    for (key, value) in invite.query_pairs() {
        match key.as_ref() {
            "server" if address.is_none() => address = Some(value),
            "room" if room.is_none() && valid_room(&value) => room = Some(value.into_owned()),
            _ => return Err("INVALID_INVITE"),
        }
    }
    let address = canonical(&address.ok_or("INVALID_INVITE")?, allow_insecure)?;
    Ok((address, room.ok_or("INVALID_INVITE")?))
}

fn make_invite(address: &str, room: &str) -> Result<String, ConfigError> {
    if !valid_room(room) {
        return Err("INVALID_INVITE");
    }
    let address = canonical(address, true)?;
    let mut invite = Url::parse("pvz-relay://join").expect("static invite prefix");
    invite
        .query_pairs_mut()
        .append_pair("server", &address)
        .append_pair("room", room);
    Ok(invite.into())
}

fn hex(value: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(value.len() * 2);
    for byte in value.bytes() {
        write!(encoded, "{byte:02x}").expect("string writer");
    }
    encoded
}

// The C++ callers pass NUL-terminated UTF-8 inputs and a writable output span.
unsafe fn input<'a>(value: *const c_char) -> Result<&'a str, ConfigError> {
    if value.is_null() {
        return Err("CONFIG");
    }
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map_err(|_| "CONFIG")
}

unsafe fn output(result: Result<String, ConfigError>, out: *mut u8, len: usize) -> isize {
    let bytes = result.unwrap_or_else(|error| format!("ERR {error}\n"));
    if out.is_null() || bytes.len() > len {
        return -1;
    }
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len()) };
    bytes.len() as isize
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_servers_load(
    path: *const c_char,
    out: *mut u8,
    len: usize,
) -> isize {
    let result = (|| {
        let _guard = STORE_LOCK.lock().map_err(|_| "CONFIG")?;
        let list = ServerList::load(Path::new(unsafe { input(path)? }))?;
        let mut response = String::from("OK\n");
        for server in list.servers {
            use std::fmt::Write as _;
            let password = server
                .server_password
                .as_deref()
                .map(hex)
                .unwrap_or_else(|| "-".to_owned());
            writeln!(
                response,
                "{} {} {} {password}",
                hex(&server.name),
                hex(&server.address),
                u8::from(server.allow_insecure)
            )
            .expect("string writer");
        }
        Ok(response)
    })();
    unsafe { output(result, out, len) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_servers_save(
    path: *const c_char,
    previous: *const c_char,
    name: *const c_char,
    address: *const c_char,
    password: *const c_char,
    allow_insecure: bool,
    remember: bool,
    out: *mut u8,
    len: usize,
) -> isize {
    let result = (|| {
        let _guard = STORE_LOCK.lock().map_err(|_| "CONFIG")?;
        let path = Path::new(unsafe { input(path)? });
        let password = unsafe { input(password)? };
        if !password.is_empty() && !valid_password(password) {
            return Err("INVALID_PASSWORD");
        }
        let server = Server {
            name: unsafe { input(name)? }.to_owned(),
            address: unsafe { input(address)? }.to_owned(),
            allow_insecure,
            server_password: (remember && !password.is_empty()).then(|| password.to_owned()),
        };
        let mut list = ServerList::load(path)?;
        let address = list.save_entry(unsafe { input(previous)? }, server)?;
        list.store(path)?;
        Ok(format!("OK {address}\n"))
    })();
    unsafe { output(result, out, len) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_servers_remove(
    path: *const c_char,
    address: *const c_char,
    out: *mut u8,
    len: usize,
) -> isize {
    let result = (|| {
        let _guard = STORE_LOCK.lock().map_err(|_| "CONFIG")?;
        let path = Path::new(unsafe { input(path)? });
        let address = unsafe { input(address)? };
        let mut list = ServerList::load(path)?;
        let index = list
            .servers
            .iter()
            .position(|server| server.address == address)
            .ok_or("NOT_FOUND")?;
        list.servers.remove(index);
        list.store(path)?;
        Ok("OK\n".to_owned())
    })();
    unsafe { output(result, out, len) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_normalize(
    input_address: *const c_char,
    allow_insecure: bool,
    out: *mut u8,
    len: usize,
) -> isize {
    let result = (|| {
        Ok(format!(
            "OK {}\n",
            canonical(unsafe { input(input_address)? }, allow_insecure)?
        ))
    })();
    unsafe { output(result, out, len) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_parse_invite(
    invite: *const c_char,
    allow_insecure: bool,
    out: *mut u8,
    len: usize,
) -> isize {
    let result = (|| {
        let (address, room) = parse_invite(unsafe { input(invite)? }, allow_insecure)?;
        Ok(format!("OK {address} {room}\n"))
    })();
    unsafe { output(result, out, len) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_make_invite(
    address: *const c_char,
    room: *const c_char,
    out: *mut u8,
    len: usize,
) -> isize {
    let result = (|| {
        Ok(format!(
            "OK {}\n",
            make_invite(unsafe { input(address)? }, unsafe { input(room)? })?
        ))
    })();
    unsafe { output(result, out, len) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_default_to_tls_and_require_explicit_consent_for_public_cleartext() {
        assert_eq!(
            canonical("example.test:8766", false),
            Ok("https://example.test:8766".into())
        );
        assert_eq!(
            canonical("ws://192.168.0.4:8766", false),
            Ok("http://192.168.0.4:8766".into())
        );
        assert_eq!(
            canonical("http://[fd00::1]:8766", false),
            Ok("http://[fd00::1]:8766".into())
        );
        assert_eq!(canonical("http://203.0.113.4:8766", false), Err("INSECURE"));
        assert!(canonical("http://203.0.113.4:8766", true).is_ok());
        assert!(canonical("https://user:password@example.test", false).is_err());
        assert!(canonical("https://example.test/redirect", false).is_err());
    }

    #[test]
    fn invites_carry_only_the_canonical_address_and_room() {
        let room = "aabbccddeeff00112233445566778899";
        let invite = make_invite("ws://203.0.113.4:8766", room).unwrap();
        assert_eq!(parse_invite(&invite, false), Err("INSECURE"));
        assert_eq!(
            parse_invite(&invite, true),
            Ok(("http://203.0.113.4:8766".into(), room.into()))
        );
        assert!(parse_invite(&format!("{invite}&server_password=secret"), true).is_err());
    }

    #[test]
    fn unwritten_passwords_are_absent_from_serialized_entries() {
        let settings = Server {
            name: "One".into(),
            address: "https://example.test".into(),
            allow_insecure: false,
            server_password: None,
        };
        let mut list = ServerList {
            servers: Vec::new(),
        };
        list.save_entry("", settings).unwrap();
        assert!(
            !serde_json::to_string(&list)
                .unwrap()
                .contains("server_password")
        );
        list.servers[0].server_password = Some("test password".into());
        let encoded = serde_json::to_string(&list).unwrap();
        assert_eq!(
            serde_json::from_str::<ServerList>(&encoded)
                .unwrap()
                .servers[0]
                .server_password
                .as_deref(),
            Some("test password")
        );
    }
}
