//! The luminifer frame: a 21-byte self-describing header followed by one RaptorQ
//! encoding symbol.
//!
//! ```text
//! 0  u8   magic 0xD1   ┐ together: "this is a luminifer frame"; 0xD1 0xC3 is
//! 1  u8   magic 0x4C   ┘ Decimen's LT format, recognised and named
//! 2  u8   version      gates parsing wholesale — 2
//! 3  u8   flags        0x0F must-understand · 0xF0 safe to ignore
//! 4  u16  sessionId    random per sender start
//! 6  u32  payloadFnv   FNV-1a of the whole container
//! 10 u32  F            transfer length (container bytes)        ┐ RaptorQ OTI
//! 14 u16  T            symbol size = bytes after the header     │ (N = Al = 1
//! 16 u8   Z            source blocks                            ┘  in v1)
//! 17 u8   SBN          source block number of this symbol       ┐ RaptorQ
//! 18 u24  ESI          encoding symbol id                       ┘ payload id
//! ```
//!
//! All multi-byte fields are little-endian. A frame is exactly
//! [`HEADER_LEN`]` + T` bytes. The versioning rules follow Decimen's: two magic
//! bytes before any version is named, a must-understand/ignorable flag split,
//! and silence only for frames that are not ours or not self-consistent.

use alloc::{format, string::String, vec::Vec};
use core::fmt;

/// Header length in bytes.
pub const HEADER_LEN: usize = 21;
/// Wire format version this crate speaks.
/// Version 1 carried the `decimen` crate's `DCF2` container; version 2
/// carries luminifer's own ([`crate::container`]).
pub const WIRE_VERSION: u8 = 2;
/// Flag bits a receiver must understand.
pub const CRITICAL_FLAGS: u8 = 0x0f;
/// Critical flag bits this crate can honour — currently none.
pub const SUPPORTED_FLAGS: u8 = 0x00;
/// RFC 6330 K'max: the most source symbols one source block can hold.
pub const MAX_SOURCE_SYMBOLS_PER_BLOCK: u32 = 56403;
/// ESIs are 24-bit.
pub const ESI_LIMIT: u32 = 1 << 24;

const MAGIC0: u8 = 0xd1;
const MAGIC1: u8 = 0x4c; // 'L'
/// Decimen's second magic byte (v3+) and its pre-versioning markers.
const DECIMEN_MAGIC1: [u8; 3] = [0xc3, 0x0c, 0x0d];

/// RFC 6330 §4.4.1.2 `Partition[I, J]`: split `i` into `j` parts as evenly as
/// possible. Returns `(large, small, n_large, n_small)`.
pub const fn partition(i: u32, j: u32) -> (u32, u32, u32, u32) {
    let large = i.div_ceil(j);
    let small = i / j;
    let n_large = i - small * j;
    (large, small, n_large, j - n_large)
}

/// Source-block geometry derived from the OTI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Geometry {
    /// F: container bytes.
    pub transfer_length: u32,
    /// T: bytes per symbol.
    pub symbol_size: u16,
    /// Z: source blocks.
    pub source_blocks: u8,
}

impl Geometry {
    /// Kt: total source symbols, `ceil(F / T)`.
    pub const fn total_symbols(&self) -> u32 {
        self.transfer_length.div_ceil(self.symbol_size as u32)
    }

    /// Whether RaptorQ can encode this geometry: every block holds between 1
    /// and K'max symbols.
    pub const fn is_valid(&self) -> bool {
        if self.transfer_length == 0 || self.symbol_size == 0 || self.source_blocks == 0 {
            return false;
        }
        let kt = self.total_symbols();
        let z = self.source_blocks as u32;
        kt >= z && kt.div_ceil(z) <= MAX_SOURCE_SYMBOLS_PER_BLOCK
    }

    /// Source symbols in block `sbn`.
    pub const fn block_symbols(&self, sbn: u8) -> u32 {
        let (kl, ks, zl, _) = partition(self.total_symbols(), self.source_blocks as u32);
        if (sbn as u32) < zl { kl } else { ks }
    }

