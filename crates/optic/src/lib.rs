//! QR adapter for the `decimen` and `luminifer` codecs.
//!
//! The codecs are sans-io: they turn files into frame bytes and frame bytes
//! back into files. `optic` is the next layer out. It turns frames into QR
//! symbols and greyscale images ([`Transmitter`]), and finds and decodes QR
//! codes in greyscale images, routing each frame to the right codec by its
//! magic ([`Scanner`]).
//!
//! It still does no I/O of its own: it never opens a camera or a window, and
//! never sleeps. A display adapter shows [`Transmitter::image`] at its frame
//! rate; a camera adapter hands each captured frame's luminance to
//! [`Scanner::scan`]. The `optic` binary (feature `image`) does both through
//! PNG files.
//!
//! ```
//! use optic::{Layout, QrConfig, Scanner, Transmitter};
//!
//! let sender = luminifer::Sender::from_file("hi.txt", "text/plain", b"hello, light",
//!     luminifer::SenderConfig { frame_bytes: 200, session_id: 3, ..Default::default() }).unwrap();
//! let mut tx = Transmitter::new(sender, QrConfig::default(), Layout::default(), 1).unwrap();
//! let mut rx = Scanner::new();
//! let file = (0..).find_map(|tick| {
//!     let image = tx.image(tick).unwrap();
//!     rx.scan_image(&image).into_iter().find_map(|e| e.file())
//! }).unwrap();
//! assert_eq!(file.bytes, b"hello, light");
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod args;
#[cfg(feature = "image")]
pub mod image_io;
pub mod link;
pub mod qr;
pub mod raster;
pub mod source;

pub use link::{
    AnyEvent, BlockMap, BlockState, Codec, File, FrameSource, LinkError, Scanner, Transmitter,
    codec_of,
};
pub use qr::{Mask, QrConfig, Symbol, version_for};
pub use qrcode::{EcLevel, Version, canvas::MaskPattern};
pub use raster::{Detection, GrayImage, Layout, detect, render, scan, scan_image};
pub use source::{AnySender, CodecChoice};
