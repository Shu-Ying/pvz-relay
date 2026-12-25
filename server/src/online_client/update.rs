use std::{
    collections::{HashMap, VecDeque},
    ffi::{CStr, c_char},
    fmt::Write as _,
    fs,
    io::{Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    ptr,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use ring::digest::{Context, SHA256};
use serde::Deserialize;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{Mutex, mpsc, oneshot},
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};
use url::{Position, Url};

use super::{
    net::{Code, INVALID_RESPONSE, Socket, TIMEOUT, UNAVAILABLE, connect, error_line, runtime},
    settings::METADATA_ORIGIN,
};

const VERSION_CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const DOWNLOAD_IDLE_WINDOW: Duration = Duration::from_secs(60);
const MAX_VERSION_BODY: usize = 64 * 1024;
const MAX_REDIRECTS: usize = 5;

const PARALLEL_DOWNLOAD_THRESHOLD: u64 = 4 * 1024 * 1024;
const PARALLEL_WORKERS: usize = 6;
const CHUNK_MIN_BYTES: u64 = 4 * 1024 * 1024;
const CHUNK_MAX_BYTES: u64 = 16 * 1024 * 1024;
const CHUNK_IDLE_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_CHUNK_RETRIES: usize = 3;
const READ_BUF_SIZE: usize = 64 * 1024;
const WRITE_BLOCK_MAX: usize = 128 * 1024;
const WRITE_CHANNEL_CAPACITY: usize = 32;
const HASH_BUF_SIZE: usize = 256 * 1024;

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

static NEXT_DOWNLOAD_RUN_ID: AtomicU64 = AtomicU64::new(1);

fn next_download_run_id() -> u64 {
    NEXT_DOWNLOAD_RUN_ID.fetch_add(1, Ordering::Relaxed)
}

fn unique_part_path(dest: &Path, run_id: u64) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    os.push(format!(".part.{pid}.{run_id}.{nanos:08x}"));
    PathBuf::from(os)
}

fn active_downloads() -> &'static std::sync::Mutex<HashMap<PathBuf, u64>> {
    static REGISTRY: OnceLock<std::sync::Mutex<HashMap<PathBuf, u64>>> = OnceLock::new();
    REGISTRY.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn register_active_download(dest: &Path, run_id: u64) {
    let mut guard = active_downloads().lock().unwrap_or_else(|e| e.into_inner());
    guard.insert(dest.to_path_buf(), run_id);
}

fn unregister_active_download(dest: &Path, run_id: u64) {
    let mut guard = active_downloads().lock().unwrap_or_else(|e| e.into_inner());
    if guard.get(dest).copied() == Some(run_id) {
        guard.remove(dest);
    }
}

fn is_download_still_owned(dest: &Path, run_id: u64, cancelled: &AtomicBool) -> bool {
    if cancelled.load(Ordering::Acquire) {
        return false;
    }
    let guard = active_downloads().lock().unwrap_or_else(|e| e.into_inner());
    guard.get(dest).copied() == Some(run_id)
}

struct ActiveDownloadGuard {
    dest: PathBuf,
    run_id: u64,
}

impl ActiveDownloadGuard {
    fn new(dest: PathBuf, run_id: u64) -> Self {
        register_active_download(&dest, run_id);
        Self { dest, run_id }
    }
}

impl Drop for ActiveDownloadGuard {
    fn drop(&mut self) {
        unregister_active_download(&self.dest, self.run_id);
    }
}

fn commit_part_to_dest(
    part: &Path,
    dest: &Path,
    run_id: u64,
    cancelled: &AtomicBool,
) -> Result<(), Code> {
    let mut guard = active_downloads().lock().unwrap_or_else(|e| e.into_inner());
    if cancelled.load(Ordering::Acquire) || guard.get(dest).copied() != Some(run_id) {
        drop(guard);
        let _ = fs::remove_file(part);
        return Err("CANCELLED");
    }
    let _ = fs::remove_file(dest);
    let res = fs::rename(part, dest);
    if guard.get(dest).copied() == Some(run_id) {
        guard.remove(dest);
    }
    drop(guard);
    if res.is_err() {
        let _ = fs::remove_file(part);
        return Err("IO");
    }
    Ok(())
}

fn update_display_high_water(display: &AtomicU64, real: u64, total: u64) {
    let clamped = if total > 0 { real.min(total) } else { real };
    display.fetch_max(clamped, Ordering::Relaxed);
}

#[derive(Clone, Copy)]
struct DownloadConfig {
    parallel_threshold: u64,
    workers: usize,
    chunk_min_bytes: u64,
    chunk_max_bytes: u64,
    chunk_idle_timeout: Duration,
    max_chunk_retries: usize,
    retry_backoff_base: Duration,
    url_allowed: fn(&Url) -> bool,
}

impl DownloadConfig {
    const PRODUCTION: Self = Self {
        parallel_threshold: PARALLEL_DOWNLOAD_THRESHOLD,
        workers: PARALLEL_WORKERS,
        chunk_min_bytes: CHUNK_MIN_BYTES,
        chunk_max_bytes: CHUNK_MAX_BYTES,
        chunk_idle_timeout: CHUNK_IDLE_TIMEOUT,
        max_chunk_retries: MAX_CHUNK_RETRIES,
        retry_backoff_base: Duration::from_millis(500),
        url_allowed: update_url_allowed,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ContentRange {
    start: u64,
    end: u64,
    total: u64,
}

fn parse_content_range(value: &str) -> Option<ContentRange> {
    let trimmed = value.trim();
    let (unit, rest) = trimmed.split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (range_part, total_part) = rest.trim().split_once('/')?;
    let (start_str, end_str) = range_part.split_once('-')?;
    if !start_str.bytes().all(|b| b.is_ascii_digit())
        || !end_str.bytes().all(|b| b.is_ascii_digit())
        || !total_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let start = start_str.parse::<u64>().ok()?;
    let end = end_str.parse::<u64>().ok()?;
    let total = total_part.parse::<u64>().ok()?;
    if start > end || end >= total {
        return None;
    }
    Some(ContentRange { start, end, total })
}

struct WriteChunk {
    offset: u64,
    data: Vec<u8>,
}

struct CancelOnDrop {
    flag: Arc<AtomicBool>,
    armed: bool,
}

impl CancelOnDrop {
    fn new(flag: Arc<AtomicBool>) -> Self {
        Self { flag, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.flag.store(true, Ordering::Release);
        }
    }
}

struct AttemptProgress<'a> {
    downloaded: &'a AtomicU64,
    display_downloaded: &'a AtomicU64,
    total: &'a AtomicU64,
    activity: &'a AtomicU64,
    added: u64,
    committed: bool,
}

impl<'a> AttemptProgress<'a> {
    fn new(
        downloaded: &'a AtomicU64,
        display_downloaded: &'a AtomicU64,
        total: &'a AtomicU64,
        activity: &'a AtomicU64,
    ) -> Self {
        Self {
            downloaded,
            display_downloaded,
            total,
            activity,
            added: 0,
            committed: false,
        }
    }

    fn add(&mut self, bytes: u64) {
        self.added += bytes;
        let real = self.downloaded.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.activity.fetch_add(bytes, Ordering::Relaxed);
        update_display_high_water(
            self.display_downloaded,
            real,
            self.total.load(Ordering::Relaxed),
        );
    }

    fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for AttemptProgress<'_> {
    fn drop(&mut self) {
        if !self.committed && self.added > 0 {
            self.downloaded.fetch_sub(self.added, Ordering::Relaxed);
        }
    }
}

async fn send_get_head(
    url: &Url,
    range: Option<&str>,
    io_timeout: Option<Duration>,
) -> Result<(BufReader<Socket>, HttpHead), Code> {
    let fut = async {
        let mut socket = connect(url).await?;
        let authority = &url[Position::BeforeHost..Position::AfterPort];
        let target = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_owned(),
        };
        let range_header = range
            .map(|value| format!("Range: {value}\r\n"))
            .unwrap_or_default();
        let request = format!(
            "GET {target} HTTP/1.1\r\nHost: {authority}\r\n{range_header}Accept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
        );
        socket
            .write_all(request.as_bytes())
            .await
            .map_err(|_| UNAVAILABLE)?;
        let mut reader = BufReader::new(socket);
        let head = read_http_head(&mut reader).await?;
        Ok((reader, head))
    };
    match io_timeout {
        Some(limit) => timeout(limit, fut).await.unwrap_or(Err(TIMEOUT)),
        None => fut.await,
    }
}

struct ProbeMeta {
    resolved_url: Url,
    total: u64,
    etag: Option<String>,
}

#[derive(Clone)]
struct TransferProgress {
    downloaded: Arc<AtomicU64>,
    display_downloaded: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    activity: Arc<AtomicU64>,
}

enum ProbeOutcome {
    Parallel(ProbeMeta),
    SingleStreamReady {
        reader: Box<BufReader<Socket>>,
        length: Option<u64>,
        chunked: bool,
    },
    FallbackSingleStream,
}

