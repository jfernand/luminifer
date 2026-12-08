//! luminifer in the browser.
//!
//! The page's JavaScript owns the DOM, the timer and the camera; this crate
//! does the rest, through plain numbers, strings and byte arrays:
//!
//! - [`WebSender`] packs a file and gives the QR modules of each frame, for
//!   the page to draw.
//! - [`scan_rgba`] finds and decodes the QR codes in one camera frame. It
//!   keeps no state, so several Web Workers can run it at once.
//! - [`WebReceiver`] takes what [`scan_rgba`] found and assembles the file,
//!   which it hands out only once its SHA-256 checks.
//!
//! The crate is built without `optic`'s `decimen` feature, so the page
//! carries luminifer only, and nothing AGPL-licensed.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use optic::{AnyEvent, BlockState, Codec, QrConfig, Layout, Scanner, Transmitter};
use wasm_bindgen::prelude::*;

/// A sender: a file in, the QR modules of frame after frame out.
#[wasm_bindgen]
pub struct WebSender {
    tx: Transmitter<luminifer::Sender>,
    width: usize,
}

#[wasm_bindgen]
impl WebSender {
    /// Pack `bytes` as a file and prepare its stream. `frame_bytes` is the
    /// size of each frame, header included; `session_id` should be random
    /// and non-zero, so that a restarted sender reads as a new stream.
    #[wasm_bindgen(constructor)]
    pub fn new(
        name: &str,
        media_type: &str,
        bytes: &[u8],
        frame_bytes: usize,
        session_id: u16,
    ) -> Result<WebSender, String> {
        let config = luminifer::SenderConfig {
            frame_bytes,
            session_id: session_id.max(1),
            ..Default::default()
        };
        let sender = luminifer::Sender::from_file(name, media_type, bytes, config)
            .map_err(|e| e.to_string())?;
        let tx = Transmitter::new(sender, QrConfig::default(), Layout::default(), 1)
            .map_err(|e| e.to_string())?;
        let width = tx.version().width() as usize;
        Ok(Self { tx, width })
    }

    /// Modules along each side of every QR code in the stream.
    pub fn symbol_width(&self) -> usize {
        self.width
    }

    /// The modules of frame `seq`, row by row, 1 for dark and 0 for light,
    /// without a quiet zone.
    pub fn modules(&mut self, seq: u32) -> Result<Vec<u8>, String> {
        let symbol = self.tx.symbol(seq).map_err(|e| e.to_string())?;
        let w = self.width;
        Ok((0..w * w)
            .map(|i| u8::from(symbol.is_dark(i % w, i / w)))
            .collect())
    }

    /// Kt: the symbols a receiver needs, if it loses none.
    pub fn total_symbols(&self) -> u32 {
        self.tx.source().total_symbols()
    }

    /// Bytes in every frame.
    pub fn frame_len(&self) -> usize {
        self.tx.source().frame_len()
    }

    /// The QR version of every code in the stream.
    pub fn qr_version(&self) -> i16 {
        match self.tx.version() {
            optic::Version::Normal(v) | optic::Version::Micro(v) => v,
        }
    }
}

/// Find and decode the QR codes in an RGBA image (as from a canvas's
/// `getImageData`).
///
/// The result is a list of records, one per code found, decoded or not:
///
/// ```text
/// u8       1 if the code decoded, 0 if not
/// 8 × i32  its corners' x and y, in image pixels
/// u32      payload length (0 if it didn't decode)
/// …        payload
/// ```
///
/// All integers little-endian. Pass the whole result to
/// [`WebReceiver::feed`]; the corners are for drawing an overlay.
#[wasm_bindgen]
pub fn scan_rgba(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    let luma = rgba_to_luma(rgba);
    if luma.len() < width * height {
        return Vec::new();
    }
    let mut out = Vec::new();
    for d in optic::detect(width, height, &luma[..width * height]) {
        out.push(u8::from(d.payload.is_some()));
        for (x, y) in d.corners {
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&y.to_le_bytes());
        }
        let payload = d.payload.unwrap_or_default();
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
    }
    out
}

/// Greyscale from RGBA, with the usual luma weights.
#[wasm_bindgen]
pub fn rgba_to_luma(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4)
        .map(|p| ((77 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2])) >> 8) as u8)
        .collect()
}

/// Iterate over the records of a [`scan_rgba`] result: `(decoded, payload)`.
fn records(scan: &[u8]) -> impl Iterator<Item = (bool, &[u8])> {
    let mut rest = scan;
    core::iter::from_fn(move || {
        if rest.len() < 37 {
            return None;
        }
        let decoded = rest[0] == 1;
        let len = u32::from_le_bytes(rest[33..37].try_into().ok()?) as usize;
        let payload = rest.get(37..37 + len)?;
        rest = &rest[37 + len..];
        Some((decoded, payload))
    })
}