    /// Index of block `sbn`'s first symbol within the whole object.
    pub const fn block_first_symbol(&self, sbn: u8) -> u32 {
        let (kl, ks, zl, _) = partition(self.total_symbols(), self.source_blocks as u32);
        let b = sbn as u32;
        if b < zl {
            b * kl
        } else {
            zl * kl + (b - zl) * ks
        }
    }
}

/// A parsed frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameHeader {
    /// Feature bits; see [`CRITICAL_FLAGS`].
    pub flags: u8,
    /// Random per sender start.
    pub session_id: u16,
    /// FNV-1a of the whole container.
    pub payload_fnv: u32,
    /// RaptorQ object transmission information.
    pub geometry: Geometry,
    /// Source block number.
    pub sbn: u8,
    /// Encoding symbol id (< 2^24). Below the block's K it is a source symbol.
    pub esi: u32,
}

impl FrameHeader {
    /// Total frame length on the wire.
    pub const fn frame_len(&self) -> usize {
        HEADER_LEN + self.geometry.symbol_size as usize
    }

    /// Everything that must hold constant within one transfer.
    pub const fn stream_id(&self) -> StreamId {
        StreamId {
            session_id: self.session_id,
            payload_fnv: self.payload_fnv,
            geometry: self.geometry,
            critical_flags: self.flags & CRITICAL_FLAGS,
        }
    }

    /// Serialize the header (always as [`WIRE_VERSION`]). The ESI is truncated
    /// to 24 bits.
    pub fn to_bytes(&self) -> [u8; HEADER_LEN] {
        let g = &self.geometry;
        let mut out = [0u8; HEADER_LEN];
        out[0] = MAGIC0;
        out[1] = MAGIC1;
        out[2] = WIRE_VERSION;
        out[3] = self.flags;
        out[4..6].copy_from_slice(&self.session_id.to_le_bytes());
        out[6..10].copy_from_slice(&self.payload_fnv.to_le_bytes());
        out[10..14].copy_from_slice(&g.transfer_length.to_le_bytes());
        out[14..16].copy_from_slice(&g.symbol_size.to_le_bytes());
        out[16] = g.source_blocks;
        out[17] = self.sbn;
        out[18..21].copy_from_slice(&self.esi.to_le_bytes()[..3]);
        out
    }

    fn read_unchecked(b: &[u8]) -> Self {
        let u16_at = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        Self {
            flags: b[3],
            session_id: u16_at(4),
            payload_fnv: u32_at(6),
            geometry: Geometry {
                transfer_length: u32_at(10),
                symbol_size: u16_at(14),
                source_blocks: b[16],
            },
            sbn: b[17],
            esi: u32::from_le_bytes([b[18], b[19], b[20], 0]),
        }
    }
}

/// Stream identity. Ignorable flag bits are excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StreamId {
    /// Session id.
    pub session_id: u16,
    /// Container FNV-1a.
    pub payload_fnv: u32,
    /// OTI.
    pub geometry: Geometry,
    /// `flags & CRITICAL_FLAGS`.
    pub critical_flags: u8,
}

/// A borrowed, validated frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    /// The header.
    pub header: FrameHeader,
    /// Exactly `T` bytes.
    pub symbol: &'a [u8],
}

/// Why a frame was not accepted. Only [`Rejection::speaks`] rejections should
/// be shown to a user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rejection {
    /// Not ours.
    Foreign,
    /// A Decimen LT-coded frame (`0xD1 0xC3`, or a legacy Decimen marker).
    DecimenStream,
    /// A luminifer frame from an older wire version.
    OlderSender {
        /// The sender's wire version.
        version: u8,
    },
    /// A luminifer frame from a newer wire version.
    NewerSender {
        /// The sender's wire version.
        version: u8,
    },
    /// Must-understand flags this build does not support.
    UnsupportedFlags {
        /// Only the offending bits.
        flags: u8,
    },
    /// Ours, but not self-consistent.
    Malformed,
}

