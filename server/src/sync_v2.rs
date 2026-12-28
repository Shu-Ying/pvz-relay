//! RelaySync v2 cross-language binary protocol & safe bounded codec.
//!
//! Wire layout is little-endian with a 24-byte uncompressed 4-byte-aligned header
//! so servers can validate causality and route `Bytes` slices without ever
//! decompressing or recompressing frame payloads.

use std::fmt;

#[cfg(any(feature = "online-server", feature = "online-client"))]
pub type WireBytes = tokio_tungstenite::tungstenite::Bytes;
#[cfg(not(any(feature = "online-server", feature = "online-client")))]
pub type WireBytes = std::sync::Arc<[u8]>;

#[cfg(any(feature = "online-server", feature = "online-client"))]
#[inline]
pub fn wire_bytes_from_vec(bytes: Vec<u8>) -> WireBytes {
    WireBytes::from(bytes)
}

#[cfg(not(any(feature = "online-server", feature = "online-client")))]
#[inline]
pub fn wire_bytes_from_vec(bytes: Vec<u8>) -> WireBytes {
    std::sync::Arc::from(bytes)
}

pub const MAGIC_FRAME: [u8; 2] = *b"RS";
pub const MAGIC_REQ_IFRAME: [u8; 2] = *b"RI";
pub const MAGIC_SYNC_NACK: [u8; 2] = *b"RN";
pub const MAGIC_CURSOR_SUB: [u8; 2] = *b"RC";

pub const PROTOCOL_VERSION: u8 = 2;
pub const HEADER_SIZE: usize = 24;
pub const REQ_IFRAME_SIZE: usize = 6;
pub const SYNC_NACK_SIZE: usize = 10;
pub const CURSOR_SUB_SIZE: usize = 12;

pub const FLAG_IFRAME: u8 = 0x10;
pub const FLAG_COMPRESSED: u8 = 0x20;
pub const FLAG_HAS_COOP_EXT: u8 = 0x40;
pub const FLAG_BUNDLE: u8 = 0x80;

pub const CODEC_RAW: u8 = 0;
pub const CODEC_ZLIB: u8 = 1;
pub const CODEC_LZ4: u8 = 2;

pub const SEC_ENV_HUD: u16 = 1 << 0;
pub const SEC_PLANTS: u16 = 1 << 1;
pub const SEC_ZOMBIES: u16 = 1 << 2;
pub const SEC_PROJ_EVENTS: u16 = 1 << 3;
pub const SEC_LOOT_EVENTS: u16 = 1 << 4;
pub const SEC_GRID_AND_FX: u16 = 1 << 5;
pub const SEC_COOP_EXT: u16 = 1 << 6;
pub const SEC_CUSTOM_SPRITES: u16 = 1 << 7;
pub const ALL_SECTIONS_MASK: u16 = 0x00FF;

pub const ENV_SUB_CORE: u16 = 1 << 0;
pub const ENV_SUB_SCORE: u16 = 1 << 1;
pub const ENV_SUB_TERRAIN: u16 = 1 << 2;
pub const ENV_SUB_SLOTS: u16 = 1 << 3;
pub const ENV_SUB_BOSS: u16 = 1 << 4;

pub const PLANT_DIRTY_ACTION: u8 = 1 << 0;
pub const PLANT_DIRTY_HEALTH: u8 = 1 << 1;
pub const PLANT_DIRTY_ELEMENT: u8 = 1 << 2;
pub const PLANT_DIRTY_ROLLING: u8 = 1 << 3;
pub const PLANT_DIRTY_VISUAL: u8 = 1 << 4;

pub const PLANT_VISUAL_SQUISHED: u8 = 1 << 0;
pub const PLANT_VISUAL_EATEN_FLASH: u8 = 1 << 1;
pub const PLANT_VISUAL_CAFFEINE: u8 = 1 << 2;
pub const PLANT_VISUAL_BURNING: u8 = 1 << 3;
pub const PLANT_VISUAL_REFLECTED_SLOW: u8 = 1 << 4;
pub const PLANT_VISUAL_REFLECTED_PARALYZE: u8 = 1 << 5;
pub const PLANT_VISUAL_REFLECTED_BURN: u8 = 1 << 6;
pub const PLANT_VISUAL_MINI_CHERRY: u8 = 1 << 7;

// Bit assignments shared with RelaySyncV2.h.
pub const ZOMBIE_CHARMED: u16 = 1 << 0;
pub const ZOMBIE_BLIND_BOX: u16 = 1 << 1;
pub const ZOMBIE_IN_POOL: u16 = 1 << 2;
pub const ZOMBIE_ENRAGED: u16 = 1 << 3;
pub const ZOMBIE_CHILLED: u16 = 1 << 4;
pub const ZOMBIE_BUTTERED: u16 = 1 << 5;
pub const ZOMBIE_FROZEN: u16 = 1 << 6;
pub const ZOMBIE_EATING: u16 = 1 << 7;
pub const ZOMBIE_HEADLESS: u16 = 1 << 8;
pub const ZOMBIE_ARMLESS: u16 = 1 << 9;
pub const ZOMBIE_HAS_OBJECT: u16 = 1 << 10;
pub const ZOMBIE_BLOWING_AWAY: u16 = 1 << 11;
pub const ZOMBIE_SHOCKED: u16 = 1 << 12;
pub const ZOMBIE_BARRIER: u16 = 1 << 13;
pub const ZOMBIE_KNOCKBACK: u16 = 1 << 14;
pub const ZOMBIE_SPECIAL_MOTION: u16 = 1 << 15;
pub const PROJ_BIG: u16 = 1 << 0;
pub const PROJ_FIRE: u16 = 1 << 1;
pub const PROJ_BLUE_FIRE: u16 = 1 << 2;
pub const PROJ_RICOCHET: u16 = 1 << 3;
pub const PROJ_VARIANT: u16 = 1 << 4;
pub const PROJ_RETURNING: u16 = 1 << 5;
pub const PROJ_PORTAL: u16 = 1 << 6;
pub const PROJ_GROUND: u16 = 1 << 7;
pub const PROJ_TIDAL: u16 = 1 << 8;
pub const PROJ_ALLOW_HOLD: u16 = 1 << 9;
pub const PROJ_COB_ARTILLERY: u16 = 1 << 10;
pub const PROJ_FAMILY_METEOR: u16 = 1 << 11;
pub const PROJ_ICE_LANCE: u16 = 1 << 12;
pub const PROJ_SPORE_WAVE: u16 = 1 << 13;
pub const PROJ_REFLECTED: u16 = 1 << 14;
pub const PROJ_GOLD_STAR: u16 = 1 << 15;
pub const WEATHER_NONE: u8 = 0;
pub const WEATHER_SNOW: u8 = 1;
pub const WEATHER_LIGHTNING: u8 = 2;
pub const WEATHER_FOG: u8 = 4;
pub const WEATHER_FULL_POOL: u8 = 1 << 3;
pub const WEATHER_ACID_RAIN: u8 = 1 << 4;
pub const WEATHER_WATERWAY: u8 = 1 << 5;
pub const WEATHER_SNOW_DETAILS: u8 = 1 << 6;
pub const WEATHER_MAP_THEME: u8 = 1 << 7;
pub const SPRITE_BOSS_POSE: u8 = 1;
pub const SPRITE_GROUND: u8 = 2;
pub const SPRITE_ABSOLUTE_FRAME: u8 = 4;
pub const SPRITE_ROW_SHIFT: u8 = 3;
pub const SPRITE_ROW_MASK: u8 = 0x38;
pub const SPRITE_ROW_TOP: u8 = 6;
pub const SPRITE_ROW_SORTED: u8 = 1 << 6;
pub const SPRITE_HIDE_IMP: u8 = 1 << 7;

pub const SPRITE_ASSET_MAGNET_BASE: u32 = 0x0001_0000;
pub const SPRITE_ASSET_COB_TARGET: u32 = 0x0002_0000;

pub const FX_KIND_NATIVE_PARTICLE: u8 = 10;
pub const FX_KIND_BOARD_TRANSIENT: u8 = 11;
pub const FX_KIND_EGYPT_SANDSTORM: u8 = 12;

pub const GRID_KIND_POTATO_SCORCH: u8 = 100;
pub const GRID_KIND_ELEMENT_MIST: u8 = 101;
pub const GRID_KIND_FRIENDLY_ICE: u8 = 102;

pub const ZOMBIE_DIRTY_POS: u8 = 1 << 0;
pub const ZOMBIE_DIRTY_HEALTH: u8 = 1 << 1;
pub const ZOMBIE_DIRTY_ELEMENTS: u8 = 1 << 2;
pub const ZOMBIE_DIRTY_TRACKS: u8 = 1 << 3;
pub const ZOMBIE_DIRTY_ANIM: u8 = 1 << 4;
pub const ZOMBIE_DIRTY_VISUAL: u8 = 1 << 5;

pub const ZOMBIE_DYING_FLAG: u8 = 1 << 0;
pub const ZOMBIE_NO_SHADOW_FLAG: u8 = 1 << 1;
pub const ZOMBIE_ELECTRIC_CHAR_FLAG: u8 = 1 << 2;
pub const ZOMBIE_DYING_FLAGS_MASK: u8 = ZOMBIE_DYING_FLAG | ZOMBIE_NO_SHADOW_FLAG | ZOMBIE_ELECTRIC_CHAR_FLAG;

pub const ZOMBIE_VISUAL_BURNED_BLACK: u8 = 1 << 0;
pub const ZOMBIE_VISUAL_MOWERED: u8 = 1 << 1;
pub const ZOMBIE_VISUAL_JACK_RUSHING: u8 = 1 << 2;
pub const ZOMBIE_VISUAL_PLANT_STUNNED: u8 = 1 << 3;
pub const ZOMBIE_VISUAL_PYRO_POISON_DOT: u8 = 1 << 4;
pub const ZOMBIE_VISUAL_SPIKE_SLOW: u8 = 1 << 5;
pub const ZOMBIE_VISUAL_KELP_SLOW: u8 = 1 << 6;
pub const ZOMBIE_VISUAL_BOUNCING_SPIN: u8 = 1 << 7;

pub const HUD_SHOVEL: u8 = 1;
pub const HUD_GLOVE: u8 = 2;
pub const HUD_SHOVEL_HELD: u8 = 4;
pub const HUD_GLOVE_HELD: u8 = 8;
pub const SLOT_ACTIVE: u8 = 1;
pub const SLOT_REFRESHING: u8 = 2;
pub const SLOT_JACKPOT: u8 = 4;
pub const SLOT_MAGAZINE: u8 = 8;
pub const SLOT_DIM: u8 = 16;
pub const SLOT_HELD: u8 = 32;
pub const SLOT_CHOSEN: u8 = 64;
pub const SLOT_MACHINE: u8 = 128;

pub const MAX_RAW_PAYLOAD_LEN: usize = 32_768;
pub const MAX_WIRE_FRAME_BYTES: usize = 33_000;
pub const MAX_BUNDLE_BYTES: usize = 48 * 1024;
pub const MAX_SEAT_INDEX: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncDecodeError {
    Truncated,
    InvalidMagic,
    UnsupportedVersion(u8),
    InvalidHeader,
    UnsupportedCodec(u8),
    PayloadTooLarge,
    CountOutOfBounds,
    TrailingBytes,
    DecompressFailed,
    NestedBundle,
}

impl fmt::Display for SyncDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for SyncDecodeError {}

#[inline]
pub fn is_v2_frame_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == MAGIC_FRAME[0] && bytes[1] == MAGIC_FRAME[1]
}

#[inline]
pub fn is_v2_control_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 2
        && bytes[0] == b'R'
        && matches!(bytes[1], b'I' | b'N' | b'C')
}