/// A receiver: what [`scan_rgba`] found in, one verified file out.
#[wasm_bindgen]
#[derive(Default)]
pub struct WebReceiver {
    scanner: Scanner,
    file: Option<optic::File>,
    useful: u32,
    needed: u32,
    stream_bytes: u32,
    stream: Option<luminifer::frame::StreamId>,
    streams: u32,
    found: u32,
    decoded: u32,
    message: Option<String>,
}

#[wasm_bindgen]
impl WebReceiver {
    /// A receiver waiting for its first frame.
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebReceiver {
        Self::default()
    }

    /// Feed one [`scan_rgba`] result. Returns true when this completed the
    /// file.
    pub fn feed(&mut self, scan: &[u8]) -> bool {
        let mut completed = false;
        for (decoded, payload) in records(scan) {
            self.found = self.found.saturating_add(1);
            if !decoded {
                continue;
            }
            self.decoded = self.decoded.saturating_add(1);
            let event = self.scanner.receive(payload);
            if let Some((useful, needed)) = event.progress() {
                // Counts stay well inside u32; JavaScript gets plain numbers
                // rather than the BigInts a u64 would become.
                self.useful = u32::try_from(useful).unwrap_or(u32::MAX);
                self.needed = u32::try_from(needed).unwrap_or(u32::MAX);
                self.message = None;
            }
            // By id rather than `new_stream`: a stream that fits in one frame
            // completes at once, with no `Accepted` event.
            let id = match &event {
                AnyEvent::Luminifer(luminifer::Event::Accepted { progress: p, .. }) => Some(p.stream),
                AnyEvent::Luminifer(luminifer::Event::Completed(r)) => Some(r.progress.stream),
                _ => None,
            };
            if id.is_some() && id != self.stream {
                self.stream = id;
                self.streams = self.streams.saturating_add(1);
            }
            if let Some(bytes) = event.stream_bytes() {
                self.stream_bytes = u32::try_from(bytes).unwrap_or(u32::MAX);
            }
            if let Some(m) = event.message() {
                self.message = Some(m);
            }
            if let Some(file) = event.file() {
                self.file = Some(file);
                completed = true;
            }
            if let AnyEvent::Luminifer(luminifer::Event::Accepted { new_stream: true, .. }) = event {
                // A new stream replaces a file received earlier.
                self.file = None;
            }
        }
        completed
    }

    /// Useful symbols received in the current stream.
    pub fn useful(&self) -> u32 {
        self.useful
    }

    /// Symbols the current stream needs (Kt); 0 before the first frame.
    pub fn needed(&self) -> u32 {
        self.needed
    }

    /// Length in bytes of the current stream's container: the file after
    /// packing. 0 before the first frame.
    pub fn stream_bytes(&self) -> u32 {
        self.stream_bytes
    }

    /// Streams started so far. It changes when a new stream begins.
    pub fn streams(&self) -> u32 {
        self.streams
    }

    /// QR codes found so far, decoded or not.
    pub fn codes_found(&self) -> u32 {
        self.found
    }

    /// QR codes decoded so far.
    pub fn codes_decoded(&self) -> u32 {
        self.decoded
    }

    /// Something the user should be told, such as a stream in a format this
    /// receiver can't read.
    pub fn message(&self) -> Option<String> {
        self.message.clone()
    }

    /// Whether a verified file is ready.
    pub fn complete(&self) -> bool {
        self.file.is_some()
    }

