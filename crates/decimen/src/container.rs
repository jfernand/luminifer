//! The `DCF2` file container that rides inside the fountain payload.
//!
//! ```text
//! 0  [u8;4]  magic "DCF2"
//! 4  u8      compression   0 = none, 1 = gzip
//! 5  u16     nameLen       7  u16  typeLen
//! 9  u32     fileLen       (original, uncompressed)
//! 13 u32     transmittedLen
//! 17 [u8;32] SHA-256 of the original bytes
//! 49 name (UTF-8) · type (UTF-8) · transmitted bytes
//! ```
//!
//! Every name that comes out of [`unpack`] has been reduced to a bare basename:
//! it arrived over the optical channel and is whatever the other screen chose
//! to display.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

use sha2::{Digest, Sha256};

/// Largest original file the format carries.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
/// Container header length.
pub const HEADER_LEN: usize = 49;
/// Media type that marks a text snippet rather than a file.
pub const SNIPPET_MEDIA_TYPE: &str = "application/vnd.decimen.snippet";
/// File name snippets are packed under.
pub const SNIPPET_FILE_NAME: &str = "snippet.txt";
/// Upstream's UX cap on snippet size.
pub const MAX_SNIPPET_BYTES: usize = 4 * 1024 * 1024;
/// Fallback media type.
pub const DEFAULT_MEDIA_TYPE: &str = "application/octet-stream";
/// Fallback file name when sanitising leaves nothing usable.
pub const DEFAULT_FILE_NAME: &str = "transfer.bin";

/// Largest container a legal file can produce: header, two u16-length strings,
/// and transmitted bytes (which never exceed the original when gzip is used).
pub const MAX_CONTAINER_BYTES: usize = HEADER_LEN + 2 * 0xffff + MAX_FILE_BYTES;

const MAGIC: [u8; 4] = *b"DCF2";
const GZIP_MIN_INPUT: usize = 768;
const GZIP_MIN_SAVING: usize = 64;

/// How the transmitted bytes are encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Compression {
    /// Raw bytes.
    None,
    /// RFC 1952 gzip.
    Gzip,
}

/// Compression policy for [`pack`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CompressionPolicy {
    /// Upstream's behaviour: try gzip on inputs of at least 768 bytes whose
    /// media type is not already entropy-coded, and keep it only if it saves
    /// more than 64 bytes.
    #[default]
    Auto,
    /// Never compress.
    Never,
}

/// Options for [`pack`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackOptions {
    /// When to gzip.
    pub compression: CompressionPolicy,
    /// Deflate level, 0–10.
    pub level: u8,
}

impl Default for PackOptions {
    fn default() -> Self {
        Self {
            compression: CompressionPolicy::Auto,
            level: 6,
        }
    }
}

/// A packed container ready for the fountain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packed {
    /// The container bytes.
    pub container: Vec<u8>,
    /// Whether gzip was used.
    pub compression: Compression,
    /// Original file size.
    pub original_size: usize,
    /// Bytes actually carried after compression.
    pub transmitted_size: usize,
}

/// An unpacked container.
#[derive(Clone, PartialEq, Eq)]
pub struct File {
    /// Sanitised basename.
    pub name: String,
    /// Media type (never empty).
    pub media_type: String,
    /// The original bytes.
    pub bytes: Vec<u8>,
    /// SHA-256 the sender declared.
    pub sha256: [u8; 32],
    /// How it was carried.
    pub compression: Compression,
    /// Bytes actually carried.
    pub transmitted_size: usize,
}

impl File {
    /// Whether `bytes` hash to the declared SHA-256.
    pub fn verify(&self) -> bool {
        Sha256::digest(&self.bytes)[..] == self.sha256
    }

    /// Whether this is a text snippet rather than a file.
    pub fn is_snippet(&self) -> bool {
        self.media_type == SNIPPET_MEDIA_TYPE
    }

    /// The snippet's text, if this is a snippet and valid UTF-8.
    pub fn snippet_text(&self) -> Option<&str> {
        if self.is_snippet() {
            core::str::from_utf8(&self.bytes).ok()
        } else {
            None
        }
    }
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("File")
            .field("name", &self.name)
            .field("media_type", &self.media_type)
            .field("len", &self.bytes.len())
            .field("compression", &self.compression)
            .field("transmitted_size", &self.transmitted_size)
            .finish_non_exhaustive()
    }
}

