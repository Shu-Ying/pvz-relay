use super::*;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
#[derive(Deserialize)]
struct Manifest {
    version: u64,
    emojis: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    id: String,
    #[serde(default)]
    file: String,
    hash: String,
    frames: u32,
    fps: u32,
    label: String,
    category: String,
}
static LIST: Mutex<Vec<u8>> = Mutex::new(Vec::new());
fn parse(data: &[u8]) -> Option<Manifest> {
    let m: Manifest = serde_json::from_slice(data).ok()?;
    let mut ids = BTreeSet::new();
    let mut files = BTreeSet::new();
    if m.version == 0
        || m.emojis.len() > 256
        || m.emojis.iter().any(|e| {
            !ids.insert(e.id.clone())
                || (!e.file.is_empty() && !files.insert(e.file.to_ascii_lowercase()))
                || !(1..=32).contains(&e.id.len())
                || !e
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                || (!e.file.is_empty() && !e.file.ends_with(".png"))
                || e.file.len() > 96
                || !e
                    .file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
                || !(1..=16).contains(&e.frames)
                || e.fps > 60
                || e.label.chars().any(char::is_control)
                || e.label.len() > 128
                || e.category.len() > 128
                || e.hash.is_empty()
                || e.hash.len() > 128
                || e.hash.chars().any(char::is_whitespace)
        })
    {
        return None;
    }
    Some(m)
}
fn png(d: &[u8], n: u32) -> bool {
    d.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && d[16..].starts_with(&(128 * n).to_be_bytes())
        && d[20..].starts_with(&128u32.to_be_bytes())
        && d.ends_with(b"\0\0\0\0IEND\xaeB`\x82")
}
fn read(path: PathBuf, max: u64) -> Option<Vec<u8>> {
    if path.metadata().ok()?.len() > max {
        return None;
    }
    fs::read(path).ok()
}
fn load(dir: &Path) -> Option<Manifest> {
    parse(&read(dir.join("emojis.json"), 65536)?)
}
fn valid(dir: &Path, e: &Entry) -> bool {
    read(dir.join(&e.file), 2097152).is_some_and(|d| png(&d, e.frames))
}
fn publish(dir: &Path, m: &Manifest, ready: &BTreeSet<String>) {
    let mut list = format!("{}\n", m.version);
    for e in &m.emojis {
        let path = if ready.contains(&e.id) {
            dir.join(&e.file).to_string_lossy().replace('\\', "/")
        } else {
            String::new()
        };
        list.push_str(&format!(
            "{} {} {} {}\t{}\t{}\n",
            e.id, e.hash, e.frames, e.fps, e.label, path
        ));
    }
    *LIST.lock().unwrap() = list.into_bytes();
}
// Busy and pending share one atomic word so a click cannot race the final release.
const BUSY: u8 = 1;
const PENDING_FORCE: u8 = 2;
static REQUESTS: AtomicU8 = AtomicU8::new(0);
fn claim(state: &AtomicU8, force: bool) -> bool {
    let mut bits = state.load(Ordering::Acquire);
    loop {
        if bits != 0 && !force {
            return false;
        }
        let next = if bits == 0 {
            BUSY
        } else {
            BUSY | PENDING_FORCE
        };
        match state.compare_exchange(bits, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return bits == 0,
            Err(current) => bits = current,
        }
    }
}
fn again(state: &AtomicU8) -> bool {
    if state
        .compare_exchange(BUSY, 0, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        return false;
    }
    // Only the worker can clear BUSY. Merge all clicks up to this handoff.
    state.fetch_and(!PENDING_FORCE, Ordering::AcqRel);
    true
}

