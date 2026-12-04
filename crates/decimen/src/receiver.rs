//! Sans-io receiver: feed it every decoded QR payload, get back events.
//!
//! The receiver locks onto a stream mid-flight with no handshake. A frame whose
//! [`StreamId`] differs from the current one (a restarted sender, a different
//! screen) starts a fresh transfer automatically. When the payload is complete
//! the receiver checks the header's FNV-1a, unpacks the container and verifies
//! SHA-256 before reporting [`Event::Completed`]; nothing unverified is ever
//! handed out.
//!
//! UI guidance from upstream that an adapter should keep:
//!
//! - [`Event::Rejected`] with a [`Rejection`] that [`speaks`](Rejection::speaks)
//!   should be shown (and may latch until the next accepted frame); silent
//!   rejections must not be, since the camera sees every QR code in view.
//! - Show progress as [`Progress::useful_frames`] over `k`, not solved blocks:
//!   peeling solves blocks in a hockey stick near the end.

use core::fmt;

use crate::container::{self, File, MAX_CONTAINER_BYTES, UnpackError};
use crate::codec::{Decoder, FountainError};
use crate::frame::{self, FrameHeader, Rejection, StreamId};
use crate::hash::fnv1a;

/// Receiver limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceiverConfig {
    /// Largest container (`totalLen`) the receiver will allocate for. Frames
    /// are attacker-controlled; this bounds memory.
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
    /// Source blocks needed.
    pub k: u16,
    /// Blocks solved so far.
    pub solved_blocks: usize,
    /// Distinct sequence numbers received.
    pub frames_new: u64,
    /// Repeated sequence numbers received.
    pub frames_dup: u64,
    /// New sequence numbers that carried no new information.
    pub frames_redundant: u64,
    /// Lowest sequence number seen in this stream.
    pub min_seq: u32,
    /// Highest sequence number seen in this stream.
    pub max_seq: u32,
}

impl Progress {
    /// Frames that carried information: the honest numerator for a progress
    /// bar over `k`.
    pub fn useful_frames(&self) -> u64 {
        self.frames_new - self.frames_redundant
    }
}

/// A verified, received file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedFile {
    /// The file, SHA-256 verified.
    pub file: File,
    /// Final transfer statistics.
    pub progress: Progress,
}

/// Why a transfer failed after its frames were accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferError {
    /// `k`, `blockLen` and `totalLen` are mutually inconsistent.
    Geometry(FountainError),
    /// `totalLen` exceeds [`ReceiverConfig::max_container_bytes`].
    TooLarge {
        /// Declared container length.
        total_len: u32,
    },
    /// Recovered container does not match the header's FNV-1a.
    ChecksumMismatch,
    /// Recovered container is invalid.
    Container(UnpackError),
    /// File bytes do not match the container's SHA-256.
    Sha256Mismatch,
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Geometry(e) => write!(f, "inconsistent stream: {e}"),
            Self::TooLarge { total_len } => write!(
                f,
                "stream declares {total_len} bytes, over the receiver limit"
            ),
            Self::ChecksumMismatch => f.write_str("recovered payload fails its FNV-1a check"),
            Self::Container(e) => write!(f, "{e}"),
            Self::Sha256Mismatch => f.write_str("SHA-256 verification failed"),
        }
    }
}

impl core::error::Error for TransferError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Geometry(e) => Some(e),
            Self::Container(e) => Some(e),
            _ => None,
        }
    }
}

