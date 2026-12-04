use alloc::boxed::Box;
use crate::codec;
use crate::codec::{ FountainError};
use crate::frame::MAX_SOURCE_BLOCKS;
use alloc::vec;
use alloc::vec::Vec;
use crate::codec::composition::frame_composition;

/// Produces fountain blocks for any sequence number. Stateless per call, so
/// frames can be generated in any order, in parallel, or on demand.
#[derive(Clone)]
pub struct Encoder {
    k: u16,
    block_len: u16,
    session_id: u16,
    /// `k * block_len` bytes; the tail block is zero-padded.
    blocks: Box<[u8]>,
}

impl Encoder {
    /// Split `payload` into `block_len`-byte source blocks.
    pub fn new(payload: &[u8], block_len: u16, session_id: u16) -> Result<Self, FountainError> {
        if block_len == 0 {
            return Err(FountainError::ZeroBlockLen);
        }
        let bl = usize::from(block_len);
        let needed = payload.len().div_ceil(bl).max(1);
        if needed > MAX_SOURCE_BLOCKS {
            return Err(FountainError::TooManyBlocks { needed });
        }
        let mut blocks = vec![0u8; needed * bl].into_boxed_slice();
        blocks[..payload.len()].copy_from_slice(payload);
        Ok(Self {
            k: needed as u16,
            block_len,
            session_id,
            blocks,
        })
    }

    /// Source block count.
    pub fn k(&self) -> u16 {
        self.k
    }

    /// Bytes per block.
    pub fn block_len(&self) -> u16 {
        self.block_len
    }

    /// Session id the stream is keyed on.
    pub fn session_id(&self) -> u16 {
        self.session_id
    }

    /// Write the block for `seq` into `out[..block_len]`.
    ///
    /// # Panics
    ///
    /// If `out` is shorter than `block_len`.
    pub fn encode_into(&self, seq: u32, out: &mut [u8]) {
        let bl = usize::from(self.block_len);
        let out = &mut out[..bl];
        out.fill(0);
        for &b in frame_composition(self.k, self.session_id, seq).iter() {
            let off = usize::from(b) * bl;
            codec::xor_into(out, &self.blocks[off..off + bl]);
        }
    }

    /// The block for `seq`, exactly `block_len` bytes.
    pub fn encode(&self, seq: u32) -> Vec<u8> {
        let mut out = vec![0; usize::from(self.block_len)];
        self.encode_into(seq, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use crate::codec::tests::test_payload;
    use crate::hash::fnv1a;
    use super::*;
    /// Upstream's deterministic filler; the fingerprints are recorded against it.


    #[test]
    fn encoded_stream_matches_upstream_fingerprints() {
        for (k, block_len, session_id, expected) in [
            (1u16, 64u16, 1u16, 0xf6a1_15c5u32),
            (23, 64, 7, 0x4a5d_3eaa),
            (179, 2933, 4242, 0x54f7_8d05),
            (716, 1445, 65535, 0x75b7_3b85),
        ] {
            let enc = Encoder::new(
                &test_payload(usize::from(k) * usize::from(block_len) - 7),
                block_len,
                session_id,
            )
                .unwrap();
            assert_eq!(enc.k(), k);
            let mut stream = Vec::new();
            for seq in 0..64 {
                stream.extend(enc.encode(seq));
            }
            assert_eq!(fnv1a(&stream), expected, "k={k}");
        }
    }
}