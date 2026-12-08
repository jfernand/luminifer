//! FNV-1a, 32-bit: the frame header's check on the recovered container.
//!
//! FNV-1a is a public-domain hash by Fowler, Noll and Vo. It is not
//! cryptographic; it only has to catch a container that decoded wrongly. The
//! file itself is checked with SHA-256 (see [`crate::container`]).

const OFFSET_BASIS: u32 = 0x811c_9dc5;
const PRIME: u32 = 0x0100_0193;

/// FNV-1a of `bytes`.
pub fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(OFFSET_BASIS, |h, &b| (h ^ u32::from(b)).wrapping_mul(PRIME))
}

#[cfg(test)]
mod tests {
    use super::fnv1a;

    #[test]
    fn published_vectors() {
        // From the FNV reference test suite.
        assert_eq!(fnv1a(b""), 0x811c_9dc5);
        assert_eq!(fnv1a(b"a"), 0xe40c_292c);
        assert_eq!(fnv1a(b"foobar"), 0xbf9c_f968);
    }
}