impl Rejection {
    /// Whether a receiver should tell the user.
    pub const fn speaks(&self) -> bool {
        matches!(
            self,
            Self::DecimenStream
                | Self::OlderSender { .. }
                | Self::NewerSender { .. }
                | Self::UnsupportedFlags { .. }
        )
    }

    /// English user-facing wording, or `None` for silent rejections.
    pub fn message(&self) -> Option<String> {
        match self {
            Self::DecimenStream => Some(String::from(
                "That screen is sending a Decimen (LT) stream. This receiver reads RaptorQ streams only.",
            )),
            Self::OlderSender { version } => Some(format!(
                "That screen is sending an older luminifer format (v{version}). Update the sender to send to this receiver."
            )),
            Self::NewerSender { version } => Some(format!(
                "That screen is sending a newer luminifer format (v{version}). Update this app to receive it."
            )),
            Self::UnsupportedFlags { .. } => Some(String::from(
                "That stream uses a feature this version cannot read. Update this app to receive it.",
            )),
            Self::Foreign | Self::Malformed => None,
        }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Foreign => f.write_str("not a luminifer frame"),
            Self::DecimenStream => f.write_str("Decimen LT frame"),
            Self::OlderSender { version } => write!(f, "older luminifer wire version v{version}"),
            Self::NewerSender { version } => write!(f, "newer luminifer wire version v{version}"),
            Self::UnsupportedFlags { flags } => {
                write!(f, "unsupported critical flags {flags:#04x}")
            }
            Self::Malformed => f.write_str("malformed luminifer frame"),
        }
    }
}

impl core::error::Error for Rejection {}

/// Decide whether `bytes` is a frame this build can decode.
pub fn classify(bytes: &[u8]) -> Result<(), Rejection> {
    if bytes.len() < 4 || bytes[0] != MAGIC0 {
        return Err(Rejection::Foreign);
    }
    if bytes[1] != MAGIC1 {
        return Err(if DECIMEN_MAGIC1.contains(&bytes[1]) {
            Rejection::DecimenStream
        } else {
            Rejection::Foreign
        });
    }
    match bytes[2] {
        0 => return Err(Rejection::Malformed),
        WIRE_VERSION => {}
        version if version < WIRE_VERSION => return Err(Rejection::OlderSender { version }),
        version => return Err(Rejection::NewerSender { version }),
    }
    let unknown_critical = bytes[3] & CRITICAL_FLAGS & !SUPPORTED_FLAGS;
    if unknown_critical != 0 {
        return Err(Rejection::UnsupportedFlags {
            flags: unknown_critical,
        });
    }
    if bytes.len() <= HEADER_LEN {
        return Err(Rejection::Malformed);
    }
    let h = FrameHeader::read_unchecked(bytes);
    if !h.geometry.is_valid() || h.sbn >= h.geometry.source_blocks || bytes.len() != h.frame_len() {
        return Err(Rejection::Malformed);
    }
    Ok(())
}

/// Parse and validate a frame.
pub fn parse(bytes: &[u8]) -> Result<Frame<'_>, Rejection> {
    classify(bytes)?;
    Ok(Frame {
        header: FrameHeader::read_unchecked(bytes),
        symbol: &bytes[HEADER_LEN..],
    })
}