async fn get(file: &str, max: usize) -> Result<Vec<u8>, &'static str> {
    let mut url =
        Url::parse(&format!("https://pvz.diuse.work/chat_emojis/{file}")).map_err(|_| "URL")?;
    timeout(Duration::from_secs(12), async {
        for _ in 0..=4 {
            let mut r = super::super::net::get_resource(
                &url,
                if file.ends_with(".png") {
                    "image/png"
                } else {
                    "application/json"
                },
            )
            .await?;
            let h = read_http_head(&mut r).await?;
            match h.status {
                200 => {
                    return read_body_limited(&mut r, h.length, h.chunked, max).await;
                }
                301 | 302 | 303 | 307 | 308 => {
                    url = url
                        .join(h.location.as_deref().ok_or("LOCATION")?)
                        .map_err(|_| "REDIRECT")?;
                    if url.scheme() != "https"
                        || !url.username().is_empty()
                        || url.password().is_some()
                    {
                        return Err("REDIRECT");
                    }
                }
                403 => return Err("HTTP_403"),
                404 => return Err("HTTP_404"),
                410 => return Err("HTTP_410"),
                _ => return Err("HTTP_STATUS"),
            }
        }
        Err("REDIRECT_LIMIT")
    })
    .await
    .map_err(|_| "TIMEOUT")?
}
async fn refresh(dir: &Path, force: bool) -> Result<(), &'static str> {
    let old = load(dir);
    if !force {
        let dev = Path::new("assets/chat_emojis");
        if let Some(m) = &old {
            publish_cached(dir, m);
        } else if let Some(m) = load(dev) {
            publish_cached(dev, &m);
        }
    }
    let data = get("emojis.json", 65536).await?;
    let m = parse(&data).ok_or("MANIFEST")?;
    let mut ready = BTreeSet::new();
    for e in &m.emojis {
        if !e.file.is_empty()
            && old.as_ref().is_some_and(|o| {
                o.emojis
                    .iter()
                    .any(|x| x.file == e.file && x.hash == e.hash)
            })
            && valid(dir, e)
        {
            ready.insert(e.id.clone());
        }
    }
    publish(dir, &m, &ready);
    fs::create_dir_all(dir).map_err(|_| "CACHE_DIR")?;
    let mut complete = true;
    for e in &m.emojis {
        if e.file.is_empty() || ready.contains(&e.id) {
            continue;
        }
        let result = get(&e.file, 2097152).await.and_then(|d| {
            if !png(&d, e.frames) {
                return Err("PNG");
            }
            atomic_write(&dir.join(&e.file), &d).map_err(|_| "CACHE_WRITE")
        });
        match result {
            Ok(()) => {
                ready.insert(e.id.clone());
                publish(dir, &m, &ready);
            }
            Err(reason) => {
                if complete {
                    eprintln!("[emoji] {} {reason}", e.id);
                }
                complete = false;
            }
        }
    }
    if complete {
        atomic_write(&dir.join("emojis.json"), &data).map_err(|_| "CACHE_MANIFEST")?;
    }
    Ok(())
}
fn publish_cached(dir: &Path, m: &Manifest) {
    let ready = m
        .emojis
        .iter()
        .filter(|e| !e.file.is_empty() && valid(dir, e))
        .map(|e| e.id.clone())
        .collect();
    publish(dir, m, &ready);
}
/// # Safety
/// path is a C string and dst has cap writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_chat_catalog(
    path: *const c_char,
    dst: *mut u8,
    cap: usize,
    force: bool,
) -> usize {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if (force || !STARTED.load(Ordering::Acquire))
        && let (Ok(rt), Ok(p)) = (super::super::net::runtime(), unsafe { text_from_c(path) })
        && claim(&REQUESTS, force)
    {
        STARTED.store(true, Ordering::Release);
        let dir = PathBuf::from(p);
        rt.spawn(async move {
            let mut forced = force;
            loop {
                if let Err(reason) = refresh(&dir, forced).await {
                    eprintln!("[emoji] {reason}");
                }
                if !again(&REQUESTS) {
                    break;
                }
                forced = true;
            }
        });
    }
    let list = LIST.lock().unwrap();
    if list.len() > cap {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping(list.as_ptr(), dst, list.len()) }
    list.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_static_and_frozen_sheets() {
        for frames in [1, 4] {
            let data = serde_json::json!({"version":2,"emojis":[{
                "id":"thanks","file":"thanks.png","frames":frames,"fps":0,
                "hash":"abc","label":"thanks","category":"tactical"
            }]});
            let m = parse(data.to_string().as_bytes()).unwrap();
            assert_eq!((m.emojis[0].frames, m.emojis[0].fps), (frames, 0));
        }
    }

    #[test]
    fn merges_forced_requests_without_losing_handoff() {
        let state = AtomicU8::new(0);
        assert!(claim(&state, false));
        assert!(!claim(&state, false));
        assert!(!claim(&state, true));
        assert!(!claim(&state, true));
        assert!(again(&state));
        assert_eq!(state.load(Ordering::Acquire), BUSY);
        assert!(!again(&state));
        assert!(claim(&state, true));
        assert!(!again(&state));
    }
}
