//! The two ends of an optical link, for either codec.

use qrcode::Version;

use crate::qr::{QrConfig, QrError, Symbol, version_for};
use crate::raster::{GrayImage, Layout, render, scan};

/// Anything that produces wire frames by sequence number.
pub trait FrameSource {
    /// Bytes in every frame.
    fn frame_len(&self) -> usize;
    /// Write frame `seq` into `out`, returning its length.
    fn write_frame(&self, seq: u32, out: &mut [u8]) -> usize;
}

#[cfg(feature = "decimen")]
impl FrameSource for decimen::Sender {
    fn frame_len(&self) -> usize {
        decimen::Sender::frame_len(self)
    }
    fn write_frame(&self, seq: u32, out: &mut [u8]) -> usize {
        decimen::Sender::write_frame(self, seq, out)
    }
}

impl FrameSource for luminifer::Sender {
    fn frame_len(&self) -> usize {
        luminifer::Sender::frame_len(self)
    }
    fn write_frame(&self, seq: u32, out: &mut [u8]) -> usize {
        luminifer::Sender::write_frame(self, seq, out)
    }
}

/// Why a transmitter could not be built.
#[derive(Debug)]
pub enum LinkError {
    /// The frame is larger than a version-40 symbol holds at this ECC level.
    FrameTooLarge {
        /// Frame length.
        frame_len: usize,
    },
    /// The QR encoder failed.
    Qr(QrError),
}

impl core::fmt::Display for LinkError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::FrameTooLarge { frame_len } => {
                write!(f, "{frame_len}-byte frames do not fit in one QR symbol")
            }
            Self::Qr(e) => write!(f, "QR encoding failed: {e}"),
        }
    }
}

impl std::error::Error for LinkError {}

/// Sender side: turns a [`FrameSource`] into images of one or more QR codes.
///
/// The QR version is fixed from the frame length when the transmitter is
/// built, so every symbol in the stream has the same size and a display never
/// has to re-layout mid-stream. Each image carries `codes_per_image`
/// consecutive sequence numbers.
pub struct Transmitter<S> {
    source: S,
    version: Version,
    qr: QrConfig,
    layout: Layout,
    codes_per_image: usize,
    buf: Vec<u8>,
}

impl<S: FrameSource> Transmitter<S> {
    /// A transmitter showing `codes_per_image` codes per image (at least 1).
    pub fn new(
        source: S,
        qr: QrConfig,
        layout: Layout,
        codes_per_image: usize,
    ) -> Result<Self, LinkError> {
        let frame_len = source.frame_len();
        let version =
            version_for(frame_len, qr.ec_level).ok_or(LinkError::FrameTooLarge { frame_len })?;
        Ok(Self {
            buf: vec![0; frame_len],
            source,
            version,
            qr,
            layout,
            codes_per_image: codes_per_image.max(1),
        })
    }

    /// The QR version every symbol uses.
    pub fn version(&self) -> Version {
        self.version
    }

    /// QR codes in each image.
    pub fn codes_per_image(&self) -> usize {
        self.codes_per_image
    }

    /// The frame source.
    pub fn source(&self) -> &S {
        &self.source
    }

    /// Image size in pixels.
    pub fn image_px(&self) -> (usize, usize) {
        self.layout
            .canvas_px(self.codes_per_image, self.version.width() as usize)
    }

    /// The symbol for frame `seq`.
    pub fn symbol(&mut self, seq: u32) -> Result<Symbol, LinkError> {
        let n = self.source.write_frame(seq, &mut self.buf);
        Symbol::encode(&self.buf[..n], self.version, &self.qr).map_err(LinkError::Qr)
    }

    /// Image number `tick`: frames `tick * n .. tick * n + n` for `n` codes per image.
    pub fn image(&mut self, tick: u32) -> Result<GrayImage, LinkError> {
        let n = self.codes_per_image as u32;
        let symbols = (0..n)
            .map(|i| self.symbol(tick.wrapping_mul(n).wrapping_add(i)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(render(&symbols, &self.layout))
    }
}

/// Which codec a frame belongs to, by its magic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// `0xD1 0xC3` (and Decimen's legacy markers), or anything unrecognised.
    Decimen,
    /// `0xD1 0x4C`.
    Luminifer,
}

/// Route a frame. Unrecognised bytes go to Decimen, whose receiver rejects
/// them as `Foreign`, silently.
pub fn codec_of(frame: &[u8]) -> Codec {
    if frame.len() >= 2 && frame[0] == 0xd1 && frame[1] == 0x4c {
        Codec::Luminifer
    } else {
        Codec::Decimen
    }
}

/// An event from either receiver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnyEvent {
    /// From the Decimen receiver.
    #[cfg(feature = "decimen")]
    Decimen(decimen::Event),
    /// From the luminifer receiver.
    Luminifer(luminifer::Event),
}

