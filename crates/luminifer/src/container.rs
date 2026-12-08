//! The luminifer container: a file's name, media type and bytes, packed into the
//! one payload that RaptorQ carries.
//!
//! ```text
//! 0  [u8;4]  magic "LCF1"
//! 4  u8      flags        bit 0: data is deflated · bit 1: a text snippet
//!                         · other bits must be zero
//! 5  u16     name length  (UTF-8 bytes)
//! 7  u16     type length  (UTF-8 bytes)
//! 9  u32     original length of the data
//! 13 [u8;32] SHA-256 of the original data
//! 45 name · media type · data (raw DEFLATE, or stored)
//! ```
//!
//! All integers are little-endian. Compression is raw DEFLATE (RFC 1951),
//! used only when it makes the data smaller. Every name that comes out of
//! [`unpack`] is a bare file name: it arrived from whatever screen the camera
//! was pointed at.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

use sha2::{Digest, Sha256};

/// Container magic.
pub const MAGIC: [u8; 4] = *b"LCF1";
/// Container header length.
pub const HEADER_LEN: usize = 45;
/// Largest file the container carries.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
/// Largest container: header, two strings at their length limit, and the
/// data, which is stored whenever deflating would not make it smaller.
pub const MAX_CONTAINER_BYTES: usize = HEADER_LEN + 2 * 0xffff + MAX_FILE_BYTES;
/// Name given to a received file whose name is unusable.
pub const DEFAULT_FILE_NAME: &str = "received.bin";
/// Media type given to a file without one.
pub const DEFAULT_MEDIA_TYPE: &str = "application/octet-stream";
/// Name and media type a text snippet is packed under.
pub const SNIPPET_FILE_NAME: &str = "snippet.txt";
/// Media type of a text snippet.
pub const SNIPPET_MEDIA_TYPE: &str = "text/plain; charset=utf-8";

const FLAG_DEFLATED: u8 = 0x01;
const FLAG_SNIPPET: u8 = 0x02;
const KNOWN_FLAGS: u8 = FLAG_DEFLATED | FLAG_SNIPPET;
/// Data shorter than this is stored: deflate rarely helps, and the header
/// already dwarfs it.
const DEFLATE_MIN_BYTES: usize = 512;
const DEFLATE_LEVEL: u8 = 6;

/// A file, as packed or as received.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// A bare file name.
    pub name: String,
    /// Media type, never empty.
    pub media_type: String,
    /// The data.
    pub bytes: Vec<u8>,
    /// SHA-256 the sender declared for the data.
    pub sha256: [u8; 32],
    /// The data travelled deflated.
    pub deflated: bool,
    /// The sender marked this as a text snippet rather than a file.
    pub snippet: bool,
}

impl File {
    /// Whether the data matches the declared SHA-256.
    pub fn verify(&self) -> bool {
        sha256(&self.bytes) == self.sha256
    }

    /// The text, for a snippet that is valid UTF-8.
    pub fn snippet_text(&self) -> Option<&str> {
        self.snippet
            .then(|| core::str::from_utf8(&self.bytes).ok())
            .flatten()
    }
}

/// Why a file could not be packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackError {
    /// The file is over [`MAX_FILE_BYTES`].
    TooLarge {
        /// The file's length.
        len: usize,
    },
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { len } => write!(
                f,
                "file is {len} bytes; the most luminifer carries is {MAX_FILE_BYTES}"
            ),
        }
    }
}

impl core::error::Error for PackError {}

/// Why a container could not be unpacked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnpackError {
    /// Shorter than its header, or than the lengths in it.
    Truncated,
    /// Longer than the lengths in its header say.
    TrailingBytes,
    /// Not `LCF1`.
    BadMagic,
    /// Flag bits this version doesn't know.
    UnknownFlags(u8),
    /// The name or media type is not UTF-8.
    BadText,
    /// The declared length is over [`MAX_FILE_BYTES`].
    TooLarge,
    /// The deflated data is corrupt, or doesn't inflate to the declared length.
    Inflate,
    /// Stored data whose length differs from the declared length.
    LengthMismatch,
}

impl fmt::Display for UnpackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Truncated => "container is truncated",
            Self::TrailingBytes => "container has trailing bytes",
            Self::BadMagic => "not a luminifer container",
            Self::UnknownFlags(_) => "container uses flags this version doesn't know",
            Self::BadText => "file name or media type is not UTF-8",
            Self::TooLarge => "container declares a file over the size limit",
            Self::Inflate => "compressed data is corrupt",
            Self::LengthMismatch => "data length differs from the declared length",
        })
    }
}

