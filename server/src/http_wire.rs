use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use std::{
    io::ErrorKind,
    sync::{Arc, OnceLock},
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, BufReader},
    net::TcpStream,
};
use tokio_rustls::TlsConnector;
use url::Url;
type Socket = tokio_tungstenite::MaybeTlsStream<TcpStream>;
type Code = &'static str;
const MAX_VERSION_HEADERS: usize = 16 * 1024;
const INVALID_SERVER: &str = "INVALID_SERVER";
const UNAVAILABLE: &str = "UNAVAILABLE";
const INVALID_RESPONSE: &str = "INVALID_RESPONSE";
fn tls_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            Arc::new(
                ClientConfig::builder()
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )
        })
        .clone()
}

pub(super) async fn connect(address: &Url) -> Result<Socket, Code> {
    let host = address.host_str().ok_or(INVALID_SERVER)?;
    let host = host
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .unwrap_or(host);
    let port = address.port_or_known_default().ok_or(INVALID_SERVER)?;
    let tcp = TcpStream::connect((host, port))
        .await
        .map_err(|error| match error.kind() {
            ErrorKind::ConnectionRefused => "CONNECTION_REFUSED",
            _ => UNAVAILABLE,
        })?;
    let _ = tcp.set_nodelay(true);
    crate::network::enable_tcp_keepalive(&tcp);
    if address.scheme() == "http" {
        return Ok(Socket::Plain(tcp));
    }
    let hostname = ServerName::try_from(host.to_owned()).map_err(|_| INVALID_SERVER)?;
    TlsConnector::from(tls_config())
        .connect(hostname, tcp)
        .await
        .map(Socket::Rustls)
        .map_err(|error| match error.kind() {
            ErrorKind::InvalidData => "TLS",
            _ => UNAVAILABLE,
        })
}

#[cfg_attr(not(feature = "online-client"), allow(dead_code))]
pub(super) struct HttpHead {
    pub status: u16,
    pub length: Option<u64>,
    pub chunked: bool,
    pub location: Option<String>,
    pub config_hash: Option<String>,
    pub retry_after: Option<String>,
    pub etag: Option<String>,
    pub content_type: Option<String>,
    pub accept_ranges: Option<String>,
    pub content_range: Option<String>,
    pub gzip: bool,
}

pub(super) async fn read_http_head(reader: &mut BufReader<Socket>) -> Result<HttpHead, Code> {
    let mut head = Vec::new();
    loop {
        let start = head.len();
        (&mut *reader)
            .take((MAX_VERSION_HEADERS + 1 - start) as u64)
            .read_until(b'\n', &mut head)
            .await
            .map_err(|_| UNAVAILABLE)?;
        if head.len() > MAX_VERSION_HEADERS {
            return Err(INVALID_RESPONSE);
        }
        if head.len() == start || !head.ends_with(b"\n") {
            return Err(UNAVAILABLE);
        }
        if &head[start..] == b"\r\n" {
            break;
        }
    }
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut parsed = httparse::Response::new(&mut headers);
    if !parsed.parse(&head).is_ok_and(|status| status.is_complete()) {
        return Err(INVALID_RESPONSE);
    }
    let status = parsed.code.ok_or(INVALID_RESPONSE)?;
    let mut length = None;
    let mut chunked = false;
    let mut location = None;
    let mut config_hash = None;
    let mut retry_after = None;
    let mut etag = None;
    let mut content_type = None;
    let mut accept_ranges = None;
    let mut content_range = None;
    let mut gzip = false;
    for header in parsed.headers {
        if header.name.eq_ignore_ascii_case("Content-Length") {
            if length.is_some() {
                return Err(INVALID_RESPONSE);
            }
            let value = std::str::from_utf8(header.value)
                .ok()
                .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or(INVALID_RESPONSE)?;
            length = Some(value);
        } else if header.name.eq_ignore_ascii_case("Transfer-Encoding") {
            if chunked || !header.value.eq_ignore_ascii_case(b"chunked") {
                return Err(INVALID_RESPONSE);
            }
            chunked = true;
        } else if header.name.eq_ignore_ascii_case("X-Config-Hash") {
            config_hash = std::str::from_utf8(header.value).ok().map(str::to_owned);
        } else if header.name.eq_ignore_ascii_case("Content-Encoding") {
            gzip = header.value.eq_ignore_ascii_case(b"gzip");
        } else if header.name.eq_ignore_ascii_case("Location") {
            location = std::str::from_utf8(header.value)
                .ok()
                .map(|value| value.trim().to_owned());
        } else if header.name.eq_ignore_ascii_case("Retry-After") {
            retry_after = std::str::from_utf8(header.value)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
        } else if header.name.eq_ignore_ascii_case("ETag") {
            etag = std::str::from_utf8(header.value)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
        } else if header.name.eq_ignore_ascii_case("Content-Type") {
            content_type = std::str::from_utf8(header.value)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
        } else if header.name.eq_ignore_ascii_case("Accept-Ranges") {
            accept_ranges = std::str::from_utf8(header.value)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
        } else if header.name.eq_ignore_ascii_case("Content-Range") {
            content_range = std::str::from_utf8(header.value)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
        }
    }
    if chunked && length.is_some() {
        return Err(INVALID_RESPONSE);
    }
    Ok(HttpHead {
        status,
        length,
        chunked,
        location,
        config_hash,
        retry_after,
        etag,
        content_type,
        accept_ranges,
        content_range,
        gzip,
    })
}

