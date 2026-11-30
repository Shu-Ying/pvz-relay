#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SpectateLink {
    Lan,
    Direct,
    #[default]
    Unknown,
    Turn,
}

impl SpectateLink {
    pub fn uses_turn_budget(self) -> bool {
        matches!(self, Self::Unknown | Self::Turn)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lan => "lan",
            Self::Direct => "direct",
            Self::Unknown => "unknown",
            Self::Turn => "turn",
        }
    }
}

pub const MAX_DATAGRAM: usize = 1200;
pub const MAX_FRAGMENTS: usize = 28;
pub const HEARTBEAT: u8 = 1;
pub const UPLOAD: u8 = 2;
pub const DOWNLOAD: u8 = 3;
pub const TOKEN_BYTES: usize = 16;
pub const UPLOAD_FRAGMENT_OFFSET: usize = 1 + TOKEN_BYTES;
pub const DOWNLOAD_FRAGMENT_OFFSET: usize = 6;
pub const DOWNLOAD_HEADER: usize = DOWNLOAD_FRAGMENT_OFFSET + 6;
pub const MAX_FRAGMENT: usize = MAX_DATAGRAM - (UPLOAD_FRAGMENT_OFFSET + 6);

pub struct Fragment<'a> {
    pub sequence: u32,
    pub index: usize,
    pub count: usize,
    pub payload: &'a [u8],
}

pub fn fragment(bytes: &[u8], offset: usize) -> Option<Fragment<'_>> {
    let sequence = u32::from_le_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?);
    let index = usize::from(*bytes.get(offset + 4)?);
    let count = usize::from(*bytes.get(offset + 5)?);
    let payload = bytes.get(offset + 6..)?;
    if sequence == 0
        || index >= count
        || count > MAX_FRAGMENTS
        || payload.is_empty()
        || payload.len() > MAX_FRAGMENT
        || (index + 1 != count && payload.len() != MAX_FRAGMENT)
    {
        return None;
    }
    Some(Fragment {
        sequence,
        index,
        count,
        payload,
    })
}
