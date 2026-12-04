//! Systematic-carousel fountain code (unchanged since wire v2).
//!
//! The sender emits an endless carousel of `2k` frames per cycle: a systematic
//! sweep of all `k` source blocks, then `k` repair frames, each the XOR of a
//! uniform-degree (4–24) pseudorandom block subset derived from the session id
//! and the *absolute* sequence number. A receiver locking on anywhere rebuilds
//! the payload from ~`k` distinct frames at low loss, and repair frames from any
//! cycle patch what loss takes, in any order.
//!
//! [`frame_composition`] is wire format: sender and receiver derive it
//! independently and never compare notes.

use crate::frame::MAX_SOURCE_BLOCKS;
use core::fmt;

mod encoder;
mod decoder;
mod composition;

pub use composition::*;
pub use decoder::*;
pub use encoder::*;

/// Errors constructing an [`Encoder`] or [`Decoder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FountainError {
    /// `block_len` was zero.
    ZeroBlockLen,
    /// `k` was zero.
    ZeroBlocks,
    /// The payload needs more than [`MAX_SOURCE_BLOCKS`] blocks at this block length.
    TooManyBlocks {
        /// Blocks the payload would need.
        needed: usize,
    },
    /// `k` disagrees with `ceil(total_len / block_len)`.
    Geometry,
}

impl fmt::Display for FountainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroBlockLen => f.write_str("block length is zero"),
            Self::ZeroBlocks => f.write_str("block count is zero"),
            Self::TooManyBlocks { needed } => {
                write!(
                    f,
                    "payload needs {needed} blocks, the wire allows {MAX_SOURCE_BLOCKS}"
                )
            }
            Self::Geometry => f.write_str("block count does not match total length / block length"),
        }
    }
}

impl core::error::Error for FountainError {}

fn xor_into(dst: &mut [u8], src: &[u8]) {
    let mut d = dst.chunks_exact_mut(8);
    let mut s = src.chunks_exact(8);
    for (d, s) in (&mut d).zip(&mut s) {
        let x =
            u64::from_ne_bytes(d.try_into().unwrap()) ^ u64::from_ne_bytes(s.try_into().unwrap());
        d.copy_from_slice(&x.to_ne_bytes());
    }
    for (d, s) in d.into_remainder().iter_mut().zip(s.remainder()) {
        *d ^= s;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;
    use super::*;
    use crate::codec::encoder::Encoder;
    use crate::hash::SplitMix32;

    pub fn test_payload(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| ((i * 37 + (i >> 8) * 11) & 0xff) as u8)
            .collect()
    }

    fn round_trip(len: usize, block_len: u16, session: u16, drop_rate: f64) -> (Decoder, u32) {
        let payload = test_payload(len);
        let enc = Encoder::new(&payload, block_len, session).unwrap();
        let mut dec = Decoder::new(enc.k(), block_len, session, len as u32).unwrap();
        let mut rnd = SplitMix32::new(u32::from(session));
        let mut seq = 0;
        while !dec.is_complete() {
            assert!(seq < u32::from(enc.k()) * 80 + 5000);
            if f64::from(rnd.next()) / 4_294_967_296.0 >= drop_rate {
                dec.add(seq, &enc.encode(seq));
            }
            seq += 1;
        }
        assert_eq!(dec.payload().unwrap(), payload);
        (dec, seq)
    }

    #[test]
    fn payloads_survive_exactly() {
        for (len, bl) in [(7, 2933), (2933, 2933), (50_000, 1445), (512 * 1024, 2933)] {
            round_trip(len, bl, 11, 0.0);
        }
    }

    #[test]
    fn loss_costs_time_not_correctness() {
        let (dec, seq) = round_trip(512 * 1024, 2933, 23, 0.3);
        let k = f64::from(dec.num_blocks());
        assert!(
            f64::from(seq) / k < 2.8,
            "wall clock {}",
            f64::from(seq) / k
        );
        assert!(dec.new_frames() as f64 / k < 1.8);
    }

    #[test]
    fn one_clean_sweep_has_zero_overhead() {
        let payload = test_payload(200_000);
        let enc = Encoder::new(&payload, 1445, 55).unwrap();
        let mut dec = Decoder::new(enc.k(), 1445, 55, 200_000).unwrap();
        for seq in 0..u32::from(enc.k()) {
            dec.add(seq, &enc.encode(seq));
        }
        assert!(dec.is_complete());
        assert_eq!(dec.new_frames(), u64::from(enc.k()));
        assert_eq!(dec.into_payload().unwrap(), payload);
    }

    #[test]
    fn frames_decode_in_any_order() {
        let payload = test_payload(200_000);
        let enc = Encoder::new(&payload, 1445, 77).unwrap();
        let mut frames: Vec<u32> = (0..(u32::from(enc.k()) * 5 / 2)).collect();
        let mut rnd = SplitMix32::new(5);
        for i in (1..frames.len()).rev() {
            frames.swap(i, rnd.next() as usize % (i + 1));
        }
        let mut dec = Decoder::new(enc.k(), 1445, 77, 200_000).unwrap();
        for seq in frames {
            dec.add(seq, &enc.encode(seq));
            if dec.is_complete() {
                break;
            }
        }
        assert_eq!(dec.payload().unwrap(), payload);
    }

    #[test]
    fn redundant_and_duplicate_accounting() {
        let payload = test_payload(23 * 64 - 7);
        let enc = Encoder::new(&payload, 64, 77).unwrap();
        let mut dec = Decoder::new(enc.k(), 64, 77, payload.len() as u32).unwrap();
        assert_eq!(dec.add(0, &enc.encode(0)), Added::Solved(1));
        let next = cycle_length(enc.k());
        assert_eq!(dec.add(next, &enc.encode(next)), Added::Redundant);
        assert_eq!(dec.add(next, &enc.encode(next)), Added::Duplicate);
        assert_eq!(
            (dec.new_frames(), dec.duplicate_frames(), dec.redundant_frames()),
            (2, 1, 1)
        );
        assert_eq!(dec.add(1, &enc.encode(1)), Added::Solved(1));
        assert!(dec.payload().is_none());
    }

    #[test]
    fn block_states_tell_received_from_recovered() {
        let payload = test_payload(23 * 64 - 7);
        let enc = Encoder::new(&payload, 64, 77).unwrap();
        let k = u32::from(enc.k());
        let mut dec = Decoder::new(enc.k(), 64, 77, payload.len() as u32).unwrap();
        // Every sweep frame but block 5's, then repairs until done.
        for seq in (0..k).filter(|&s| s != 5) {
            dec.add(seq, &enc.encode(seq));
        }
        assert_eq!(dec.block_state(5), BlockState::Missing);
        let mut seq = k;
        while !dec.is_complete() {
            dec.add(seq, &enc.encode(seq));
            seq += 1;
        }
        let states = dec.block_states();
        assert_eq!(states[5], BlockState::Recovered);
        assert_eq!(
            states
                .iter()
                .filter(|s| **s == BlockState::Received)
                .count(),
            22
        );
    }

    #[test]
    fn geometry_is_checked() {
        assert_eq!(
            Decoder::new(2, 10, 0, 21).unwrap_err(),
            FountainError::Geometry
        );
        assert_eq!(
            Decoder::new(3, 10, 0, 20).unwrap_err(),
            FountainError::Geometry
        );
        assert!(Decoder::new(3, 10, 0, 21).is_ok());
        assert_eq!(
            Encoder::new(&[0; 70_000], 1, 0).err(),
            Some(FountainError::TooManyBlocks { needed: 70_000 })
        );
    }
}
