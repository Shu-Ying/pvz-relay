use std::{
    ffi::{CStr, c_char},
    fmt::Write as _,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use ring::digest::{Context, SHA256};
use serde::Deserialize;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::oneshot,
    task::JoinHandle,
    time::timeout,
};
use url::{Position, Url};

use super::{
    net::{Code, INVALID_RESPONSE, TIMEOUT, UNAVAILABLE, connect, error_line, runtime},
    settings::METADATA_ORIGIN,
};

const VERSION_CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const DOWNLOAD_IDLE_WINDOW: Duration = Duration::from_secs(60);
const MAX_VERSION_BODY: usize = 64 * 1024;
const MAX_REDIRECTS: usize = 5;

#[derive(Deserialize)]
struct VersionPlatform {
    url: String,
    sha256: String,
}

#[derive(Deserialize)]
struct VersionManifest {
    latest_version: String,
    min_protocol: u32,
    #[serde(default)]
    changelog: String,
    windows: VersionPlatform,
    android: VersionPlatform,
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("string writer");
    }
    out
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) use crate::http_wire::{HttpHead, read_body_limited, read_http_head};
fn safe_etag(tag: &str) -> bool {
    let raw = tag.strip_prefix("W/").unwrap_or(tag);
    tag.len() <= 1024 && raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"')
        && raw[1..raw.len()-1].bytes().all(|b| b.is_ascii_graphic() && b != b'"')
}

async fn fetch_version_manifest(address: &Url, validator: Option<&str>) -> Result<String, Code> {
    let endpoint = address.join("/version.json").map_err(|_| UNAVAILABLE)?;
    let mut socket = connect(address).await?;
    let authority = &endpoint[Position::BeforeHost..Position::AfterPort];
    let conditional = validator.filter(|tag| safe_etag(tag))
        .map(|tag| format!("If-None-Match: {tag}\r\n")).unwrap_or_default();
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {authority}\r\n{conditional}Accept: application/json\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        endpoint.path()
    );
    socket
        .write_all(request.as_bytes())
        .await
        .map_err(|_| UNAVAILABLE)?;
    let mut reader = BufReader::new(socket);
    let HttpHead { status, length, chunked, etag, .. } = read_http_head(&mut reader).await?;
    let tag = etag.as_deref().filter(|tag| safe_etag(tag))
        .map(|tag| hex_encode(tag.as_bytes())).unwrap_or_else(|| "-".into());
    if status == 304 {
        return Ok(format!("NOT_MODIFIED\n{tag}\n"));
    }
    if status != 200 {
        return Err(UNAVAILABLE);
    }
    let body = read_body_limited(&mut reader, length, chunked, MAX_VERSION_BODY).await?;
    let manifest: VersionManifest = serde_json::from_slice(&body).map_err(|_| INVALID_RESPONSE)?;
    if manifest.latest_version.trim().is_empty()
        || !Url::parse(&manifest.android.url).is_ok_and(|url| update_url_allowed(&url))
        || !valid_sha256(&manifest.windows.sha256)
        || !valid_sha256(&manifest.android.sha256)
    {
        return Err(INVALID_RESPONSE);
    }
    let changelog = if manifest.changelog.is_empty() {
        "-".to_owned()
    } else {
        hex_encode(manifest.changelog.as_bytes())
    };
    Ok(format!(
        "OK\n{} {} {} {} {} {} {} {tag}\n",
        hex_encode(manifest.latest_version.trim().as_bytes()),
        manifest.min_protocol,
        hex_encode(manifest.windows.url.as_bytes()),
        manifest.windows.sha256.to_ascii_lowercase(),
        hex_encode(manifest.android.url.as_bytes()),
        manifest.android.sha256.to_ascii_lowercase(),
        changelog,
    ))
}

pub struct UpdateCheck {
    result: Option<oneshot::Receiver<String>>,
    ready: Option<String>,
    task: Option<JoinHandle<()>>,
}

impl UpdateCheck {
    fn failure(code: Code) -> Self {
        Self {
            result: None,
            ready: Some(error_line(code)),
            task: None,
        }
    }

    fn start(address: Url, validator: Option<String>) -> Result<Self, Code> {
        let (sender, result) = oneshot::channel();
        let task = runtime()?.spawn(async move {
            let reply = timeout(VERSION_CHECK_TIMEOUT, fetch_version_manifest(&address, validator.as_deref()))
                .await
                .unwrap_or(Err(TIMEOUT));
            let _ = sender.send(reply.unwrap_or_else(error_line));
        });
        Ok(Self {
            result: Some(result),
            ready: None,
            task: Some(task),
        })
    }
}