/// Errors from [`pack`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackError {
    /// The file is empty.
    Empty,
    /// The file exceeds [`MAX_FILE_BYTES`].
    TooLarge,
    /// The name or media type exceeds 65535 UTF-8 bytes.
    NameTooLong,
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("file is empty"),
            Self::TooLarge => write!(f, "file exceeds {} MB", MAX_FILE_BYTES / 1024 / 1024),
            Self::NameTooLong => f.write_str("file name or media type too long"),
        }
    }
}

impl core::error::Error for PackError {}

/// Errors from [`unpack`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnpackError {
    /// Shorter than the container header.
    Truncated,
    /// Wrong magic.
    BadMagic,
    /// Unknown compression byte.
    BadCompression,
    /// Declared lengths disagree with each other, the limits, or the container.
    LengthMismatch,
    /// Gzip stream is too short, malformed, or fails its CRC.
    BadGzip,
    /// Gzip trailer's size disagrees with the declared file length.
    GzipLengthMismatch,
    /// Inflated output exceeded the declared file length.
    InflateOverflow,
    /// Inflated output is shorter than the declared file length.
    DecompressedLengthMismatch,
}

impl fmt::Display for UnpackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Truncated => "container is truncated",
            Self::BadMagic => "container magic is wrong",
            Self::BadCompression => "unknown container compression",
            Self::LengthMismatch => "container lengths are inconsistent",
            Self::BadGzip => "gzip payload is invalid",
            Self::GzipLengthMismatch => "gzip payload length disagrees with the container",
            Self::InflateOverflow => "gzip payload inflates past its declared length",
            Self::DecompressedLengthMismatch => "decompressed length disagrees with the container",
        })
    }
}

impl core::error::Error for UnpackError {}

/// Reduce a name to a bare basename with no control characters.
///
/// Matches upstream exactly: split on `/` and `\`, strip U+0000–U+001F and
/// U+007F, trim ECMAScript whitespace, and fall back to [`DEFAULT_FILE_NAME`]
/// for an empty, `.` or `..` result.
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|&c| !matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'))
        .collect();
    // ECMAScript's String.prototype.trim set: Unicode White_Space minus U+0085,
    // plus U+FEFF.
    let trimmed =
        cleaned.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
    match trimmed {
        "" | "." | ".." => DEFAULT_FILE_NAME.to_string(),
        s => s.to_string(),
    }
}

const PRECOMPRESSED_TYPES: &[&str] = &[
    "application/gzip",
    "application/java-archive",
    "application/vnd.rar",
    "application/x-7z-compressed",
    "application/x-brotli",
    "application/x-bzip",
    "application/x-bzip2",
    "application/x-gzip",
    "application/x-lzma",
    "application/x-rar-compressed",
    "application/x-xz",
    "application/x-zip-compressed",
    "application/zip",
    "application/zstd",
];
const COMPRESSIBLE_IMAGES: &[&str] = &[
    "bmp",
    "x-ms-bmp",
    "svg+xml",
    "tiff",
    "x-icon",
    "vnd.microsoft.icon",
];
const COMPRESSIBLE_AUDIO: &[&str] = &[
    "wav", "x-wav", "wave", "vnd.wave", "aiff", "x-aiff", "basic", "l16",
];

/// Whether gzip would be a waste of time on this media type.
pub fn is_precompressed_type(media_type: &str) -> bool {
    let media = media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if media.starts_with("video/") {
        return true;
    }
    if let Some(sub) = media.strip_prefix("image/") {
        return !COMPRESSIBLE_IMAGES.contains(&sub);
    }
    if let Some(sub) = media.strip_prefix("audio/") {
        return !COMPRESSIBLE_AUDIO.contains(&sub);
    }
    media.starts_with("application/vnd.openxmlformats-officedocument.")
        || media.starts_with("application/vnd.oasis.opendocument.")
        || media.ends_with("+zip")
        || PRECOMPRESSED_TYPES.contains(&media.as_str())
}

