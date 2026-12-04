//! Sans-io receiver. The same contract as the `decimen` crate's receiver: feed decoded QR
//! payloads, get events; nothing unverified (FNV-1a, then SHA-256) is handed
//! out, and a frame from a different stream starts a fresh transfer.

use core::fmt;
use crate::codec;
use crate::container::{self, File, MAX_CONTAINER_BYTES, UnpackError};
use crate::hash::fnv1a;

use crate::codec::Decoder;
use crate::frame::{self, FrameHeader, Rejection, StreamId};

/// Receiver limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceiverConfig {
    /// Largest container (`F`) the receiver will allocate for.
    pub max_container_bytes: u32,
}

impl Default for ReceiverConfig {
    fn default() -> Self {
        Self {
            max_container_bytes: MAX_CONTAINER_BYTES as u32,
        }
    }
}

/// Transfer progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// The stream being received.
    pub stream: StreamId,
    /// Kt: symbols a loss-free receiver needs.
    pub symbols_needed: u32,
    /// Source blocks recovered.
    pub blocks_done: usize,
    /// Distinct symbols received.
    pub frames_new: u64,
    /// Repeated symbols received.
    pub frames_dup: u64,
    /// New symbols for already-recovered blocks.
    pub frames_redundant: u64,
}

impl Progress {
    /// Symbols that carried information. With RaptorQ this tracks real
    /// progress closely: completion lands at `symbols_needed` plus a handful.
    pub fn useful_frames(&self) -> u64 {
        self.frames_new - self.frames_redundant
    }
}

/// A verified, received file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedFile {
    /// The file, SHA-256 verified.
    pub file: File,
    /// Final statistics.
    pub progress: Progress,
}

/// Why a transfer failed after its frames were accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferError {
    /// `F` exceeds [`ReceiverConfig::max_container_bytes`].
    TooLarge {
        /// Declared container length.
        transfer_length: u32,
    },
    /// Recovered container fails the header's FNV-1a.
    ChecksumMismatch,
    /// Recovered container is invalid.
    Container(UnpackError),
    /// File bytes fail the container's SHA-256.
    Sha256Mismatch,
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { transfer_length } => {
                write!(f, "stream declares {transfer_length} bytes, over the limit")
            }
            Self::ChecksumMismatch => f.write_str("recovered payload fails its FNV-1a check"),
            Self::Container(e) => write!(f, "{e}"),
            Self::Sha256Mismatch => f.write_str("SHA-256 verification failed"),
        }
    }
}

impl core::error::Error for TransferError {}

/// What a frame did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Not usable; show only if [`Rejection::speaks`].
    Rejected(Rejection),
    /// Accepted into the current stream.
    Accepted {
        /// This frame started a new stream.
        new_stream: bool,
        /// Progress after this frame.
        progress: Progress,
    },
    /// Completed and verified.
    Completed(ReceivedFile),
    /// Failed; further frames of this stream report [`Event::StreamFinished`].
    Failed {
        /// The stream that failed.
        stream: StreamId,
        /// Why.
        error: TransferError,
    },
    /// The frame belongs to a stream that already completed or failed.
    StreamFinished,
}

#[derive(Debug)]
enum State {
    Idle,
    Receiving {
        id: StreamId,
        decoder: Decoder,
    },
    Finished {
        id: StreamId,
        /// Final symbol map and repair count, for a completed stream.
        blocks: Option<(alloc::vec::Vec<codec::BlockState>, u64)>,
    },
}

/// The receive state machine.
#[derive(Debug)]
pub struct Receiver {
    config: ReceiverConfig,
    state: State,
}

impl Default for Receiver {
    fn default() -> Self {
        Self::new(ReceiverConfig::default())
    }
}

impl Receiver {
    /// A receiver waiting for its first frame.
    pub fn new(config: ReceiverConfig) -> Self {
        Self {
            config,
            state: State::Idle,
        }
    }

    /// Drop any stream in progress or finished.
    pub fn reset(&mut self) {
        self.state = State::Idle;
    }

    /// Progress of the stream being received, if any.
    pub fn progress(&self) -> Option<Progress> {
        match &self.state {
            State::Receiving { id, decoder } => Some(progress(*id, decoder)),
            _ => None,
        }
    }

    /// What is known about each source symbol of the stream being received,
    /// or the final map of one that completed (see [`Decoder::symbol_states`]).
    /// `None` when idle or after a failure.
    pub fn symbol_states(&self) -> Option<alloc::vec::Vec<codec::BlockState>> {
        match &self.state {
            State::Receiving { decoder, .. } => Some(decoder.symbol_states()),
            State::Finished { blocks, .. } => blocks.as_ref().map(|(s, _)| s.clone()),
            State::Idle => None,
        }
    }

    /// Distinct repair symbols received in the stream in progress.
    pub fn repair_symbols(&self) -> Option<u64> {
        match &self.state {
            State::Receiving { decoder, .. } => Some(decoder.repair_symbols()),
            State::Finished { blocks, .. } => blocks.as_ref().map(|(_, r)| *r),
            State::Idle => None,
        }
    }

    /// Feed one decoded QR payload. Block solves, inflate and SHA-256 run on the
    /// calling thread.
    pub fn receive(&mut self, bytes: &[u8]) -> Event {
        match frame::parse(bytes) {
            Ok(f) => self.accept(&f.header, f.symbol),
            Err(r) => Event::Rejected(r),
        }
    }

    fn accept(&mut self, header: &FrameHeader, symbol: &[u8]) -> Event {
        let id = header.stream_id();
        let new_stream = match &self.state {
            State::Receiving { id: cur, .. } => *cur != id,
            State::Finished { id: cur, .. } if *cur == id => return Event::StreamFinished,
            _ => true,
        };
        if new_stream {
            let transfer_length = header.geometry.transfer_length;
            if transfer_length > self.config.max_container_bytes {
                return self.fail(id, TransferError::TooLarge { transfer_length });
            }
            let decoder = Decoder::new(header.geometry).expect("classify validated the geometry");
            self.state = State::Receiving { id, decoder };
        }
        let State::Receiving { decoder, .. } = &mut self.state else {
            unreachable!("state set above")
        };
        decoder.add(header.sbn, header.esi, symbol);
        let progress = progress(id, decoder);
        let Some(payload) = decoder.payload() else {
            return Event::Accepted {
                new_stream,
                progress,
            };
        };
        let final_blocks = (decoder.symbol_states(), decoder.repair_symbols());

        let result = if fnv1a(payload) != header.payload_fnv {
            Err(TransferError::ChecksumMismatch)
        } else {
            container::unpack(payload)
                .map_err(TransferError::Container)
                .and_then(|file| {
                    if file.verify() {
                        Ok(file)
                    } else {
                        Err(TransferError::Sha256Mismatch)
                    }
                })
        };
        match result {
            Ok(file) => {
                self.state = State::Finished {
                    id,
                    blocks: Some(final_blocks),
                };
                Event::Completed(ReceivedFile { file, progress })
            }
            Err(error) => self.fail(id, error),
        }
    }

    fn fail(&mut self, stream: StreamId, error: TransferError) -> Event {
        self.state = State::Finished {
            id: stream,
            blocks: None,
        };
        Event::Failed { stream, error }
    }
}

fn progress(stream: StreamId, d: &Decoder) -> Progress {
    Progress {
        stream,
        symbols_needed: d.geometry().total_symbols(),
        blocks_done: d.blocks_done(),
        frames_new: d.frames_new(),
        frames_dup: d.frames_dup(),
        frames_redundant: d.frames_redundant(),
    }
}
