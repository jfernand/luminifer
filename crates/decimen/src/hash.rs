//! The integer hashes and PRNG the wire format is defined in terms of.
//!
//! These are not utilities. Sender and receiver derive every frame's block
//! subset independently from them and never compare notes, so a change here is
//! a silent, total wire-format break.

/// 32-bit FNV-1a, as carried in the frame header's `payloadFnv` field.
pub fn fnv1a(bytes: &[u8]) -> u32 {
    let mut h = Fnv1a::new();
    h.update(bytes);
    h.finish()
}

/// Incremental 32-bit FNV-1a.
#[derive(Clone, Copy, Debug)]
pub struct Fnv1a(u32);

impl Fnv1a {
    /// A fresh hasher at the FNV offset basis.
    pub const fn new() -> Self {
        Self(0x811c_9dc5)
    }

    /// Feed more bytes.
    pub fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u32::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0193);
        }
    }

    /// The hash of everything fed so far.
    pub const fn finish(&self) -> u32 {
        self.0
    }
}

impl Default for Fnv1a {
    fn default() -> Self {
        Self::new()
    }
}

/// splitmix32: the PRNG that drives repair-frame composition.
#[derive(Clone, Debug)]
pub struct SplitMix32(u32);

impl SplitMix32 {
    /// Seed the generator.
    pub const fn new(seed: u32) -> Self {
        Self(seed)
    }

    /// Next 32-bit output.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9);
        let mut t = self.0 ^ (self.0 >> 16);
        t = t.wrapping_mul(0x21f0_aaad);
        t ^= t >> 15;
        t = t.wrapping_mul(0x735a_2d97);
        t ^= t >> 15;
        t
    }
}

/// Per-frame PRNG seed: mixes the session id and the absolute sequence number,
/// so every session and every carousel cycle draws different repair subsets.
pub(crate) fn frame_seed(session_id: u16, seq: u32) -> u32 {
    let mut h =
        (u32::from(session_id) + 1).wrapping_mul(0x9e37_79b1) ^ seq.wrapping_add(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_reference_values() {
        assert_eq!(fnv1a(b""), 0x811c_9dc5);
        assert_eq!(fnv1a(b"a"), 0xe40c_292c);
        assert_eq!(fnv1a(b"foobar"), 0xbf9c_f968);
    }
}