pub(super) async fn read_body_limited(
    reader: &mut (impl AsyncBufRead + Unpin),
    length: Option<u64>,
    chunked: bool,
    max_bytes: usize,
) -> Result<Vec<u8>, Code> {
    if chunked {
        let mut body = Vec::new();
        let mut line = Vec::new();
        loop {
            line.clear();
            (&mut *reader)
                .take(129)
                .read_until(b'\n', &mut line)
                .await
                .map_err(|_| UNAVAILABLE)?;
            if line.len() > 128 {
                return Err(INVALID_RESPONSE);
            }
            if !line.ends_with(b"\n") {
                return Err(UNAVAILABLE);
            }
            let Ok(httparse::Status::Complete((_, size))) = httparse::parse_chunk_size(&line)
            else {
                return Err(INVALID_RESPONSE);
            };
            if size > (max_bytes - body.len()) as u64 {
                return Err(INVALID_RESPONSE);
            }
            if size == 0 {
                let mut remaining = MAX_VERSION_HEADERS;
                loop {
                    line.clear();
                    (&mut *reader)
                        .take((remaining + 1) as u64)
                        .read_until(b'\n', &mut line)
                        .await
                        .map_err(|_| UNAVAILABLE)?;
                    if line.len() > remaining {
                        return Err(INVALID_RESPONSE);
                    }
                    if !line.ends_with(b"\n") {
                        return Err(UNAVAILABLE);
                    }
                    if !line.ends_with(b"\r\n") {
                        return Err(INVALID_RESPONSE);
                    }
                    if line == b"\r\n" {
                        return Ok(body);
                    }
                    remaining -= line.len();
                }
            }
            let start = body.len();
            body.resize(start + size as usize, 0);
            reader
                .read_exact(&mut body[start..])
                .await
                .map_err(|_| UNAVAILABLE)?;
            let mut ending = [0; 2];
            reader
                .read_exact(&mut ending)
                .await
                .map_err(|_| UNAVAILABLE)?;
            if ending != *b"\r\n" {
                return Err(INVALID_RESPONSE);
            }
        }
    } else if let Some(length) = length {
        if length > max_bytes as u64 {
            return Err(INVALID_RESPONSE);
        }
        let mut body = vec![0; length as usize];
        reader
            .read_exact(&mut body)
            .await
            .map_err(|_| UNAVAILABLE)?;
        Ok(body)
    } else {
        let mut body = Vec::new();
        reader
            .take((max_bytes + 1) as u64)
            .read_to_end(&mut body)
            .await
            .map_err(|_| UNAVAILABLE)?;
        if body.len() > max_bytes {
            return Err(INVALID_RESPONSE);
        }
        Ok(body)
    }
}