impl AnyEvent {
    /// The verified file, if this event completed a transfer.
    pub fn file(&self) -> Option<File> {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(decimen::Event::Completed(r)) => Some(File::from(&r.file)),
            Self::Luminifer(luminifer::Event::Completed(r)) => Some(File::from(&r.file)),
            _ => None,
        }
    }

    /// A message the user should see, if any (rejections that speak, and
    /// failed transfers).
    pub fn message(&self) -> Option<String> {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(decimen::Event::Rejected(r)) => r.message(),
            Self::Luminifer(luminifer::Event::Rejected(r)) => r.message(),
            #[cfg(feature = "decimen")]
            Self::Decimen(decimen::Event::Failed { error, .. }) => {
                Some(format!("Transfer failed: {error}"))
            }
            Self::Luminifer(luminifer::Event::Failed { error, .. }) => {
                Some(format!("Transfer failed: {error}"))
            }
            _ => None,
        }
    }

    /// Length in bytes of the container being transferred (the file after
    /// packing), for an accepted or completing frame. With
    /// [`Self::progress`], this turns frames into bytes.
    pub fn stream_bytes(&self) -> Option<u64> {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(decimen::Event::Accepted { progress: p, .. }) => {
                Some(u64::from(p.stream.total_len))
            }
            #[cfg(feature = "decimen")]
            Self::Decimen(decimen::Event::Completed(r)) => {
                Some(u64::from(r.progress.stream.total_len))
            }
            Self::Luminifer(luminifer::Event::Accepted { progress: p, .. }) => {
                Some(u64::from(p.stream.geometry.transfer_length))
            }
            Self::Luminifer(luminifer::Event::Completed(r)) => {
                Some(u64::from(r.progress.stream.geometry.transfer_length))
            }
            _ => None,
        }
    }

    /// `(useful frames, frames needed)` for an accepted frame, or for the
    /// frame that completed the transfer.
    pub fn progress(&self) -> Option<(u64, u64)> {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(decimen::Event::Accepted { progress: p, .. }) => {
                Some((p.useful_frames(), u64::from(p.k)))
            }
            Self::Luminifer(luminifer::Event::Accepted { progress: p, .. }) => {
                Some((p.useful_frames(), u64::from(p.symbols_needed)))
            }
            // The frame that completes a transfer counts too.
            #[cfg(feature = "decimen")]
            Self::Decimen(decimen::Event::Completed(r)) => {
                Some((r.progress.useful_frames(), u64::from(r.progress.k)))
            }
            Self::Luminifer(luminifer::Event::Completed(r)) => Some((
                r.progress.useful_frames(),
                u64::from(r.progress.symbols_needed),
            )),
            _ => None,
        }
    }
}

/// A received file, from either codec, SHA-256 verified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// A bare file name, safe to save under.
    pub name: String,
    /// Media type, never empty.
    pub media_type: String,
    /// The file's bytes.
    pub bytes: Vec<u8>,
    /// The SHA-256 the bytes were verified against.
    pub sha256: [u8; 32],
    /// The sender marked this as a text snippet.
    pub snippet: bool,
}

impl File {
    /// The text, for a snippet that is valid UTF-8.
    pub fn snippet_text(&self) -> Option<&str> {
        self.snippet
            .then(|| core::str::from_utf8(&self.bytes).ok())
            .flatten()
    }
}

impl From<&luminifer::File> for File {
    fn from(f: &luminifer::File) -> Self {
        Self {
            name: f.name.clone(),
            media_type: f.media_type.clone(),
            bytes: f.bytes.clone(),
            sha256: f.sha256,
            snippet: f.snippet,
        }
    }
}

#[cfg(feature = "decimen")]
impl From<&decimen::container::File> for File {
    fn from(f: &decimen::container::File) -> Self {
        Self {
            name: f.name.clone(),
            media_type: f.media_type.clone(),
            bytes: f.bytes.clone(),
            sha256: f.sha256,
            snippet: f.snippet_text().is_some(),
        }
    }
}