/// Encode a frame into a new vector. Returns `None` if `symbol` is not exactly
/// `T` bytes.
pub fn encode(header: &FrameHeader, symbol: &[u8]) -> Option<Vec<u8>> {
    if symbol.len() != usize::from(header.geometry.symbol_size) {
        return None;
    }
    let mut out = Vec::with_capacity(header.frame_len());
    out.extend_from_slice(&header.to_bytes());
    out.extend_from_slice(symbol);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANONICAL: [u8; 27] = [
        0xd1, 0x4c, 0x02, 0x00, // magic, version, flags
        0xef, 0xbe, // session 0xBEEF
        0xef, 0xcd, 0xab, 0x89, // fnv 0x89ABCDEF
        0x00, 0x01, 0x00, 0x00, // F = 256
        0x06, 0x00, // T = 6
        0x02, // Z = 2
        0x01, // SBN = 1
        0x03, 0x02, 0x01, // ESI = 0x010203
        1, 2, 3, 4, 5, 6,
    ];

    fn header() -> FrameHeader {
        FrameHeader {
            flags: 0,
            session_id: 0xbeef,
            payload_fnv: 0x89ab_cdef,
            geometry: Geometry {
                transfer_length: 256,
                symbol_size: 6,
                source_blocks: 2,
            },
            sbn: 1,
            esi: 0x01_0203,
        }
    }

    fn with(i: usize, b: u8) -> Vec<u8> {
        let mut v = CANONICAL.to_vec();
        v[i] = b;
        v
    }

    #[test]
    fn canonical_frame_is_byte_exact() {
        assert_eq!(encode(&header(), &[1, 2, 3, 4, 5, 6]).unwrap(), CANONICAL);
        let f = parse(&CANONICAL).unwrap();
        assert_eq!(f.header, header());
        assert_eq!(f.symbol, &[1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn classification() {
        use Rejection::*;
        for (i, b, expected) in [
            (0, 0xd2, Err(Foreign)),
            (1, 0x42, Err(Foreign)),
            (1, 0xc3, Err(DecimenStream)),
            (1, 0x0d, Err(DecimenStream)),
            (2, 0x00, Err(Malformed)),
            (2, 0x01, Err(OlderSender { version: 1 })),
            (2, 0x03, Err(NewerSender { version: 3 })),
            (3, 0x04, Err(UnsupportedFlags { flags: 0x04 })),
            (3, 0x80, Ok(())),
            (16, 0x00, Err(Malformed)), // Z = 0
            (17, 0x02, Err(Malformed)), // SBN >= Z
            (14, 0x00, Err(Malformed)), // T = 0 (and length mismatch)
        ] {
            assert_eq!(classify(&with(i, b)), expected, "byte {i} = {b:#04x}");
        }
        // Z larger than the symbol count is not encodable.
        let mut v = CANONICAL.to_vec();
        v[10..14].copy_from_slice(&6u32.to_le_bytes());
        assert_eq!(classify(&v), Err(Malformed));
        assert_eq!(classify(&CANONICAL[..21]), Err(Malformed));
    }

    #[test]
    fn decimen_frames_are_named_not_decoded() {
        // Decimen's canonical golden frame.
        let decimen = [
            0xd1, 0xc3, 0x03, 0x00, 0xef, 0xbe, 0x04, 0x03, 0x02, 0x01, 0x11, 0x01, 0x06, 0x00,
            0xba, 0xdc, 0xfe, 0x00, 0xef, 0xcd, 0xab, 0x89, 1, 2, 3, 4, 5, 6,
        ];
        assert_eq!(classify(&decimen), Err(Rejection::DecimenStream));
        // And Decimen stays silent on ours.
        assert_eq!(
            decimen::frame::classify(&CANONICAL),
            Err(decimen::Rejection::Foreign)
        );
    }

    #[test]
    fn partition_matches_rfc() {
        assert_eq!(partition(10, 3), (4, 3, 1, 2));
        assert_eq!(partition(9, 3), (3, 3, 0, 3));
        let g = Geometry {
            transfer_length: 100,
            symbol_size: 10,
            source_blocks: 3,
        };
        assert_eq!(
            (0..3).map(|b| g.block_symbols(b)).collect::<Vec<_>>(),
            [4, 3, 3]
        );
        assert_eq!(
            (0..3).map(|b| g.block_first_symbol(b)).collect::<Vec<_>>(),
            [0, 4, 7]
        );
    }
}