impl core::error::Error for UnpackError {}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    out.copy_from_slice(&Sha256::digest(bytes));
    out
}

/// Truncate `s` to at most `max` bytes, on a character boundary.
fn truncate(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Reduce a name to something safe to save under: the part after the last
/// `/` or `\`, without control characters or surrounding whitespace, at most
/// 255 bytes. Empty, `.` and `..` become [`DEFAULT_FILE_NAME`].
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    match truncate(clean.trim(), 255) {
        "" | "." | ".." => DEFAULT_FILE_NAME.to_string(),
        s => s.to_string(),
    }
}

fn clean_media_type(media_type: &str) -> String {
    let clean: String = media_type.chars().filter(|c| !c.is_control()).collect();
    match truncate(clean.trim(), 255) {
        "" => DEFAULT_MEDIA_TYPE.to_string(),
        s => s.to_string(),
    }
}

fn pack_with(name: &str, media_type: &str, bytes: &[u8], snippet: bool) -> Result<Vec<u8>, PackError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(PackError::TooLarge { len: bytes.len() });
    }
    let name = safe_file_name(name);
    let media_type = clean_media_type(media_type);
    let deflated = (bytes.len() >= DEFLATE_MIN_BYTES)
        .then(|| miniz_oxide::deflate::compress_to_vec(bytes, DEFLATE_LEVEL))
        .filter(|d| d.len() < bytes.len());
    let data = deflated.as_deref().unwrap_or(bytes);
    let mut flags = 0;
    if deflated.is_some() {
        flags |= FLAG_DEFLATED;
    }
    if snippet {
        flags |= FLAG_SNIPPET;
    }

    let mut out = Vec::with_capacity(HEADER_LEN + name.len() + media_type.len() + data.len());
    out.extend_from_slice(&MAGIC);
    out.push(flags);
    // Both strings were cut to 255 bytes above, so they fit a u16.
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&(media_type.len() as u16).to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&sha256(bytes));
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(media_type.as_bytes());
    out.extend_from_slice(data);
    Ok(out)
}

/// Pack a file.
pub fn pack(name: &str, media_type: &str, bytes: &[u8]) -> Result<Vec<u8>, PackError> {
    pack_with(name, media_type, bytes, false)
}

/// Pack a text snippet.
pub fn pack_snippet(text: &str) -> Result<Vec<u8>, PackError> {
    pack_with(SNIPPET_FILE_NAME, SNIPPET_MEDIA_TYPE, text.as_bytes(), true)
}