async fn probe_download_target(
    mut url: Url,
    config: DownloadConfig,
) -> Result<ProbeOutcome, Code> {
    for _ in 0..=MAX_REDIRECTS {
        if !(config.url_allowed)(&url) {
            return Err("INVALID_URL");
        }
        let (mut reader, head) =
            send_get_head(&url, Some("bytes=0-0"), Some(config.chunk_idle_timeout)).await?;
        if matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            let Some(next) = head.location else {
                return Err(INVALID_RESPONSE);
            };
            url = url.join(&next).map_err(|_| INVALID_RESPONSE)?;
            continue;
        }
        if head.status == 200 {
            return Ok(ProbeOutcome::SingleStreamReady {
                reader: Box::new(reader),
                length: head.length,
                chunked: head.chunked,
            });
        }
        if head.status == 416 {
            return Ok(ProbeOutcome::FallbackSingleStream);
        }
        if head.status == 206 {
            let range_disabled = head
                .accept_ranges
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case("none"));
            let valid_len = head.chunked || head.length.is_none_or(|len| len == 1);
            let parsed = head.content_range.as_deref().and_then(parse_content_range);
            if !range_disabled
                && valid_len
                && let Some(cr) = parsed
                && cr.start == 0
                && cr.end == 0
                && cr.total >= config.parallel_threshold
            {
                if head.chunked {
                    let _ = timeout(
                        config.chunk_idle_timeout,
                        read_body_limited(&mut reader, None, true, 16),
                    )
                    .await;
                } else {
                    let mut byte = [0_u8; 1];
                    let _ = timeout(config.chunk_idle_timeout, reader.read_exact(&mut byte)).await;
                }
                drop(reader);
                return Ok(ProbeOutcome::Parallel(ProbeMeta {
                    resolved_url: url,
                    total: cr.total,
                    etag: head.etag,
                }));
            }
            return Ok(ProbeOutcome::FallbackSingleStream);
        }
        return Err(UNAVAILABLE);
    }
    Err(INVALID_RESPONSE)
}

async fn stream_single_to_channel(
    reader: &mut (impl AsyncBufRead + Unpin),
    length: Option<u64>,
    chunked: bool,
    tx: &mpsc::Sender<Vec<u8>>,
    downloaded: &AtomicU64,
    display_downloaded: &AtomicU64,
    total: &AtomicU64,
    activity: &AtomicU64,
) -> Result<(), Code> {
    let mut buf = vec![0_u8; READ_BUF_SIZE];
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
                tx.send(buf[..n].to_vec()).await.map_err(|_| "IO")?;
                let real = downloaded.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
                activity.fetch_add(n as u64, Ordering::Relaxed);
                update_display_high_water(display_downloaded, real, total.load(Ordering::Relaxed));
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
            tx.send(buf[..n].to_vec()).await.map_err(|_| "IO")?;
            let real = downloaded.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
            activity.fetch_add(n as u64, Ordering::Relaxed);
            update_display_high_water(display_downloaded, real, total.load(Ordering::Relaxed));
            remaining -= n as u64;
        }
        Ok(())
    } else {
        loop {
            let n = reader.read(&mut buf).await.map_err(|_| UNAVAILABLE)?;
            if n == 0 {
                return Ok(());
            }
            tx.send(buf[..n].to_vec()).await.map_err(|_| "IO")?;
            let real = downloaded.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
            activity.fetch_add(n as u64, Ordering::Relaxed);
            update_display_high_water(display_downloaded, real, total.load(Ordering::Relaxed));
        }
    }
}

async fn download_single_stream(
    mut reader: BufReader<Socket>,
    length: Option<u64>,
    chunked: bool,
    dest: PathBuf,
    part: PathBuf,
    run_id: u64,
    cancelled: Arc<AtomicBool>,
    expected_sha256: String,
    progress: TransferProgress,
) -> Result<(), Code> {
    let TransferProgress {
        downloaded,
        display_downloaded,
        total,
        activity,
    } = progress;
    total.store(length.unwrap_or(0), Ordering::Relaxed);
    downloaded.store(0, Ordering::Relaxed);
    display_downloaded.store(0, Ordering::Relaxed);

    let completed = Arc::new(AtomicBool::new(false));
    let mut cancel_guard = CancelOnDrop::new(Arc::clone(&cancelled));
    let (write_tx, mut write_rx) = mpsc::channel::<Vec<u8>>(WRITE_CHANNEL_CAPACITY);

    let writer_part = part.clone();
    let writer_dest = dest.clone();
    let writer_completed = Arc::clone(&completed);
    let writer_cancelled = Arc::clone(&cancelled);
    let writer_handle = tokio::task::spawn_blocking(move || -> Result<(), Code> {
        if !is_download_still_owned(&writer_dest, run_id, &writer_cancelled) {
            return Err("CANCELLED");
        }
        if let Some(parent) = writer_dest.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|_| "IO")?;
        }
        let _ = fs::remove_file(&writer_part);
        let output = fs::File::create(&writer_part).map_err(|_| "IO")?;
        let mut file = std::io::BufWriter::with_capacity(HASH_BUF_SIZE, output);
        let mut hasher = Context::new(&SHA256);
        let mut io_failed = false;
        let mut aborted = false;

        while let Some(block) = write_rx.blocking_recv() {
            if !is_download_still_owned(&writer_dest, run_id, &writer_cancelled) {
                aborted = true;
                break;
            }
            if file.write_all(&block).is_err() {
                io_failed = true;
                break;
            }
            hasher.update(&block);
        }

        if aborted || !is_download_still_owned(&writer_dest, run_id, &writer_cancelled) {
            drop(file);
            let _ = fs::remove_file(&writer_part);
            return Err("CANCELLED");
        }
        if io_failed || !writer_completed.load(Ordering::Acquire) {
            drop(file);
            let _ = fs::remove_file(&writer_part);
            return Err("IO");
        }
        if file.flush().is_err() {
            drop(file);
            let _ = fs::remove_file(&writer_part);
            return Err("IO");
        }
        drop(file);

        let actual = hex_encode(hasher.finish().as_ref());
        if !actual.eq_ignore_ascii_case(&expected_sha256) {
            let _ = fs::remove_file(&writer_part);
            return Err("SHA256_MISMATCH");
        }
        commit_part_to_dest(&writer_part, &writer_dest, run_id, &writer_cancelled)
    });

    let stream_res = stream_single_to_channel(
        &mut reader,
        length,
        chunked,
        &write_tx,
        &downloaded,
        &display_downloaded,
        &total,
        &activity,
    )
    .await;

    if let Err(code) = stream_res {
        cancelled.store(true, Ordering::Release);
        drop(write_tx);
        let writer_res = writer_handle.await;
        if let Ok(Err("IO")) = writer_res
            && code == "IO"
        {
            return Err("IO");
        }
        return Err(code);
    }

    completed.store(true, Ordering::Release);
    cancel_guard.disarm();
    drop(write_tx);

    match writer_handle.await {
        Ok(res) => res,
        Err(_) => {
            let _ = fs::remove_file(&part);
            Err("IO")
        }
    }
}

async fn open_single_stream(
    mut url: Url,
    config: DownloadConfig,
) -> Result<(BufReader<Socket>, Option<u64>, bool), Code> {
    for _ in 0..=MAX_REDIRECTS {
        if !(config.url_allowed)(&url) {
            return Err("INVALID_URL");
        }
        let (reader, head) = send_get_head(&url, None, None).await?;
        if matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            let Some(next) = head.location else {
                return Err(INVALID_RESPONSE);
            };
            url = url.join(&next).map_err(|_| INVALID_RESPONSE)?;
            continue;
        }
        if head.status != 200 {
            return Err(UNAVAILABLE);
        }
        return Ok((reader, head.length, head.chunked));
    }
    Err(INVALID_RESPONSE)
}

#[derive(Clone)]
struct ResolvedTarget {
    url: Url,
    generation: u64,
}

enum ChunkFailure {
    Fatal(Code),
    Retryable { code: Code, force_refresh: bool },
}

struct SharedTarget {
    original_url: Url,
    expected_total: u64,
    expected_etag: Option<String>,
    state: Mutex<ResolvedTarget>,
}

impl SharedTarget {
    fn new(original_url: Url, meta: ProbeMeta) -> Self {
        Self {
            original_url,
            expected_total: meta.total,
            expected_etag: meta.etag,
            state: Mutex::new(ResolvedTarget {
                url: meta.resolved_url,
                generation: 0,
            }),
        }
    }

    async fn current(&self) -> ResolvedTarget {
        self.state.lock().await.clone()
    }

    async fn refresh(
        &self,
        failed_generation: u64,
        config: DownloadConfig,
    ) -> Result<ResolvedTarget, ChunkFailure> {
        let mut guard = self.state.lock().await;
        if guard.generation > failed_generation {
            return Ok(guard.clone());
        }
        match probe_download_target(self.original_url.clone(), config).await {
            Ok(ProbeOutcome::Parallel(meta)) => {
                if meta.total != self.expected_total {
                    return Err(ChunkFailure::Fatal(INVALID_RESPONSE));
                }
                if let (Some(expected), Some(actual)) = (&self.expected_etag, &meta.etag)
                    && expected != actual
                {
                    return Err(ChunkFailure::Fatal(INVALID_RESPONSE));
                }
                guard.url = meta.resolved_url;
                guard.generation += 1;
                Ok(guard.clone())
            }
            Ok(ProbeOutcome::SingleStreamReady { .. } | ProbeOutcome::FallbackSingleStream) => {
                Err(ChunkFailure::Fatal(INVALID_RESPONSE))
            }
            Err("INVALID_URL") => Err(ChunkFailure::Fatal("INVALID_URL")),
            Err(code) => Err(ChunkFailure::Retryable {
                code,
                force_refresh: true,
            }),
        }
    }
}

struct ParallelCtx {
    config: DownloadConfig,
    target: SharedTarget,
    queue: Mutex<VecDeque<(u64, u64)>>,
    write_tx: mpsc::Sender<WriteChunk>,
    downloaded: Arc<AtomicU64>,
    display_downloaded: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    activity: Arc<AtomicU64>,
}

