use super::*;
use aho_corasick::AhoCorasick;
use std::{
    collections::VecDeque,
    fmt::Write,
    sync::{Arc, LazyLock, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) struct ChatMessage {
    msg_id: u64,
    sender_id: u64,
    sender_label: String,
    kind: &'static str,
    content: String,
    timestamp_ms: u128,
}
pub(crate) struct Filter {
    ac: AhoCorasick,
    severe: Vec<bool>,
    threshold: u32,
}
static FILTER: LazyLock<RwLock<Arc<Filter>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Filter::parse(DEFAULT, 3).unwrap())));
const DEFAULT: &str = include_str!("../../deploy/chat-words.txt");

fn normalize(text: &str) -> (String, Vec<(usize, usize)>) {
    let mut clean = String::new();
    let mut spans = Vec::new();
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        let c = if ('\u{ff01}'..='\u{ff5e}').contains(&c) {
            char::from_u32(c as u32 - 0xfee0).unwrap()
        } else {
            c
        };
        if c.is_alphanumeric() {
            for ch in c.to_lowercase() {
                clean.push(ch);
                spans.extend(std::iter::repeat_n((i, end), ch.len_utf8()));
            }
        }
    }
    (clean, spans)
}
impl Filter {
    fn parse(source: &str, threshold: u32) -> Result<Self, &'static str> {
        let mut words = Vec::new();
        let mut severe = Vec::new();
        for line in source
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let (level, word) = line.split_once(' ').ok_or("invalid chat dictionary")?;
            let word = normalize(word).0;
            if word.is_empty() || !matches!(level, "mild" | "severe") {
                return Err("invalid chat rule");
            }
            words.push(word);
            severe.push(level == "severe");
        }
        if words.is_empty() || threshold == 0 {
            return Err("empty chat dictionary or zero threshold");
        }
        Ok(Self {
            ac: AhoCorasick::new(words).map_err(|_| "invalid dictionary")?,
            severe,
            threshold,
        })
    }
    fn mask(&self, text: &str) -> Option<String> {
        let (clean, spans) = normalize(text);
        let mut ranges = Vec::new();
        for m in self.ac.find_overlapping_iter(&clean) {
            if self.severe[m.pattern().as_usize()] {
                return None;
            }
            ranges.push((spans[m.start()].0, spans[m.end() - 1].1));
        }
        ranges.sort_unstable();
        let mut result = String::new();
        let mut pos = 0;
        for (start, end) in ranges {
            if start >= pos {
                result.push_str(&text[pos..start]);
                result.push_str("***");
            }
            pos = pos.max(end);
        }
        result.push_str(&text[pos..]);
        Some(result)
    }
}
pub(crate) fn configure(contents: &[u8], base: &std::path::Path) -> std::io::Result<()> {
    #[derive(serde::Deserialize)]
    struct Options {
        chat_words: Option<std::path::PathBuf>,
        chat_threshold: Option<u32>,
    }
    let settings: Options =
        serde_json::from_slice(contents.strip_prefix(b"\xef\xbb\xbf").unwrap_or(contents))?;
    install(prepare(
        base,
        settings.chat_words.as_deref(),
        settings.chat_threshold.unwrap_or(3),
    )?);
    Ok(())
}

pub(crate) fn prepare(
    base: &std::path::Path,
    words: Option<&std::path::Path>,
    threshold: u32,
) -> std::io::Result<Filter> {
    let source = words
        .map(|p| std::fs::read_to_string(base.join(p)))
        .transpose()?;
    Filter::parse(source.as_deref().unwrap_or(DEFAULT), threshold).map_err(std::io::Error::other)
}

pub(crate) fn install(filter: Filter) {
    *FILTER.write().unwrap() = Arc::new(filter);
}

#[derive(Default)]
struct Limit {
    sent: VecDeque<(Instant, Option<[u8; 32]>)>,
    strikes: u32,
    muted: Option<Instant>,
}
pub(super) struct Channel {
    filter: Arc<Filter>,
    limits: BTreeMap<u64, Limit>,
    cursors: BTreeMap<u64, u64>,
    next: u64,
}
impl Default for Channel {
    fn default() -> Self {
        Self {
            filter: FILTER.read().unwrap().clone(),
            limits: Default::default(),
            cursors: Default::default(),
            next: 1,
        }
    }
}
impl Channel {
    pub(super) fn detach(&mut self, id: u64) {
        self.limits.remove(&id);
        self.cursors.remove(&id);
    }
}
fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
fn reject(reason: &str, ms: u128) -> String {
    format!("CHAT_REJECTED {reason} {ms}\n")
}
// Member names are validated UTF-8 hex. Keep the label a single wire token.
fn nickname(hex: &str) -> String {
    let bytes = hex
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|p| Some(hex_nibble(p[0]).ok()? * 16 + hex_nibble(p[1]).ok()?))
        .collect::<Vec<_>>();
    let name: String = String::from_utf8_lossy(&bytes)
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' |
            '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
        .collect();
    // The role suffix keeps the token nonempty. Each client localizes a missing name.
    name.trim().replace(char::is_whitespace, "\u{a0}")
}