#[inline]
pub fn is_v2_wire_packet(bytes: &[u8]) -> bool {
    is_v2_frame_magic(bytes) || is_v2_control_magic(bytes)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelaySyncHeaderV2 {
    pub magic: [u8; 2],
    pub version_flags: u8,
    pub codec_and_seat: u8,
    pub raw_payload_len: u16,
    pub epoch_id: u16,
    pub section_mask: u16,
    pub bundle_count: u16,
    pub frame_seq: u32,
    pub base_seq: u32,
    pub board_tick: u32,
}

const _: () = assert!(std::mem::size_of::<RelaySyncHeaderV2>() == HEADER_SIZE);

impl RelaySyncHeaderV2 {
    pub fn new_single(
        iframe: bool,
        compressed: bool,
        codec: u8,
        fx_tier: u8,
        seat_index: u8,
        raw_payload_len: u16,
        epoch_id: u16,
        section_mask: u16,
        frame_seq: u32,
        base_seq: u32,
        board_tick: u32,
    ) -> Self {
        let mut flags = PROTOCOL_VERSION & 0x0F;
        if iframe {
            flags |= FLAG_IFRAME;
        }
        if compressed {
            flags |= FLAG_COMPRESSED;
        }
        if (section_mask & SEC_COOP_EXT) != 0 {
            flags |= FLAG_HAS_COOP_EXT;
        }
        let codec_and_seat = (codec & 0x03) | ((fx_tier & 0x03) << 2) | ((seat_index & 0x03) << 4);
        Self {
            magic: MAGIC_FRAME,
            version_flags: flags,
            codec_and_seat,
            raw_payload_len,
            epoch_id,
            section_mask,
            bundle_count: 0,
            frame_seq,
            base_seq,
            board_tick,
        }
    }

    pub fn version(&self) -> u8 {
        self.version_flags & 0x0F
    }
    pub fn is_iframe(&self) -> bool {
        (self.version_flags & FLAG_IFRAME) != 0
    }
    pub fn is_compressed(&self) -> bool {
        (self.version_flags & FLAG_COMPRESSED) != 0
    }
    pub fn has_coop_ext(&self) -> bool {
        (self.version_flags & FLAG_HAS_COOP_EXT) != 0
    }
    pub fn is_bundle(&self) -> bool {
        (self.version_flags & FLAG_BUNDLE) != 0
    }
    pub fn codec(&self) -> u8 {
        self.codec_and_seat & 0x03
    }
    pub fn fx_tier(&self) -> u8 {
        (self.codec_and_seat >> 2) & 0x03
    }
    pub fn seat_index(&self) -> u8 {
        (self.codec_and_seat >> 4) & 0x03
    }

    pub fn write_bytes(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.magic);
        out.push(self.version_flags);
        out.push(self.codec_and_seat);
        out.extend_from_slice(&self.raw_payload_len.to_le_bytes());
        out.extend_from_slice(&self.epoch_id.to_le_bytes());
        out.extend_from_slice(&self.section_mask.to_le_bytes());
        out.extend_from_slice(&self.bundle_count.to_le_bytes());
        out.extend_from_slice(&self.frame_seq.to_le_bytes());
        out.extend_from_slice(&self.base_seq.to_le_bytes());
        out.extend_from_slice(&self.board_tick.to_le_bytes());
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, SyncDecodeError> {
        if bytes.len() < HEADER_SIZE {
            return Err(SyncDecodeError::Truncated);
        }
        if bytes[0..2] != MAGIC_FRAME {
            return Err(SyncDecodeError::InvalidMagic);
        }
        let version_flags = bytes[2];
        let version = version_flags & 0x0F;
        if version != PROTOCOL_VERSION {
            return Err(SyncDecodeError::UnsupportedVersion(version));
        }
        let codec_and_seat = bytes[3];
        if (codec_and_seat & 0xC0) != 0 {
            return Err(SyncDecodeError::InvalidHeader);
        }
        let codec = codec_and_seat & 0x03;
        if codec > CODEC_LZ4 {
            return Err(SyncDecodeError::UnsupportedCodec(codec));
        }
        let fx_tier = (codec_and_seat >> 2) & 0x03;
        if fx_tier > 2 {
            return Err(SyncDecodeError::InvalidHeader);
        }
        let raw_payload_len = u16::from_le_bytes([bytes[4], bytes[5]]);
        let epoch_id = u16::from_le_bytes([bytes[6], bytes[7]]);
        let section_mask = u16::from_le_bytes([bytes[8], bytes[9]]);
        let bundle_count = u16::from_le_bytes([bytes[10], bytes[11]]);
        let frame_seq = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let base_seq = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let board_tick = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);

        if epoch_id == 0 || frame_seq == 0 {
            return Err(SyncDecodeError::InvalidHeader);
        }
        if (section_mask & !ALL_SECTIONS_MASK) != 0 {
            return Err(SyncDecodeError::InvalidHeader);
        }
        let is_bundle = (version_flags & FLAG_BUNDLE) != 0;
        let is_iframe = (version_flags & FLAG_IFRAME) != 0;
        let is_compressed = (version_flags & FLAG_COMPRESSED) != 0;
        if is_bundle {
            if is_compressed || raw_payload_len != 0 || bundle_count == 0 {
                return Err(SyncDecodeError::InvalidHeader);
            }
        } else {
            if bundle_count != 0 {
                return Err(SyncDecodeError::InvalidHeader);
            }
            if usize::from(raw_payload_len) > MAX_RAW_PAYLOAD_LEN {
                return Err(SyncDecodeError::PayloadTooLarge);
            }
            if is_iframe && base_seq != 0 {
                return Err(SyncDecodeError::InvalidHeader);
            }
            if !is_iframe && base_seq == 0 {
                return Err(SyncDecodeError::InvalidHeader);
            }
            if !is_compressed && codec != CODEC_RAW {
                return Err(SyncDecodeError::InvalidHeader);
            }
        }
        Ok(Self {
            magic: MAGIC_FRAME,
            version_flags,
            codec_and_seat,
            raw_payload_len,
            epoch_id,
            section_mask,
            bundle_count,
            frame_seq,
            base_seq,
            board_tick,
        })
    }
}

/// Control frame: Server -> 1P request for immediate I-Frame (6 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReqIframeV2 {
    pub seat_index: u8,
    pub expected_epoch: u16,
}

impl ReqIframeV2 {
    pub fn encode(self) -> [u8; REQ_IFRAME_SIZE] {
        let ep = self.expected_epoch.to_le_bytes();
        [
            MAGIC_REQ_IFRAME[0],
            MAGIC_REQ_IFRAME[1],
            PROTOCOL_VERSION,
            self.seat_index & 0x03,
            ep[0],
            ep[1],
        ]
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SyncDecodeError> {
        if bytes.len() != REQ_IFRAME_SIZE {
            return Err(if bytes.len() < REQ_IFRAME_SIZE {
                SyncDecodeError::Truncated
            } else {
                SyncDecodeError::TrailingBytes
            });
        }
        if bytes[0..2] != MAGIC_REQ_IFRAME {
            return Err(SyncDecodeError::InvalidMagic);
        }
        if bytes[2] != PROTOCOL_VERSION {
            return Err(SyncDecodeError::UnsupportedVersion(bytes[2]));
        }
        if bytes[3] > MAX_SEAT_INDEX {
            return Err(SyncDecodeError::InvalidHeader);
        }
        Ok(Self {
            seat_index: bytes[3],
            expected_epoch: u16::from_le_bytes([bytes[4], bytes[5]]),
        })
    }
}

/// Control frame: Viewer/2P -> Server NACK with last good sequence (10 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncNackV2 {
    pub seat_index: u8,
    pub epoch_id: u16,
    pub last_good_seq: u32,
}

impl SyncNackV2 {
    pub fn encode(self) -> [u8; SYNC_NACK_SIZE] {
        let ep = self.epoch_id.to_le_bytes();
        let sq = self.last_good_seq.to_le_bytes();
        [
            MAGIC_SYNC_NACK[0],
            MAGIC_SYNC_NACK[1],
            PROTOCOL_VERSION,
            self.seat_index & 0x03,
            ep[0],
            ep[1],
            sq[0],
            sq[1],
            sq[2],
            sq[3],
        ]
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SyncDecodeError> {
        if bytes.len() != SYNC_NACK_SIZE {
            return Err(if bytes.len() < SYNC_NACK_SIZE {
                SyncDecodeError::Truncated
            } else {
                SyncDecodeError::TrailingBytes
            });
        }
        if bytes[0..2] != MAGIC_SYNC_NACK {
            return Err(SyncDecodeError::InvalidMagic);
        }
        if bytes[2] != PROTOCOL_VERSION {
            return Err(SyncDecodeError::UnsupportedVersion(bytes[2]));
        }
        if bytes[3] > MAX_SEAT_INDEX {
            return Err(SyncDecodeError::InvalidHeader);
        }
        Ok(Self {
            seat_index: bytes[3],
            epoch_id: u16::from_le_bytes([bytes[4], bytes[5]]),
            last_good_seq: u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]),
        })
    }
}

/// Control frame: Viewer/2P -> Server cursor subscription / seat switch (12 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorSubV2 {
    pub target_seat: u8, // 0 = unsubscribe, 1..=4 = room seat
    pub switch_gen: u8,
    pub have_epoch: u16,
    pub have_seq: u32,
    pub flags: u16,
}

impl CursorSubV2 {
    pub fn encode(self) -> [u8; CURSOR_SUB_SIZE] {
        let ver_seat = (PROTOCOL_VERSION & 0x0F) | ((self.target_seat & 0x0F) << 4);
        let ep = self.have_epoch.to_le_bytes();
        let sq = self.have_seq.to_le_bytes();
        let fl = self.flags.to_le_bytes();
        [
            MAGIC_CURSOR_SUB[0],
            MAGIC_CURSOR_SUB[1],
            ver_seat,
            self.switch_gen,
            ep[0],
            ep[1],
            sq[0],
            sq[1],
            sq[2],
            sq[3],
            fl[0],
            fl[1],
        ]
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SyncDecodeError> {
        if bytes.len() != CURSOR_SUB_SIZE {
            return Err(if bytes.len() < CURSOR_SUB_SIZE {
                SyncDecodeError::Truncated
            } else {
                SyncDecodeError::TrailingBytes
            });
        }
        if bytes[0..2] != MAGIC_CURSOR_SUB {
            return Err(SyncDecodeError::InvalidMagic);
        }
        let ver = bytes[2] & 0x0F;
        if ver != PROTOCOL_VERSION {
            return Err(SyncDecodeError::UnsupportedVersion(ver));
        }
        let target_seat = (bytes[2] >> 4) & 0x0F;
        if target_seat > 4 {
            return Err(SyncDecodeError::InvalidHeader);
        }
        Ok(Self {
            target_seat,
            switch_gen: bytes[3],
            have_epoch: u16::from_le_bytes([bytes[4], bytes[5]]),
            have_seq: u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]),
            flags: u16::from_le_bytes([bytes[10], bytes[11]]),
        })
    }
}

/// Pack a slice of complete single-frame wire buffers into one or more `SyncBundle`
/// packets, each strictly `<= max_bundle_bytes` (default `MAX_BUNDLE_BYTES = 48 KiB`).
/// If a single frame alone exceeds `max_bundle_bytes`, it is emitted standalone.
pub fn pack_sync_bundles(frames: &[WireBytes], max_bundle_bytes: usize) -> Result<Vec<WireBytes>, SyncDecodeError> {
    if frames.is_empty() {
        return Ok(Vec::new());
    }
    let limit = max_bundle_bytes.max(HEADER_SIZE + 2);
    let mut bundles = Vec::new();
    let mut start = 0usize;
    while start < frames.len() {
        let mut end = start;
        let mut size = HEADER_SIZE;
        while end < frames.len() {
            let wire = &frames[end];
            let hdr = RelaySyncHeaderV2::parse(wire)?;
            if hdr.is_bundle() {
                return Err(SyncDecodeError::NestedBundle);
            }
            let entry_len = 2 + wire.len();
            if wire.len() > usize::from(u16::MAX) {
                return Err(SyncDecodeError::PayloadTooLarge);
            }
            if end > start && size + entry_len > limit {
                break;
            }
            size += entry_len;
            end += 1;
            if end - start >= usize::from(u16::MAX) {
                break;
            }
        }
        let slice = &frames[start..end];
        if slice.len() == 1 && HEADER_SIZE + 2 + slice[0].len() > limit {
            bundles.push(slice[0].clone());
        } else {
            let first = RelaySyncHeaderV2::parse(&slice[0])?;
            let last = RelaySyncHeaderV2::parse(&slice[slice.len() - 1])?;
            let mut flags = (PROTOCOL_VERSION & 0x0F) | FLAG_BUNDLE;
            if first.is_iframe() {
                flags |= FLAG_IFRAME;
            }
            if slice.iter().any(|w| RelaySyncHeaderV2::parse(w).is_ok_and(|h| h.has_coop_ext())) {
                flags |= FLAG_HAS_COOP_EXT;
            }
            let hdr = RelaySyncHeaderV2 {
                magic: MAGIC_FRAME,
                version_flags: flags,
                codec_and_seat: (first.fx_tier() << 2) | (first.seat_index() << 4),
                raw_payload_len: 0,
                epoch_id: first.epoch_id,
                section_mask: 0,
                bundle_count: slice.len() as u16,
                frame_seq: first.frame_seq,
                base_seq: last.frame_seq,
                board_tick: last.board_tick,
            };
            let mut buf = Vec::with_capacity(size);
            hdr.write_bytes(&mut buf);
            for w in slice {
                buf.extend_from_slice(&(w.len() as u16).to_le_bytes());
                buf.extend_from_slice(w);
            }
            bundles.push(wire_bytes_from_vec(buf));
        }
        start = end;
    }
    Ok(bundles)
}