async fn read_with_timeout<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut [u8],
    limit: Duration,
) -> Result<usize, ChunkFailure> {
    match timeout(limit, reader.read(buf)).await {
        Ok(Ok(n)) => Ok(n),
        Ok(Err(_)) => Err(ChunkFailure::Retryable {
            code: UNAVAILABLE,
            force_refresh: false,
        }),
        Err(_) => Err(ChunkFailure::Retryable {
            code: TIMEOUT,
            force_refresh: false,
        }),
    }
}

async fn read_until_with_timeout<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    delim: u8,
    buf: &mut Vec<u8>,
    limit: Duration,
) -> Result<usize, ChunkFailure> {
    match timeout(limit, reader.read_until(delim, buf)).await {
        Ok(Ok(n)) => Ok(n),
        Ok(Err(_)) => Err(ChunkFailure::Retryable {
            code: UNAVAILABLE,
            force_refresh: false,
        }),
        Err(_) => Err(ChunkFailure::Retryable {
            code: TIMEOUT,
            force_refresh: false,
        }),
    }
}

async fn read_exact_with_timeout<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut [u8],
    limit: Duration,
) -> Result<(), ChunkFailure> {
    match timeout(limit, reader.read_exact(buf)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(_)) => Err(ChunkFailure::Retryable {
            code: UNAVAILABLE,
            force_refresh: false,
        }),
        Err(_) => Err(ChunkFailure::Retryable {
            code: TIMEOUT,
            force_refresh: false,
        }),
    }
}

async fn flush_write_block(
    tx: &mpsc::Sender<WriteChunk>,
    offset: u64,
    pending: &mut Vec<u8>,
) -> Result<(), ChunkFailure> {
    if pending.is_empty() {
        return Ok(());
    }
    let permit = tx.reserve().await.map_err(|_| ChunkFailure::Fatal("IO"))?;
    let data = std::mem::take(pending);
    permit.send(WriteChunk { offset, data });
    Ok(())
}

async fn fetch_and_stream_chunk(
    ctx: &ParallelCtx,
    start: u64,
    end: u64,
    initial_url: &Url,
) -> Result<(), ChunkFailure> {
    let expected_len = end - start + 1;
    let range_header = format!("bytes={start}-{end}");
    let mut url = initial_url.clone();

    let mut opened = None;
    for _ in 0..=MAX_REDIRECTS {
        if !(ctx.config.url_allowed)(&url) {
            return Err(ChunkFailure::Fatal("INVALID_URL"));
        }
        let (reader, head) = match send_get_head(
            &url,
            Some(&range_header),
            Some(ctx.config.chunk_idle_timeout),
        )
        .await
        {
            Ok(pair) => pair,
            Err(code) => {
                return Err(ChunkFailure::Retryable {
                    code,
                    force_refresh: false,
                });
            }
        };
        if matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            let Some(next) = head.location else {
                return Err(ChunkFailure::Retryable {
                    code: INVALID_RESPONSE,
                    force_refresh: false,
                });
            };
            url = url.join(&next).map_err(|_| ChunkFailure::Retryable {
                code: INVALID_RESPONSE,
                force_refresh: false,
            })?;
            continue;
        }
        if head.status == 206 {
            let Some(cr) = head.content_range.as_deref().and_then(parse_content_range) else {
                return Err(ChunkFailure::Fatal(INVALID_RESPONSE));
            };
            if cr.total != ctx.target.expected_total || cr.start != start || cr.end != end {
                return Err(ChunkFailure::Fatal(INVALID_RESPONSE));
            }
            if let (Some(expected), Some(actual)) =
                (&ctx.target.expected_etag, head.etag.as_deref())
                && expected != actual
            {
                return Err(ChunkFailure::Fatal(INVALID_RESPONSE));
            }
            if !head.chunked && head.length.is_some_and(|len| len != expected_len) {
                return Err(ChunkFailure::Fatal(INVALID_RESPONSE));
            }
            opened = Some((reader, head));
            break;
        }
        if matches!(head.status, 401 | 403 | 404 | 410) {
            return Err(ChunkFailure::Retryable {
                code: UNAVAILABLE,
                force_refresh: true,
            });
        }
        if head.status == 200 {
            return Err(ChunkFailure::Retryable {
                code: INVALID_RESPONSE,
                force_refresh: true,
            });
        }
        return Err(ChunkFailure::Retryable {
            code: UNAVAILABLE,
            force_refresh: false,
        });
    }

    let Some((mut reader, head)) = opened else {
        return Err(ChunkFailure::Fatal(INVALID_RESPONSE));
    };

    let mut progress = AttemptProgress::new(
        &ctx.downloaded,
        &ctx.display_downloaded,
        &ctx.total,
        &ctx.activity,
    );
    let mut read_buf = vec![0_u8; READ_BUF_SIZE];
    let mut pending = Vec::new();
    let mut pending_offset = start;
    let mut write_offset = start;
    let mut remaining = expected_len;

    if head.chunked {
        let mut line = Vec::new();
        loop {
            line.clear();
            read_until_with_timeout(&mut reader, b'\n', &mut line, ctx.config.chunk_idle_timeout)
                .await?;
            let Ok(httparse::Status::Complete((_, mut chunk_rem))) =
                httparse::parse_chunk_size(&line)
            else {
                return Err(ChunkFailure::Retryable {
                    code: INVALID_RESPONSE,
                    force_refresh: false,
                });
            };
            if chunk_rem == 0 {
                loop {
                    line.clear();
                    read_until_with_timeout(
                        &mut reader,
                        b'\n',
                        &mut line,
                        ctx.config.chunk_idle_timeout,
                    )
                    .await?;
                    if !line.ends_with(b"\r\n") {
                        return Err(ChunkFailure::Retryable {
                            code: INVALID_RESPONSE,
                            force_refresh: false,
                        });
                    }
                    if line == b"\r\n" {
                        break;
                    }
                }
                break;
            }
            if chunk_rem > remaining {
                return Err(ChunkFailure::Fatal(INVALID_RESPONSE));
            }
            while chunk_rem > 0 {
                let space = WRITE_BLOCK_MAX - pending.len();
                let to_read = (chunk_rem as usize).min(READ_BUF_SIZE).min(space);
                let n = read_with_timeout(
                    &mut reader,
                    &mut read_buf[..to_read],
                    ctx.config.chunk_idle_timeout,
                )
                .await?;
                if n == 0 {
                    return Err(ChunkFailure::Retryable {
                        code: UNAVAILABLE,
                        force_refresh: false,
                    });
                }
                if pending.is_empty() {
                    pending = Vec::with_capacity(WRITE_BLOCK_MAX.min(remaining as usize));
                }
                pending.extend_from_slice(&read_buf[..n]);
                chunk_rem -= n as u64;
                remaining -= n as u64;
                write_offset += n as u64;
                progress.add(n as u64);
                if pending.len() >= WRITE_BLOCK_MAX {
                    flush_write_block(&ctx.write_tx, pending_offset, &mut pending).await?;
                    pending_offset = write_offset;
                }
            }
            let mut ending = [0_u8; 2];
            read_exact_with_timeout(&mut reader, &mut ending, ctx.config.chunk_idle_timeout)
                .await?;
            if ending != *b"\r\n" {
                return Err(ChunkFailure::Retryable {
                    code: INVALID_RESPONSE,
                    force_refresh: false,
                });
            }
        }
        if remaining != 0 {
            return Err(ChunkFailure::Retryable {
                code: UNAVAILABLE,
                force_refresh: false,
            });
        }
    } else {
        while remaining > 0 {
            let space = WRITE_BLOCK_MAX - pending.len();
            let to_read = (remaining as usize).min(READ_BUF_SIZE).min(space);
            let n = read_with_timeout(
                &mut reader,
                &mut read_buf[..to_read],
                ctx.config.chunk_idle_timeout,
            )
            .await?;
            if n == 0 {
                return Err(ChunkFailure::Retryable {
                    code: UNAVAILABLE,
                    force_refresh: false,
                });
            }
            if pending.is_empty() {
                pending = Vec::with_capacity(WRITE_BLOCK_MAX.min(remaining as usize));
            }
            pending.extend_from_slice(&read_buf[..n]);
            remaining -= n as u64;
            write_offset += n as u64;
            progress.add(n as u64);
            if pending.len() >= WRITE_BLOCK_MAX {
                flush_write_block(&ctx.write_tx, pending_offset, &mut pending).await?;
                pending_offset = write_offset;
            }
        }
    }

    flush_write_block(&ctx.write_tx, pending_offset, &mut pending).await?;
    progress.commit();
    Ok(())
}