/// What a frame did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The frame was not usable. Show it only if [`Rejection::speaks`].
    Rejected(Rejection),
    /// The frame was accepted into the current stream.
    Accepted {
        /// This frame started a new stream (replacing any previous one).
        new_stream: bool,
        /// Progress after this frame.
        progress: Progress,
    },
    /// The transfer completed and verified. Frames from the same stream are
    /// reported as [`Event::StreamFinished`] from now on.
    Completed(ReceivedFile),
    /// The transfer failed. Frames from the same stream are reported as
    /// [`Event::StreamFinished`] from now on; a different stream starts fresh.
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
        min_seq: u32,
        max_seq: u32,
    },
    Finished {
        id: StreamId,
        /// The final block map, for a completed stream.
        blocks: Option<alloc::vec::Vec<crate::codec::BlockState>>,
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

    /// The stream currently being received, if any.
    pub fn current_stream(&self) -> Option<StreamId> {
        match &self.state {
            State::Receiving { id, .. } => Some(*id),
            _ => None,
        }
    }

    /// Progress of the stream currently being received, if any.
    pub fn progress(&self) -> Option<Progress> {
        match &self.state {
            State::Receiving {
                id,
                decoder,
                min_seq,
                max_seq,
            } => Some(progress(*id, decoder, *min_seq, *max_seq)),
            _ => None,
        }
    }

    /// What is known about each source block of the stream being received,
    /// or, after a stream completes, its final map: for drawing the transfer.
    /// `None` when idle or after a failure.
    pub fn block_states(&self) -> Option<alloc::vec::Vec<crate::codec::BlockState>> {
        match &self.state {
            State::Receiving { decoder, .. } => Some(decoder.block_states()),
            State::Finished { blocks, .. } => blocks.clone(),
            State::Idle => None,
        }
    }

    /// Feed one decoded QR payload.
    ///
    /// Completion does the CPU work of gzip inflation and SHA-256 on the
    /// calling thread; adapters that care should call this off their UI thread.
    pub fn receive(&mut self, bytes: &[u8]) -> Event {
        match frame::parse(bytes) {
            Ok(f) => self.accept(&f.header, f.block),
            Err(r) => Event::Rejected(r),
        }
    }

    fn accept(&mut self, header: &FrameHeader, block: &[u8]) -> Event {
        let id = header.stream_id();
        let new_stream = match &self.state {
            State::Receiving { id: cur, .. } => *cur != id,
            State::Finished { id: cur, .. } if *cur == id => return Event::StreamFinished,
            _ => true,
        };
        if new_stream {
            if header.total_len > self.config.max_container_bytes {
                return self.fail(
                    id,
                    TransferError::TooLarge {
                        total_len: header.total_len,
                    },
                );
            }
            match Decoder::new(
                header.k,
                header.block_len,
                header.session_id,
                header.total_len,
            ) {
                Ok(decoder) => {
                    self.state = State::Receiving {
                        id,
                        decoder,
                        min_seq: header.seq,
                        max_seq: header.seq,
                    };
                }
                Err(e) => return self.fail(id, TransferError::Geometry(e)),
            }
        }
        let State::Receiving {
            decoder,
            min_seq,
            max_seq,
            ..
        } = &mut self.state
        else {
            unreachable!("state set above")
        };
        *min_seq = (*min_seq).min(header.seq);
        *max_seq = (*max_seq).max(header.seq);
        decoder.add(header.seq, block);
        let progress = progress(id, decoder, *min_seq, *max_seq);
        if !decoder.is_complete() {
            return Event::Accepted {
                new_stream,
                progress,
            };
        }

        let final_blocks = decoder.block_states();
        let payload = decoder.payload().expect("complete");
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

fn progress(stream: StreamId, d: &Decoder, min_seq: u32, max_seq: u32) -> Progress {
    Progress {
        stream,
        k: d.num_blocks(),
        solved_blocks: d.solved_count(),
        frames_new: d.new_frames(),
        frames_dup: d.duplicate_frames(),
        frames_redundant: d.redundant_frames(),
        min_seq,
        max_seq,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Sender, SenderConfig};
    use alloc::vec::Vec;

    fn sender(session_id: u16, body: &[u8]) -> Sender {
        Sender::from_file(
            "f.bin",
            "application/octet-stream",
            body,
            SenderConfig {
                frame_bytes: 500,
                session_id,
                flags: 0,
            },
        )
        .unwrap()
    }

    fn noise(n: usize) -> Vec<u8> {
        let mut r = crate::hash::SplitMix32::new(3);
        (0..n).map(|_| r.next() as u8).collect()
    }

    #[test]
    fn restart_switches_streams_and_finished_streams_stay_quiet() {
        let body = noise(5000);
        let (a, b) = (sender(1, &body), sender(2, &body));
        let mut rx = Receiver::default();
        assert!(matches!(
            rx.receive(&a.frame(0)),
            Event::Accepted {
                new_stream: true,
                ..
            }
        ));
        assert!(matches!(
            rx.receive(&a.frame(1)),
            Event::Accepted {
                new_stream: false,
                ..
            }
        ));
        assert!(matches!(
            rx.receive(&b.frame(0)),
            Event::Accepted {
                new_stream: true,
                ..
            }
        ));
        let mut done = None;
        for seq in 1.. {
            if let Event::Completed(f) = rx.receive(&b.frame(seq)) {
                done = Some(f);
                break;
            }
        }
        assert_eq!(done.unwrap().file.bytes, body);
        assert_eq!(rx.receive(&b.frame(0)), Event::StreamFinished);
        assert!(matches!(
            rx.receive(&a.frame(2)),
            Event::Accepted {
                new_stream: true,
                ..
            }
        ));
    }

    #[test]
    fn ignorable_flag_flip_keeps_the_stream() {
        let s = sender(9, &noise(5000));
        let mut rx = Receiver::default();
        rx.receive(&s.frame(0));
        let mut f = s.frame(1);
        f[3] |= 0x80;
        assert!(matches!(
            rx.receive(&f),
            Event::Accepted {
                new_stream: false,
                ..
            }
        ));
    }

    #[test]
    fn rejections_and_corruption() {
        let mut rx = Receiver::default();
        assert_eq!(rx.receive(b"hello"), Event::Rejected(Rejection::Foreign));
        let s = sender(4, &noise(3000));
        // Corrupt one systematic block: FNV must catch it.
        let mut failed = None;
        for seq in 0.. {
            let mut f = s.frame(seq);
            if seq == 2 {
                f[40] ^= 1;
            }
            match rx.receive(&f) {
                Event::Failed { error, .. } => {
                    failed = Some(error);
                    break;
                }
                Event::Completed(_) => panic!("corruption went unnoticed"),
                _ => {}
            }
        }
        assert_eq!(failed, Some(TransferError::ChecksumMismatch));
        assert_eq!(rx.receive(&s.frame(0)), Event::StreamFinished);
    }

    #[test]
    fn hostile_geometry_is_refused_before_allocating() {
        let h = FrameHeader {
            flags: 0,
            session_id: 1,
            seq: 0,
            k: 0xffff,
            block_len: 4,
            total_len: u32::MAX,
            payload_fnv: 0,
        };
        let f = frame::encode(&h, &[0; 4]).unwrap();
        let mut rx = Receiver::default();
        assert!(matches!(
            rx.receive(&f),
            Event::Failed {
                error: TransferError::TooLarge { .. },
                ..
            }
        ));
        let h = FrameHeader {
            total_len: 100,
            ..h
        };
        let f = frame::encode(&h, &[0; 4]).unwrap();
        assert!(matches!(
            rx.receive(&f),
            Event::Failed {
                error: TransferError::Geometry(_),
                ..
            }
        ));
    }
}
