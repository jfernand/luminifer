//! The frame: a 22-byte self-describing header followed by one fountain block.
//!
//! ```text
//! 0  u8   magic 0xD1   ┐ together: "this is a Decimen frame at all"
//! 1  u8   magic 0xC3   ┘ fixed for every version from v3 on
//! 2  u8   version      gates parsing wholesale — 3
//! 3  u8   flags        0x0F must-understand · 0xF0 safe to ignore
//! 4  u16  sessionId    6  u32 seq      10 u16 k        12 u16 blockLen
//! 14 u32  totalLen     18 u32 payloadFnv
//! ```
//!
//! Every multi-byte field is little-endian. A frame is exactly
//! [`HEADER_LEN`]` + blockLen` bytes long.

use alloc::{format, string::String, vec::Vec};
use core::fmt;

/// Header length in bytes.
pub const HEADER_LEN: usize = 22;
/// Wire format version this crate speaks.
pub const WIRE_VERSION: u8 = 3;
/// Flag bits a receiver must understand; an unknown one is a loud reject.
pub const CRITICAL_FLAGS: u8 = 0x0f;
/// Payload is an encrypted container. Reserved; not supported by this crate.
pub const FLAG_ENCRYPTED: u8 = 0x01;
/// Critical flag bits this crate can honour — currently none.
pub const SUPPORTED_FLAGS: u8 = 0x00;
/// `k` is a u16 on the wire.
pub const MAX_SOURCE_BLOCKS: usize = 0xffff;

const MAGIC0: u8 = 0xd1;
const MAGIC1: u8 = 0xc3;
/// Byte-1 values of the pre-versioning formats, reserved forever so a receiver
/// can name an older sender instead of ignoring it.
const LEGACY_MAGIC1: [(u8, u8); 2] = [(0x0c, 1), (0x0d, 2)];

/// A parsed frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameHeader {
    /// Feature bits; see [`CRITICAL_FLAGS`].
    pub flags: u8,
    /// Random per sender start.
    pub session_id: u16,
    /// Drives the fountain PRNG; the only field that varies within a stream.
    pub seq: u32,
    /// Source block count.
    pub k: u16,
    /// Payload bytes per frame.
    pub block_len: u16,
    /// Length of the protected container in bytes.
    pub total_len: u32,
    /// FNV-1a of the whole container, verified on completion.
    pub payload_fnv: u32,
}

impl FrameHeader {
    /// Total frame length on the wire.
    pub const fn frame_len(&self) -> usize {
        HEADER_LEN + self.block_len as usize
    }

    /// Everything that must hold constant for a decoder to keep accepting
    /// frames.
    pub const fn stream_id(&self) -> StreamId {
        StreamId {
            session_id: self.session_id,
            k: self.k,
            block_len: self.block_len,
            total_len: self.total_len,
            payload_fnv: self.payload_fnv,
            critical_flags: self.flags & CRITICAL_FLAGS,
        }
    }

    /// Serialize the header (always as [`WIRE_VERSION`]).
    pub fn to_bytes(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[0] = MAGIC0;
        out[1] = MAGIC1;
        out[2] = WIRE_VERSION;
        out[3] = self.flags;
        out[4..6].copy_from_slice(&self.session_id.to_le_bytes());
        out[6..10].copy_from_slice(&self.seq.to_le_bytes());
        out[10..12].copy_from_slice(&self.k.to_le_bytes());
        out[12..14].copy_from_slice(&self.block_len.to_le_bytes());
        out[14..18].copy_from_slice(&self.total_len.to_le_bytes());
        out[18..22].copy_from_slice(&self.payload_fnv.to_le_bytes());
        out
    }

    /// Read the header fields without any validation. `bytes` must be at least
    /// [`HEADER_LEN`] long.
    fn read_unchecked(bytes: &[u8]) -> Self {
        let u16_at = |o: usize| u16::from_le_bytes([bytes[o], bytes[o + 1]]);
        let u32_at =
            |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
        Self {
            flags: bytes[3],
            session_id: u16_at(4),
            seq: u32_at(6),
            k: u16_at(10),
            block_len: u16_at(12),
            total_len: u32_at(14),
            payload_fnv: u32_at(18),
        }
    }
}

/// Stream identity: frames belong to the same transfer exactly when these
/// match. Ignorable flag bits are excluded so a mid-stream flip of one never
/// discards recovered blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StreamId {
    /// Session id.
    pub session_id: u16,
    /// Source block count.
    pub k: u16,
    /// Bytes per block.
    pub block_len: u16,
    /// Container length.
    pub total_len: u32,
    /// Container FNV-1a.
    pub payload_fnv: u32,
    /// `flags & CRITICAL_FLAGS`.
    pub critical_flags: u8,
}