async fn run_parallel_worker(ctx: Arc<ParallelCtx>) -> Result<(), Code> {
    let mut target = ctx.target.current().await;
    loop {
        let next_chunk = {
            let mut queue = ctx.queue.lock().await;
            queue.pop_front()
        };
        let Some((start, end)) = next_chunk else {
            return Ok(());
        };

        let mut last_error = UNAVAILABLE;
        let mut succeeded = false;
        for retry in 0..=ctx.config.max_chunk_retries {
            match fetch_and_stream_chunk(&ctx, start, end, &target.url).await {
                Ok(()) => {
                    succeeded = true;
                    break;
                }
                Err(ChunkFailure::Fatal(code)) => return Err(code),
                Err(ChunkFailure::Retryable {
                    code,
                    force_refresh,
                }) => {
                    last_error = code;
                    if retry == ctx.config.max_chunk_retries {
                        break;
                    }
                    let attempt = (retry + 1) as u32;
                    sleep(ctx.config.retry_backoff_base * attempt).await;
                    if force_refresh || attempt >= 2 {
                        match ctx.target.refresh(target.generation, ctx.config).await {
                            Ok(refreshed) => target = refreshed,
                            Err(ChunkFailure::Fatal(fatal_code)) => return Err(fatal_code),
                            Err(ChunkFailure::Retryable {
                                code: refresh_code, ..
                            }) => {
                                last_error = refresh_code;
                            }
                        }
                    } else {
                        let latest = ctx.target.current().await;
                        if latest.generation > target.generation {
                            target = latest;
                        }
                    }
                }
            }
        }
        if !succeeded {
            return Err(last_error);
        }
    }
}

fn verify_sha256_and_commit(
    part: PathBuf,
    dest: PathBuf,
    expected_sha256: String,
    run_id: u64,
    cancelled: &AtomicBool,
) -> Result<(), Code> {
    if !is_download_still_owned(&dest, run_id, cancelled) {
        let _ = fs::remove_file(&part);
        return Err("CANCELLED");
    }
    let mut file = fs::File::open(&part).map_err(|_| "IO")?;
    let mut hasher = Context::new(&SHA256);
    let mut buf = vec![0_u8; HASH_BUF_SIZE];
    loop {
        if !is_download_still_owned(&dest, run_id, cancelled) {
            drop(file);
            let _ = fs::remove_file(&part);
            return Err("CANCELLED");
        }
        let n = file.read(&mut buf).map_err(|_| "IO")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    drop(file);

    if !is_download_still_owned(&dest, run_id, cancelled) {
        let _ = fs::remove_file(&part);
        return Err("CANCELLED");
    }

    let actual = hex_encode(hasher.finish().as_ref());
    if !actual.eq_ignore_ascii_case(&expected_sha256) {
        let _ = fs::remove_file(&part);
        return Err("SHA256_MISMATCH");
    }
    commit_part_to_dest(&part, &dest, run_id, cancelled)
}

async fn download_parallel(
    original_url: Url,
    meta: ProbeMeta,
    dest: PathBuf,
    part: PathBuf,
    run_id: u64,
    cancelled: Arc<AtomicBool>,
    expected_sha256: String,
    progress: TransferProgress,
    config: DownloadConfig,
) -> Result<(), Code> {
    let TransferProgress {
        downloaded,
        display_downloaded,
        total,
        activity,
    } = progress;
    let total_len = meta.total;
    total.store(total_len, Ordering::Relaxed);
    downloaded.store(0, Ordering::Relaxed);
    display_downloaded.store(0, Ordering::Relaxed);

    let prep_part = part.clone();
    let prep_dest = dest.clone();
    let prep_cancelled = Arc::clone(&cancelled);
    let part_file = tokio::task::spawn_blocking(move || -> Result<fs::File, Code> {
        if !is_download_still_owned(&prep_dest, run_id, &prep_cancelled) {
            return Err("CANCELLED");
        }
        if let Some(parent) = prep_dest.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|_| "IO")?;
        }
        let _ = fs::remove_file(&prep_part);
        let file = fs::File::create(&prep_part).map_err(|_| "IO")?;
        if file.set_len(total_len).is_err() {
            drop(file);
            let _ = fs::remove_file(&prep_part);
            return Err("IO");
        }
        if !is_download_still_owned(&prep_dest, run_id, &prep_cancelled) {
            drop(file);
            let _ = fs::remove_file(&prep_part);
            return Err("CANCELLED");
        }
        Ok(file)
    })
    .await
    .map_err(|_| "IO")??;

    let completed = Arc::new(AtomicBool::new(false));
    let mut cancel_guard = CancelOnDrop::new(Arc::clone(&cancelled));
    let (write_tx, mut write_rx) = mpsc::channel::<WriteChunk>(WRITE_CHANNEL_CAPACITY);

    let writer_part = part.clone();
    let writer_dest = dest.clone();
    let writer_completed = Arc::clone(&completed);
    let writer_cancelled = Arc::clone(&cancelled);
    let writer_handle = tokio::task::spawn_blocking(move || -> Result<(), Code> {
        let mut file = part_file;
        let mut cursor: Option<u64> = None;
        let mut io_failed = false;
        let mut aborted = false;

        while let Some(chunk) = write_rx.blocking_recv() {
            if !is_download_still_owned(&writer_dest, run_id, &writer_cancelled) {
                aborted = true;
                break;
            }
            let Some(end) = chunk.offset.checked_add(chunk.data.len() as u64) else {
                io_failed = true;
                break;
            };
            if end > total_len {
                io_failed = true;
                break;
            }
            if cursor != Some(chunk.offset) && file.seek(SeekFrom::Start(chunk.offset)).is_err() {
                io_failed = true;
                break;
            }
            if file.write_all(&chunk.data).is_err() {
                io_failed = true;
                break;
            }
            cursor = Some(end);
        }

        if aborted || !is_download_still_owned(&writer_dest, run_id, &writer_cancelled) {
            drop(file);
            let _ = fs::remove_file(&writer_part);
            return Err("CANCELLED");
        }
        if io_failed || !writer_completed.load(Ordering::Acquire) {
            drop(file);
            let _ = fs::remove_file(&writer_part);
            return Err("IO");
        }
        if file.flush().is_err() {
            drop(file);
            let _ = fs::remove_file(&writer_part);
            return Err("IO");
        }
        drop(file);
        Ok(())
    });

    let chunk_size = (total_len / 24).clamp(config.chunk_min_bytes, config.chunk_max_bytes);
    let mut chunks = VecDeque::new();
    let mut offset = 0_u64;
    while offset < total_len {
        let end = offset.saturating_add(chunk_size).min(total_len) - 1;
        chunks.push_back((offset, end));
        offset = end + 1;
    }
    let worker_count = config.workers.min(chunks.len()).max(1);

    let keep_write_tx = write_tx.clone();
    let ctx = Arc::new(ParallelCtx {
        config,
        target: SharedTarget::new(original_url, meta),
        queue: Mutex::new(chunks),
        write_tx,
        downloaded: Arc::clone(&downloaded),
        display_downloaded: Arc::clone(&display_downloaded),
        total: Arc::clone(&total),
        activity,
    });

    let mut workers = JoinSet::new();
    for _ in 0..worker_count {
        let worker_ctx = Arc::clone(&ctx);
        workers.spawn(async move { run_parallel_worker(worker_ctx).await });
    }
    drop(ctx);

    let mut worker_error: Option<Code> = None;
    while let Some(joined) = workers.join_next().await {
        match joined {
            Ok(Ok(())) => {}
            Ok(Err(code)) => {
                worker_error = Some(code);
                break;
            }
            Err(_) => {
                worker_error = Some(UNAVAILABLE);
                break;
            }
        }
    }

    if let Some(code) = worker_error {
        cancelled.store(true, Ordering::Release);
        workers.abort_all();
        drop(keep_write_tx);
        while workers.join_next().await.is_some() {}
        let writer_res = writer_handle.await;
        let _ = fs::remove_file(&part);
        if let Ok(Err("IO")) = writer_res
            && code == "IO"
        {
            return Err("IO");
        }
        return Err(code);
    }

    completed.store(true, Ordering::Release);
    cancel_guard.disarm();
    drop(keep_write_tx);
    match writer_handle.await {
        Ok(Ok(())) => {}
        Ok(Err(code)) => {
            let _ = fs::remove_file(&part);
            return Err(code);
        }
        Err(_) => {
            let _ = fs::remove_file(&part);
            return Err("IO");
        }
    }

    downloaded.store(total_len, Ordering::Relaxed);
    display_downloaded.fetch_max(total_len, Ordering::Relaxed);
    let verify_part = part.clone();
    let verify_cancelled = Arc::clone(&cancelled);
    match tokio::task::spawn_blocking(move || {
        verify_sha256_and_commit(verify_part, dest, expected_sha256, run_id, &verify_cancelled)
    })
    .await
    {
        Ok(res) => res,
        Err(_) => {
            let _ = fs::remove_file(&part);
            Err("IO")
        }
    }
}

fn update_url_allowed(url: &Url) -> bool {
    url.scheme() == "https" && url.host().is_some() && url.username().is_empty() && url.password().is_none()
}

async fn download_and_verify_with_config_run(
    url: Url,
    dest: PathBuf,
    part: PathBuf,
    run_id: u64,
    cancelled: Arc<AtomicBool>,
    expected_sha256: String,
    progress: TransferProgress,
    config: DownloadConfig,
) -> Result<String, Code> {
    let _active_guard = ActiveDownloadGuard::new(dest.clone(), run_id);
    let outcome = probe_download_target(url.clone(), config).await?;
    let result = match outcome {
        ProbeOutcome::Parallel(meta) => {
            download_parallel(
                url,
                meta,
                dest,
                part.clone(),
                run_id,
                cancelled,
                expected_sha256,
                progress,
                config,
            )
            .await
        }
        ProbeOutcome::SingleStreamReady {
            reader,
            length,
            chunked,
        } => {
            download_single_stream(
                *reader,
                length,
                chunked,
                dest,
                part.clone(),
                run_id,
                cancelled,
                expected_sha256,
                progress,
            )
            .await
        }
        ProbeOutcome::FallbackSingleStream => {
            let (reader, length, chunked) = open_single_stream(url, config).await?;
            download_single_stream(
                reader,
                length,
                chunked,
                dest,
                part.clone(),
                run_id,
                cancelled,
                expected_sha256,
                progress,
            )
            .await
        }
    };

    if let Err(code) = result {
        let _ = fs::remove_file(&part);
        return Err(code);
    }
    Ok("OK\n".to_owned())
}

