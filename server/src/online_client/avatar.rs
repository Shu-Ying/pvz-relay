use std::{
    collections::HashMap,
    ffi::{CStr, c_char, c_int},
    ptr,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use tokio::{
    io::{AsyncWriteExt, BufReader},
    sync::{Semaphore, oneshot},
    task::JoinHandle,
    time::timeout,
};
use url::Position;

use crate::http_wire::{connect, read_body_limited, read_http_head};

use super::{
    net::runtime,
    settings::normalize_address,
};

const AVATAR_FETCH_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_AVATAR_BYTES: usize = 32 * 1024;
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

struct FetchOutcome {
    http_status: i32,
    etag: String,
    png: Vec<u8>,
}

struct AvatarFetch {
    rx: Option<oneshot::Receiver<Result<FetchOutcome, ()>>>,
    ready: Option<Result<FetchOutcome, ()>>,
    task: Option<JoinHandle<()>>,
}

impl Drop for AvatarFetch {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

fn registry() -> &'static Mutex<HashMap<u64, AvatarFetch>> {
    static MAP: OnceLock<Mutex<HashMap<u64, AvatarFetch>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_handle() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn valid_token(token: &str) -> bool {
    (16..=40).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

unsafe fn opt_cstr(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .ok()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

async fn fetch_avatar_bytes(
    base: url::Url,
    token: String,
    rev: u32,
    if_none_match: Option<String>,
) -> Result<FetchOutcome, ()> {
    static SLOTS: Semaphore = Semaphore::const_new(8);
    let _permit = SLOTS.acquire().await.map_err(|_| ())?;
    let path = if rev > 0 {
        format!("/avatar/{token}?rev={rev}")
    } else {
        format!("/avatar/{token}")
    };
    let endpoint = base.join(&path).map_err(|_| ())?;
    let exchange = async {
        let mut socket = connect(&endpoint).await.map_err(|_| ())?;
        let authority = &endpoint[Position::BeforeHost..Position::AfterPort];
        let inm = if_none_match
            .as_deref()
            .filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
            .map(|v| format!("If-None-Match: {v}\r\n"))
            .unwrap_or_default();
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {authority}\r\nAccept: image/png\r\n{inm}Accept-Encoding: identity\r\nConnection: close\r\n\r\n",
            &endpoint[Position::BeforePath..Position::AfterQuery]
        );
        socket.write_all(req.as_bytes()).await.map_err(|_| ())?;
        socket.flush().await.map_err(|_| ())?;
        let mut reader = BufReader::new(socket);
        let head = read_http_head(&mut reader).await.map_err(|_| ())?;
        let etag = head.etag.unwrap_or_default();
        if head.status == 304 {
            return Ok(FetchOutcome {
                http_status: 304,
                etag,
                png: Vec::new(),
            });
        }
        if head.status != 200 {
            return Ok(FetchOutcome {
                http_status: i32::from(head.status),
                etag,
                png: Vec::new(),
            });
        }
        let is_png_ct = head.content_type.as_deref().is_some_and(|ct| {
            ct.split(';')
                .next()
                .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("image/png"))
        });
        if !is_png_ct {
            return Err(());
        }
        let png = read_body_limited(&mut reader, head.length, head.chunked, MAX_AVATAR_BYTES)
            .await
            .map_err(|_| ())?;
        if !png.starts_with(PNG_MAGIC) {
            return Err(());
        }
        Ok(FetchOutcome {
            http_status: 200,
            etag,
            png,
        })
    };
    timeout(AVATAR_FETCH_TIMEOUT, exchange)
        .await
        .map_err(|_| ())?
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_avatar_fetch_open(
    endpoint: *const c_char,
    _password: *const c_char,
    allow_insecure: c_int,
    avatar_token: *const c_char,
    avatar_rev: u32,
    if_none_match: *const c_char,
) -> u64 {
    let Some(endpoint_str) = (unsafe { opt_cstr(endpoint) }) else {
        return 0;
    };
    let Some(token) = (unsafe { opt_cstr(avatar_token) }) else {
        return 0;
    };
    if !valid_token(&token) {
        return 0;
    }
    let Ok(base) = normalize_address(&endpoint_str, allow_insecure != 0) else {
        return 0;
    };
    let inm = unsafe { opt_cstr(if_none_match) };
    let Ok(rt) = runtime() else {
        return 0;
    };
    let (tx, rx) = oneshot::channel();
    let task = rt.spawn(async move {
        let res = fetch_avatar_bytes(base, token, avatar_rev, inm).await;
        let _ = tx.send(res);
    });
    let handle = next_handle();
    registry().lock().unwrap().insert(
        handle,
        AvatarFetch {
            rx: Some(rx),
            ready: None,
            task: Some(task),
        },
    );
    handle
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_online_avatar_fetch_poll(
    handle: u64,
    out_http_status: *mut c_int,
    etag_buf: *mut c_char,
    etag_cap: usize,
    png_buf: *mut u8,
    png_cap: usize,
    out_png_len: *mut usize,
) -> c_int {
    if handle == 0 {
        return -1;
    }
    let mut map = registry().lock().unwrap();
    let Some(entry) = map.get_mut(&handle) else {
        return -1;
    };
    if let Some(rx) = &mut entry.rx {
        match rx.try_recv() {
            Ok(outcome) => {
                entry.ready = Some(outcome);
                entry.rx = None;
            }
            Err(oneshot::error::TryRecvError::Empty) => return 0,
            Err(oneshot::error::TryRecvError::Closed) => {
                entry.ready = Some(Err(()));
                entry.rx = None;
            }
        }
    }
    let Some(ready) = &entry.ready else {
        return -1;
    };
    let Ok(outcome) = ready else {
        entry.ready = None;
        return -1;
    };
    if !out_http_status.is_null() {
        unsafe { *out_http_status = outcome.http_status };
    }
    if !out_png_len.is_null() {
        unsafe { *out_png_len = outcome.png.len() };
    }
    if !outcome.png.is_empty() && (png_buf.is_null() || outcome.png.len() > png_cap) {
        return -2;
    }
    if !etag_buf.is_null() && etag_cap > 0 {
        let bytes = outcome.etag.as_bytes();
        let copy_len = bytes.len().min(etag_cap - 1);
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), etag_buf.cast::<u8>(), copy_len);
            *etag_buf.add(copy_len) = 0;
        }
    }
    if !outcome.png.is_empty() {
        unsafe {
            ptr::copy_nonoverlapping(outcome.png.as_ptr(), png_buf, outcome.png.len());
        }
    }
    entry.ready = None;
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn pvz_online_avatar_fetch_free(handle: u64) {
    if handle != 0 {
        registry().lock().unwrap().remove(&handle);
    }
}