    /// One byte per source symbol of the current stream: 0 missing,
    /// 1 received, 2 recovered.
    pub fn block_states(&self) -> Vec<u8> {
        self.scanner
            .block_map()
            .filter(|m| m.codec == Codec::Luminifer)
            .map(|m| {
                m.states
                    .iter()
                    .map(|s| match s {
                        BlockState::Missing => 0,
                        BlockState::Received => 1,
                        BlockState::Recovered => 2,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The received file's name, safe to save under.
    pub fn file_name(&self) -> Option<String> {
        self.file.as_ref().map(|f| f.name.clone())
    }

    /// The received file's media type.
    pub fn media_type(&self) -> Option<String> {
        self.file.as_ref().map(|f| f.media_type.clone())
    }

    /// The received file's SHA-256, in hex.
    pub fn sha256_hex(&self) -> Option<String> {
        self.file
            .as_ref()
            .map(|f| f.sha256.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// The received file's bytes.
    pub fn file_bytes(&self) -> Option<Vec<u8>> {
        self.file.as_ref().map(|f| f.bytes.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draw `modules` as an RGBA image: `px` pixels per module, a 4-module
    /// quiet zone, black on white.
    fn draw(modules: &[u8], width: usize, px: usize) -> (usize, Vec<u8>) {
        let side = (width + 8) * px;
        let mut rgba = vec![255; side * side * 4];
        for y in 0..width {
            for x in 0..width {
                if modules[y * width + x] == 1 {
                    for dy in 0..px {
                        for dx in 0..px {
                            let i = ((y + 4) * px + dy) * side + (x + 4) * px + dx;
                            rgba[i * 4..i * 4 + 3].copy_from_slice(&[0, 0, 0]);
                        }
                    }
                }
            }
        }
        (side, rgba)
    }

    #[test]
    fn a_file_goes_through_pixels() {
        let body: Vec<u8> = (0..6000u32).map(|i| (i * 7 + i / 13) as u8).collect();
        let mut tx = WebSender::new("../a.bin", "application/x-test", &body, 500, 0x1234).unwrap();
        assert_eq!(tx.frame_len(), 500);
        assert_eq!(tx.qr_version(), 15);
        let w = tx.symbol_width();
        let mut rx = WebReceiver::new();
        // Drop every third frame.
        for seq in (0..).filter(|s| s % 3 != 1) {
            assert!(seq < 4 * tx.total_symbols(), "never completed");
            let (side, rgba) = draw(&tx.modules(seq).unwrap(), w, 3);
            if rx.feed(&scan_rgba(side, side, &rgba)) {
                break;
            }
        }
        assert!(rx.complete());
        assert_eq!(rx.useful(), tx.total_symbols());
        assert_eq!(rx.streams(), 1);
        let packed = luminifer::container::pack("a.bin", "application/x-test", &body).unwrap();
        assert_eq!(rx.stream_bytes() as usize, packed.len());
        assert_eq!(rx.file_bytes().unwrap(), body);
        assert_eq!(rx.file_name().unwrap(), "a.bin");
        assert_eq!(rx.media_type().unwrap(), "application/x-test");
        assert_eq!(rx.sha256_hex().unwrap().len(), 64);
        assert!(rx.block_states().iter().all(|&s| s == 1 || s == 2));
        assert_eq!(rx.codes_found(), rx.codes_decoded());
    }

    #[test]
    fn each_new_stream_is_counted() {
        let mut rx = WebReceiver::new();
        for (n, session) in [(1, 7), (2, 8)] {
            // Small enough for a single frame.
            let mut tx = WebSender::new("a", "b", &[n as u8; 10], 500, session).unwrap();
            assert_eq!(tx.total_symbols(), 1);
            let (side, rgba) = draw(&tx.modules(0).unwrap(), tx.symbol_width(), 3);
            let scan = scan_rgba(side, side, &rgba);
            assert!(rx.feed(&scan));
            assert!(!rx.feed(&scan));
            assert_eq!(rx.streams(), n);
        }
    }

    #[test]
    fn foreign_codes_are_counted_and_ignored() {
        let qr = optic::Symbol::encode(
            b"https://example.com",
            optic::Version::Normal(2),
            &QrConfig::default(),
        )
        .unwrap();
        let w = qr.width();
        let modules: Vec<u8> = (0..w * w).map(|i| u8::from(qr.is_dark(i % w, i / w))).collect();
        let (side, rgba) = draw(&modules, w, 4);
        let mut rx = WebReceiver::new();
        assert!(!rx.feed(&scan_rgba(side, side, &rgba)));
        assert_eq!((rx.codes_found(), rx.codes_decoded(), rx.needed()), (1, 1, 0));
        assert_eq!(rx.message(), None);
    }

    #[test]
    fn the_send_pages_frame_sizes_and_their_qr_versions() {
        // The labels on send.html's frame-size menu.
        for (bytes, version) in [(300, 11), (500, 15), (800, 20), (1200, 25), (2000, 33)] {
            let tx = WebSender::new("a", "b", &[1; 100], bytes, 1).unwrap();
            assert_eq!(tx.qr_version(), version, "{bytes} bytes");
        }
    }

    #[test]
    fn short_or_empty_input_is_harmless() {
        assert!(scan_rgba(10, 10, &[0; 8]).is_empty());
        let mut rx = WebReceiver::new();
        assert!(!rx.feed(&[1, 2, 3]));
        assert_eq!(rx.codes_found(), 0);
    }
}