impl RoomState {
    pub(super) fn chat_identity(&self, c: u64) -> Option<(u64, String)> {
        if let Some(s) = self.partner_connection_seat(c) {
            let partner = self.member(s).partner.as_ref()?;
            return Some((
                partner.id,
                format!("{}(座位{s}·2P)", nickname(&partner.name)),
            ));
        }
        if let Some(i) = self.observer_connection(c) {
            let viewer = self.observers[i].as_ref()?;
            return Some((
                viewer.id,
                format!("{}(观战{})", nickname(&viewer.name), i + 1),
            ));
        }
        let s = self.connection_seat(c)?;
        let member = self.member(s);
        let role = if member.partner.is_some() { "·1P" } else { "" };
        Some((
            member.id,
            format!("{}(座位{s}{role})", nickname(&member.name)),
        ))
    }
    pub(super) fn announce_pact(&mut self, (sender_id,sender_label):(u64,String), entry:&PersonalCorruptionEntry) {
        if self.chat_history.len()==50 { self.chat_history.pop_front(); }
        self.chat_history.push_back(ChatMessage {
            msg_id:self.chat.next, sender_id, sender_label, kind:"pact",
            content:format!("{}:{}",entry.tier,entry.id),
            timestamp_ms:SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
        });
        self.chat.next+=1;
    }

    pub(super) fn announce_system(&mut self, payload: String) {
        if self.chat_history.len() == 50 {
            self.chat_history.pop_front();
        }
        self.chat_history.push_back(ChatMessage {
            msg_id: self.chat.next,
            sender_id: 0,
            sender_label: "system".into(),
            kind: "system",
            content: payload,
            timestamp_ms: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
        });
        self.chat.next += 1;
    }

    pub(super) fn append_chat(&mut self, c: u64, out: &mut String) {
        let Some(cursor) = self.chat.cursors.get_mut(&c) else {
            return;
        };
        for m in &self.chat_history {
            if m.msg_id > *cursor {
                writeln!(
                    out,
                    "CHAT_MSG {} {} {} {} {} {}",
                    m.msg_id, m.sender_id, m.sender_label, m.kind, m.content, m.timestamp_ms
                )
                .unwrap();
                *cursor = m.msg_id;
            }
        }
    }
    pub(super) fn chat_command(
        &mut self,
        c: u64,
        parts: &[&str],
        now: Instant,
    ) -> Result<String, RoomError> {
        let (sender_id, sender_label) = self.chat_identity(c).ok_or("SEAT")?;
        if parts == ["CHAT", "SYNC"] {
            self.chat.cursors.insert(c, 0);
            let mut out = format!("CHAT_SELF {sender_id}\n");
            self.append_chat(c, &mut out);
            out.push_str("CHAT_END\n");
            return Ok(out);
        }
        let limit = self.chat.limits.entry(c).or_default();
        if let Some(until) = limit.muted.filter(|t| *t > now) {
            return Ok(reject("MUTED", (until - now).as_millis() + 1));
        }
        let (kind, content, hash) = match parts {
            ["CHAT", "emoji", id] if valid_id(id) => ("emoji", id.to_string(), None),
            ["CHAT", "text", hex] if validate_hex(hex, 192, false).is_ok() => {
                let bytes = hex
                    .as_bytes()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| hex_nibble(p[0]).unwrap() * 16 + hex_nibble(p[1]).unwrap())
                    .collect::<Vec<_>>();
                let text = std::str::from_utf8(&bytes).unwrap();
                if text.trim().is_empty() {
                    return Ok(reject("INVALID", 0));
                }
                let Some(masked) = self.chat.filter.mask(text) else {
                    limit.strikes += 1;
                    if limit.strikes >= self.chat.filter.threshold {
                        limit.strikes = 0;
                        limit.muted = Some(now + Duration::from_secs(60));
                        return Ok(reject("MUTED", 60000));
                    }
                    return Ok(reject("BLOCKED", 0));
                };
                let mut encoded = String::new();
                for b in masked.bytes() {
                    write!(encoded, "{b:02x}").unwrap();
                }
                let mut digest = [0; 32];
                digest
                    .copy_from_slice(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref());
                ("text", encoded, Some(digest))
            }
            _ => return Ok(reject("INVALID", 0)),
        };
        limit
            .sent
            .retain(|(t, _)| now.duration_since(*t) < Duration::from_secs(60));
        let mut wait = (0u128, "");
        for (t, h) in &limit.sent {
            let age = now.duration_since(*t).as_millis();
            if limit.sent.len() >= 12 {
                wait = wait.max((60000 - age, "WINDOW"))
            }
            if h.is_some() == hash.is_some() {
                let (ms, reason) = if hash.is_none() {
                    (5000u128, "EMOJI")
                } else if h == &hash {
                    (10000, "DUPLICATE")
                } else {
                    (3000, "TEXT")
                };
                wait = wait.max((ms.saturating_sub(age), reason));
            }
        }
        if wait.0 > 0 {
            return Ok(reject(wait.1, wait.0));
        }
        limit.sent.push_back((now, hash));
        if self.chat_history.len() == 50 {
            self.chat_history.pop_front();
        }
        self.chat_history.push_back(ChatMessage {
            msg_id: self.chat.next,
            sender_id,
            sender_label,
            kind,
            content,
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
        });
        self.chat.next += 1;
        Ok(format!("CHAT_OK {kind}\n"))
    }
}
#[test]
fn dictionary() {
    let f = Filter::parse("mild bad\nsevere spam", 3).unwrap();
    assert_eq!(f.mask("aＢ .a\u{200b}D!").unwrap(), "a***!");
    assert!(f.mask("s-P aＭ").is_none());
    assert!(valid_id("new_42") && valid_id(&"z".repeat(32)));
    for bad in ["", "A", "-", "中文", &"x".repeat(33)] {
        assert!(!valid_id(bad))
    }
}

#[test]
fn clean_names() {
    assert_eq!(nickname("20e2808b0920"), "");
    assert_eq!(nickname("2041204220"), "A\u{a0}B");
}