/// Unpack a container. The SHA-256 is not checked here; see [`File::verify`].
pub fn unpack(container: &[u8]) -> Result<File, UnpackError> {
    let header = container.get(..HEADER_LEN).ok_or(UnpackError::Truncated)?;
    if header[..4] != MAGIC {
        return Err(UnpackError::BadMagic);
    }
    let flags = header[4];
    if flags & !KNOWN_FLAGS != 0 {
        return Err(UnpackError::UnknownFlags(flags & !KNOWN_FLAGS));
    }
    let name_len = usize::from(u16::from_le_bytes([header[5], header[6]]));
    let type_len = usize::from(u16::from_le_bytes([header[7], header[8]]));
    let original_len =
        u32::from_le_bytes([header[9], header[10], header[11], header[12]]) as usize;
    if original_len > MAX_FILE_BYTES {
        return Err(UnpackError::TooLarge);
    }
    let mut sha = [0; 32];
    sha.copy_from_slice(&header[13..45]);

    let rest = &container[HEADER_LEN..];
    if rest.len() < name_len + type_len {
        return Err(UnpackError::Truncated);
    }
    let (name, rest) = rest.split_at(name_len);
    let (media_type, data) = rest.split_at(type_len);
    let name = core::str::from_utf8(name).map_err(|_| UnpackError::BadText)?;
    let media_type = core::str::from_utf8(media_type).map_err(|_| UnpackError::BadText)?;

    let deflated = flags & FLAG_DEFLATED != 0;
    let bytes = if deflated {
        let out = miniz_oxide::inflate::decompress_to_vec_with_limit(data, original_len)
            .map_err(|_| UnpackError::Inflate)?;
        if out.len() != original_len {
            return Err(UnpackError::Inflate);
        }
        out
    } else {
        match data.len().cmp(&original_len) {
            core::cmp::Ordering::Less => return Err(UnpackError::Truncated),
            core::cmp::Ordering::Greater => return Err(UnpackError::TrailingBytes),
            core::cmp::Ordering::Equal => data.to_vec(),
        }
    };
    Ok(File {
        name: safe_file_name(name),
        media_type: clean_media_type(media_type),
        bytes,
        sha256: sha,
        deflated,
        snippet: flags & FLAG_SNIPPET != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn round_trip_stored_and_deflated() {
        let small = b"hello, light";
        let f = unpack(&pack("hi.txt", "text/plain", small).unwrap()).unwrap();
        assert_eq!((f.name.as_str(), f.media_type.as_str()), ("hi.txt", "text/plain"));
        assert_eq!(f.bytes, small);
        assert!(!f.deflated && !f.snippet && f.verify());

        let text = "over light ✓\n".repeat(500);
        let c = pack("t.txt", "text/plain", text.as_bytes()).unwrap();
        assert!(c.len() < text.len() / 4);
        let f = unpack(&c).unwrap();
        assert!(f.deflated && f.verify());
        assert_eq!(f.bytes, text.as_bytes());
    }

    #[test]
    fn incompressible_data_is_stored() {
        let mut x = 0x1234_5678u32;
        let noise: Vec<u8> = (0..4000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let c = pack("n.bin", "", &noise).unwrap();
        assert_eq!(c.len(), HEADER_LEN + "n.bin".len() + DEFAULT_MEDIA_TYPE.len() + 4000);
        let f = unpack(&c).unwrap();
        assert!(!f.deflated && f.verify());
        assert_eq!(f.media_type, DEFAULT_MEDIA_TYPE);
    }

    #[test]
    fn snippets() {
        let f = unpack(&pack_snippet("hi there").unwrap()).unwrap();
        assert_eq!(f.snippet_text(), Some("hi there"));
        assert_eq!(f.name, SNIPPET_FILE_NAME);
        let f = unpack(&pack("a.txt", "text/plain", b"hi").unwrap()).unwrap();
        assert_eq!(f.snippet_text(), None);
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("C:\\Users\\x\\report.pdf"), "report.pdf");
        assert_eq!(safe_file_name("a\u{0}b\u{7}c.txt"), "abc.txt");
        assert_eq!(safe_file_name("  spaced.txt  "), "spaced.txt");
        for bad in ["", ".", "..", "dir/", " \t "] {
            assert_eq!(safe_file_name(bad), DEFAULT_FILE_NAME, "{bad:?}");
        }
        let long = "é".repeat(300);
        let s = safe_file_name(&long);
        assert!(s.len() <= 255 && s.chars().all(|c| c == 'é'));
    }

    #[test]
    fn a_hostile_name_inside_a_container_is_cleaned_on_unpack() {
        let mut c = pack("x", "text/plain", b"data").unwrap();
        // Replace the one-byte name "x" with "/" (still one byte).
        c[HEADER_LEN] = b'/';
        assert_eq!(unpack(&c).unwrap().name, DEFAULT_FILE_NAME);
    }

    #[test]
    fn damaged_containers_are_refused() {
        let c = pack("a.txt", "text/plain", &vec![b'z'; 2000]).unwrap();
        assert_eq!(unpack(&c[..10]), Err(UnpackError::Truncated));
        let mut bad = c.clone();
        bad[0] = b'X';
        assert_eq!(unpack(&bad), Err(UnpackError::BadMagic));
        let mut bad = c.clone();
        bad[4] |= 0x80;
        assert_eq!(unpack(&bad), Err(UnpackError::UnknownFlags(0x80)));
        let mut bad = c.clone();
        bad[9..13].copy_from_slice(&(MAX_FILE_BYTES as u32 + 1).to_le_bytes());
        assert_eq!(unpack(&bad), Err(UnpackError::TooLarge));
        // A deflate bomb can't inflate past the declared length.
        let mut bad = c.clone();
        bad[9..13].copy_from_slice(&100u32.to_le_bytes());
        assert_eq!(unpack(&bad), Err(UnpackError::Inflate));

        let s = pack("a", "t", b"abc").unwrap();
        assert_eq!(unpack(&s[..s.len() - 1]), Err(UnpackError::Truncated));
        let mut long = s.clone();
        long.push(0);
        assert_eq!(unpack(&long), Err(UnpackError::TrailingBytes));

        let mut tampered = s.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(!unpack(&tampered).unwrap().verify());
    }

    #[test]
    fn an_empty_file_packs() {
        let f = unpack(&pack("e", "x/y", &[]).unwrap()).unwrap();
        assert!(f.bytes.is_empty() && f.verify());
    }
}