/// Unpack a `SyncBundle` (or return a 1-element slice if the input is a single frame).
pub fn unpack_sync_bundle(wire: &[u8]) -> Result<Vec<&[u8]>, SyncDecodeError> {
    let hdr = RelaySyncHeaderV2::parse(wire)?;
    if !hdr.is_bundle() {
        return Ok(vec![wire]);
    }
    let mut pos = HEADER_SIZE;
    let count = usize::from(hdr.bundle_count);
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if pos + 2 > wire.len() {
            return Err(SyncDecodeError::Truncated);
        }
        let sub_len = usize::from(u16::from_le_bytes([wire[pos], wire[pos + 1]]));
        pos += 2;
        if sub_len < HEADER_SIZE || pos + sub_len > wire.len() {
            return Err(SyncDecodeError::Truncated);
        }
        let sub = &wire[pos..pos + sub_len];
        let sub_hdr = RelaySyncHeaderV2::parse(sub)?;
        if sub_hdr.is_bundle() {
            return Err(SyncDecodeError::NestedBundle);
        }
        out.push(sub);
        pos += sub_len;
    }
    if pos != wire.len() {
        return Err(SyncDecodeError::TrailingBytes);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 8-Section Payload Structures & Bounded Binary Codec
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IceLaneEntry {
    pub row: u8,
    pub min_x_q4: i16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeedSlotDelta {
    pub slot_idx: u8,
    pub seed_type: u8,
    pub imitater_type: u8,
    pub charges: u8,
    pub flags: u8,
    pub cd_remaining_cs: u16,
    pub cd_total_cs: u16,
    pub cost: u16,
    pub slide: u8,
    pub burst: u8,
    pub stars: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvCoreData {
    pub sun: i32,
    pub wave: u16,
    pub total_waves: u16,
    pub game_mode: u8,
    pub flags: u8,
    pub progress: u8,
    pub waves_per_flag: u8,
    pub flag_raise: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvScoreData {
    pub team_score: i64,
    pub rush_layers: u8,
    pub rush_mult_bp: u16,
    pub rush_remaining_ms: u32,
    pub hoard_cur: u16,
    pub hoard_cap: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DriftwoodEntry {
    pub x_q4: i16,
    pub y_q4: i16,
    pub angle_q7: i16,
    pub kind: u8,
    pub value: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvTerrainData {
    pub bg_type: u8,
    pub weather_kind: u8,
    pub dark_alpha: u8,
    pub fog_left: u8,
    pub fog_offset_q4: i16,
    pub fog_alpha: [[u8; 7]; 9],
    pub ice_lanes: Vec<IceLaneEntry>,
    pub driftwood: Vec<DriftwoodEntry>,
    pub acid_shade: u8,
    pub acid_ticks_left: u16,
    pub waterway_flags: u8,
    pub waterway_pool_mask: [u16; 5],
    pub waterway_track_pos: [u8; 2],
    pub waterway_track_owner: [u8; 2],
    pub snow_frozen_pool: u8,
    pub snow_phase: u16,
    pub snow_fade: u8,
    pub snow_slide_ticks: u8,
    pub snow_slide_columns: u16,
    pub map_theme: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvSlotsData {
    pub glove_cd_ms: u16,
    pub slot_count: u8,
    pub tools: u8,
    pub slots: Vec<SeedSlotDelta>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvBossData {
    pub boss_hp: u32,
    pub boss_max_hp: u32,
    pub action_kind: u8,
    pub action_row: i8,
    pub action_col: i8,
    pub warn_mask: u8,
    pub action_remaining_ms: u32,
    pub warn_progress_bp: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvHudSection {
    pub core: Option<EnvCoreData>,
    pub score: Option<EnvScoreData>,
    pub terrain: Option<EnvTerrainData>,
    pub slots: Option<EnvSlotsData>,
    pub boss: Option<EnvBossData>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AnimClip {
    pub start: u16,
    pub count: u16,
    pub rate_q8: i16,
    pub phase: u8,
    pub loop_type: u8,
    pub blend_ticks: u8,
    pub styles: Vec<(u8, i8, u8)>, // track, render group, one-based image override
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlantSpawn {
    pub plant_id: u16,
    pub row: u8,
    pub col: u8,
    pub layer: u8,
    pub seed_type: u8,
    pub imitater_type: u8,
    pub star_and_flags: u8,
    pub hp: i32,
    pub max_hp: i32,
    pub armor: u16,
    pub max_armor: u16,
    pub action_tag: u8,
    pub visual_flags: u8,
    pub clips: [AnimClip; 4],
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlantPatch {
    pub plant_id: u16,
    pub dirty_bits: u8,
    pub action_tag: u8,
    pub clips: [AnimClip; 4],
    pub hp: i32,
    pub armor: u16,
    pub elem_type: u8,
    pub elem_gauge_bp: u16,
    pub roll_x_q4: i16,
    pub roll_y_q4: i16,
    pub visual_flags: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlantRemove {
    pub plant_id: u16,
    pub remove_reason: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlantsSection {
    pub spawns: Vec<PlantSpawn>,
    pub patches: Vec<PlantPatch>,
    pub removes: Vec<PlantRemove>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrackGroupChange {
    pub track_idx: u8,
    pub render_group: i8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZombieSpawn {
    pub zombie_id: u16,
    pub kind: u8,
    pub row: u8,
    pub x_q4: i16,
    pub y_q4: i16,
    pub vx_q8: i16,
    pub altitude_q4: i16,
    pub state_flags: u16,
    pub charm_owner_seat: u8,
    pub helm_type: u8,
    pub extra_helm_type: u8,
    pub shield_type: u8,
    pub body_hp: i32,
    pub body_max_hp: i32,
    pub helm_hp: u16,
    pub helm_max_hp: u16,
    pub extra_helm_hp: u16,
    pub extra_helm_max_hp: u16,
    pub shield_hp: u16,
    pub shield_max_hp: u16,
    pub clip: AnimClip,
    /// Packed 3-bit mask: ZOMBIE_DYING_FLAG (0x01) | ZOMBIE_NO_SHADOW_FLAG (0x02) | ZOMBIE_ELECTRIC_CHAR_FLAG (0x04).
    pub dying: u8,
    pub zombie_phase: u8,
    pub visual_flags: u8,
    pub track_bitmap: Vec<u8>,
    pub track_groups: Vec<TrackGroupChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZombiePatch {
    pub zombie_id: u16,
    pub dirty_bits: u8,
    pub pos_mode: u8,
    pub x_q4: i16,
    pub y_q4: i16,
    pub vx_q8: i16,
    pub body_hp: i32,
    pub helm_hp: u16,
    pub extra_helm_hp: u16,
    pub shield_hp: u16,
    pub slot0_type: u8,
    pub slot0_bp: u16,
    pub slot1_type: u8,
    pub slot1_bp: u16,
    pub death_mark_stacks: u8,
    pub state_flags: u16,
    pub clip: AnimClip,
    /// Packed 3-bit mask: ZOMBIE_DYING_FLAG (0x01) | ZOMBIE_NO_SHADOW_FLAG (0x02) | ZOMBIE_ELECTRIC_CHAR_FLAG (0x04).
    pub dying: u8,
    pub zombie_phase: u8,
    pub visual_flags: u8,
    pub track_changes: Vec<TrackGroupChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZombieRemove {
    pub zombie_id: u16,
    pub death_mode: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZombiesSection {
    pub spawns: Vec<ZombieSpawn>,
    pub patches: Vec<ZombiePatch>,
    pub removes: Vec<ZombieRemove>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActiveProjSnapshot {
    pub proj_id: u16,
    pub kind: u8,
    pub row: u8,
    pub motion_type: u8,
    pub visual_flags: u16,
    pub x_q4: i16,
    pub y_q4: i16,
    pub z_q4: i16,
    pub vx_q8: i16,
    pub vy_q8: i16,
    pub vz_q8: i16,
    pub spawn_tick: u32,
    pub target_id: u16,
    pub acc_z_q12: i16,
    pub shadow_y_q4: i16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjSpawn {
    pub proj_id: u16,
    pub kind: u8,
    pub row: u8,
    pub motion_type: u8,
    pub visual_flags: u16,
    pub x_q4: i16,
    pub y_q4: i16,
    pub vx_q8: i16,
    pub vy_q8: i16,
    pub vz_q8: i16,
    pub spawn_tick: u32,
    pub target_id: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjModify {
    pub proj_id: u16,
    pub modify_kind: u8,
    pub new_kind: u8,
    pub new_row: u8,
    pub visual_flags: u16,
    pub x_q4: i16,
    pub y_q4: i16,
    pub target_id: u16,
    pub aux: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjImpact {
    pub proj_id: u16,
    pub hit_x_q4: i16,
    pub vfx_and_keep: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjEventsSection {
    pub snapshots: Vec<ActiveProjSnapshot>,
    pub spawns: Vec<ProjSpawn>,
    pub modifies: Vec<ProjModify>,
    pub impacts: Vec<ProjImpact>,
}

pub const LOOT_COLLECTING: u8 = 1;
pub const LOOT_GROUNDED: u8 = 2;
pub const LOOT_VASE_CARD: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LootItem {
    pub coin_id: u16,
    pub kind: u8,
    pub motion_type: u8,
    pub seed_type: u8,
    pub start_x_q4: i16,
    pub start_y_q4: i16,
    pub end_x_q4: i16,
    pub end_y_q4: i16,
    pub spawn_tick: u32,
    pub scale_q8: u16,
    pub alpha: u8,
    pub flags: u8,
    pub imitater: u8,
    pub width: u8,
    pub height: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LootGone {
    pub coin_id: u16,
    pub reason: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LootEventsSection {
    pub snapshots: Vec<LootItem>,
    pub spawns: Vec<LootItem>,
    pub gones: Vec<LootGone>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GridOp {
    pub op: u8,
    pub grid_id: u16,
    pub kind: u8,
    pub row: u8,
    pub col: u8,
    pub hp: u16,
    pub aux: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FxEvent {
    pub fx_kind: u8,
    pub source_id: u16,
    pub x_q4: i16,
    pub y_q4: i16,
    pub param: u16,
    pub targets: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GridAndFxSection {
    pub mower_mask: Option<u8>,
    pub grid_ops: Vec<GridOp>,
    pub fx_events: Vec<FxEvent>,
    pub sounds: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoopCursorState {
    pub tool_kind: u8,
    pub seed_type: u8,
    pub x_q4: i16,
    pub y_q4: i16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoopExtSection {
    pub butter_cd_ms: u16,
    pub p1_cursor: CoopCursorState,
    pub p2_cursor: CoopCursorState,
    pub p2_slots: Vec<SeedSlotDelta>,
    // action, full stable id, center x/y, radius
    pub hotspots: Vec<(u8, u64, i16, i16, u16)>,
    pub tracks: Option<[(u8, u8); 2]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CustomSpriteEntry {
    pub sprite_id: u16,
    pub asset_hash: u32,
    pub x_q4: i16,
    pub y_q4: i16,
    pub scale_x_q8: i16,
    pub scale_y_q8: i16,
    pub alpha: u8,
    pub flags: u8,
    pub frame_idx: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CustomSpritesSection {
    pub entries: Vec<CustomSpriteEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncFramePayloadV2 {
    pub env_hud: Option<EnvHudSection>,
    pub plants: Option<PlantsSection>,
    pub zombies: Option<ZombiesSection>,
    pub proj_events: Option<ProjEventsSection>,
    pub loot_events: Option<LootEventsSection>,
    pub grid_and_fx: Option<GridAndFxSection>,
    pub coop_ext: Option<CoopExtSection>,
    pub custom_sprites: Option<CustomSpritesSection>,
}

impl SyncFramePayloadV2 {
    pub fn section_mask(&self) -> u16 {
        let mut mask = 0u16;
        if self.env_hud.is_some() { mask |= SEC_ENV_HUD; }
        if self.plants.is_some() { mask |= SEC_PLANTS; }
        if self.zombies.is_some() { mask |= SEC_ZOMBIES; }
        if self.proj_events.is_some() { mask |= SEC_PROJ_EVENTS; }
        if self.loot_events.is_some() { mask |= SEC_LOOT_EVENTS; }
        if self.grid_and_fx.is_some() { mask |= SEC_GRID_AND_FX; }
        if self.coop_ext.is_some() { mask |= SEC_COOP_EXT; }
        if self.custom_sprites.is_some() { mask |= SEC_CUSTOM_SPRITES; }
        mask
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn u8(&mut self) -> Result<u8, SyncDecodeError> {
        let b = *self.data.get(self.pos).ok_or(SyncDecodeError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }
    fn i8(&mut self) -> Result<i8, SyncDecodeError> {
        Ok(self.u8()? as i8)
    }
    fn u16(&mut self) -> Result<u16, SyncDecodeError> {
        let s = self.data.get(self.pos..self.pos + 2).ok_or(SyncDecodeError::Truncated)?;
        self.pos += 2;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn i16(&mut self) -> Result<i16, SyncDecodeError> {
        Ok(self.u16()? as i16)
    }
    fn u32(&mut self) -> Result<u32, SyncDecodeError> {
        let s = self.data.get(self.pos..self.pos + 4).ok_or(SyncDecodeError::Truncated)?;
        self.pos += 4;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn i32(&mut self) -> Result<i32, SyncDecodeError> {
        Ok(self.u32()? as i32)
    }
    fn i64(&mut self) -> Result<i64, SyncDecodeError> {
        let s = self.data.get(self.pos..self.pos + 8).ok_or(SyncDecodeError::Truncated)?;
        self.pos += 8;
        Ok(i64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
    }
    fn bytes(&mut self, len: usize) -> Result<Vec<u8>, SyncDecodeError> {
        let s = self.data.get(self.pos..self.pos + len).ok_or(SyncDecodeError::Truncated)?;
        self.pos += len;
        Ok(s.to_vec())
    }
    fn finish(self) -> Result<(), SyncDecodeError> {
        if self.pos == self.data.len() {
            Ok(())
        } else {
            Err(SyncDecodeError::TrailingBytes)
        }
    }
}

fn write_clip(out: &mut Vec<u8>, c: &AnimClip) {
    out.extend_from_slice(&c.start.to_le_bytes());
    out.extend_from_slice(&c.count.to_le_bytes());
    out.extend_from_slice(&c.rate_q8.to_le_bytes());
    out.extend_from_slice(&[c.phase, c.loop_type, c.blend_ticks, c.styles.len() as u8]);
    for &(track, group, image) in &c.styles {
        out.extend_from_slice(&[track, group as u8, image]);
    }
}

fn read_clip(r: &mut Reader<'_>) -> Result<AnimClip, SyncDecodeError> {
    let mut clip = AnimClip {
        start: r.u16()?, count: r.u16()?, rate_q8: r.i16()?, phase: r.u8()?, loop_type: r.u8()?,
        blend_ticks: r.u8()?, styles: Vec::new(),
    };
    if clip.loop_type > 5 { return Err(SyncDecodeError::InvalidHeader); }
    for _ in 0..r.u8()? {
        clip.styles.push((r.u8()?, r.i8()?, r.u8()?));
    }
    Ok(clip)
}

fn write_plant_clips(out: &mut Vec<u8>, clips: &[AnimClip; 4]) {
    let mut mask = 0;
    for (i, clip) in clips.iter().enumerate() {
        if clip.count != 0 { mask |= 1 << i; }
    }
    out.push(mask);
    for clip in clips {
        if clip.count != 0 { write_clip(out, clip); }
    }
}

fn read_plant_clips(r: &mut Reader<'_>) -> Result<[AnimClip; 4], SyncDecodeError> {
    let mask = r.u8()?;
    if mask > 15 { return Err(SyncDecodeError::InvalidHeader); }
    let mut clips: [AnimClip; 4] = Default::default();
    for (i, clip) in clips.iter_mut().enumerate() {
        if mask & (1 << i) != 0 { *clip = read_clip(r)?; }
    }
    Ok(clips)
}

fn write_slot(out: &mut Vec<u8>, s: &SeedSlotDelta) {
    out.push(s.slot_idx);
    out.push(s.seed_type);
    out.push(s.imitater_type);
    out.push(s.charges);
    out.push(s.flags);
    out.extend_from_slice(&s.cd_remaining_cs.to_le_bytes());
    out.extend_from_slice(&s.cd_total_cs.to_le_bytes());
    out.extend_from_slice(&s.cost.to_le_bytes());
    out.extend_from_slice(&[s.slide, s.burst, s.stars]);
}

fn read_slot(r: &mut Reader<'_>) -> Result<SeedSlotDelta, SyncDecodeError> {
    Ok(SeedSlotDelta {
        slot_idx: r.u8()?,
        seed_type: r.u8()?,
        imitater_type: r.u8()?,
        charges: r.u8()?,
        flags: r.u8()?,
        cd_remaining_cs: r.u16()?,
        cd_total_cs: r.u16()?,
        cost: r.u16()?, slide: r.u8()?, burst: r.u8()?, stars: r.u8()?,
    })
}

fn write_loot_item(out: &mut Vec<u8>, item: &LootItem) {
    out.extend_from_slice(&item.coin_id.to_le_bytes());
    out.push(item.kind);
    out.push(item.motion_type);
    out.push(item.seed_type);
    out.extend_from_slice(&item.start_x_q4.to_le_bytes());
    out.extend_from_slice(&item.start_y_q4.to_le_bytes());
    out.extend_from_slice(&item.end_x_q4.to_le_bytes());
    out.extend_from_slice(&item.end_y_q4.to_le_bytes());
    out.extend_from_slice(&item.spawn_tick.to_le_bytes());
    out.extend_from_slice(&item.scale_q8.to_le_bytes());
    out.extend_from_slice(&[item.alpha, item.flags, item.imitater, item.width, item.height]);
}

fn read_loot_item(r: &mut Reader<'_>) -> Result<LootItem, SyncDecodeError> {
    Ok(LootItem {
        coin_id: r.u16()?,
        kind: r.u8()?,
        motion_type: r.u8()?,
        seed_type: r.u8()?,
        start_x_q4: r.i16()?,
        start_y_q4: r.i16()?,
        end_x_q4: r.i16()?,
        end_y_q4: r.i16()?,
        spawn_tick: r.u32()?,
        scale_q8: r.u16()?, alpha: r.u8()?, flags: r.u8()?,
        imitater: r.u8()?, width: r.u8()?, height: r.u8()?,
    })
}

pub fn encode_payload(payload: &SyncFramePayloadV2) -> Result<Vec<u8>, SyncDecodeError> {
    let mut out = Vec::with_capacity(256);

    if let Some(env) = &payload.env_hud {
        let mut sub_mask = 0u16;
        if env.core.is_some() { sub_mask |= ENV_SUB_CORE; }
        if env.score.is_some() { sub_mask |= ENV_SUB_SCORE; }
        if env.terrain.is_some() { sub_mask |= ENV_SUB_TERRAIN; }
        if env.slots.is_some() { sub_mask |= ENV_SUB_SLOTS; }
        if env.boss.is_some() { sub_mask |= ENV_SUB_BOSS; }
        out.extend_from_slice(&sub_mask.to_le_bytes());
        if let Some(c) = &env.core {
            out.extend_from_slice(&c.sun.to_le_bytes());
            out.extend_from_slice(&c.wave.to_le_bytes());
            out.extend_from_slice(&c.total_waves.to_le_bytes());
            out.push(c.game_mode);
            out.push(c.flags);
            out.extend_from_slice(&[c.progress, c.waves_per_flag, c.flag_raise]);
        }
        if let Some(sc) = &env.score {
            out.extend_from_slice(&sc.team_score.to_le_bytes());
            out.push(sc.rush_layers);
            out.extend_from_slice(&sc.rush_mult_bp.to_le_bytes());
            out.extend_from_slice(&sc.rush_remaining_ms.to_le_bytes());
            out.extend_from_slice(&sc.hoard_cur.to_le_bytes());
            out.extend_from_slice(&sc.hoard_cap.to_le_bytes());
        }
        if let Some(t) = &env.terrain {
            if t.ice_lanes.len() > 6 {
                return Err(SyncDecodeError::CountOutOfBounds);
            }
            let has_theme = (t.weather_kind & WEATHER_MAP_THEME) != 0 && t.map_theme != 0;
            let wire_weather = if has_theme {
                t.weather_kind | WEATHER_MAP_THEME
            } else {
                t.weather_kind & !WEATHER_MAP_THEME
            };
            out.push(t.bg_type);
            out.push(wire_weather);
            out.push(t.dark_alpha);
            out.push(t.ice_lanes.len() as u8);
            for lane in &t.ice_lanes {
                out.push(lane.row);
                out.extend_from_slice(&lane.min_x_q4.to_le_bytes());
            }
            if t.weather_kind & WEATHER_FOG != 0 {
                out.push(t.fog_left);
                out.extend_from_slice(&t.fog_offset_q4.to_le_bytes());
                for column in &t.fog_alpha {
                    out.extend_from_slice(column);
                }
            }
            if t.weather_kind & WEATHER_FULL_POOL != 0 {
                if t.driftwood.len() > 64 {
                    return Err(SyncDecodeError::CountOutOfBounds);
                }
                out.push(t.driftwood.len() as u8);
                for dw in &t.driftwood {
                    out.extend_from_slice(&dw.x_q4.to_le_bytes());
                    out.extend_from_slice(&dw.y_q4.to_le_bytes());
                    out.extend_from_slice(&dw.angle_q7.to_le_bytes());
                    out.push(dw.kind);
                    out.push(dw.value);
                }
            }
            if t.weather_kind & WEATHER_ACID_RAIN != 0 {
                out.push(t.acid_shade);
                out.extend_from_slice(&t.acid_ticks_left.to_le_bytes());
            }
            if t.weather_kind & WEATHER_WATERWAY != 0 {
                out.push(t.waterway_flags);
                for row_mask in &t.waterway_pool_mask {
                    out.extend_from_slice(&row_mask.to_le_bytes());
                }
                if t.waterway_flags & 1 != 0 {
                    out.extend_from_slice(&t.waterway_track_pos);
                    out.extend_from_slice(&t.waterway_track_owner);
                }
            }
            if t.weather_kind & WEATHER_SNOW_DETAILS != 0 {
                out.push(t.snow_frozen_pool);
                out.extend_from_slice(&t.snow_phase.to_le_bytes());
                out.push(t.snow_fade);
                out.push(t.snow_slide_ticks);
                out.extend_from_slice(&t.snow_slide_columns.to_le_bytes());
            }
            if has_theme {
                out.push(t.map_theme);
            }
        }
        if let Some(sl) = &env.slots {
            if sl.slots.len() > 12 {
                return Err(SyncDecodeError::CountOutOfBounds);
            }
            out.extend_from_slice(&sl.glove_cd_ms.to_le_bytes());
            out.extend_from_slice(&[sl.slot_count, sl.tools, sl.slots.len() as u8]);
            for s in &sl.slots {
                write_slot(&mut out, s);
            }
        }
        if let Some(b) = &env.boss {
            out.extend_from_slice(&b.boss_hp.to_le_bytes());
            out.extend_from_slice(&b.boss_max_hp.to_le_bytes());
            out.push(b.action_kind);
            out.push(b.action_row as u8);
            out.push(b.action_col as u8);
            out.push(b.warn_mask);
            out.extend_from_slice(&b.action_remaining_ms.to_le_bytes());
            out.extend_from_slice(&b.warn_progress_bp.to_le_bytes());
        }
    }

    if let Some(pl) = &payload.plants {
        if pl.spawns.len() > 512 || pl.patches.len() > 512 || pl.removes.len() > 512 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        out.extend_from_slice(&(pl.spawns.len() as u16).to_le_bytes());
        out.extend_from_slice(&(pl.patches.len() as u16).to_le_bytes());
        out.extend_from_slice(&(pl.removes.len() as u16).to_le_bytes());
        for s in &pl.spawns {
            out.extend_from_slice(&s.plant_id.to_le_bytes());
            out.push(s.row);
            out.push(s.col);
            out.push(s.layer);
            out.push(s.seed_type);
            out.push(s.imitater_type);
            out.push(s.star_and_flags);
            out.extend_from_slice(&s.hp.to_le_bytes());
            out.extend_from_slice(&s.max_hp.to_le_bytes());
            out.extend_from_slice(&s.armor.to_le_bytes());
            out.extend_from_slice(&s.max_armor.to_le_bytes());
            out.push(s.action_tag);
            out.push(s.visual_flags);
            write_plant_clips(&mut out, &s.clips);
        }
        for p in &pl.patches {
            out.extend_from_slice(&p.plant_id.to_le_bytes());
            out.push(p.dirty_bits);
            if (p.dirty_bits & PLANT_DIRTY_ACTION) != 0 {
                out.push(p.action_tag);
                write_plant_clips(&mut out, &p.clips);
            }
            if (p.dirty_bits & PLANT_DIRTY_HEALTH) != 0 {
                out.extend_from_slice(&p.hp.to_le_bytes());
                out.extend_from_slice(&p.armor.to_le_bytes());
            }
            if (p.dirty_bits & PLANT_DIRTY_ELEMENT) != 0 {
                out.push(p.elem_type);
                out.extend_from_slice(&p.elem_gauge_bp.to_le_bytes());
            }
            if (p.dirty_bits & PLANT_DIRTY_ROLLING) != 0 {
                out.extend_from_slice(&p.roll_x_q4.to_le_bytes());
                out.extend_from_slice(&p.roll_y_q4.to_le_bytes());
            }
            if (p.dirty_bits & PLANT_DIRTY_VISUAL) != 0 {
                out.push(p.visual_flags);
            }
        }
        for r in &pl.removes {
            out.extend_from_slice(&r.plant_id.to_le_bytes());
            out.push(r.remove_reason);
        }
    }

    if let Some(zb) = &payload.zombies {
        if zb.spawns.len() > 512 || zb.patches.len() > 512 || zb.removes.len() > 512 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        out.extend_from_slice(&(zb.spawns.len() as u16).to_le_bytes());
        out.extend_from_slice(&(zb.patches.len() as u16).to_le_bytes());
        out.extend_from_slice(&(zb.removes.len() as u16).to_le_bytes());
        for s in &zb.spawns {
            if s.track_bitmap.len() > 24 || s.track_groups.len() > 64 {
                return Err(SyncDecodeError::CountOutOfBounds);
            }
            out.extend_from_slice(&s.zombie_id.to_le_bytes());
            out.push(s.kind);
            out.push(s.row);
            out.extend_from_slice(&s.x_q4.to_le_bytes());
            out.extend_from_slice(&s.y_q4.to_le_bytes());
            out.extend_from_slice(&s.vx_q8.to_le_bytes());
            out.extend_from_slice(&s.altitude_q4.to_le_bytes());
            out.extend_from_slice(&s.state_flags.to_le_bytes());
            out.push(s.charm_owner_seat);
            out.push(s.helm_type);
            out.push(s.extra_helm_type);
            out.push(s.shield_type);
            out.extend_from_slice(&s.body_hp.to_le_bytes());
            out.extend_from_slice(&s.body_max_hp.to_le_bytes());
            out.extend_from_slice(&s.helm_hp.to_le_bytes());
            out.extend_from_slice(&s.helm_max_hp.to_le_bytes());
            out.extend_from_slice(&s.extra_helm_hp.to_le_bytes());
            out.extend_from_slice(&s.extra_helm_max_hp.to_le_bytes());
            out.extend_from_slice(&s.shield_hp.to_le_bytes());
            out.extend_from_slice(&s.shield_max_hp.to_le_bytes());
            write_clip(&mut out, &s.clip);
            out.push(s.dying);
            out.push(s.zombie_phase);
            out.push(s.visual_flags);
            out.push(s.track_bitmap.len() as u8);
            out.extend_from_slice(&s.track_bitmap);
            out.push(s.track_groups.len() as u8);
            for g in &s.track_groups {
                out.push(g.track_idx);
                out.push(g.render_group as u8);
            }
        }
        for p in &zb.patches {
            out.extend_from_slice(&p.zombie_id.to_le_bytes());
            out.push(p.dirty_bits);
            if (p.dirty_bits & ZOMBIE_DIRTY_ANIM) != 0 {
                write_clip(&mut out, &p.clip);
                out.push(p.dying);
            }
            if (p.dirty_bits & ZOMBIE_DIRTY_POS) != 0 {
                out.push(p.pos_mode);
                out.extend_from_slice(&p.x_q4.to_le_bytes());
                out.extend_from_slice(&p.y_q4.to_le_bytes());
                out.extend_from_slice(&p.vx_q8.to_le_bytes());
            }
            if (p.dirty_bits & ZOMBIE_DIRTY_HEALTH) != 0 {
                out.extend_from_slice(&p.body_hp.to_le_bytes());
                out.extend_from_slice(&p.helm_hp.to_le_bytes());
                out.extend_from_slice(&p.extra_helm_hp.to_le_bytes());
                out.extend_from_slice(&p.shield_hp.to_le_bytes());
            }
            if (p.dirty_bits & ZOMBIE_DIRTY_ELEMENTS) != 0 {
                out.push(p.slot0_type);
                out.extend_from_slice(&p.slot0_bp.to_le_bytes());
                out.push(p.slot1_type);
                out.extend_from_slice(&p.slot1_bp.to_le_bytes());
                out.push(p.death_mark_stacks);
                out.extend_from_slice(&p.state_flags.to_le_bytes());
            }
            if (p.dirty_bits & ZOMBIE_DIRTY_TRACKS) != 0 {
                if p.track_changes.len() > 64 {
                    return Err(SyncDecodeError::CountOutOfBounds);
                }
                out.push(p.track_changes.len() as u8);
                for g in &p.track_changes {
                    out.push(g.track_idx);
                    out.push(g.render_group as u8);
                }
            }
            if (p.dirty_bits & ZOMBIE_DIRTY_VISUAL) != 0 {
                out.push(p.zombie_phase);
                out.push(p.visual_flags);
            }
        }
        for r in &zb.removes {
            out.extend_from_slice(&r.zombie_id.to_le_bytes());
            out.push(r.death_mode);
        }
    }

    if let Some(pr) = &payload.proj_events {
        if pr.snapshots.len() > 1024
            || pr.spawns.len() > 1024
            || pr.modifies.len() > 512
            || pr.impacts.len() > 1024
        {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        out.extend_from_slice(&(pr.snapshots.len() as u16).to_le_bytes());
        out.extend_from_slice(&(pr.spawns.len() as u16).to_le_bytes());
        out.extend_from_slice(&(pr.modifies.len() as u16).to_le_bytes());
        out.extend_from_slice(&(pr.impacts.len() as u16).to_le_bytes());
        for s in &pr.snapshots {
            out.extend_from_slice(&s.proj_id.to_le_bytes());
            out.push(s.kind);
            out.push(s.row);
            out.push(s.motion_type);
            out.extend_from_slice(&s.visual_flags.to_le_bytes());
            out.extend_from_slice(&s.x_q4.to_le_bytes());
            out.extend_from_slice(&s.y_q4.to_le_bytes());
            out.extend_from_slice(&s.z_q4.to_le_bytes());
            out.extend_from_slice(&s.vx_q8.to_le_bytes());
            out.extend_from_slice(&s.vy_q8.to_le_bytes());
            out.extend_from_slice(&s.vz_q8.to_le_bytes());
            out.extend_from_slice(&s.spawn_tick.to_le_bytes());
            out.extend_from_slice(&s.target_id.to_le_bytes());
            out.extend_from_slice(&s.acc_z_q12.to_le_bytes());
            out.extend_from_slice(&s.shadow_y_q4.to_le_bytes());
        }
        for s in &pr.spawns {
            out.extend_from_slice(&s.proj_id.to_le_bytes());
            out.push(s.kind);
            out.push(s.row);
            out.push(s.motion_type);
            out.extend_from_slice(&s.visual_flags.to_le_bytes());
            out.extend_from_slice(&s.x_q4.to_le_bytes());
            out.extend_from_slice(&s.y_q4.to_le_bytes());
            out.extend_from_slice(&s.vx_q8.to_le_bytes());
            out.extend_from_slice(&s.vy_q8.to_le_bytes());
            out.extend_from_slice(&s.vz_q8.to_le_bytes());
            out.extend_from_slice(&s.spawn_tick.to_le_bytes());
            out.extend_from_slice(&s.target_id.to_le_bytes());
        }
        for m in &pr.modifies {
            out.extend_from_slice(&m.proj_id.to_le_bytes());
            out.push(m.modify_kind);
            out.push(m.new_kind);
            out.push(m.new_row);
            out.extend_from_slice(&m.visual_flags.to_le_bytes());
            out.extend_from_slice(&m.x_q4.to_le_bytes());
            out.extend_from_slice(&m.y_q4.to_le_bytes());
            out.extend_from_slice(&m.target_id.to_le_bytes());
            out.push(m.aux);
        }
        for i in &pr.impacts {
            out.extend_from_slice(&i.proj_id.to_le_bytes());
            out.extend_from_slice(&i.hit_x_q4.to_le_bytes());
            out.push(i.vfx_and_keep);
        }
    }

    if let Some(lt) = &payload.loot_events {
        if lt.snapshots.len() > 512 || lt.spawns.len() > 512 || lt.gones.len() > 512 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        out.extend_from_slice(&(lt.snapshots.len() as u16).to_le_bytes());
        out.extend_from_slice(&(lt.spawns.len() as u16).to_le_bytes());
        out.extend_from_slice(&(lt.gones.len() as u16).to_le_bytes());
        for s in &lt.snapshots {
            write_loot_item(&mut out, s);
        }
        for s in &lt.spawns {
            write_loot_item(&mut out, s);
        }
        for g in &lt.gones {
            out.extend_from_slice(&g.coin_id.to_le_bytes());
            out.push(g.reason);
        }
    }

    if let Some(gf) = &payload.grid_and_fx {
        if gf.grid_ops.len() > 256 || gf.fx_events.len() > 256 || gf.sounds.len() > 64 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        if let Some(mask) = gf.mower_mask {
            out.push(1);
            out.push(mask);
        } else {
            out.push(0);
        }
        out.extend_from_slice(&(gf.grid_ops.len() as u16).to_le_bytes());
        for op in &gf.grid_ops {
            out.push(op.op);
            out.extend_from_slice(&op.grid_id.to_le_bytes());
            out.push(op.kind);
            out.push(op.row);
            out.push(op.col);
            out.extend_from_slice(&op.hp.to_le_bytes());
            out.extend_from_slice(&op.aux.to_le_bytes());
        }
        out.extend_from_slice(&(gf.fx_events.len() as u16).to_le_bytes());
        for fx in &gf.fx_events {
            if fx.targets.len() > 16 {
                return Err(SyncDecodeError::CountOutOfBounds);
            }
            out.push(fx.fx_kind);
            out.extend_from_slice(&fx.source_id.to_le_bytes());
            out.extend_from_slice(&fx.x_q4.to_le_bytes());
            out.extend_from_slice(&fx.y_q4.to_le_bytes());
            out.extend_from_slice(&fx.param.to_le_bytes());
            out.push(fx.targets.len() as u8);
            for &t in &fx.targets {
                out.extend_from_slice(&t.to_le_bytes());
            }
        }
        out.push(gf.sounds.len() as u8);
        out.extend_from_slice(&gf.sounds);
    }

    if let Some(ce) = &payload.coop_ext {
        if ce.p2_slots.len() > 12 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        out.extend_from_slice(&ce.butter_cd_ms.to_le_bytes());
        for cur in [&ce.p1_cursor, &ce.p2_cursor] {
            out.push(cur.tool_kind);
            out.push(cur.seed_type);
            out.extend_from_slice(&cur.x_q4.to_le_bytes());
            out.extend_from_slice(&cur.y_q4.to_le_bytes());
        }
        let interactive = !ce.hotspots.is_empty() || ce.tracks.is_some();
        out.push(ce.p2_slots.len() as u8 | if interactive { 0x80 } else { 0 });
        for s in &ce.p2_slots {
            write_slot(&mut out, s);
        }
        if interactive {
            if ce.hotspots.len() > 1024 { return Err(SyncDecodeError::CountOutOfBounds); }
            out.extend_from_slice(&(ce.hotspots.len() as u16).to_le_bytes());
            for &(action, id, x, y, radius) in &ce.hotspots {
                out.push(action);
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
                out.extend_from_slice(&radius.to_le_bytes());
            }
            out.push(u8::from(ce.tracks.is_some()));
            if let Some(tracks) = ce.tracks {
                for (position, owner) in tracks { out.extend([position, owner]); }
            }
        }
    }

    if let Some(cs) = &payload.custom_sprites {
        if cs.entries.len() > 256 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        out.extend_from_slice(&(cs.entries.len() as u16).to_le_bytes());
        for e in &cs.entries {
            out.extend_from_slice(&e.sprite_id.to_le_bytes());
            out.extend_from_slice(&e.asset_hash.to_le_bytes());
            out.extend_from_slice(&e.x_q4.to_le_bytes());
            out.extend_from_slice(&e.y_q4.to_le_bytes());
            out.extend_from_slice(&e.scale_x_q8.to_le_bytes());
            out.extend_from_slice(&e.scale_y_q8.to_le_bytes());
            out.push(e.alpha);
            out.push(e.flags);
            out.extend_from_slice(&e.frame_idx.to_le_bytes());
        }
    }

    if out.len() > MAX_RAW_PAYLOAD_LEN {
        return Err(SyncDecodeError::PayloadTooLarge);
    }
    Ok(out)
}

pub fn decode_payload(section_mask: u16, raw: &[u8]) -> Result<SyncFramePayloadV2, SyncDecodeError> {
    if (section_mask & !ALL_SECTIONS_MASK) != 0 {
        return Err(SyncDecodeError::InvalidHeader);
    }
    if raw.len() > MAX_RAW_PAYLOAD_LEN {
        return Err(SyncDecodeError::PayloadTooLarge);
    }
    let mut r = Reader::new(raw);
    let mut out = SyncFramePayloadV2::default();

    if (section_mask & SEC_ENV_HUD) != 0 {
        let sub_mask = r.u16()?;
        if (sub_mask & !0x001F) != 0 {
            return Err(SyncDecodeError::InvalidHeader);
        }
        let mut env = EnvHudSection::default();
        if (sub_mask & ENV_SUB_CORE) != 0 {
            env.core = Some(EnvCoreData {
                sun: r.i32()?,
                wave: r.u16()?,
                total_waves: r.u16()?,
                game_mode: r.u8()?,
                flags: r.u8()?,
                progress: r.u8()?, waves_per_flag: r.u8()?, flag_raise: r.u8()?,
            });
        }
        if (sub_mask & ENV_SUB_SCORE) != 0 {
            env.score = Some(EnvScoreData {
                team_score: r.i64()?,
                rush_layers: r.u8()?,
                rush_mult_bp: r.u16()?,
                rush_remaining_ms: r.u32()?,
                hoard_cur: r.u16()?,
                hoard_cap: r.u16()?,
            });
        }
        if (sub_mask & ENV_SUB_TERRAIN) != 0 {
            let bg_type = r.u8()?;
            let weather_kind = r.u8()?;
            let dark_alpha = r.u8()?;
            let count = usize::from(r.u8()?);
            if count > 6 {
                return Err(SyncDecodeError::CountOutOfBounds);
            }
            let mut ice_lanes = Vec::with_capacity(count);
            for _ in 0..count {
                ice_lanes.push(IceLaneEntry { row: r.u8()?, min_x_q4: r.i16()? });
            }
            let mut terrain = EnvTerrainData { bg_type, weather_kind, dark_alpha, ice_lanes, ..Default::default() };
            if weather_kind & WEATHER_FOG != 0 {
                terrain.fog_left = r.u8()?;
                terrain.fog_offset_q4 = r.i16()?;
                for column in &mut terrain.fog_alpha {
                    for alpha in column {
                        *alpha = r.u8()?;
                    }
                }
            }
            if weather_kind & WEATHER_FULL_POOL != 0 {
                let dw_count = usize::from(r.u8()?);
                if dw_count > 64 {
                    return Err(SyncDecodeError::CountOutOfBounds);
                }
                terrain.driftwood.reserve(dw_count);
                for _ in 0..dw_count {
                    terrain.driftwood.push(DriftwoodEntry {
                        x_q4: r.i16()?,
                        y_q4: r.i16()?,
                        angle_q7: r.i16()?,
                        kind: r.u8()?,
                        value: r.u8()?,
                    });
                }
            }
            if weather_kind & WEATHER_ACID_RAIN != 0 {
                terrain.acid_shade = r.u8()?;
                terrain.acid_ticks_left = r.u16()?;
            }
            if weather_kind & WEATHER_WATERWAY != 0 {
                terrain.waterway_flags = r.u8()?;
                for row_mask in &mut terrain.waterway_pool_mask {
                    *row_mask = r.u16()?;
                }
                if terrain.waterway_flags & 1 != 0 {
                    terrain.waterway_track_pos = [r.u8()?, r.u8()?];
                    terrain.waterway_track_owner = [r.u8()?, r.u8()?];
                }
            }
            if weather_kind & WEATHER_SNOW_DETAILS != 0 {
                terrain.snow_frozen_pool = r.u8()?;
                terrain.snow_phase = r.u16()?;
                terrain.snow_fade = r.u8()?;
                terrain.snow_slide_ticks = r.u8()?;
                terrain.snow_slide_columns = r.u16()?;
            }
            if weather_kind & WEATHER_MAP_THEME != 0 {
                let raw_theme = r.u8()?;
                terrain.map_theme = if raw_theme <= 2 { raw_theme } else { 0 };
                if terrain.map_theme == 0 {
                    terrain.weather_kind &= !WEATHER_MAP_THEME;
                }
            }
            env.terrain = Some(terrain);
        }
        if (sub_mask & ENV_SUB_SLOTS) != 0 {
            let glove_cd_ms = r.u16()?;
            let slot_count = r.u8()?;
            let tools = r.u8()?;
            let count = usize::from(r.u8()?);
            if slot_count > 12 || count > usize::from(slot_count) {
                return Err(SyncDecodeError::CountOutOfBounds);
            }
            let mut slots = Vec::with_capacity(count);
            for _ in 0..count {
                let slot = read_slot(&mut r)?;
                if slot.slot_idx >= slot_count { return Err(SyncDecodeError::InvalidHeader); }
                slots.push(slot);
            }
            env.slots = Some(EnvSlotsData { glove_cd_ms, slot_count, tools, slots });
        }
        if (sub_mask & ENV_SUB_BOSS) != 0 {
            env.boss = Some(EnvBossData {
                boss_hp: r.u32()?,
                boss_max_hp: r.u32()?,
                action_kind: r.u8()?,
                action_row: r.i8()?,
                action_col: r.i8()?,
                warn_mask: r.u8()?,
                action_remaining_ms: r.u32()?,
                warn_progress_bp: r.u16()?,
            });
        }
        out.env_hud = Some(env);
    }

    if (section_mask & SEC_PLANTS) != 0 {
        let spawn_n = usize::from(r.u16()?);
        let patch_n = usize::from(r.u16()?);
        let remove_n = usize::from(r.u16()?);
        if spawn_n > 512 || patch_n > 512 || remove_n > 512 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        let mut pl = PlantsSection {
            spawns: Vec::with_capacity(spawn_n),
            patches: Vec::with_capacity(patch_n),
            removes: Vec::with_capacity(remove_n),
        };
        for _ in 0..spawn_n {
            pl.spawns.push(PlantSpawn {
                plant_id: r.u16()?,
                row: r.u8()?,
                col: r.u8()?,
                layer: r.u8()?,
                seed_type: r.u8()?,
                imitater_type: r.u8()?,
                star_and_flags: r.u8()?,
                hp: r.i32()?,
                max_hp: r.i32()?,
                armor: r.u16()?,
                max_armor: r.u16()?,
                action_tag: r.u8()?,
                visual_flags: r.u8()?,
                clips: read_plant_clips(&mut r)?,
            });
        }
        for _ in 0..patch_n {
            let plant_id = r.u16()?;
            let dirty_bits = r.u8()?;
            let mut p = PlantPatch { plant_id, dirty_bits, ..Default::default() };
            if (dirty_bits & PLANT_DIRTY_ACTION) != 0 {
                p.action_tag = r.u8()?;
                p.clips = read_plant_clips(&mut r)?;
            }
            if (dirty_bits & PLANT_DIRTY_HEALTH) != 0 {
                p.hp = r.i32()?;
                p.armor = r.u16()?;
            }
            if (dirty_bits & PLANT_DIRTY_ELEMENT) != 0 {
                p.elem_type = r.u8()?;
                p.elem_gauge_bp = r.u16()?;
            }
            if (dirty_bits & PLANT_DIRTY_ROLLING) != 0 {
                p.roll_x_q4 = r.i16()?;
                p.roll_y_q4 = r.i16()?;
            }
            if (dirty_bits & PLANT_DIRTY_VISUAL) != 0 {
                p.visual_flags = r.u8()?;
            }
            pl.patches.push(p);
        }
        for _ in 0..remove_n {
            pl.removes.push(PlantRemove { plant_id: r.u16()?, remove_reason: r.u8()? });
        }
        out.plants = Some(pl);
    }

    if (section_mask & SEC_ZOMBIES) != 0 {
        let spawn_n = usize::from(r.u16()?);
        let patch_n = usize::from(r.u16()?);
        let remove_n = usize::from(r.u16()?);
        if spawn_n > 512 || patch_n > 512 || remove_n > 512 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        let mut zb = ZombiesSection {
            spawns: Vec::with_capacity(spawn_n),
            patches: Vec::with_capacity(patch_n),
            removes: Vec::with_capacity(remove_n),
        };
        for _ in 0..spawn_n {
            let zombie_id = r.u16()?;
            let kind = r.u8()?;
            let row = r.u8()?;
            let x_q4 = r.i16()?;
            let y_q4 = r.i16()?;
            let vx_q8 = r.i16()?;
            let altitude_q4 = r.i16()?;
            let state_flags = r.u16()?;
            let charm_owner_seat = r.u8()?;
            let helm_type = r.u8()?;
            let extra_helm_type = r.u8()?;
            let shield_type = r.u8()?;
            let body_hp = r.i32()?;
            let body_max_hp = r.i32()?;
            let helm_hp = r.u16()?;
            let helm_max_hp = r.u16()?;
            let extra_helm_hp = r.u16()?;
            let extra_helm_max_hp = r.u16()?;
            let shield_hp = r.u16()?;
            let shield_max_hp = r.u16()?;
            let clip = read_clip(&mut r)?;
            let dying = r.u8()?;
            if (dying & !ZOMBIE_DYING_FLAGS_MASK) != 0 {
                return Err(SyncDecodeError::InvalidHeader);
            }
            let zombie_phase = r.u8()?;
            let visual_flags = r.u8()?;
            let bmp_len = usize::from(r.u8()?);
            if bmp_len > 24 {
                return Err(SyncDecodeError::CountOutOfBounds);
            }
            let track_bitmap = r.bytes(bmp_len)?;
            let grp_len = usize::from(r.u8()?);
            if grp_len > 64 {
                return Err(SyncDecodeError::CountOutOfBounds);
            }
            let mut track_groups = Vec::with_capacity(grp_len);
            for _ in 0..grp_len {
                track_groups.push(TrackGroupChange { track_idx: r.u8()?, render_group: r.i8()? });
            }
            zb.spawns.push(ZombieSpawn {
                zombie_id, kind, row, x_q4, y_q4, vx_q8, altitude_q4, state_flags, charm_owner_seat,
                helm_type, extra_helm_type, shield_type, body_hp, body_max_hp, helm_hp, helm_max_hp,
                extra_helm_hp, extra_helm_max_hp, shield_hp, shield_max_hp, clip, dying,
                zombie_phase, visual_flags, track_bitmap, track_groups,
            });
        }
        for _ in 0..patch_n {
            let zombie_id = r.u16()?;
            let dirty_bits = r.u8()?;
            let mut p = ZombiePatch { zombie_id, dirty_bits, ..Default::default() };
            if (dirty_bits & ZOMBIE_DIRTY_ANIM) != 0 {
                p.clip = read_clip(&mut r)?;
                p.dying = r.u8()?;
                if (p.dying & !ZOMBIE_DYING_FLAGS_MASK) != 0 {
                    return Err(SyncDecodeError::InvalidHeader);
                }
            }
            if (dirty_bits & ZOMBIE_DIRTY_POS) != 0 {
                p.pos_mode = r.u8()?;
                if p.pos_mode > 2 {
                    return Err(SyncDecodeError::InvalidHeader);
                }
                p.x_q4 = r.i16()?;
                p.y_q4 = r.i16()?;
                p.vx_q8 = r.i16()?;
            }
            if (dirty_bits & ZOMBIE_DIRTY_HEALTH) != 0 {
                p.body_hp = r.i32()?;
                p.helm_hp = r.u16()?;
                p.extra_helm_hp = r.u16()?;
                p.shield_hp = r.u16()?;
            }
            if (dirty_bits & ZOMBIE_DIRTY_ELEMENTS) != 0 {
                p.slot0_type = r.u8()?;
                p.slot0_bp = r.u16()?;
                p.slot1_type = r.u8()?;
                p.slot1_bp = r.u16()?;
                p.death_mark_stacks = r.u8()?;
                p.state_flags = r.u16()?;
            }
            if (dirty_bits & ZOMBIE_DIRTY_TRACKS) != 0 {
                let n = usize::from(r.u8()?);
                if n > 64 {
                    return Err(SyncDecodeError::CountOutOfBounds);
                }
                for _ in 0..n {
                    p.track_changes.push(TrackGroupChange { track_idx: r.u8()?, render_group: r.i8()? });
                }
            }
            if (dirty_bits & ZOMBIE_DIRTY_VISUAL) != 0 {
                p.zombie_phase = r.u8()?;
                p.visual_flags = r.u8()?;
            }
            zb.patches.push(p);
        }
        for _ in 0..remove_n {
            zb.removes.push(ZombieRemove { zombie_id: r.u16()?, death_mode: r.u8()? });
        }
        out.zombies = Some(zb);
    }

    if (section_mask & SEC_PROJ_EVENTS) != 0 {
        let snap_n = usize::from(r.u16()?);
        let spawn_n = usize::from(r.u16()?);
        let mod_n = usize::from(r.u16()?);
        let imp_n = usize::from(r.u16()?);
        if snap_n > 1024 || spawn_n > 1024 || mod_n > 512 || imp_n > 1024 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        let mut pr = ProjEventsSection {
            snapshots: Vec::with_capacity(snap_n),
            spawns: Vec::with_capacity(spawn_n),
            modifies: Vec::with_capacity(mod_n),
            impacts: Vec::with_capacity(imp_n),
        };
        for _ in 0..snap_n {
            pr.snapshots.push(ActiveProjSnapshot {
                proj_id: r.u16()?, kind: r.u8()?, row: r.u8()?, motion_type: r.u8()?,
                visual_flags: r.u16()?, x_q4: r.i16()?, y_q4: r.i16()?, z_q4: r.i16()?,
                vx_q8: r.i16()?, vy_q8: r.i16()?, vz_q8: r.i16()?, spawn_tick: r.u32()?, target_id: r.u16()?,
                acc_z_q12: r.i16()?, shadow_y_q4: r.i16()?,
            });
        }
        for _ in 0..spawn_n {
            pr.spawns.push(ProjSpawn {
                proj_id: r.u16()?, kind: r.u8()?, row: r.u8()?, motion_type: r.u8()?,
                visual_flags: r.u16()?, x_q4: r.i16()?, y_q4: r.i16()?,
                vx_q8: r.i16()?, vy_q8: r.i16()?, vz_q8: r.i16()?, spawn_tick: r.u32()?, target_id: r.u16()?,
            });
        }
        for _ in 0..mod_n {
            pr.modifies.push(ProjModify {
                proj_id: r.u16()?, modify_kind: r.u8()?, new_kind: r.u8()?, new_row: r.u8()?,
                visual_flags: r.u16()?, x_q4: r.i16()?, y_q4: r.i16()?, target_id: r.u16()?, aux: r.u8()?,
            });
        }
        for _ in 0..imp_n {
            pr.impacts.push(ProjImpact {
                proj_id: r.u16()?, hit_x_q4: r.i16()?, vfx_and_keep: r.u8()?,
            });
        }
        out.proj_events = Some(pr);
    }

    if (section_mask & SEC_LOOT_EVENTS) != 0 {
        let snap_n = usize::from(r.u16()?);
        let spawn_n = usize::from(r.u16()?);
        let gone_n = usize::from(r.u16()?);
        if snap_n > 512 || spawn_n > 512 || gone_n > 512 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        let mut lt = LootEventsSection {
            snapshots: Vec::with_capacity(snap_n),
            spawns: Vec::with_capacity(spawn_n),
            gones: Vec::with_capacity(gone_n),
        };
        for _ in 0..snap_n {
            lt.snapshots.push(read_loot_item(&mut r)?);
        }
        for _ in 0..spawn_n {
            lt.spawns.push(read_loot_item(&mut r)?);
        }
        for _ in 0..gone_n {
            lt.gones.push(LootGone { coin_id: r.u16()?, reason: r.u8()? });
        }
        out.loot_events = Some(lt);
    }

    if (section_mask & SEC_GRID_AND_FX) != 0 {
        let has_mower = r.u8()?;
        let mower_mask = match has_mower {
            0 => None,
            1 => Some(r.u8()?),
            _ => return Err(SyncDecodeError::InvalidHeader),
        };
        let op_n = usize::from(r.u16()?);
        if op_n > 256 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        let mut grid_ops = Vec::with_capacity(op_n);
        for _ in 0..op_n {
            grid_ops.push(GridOp {
                op: r.u8()?, grid_id: r.u16()?, kind: r.u8()?, row: r.u8()?, col: r.u8()?,
                hp: r.u16()?, aux: r.u16()?,
            });
        }
        let fx_n = usize::from(r.u16()?);
        if fx_n > 256 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        let mut fx_events = Vec::with_capacity(fx_n);
        for _ in 0..fx_n {
            let fx_kind = r.u8()?;
            let source_id = r.u16()?;
            let x_q4 = r.i16()?;
            let y_q4 = r.i16()?;
            let param = r.u16()?;
            let tn = usize::from(r.u8()?);
            if tn > 16 {
                return Err(SyncDecodeError::CountOutOfBounds);
            }
            let mut targets = Vec::with_capacity(tn);
            for _ in 0..tn {
                targets.push(r.u16()?);
            }
            fx_events.push(FxEvent { fx_kind, source_id, x_q4, y_q4, param, targets });
        }
        let snd_n = usize::from(r.u8()?);
        if snd_n > 64 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        let sounds = r.bytes(snd_n)?;
        out.grid_and_fx = Some(GridAndFxSection { mower_mask, grid_ops, fx_events, sounds });
    }

    if (section_mask & SEC_COOP_EXT) != 0 {
        let butter_cd_ms = r.u16()?;
        let read_cur = |r: &mut Reader<'_>| -> Result<CoopCursorState, SyncDecodeError> {
            Ok(CoopCursorState {
                tool_kind: r.u8()?,
                seed_type: r.u8()?,
                x_q4: r.i16()?,
                y_q4: r.i16()?,
            })
        };
        let p1_cursor = read_cur(&mut r)?;
        let p2_cursor = read_cur(&mut r)?;
        let flags = r.u8()?;
        let n = usize::from(flags & 0x7f);
        if n > 12 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        let mut p2_slots = Vec::with_capacity(n);
        for _ in 0..n {
            p2_slots.push(read_slot(&mut r)?);
        }
        let mut hotspots = Vec::new();
        let mut tracks = None;
        if flags & 0x80 != 0 {
            let count = r.u16()?;
            if count > 1024 { return Err(SyncDecodeError::CountOutOfBounds); }
            for _ in 0..count {
                hotspots.push((r.u8()?, r.i64()? as u64, r.i16()?, r.i16()?, r.u16()?));
            }
            match r.u8()? {
                0 => {}
                1 => {
                    let pair = [(r.u8()?, r.u8()?), (r.u8()?, r.u8()?)];
                    if pair.iter().any(|&(p, o)| p > 240 || o > 2) { return Err(SyncDecodeError::InvalidHeader); }
                    tracks = Some(pair);
                }
                _ => return Err(SyncDecodeError::InvalidHeader),
            }
        }
        out.coop_ext = Some(CoopExtSection { butter_cd_ms, p1_cursor, p2_cursor, p2_slots, hotspots, tracks });
    }

    if (section_mask & SEC_CUSTOM_SPRITES) != 0 {
        let n = usize::from(r.u16()?);
        if n > 256 {
            return Err(SyncDecodeError::CountOutOfBounds);
        }
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            entries.push(CustomSpriteEntry {
                sprite_id: r.u16()?, asset_hash: r.u32()?, x_q4: r.i16()?, y_q4: r.i16()?,
                scale_x_q8: r.i16()?, scale_y_q8: r.i16()?, alpha: r.u8()?, flags: r.u8()?,
                frame_idx: r.u16()?,
            });
        }
        out.custom_sprites = Some(CustomSpritesSection { entries });
    }

    r.finish()?;
    Ok(out)
}

/// Encode a full single frame (uncompressed Raw wire format).
pub fn encode_single_frame_raw(
    iframe: bool,
    fx_tier: u8,
    seat_index: u8,
    epoch_id: u16,
    frame_seq: u32,
    base_seq: u32,
    board_tick: u32,
    payload: &SyncFramePayloadV2,
) -> Result<Vec<u8>, SyncDecodeError> {
    let raw = encode_payload(payload)?;
    let hdr = RelaySyncHeaderV2::new_single(
        iframe,
        false,
        CODEC_RAW,
        fx_tier,
        seat_index,
        raw.len() as u16,
        epoch_id,
        payload.section_mask(),
        frame_seq,
        base_seq,
        board_tick,
    );
    let mut wire = Vec::with_capacity(HEADER_SIZE + raw.len());
    hdr.write_bytes(&mut wire);
    wire.extend_from_slice(&raw);
    if wire.len() > MAX_WIRE_FRAME_BYTES {
        return Err(SyncDecodeError::PayloadTooLarge);
    }
    Ok(wire)
}

/// Decode a single frame (supports Raw, and Zlib when `flate2` feature is active).
pub fn decode_single_frame(wire: &[u8]) -> Result<(RelaySyncHeaderV2, SyncFramePayloadV2), SyncDecodeError> {
    let hdr = RelaySyncHeaderV2::parse(wire)?;
    if hdr.is_bundle() {
        return Err(SyncDecodeError::InvalidHeader);
    }
    let body = &wire[HEADER_SIZE..];
    let raw_cow: std::borrow::Cow<'_, [u8]> = if !hdr.is_compressed() {
        if body.len() != usize::from(hdr.raw_payload_len) {
            return Err(if body.len() < usize::from(hdr.raw_payload_len) {
                SyncDecodeError::Truncated
            } else {
                SyncDecodeError::TrailingBytes
            });
        }
        std::borrow::Cow::Borrowed(body)
    } else if hdr.codec() == CODEC_ZLIB {
        #[cfg(any(feature = "online-server", feature = "online-client"))]
        {
            use std::io::Read;
            let expected = usize::from(hdr.raw_payload_len);
            let mut dec = flate2::read::ZlibDecoder::new(body);
            let mut out = Vec::with_capacity(expected);
            let limit = (expected + 1) as u64;
            dec.by_ref()
                .take(limit)
                .read_to_end(&mut out)
                .map_err(|_| SyncDecodeError::DecompressFailed)?;
            if out.len() != expected {
                return Err(SyncDecodeError::DecompressFailed);
            }
            std::borrow::Cow::Owned(out)
        }
        #[cfg(not(any(feature = "online-server", feature = "online-client")))]
        {
            return Err(SyncDecodeError::UnsupportedCodec(CODEC_ZLIB));
        }
    } else {
        return Err(SyncDecodeError::UnsupportedCodec(hdr.codec()));
    };
    let payload = decode_payload(hdr.section_mask, &raw_cow)?;
    Ok((hdr, payload))
}

#[cfg(test)]
pub(crate) fn golden_iframe_payload() -> SyncFramePayloadV2 {
    let walk = AnimClip { start: 5, count: 22, rate_q8: 3840, phase: 128, loop_type: 0, blend_ticks: 3, styles: vec![(2, -1, 9)] };
    let shoot = AnimClip { start: 27, count: 10, rate_q8: 7680, phase: 64, loop_type: 3, ..Default::default() };
    SyncFramePayloadV2 {
        env_hud: Some(EnvHudSection {
            core: Some(EnvCoreData {
                sun: 1250,
                wave: 7,
                total_waves: 20,
                game_mode: 1,
                flags: 0x05,
                progress: 56, waves_per_flag: 10, flag_raise: 70,
            }),
            score: Some(EnvScoreData {
                team_score: 987_654,
                rush_layers: 2,
                rush_mult_bp: 185,
                rush_remaining_ms: 14_200,
                hoard_cur: 300,
                hoard_cap: 500,
            }),
            terrain: Some(EnvTerrainData {
                bg_type: 1,
                weather_kind: WEATHER_LIGHTNING,
                dark_alpha: 1,
                ice_lanes: vec![IceLaneEntry { row: 2, min_x_q4: 4800 }],
                ..Default::default()
            }),
            slots: Some(EnvSlotsData {
                glove_cd_ms: 4500, slot_count: 12, tools: HUD_SHOVEL | HUD_GLOVE,
                slots: vec![SeedSlotDelta {
                    slot_idx: 10,
                    seed_type: 79,
                    imitater_type: 49,
                    charges: 2,
                    flags: 0x03,
                    cd_remaining_cs: 250,
                    cd_total_cs: 750, cost: 100, slide: 2, burst: 3, stars: 1,
                }],
            }),
            boss: Some(EnvBossData {
                boss_hp: 45_000,
                boss_max_hp: 60_000,
                action_kind: 1,
                action_row: 2,
                action_col: 2,
                warn_mask: 0x0A,
                action_remaining_ms: 3850,
                warn_progress_bp: 6200,
            }),
        }),
        plants: Some(PlantsSection {
            spawns: vec![PlantSpawn {
                plant_id: 101,
                row: 2,
                col: 4,
                layer: 1,
                seed_type: 79,
                imitater_type: 49,
                star_and_flags: 0x1B,
                hp: 300,
                max_hp: 300,
                armor: 4000,
                max_armor: 4000,
                action_tag: 2,
                visual_flags: PLANT_VISUAL_CAFFEINE,
                clips: [walk.clone(), walk.clone(), Default::default(), Default::default()],
            }],
            patches: vec![PlantPatch {
                plant_id: 101,
                dirty_bits: PLANT_DIRTY_ACTION | PLANT_DIRTY_HEALTH | PLANT_DIRTY_ELEMENT | PLANT_DIRTY_ROLLING | PLANT_DIRTY_VISUAL,
                action_tag: 3,
                clips: [walk.clone(), shoot.clone(), Default::default(), Default::default()],
                hp: 280,
                armor: 3900,
                elem_type: 2,
                elem_gauge_bp: 4500,
                roll_x_q4: 3200,
                roll_y_q4: 1600,
                visual_flags: PLANT_VISUAL_EATEN_FLASH | PLANT_VISUAL_BURNING,
            }],
            removes: vec![PlantRemove { plant_id: 99, remove_reason: 5 }],
        }),
        zombies: Some(ZombiesSection {
            spawns: vec![ZombieSpawn {
                zombie_id: 501,
                kind: 33,
                row: 2,
                x_q4: 12_800,
                y_q4: 4_000,
                vx_q8: -120,
                altitude_q4: 0,
                state_flags: ZOMBIE_CHARMED | ZOMBIE_FROZEN,
                charm_owner_seat: 1,
                helm_type: 2,
                extra_helm_type: 1,
                shield_type: 1,
                body_hp: 270,
                body_max_hp: 270,
                helm_hp: 1300,
                helm_max_hp: 1300,
                extra_helm_hp: 420,
                extra_helm_max_hp: 420,
                shield_hp: 1300,
                shield_max_hp: 1300,
                clip: walk, dying: ZOMBIE_NO_SHADOW_FLAG,
                zombie_phase: 0,
                visual_flags: ZOMBIE_VISUAL_SPIKE_SLOW,
                track_bitmap: vec![0xFF, 0x05],
                track_groups: vec![TrackGroupChange { track_idx: 12, render_group: -1 }],
            }],
            patches: vec![ZombiePatch {
                zombie_id: 501,
                clip: shoot, dying: ZOMBIE_DYING_FLAG | ZOMBIE_ELECTRIC_CHAR_FLAG,
                zombie_phase: 3,
                visual_flags: ZOMBIE_VISUAL_BURNED_BLACK | ZOMBIE_VISUAL_PLANT_STUNNED,
                dirty_bits: ZOMBIE_DIRTY_ANIM | ZOMBIE_DIRTY_POS | ZOMBIE_DIRTY_HEALTH | ZOMBIE_DIRTY_ELEMENTS | ZOMBIE_DIRTY_TRACKS | ZOMBIE_DIRTY_VISUAL,
                pos_mode: 1,
                x_q4: 12_640,
                y_q4: 4_000,
                vx_q8: -115,
                body_hp: 220,
                helm_hp: 1100,
                extra_helm_hp: 420,
                shield_hp: 900,
                slot0_type: 1,
                slot0_bp: 7500,
                slot1_type: 4,
                slot1_bp: 5000,
                death_mark_stacks: 3,
                state_flags: ZOMBIE_CHARMED | ZOMBIE_FROZEN | ZOMBIE_IN_POOL,
                track_changes: vec![TrackGroupChange { track_idx: 48, render_group: -1 }],
            }],
            removes: vec![ZombieRemove { zombie_id: 499, death_mode: 2 }],
        }),
        proj_events: Some(ProjEventsSection {
            snapshots: vec![ActiveProjSnapshot {
                proj_id: 900,
                kind: 6,
                row: 2,
                motion_type: 1,
                visual_flags: 0x0015,
                x_q4: 6400,
                y_q4: 3800,
                z_q4: 400,
                vx_q8: 1024,
                vy_q8: 0,
                vz_q8: -64,
                spawn_tick: 1234,
                target_id: 501, acc_z_q12: 471, shadow_y_q4: 4880,
            }],
            spawns: vec![ProjSpawn {
                proj_id: 901,
                kind: 0,
                row: 2,
                motion_type: 0,
                visual_flags: 0x0003,
                x_q4: 4000,
                y_q4: 3800,
                vx_q8: 1536,
                vy_q8: 0,
                vz_q8: 0,
                spawn_tick: 1250,
                target_id: 0,
            }],
            modifies: vec![ProjModify {
                proj_id: 901,
                modify_kind: 1,
                new_kind: 2,
                new_row: 2,
                visual_flags: 0x0007,
                x_q4: 5600,
                y_q4: 3800,
                target_id: 0,
                aux: 1,
            }],
            impacts: vec![ProjImpact { proj_id: 901, hit_x_q4: 9600, vfx_and_keep: 0x83 }],
        }),
        loot_events: Some(LootEventsSection {
            snapshots: vec![LootItem {
                coin_id: 301,
                kind: 4,
                motion_type: 2,
                seed_type: 255,
                start_x_q4: 3200,
                start_y_q4: 800,
                end_x_q4: 3200,
                end_y_q4: 4800,
                spawn_tick: 1200,
                scale_q8: 256, alpha: 178, flags: LOOT_COLLECTING, imitater: 255, width: 60, height: 60,
            }],
            spawns: vec![LootItem {
                coin_id: 302,
                kind: 16,
                motion_type: 1,
                seed_type: 79,
                start_x_q4: 8000,
                start_y_q4: 3600,
                end_x_q4: 8200,
                end_y_q4: 4200,
                spawn_tick: 1250,
                scale_q8: 256, alpha: 178, flags: LOOT_COLLECTING, imitater: 255, width: 60, height: 60,
            }],
            gones: vec![LootGone { coin_id: 300, reason: 1 }],
        }),
        grid_and_fx: Some(GridAndFxSection {
            mower_mask: Some(0x1F),
            grid_ops: vec![GridOp {
                op: 0,
                grid_id: 70,
                kind: 3,
                row: 1,
                col: 6,
                hp: 300,
                aux: 1,
            }],
            fx_events: vec![FxEvent {
                fx_kind: 1,
                source_id: 101,
                x_q4: 4800,
                y_q4: 3800,
                param: 3,
                targets: vec![501, 502, 503],
            }],
            sounds: vec![12, 34],
        }),
        coop_ext: Some(CoopExtSection {
            hotspots: vec![],
            tracks: None,
            butter_cd_ms: 8500,
            p1_cursor: CoopCursorState { tool_kind: 1, seed_type: 79, x_q4: 4400, y_q4: 3600 },
            p2_cursor: CoopCursorState { tool_kind: 3, seed_type: 255, x_q4: 7200, y_q4: 2400 },
            p2_slots: vec![SeedSlotDelta {
                slot_idx: 0,
                seed_type: 0,
                imitater_type: 49,
                charges: 1,
                flags: 0x01,
                cd_remaining_cs: 0,
                cd_total_cs: 750, cost: 100, slide: 2, burst: 3, stars: 1,
            }],
        }),
        custom_sprites: Some(CustomSpritesSection {
            entries: vec![CustomSpriteEntry {
                sprite_id: 1,
                asset_hash: 0xDEADBEEF,
                x_q4: 6400,
                y_q4: 4800,
                scale_x_q8: 256,
                scale_y_q8: 256,
                alpha: 240,
                flags: 0x02,
                frame_idx: 4,
            }],
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            use std::fmt::Write;
            let _ = write!(s, "{b:02x}");
        }
        s
    }

    #[test]
    fn weather_and_motion_wire_contract() {
        let mut payload = golden_iframe_payload();
        let terrain = payload.env_hud.as_mut().unwrap().terrain.as_mut().unwrap();
        terrain.weather_kind = WEATHER_FOG | WEATHER_SNOW | WEATHER_LIGHTNING;
        terrain.dark_alpha = 255;
        terrain.fog_left = 4;
        terrain.fog_offset_q4 = 123;
        terrain.fog_alpha[8][6] = 231;
        payload.zombies.as_mut().unwrap().spawns[0].state_flags =
            ZOMBIE_SHOCKED | ZOMBIE_KNOCKBACK | ZOMBIE_SPECIAL_MOTION;
        payload.proj_events.as_mut().unwrap().snapshots[0].visual_flags = PROJ_ALLOW_HOLD;
        let raw = encode_payload(&payload).unwrap();
        assert_eq!(decode_payload(payload.section_mask(), &raw).unwrap(), payload);
        assert!(raw.windows(10).any(|s| s == [1, 7, 255, 1, 2, 192, 18, 4, 123, 0]));
    }

    #[test]
    fn golden_vector_all_sections_bundle_and_controls_roundtrip() {
        let payload = golden_iframe_payload();
        let iframe = encode_single_frame_raw(true, 1, 2, 7, 100, 0, 12_500, &payload).unwrap();
        let (hdr, decoded) = decode_single_frame(&iframe).unwrap();
        assert_eq!(hdr.magic, MAGIC_FRAME);
        assert_eq!(hdr.version(), 2);
        assert!(hdr.is_iframe());
        assert!(!hdr.is_compressed());
        assert!(hdr.has_coop_ext());
        assert!(!hdr.is_bundle());
        assert_eq!(hdr.codec(), CODEC_RAW);
        assert_eq!(hdr.fx_tier(), 1);
        assert_eq!(hdr.seat_index(), 2);
        assert_eq!(hdr.epoch_id, 7);
        assert_eq!(hdr.section_mask, ALL_SECTIONS_MASK);
        assert_eq!(hdr.frame_seq, 100);
        assert_eq!(hdr.base_seq, 0);
        assert_eq!(hdr.board_tick, 12_500);
        assert_eq!(decoded, payload);

        // Deterministic FNV-1a 64-bit checksum of golden I-Frame + Bundle + Control frames
        // (verified byte-for-byte against C++ RelaySyncV2::RunGoldenVectorSelfTest).
        let p_payload = SyncFramePayloadV2 {
            proj_events: Some(ProjEventsSection {
                impacts: vec![ProjImpact { proj_id: 901, hit_x_q4: 9600, vfx_and_keep: 0x83 }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let pframe = encode_single_frame_raw(false, 1, 2, 7, 101, 100, 12_503, &p_payload).unwrap();
        let bundles = pack_sync_bundles(
            &[wire_bytes_from_vec(iframe.clone()), wire_bytes_from_vec(pframe.clone())],
            MAX_BUNDLE_BYTES,
        )
        .unwrap();
        assert_eq!(bundles.len(), 1);
        let sub = unpack_sync_bundle(&bundles[0]).unwrap();
        assert_eq!(sub.len(), 2);
        assert_eq!(sub[0], iframe.as_slice());
        assert_eq!(sub[1], pframe.as_slice());

        let req = ReqIframeV2 { seat_index: 2, expected_epoch: 7 }.encode();
        assert_eq!(ReqIframeV2::decode(&req).unwrap(), ReqIframeV2 { seat_index: 2, expected_epoch: 7 });
        let nack = SyncNackV2 { seat_index: 2, epoch_id: 7, last_good_seq: 100 }.encode();
        assert_eq!(SyncNackV2::decode(&nack).unwrap(), SyncNackV2 { seat_index: 2, epoch_id: 7, last_good_seq: 100 });
        let sub_ctl = CursorSubV2 { target_seat: 2, switch_gen: 5, have_epoch: 7, have_seq: 100, flags: 0x0001 }.encode();
        assert_eq!(
            CursorSubV2::decode(&sub_ctl).unwrap(),
            CursorSubV2 { target_seat: 2, switch_gen: 5, have_epoch: 7, have_seq: 100, flags: 0x0001 }
        );

        fn fnv1a64(bytes: &[u8]) -> u64 {
            let mut h: u64 = 0xcbf29ce484222325;
            for &b in bytes {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x100000001b3);
            }
            h
        }
        println!(
            "GOLDEN_RUST iframe_len={} iframe_fnv={:016x} pframe_len={} pframe_fnv={:016x} bundle_len={} bundle_fnv={:016x} req={} nack={} cursor={}",
            iframe.len(), fnv1a64(&iframe),
            pframe.len(), fnv1a64(&pframe),
            bundles[0].len(), fnv1a64(&bundles[0]),
            hex(&req), hex(&nack), hex(&sub_ctl)
        );
    }

    #[test]
    fn malformed_and_truncated_frames_rejected_safely() {
        let payload = golden_iframe_payload();
        let iframe = encode_single_frame_raw(true, 0, 0, 1, 1, 0, 10, &payload).unwrap();
        // Every prefix truncation must fail cleanly without panic.
        for cut in 0..iframe.len() {
            assert!(decode_single_frame(&iframe[..cut]).is_err(), "cut={cut}");
        }
        // Trailing byte must fail.
        let mut extra = iframe.clone();
        extra.push(0xAA);
        assert_eq!(decode_single_frame(&extra).unwrap_err(), SyncDecodeError::TrailingBytes);

        // Invalid magic & version
        let mut bad = iframe.clone();
        bad[0] = b'X';
        assert_eq!(RelaySyncHeaderV2::parse(&bad).unwrap_err(), SyncDecodeError::InvalidMagic);
        bad = iframe.clone();
        bad[2] = (bad[2] & 0xF0) | 3;
        assert_eq!(RelaySyncHeaderV2::parse(&bad).unwrap_err(), SyncDecodeError::UnsupportedVersion(3));

        // I-Frame with nonzero base_seq or P-Frame with zero base_seq
        bad = iframe.clone();
        bad[16] = 1;
        assert_eq!(RelaySyncHeaderV2::parse(&bad).unwrap_err(), SyncDecodeError::InvalidHeader);

        // Control frame bounds
        assert_eq!(ReqIframeV2::decode(&[b'R', b'I', 2, 4, 1, 0]).unwrap_err(), SyncDecodeError::InvalidHeader);
        assert_eq!(SyncNackV2::decode(&[b'R', b'N', 2, 0, 1]).unwrap_err(), SyncDecodeError::Truncated);
        assert_eq!(CursorSubV2::decode(&[b'R', b'C', 0x23, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap_err(), SyncDecodeError::UnsupportedVersion(3));
    }
}

#[test]
fn cursor_sub_target_domain() {
    for target_seat in 0..=15 {
        let sub = CursorSubV2 { target_seat, switch_gen: 3, have_epoch: 1, have_seq: 9, flags: 0 };
        assert_eq!(CursorSubV2::decode(&sub.encode()).is_ok(), target_seat <= 4);
    }
}

#[test]
fn mutator_terrain_full_pool_waterway_acid_rain_snow_roundtrip() {
    let mut payload = SyncFramePayloadV2::default();
    let terrain = EnvTerrainData {
        bg_type: 2,
        weather_kind: WEATHER_SNOW
            | WEATHER_LIGHTNING
            | WEATHER_FOG
            | WEATHER_FULL_POOL
            | WEATHER_ACID_RAIN
            | WEATHER_WATERWAY
            | WEATHER_SNOW_DETAILS,
        dark_alpha: 180,
        fog_left: 5,
        fog_offset_q4: 640,
        fog_alpha: [[128; 7]; 9],
        ice_lanes: vec![IceLaneEntry { row: 2, min_x_q4: 3200 }],
        driftwood: vec![
            DriftwoodEntry { x_q4: 6400, y_q4: 3200, angle_q7: 6, kind: 0, value: 42 },
            DriftwoodEntry { x_q4: 5120, y_q4: 3360, angle_q7: -12, kind: 1, value: 2 },
        ],
        acid_shade: 39,
        acid_ticks_left: 412,
        waterway_flags: 1,
        waterway_pool_mask: [0, 0x01F0, 0x001F, 0x01F0, 0],
        waterway_track_pos: [120, 120],
        waterway_track_owner: [1, 0],
        snow_frozen_pool: 1,
        snow_phase: 1234,
        snow_fade: 30,
        snow_slide_ticks: 18,
        snow_slide_columns: 0x0055,
        map_theme: 0,
    };
    payload.env_hud = Some(EnvHudSection {
        terrain: Some(terrain.clone()),
        ..Default::default()
    });
    let wire = encode_single_frame_raw(true, 0, 0, 1, 1, 0, 500, &payload).unwrap();
    let (hdr, decoded) = decode_single_frame(&wire).unwrap();
    assert!(hdr.is_iframe());
    assert_eq!(decoded.env_hud.unwrap().terrain.unwrap(), terrain);
}

#[test]
fn egypt_storm_roundtrip() {
    let payload = SyncFramePayloadV2 {
        grid_and_fx: Some(GridAndFxSection {
            mower_mask: None, grid_ops: vec![], sounds: vec![],
            fx_events: vec![FxEvent { fx_kind: FX_KIND_EGYPT_SANDSTORM, source_id: 123,
                x_q4: 16, y_q4: 64, param: 115 << 5 | 1, targets: vec![] }],
        }),
        ..Default::default()
    };
    assert_eq!(decode_payload(payload.section_mask(), &encode_payload(&payload).unwrap()).unwrap(), payload);
}

#[cfg(test)]
#[test]
fn batch_c_cross_language_golden_vector() {
    let payload = SyncFramePayloadV2 {
        plants: Some(PlantsSection {
            spawns: vec![PlantSpawn {
                plant_id: 11,
                row: 2,
                col: 3,
                layer: 1,
                seed_type: 2, // SEED_CHERRYBOMB
                imitater_type: 48, // SEED_IMITATER
                star_and_flags: 0x03,
                hp: 300,
                max_hp: 300,
                armor: 0,
                max_armor: 0,
                action_tag: 1,
                visual_flags: PLANT_VISUAL_SQUISHED | PLANT_VISUAL_MINI_CHERRY,
                clips: Default::default(),
            }],
            patches: vec![PlantPatch {
                plant_id: 11,
                dirty_bits: PLANT_DIRTY_ROLLING | PLANT_DIRTY_VISUAL,
                roll_x_q4: 3200,
                roll_y_q4: 1920,
                visual_flags: PLANT_VISUAL_EATEN_FLASH
                    | PLANT_VISUAL_CAFFEINE
                    | PLANT_VISUAL_BURNING
                    | PLANT_VISUAL_REFLECTED_SLOW,
                ..Default::default()
            }],
            removes: vec![],
        }),
        zombies: Some(ZombiesSection {
            spawns: vec![ZombieSpawn {
                zombie_id: 22,
                kind: 12, // ZOMBIE_ZAMBONI
                row: 1,
                x_q4: 9600,
                y_q4: 2720,
                vx_q8: -64,
                altitude_q4: 0,
                state_flags: ZOMBIE_SHOCKED,
                charm_owner_seat: 0,
                helm_type: 0,
                extra_helm_type: 0,
                shield_type: 0,
                body_hp: 1350,
                body_max_hp: 1350,
                helm_hp: 0,
                helm_max_hp: 0,
                extra_helm_hp: 0,
                extra_helm_max_hp: 0,
                shield_hp: 0,
                shield_max_hp: 0,
                clip: AnimClip { start: 0, count: 12, rate_q8: 3072, phase: 64, loop_type: 0, blend_ticks: 0, styles: vec![] },
                dying: ZOMBIE_NO_SHADOW_FLAG, // 0x02: live shadowless
                zombie_phase: 0,
                visual_flags: ZOMBIE_VISUAL_JACK_RUSHING | ZOMBIE_VISUAL_PLANT_STUNNED,
                track_bitmap: vec![0xFF],
                track_groups: vec![],
            }],
            patches: vec![ZombiePatch {
                zombie_id: 22,
                dirty_bits: ZOMBIE_DIRTY_ANIM | ZOMBIE_DIRTY_VISUAL,
                clip: AnimClip { start: 12, count: 8, rate_q8: 2560, phase: 128, loop_type: 1, blend_ticks: 0, styles: vec![] },
                dying: ZOMBIE_DYING_FLAG | ZOMBIE_ELECTRIC_CHAR_FLAG, // 0x05
                zombie_phase: 2, // PHASE_ZOMBIE_BURNED
                visual_flags: ZOMBIE_VISUAL_BURNED_BLACK
                    | ZOMBIE_VISUAL_PYRO_POISON_DOT
                    | ZOMBIE_VISUAL_SPIKE_SLOW
                    | ZOMBIE_VISUAL_KELP_SLOW
                    | ZOMBIE_VISUAL_BOUNCING_SPIN,
                ..Default::default()
            }],
            removes: vec![],
        }),
        grid_and_fx: Some(GridAndFxSection {
            mower_mask: Some(0x1B),
            grid_ops: vec![
                GridOp { op: 0, grid_id: 0xF00B, kind: GRID_KIND_POTATO_SCORCH, row: 1, col: 2, hp: 180, aux: 0 },
                GridOp { op: 0, grid_id: 0xF114, kind: GRID_KIND_ELEMENT_MIST, row: 2, col: 4, hp: 36, aux: 0 },
                GridOp { op: 0, grid_id: 0xF20C, kind: GRID_KIND_FRIENDLY_ICE, row: 3, col: 0x80 | 45, hp: (-120i16) as u16, aux: 760 },
            ],
            fx_events: vec![
                FxEvent { fx_kind: FX_KIND_NATIVE_PARTICLE, source_id: 0, x_q4: 6400, y_q4: 3200, param: 63 | (2 << 8), targets: vec![] },
                FxEvent { fx_kind: FX_KIND_BOARD_TRANSIENT, source_id: 0, x_q4: 16, y_q4: 64, param: 2, targets: vec![] },
            ],
            sounds: vec![],
        }),
        custom_sprites: Some(CustomSpritesSection {
            entries: vec![
                CustomSpriteEntry {
                    sprite_id: 0x1005,
                    asset_hash: 100,
                    x_q4: 4800,
                    y_q4: 3200,
                    scale_x_q8: 256,
                    scale_y_q8: 256,
                    alpha: 255,
                    flags: ((2 << SPRITE_ROW_SHIFT) & SPRITE_ROW_MASK) | SPRITE_ROW_SORTED | SPRITE_HIDE_IMP,
                    frame_idx: 7,
                },
                CustomSpriteEntry {
                    sprite_id: 0x8008,
                    asset_hash: SPRITE_ASSET_MAGNET_BASE + 1,
                    x_q4: 5120,
                    y_q4: 2880,
                    scale_x_q8: 256,
                    scale_y_q8: 256,
                    alpha: 255,
                    flags: (SPRITE_ROW_TOP << SPRITE_ROW_SHIFT),
                    frame_idx: 0,
                },
                CustomSpriteEntry {
                    sprite_id: 0xFFFE,
                    asset_hash: SPRITE_ASSET_COB_TARGET,
                    x_q4: 6400,
                    y_q4: 4000,
                    scale_x_q8: 256,
                    scale_y_q8: 256,
                    alpha: 255,
                    flags: (SPRITE_ROW_TOP << SPRITE_ROW_SHIFT),
                    frame_idx: 0,
                },
            ],
        }),
        ..Default::default()
    };

    const EXPECTED_GOLDEN_HEX: &str =
        "52531210e2000900a60000002a00000000000000e80300000100010000000b000203010230032c0100002c010000000000000181000b0018800c80071e01000100000016000c018025a00ac0ff0000001000000000460500004605000000000000000000000000000000000c00000c4000000002000c01ff001600300c000800000a800100000502f1011b0300000bf0640102b40000000014f165020424000000000cf26603ad88fff80202000a00000019800c3f02000b000010004000020000000300051064000000c012800c00010001ffd007000880010001000014400b00010001ff300000feff000002000019a00f00010001ff300000";
    let wire = encode_single_frame_raw(true, 0, 1, 9, 42, 0, 1000, &payload).unwrap();
    let hex_str: String = wire.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex_str, EXPECTED_GOLDEN_HEX);
    let (hdr, decoded) = decode_single_frame(&wire).unwrap();
    assert!(hdr.is_iframe());
    assert_eq!(decoded, payload);

    // Reject illegal reserved bits in dying bitmask (0x08).
    let mut bad_payload = payload.clone();
    bad_payload.zombies.as_mut().unwrap().spawns[0].dying = 0x08;
    let bad_wire = encode_single_frame_raw(true, 0, 1, 9, 42, 0, 1000, &bad_payload).unwrap();
    assert_eq!(decode_single_frame(&bad_wire).unwrap_err(), SyncDecodeError::InvalidHeader);
}

#[test]
fn weather_cross_language_golden_vector() {
    let payload = SyncFramePayloadV2 {
        env_hud: Some(EnvHudSection {
            terrain: Some(EnvTerrainData {
                bg_type: 2,
                weather_kind: WEATHER_SNOW | WEATHER_SNOW_DETAILS,
                snow_frozen_pool: 1,
                snow_phase: 0x1234,
                snow_fade: 30,
                snow_slide_columns: (crate::weather::Weather::HeavySnow as u16) << 9,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let wire = encode_single_frame_raw(true, 0, 1, 7, 15, 0, 500, &payload).unwrap();
    let hex: String = wire.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "525312100d000700010000000f00000000000000f40100000400024100000134121e000008");
    assert_eq!(decode_single_frame(&wire).unwrap().1, payload);
}

#[test]
fn map_theme_cross_language_golden_vector() {
    // Must stay byte-for-byte identical to C++ MapThemeCrossLanguageGoldenVectorTest.
    let payload = SyncFramePayloadV2 {
        env_hud: Some(EnvHudSection {
            terrain: Some(EnvTerrainData {
                bg_type: 1, // BACKGROUND_2_NIGHT
                weather_kind: WEATHER_MAP_THEME | 2, // DarkAges + Lightning
                dark_alpha: 120,
                map_theme: 2, // DarkAges
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };

    const EXPECTED_MAP_THEME_GOLDEN_HEX: &str =
        "5253121007000700010000000f00000000000000f401000004000182780002";
    let wire = encode_single_frame_raw(true, 0, 1, 7, 15, 0, 500, &payload).unwrap();
    let hex_str: String = wire.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex_str, EXPECTED_MAP_THEME_GOLDEN_HEX);
    let (hdr, decoded) = decode_single_frame(&wire).unwrap();
    assert!(hdr.is_iframe());
    assert_eq!(decoded, payload);

    // Classic (map_theme == 0) must clear bit 7 and add 0 bytes even if caller set WEATHER_MAP_THEME.
    let classic_payload = SyncFramePayloadV2 {
        env_hud: Some(EnvHudSection {
            terrain: Some(EnvTerrainData {
                bg_type: 1,
                weather_kind: WEATHER_MAP_THEME | 2,
                dark_alpha: 120,
                map_theme: 0,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let classic_wire = encode_single_frame_raw(true, 0, 1, 7, 15, 0, 500, &classic_payload).unwrap();
    assert_eq!(classic_wire.len(), wire.len() - 1);
    let (_, classic_dec) = decode_single_frame(&classic_wire).unwrap();
    let ct = classic_dec.env_hud.unwrap().terrain.unwrap();
    assert_eq!(ct.weather_kind, 2);
    assert_eq!(ct.map_theme, 0);

    // Out-of-range map_theme (e.g. 99) safely normalizes to 0 and clears bit 7 on decode.
    let mut bad_wire = wire.clone();
    *bad_wire.last_mut().unwrap() = 99;
    let (_, bad_dec) = decode_single_frame(&bad_wire).unwrap();
    let bt = bad_dec.env_hud.unwrap().terrain.unwrap();
    assert_eq!(bt.weather_kind, 2);
    assert_eq!(bt.map_theme, 0);
}
