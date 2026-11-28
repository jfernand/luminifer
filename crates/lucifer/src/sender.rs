//! Sans-io sender: a container in, an endless random-access stream of frames out.

use alloc::vec::Vec;
use core::fmt;

use decimen::container::{self, PackError, PackOptions};
use decimen::hash::fnv1a;

use crate::codec::{CodecError, Encoder};
use crate::frame::{FrameHeader, HEADER_LEN, MAX_SOURCE_SYMBOLS_PER_BLOCK};

/// Same default frame budget as Decimen: a version-40 QR code at ECC level L.
pub const DEFAULT_FRAME_BYTES: usize = 2953;
/// Default cap on source symbols per block. Smaller blocks decode faster and
/// spread solver work across the transfer; larger ones waste fewer symbols.
pub const DEFAULT_MAX_BLOCK_SYMBOLS: u32 = 8192;

/// Sender parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SenderConfig {
    /// Total bytes per frame, header included. Symbol size is this minus
    /// [`HEADER_LEN`].
    pub frame_bytes: usize,
    /// Fresh random non-zero value per sender start (this crate never draws
    /// randomness).
    pub session_id: u16,
    /// Feature flags; leave at 0.
    pub flags: u8,
    /// Most source symbols per RaptorQ block, 1..=56403.
    pub max_block_symbols: u32,
}

impl Default for SenderConfig {
    fn default() -> Self {
        Self {
            frame_bytes: DEFAULT_FRAME_BYTES,
            session_id: 1,
            flags: 0,
            max_block_symbols: DEFAULT_MAX_BLOCK_SYMBOLS,
        }
    }
}

/// Why a sender could not be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    /// The file could not be packed.
    Pack(PackError),
    /// `frame_bytes` leaves no room for a symbol or exceeds a u16 symbol size,
    /// or `max_block_symbols` is out of range.
    Config,
    /// The payload needs more than 255 source blocks.
    Capacity(CodecError),
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pack(e) => write!(f, "{e}"),
            Self::Config => f.write_str("invalid frame size or block size"),
            Self::Capacity(e) => write!(f, "{e}"),
        }
    }
}

impl core::error::Error for SendError {}

impl From<PackError> for SendError {
    fn from(e: PackError) -> Self {
        Self::Pack(e)
    }
}

/// A ready-to-stream transfer.
pub struct Sender {
    encoder: Encoder,
    header: FrameHeader,
}

impl Sender {
    /// Stream an already-packed container.
    pub fn new(container: &[u8], config: SenderConfig) -> Result<Self, SendError> {
        let symbol_size = config
            .frame_bytes
            .checked_sub(HEADER_LEN)
            .filter(|&t| t > 0)
            .and_then(|t| u16::try_from(t).ok())
            .ok_or(SendError::Config)?;
        if !(1..=MAX_SOURCE_SYMBOLS_PER_BLOCK).contains(&config.max_block_symbols) {
            return Err(SendError::Config);
        }
        let encoder = Encoder::new(container, symbol_size, config.max_block_symbols).map_err(
            |e| match e {
                CodecError::Empty => SendError::Pack(PackError::Empty),
                e => SendError::Capacity(e),
            },
        )?;
        let header = FrameHeader {
            flags: config.flags,
            session_id: config.session_id,
            payload_fnv: fnv1a(container),
            geometry: encoder.geometry(),
            sbn: 0,
            esi: 0,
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

    /// Bytes in every frame.
    pub fn frame_len(&self) -> usize {
        self.header.frame_len()
    }

    /// Header template.
    pub fn header(&self) -> &FrameHeader {
        &self.header
    }

    /// Kt: source symbols in the whole object. A loss-free receiver completes
    /// after exactly this many frames.
    pub fn total_symbols(&self) -> u32 {
        self.header.geometry.total_symbols()
    }

    /// Positions in one systematic sweep. Unlike Decimen there is no cycle: an
    /// exported animation of `n` frames carries the file to a camera that
    /// catches any `Kt + small` of them, so pick `n` with margin for loss.
    pub fn sweep_length(&self) -> u32 {
        self.encoder.sweep_length()
    }

    /// Write frame `seq` into `out`, returning its length.
    ///
    /// # Panics
    ///
    /// If `out` is shorter than [`Self::frame_len`].
    pub fn write_frame(&self, seq: u32, out: &mut [u8]) -> usize {
        let (sbn, esi) = self.encoder.payload_id(seq);
        let len = self.frame_len();
        out[..HEADER_LEN].copy_from_slice(
            &FrameHeader {
                sbn,
                esi,
                ..self.header
            }
            .to_bytes(),
        );
        self.encoder
            .encode_into(sbn, esi, &mut out[HEADER_LEN..len]);
        len
    }

    /// Frame `seq` as a new vector.
    pub fn frame(&self, seq: u32) -> Vec<u8> {
        let mut out = alloc::vec![0; self.frame_len()];
        self.write_frame(seq, &mut out);
        out
    }

    /// Endless frames from `start`.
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