/// Pack a file into a container.
pub fn pack(
    name: &str,
    media_type: &str,
    bytes: &[u8],
    options: PackOptions,
) -> Result<Packed, PackError> {
    if bytes.is_empty() {
        return Err(PackError::Empty);
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Err(PackError::TooLarge);
    }
    let name = safe_file_name(name);
    let media_type = if media_type.is_empty() {
        DEFAULT_MEDIA_TYPE
    } else {
        media_type
    };
    let (name_len, type_len) = match (u16::try_from(name.len()), u16::try_from(media_type.len())) {
        (Ok(n), Ok(t)) => (n, t),
        _ => return Err(PackError::NameTooLong),
    };

    let try_gzip = options.compression == CompressionPolicy::Auto
        && bytes.len() >= GZIP_MIN_INPUT
        && !is_precompressed_type(media_type);
    let gz = try_gzip
        .then(|| gzip::compress(bytes, options.level))
        .filter(|c| c.len() + GZIP_MIN_SAVING < bytes.len());
    let (compression, transmitted): (_, &[u8]) = match &gz {
        Some(c) => (Compression::Gzip, c),
        None => (Compression::None, bytes),
    };

    let mut out =
        Vec::with_capacity(HEADER_LEN + name.len() + media_type.len() + transmitted.len());
    out.extend_from_slice(&MAGIC);
    out.push(u8::from(compression == Compression::Gzip));
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(&type_len.to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&(transmitted.len() as u32).to_le_bytes());
    out.extend_from_slice(&Sha256::digest(bytes));
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(media_type.as_bytes());
    out.extend_from_slice(transmitted);
    Ok(Packed {
        container: out,
        compression,
        original_size: bytes.len(),
        transmitted_size: transmitted.len(),
    })
}

/// Pack a text snippet. Rejects whitespace-only text and text over
/// [`MAX_SNIPPET_BYTES`] with [`PackError::Empty`] / [`PackError::TooLarge`].
pub fn pack_snippet(text: &str, options: PackOptions) -> Result<Packed, PackError> {
    if text.trim().is_empty() {
        return Err(PackError::Empty);
    }
    if text.len() > MAX_SNIPPET_BYTES {
        return Err(PackError::TooLarge);
    }
    pack(
        SNIPPET_FILE_NAME,
        SNIPPET_MEDIA_TYPE,
        text.as_bytes(),
        options,
    )
}

/// Unpack a container. Does not check SHA-256; call [`File::verify`].
pub fn unpack(container: &[u8]) -> Result<File, UnpackError> {
    if container.len() < HEADER_LEN {
        return Err(UnpackError::Truncated);
    }
    if container[..4] != MAGIC {
        return Err(UnpackError::BadMagic);
    }
    let compression = match container[4] {
        0 => Compression::None,
        1 => Compression::Gzip,
        _ => return Err(UnpackError::BadCompression),
    };
    let u16_at = |o: usize| usize::from(u16::from_le_bytes([container[o], container[o + 1]]));
    let u32_at = |o: usize| {
        u32::from_le_bytes([
            container[o],
            container[o + 1],
            container[o + 2],
            container[o + 3],
        ]) as usize
    };
    let name_len = u16_at(5);
    let type_len = u16_at(7);
    let file_len = u32_at(9);
    let transmitted_len = u32_at(13);
    let data_offset = HEADER_LEN + name_len + type_len;
    if file_len == 0
        || file_len > MAX_FILE_BYTES
        || transmitted_len == 0
        || transmitted_len > MAX_FILE_BYTES
        || data_offset + transmitted_len != container.len()
    {
        return Err(UnpackError::LengthMismatch);
    }

    let transmitted = &container[data_offset..];
    let bytes = match compression {
        Compression::None => transmitted.to_vec(),
        Compression::Gzip => gzip::decompress(transmitted, file_len)?,
    };
    if bytes.len() != file_len {
        return Err(UnpackError::DecompressedLengthMismatch);
    }

    let name = safe_file_name(&String::from_utf8_lossy(
        &container[HEADER_LEN..HEADER_LEN + name_len],
    ));
    let media_type = String::from_utf8_lossy(&container[HEADER_LEN + name_len..data_offset]);
    Ok(File {
        name,
        media_type: if media_type.is_empty() {
            DEFAULT_MEDIA_TYPE.to_string()
        } else {
            media_type.into_owned()
        },
        bytes,
        sha256: container[17..49].try_into().expect("32 bytes"),
        compression,
        transmitted_size: transmitted_len,
    })
}