/// A borrowed, validated frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    /// The header.
    pub header: FrameHeader,
    /// Exactly `header.block_len` bytes.
    pub block: &'a [u8],
}

/// Why a frame was not accepted.
///
/// The distinction that matters to a user interface is [`Rejection::speaks`]:
/// a receiver decodes every QR code in view, so `Foreign` and `Malformed` must
/// stay silent, while the others say something true and actionable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rejection {
    /// Not a Decimen frame (wrong magic, or too short to tell).
    Foreign,
    /// A Decimen frame from an older wire version.
    OlderSender {
        /// The sender's wire version.
        version: u8,
    },
    /// A Decimen frame from a newer wire version.
    NewerSender {
        /// The sender's wire version.
        version: u8,
    },
    /// The frame sets must-understand flags this build does not support.
    UnsupportedFlags {
        /// Only the offending bits.
        flags: u8,
    },
    /// Ours, but not self-consistent.
    Malformed,
}

impl Rejection {
    /// Whether a receiver should tell the user about this rejection.
    pub const fn speaks(&self) -> bool {
        matches!(
            self,
            Self::OlderSender { .. } | Self::NewerSender { .. } | Self::UnsupportedFlags { .. }
        )
    }

    /// Upstream's English reference wording, or `None` for silent rejections.
    pub fn message(&self) -> Option<String> {
        match self {
            Self::OlderSender { version } => Some(format!(
                "That screen is sending an older Decimen format (v{version}). Update the sending device."
            )),
            Self::NewerSender { version } => Some(format!(
                "That screen is sending a newer Decimen format (v{version}). Update this app to receive it."
            )),
            Self::UnsupportedFlags { .. } => Some(String::from(
                "That stream uses a Decimen feature this version cannot read. Update this app to receive it.",
            )),
            Self::Foreign | Self::Malformed => None,
        }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Foreign => f.write_str("not a Decimen frame"),
            Self::OlderSender { version } => write!(f, "older Decimen wire version v{version}"),
            Self::NewerSender { version } => write!(f, "newer Decimen wire version v{version}"),
            Self::UnsupportedFlags { flags } => {
                write!(f, "unsupported critical flags {flags:#04x}")
            }
            Self::Malformed => f.write_str("malformed Decimen frame"),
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
        // Both magic bytes must match before any version is named.
        return match LEGACY_MAGIC1.iter().find(|(m, _)| *m == bytes[1]) {
            Some(&(_, version)) => Err(Rejection::OlderSender { version }),
            None => Err(Rejection::Foreign),
        };
    }
    let version = bytes[2];
    if version == 0 {
        return Err(Rejection::Malformed);
    }
    if version != WIRE_VERSION {
        return Err(if version > WIRE_VERSION {
            Rejection::NewerSender { version }
        } else {
            Rejection::OlderSender { version }
        });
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
    if h.k == 0 || h.block_len == 0 || h.total_len == 0 || bytes.len() != h.frame_len() {
        return Err(Rejection::Malformed);
    }
    Ok(())
}

/// Parse and validate a frame.
pub fn parse(bytes: &[u8]) -> Result<Frame<'_>, Rejection> {
    classify(bytes)?;
    Ok(Frame {
        header: FrameHeader::read_unchecked(bytes),
        block: &bytes[HEADER_LEN..],
    })
}

/// Error returned when an output buffer is too small or a block does not match
/// the header's `block_len`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodeError;

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("block length does not match header or output buffer too small")
    }
}

impl core::error::Error for EncodeError {}

/// Write a frame into `out`, returning the number of bytes written.
pub fn encode_into(
    header: &FrameHeader,
    block: &[u8],
    out: &mut [u8],
) -> Result<usize, EncodeError> {
    let len = header.frame_len();
    if block.len() != usize::from(header.block_len) || out.len() < len {
        return Err(EncodeError);
    }
    out[..HEADER_LEN].copy_from_slice(&header.to_bytes());
    out[HEADER_LEN..len].copy_from_slice(block);
    Ok(len)
}

