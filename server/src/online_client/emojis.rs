use super::*;
use std::sync::OnceLock;
#[derive(Deserialize)]
struct Manifest {
    version: u64,
    emojis: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    id: String,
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
                || !files.insert(e.file.to_ascii_lowercase())
                || !(1..=32).contains(&e.id.len())
                || !e
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                || !e.file.ends_with(".png")
                || e.file.len() > 96
                || !e
                    .file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
                || !(1..=16).contains(&e.frames)
                || e.fps > 60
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
fn publish(dir: &Path, m: &Manifest) {
    let mut list = format!("{}\n", m.version);
    for e in &m.emojis {
        if valid(dir, e) {
            list.push_str(&format!(
                "{} {} {} {} {}\n",
                e.id,
                e.hash,
                e.frames,
                e.fps,
                dir.join(&e.file).display()
            ));
        }
    }
    *LIST.lock().unwrap() = list.into_bytes();
}
async fn get(file: &str, max: usize) -> Option<Vec<u8>> {
    let url = Url::parse(&format!("https://pvz.diuse.work/chat_emojis/{file}")).ok()?;
    timeout(Duration::from_secs(5), async {
        let mut r = super::super::net::get_resource(
            &url,
            if file.ends_with(".png") {
                "image/png"
            } else {
                "application/json"
            },
        )
        .await
        .ok()?;
        let h = read_http_head(&mut r).await.ok()?;
        if h.status != 200 {
            return None;
        }
        read_body_limited(&mut r, h.length, h.chunked, max)
            .await
            .ok()
    })
    .await
    .ok()?
}
async fn refresh(dir: PathBuf) -> Option<()> {
    let old = load(&dir);
    if let Some(m) = &old {
        publish(&dir, m)
    } else {
        let dev = Path::new("assets/chat_emojis");
        if let Some(m) = load(dev) {
            publish(dev, &m)
        }
    }
    let data = get("emojis.json", 65536).await?;
    let m = parse(&data)?;
    fs::create_dir_all(&dir).ok()?;
    for e in &m.emojis {
        if old.as_ref().is_some_and(|o| {
            o.emojis
                .iter()
                .any(|x| x.file == e.file && x.hash == e.hash)
        }) && valid(&dir, e)
        {
            continue;
        }
        let d = get(&e.file, 2097152).await?;
        if !png(&d, e.frames) {
            return None;
        }
        atomic_write(&dir.join(&e.file), &d).ok()?;
    }
    atomic_write(&dir.join("emojis.json"), &data).ok()?;
    publish(&dir, &m);
    Some(())
}
/// # Safety
/// path is a C string and dst has cap writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_chat_catalog(path: *const c_char, dst: *mut u8, cap: usize) -> usize {
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        if let (Ok(rt), Ok(p)) = (super::super::net::runtime(), unsafe { text_from_c(path) }) {
            rt.spawn(refresh(PathBuf::from(p)));
        }
    });
    let list = LIST.lock().unwrap();
    if list.len() > cap {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping(list.as_ptr(), dst, list.len()) }
    list.len()
}
