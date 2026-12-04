//! Sans-io sender: turns a container into an endless, random-access stream of
//! wire frames.
//!
//! The sender holds no clock and no cursor. Frame `seq` is a pure function of
//! the payload, the config and `seq`, so an adapter is free to pace frames,
//! tile several on screen at once (just hand out consecutive `seq`s), render
//! ahead on worker threads, or export a looping animation of
//! [`Sender::cycle_length`] frames.

use alloc::vec::Vec;
use core::fmt;

use crate::container::{self, PackError, PackOptions};
use crate::codec::{self, cycle_length, Encoder, FountainError};
use crate::frame::{FrameHeader, HEADER_LEN, MAX_SOURCE_BLOCKS};
use crate::hash::fnv1a;

/// Upstream's default frame size: the byte capacity of a version-40 QR code at
/// error-correction level L.
pub const DEFAULT_FRAME_BYTES: usize = 2953;
/// Frame sizes upstream's sender offers.
pub const FRAME_BYTES_OPTIONS: [usize; 6] = [500, 1000, 1465, 1850, 2331, 2953];

/// Sender parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SenderConfig {
    /// Total bytes per frame, header included. The block length is this minus
    /// [`HEADER_LEN`].
    pub frame_bytes: usize,
    /// Session id. Pick a fresh random non-zero value per sender start: a
    /// receiver treats a new id as a new transfer. This crate never draws
    /// randomness itself.
    pub session_id: u16,
    /// Feature flags. Leave at 0; no flags are defined for sending yet.
    pub flags: u8,
}

impl Default for SenderConfig {
    fn default() -> Self {
        Self {
            frame_bytes: DEFAULT_FRAME_BYTES,
            session_id: 1,
            flags: 0,
        }
    }
}

/// Why a sender could not be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    /// The file could not be packed.
    Pack(PackError),
    /// `frame_bytes` leaves no room for a block, or exceeds a u16 block length.
    FrameSize,
    /// The payload needs more than 65535 blocks at this frame size.
    Capacity {
        /// Blocks needed at the configured frame size.
        needed: usize,
        /// The smallest `frame_bytes` that would fit.
        minimum_frame_bytes: usize,
    },
    /// The container is larger than a u32 length.
    TooLarge,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pack(e) => write!(f, "{e}"),
            Self::FrameSize => write!(
                f,
                "frame size must be between {} and {}",
                HEADER_LEN + 1,
                HEADER_LEN + 0xffff
            ),
            Self::Capacity {
                needed,
                minimum_frame_bytes,
            } => write!(
                f,
                "payload needs {needed} blocks (max {MAX_SOURCE_BLOCKS}); use at least {minimum_frame_bytes} bytes per frame"
            ),
            Self::TooLarge => f.write_str("container too large"),
        }
    }
}

impl core::error::Error for SendError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Pack(e) => Some(e),
            _ => None,
        }
    }
}

impl From<PackError> for SendError {
    fn from(e: PackError) -> Self {
        Self::Pack(e)
    }
}

/// The smallest frame size that can carry `payload_bytes` in one stream.
pub fn minimum_frame_bytes(payload_bytes: usize) -> usize {
    payload_bytes.div_ceil(MAX_SOURCE_BLOCKS).max(1) + HEADER_LEN
}

/// A ready-to-stream transfer.
#[derive(Clone)]
pub struct Sender {
    encoder: Encoder,
    header: FrameHeader,
}

impl Sender {
    /// Stream an already-packed container (see [`container::pack`]).
    pub fn new(container: &[u8], config: SenderConfig) -> Result<Self, SendError> {
        let block_len = config
            .frame_bytes
            .checked_sub(HEADER_LEN)
            .filter(|&b| b > 0)
            .and_then(|b| u16::try_from(b).ok())
            .ok_or(SendError::FrameSize)?;
        let total_len = u32::try_from(container.len()).map_err(|_| SendError::TooLarge)?;
        let encoder =
            Encoder::new(container, block_len, config.session_id).map_err(|e| match e {
                FountainError::TooManyBlocks { needed } => SendError::Capacity {
                    needed,
                    minimum_frame_bytes: minimum_frame_bytes(container.len()),
                },
                _ => SendError::FrameSize,
            })?;
        let header = FrameHeader {
            flags: config.flags,
            session_id: config.session_id,
            seq: 0,
            k: encoder.k(),
            block_len,
            total_len,
            payload_fnv: fnv1a(container),
        };
        Ok(Self { encoder, header })
    }

