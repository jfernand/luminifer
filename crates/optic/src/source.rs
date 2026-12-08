//! Picking a codec at run time, for tools that take it as a flag.

use std::path::Path;

use crate::link::FrameSource;

/// Either codec's sender, behind one [`FrameSource`].
pub enum AnySender {
    /// A Decimen LT stream.
    #[cfg(feature = "decimen")]
    Decimen(decimen::Sender),
    /// A luminifer RaptorQ stream.
    Luminifer(luminifer::Sender),
}

/// Which erasure code to send with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecChoice {
    /// Decimen wire v3, LT carousel.
    #[cfg(feature = "decimen")]
    Decimen,
    /// luminifer v1, RaptorQ.
    Luminifer,
}

impl std::str::FromStr for CodecChoice {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            #[cfg(feature = "decimen")]
            "decimen" => Ok(Self::Decimen),
            "luminifer" => Ok(Self::Luminifer),
            other => Err(format!("unknown codec {other} (decimen or luminifer)")),
        }
    }
}

impl AnySender {
    /// Pack `bytes` as a file and build a sender for it.
    pub fn from_file(
        codec: CodecChoice,
        name: &str,
        media_type: &str,
        bytes: &[u8],
        frame_bytes: usize,
        session_id: u16,
    ) -> Result<Self, String> {
        Ok(match codec {
            #[cfg(feature = "decimen")]
            CodecChoice::Decimen => {
                let config = decimen::SenderConfig {
                    frame_bytes,
                    session_id,
                    flags: 0,
                };
                Self::Decimen(
                    decimen::Sender::from_file(name, media_type, bytes, config)
                        .map_err(|e| e.to_string())?,
                )
            }
            CodecChoice::Luminifer => {
                let config = luminifer::SenderConfig {
                    frame_bytes,
                    session_id,
                    ..Default::default()
                };
                Self::Luminifer(
                    luminifer::Sender::from_file(name, media_type, bytes, config)
                        .map_err(|e| e.to_string())?,
                )
            }
        })
    }

    /// Source blocks a loss-free receiver needs (`k` or `Kt`).
    pub fn blocks(&self) -> u32 {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(s) => u32::from(s.k()),
            Self::Luminifer(s) => s.total_symbols(),
        }
    }

    /// A sensible number of frames for a finite recording: two Decimen
    /// cycles (the second cycle's repair frames are new), or 1.5 × Kt for
    /// luminifer, which tolerates a third of them lost.
    pub fn finite_frames(&self) -> u32 {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(s) => 2 * s.cycle_length(),
            Self::Luminifer(s) => s.total_symbols() * 3 / 2 + 2,
        }
    }

    /// The smallest number of frames that loops cleanly: one Decimen cycle.
    /// luminifer has no cycle; this is the same as [`Self::finite_frames`].
    pub fn loop_frames(&self) -> u32 {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(s) => s.cycle_length(),
            Self::Luminifer(_) => self.finite_frames(),
        }
    }

    /// One line describing the stream.
    pub fn describe(&self) -> String {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(s) => format!(
                "decimen: k = {}, cycle = {} frames, session {:#06x}",
                s.k(),
                s.cycle_length(),
                s.header().session_id
            ),
            Self::Luminifer(s) => format!(
                "luminifer: Kt = {}, Z = {}, session {:#06x}",
                s.total_symbols(),
                s.header().geometry.source_blocks,
                s.header().session_id
            ),
        }
    }
}

impl FrameSource for AnySender {
    fn frame_len(&self) -> usize {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(s) => s.frame_len(),
            Self::Luminifer(s) => s.frame_len(),
        }
    }
    fn write_frame(&self, seq: u32, out: &mut [u8]) -> usize {
        match self {
            #[cfg(feature = "decimen")]
            Self::Decimen(s) => s.write_frame(seq, out),
            Self::Luminifer(s) => s.write_frame(seq, out),
        }
    }
}

/// A session id that differs between runs. Not cryptographic: it only has to
/// make a restarted sender look like a new stream.
pub fn session_id() -> u16 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let seed = [
        t.as_nanos().to_le_bytes().as_slice(),
        &std::process::id().to_le_bytes(),
    ]
    .concat();
    let h = luminifer::hash::fnv1a(&seed);
    ((h as u16) ^ (h >> 16) as u16).max(1)
}

/// A media type from a file extension, for the handful of common ones.
pub fn media_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "md" | "rs" | "toml" | "log" | "csv" => "text/plain",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        _ => "application/octet-stream",
    }
}