/// Encode a frame into a new vector.
pub fn encode(header: &FrameHeader, block: &[u8]) -> Result<Vec<u8>, EncodeError> {
    let mut out = alloc::vec![0; header.frame_len()];
    encode_into(header, block, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANONICAL: [u8; 28] = [
        0xd1, 0xc3, 0x03, 0x00, 0xef, 0xbe, 0x04, 0x03, 0x02, 0x01, 0x11, 0x01, 0x06, 0x00, 0xba,
        0xdc, 0xfe, 0x00, 0xef, 0xcd, 0xab, 0x89, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06,
    ];

    fn canonical_header() -> FrameHeader {
        FrameHeader {
            flags: 0,
            session_id: 0xbeef,
            seq: 0x0102_0304,
            k: 0x0111,
            block_len: 6,
            total_len: 0x00fe_dcba,
            payload_fnv: 0x89ab_cdef,
        }
    }

    fn with(i: usize, b: u8) -> Vec<u8> {
        let mut v = CANONICAL.to_vec();
        v[i] = b;
        v
    }

    #[test]
    fn canonical_frame_is_byte_exact() {
        assert_eq!(
            encode(&canonical_header(), &[1, 2, 3, 4, 5, 6]).unwrap(),
            CANONICAL
        );
        let f = parse(&CANONICAL).unwrap();
        assert_eq!(f.header, canonical_header());
        assert_eq!(f.block, &[1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn classification_vectors() {
        use Rejection::*;
        let cases: [(usize, u8, Result<(), Rejection>); 9] = [
            (1, 0x0c, Err(OlderSender { version: 1 })),
            (1, 0x0d, Err(OlderSender { version: 2 })),
            (1, 0x42, Err(Foreign)),
            (0, 0xd2, Err(Foreign)),
            (2, 0x04, Err(NewerSender { version: 4 })),
            (2, 0x02, Err(OlderSender { version: 2 })),
            (2, 0x00, Err(Malformed)),
            (3, 0x01, Err(UnsupportedFlags { flags: 0x01 })),
            (3, 0x10, Ok(())),
        ];
        assert_eq!(classify(&CANONICAL), Ok(()));
        for (i, b, expected) in cases {
            assert_eq!(classify(&with(i, b)), expected, "byte {i} = {b:#04x}");
        }
        assert!(!Foreign.speaks() && !Malformed.speaks());
        assert!(OlderSender { version: 1 }.speaks() && UnsupportedFlags { flags: 1 }.speaks());
    }

    #[test]
    fn ignorable_flags_ride_through() {
        for bit in [0x10, 0x20, 0x40, 0x80] {
            assert_eq!(parse(&with(3, bit)).unwrap().header.flags, bit);
        }
        for bit in [0x01, 0x02, 0x04, 0x08] {
            assert_eq!(
                classify(&with(3, bit)),
                Err(Rejection::UnsupportedFlags { flags: bit })
            );
        }
    }

    #[test]
    fn a_stray_d1_never_produces_version_advice() {
        for b1 in 0..=255u8 {
            if b1 == MAGIC1 || b1 == 0x0c || b1 == 0x0d {
                continue;
            }
            assert_eq!(classify(&with(1, b1)), Err(Rejection::Foreign));
        }
    }

    #[test]
    fn self_consistency() {
        assert_eq!(classify(&CANONICAL[..22]), Err(Rejection::Malformed));
        assert_eq!(classify(&CANONICAL[..27]), Err(Rejection::Malformed));
        assert_eq!(classify(&[0xd1, 0xc3]), Err(Rejection::Foreign));
        let mut long = CANONICAL.to_vec();
        long.push(0);
        assert_eq!(classify(&long), Err(Rejection::Malformed));
        for (lo, hi) in [(10, 11), (12, 13), (14, 17)] {
            let mut v = CANONICAL.to_vec();
            v[lo..=hi].fill(0);
            assert_eq!(classify(&v), Err(Rejection::Malformed));
        }
    }

    #[test]
    fn stream_identity() {
        let base = canonical_header();
        let id = base.stream_id();
        assert_eq!(FrameHeader { seq: 9, ..base }.stream_id(), id);
        assert_ne!(
            FrameHeader {
                session_id: 1,
                ..base
            }
            .stream_id(),
            id
        );
        assert_ne!(FrameHeader { k: 1, ..base }.stream_id(), id);
        assert_ne!(
            FrameHeader {
                block_len: 1,
                ..base
            }
            .stream_id(),
            id
        );
        assert_ne!(
            FrameHeader {
                total_len: 1,
                ..base
            }
            .stream_id(),
            id
        );
        assert_ne!(
            FrameHeader {
                payload_fnv: 1,
                ..base
            }
            .stream_id(),
            id
        );
        for bit in 0..8 {
            let flags = 1u8 << bit;
            let other = FrameHeader { flags, ..base }.stream_id();
            assert_eq!(other == id, flags & CRITICAL_FLAGS == 0);
        }
    }
}