#[cfg(test)]
async fn download_and_verify_with_config(
    url: Url,
    dest: PathBuf,
    expected_sha256: String,
    downloaded: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    activity: Arc<AtomicU64>,
    config: DownloadConfig,
) -> Result<String, Code> {
    let run_id = next_download_run_id();
    let part = unique_part_path(&dest, run_id);
    let cancelled = Arc::new(AtomicBool::new(false));
    let display_downloaded = Arc::new(AtomicU64::new(0));
    let progress = TransferProgress {
        downloaded,
        display_downloaded,
        total,
        activity,
    };
    download_and_verify_with_config_run(
        url,
        dest,
        part,
        run_id,
        cancelled,
        expected_sha256,
        progress,
        config,
    )
    .await
}

pub struct UpdateDownload {
    result: Option<oneshot::Receiver<String>>,
    ready: Option<String>,
    task: Option<JoinHandle<()>>,
    dest_path: Option<PathBuf>,
    part_file: Option<PathBuf>,
    run_id: u64,
    cancelled: Arc<AtomicBool>,
    display_downloaded: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
}

impl UpdateDownload {
    fn failure(code: Code) -> Self {
        Self {
            result: None,
            ready: Some(error_line(code)),
            task: None,
            dest_path: None,
            part_file: None,
            run_id: 0,
            cancelled: Arc::new(AtomicBool::new(false)),
            display_downloaded: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(0)),
        }
    }

    fn start(url: Url, dest: PathBuf, expected_sha256: String) -> Result<Self, Code> {
        let (sender, result) = oneshot::channel();
        let run_id = next_download_run_id();
        let part = unique_part_path(&dest, run_id);
        let cancelled = Arc::new(AtomicBool::new(false));
        let downloaded = Arc::new(AtomicU64::new(0));
        let display_downloaded = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(0));
        let activity = Arc::new(AtomicU64::new(0));

        // Establish ownership synchronously before spawning so rapid cancel+retry
        // immediately invalidates any in-flight blocking task from an older run.
        register_active_download(&dest, run_id);

        let progress = TransferProgress {
            downloaded,
            display_downloaded: Arc::clone(&display_downloaded),
            total: Arc::clone(&total),
            activity: Arc::clone(&activity),
        };
        let dl_dest = dest.clone();
        let dl_part = part.clone();
        let dl_cancelled = Arc::clone(&cancelled);
        let task = runtime()?.spawn(async move {
            let transfer = download_and_verify_with_config_run(
                url,
                dl_dest,
                dl_part,
                run_id,
                Arc::clone(&dl_cancelled),
                expected_sha256,
                progress,
                DownloadConfig::PRODUCTION,
            );
            tokio::pin!(transfer);
            // Keep the same request alive while even a slow connection makes progress.
            let mut previous = 0;
            let reply = loop {
                if let Ok(result) = timeout(DOWNLOAD_IDLE_WINDOW, transfer.as_mut()).await {
                    break result;
                }
                let current = activity.load(Ordering::Relaxed);
                if current == previous {
                    dl_cancelled.store(true, Ordering::Release);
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
            dest_path: Some(dest),
            part_file: Some(part),
            run_id,
            cancelled,
            display_downloaded,
            total,
        })
    }
}