    /// Pack a file with default options and stream it.
    pub fn from_file(
        name: &str,
        media_type: &str,
        bytes: impl AsRef<[u8]>,
        config: SenderConfig,
    ) -> Result<Self, SendError> {
        let packed = container::pack(name, media_type, bytes.as_ref(), PackOptions::default())?;
        Self::new(&packed.container, config)
    }

    /// Pack a text snippet with default options and stream it.
    pub fn from_snippet(text: &str, config: SenderConfig) -> Result<Self, SendError> {
        let packed = container::pack_snippet(text, PackOptions::default())?;
        Self::new(&packed.container, config)
    }

    /// Bytes in every frame this sender emits.
    pub fn frame_len(&self) -> usize {
        self.header.frame_len()
    }

    /// Header template (with `seq` = 0).
    pub fn header(&self) -> &FrameHeader {
        &self.header
    }

    /// Source block count.
    pub fn k(&self) -> u16 {
        self.header.k
    }

    /// Frames per carousel cycle. An animation of this many consecutive frames,
    /// looped, carries the whole file.
    pub fn cycle_length(&self) -> u32 {
        cycle_length(self.header.k)
    }

    /// Write frame `seq` into `out`, returning its length ([`Self::frame_len`]).
    ///
    /// # Panics
    ///
    /// If `out` is shorter than [`Self::frame_len`].
    pub fn write_frame(&self, seq: u32, out: &mut [u8]) -> usize {
        let len = self.frame_len();
        let out = &mut out[..len];
        out[..HEADER_LEN].copy_from_slice(&FrameHeader { seq, ..self.header }.to_bytes());
        self.encoder.encode_into(seq, &mut out[HEADER_LEN..]);
        len
    }

    /// Frame `seq` as a new vector.
    pub fn frame(&self, seq: u32) -> Vec<u8> {
        let mut out = alloc::vec![0; self.frame_len()];
        self.write_frame(seq, &mut out);
        out
    }

    /// Endless frames starting at `start`, wrapping at `u32::MAX`.
    pub fn frames(&self, start: u32) -> impl Iterator<Item = Vec<u8>> + '_ {
        let mut seq = start;
        core::iter::repeat_with(move || {
            let f = self.frame(seq);
            seq = seq.wrapping_add(1);
            f
        })
    }
}

impl fmt::Debug for Sender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sender")
            .field("header", &self.header)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_fill_their_budget_and_parse() {
        let s = Sender::from_file("x.bin", "", [7u8; 10_000], SenderConfig::default()).unwrap();
        for seq in [0, 1, 5, 1000] {
            let f = s.frame(seq);
            assert_eq!(f.len(), DEFAULT_FRAME_BYTES);
            let p = crate::frame::parse(&f).unwrap();
            assert_eq!(p.header.seq, seq);
        }
    }

    #[test]
    fn capacity_and_frame_size_errors() {
        let big = alloc::vec![0u8; 40 * 1024 * 1024];
        let packed = container::pack("a", "video/mp4", &big, PackOptions::default()).unwrap();
        match Sender::new(
            &packed.container,
            SenderConfig {
                frame_bytes: 500,
                ..Default::default()
            },
        ) {
            Err(SendError::Capacity {
                minimum_frame_bytes,
                ..
            }) => {
                assert!(
                    Sender::new(
                        &packed.container,
                        SenderConfig {
                            frame_bytes: minimum_frame_bytes,
                            ..Default::default()
                        }
                    )
                    .is_ok()
                );
            }
            other => panic!("{other:?}"),
        }
        for frame_bytes in [0, HEADER_LEN, HEADER_LEN + 0x10000] {
            assert_eq!(
                Sender::new(
                    b"x",
                    SenderConfig {
                        frame_bytes,
                        ..Default::default()
                    }
                )
                .err(),
                Some(SendError::FrameSize)
            );
        }
    }
}