impl Drop for UpdateCheck {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_update_check_open(if_none_match: *const c_char) -> *mut UpdateCheck {
    let validator = if if_none_match.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(if_none_match) }.to_str().ok().filter(|tag| safe_etag(tag)).map(str::to_owned)
    };
    let check = Url::parse(METADATA_ORIGIN)
        .map_err(|_| UNAVAILABLE)
        .and_then(|address| UpdateCheck::start(address, validator));
    Box::into_raw(Box::new(check.unwrap_or_else(UpdateCheck::failure)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_update_check_free(check: *mut UpdateCheck) {
    if !check.is_null() {
        drop(unsafe { Box::from_raw(check) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_update_check_poll(
    check: *mut UpdateCheck,
    out: *mut u8,
    len: usize,
) -> isize {
    let Some(check) = (unsafe { check.as_mut() }) else {
        return -1;
    };
    if let Some(receiver) = &mut check.result {
        match receiver.try_recv() {
            Ok(text) => check.ready = Some(text),
            Err(oneshot::error::TryRecvError::Empty) => return 0,
            Err(oneshot::error::TryRecvError::Closed) => {
                check.ready = Some(error_line(UNAVAILABLE));
            }
        }
        check.result = None;
    }
    let Some(text) = &check.ready else {
        return -1;
    };
    if out.is_null() || text.len() > len {
        return -2;
    }
    unsafe { ptr::copy_nonoverlapping(text.as_ptr(), out, text.len()) };
    let written = text.len() as isize;
    check.ready = None;
    written
}

fn part_path(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

async fn stream_to_file(
    reader: &mut (impl AsyncBufRead + Unpin),
    length: Option<u64>,
    chunked: bool,
    file: &mut impl std::io::Write,
    hasher: &mut Context,
    downloaded: &AtomicU64,
) -> Result<(), Code> {
    let mut buf = vec![0_u8; 64 * 1024];
    if chunked {
        let mut line = Vec::new();
        loop {
            line.clear();
            reader
                .read_until(b'\n', &mut line)
                .await
                .map_err(|_| UNAVAILABLE)?;
            let Ok(httparse::Status::Complete((_, mut remaining))) =
                httparse::parse_chunk_size(&line)
            else {
                return Err(INVALID_RESPONSE);
            };
            if remaining == 0 {
                loop {
                    line.clear();
                    reader
                        .read_until(b'\n', &mut line)
                        .await
                        .map_err(|_| UNAVAILABLE)?;
                    if !line.ends_with(b"\r\n") {
                        return Err(INVALID_RESPONSE);
                    }
                    if line == b"\r\n" {
                        return Ok(());
                    }
                }
            }
            while remaining > 0 {
                let to_read = (remaining as usize).min(buf.len());
                let n = reader
                    .read(&mut buf[..to_read])
                    .await
                    .map_err(|_| UNAVAILABLE)?;
                if n == 0 {
                    return Err(UNAVAILABLE);
                }
                file.write_all(&buf[..n]).map_err(|_| "IO")?;
                hasher.update(&buf[..n]);
                downloaded.fetch_add(n as u64, Ordering::Relaxed);
                remaining -= n as u64;
            }
            let mut ending = [0; 2];
            reader
                .read_exact(&mut ending)
                .await
                .map_err(|_| UNAVAILABLE)?;
            if ending != *b"\r\n" {
                return Err(INVALID_RESPONSE);
            }
        }
    } else if let Some(mut remaining) = length {
        while remaining > 0 {
            let to_read = (remaining as usize).min(buf.len());
            let n = reader
                .read(&mut buf[..to_read])
                .await
                .map_err(|_| UNAVAILABLE)?;
            if n == 0 {
                return Err(UNAVAILABLE);
            }
            file.write_all(&buf[..n]).map_err(|_| "IO")?;
            hasher.update(&buf[..n]);
            downloaded.fetch_add(n as u64, Ordering::Relaxed);
            remaining -= n as u64;
        }
        Ok(())
    } else {
        loop {
            let n = reader.read(&mut buf).await.map_err(|_| UNAVAILABLE)?;
            if n == 0 {
                return Ok(());
            }
            file.write_all(&buf[..n]).map_err(|_| "IO")?;
            hasher.update(&buf[..n]);
            downloaded.fetch_add(n as u64, Ordering::Relaxed);
        }
    }
}

fn update_url_allowed(url: &Url) -> bool {
    url.scheme() == "https" && url.host().is_some() && url.username().is_empty() && url.password().is_none()
}

async fn download_and_verify(
    mut url: Url,
    dest: PathBuf,
    expected_sha256: String,
    downloaded: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
) -> Result<String, Code> {
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|_| "IO")?;
    }
    let part = part_path(&dest);
    let _ = fs::remove_file(&part);

    let result: Result<(), Code> = async {
        let mut reader = None;
        let mut meta = None;
        for _ in 0..=MAX_REDIRECTS {
            if !update_url_allowed(&url) {
                return Err("INVALID_URL");
            }
            let mut socket = connect(&url).await?;
            let authority = &url[Position::BeforeHost..Position::AfterPort];
            let target = match url.query() {
                Some(q) => format!("{}?{q}", url.path()),
                None => url.path().to_owned(),
            };
            let request = format!(
                "GET {target} HTTP/1.1\r\nHost: {authority}\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
            );
            socket
                .write_all(request.as_bytes())
                .await
                .map_err(|_| UNAVAILABLE)?;
            let mut buf_reader = BufReader::new(socket);
            let HttpHead { status, length, chunked, location, .. } = read_http_head(&mut buf_reader).await?;
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let Some(next) = location else {
                    return Err(INVALID_RESPONSE);
                };
                url = url.join(&next).map_err(|_| INVALID_RESPONSE)?;
                continue;
            }
            if status != 200 {
                return Err(UNAVAILABLE);
            }
            meta = Some((length, chunked));
            reader = Some(buf_reader);
            break;
        }
        let (Some(mut reader), Some((length, chunked))) = (reader, meta) else {
            return Err(INVALID_RESPONSE);
        };
        total.store(length.unwrap_or(0), Ordering::Relaxed);
        downloaded.store(0, Ordering::Relaxed);

        let output = fs::File::create(&part).map_err(|_| "IO")?;
        let mut file = std::io::BufWriter::with_capacity(256 * 1024, output);
        let mut hasher = Context::new(&SHA256);
        stream_to_file(
            &mut reader,
            length,
            chunked,
            &mut file,
            &mut hasher,
            &downloaded,
        )
        .await?;
        file.flush().map_err(|_| "IO")?;
        drop(file);

        let actual = hex_encode(hasher.finish().as_ref());
        if !actual.eq_ignore_ascii_case(&expected_sha256) {
            return Err("SHA256_MISMATCH");
        }
        let _ = fs::remove_file(&dest);
        fs::rename(&part, &dest).map_err(|_| "IO")?;
        Ok(())
    }
    .await;

    if let Err(code) = result {
        let _ = fs::remove_file(&part);
        return Err(code);
    }
    Ok("OK\n".to_owned())
}

pub struct UpdateDownload {
    result: Option<oneshot::Receiver<String>>,
    ready: Option<String>,
    task: Option<JoinHandle<()>>,
    part_file: Option<PathBuf>,
    downloaded: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
}

impl UpdateDownload {
    fn failure(code: Code) -> Self {
        Self {
            result: None,
            ready: Some(error_line(code)),
            task: None,
            part_file: None,
            downloaded: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(0)),
        }
    }

    fn start(url: Url, dest: PathBuf, expected_sha256: String) -> Result<Self, Code> {
        let (sender, result) = oneshot::channel();
        let downloaded = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(0));
        let part = part_path(&dest);
        let dl_downloaded = Arc::clone(&downloaded);
        let dl_total = Arc::clone(&total);
        let task = runtime()?.spawn(async move {
            let transfer = download_and_verify(
                url, dest, expected_sha256, Arc::clone(&dl_downloaded), dl_total,
            );
            tokio::pin!(transfer);
            // Keep the same request alive while even a slow connection makes progress.
            let mut previous = 0;
            let reply = loop {
                if let Ok(result) = timeout(DOWNLOAD_IDLE_WINDOW, transfer.as_mut()).await {
                    break result;
                }
                let current = dl_downloaded.load(Ordering::Relaxed);
                if current == previous {
                    break Err(TIMEOUT);
                }
                previous = current;
            };
            let _ = sender.send(reply.unwrap_or_else(error_line));
        });
        Ok(Self {
            result: Some(result),
            ready: None,
            task: Some(task),
            part_file: Some(part),
            downloaded,
            total,
        })
    }
}

impl Drop for UpdateDownload {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
        if let Some(part) = &self.part_file {
            let _ = fs::remove_file(part);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_update_download_open(
    url: *const c_char,
    dest_path: *const c_char,
    expected_sha256: *const c_char,
) -> *mut UpdateDownload {
    let dl = (|| {
        if url.is_null() || dest_path.is_null() || expected_sha256.is_null() {
            return Err("INVALID_URL");
        }
        let url_str = unsafe { CStr::from_ptr(url) }
            .to_str()
            .map_err(|_| "INVALID_URL")?;
        let dest_str = unsafe { CStr::from_ptr(dest_path) }
            .to_str()
            .map_err(|_| "IO")?;
        let sha_str = unsafe { CStr::from_ptr(expected_sha256) }
            .to_str()
            .map_err(|_| "SHA256_MISMATCH")?
            .trim();
        if dest_str.is_empty() {
            return Err("IO");
        }
        if !valid_sha256(sha_str) {
            return Err("SHA256_MISMATCH");
        }
        let parsed_url = Url::parse(url_str).map_err(|_| "INVALID_URL")?;
        if !update_url_allowed(&parsed_url) {
            return Err("INVALID_URL");
        }
        UpdateDownload::start(parsed_url, PathBuf::from(dest_str), sha_str.to_ascii_lowercase())
    })();
    Box::into_raw(Box::new(dl.unwrap_or_else(UpdateDownload::failure)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_update_download_free(dl: *mut UpdateDownload) {
    if !dl.is_null() {
        drop(unsafe { Box::from_raw(dl) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_update_download_progress(
    dl: *const UpdateDownload,
    downloaded: *mut u64,
    total: *mut u64,
) {
    let Some(dl) = (unsafe { dl.as_ref() }) else {
        return;
    };
    if !downloaded.is_null() {
        unsafe { *downloaded = dl.downloaded.load(Ordering::Relaxed) };
    }
    if !total.is_null() {
        unsafe { *total = dl.total.load(Ordering::Relaxed) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_update_download_poll(
    dl: *mut UpdateDownload,
    out: *mut u8,
    len: usize,
) -> isize {
    let Some(dl) = (unsafe { dl.as_mut() }) else {
        return -1;
    };
    if let Some(receiver) = &mut dl.result {
        match receiver.try_recv() {
            Ok(text) => dl.ready = Some(text),
            Err(oneshot::error::TryRecvError::Empty) => return 0,
            Err(oneshot::error::TryRecvError::Closed) => {
                dl.ready = Some(error_line(UNAVAILABLE));
            }
        }
        dl.result = None;
    }
    let Some(text) = &dl.ready else {
        return -1;
    };
    if out.is_null() || text.len() > len {
        return -2;
    }
    unsafe { ptr::copy_nonoverlapping(text.as_ptr(), out, text.len()) };
    let written = text.len() as isize;
    dl.ready = None;
    written
}

#[cfg(test)]
mod version_tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn conditional_manifest_and_cacheless_retry() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move {
            for attempt in 0..3 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0);
                }
                assert_eq!(headers.contains("If-None-Match: \"v1\"\r\n"), attempt == 0);
                let response = if attempt < 2 {
                    "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\n\r\n".to_owned()
                } else {
                    let platform = serde_json::json!({"url":"https://example.org/a","sha256":"a".repeat(64)});
                    let body = serde_json::json!({"latest_version":"2","min_protocol":34,"windows":platform,"android":platform}).to_string();
                    format!("HTTP/1.1 200 OK\r\nETag: \"v2\"\r\nContent-Length: {}\r\n\r\n{body}", body.len())
                };
                reader.get_mut().write_all(response.as_bytes()).await.unwrap();
            }
        });
        let cached = fetch_version_manifest(&url, Some("\"v1\"")).await.unwrap();
        assert_eq!(cached, "NOT_MODIFIED\n22763122\n");
        assert!(!safe_etag("\"a\"\r\nX: bad"));
        let miss = fetch_version_manifest(&url, None).await.unwrap();
        assert_eq!(miss, cached);
        let retry = fetch_version_manifest(&url, None).await.unwrap();
        assert!(retry.starts_with("OK\n") && retry.ends_with(" 22763222\n"));
        server.await.unwrap();
    }
}