impl Drop for UpdateDownload {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(dest) = &self.dest_path {
            unregister_active_download(dest, self.run_id);
        }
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
    let tot = dl.total.load(Ordering::Relaxed);
    if !downloaded.is_null() {
        let shown = dl.display_downloaded.load(Ordering::Relaxed);
        let clamped = if tot > 0 { shown.min(tot) } else { shown };
        unsafe { *downloaded = clamped };
    }
    if !total.is_null() {
        unsafe { *total = tot };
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

#[cfg(test)]
mod download_tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Instant,
    };
    use tokio::net::TcpListener;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "pvz_update_test_{label}_{}_{}",
                std::process::id(),
                id
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn has_any_part_file(dest: &Path) -> bool {
        let Some(parent) = dest.parent() else {
            return false;
        };
        let Some(name) = dest.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let prefix = format!("{name}.part");
        let Ok(entries) = fs::read_dir(parent) else {
            return false;
        };
        entries.flatten().any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|f| f == prefix || f.starts_with(&format!("{prefix}.")))
        })
    }

    fn test_loopback_url_allowed(url: &Url) -> bool {
        if update_url_allowed(url) {
            return true;
        }
        url.scheme() == "http"
            && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
            && url.username().is_empty()
            && url.password().is_none()
    }

    fn test_config(threshold: u64, chunk_min: u64, chunk_max: u64) -> DownloadConfig {
        DownloadConfig {
            parallel_threshold: threshold,
            workers: PARALLEL_WORKERS,
            chunk_min_bytes: chunk_min,
            chunk_max_bytes: chunk_max,
            chunk_idle_timeout: Duration::from_secs(5),
            max_chunk_retries: MAX_CHUNK_RETRIES,
            retry_backoff_base: Duration::from_millis(10),
            url_allowed: test_loopback_url_allowed,
        }
    }

    fn make_payload(len: usize) -> (Arc<Vec<u8>>, String) {
        let mut data = vec![0_u8; len];
        let mut x: u32 = 0x1234_5678;
        for byte in &mut data {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            *byte = (x & 0xff) as u8;
        }
        let mut ctx = Context::new(&SHA256);
        ctx.update(&data);
        let sha = hex_encode(ctx.finish().as_ref());
        (Arc::new(data), sha)
    }

    async fn read_request_head(
        reader: &mut BufReader<tokio::net::TcpStream>,
    ) -> Option<(String, Option<(u64, u64)>)> {
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            let n = reader.read_line(&mut headers).await.ok()?;
            if n == 0 {
                return None;
            }
        }
        let path = headers
            .lines()
            .next()?
            .split_whitespace()
            .nth(1)?
            .to_owned();
        let range = headers.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if !name.eq_ignore_ascii_case("Range") {
                return None;
            }
            let spec = value.trim().strip_prefix("bytes=")?;
            let (s, e) = spec.split_once('-')?;
            Some((s.parse::<u64>().ok()?, e.parse::<u64>().ok()?))
        });
        Some((path, range))
    }

    #[tokio::test]
    async fn parse_content_range_and_http_head_headers() {
        assert_eq!(
            parse_content_range("bytes 0-0/238801740"),
            Some(ContentRange {
                start: 0,
                end: 0,
                total: 238_801_740
            })
        );
        assert_eq!(
            parse_content_range("BYTES  10-19/20"),
            Some(ContentRange {
                start: 10,
                end: 19,
                total: 20
            })
        );
        assert_eq!(parse_content_range("bytes 0-0/*"), None);
        assert_eq!(parse_content_range("bytes */100"), None);
        assert_eq!(parse_content_range("bytes 5-4/100"), None);
        assert_eq!(parse_content_range("bytes 0-100/100"), None);
        assert_eq!(parse_content_range("items 0-0/10"), None);

        assert!(update_url_allowed(&Url::parse("https://cnb.cool/a.apk").unwrap()));
        assert!(!update_url_allowed(&Url::parse("http://cnb.cool/a.apk").unwrap()));
        assert!(!update_url_allowed(&Url::parse("https://user:pass@cnb.cool/a.apk").unwrap()));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/probe", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut req = String::new();
            while !req.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut req).await.unwrap(), 0);
            }
            let resp = "HTTP/1.1 206 Partial Content\r\naccept-ranges: bytes\r\ncOnTeNt-RaNgE: bytes 0-0/10485760\r\nETag: \"abc123\"\r\nContent-Length: 1\r\n\r\nx";
            socket.write_all(resp.as_bytes()).await.unwrap();
        });
        let (_reader, head) = send_get_head(&url, Some("bytes=0-0"), Some(Duration::from_secs(2)))
            .await
            .unwrap();
        assert_eq!(head.status, 206);
        assert_eq!(head.accept_ranges.as_deref(), Some("bytes"));
        assert_eq!(head.content_range.as_deref(), Some("bytes 0-0/10485760"));
        assert_eq!(head.etag.as_deref(), Some("\"abc123\""));
        assert_eq!(head.length, Some(1));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn parallel_range_download_out_of_order_and_sha256() {
        let dir = TempDirGuard::new("parallel_ooo");
        let (payload, sha) = make_payload(1_536 * 1024); // 1.5 MiB -> 24 chunks of 64 KiB
        let total_len = payload.len() as u64;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/pkg.apk", listener.local_addr().unwrap())).unwrap();

        let active = Arc::new(AtomicUsize::new(0));
        let max_concurrent = Arc::new(AtomicUsize::new(0));
        let range_requests = Arc::new(AtomicUsize::new(0));

        let srv_payload = Arc::clone(&payload);
        let srv_active = Arc::clone(&active);
        let srv_max = Arc::clone(&max_concurrent);
        let srv_reqs = Arc::clone(&range_requests);
        let server = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let data = Arc::clone(&srv_payload);
                let active = Arc::clone(&srv_active);
                let max_c = Arc::clone(&srv_max);
                let reqs = Arc::clone(&srv_reqs);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    let Some((_path, Some((start, end)))) = read_request_head(&mut reader).await else {
                        return;
                    };
                    if start == 0 && end == 0 {
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes 0-0/{}\r\nETag: \"pkg-v1\"\r\nContent-Length: 1\r\n\r\n",
                            data.len()
                        );
                        let _ = reader.get_mut().write_all(header.as_bytes()).await;
                        let _ = reader.get_mut().write_all(&data[0..1]).await;
                        return;
                    }
                    reqs.fetch_add(1, Ordering::Relaxed);
                    let cur = active.fetch_add(1, Ordering::Relaxed) + 1;
                    max_c.fetch_max(cur, Ordering::Relaxed);
                    // Delay earlier chunks longer so later chunks finish and write out of order.
                    let delay_ms = if start < (data.len() as u64) / 2 { 35 } else { 5 };
                    sleep(Duration::from_millis(delay_ms)).await;
                    let slice = &data[start as usize..=end as usize];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"pkg-v1\"\r\nContent-Length: {}\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    let _ = reader.get_mut().write_all(header.as_bytes()).await;
                    let _ = reader.get_mut().write_all(slice).await;
                    active.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });

        let dest = dir.path("out.apk");
        let downloaded = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(0));
        let activity = Arc::new(AtomicU64::new(0));
        let cfg = test_config(256 * 1024, 64 * 1024, 128 * 1024);

        let reply = download_and_verify_with_config(
            url,
            dest.clone(),
            sha.clone(),
            Arc::clone(&downloaded),
            Arc::clone(&total),
            activity,
            cfg,
        )
        .await
        .unwrap();
        server.abort();

        assert_eq!(reply, "OK\n");
        assert_eq!(total.load(Ordering::Relaxed), total_len);
        assert_eq!(downloaded.load(Ordering::Relaxed), total_len);
        assert!(range_requests.load(Ordering::Relaxed) >= 12);
        assert!(max_concurrent.load(Ordering::Relaxed) >= 2);
        assert!(!has_any_part_file(&dest));
        assert_eq!(fs::read(&dest).unwrap(), *payload);

        // Also verify production threshold (>= 4 MiB) triggers parallel path cleanly.
        let (big_payload, big_sha) = make_payload(5 * 1024 * 1024);
        let big_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let big_url = Url::parse(&format!(
            "http://{}/big.apk",
            big_listener.local_addr().unwrap()
        ))
        .unwrap();
        let big_reqs = Arc::new(AtomicUsize::new(0));
        let srv_big = Arc::clone(&big_payload);
        let srv_big_reqs = Arc::clone(&big_reqs);
        let big_server = tokio::spawn(async move {
            while let Ok((socket, _)) = big_listener.accept().await {
                let data = Arc::clone(&srv_big);
                let reqs = Arc::clone(&srv_big_reqs);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    let Some((_path, Some((start, end)))) = read_request_head(&mut reader).await else {
                        return;
                    };
                    if !(start == 0 && end == 0) {
                        reqs.fetch_add(1, Ordering::Relaxed);
                    }
                    let slice = &data[start as usize..=end as usize];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"big-v1\"\r\nContent-Length: {}\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    let _ = reader.get_mut().write_all(header.as_bytes()).await;
                    let _ = reader.get_mut().write_all(slice).await;
                });
            }
        });

        let big_dest = dir.path("big.apk");
        let big_dl = Arc::new(AtomicU64::new(0));
        let big_total = Arc::new(AtomicU64::new(0));
        let big_cfg = DownloadConfig {
            url_allowed: test_loopback_url_allowed,
            retry_backoff_base: Duration::from_millis(10),
            ..DownloadConfig::PRODUCTION
        };
        let big_reply = download_and_verify_with_config(
            big_url,
            big_dest.clone(),
            big_sha,
            Arc::clone(&big_dl),
            Arc::clone(&big_total),
            Arc::new(AtomicU64::new(0)),
            big_cfg,
        )
        .await
        .unwrap();
        big_server.abort();

        assert_eq!(big_reply, "OK\n");
        assert_eq!(big_reqs.load(Ordering::Relaxed), 2); // 4 MiB + 1 MiB
        assert_eq!(big_total.load(Ordering::Relaxed), big_payload.len() as u64);
        assert_eq!(big_dl.load(Ordering::Relaxed), big_payload.len() as u64);
        assert!(!has_any_part_file(&big_dest));
        assert_eq!(fs::read(&big_dest).unwrap(), *big_payload);
    }

    #[tokio::test]
    async fn single_stream_fallback_on_200_416_and_small_file() {
        let dir = TempDirGuard::new("fallback");
        let (payload, sha) = make_payload(192 * 1024);

        // Case 1: Server returns 200 OK ignoring Range (reused directly in 1 request).
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/no-range", listener.local_addr().unwrap())).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let srv_data = Arc::clone(&payload);
        let srv_hits = Arc::clone(&hits);
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            srv_hits.fetch_add(1, Ordering::Relaxed);
            let mut reader = BufReader::new(socket);
            let _ = read_request_head(&mut reader).await.unwrap();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                srv_data.len()
            );
            reader.get_mut().write_all(header.as_bytes()).await.unwrap();
            reader.get_mut().write_all(&srv_data).await.unwrap();
        });

        let dest1 = dir.path("fallback_200.apk");
        let dl1 = Arc::new(AtomicU64::new(0));
        let tot1 = Arc::new(AtomicU64::new(0));
        let res1 = download_and_verify_with_config(
            url,
            dest1.clone(),
            sha.clone(),
            Arc::clone(&dl1),
            Arc::clone(&tot1),
            Arc::new(AtomicU64::new(0)),
            test_config(64 * 1024, 32 * 1024, 64 * 1024),
        )
        .await
        .unwrap();
        server.await.unwrap();
        assert_eq!(res1, "OK\n");
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        assert_eq!(dl1.load(Ordering::Relaxed), payload.len() as u64);
        assert_eq!(tot1.load(Ordering::Relaxed), payload.len() as u64);
        assert!(!has_any_part_file(&dest1));
        assert_eq!(fs::read(&dest1).unwrap(), *payload);

        // Case 2: Probe returns 416 -> falls back to non-Range GET.
        let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url2 = Url::parse(&format!("http://{}/r416", listener2.local_addr().unwrap())).unwrap();
        let srv_data2 = Arc::clone(&payload);
        let server2 = tokio::spawn(async move {
            for attempt in 0..2 {
                let (socket, _) = listener2.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                let (_path, range) = read_request_head(&mut reader).await.unwrap();
                if attempt == 0 {
                    assert_eq!(range, Some((0, 0)));
                    reader
                        .get_mut()
                        .write_all(b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\n\r\n")
                        .await
                        .unwrap();
                } else {
                    assert_eq!(range, None);
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                        srv_data2.len()
                    );
                    reader.get_mut().write_all(header.as_bytes()).await.unwrap();
                    reader.get_mut().write_all(&srv_data2).await.unwrap();
                }
            }
        });
        let dest2 = dir.path("fallback_416.apk");
        let res2 = download_and_verify_with_config(
            url2,
            dest2.clone(),
            sha.clone(),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            test_config(64 * 1024, 32 * 1024, 64 * 1024),
        )
        .await
        .unwrap();
        server2.await.unwrap();
        assert_eq!(res2, "OK\n");
        assert_eq!(fs::read(&dest2).unwrap(), *payload);

        // Case 3: Small file (< parallel_threshold) returns 206 on probe -> falls back to single stream.
        let listener3 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url3 = Url::parse(&format!("http://{}/small", listener3.local_addr().unwrap())).unwrap();
        let srv_data3 = Arc::clone(&payload);
        let server3 = tokio::spawn(async move {
            for attempt in 0..2 {
                let (socket, _) = listener3.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                let (_path, range) = read_request_head(&mut reader).await.unwrap();
                if attempt == 0 {
                    assert_eq!(range, Some((0, 0)));
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes 0-0/{}\r\nContent-Length: 1\r\n\r\n",
                        srv_data3.len()
                    );
                    reader.get_mut().write_all(header.as_bytes()).await.unwrap();
                    reader.get_mut().write_all(&srv_data3[0..1]).await.unwrap();
                } else {
                    assert_eq!(range, None);
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                        srv_data3.len()
                    );
                    reader.get_mut().write_all(header.as_bytes()).await.unwrap();
                    reader.get_mut().write_all(&srv_data3).await.unwrap();
                }
            }
        });
        let dest3 = dir.path("fallback_small.apk");
        let res3 = download_and_verify_with_config(
            url3,
            dest3.clone(),
            sha,
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            test_config(512 * 1024, 64 * 1024, 128 * 1024),
        )
        .await
        .unwrap();
        server3.await.unwrap();
        assert_eq!(res3, "OK\n");
        assert_eq!(fs::read(&dest3).unwrap(), *payload);
    }

    #[tokio::test]
    async fn parallel_token_refresh_on_403_and_410_and_progress_bound() {
        let dir = TempDirGuard::new("token_refresh");
        let (payload, sha) = make_payload(1_024 * 1024); // 1 MiB -> 16 chunks of 64 KiB
        let total_len = payload.len() as u64;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!(
            "http://{}/download",
            listener.local_addr().unwrap()
        ))
        .unwrap();

        let redirect_hits = Arc::new(AtomicUsize::new(0));
        let tok1_chunks = Arc::new(AtomicUsize::new(0));
        let dropped_once = Arc::new(AtomicBool::new(false));

        let srv_payload = Arc::clone(&payload);
        let srv_redirects = Arc::clone(&redirect_hits);
        let srv_tok1 = Arc::clone(&tok1_chunks);
        let srv_dropped = Arc::clone(&dropped_once);
        let server = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let data = Arc::clone(&srv_payload);
                let redirects = Arc::clone(&srv_redirects);
                let tok1 = Arc::clone(&srv_tok1);
                let dropped = Arc::clone(&srv_dropped);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    let Some((path, range)) = read_request_head(&mut reader).await else {
                        return;
                    };
                    if path == "/download" {
                        let hit = redirects.fetch_add(1, Ordering::Relaxed);
                        let target = if hit == 0 {
                            "/assets/t/tok1"
                        } else {
                            "/assets/t/tok2"
                        };
                        let resp = format!(
                            "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\n\r\n"
                        );
                        let _ = reader.get_mut().write_all(resp.as_bytes()).await;
                        return;
                    }
                    let Some((start, end)) = range else {
                        return;
                    };
                    if path == "/assets/t/tok1" {
                        if start == 0 && end == 0 {
                            let header = format!(
                                "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes 0-0/{}\r\nETag: \"tok-v1\"\r\nContent-Length: 1\r\n\r\n",
                                data.len()
                            );
                            let _ = reader.get_mut().write_all(header.as_bytes()).await;
                            let _ = reader.get_mut().write_all(&data[0..1]).await;
                            return;
                        }
                        let seq = tok1.fetch_add(1, Ordering::Relaxed);
                        if seq >= 2 {
                            let status = if seq.is_multiple_of(2) {
                                "403 Forbidden"
                            } else {
                                "410 Gone"
                            };
                            let resp = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n");
                            let _ = reader.get_mut().write_all(resp.as_bytes()).await;
                            return;
                        }
                    }
                    // On tok2, drop one chunk halfway once to verify progress rollback + retry.
                    if path == "/assets/t/tok2"
                        && !(start == 0 && end == 0)
                        && !dropped.swap(true, Ordering::Relaxed)
                    {
                        let slice = &data[start as usize..=end as usize];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"tok-v1\"\r\nContent-Length: {}\r\n\r\n",
                            data.len(),
                            slice.len()
                        );
                        let _ = reader.get_mut().write_all(header.as_bytes()).await;
                        let _ = reader.get_mut().write_all(&slice[..slice.len() / 2]).await;
                        return;
                    }
                    let slice = &data[start as usize..=end as usize];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"tok-v1\"\r\nContent-Length: {}\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    let _ = reader.get_mut().write_all(header.as_bytes()).await;
                    let _ = reader.get_mut().write_all(slice).await;
                });
            }
        });

        let dest = dir.path("refreshed.apk");
        let downloaded = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(0));
        let max_seen = Arc::new(AtomicU64::new(0));
        let done_flag = Arc::new(AtomicBool::new(false));

        let mon_dl = Arc::clone(&downloaded);
        let mon_max = Arc::clone(&max_seen);
        let mon_done = Arc::clone(&done_flag);
        let monitor = tokio::spawn(async move {
            while !mon_done.load(Ordering::Relaxed) {
                let cur = mon_dl.load(Ordering::Relaxed);
                mon_max.fetch_max(cur, Ordering::Relaxed);
                tokio::task::yield_now().await;
            }
        });

        let reply = download_and_verify_with_config(
            url,
            dest.clone(),
            sha,
            Arc::clone(&downloaded),
            Arc::clone(&total),
            Arc::new(AtomicU64::new(0)),
            test_config(256 * 1024, 64 * 1024, 64 * 1024),
        )
        .await
        .unwrap();
        done_flag.store(true, Ordering::Relaxed);
        monitor.await.unwrap();
        server.abort();

        assert_eq!(reply, "OK\n");
        let hits = redirect_hits.load(Ordering::Relaxed);
        assert!(
            (2..=3).contains(&hits),
            "expected coordinated refresh (2..=3 redirect hits), got {hits}"
        );
        assert!(max_seen.load(Ordering::Relaxed) <= total_len);
        assert_eq!(downloaded.load(Ordering::Relaxed), total_len);
        assert_eq!(total.load(Ordering::Relaxed), total_len);
        assert!(!has_any_part_file(&dest));
        assert_eq!(fs::read(&dest).unwrap(), *payload);
    }

    #[tokio::test]
    async fn parallel_sha256_mismatch_and_etag_change_cleanup() {
        let dir = TempDirGuard::new("error_cleanup");
        let (payload, sha) = make_payload(512 * 1024);

        // Case 1: SHA-256 mismatch -> SHA256_MISMATCH and .part deleted.
        let listener1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url1 = Url::parse(&format!("http://{}/badsha", listener1.local_addr().unwrap())).unwrap();
        let srv_data1 = Arc::clone(&payload);
        let server1 = tokio::spawn(async move {
            while let Ok((socket, _)) = listener1.accept().await {
                let data = Arc::clone(&srv_data1);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    let Some((_path, Some((start, end)))) = read_request_head(&mut reader).await else {
                        return;
                    };
                    let slice = &data[start as usize..=end as usize];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"v1\"\r\nContent-Length: {}\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    let _ = reader.get_mut().write_all(header.as_bytes()).await;
                    let _ = reader.get_mut().write_all(slice).await;
                });
            }
        });
        let dest1 = dir.path("badsha.apk");
        let err1 = download_and_verify_with_config(
            url1,
            dest1.clone(),
            "0".repeat(64),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            test_config(128 * 1024, 64 * 1024, 64 * 1024),
        )
        .await
        .unwrap_err();
        server1.abort();
        assert_eq!(err1, "SHA256_MISMATCH");
        assert!(!dest1.exists());
        assert!(!has_any_part_file(&dest1));

        // Case 2: ETag changes mid-download -> INVALID_RESPONSE and .part deleted.
        let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url2 = Url::parse(&format!("http://{}/etag", listener2.local_addr().unwrap())).unwrap();
        let srv_data2 = Arc::clone(&payload);
        let server2 = tokio::spawn(async move {
            while let Ok((socket, _)) = listener2.accept().await {
                let data = Arc::clone(&srv_data2);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    let Some((_path, Some((start, end)))) = read_request_head(&mut reader).await else {
                        return;
                    };
                    let etag = if start == 0 && end == 0 {
                        "\"v1\""
                    } else if start > 0 {
                        "\"v2\""
                    } else {
                        "\"v1\""
                    };
                    let slice = &data[start as usize..=end as usize];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: {etag}\r\nContent-Length: {}\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    let _ = reader.get_mut().write_all(header.as_bytes()).await;
                    let _ = reader.get_mut().write_all(slice).await;
                });
            }
        });
        let dest2 = dir.path("etag.apk");
        let err2 = download_and_verify_with_config(
            url2,
            dest2.clone(),
            sha,
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            test_config(128 * 1024, 64 * 1024, 64 * 1024),
        )
        .await
        .unwrap_err();
        server2.abort();
        assert_eq!(err2, INVALID_RESPONSE);
        assert!(!dest2.exists());
        assert!(!has_any_part_file(&dest2));
    }

    #[tokio::test]
    async fn parallel_throughput_speedup_over_throttled_single_stream() {
        let dir = TempDirGuard::new("throughput");
        let (payload, sha) = make_payload(1_536 * 1024); // 1.5 MiB = 24 * 64 KiB
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_payload = Arc::clone(&payload);
        let server = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let data = Arc::clone(&srv_payload);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    let Some((path, range)) = read_request_head(&mut reader).await else {
                        return;
                    };
                    if path == "/single" {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                            data.len()
                        );
                        if reader.get_mut().write_all(header.as_bytes()).await.is_err() {
                            return;
                        }
                        for block in data.chunks(64 * 1024) {
                            sleep(Duration::from_millis(15)).await;
                            if reader.get_mut().write_all(block).await.is_err() {
                                return;
                            }
                        }
                        return;
                    }
                    let Some((start, end)) = range else {
                        return;
                    };
                    let slice = &data[start as usize..=end as usize];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"bench-v1\"\r\nContent-Length: {}\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    if reader.get_mut().write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    if start == 0 && end == 0 {
                        let _ = reader.get_mut().write_all(slice).await;
                        return;
                    }
                    for block in slice.chunks(64 * 1024) {
                        sleep(Duration::from_millis(15)).await;
                        if reader.get_mut().write_all(block).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });

        let single_url = Url::parse(&format!("http://{addr}/single")).unwrap();
        let parallel_url = Url::parse(&format!("http://{addr}/parallel")).unwrap();
        let cfg = test_config(256 * 1024, 64 * 1024, 64 * 1024);

        let single_dest = dir.path("single.apk");
        let t0 = Instant::now();
        let r1 = download_and_verify_with_config(
            single_url,
            single_dest.clone(),
            sha.clone(),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            cfg,
        )
        .await
        .unwrap();
        let single_elapsed = t0.elapsed();

        let parallel_dest = dir.path("parallel.apk");
        let t1 = Instant::now();
        let r2 = download_and_verify_with_config(
            parallel_url,
            parallel_dest.clone(),
            sha,
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            cfg,
        )
        .await
        .unwrap();
        let parallel_elapsed = t1.elapsed();
        server.abort();

        assert_eq!(r1, "OK\n");
        assert_eq!(r2, "OK\n");
        assert_eq!(fs::read(&single_dest).unwrap(), *payload);
        assert_eq!(fs::read(&parallel_dest).unwrap(), *payload);
        println!(
            "throughput_compare: single={}ms parallel(6w)={}ms speedup={:.2}x",
            single_elapsed.as_millis(),
            parallel_elapsed.as_millis(),
            single_elapsed.as_secs_f64() / parallel_elapsed.as_secs_f64().max(0.001)
        );
        assert!(
            parallel_elapsed < single_elapsed / 2,
            "expected parallel ({parallel_elapsed:?}) to be >2x faster than single ({single_elapsed:?})"
        );
    }

    #[tokio::test]
    async fn cancel_and_immediate_retry_same_dest_is_isolated() {
        let dir = TempDirGuard::new("cancel_retry_iso");
        let dest = dir.path("same_version.apk");
        let (payload_a, sha_a) = make_payload(512 * 1024);
        let (payload_b, sha_b) = make_payload(512 * 1024 + 4096);

        // 1. Direct verify_sha256_and_commit race: stale run A must not touch run B's .part or committed dest.
        let run_a = next_download_run_id();
        let part_a = unique_part_path(&dest, run_a);
        let cancelled_a = Arc::new(AtomicBool::new(false));
        register_active_download(&dest, run_a);
        fs::write(&part_a, &*payload_a).unwrap();

        // Cancel A and immediately start B on the same dest.
        cancelled_a.store(true, Ordering::Release);
        unregister_active_download(&dest, run_a);

        let run_b = next_download_run_id();
        let part_b = unique_part_path(&dest, run_b);
        let cancelled_b = Arc::new(AtomicBool::new(false));
        register_active_download(&dest, run_b);
        fs::write(&part_b, &*payload_b).unwrap();
        assert_ne!(part_a, part_b);

        // Stale A tries to verify and commit -> must fail CANCELLED and only delete part_a.
        let stale_res = verify_sha256_and_commit(
            part_a.clone(),
            dest.clone(),
            sha_a.clone(),
            run_a,
            &cancelled_a,
        );
        assert_eq!(stale_res, Err("CANCELLED"));
        assert!(!part_a.exists());
        assert!(part_b.exists());

        // Active B verifies and commits cleanly.
        verify_sha256_and_commit(part_b.clone(), dest.clone(), sha_b.clone(), run_b, &cancelled_b)
            .unwrap();
        assert!(!part_b.exists());
        assert_eq!(fs::read(&dest).unwrap(), *payload_b);

        // Even if an uncancelled stale run with superseded run_id tries to commit after B finished,
        // ownership check blocks it and preserves B's final dest.
        let part_stale = unique_part_path(&dest, run_a);
        fs::write(&part_stale, &*payload_a).unwrap();
        let uncancelled_stale = AtomicBool::new(false);
        assert_eq!(
            verify_sha256_and_commit(
                part_stale.clone(),
                dest.clone(),
                sha_a.clone(),
                run_a,
                &uncancelled_stale,
            ),
            Err("CANCELLED")
        );
        assert!(!part_stale.exists());
        assert_eq!(fs::read(&dest).unwrap(), *payload_b);

        // 2. End-to-end async cancel mid-download + immediate retry on same dest.
        let dest2 = dir.path("retry_live.apk");
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_a = Arc::clone(&payload_a);
        let srv_b = Arc::clone(&payload_b);
        let server = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let da = Arc::clone(&srv_a);
                let db = Arc::clone(&srv_b);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    let Some((path, Some((start, end)))) = read_request_head(&mut reader).await else {
                        return;
                    };
                    let (data, slow) = if path == "/a" { (&da, true) } else { (&db, false) };
                    let slice = &data[start as usize..=end as usize];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"{path}\"\r\nContent-Length: {}\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    if reader.get_mut().write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    if slow && !(start == 0 && end == 0) {
                        for block in slice.chunks(16 * 1024) {
                            sleep(Duration::from_millis(25)).await;
                            if reader.get_mut().write_all(block).await.is_err() {
                                return;
                            }
                        }
                    } else {
                        let _ = reader.get_mut().write_all(slice).await;
                    }
                });
            }
        });

        let cfg = test_config(128 * 1024, 64 * 1024, 64 * 1024);
        let run1 = next_download_run_id();
        let part1 = unique_part_path(&dest2, run1);
        let cancel1 = Arc::new(AtomicBool::new(false));
        let dl1 = Arc::new(AtomicU64::new(0));
        let progress1 = TransferProgress {
            downloaded: Arc::clone(&dl1),
            display_downloaded: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(0)),
            activity: Arc::new(AtomicU64::new(0)),
        };
        let url_a = Url::parse(&format!("http://{addr}/a")).unwrap();
        let url_b = Url::parse(&format!("http://{addr}/b")).unwrap();
        register_active_download(&dest2, run1);
        let task1 = tokio::spawn(download_and_verify_with_config_run(
            url_a,
            dest2.clone(),
            part1.clone(),
            run1,
            Arc::clone(&cancel1),
            sha_a,
            progress1,
            cfg,
        ));

        // Wait until task1 has made partial progress, then cancel and immediately start task2.
        for _ in 0..200 {
            if dl1.load(Ordering::Relaxed) > 0 {
                break;
            }
            sleep(Duration::from_millis(5)).await;
        }
        cancel1.store(true, Ordering::Release);
        unregister_active_download(&dest2, run1);
        task1.abort();

        let run2 = next_download_run_id();
        let part2 = unique_part_path(&dest2, run2);
        let cancel2 = Arc::new(AtomicBool::new(false));
        let progress2 = TransferProgress {
            downloaded: Arc::new(AtomicU64::new(0)),
            display_downloaded: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(0)),
            activity: Arc::new(AtomicU64::new(0)),
        };
        let reply2 = download_and_verify_with_config_run(
            url_b,
            dest2.clone(),
            part2,
            run2,
            cancel2,
            sha_b,
            progress2,
            cfg,
        )
        .await
        .unwrap();
        let _ = task1.await;
        server.abort();

        assert_eq!(reply2, "OK\n");
        assert_eq!(fs::read(&dest2).unwrap(), *payload_b);
        assert!(!has_any_part_file(&dest2));
    }

    #[tokio::test]
    async fn chunk_retry_display_progress_is_strictly_monotonic_and_bounded() {
        let dir = TempDirGuard::new("monotonic_retry");
        let (payload, sha) = make_payload(1_024 * 1024); // 1 MiB -> 16 chunks of 64 KiB
        let total_len = payload.len() as u64;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/retry.apk", listener.local_addr().unwrap())).unwrap();

        let dropped_chunks = Arc::new(AtomicUsize::new(0));
        let srv_payload = Arc::clone(&payload);
        let srv_dropped = Arc::clone(&dropped_chunks);
        let server = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let data = Arc::clone(&srv_payload);
                let dropped = Arc::clone(&srv_dropped);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    let Some((_path, Some((start, end)))) = read_request_head(&mut reader).await else {
                        return;
                    };
                    let slice = &data[start as usize..=end as usize];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"mono-v1\"\r\nContent-Length: {}\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    if reader.get_mut().write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    if start == 0 && end == 0 {
                        let _ = reader.get_mut().write_all(slice).await;
                        return;
                    }
                    // Fail the first 3 chunk transfers halfway to trigger AttemptProgress rollback + retry.
                    if dropped.fetch_add(1, Ordering::Relaxed) < 3 {
                        let _ = reader.get_mut().write_all(&slice[..slice.len() / 2]).await;
                        return;
                    }
                    let _ = reader.get_mut().write_all(slice).await;
                });
            }
        });

        let dest = dir.path("monotonic.apk");
        let run_id = next_download_run_id();
        let part = unique_part_path(&dest, run_id);
        let downloaded = Arc::new(AtomicU64::new(0));
        let display_downloaded = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(0));
        let activity = Arc::new(AtomicU64::new(0));
        let done = Arc::new(AtomicBool::new(false));

        let mon_disp = Arc::clone(&display_downloaded);
        let mon_done = Arc::clone(&done);
        let monitor = tokio::spawn(async move {
            let mut prev = 0_u64;
            while !mon_done.load(Ordering::Acquire) {
                let cur = mon_disp.load(Ordering::Relaxed);
                assert!(
                    cur >= prev,
                    "displayed progress regressed: prev={prev}, cur={cur}"
                );
                assert!(
                    cur <= total_len,
                    "displayed progress exceeded total: cur={cur}, total={total_len}"
                );
                prev = cur;
                tokio::task::yield_now().await;
            }
            let final_disp = mon_disp.load(Ordering::Relaxed);
            assert!(final_disp >= prev && final_disp <= total_len);
        });

        let progress = TransferProgress {
            downloaded: Arc::clone(&downloaded),
            display_downloaded: Arc::clone(&display_downloaded),
            total: Arc::clone(&total),
            activity,
        };
        let reply = download_and_verify_with_config_run(
            url,
            dest.clone(),
            part,
            run_id,
            Arc::new(AtomicBool::new(false)),
            sha,
            progress,
            test_config(256 * 1024, 64 * 1024, 64 * 1024),
        )
        .await
        .unwrap();
        done.store(true, Ordering::Release);
        monitor.await.unwrap();
        server.abort();

        assert_eq!(reply, "OK\n");
        assert!(dropped_chunks.load(Ordering::Relaxed) >= 3);
        assert_eq!(downloaded.load(Ordering::Relaxed), total_len);
        assert_eq!(display_downloaded.load(Ordering::Relaxed), total_len);
        assert_eq!(total.load(Ordering::Relaxed), total_len);
        assert!(!has_any_part_file(&dest));
        assert_eq!(fs::read(&dest).unwrap(), *payload);
    }
}