mod gzip {
    //! Minimal RFC 1952 framing around miniz_oxide's raw deflate.

    use alloc::vec::Vec;

    use super::UnpackError;

    const FHCRC: u8 = 0x02;
    const FEXTRA: u8 = 0x04;
    const FNAME: u8 = 0x08;
    const FCOMMENT: u8 = 0x10;

    pub(super) fn compress(bytes: &[u8], level: u8) -> Vec<u8> {
        let deflated = miniz_oxide::deflate::compress_to_vec(bytes, level);
        let mut out = Vec::with_capacity(deflated.len() + 18);
        out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0xff]);
        out.extend_from_slice(&deflated);
        out.extend_from_slice(&crc32fast::hash(bytes).to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out
    }

    /// Inflate with a hard output ceiling: the trailer's declared size is
    /// attacker-controlled, so it is checked but never trusted as a bound.
    pub(super) fn decompress(gz: &[u8], expected_len: usize) -> Result<Vec<u8>, UnpackError> {
        if gz.len() < 18 {
            return Err(UnpackError::BadGzip);
        }
        let (body, trailer) = gz.split_at(gz.len() - 8);
        let crc = u32::from_le_bytes(trailer[..4].try_into().unwrap());
        let isize = u32::from_le_bytes(trailer[4..].try_into().unwrap());
        if isize as usize != expected_len {
            return Err(UnpackError::GzipLengthMismatch);
        }
        if body[0] != 0x1f || body[1] != 0x8b || body[2] != 0x08 {
            return Err(UnpackError::BadGzip);
        }
        let flags = body[3];
        let mut pos = 10;
        let need = |pos: usize, n: usize| {
            if pos + n <= body.len() {
                Ok(())
            } else {
                Err(UnpackError::BadGzip)
            }
        };
        if flags & FEXTRA != 0 {
            need(pos, 2)?;
            pos += 2 + usize::from(u16::from_le_bytes([body[pos], body[pos + 1]]));
        }
        for flag in [FNAME, FCOMMENT] {
            if flags & flag != 0 {
                need(pos, 0)?;
                pos += body[pos..]
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or(UnpackError::BadGzip)?
                    + 1;
            }
        }
        if flags & FHCRC != 0 {
            pos += 2;
        }
        need(pos, 0)?;

        let out = miniz_oxide::inflate::decompress_to_vec_with_limit(&body[pos..], expected_len)
            .map_err(|e| {
                if e.status == miniz_oxide::inflate::TINFLStatus::HasMoreOutput {
                    UnpackError::InflateOverflow
                } else {
                    UnpackError::BadGzip
                }
            })?;
        if out.len() != expected_len {
            return Err(UnpackError::DecompressedLengthMismatch);
        }
        if crc32fast::hash(&out) != crc {
            return Err(UnpackError::BadGzip);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn opts() -> PackOptions {
        PackOptions::default()
    }

    #[test]
    fn metadata_and_bytes_survive() {
        let src = [0u8, 1, 2, 127, 128, 254, 255];
        let p = pack("résumé.bin", "application/octet-stream", &src, opts()).unwrap();
        assert_eq!(p.compression, Compression::None);
        let f = unpack(&p.container).unwrap();
        assert_eq!(
            (f.name.as_str(), f.media_type.as_str(), &f.bytes[..]),
            ("résumé.bin", "application/octet-stream", &src[..])
        );
        assert!(f.verify());
    }

    #[test]
    fn sha256_rejects_changed_bytes() {
        let mut f = unpack(
            &pack("m.txt", "text/plain", b"hello", opts())
                .unwrap()
                .container,
        )
        .unwrap();
        f.bytes[0] ^= 0xff;
        assert!(!f.verify());
    }

    #[test]
    fn compressible_files_use_gzip() {
        let src = "decimen optical transfer\n".repeat(4000);
        let p = pack("notes.txt", "text/plain", src.as_bytes(), opts()).unwrap();
        assert_eq!(p.compression, Compression::Gzip);
        assert!(p.transmitted_size < src.len() / 10);
        let f = unpack(&p.container).unwrap();
        assert_eq!(f.bytes, src.as_bytes());
        assert!(f.verify());
        assert_eq!(
            pack("log.txt", "image/jpeg", src.as_bytes(), opts())
                .unwrap()
                .compression,
            Compression::None
        );
        let never = PackOptions {
            compression: CompressionPolicy::Never,
            ..opts()
        };
        assert_eq!(
            pack("notes.txt", "text/plain", src.as_bytes(), never)
                .unwrap()
                .compression,
            Compression::None
        );
    }

    #[test]
    fn gzip_output_is_bounded_by_declared_size() {
        let src = "bounded output\n".repeat(1000);
        let mut c = pack("b.txt", "text/plain", src.as_bytes(), opts())
            .unwrap()
            .container;
        c[9..13].copy_from_slice(&(src.len() as u32 + 1).to_le_bytes());
        assert_eq!(unpack(&c).unwrap_err(), UnpackError::GzipLengthMismatch);

        // Lie consistently in the header *and* trailer: inflate must still stop.
        let mut c = pack("b.txt", "text/plain", src.as_bytes(), opts())
            .unwrap()
            .container;
        let small = (src.len() / 2) as u32;
        c[9..13].copy_from_slice(&small.to_le_bytes());
        let n = c.len();
        c[n - 4..].copy_from_slice(&small.to_le_bytes());
        assert_eq!(unpack(&c).unwrap_err(), UnpackError::InflateOverflow);
    }

    #[test]
    fn malformed_containers_are_rejected() {
        assert_eq!(unpack(&[0; 48]).unwrap_err(), UnpackError::Truncated);
        assert_eq!(unpack(&[0; 49]).unwrap_err(), UnpackError::BadMagic);
        let mut c = pack("a", "b", b"xyz", opts()).unwrap().container;
        c.push(0);
        assert_eq!(unpack(&c).unwrap_err(), UnpackError::LengthMismatch);
        c.pop();
        c[4] = 2;
        assert_eq!(unpack(&c).unwrap_err(), UnpackError::BadCompression);
    }

    #[test]
    fn names_are_sanitised() {
        for (sent, expected) in [
            ("../../etc/passwd", "passwd"),
            ("C:\\Windows\\System32\\drivers\\etc\\hosts", "hosts"),
            ("évidence.pdf", "évidence.pdf"),
            ("report v2 (final).tar.gz", "report v2 (final).tar.gz"),
            ("a/..", "transfer.bin"),
            (" \u{feff}x\n\u{0}y ", "xy"),
            ("", "transfer.bin"),
        ] {
            assert_eq!(safe_file_name(sent), expected, "{sent:?}");
        }
        // The receiver re-sanitises regardless of what the sender wrote.
        let mut c = pack("ok", "t", b"x", opts()).unwrap().container;
        c[HEADER_LEN] = b'/';
        c[HEADER_LEN + 1] = b'.';
        assert_eq!(unpack(&c).unwrap().name, "transfer.bin");
    }

    #[test]
    fn precompressed_types() {
        for t in [
            "video/mp4",
            "image/jpeg",
            "audio/mpeg",
            "application/zip",
            "application/epub+zip",
            "APPLICATION/ZIP; x=y",
        ] {
            assert!(is_precompressed_type(t), "{t}");
        }
        for t in [
            "text/plain",
            "image/bmp",
            "image/svg+xml",
            "audio/wav",
            "application/pdf",
            "",
        ] {
            assert!(!is_precompressed_type(t), "{t}");
        }
    }

    #[test]
    fn snippets() {
        let p = pack_snippet("hi there", opts()).unwrap();
        let f = unpack(&p.container).unwrap();
        assert_eq!(f.snippet_text(), Some("hi there"));
        assert_eq!(f.name, SNIPPET_FILE_NAME);
        assert_eq!(pack_snippet("  \n", opts()).unwrap_err(), PackError::Empty);
        assert_eq!(pack("x", "t", &[], opts()).unwrap_err(), PackError::Empty);
        let long = vec![b'a'; 0x10000];
        assert_eq!(
            pack(core::str::from_utf8(&long).unwrap(), "t", b"x", opts()).unwrap_err(),
            PackError::NameTooLong
        );
    }
}
