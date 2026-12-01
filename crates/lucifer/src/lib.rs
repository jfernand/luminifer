//! A sans-io codec for Decimen-style optical file transfer using RaptorQ
//! ([RFC 6330]) instead of Luby-transform codes.
//!
//! Same shape as the `decimen` crate: no-handshake self-describing frames,
//! verification by FNV-1a over the container and SHA-256 over the file, and a
//! sans-io [`Sender`] / [`Receiver`] API. It has its own file container
//! ([`container`]) and depends on no `decimen` code. What changes is the erasure code and therefore the wire format (see
//! [`frame`]): lucifer frames carry RaptorQ's object transmission information
//! and an `(SBN, ESI)` payload id, under their own magic, so the two formats
//! never confuse each other.
//!
//! Why RaptorQ: it is near-MDS. A block of `K` source symbols decodes from any
//! `K` received symbols with ~99% probability, and from `K + 2` with ~99.9999%,
//! regardless of which symbols were lost. Decimen's LT carousel matches that
//! only when the receiver catches a clean systematic sweep; under loss it
//! needs noticeably more frames. The cost is CPU: decoding solves a sparse
//! linear system over GF(256) per block instead of XOR peeling.
//!
//! ```
//! use lucifer::{Event, Receiver, Sender, SenderConfig};
//!
//! let sender = Sender::from_file("hi.txt", "text/plain", b"hello, light",
//!     SenderConfig { session_id: 7, ..Default::default() }).unwrap();
//! let mut rx = Receiver::default();
//! for frame in sender.frames(0) {
//!     if let Event::Completed(r) = rx.receive(&frame) {
//!         assert_eq!(r.file.bytes, b"hello, light");
//!         break;
//!     }
//! }
//! ```
//!
//! [RFC 6330]: https://www.rfc-editor.org/rfc/rfc6330

#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;

pub mod codec;
pub mod container;
pub mod frame;
pub mod hash;
pub mod receiver;
pub mod sender;

pub use codec::BlockState;
pub use container::File;
pub use frame::{FrameHeader, Geometry, Rejection, StreamId};
pub use receiver::{Event, Progress, ReceivedFile, Receiver, ReceiverConfig, TransferError};
pub use sender::{SendError, Sender, SenderConfig};
