//! Sans-io codec for the [Decimen optical transfer] wire format.
//!
//! A Rust port of the protocol code of Decimen Optical Transfer by Evan
//! Crawley (Bash Alarmist): `shared/protocol.ts` and `shared/fountain.ts` at
//! v0.5.3 (commit `5301fc2`). The design is theirs. Licensed, like upstream,
//! AGPL-3.0-or-later; `NOTICE` carries upstream's notice, including portions
//! contributed under the MIT license by Steve Dakh.
//!
//! Decimen moves a file from one device to another over a screen-to-camera
//! link: the sender displays an endless stream of QR codes, the receiver
//! points a camera at them and rebuilds the file. There is no back-channel, so
//! the stream is fountain-coded: any ~K distinct frames, in any order,
//! reconstruct a K-block payload.
//!
//! This crate is the protocol only. It never touches a camera, a screen, a
//! clock, a random number generator or a QR symbol: bytes go in, bytes and
//! events come out. QR rendering, QR detection, timing and I/O belong in
//! adapters built on top of it.
//!
//! # Layers
//!
//! | module | what it is |
//! |---|---|
//! | [`container`] | `DCF2` file container: name, media type, optional gzip, SHA-256 |
//! | [`fountain`] | systematic-carousel LT code: [`fountain::Encoder`] / [`fountain::Decoder`] |
//! | [`frame`] | 22-byte self-describing frame header (wire v3), classification, stream identity |
//! | [`sender`] / [`receiver`] | sans-io state machines that tie the layers together |
//!
//! # Example
//!
//! ```
//! use decimen::{Sender, SenderConfig, Receiver, ReceiverConfig, Event};
//!
//! // The caller supplies the session id: this crate never draws randomness.
//! let sender = Sender::from_file(
//!     "hello.txt", "text/plain", b"hello, light".to_vec(),
//!     SenderConfig { session_id: 0x1234, ..SenderConfig::default() },
//! ).unwrap();
//!
//! let mut receiver = Receiver::new(ReceiverConfig::default());
//! let mut buf = vec![0; sender.frame_len()];
//! for seq in 0.. {
//!     sender.write_frame(seq, &mut buf);
//!     // ... display `buf` as a QR code; camera decodes it ...
//!     if let Event::Completed(received) = receiver.receive(&buf) {
//!         assert_eq!(received.file.bytes, b"hello, light");
//!         assert_eq!(received.file.name, "hello.txt");
//!         break;
//!     }
//! }
//! ```
//!
//! [Decimen optical transfer]: https://github.com/bashalarmistalt/decimen-optical-transfer

#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;

pub mod container;
pub mod fountain;
pub mod frame;
pub mod hash;
pub mod receiver;
pub mod sender;

pub use container::{Compression, File, PackOptions, Packed};
pub use frame::{FrameHeader, Rejection, StreamId};
pub use receiver::{Event, Progress, ReceivedFile, Receiver, ReceiverConfig, TransferError};
pub use sender::{SendError, Sender, SenderConfig};