/// What is known about one block (Decimen) or source symbol (luminifer).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockState {
    /// Not known yet.
    Missing,
    /// Received in its own frame.
    Received,
    /// Recovered by decoding.
    Recovered,
}

impl From<luminifer::codec::BlockState> for BlockState {
    fn from(s: luminifer::codec::BlockState) -> Self {
        match s {
            luminifer::codec::BlockState::Missing => Self::Missing,
            luminifer::codec::BlockState::Received => Self::Received,
            luminifer::codec::BlockState::Recovered => Self::Recovered,
        }
    }
}

#[cfg(feature = "decimen")]
impl From<decimen::codec::BlockState> for BlockState {
    fn from(s: decimen::codec::BlockState) -> Self {
        match s {
            decimen::codec::BlockState::Missing => Self::Missing,
            decimen::codec::BlockState::Received => Self::Received,
            decimen::codec::BlockState::Recovered => Self::Recovered,
        }
    }
}

/// A map of the transfer in progress: one cell per source block (Decimen) or
/// source symbol (luminifer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockMap {
    /// The stream's codec.
    pub codec: Codec,
    /// One state per block or source symbol, in file order.
    pub states: Vec<BlockState>,
    /// luminifer only: distinct repair symbols received, which stand in for
    /// whichever source symbols are still missing.
    pub repair: Option<u64>,
}

impl BlockMap {
    /// `(received, recovered, missing)` cell counts.
    pub fn counts(&self) -> (usize, usize, usize) {
        let n = |s| self.states.iter().filter(|x| **x == s).count();
        (
            n(BlockState::Received),
            n(BlockState::Recovered),
            n(BlockState::Missing),
        )
    }
}

/// Receiver side: a Decimen receiver and a luminifer receiver behind one door.
#[derive(Debug, Default)]
pub struct Scanner {
    #[cfg(feature = "decimen")]
    decimen: decimen::Receiver,
    luminifer: luminifer::Receiver,
    /// The codec whose receiver last accepted a frame.
    last: Option<Codec>,
}

impl Scanner {
    /// A scanner with default receiver limits.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one decoded QR payload.
    pub fn receive(&mut self, frame: &[u8]) -> AnyEvent {
        // Without Decimen support, every frame goes to luminifer, which names
        // Decimen frames and stays silent on everything else.
        let event = match codec_of(frame) {
            #[cfg(feature = "decimen")]
            Codec::Decimen => AnyEvent::Decimen(self.decimen.receive(frame)),
            _ => AnyEvent::Luminifer(self.luminifer.receive(frame)),
        };
        match &event {
            #[cfg(feature = "decimen")]
            AnyEvent::Decimen(decimen::Event::Accepted { .. }) => self.last = Some(Codec::Decimen),
            AnyEvent::Luminifer(luminifer::Event::Accepted { .. }) => self.last = Some(Codec::Luminifer),
            _ => {}
        }
        event
    }

    /// The block map of the stream that last accepted a frame: live while it
    /// is in progress, and its final map once it has completed.
    pub fn block_map(&self) -> Option<BlockMap> {
        match self.last? {
            #[cfg(feature = "decimen")]
            Codec::Decimen => Some(BlockMap {
                codec: Codec::Decimen,
                states: self.decimen.block_states()?.into_iter().map(Into::into).collect(),
                repair: None,
            }),
            #[cfg(not(feature = "decimen"))]
            Codec::Decimen => None,
            Codec::Luminifer => Some(BlockMap {
                codec: Codec::Luminifer,
                states: self.luminifer.symbol_states()?.into_iter().map(Into::into).collect(),
                repair: self.luminifer.repair_symbols(),
            }),
        }
    }

    /// Find and decode every QR code in a greyscale image, and feed each one.
    pub fn scan(&mut self, width: usize, height: usize, luma: &[u8]) -> Vec<AnyEvent> {
        scan(width, height, luma)
            .iter()
            .map(|f| self.receive(f))
            .collect()
    }

    /// [`Self::scan`] for a [`GrayImage`].
    pub fn scan_image(&mut self, img: &GrayImage) -> Vec<AnyEvent> {
        self.scan(img.width, img.height, &img.pixels)
    }
}

impl<T: FrameSource + ?Sized> FrameSource for &T {
    fn frame_len(&self) -> usize {
        (**self).frame_len()
    }
    fn write_frame(&self, seq: u32, out: &mut [u8]) -> usize {
        (**self).write_frame(seq, out)
    }
}
