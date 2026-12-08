//! RaptorQ (RFC 6330) encoder and decoder, keyed by the wire's `(SBN, ESI)`.
//!
//! Unlike Decimen's LT carousel, no repeating schedule is needed: RaptorQ is
//! near-MDS, so *any* `K` (rarely `K + 1` or `K + 2`) distinct symbols of a
//! block recover it, whether source or repair. The sender's schedule
//! ([`Encoder::payload_id`]) is a systematic sweep followed by an endless run
//! of fresh repair symbols, interleaved round-robin across source blocks.

use raptorq::ObjectTransmissionInformation;

use crate::frame::Geometry;

mod decoder;
mod encoder;
mod error;

pub use decoder::Decoder;
pub use decoder::BlockState;
pub use encoder::Encoder;
pub use error::CodecError;

fn oti(g: &Geometry) -> ObjectTransmissionInformation {
    ObjectTransmissionInformation::new(
        u64::from(g.transfer_length),
        g.symbol_size,
        g.source_blocks,
        1,
        1,
    )
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;
    use super::*;
    use crate::codec::decoder::{Added, BlockState, Decoder};
    use crate::codec::encoder::Encoder;
    use crate::codec::error::CodecError;

    /// SplitMix32, a small public-domain PRNG, for deterministic loss.
    struct SplitMix32(u32);

    impl SplitMix32 {
        fn new(seed: u32) -> Self {
            Self(seed)
        }
        fn next(&mut self) -> u32 {
            self.0 = self.0.wrapping_add(0x9e37_79b9);
            let mut z = self.0;
            z = (z ^ (z >> 16)).wrapping_mul(0x85eb_ca6b);
            z = (z ^ (z >> 13)).wrapping_mul(0xc2b2_ae35);
            z ^ (z >> 16)
        }
    }

    fn payload(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| ((i * 37 + (i >> 8) * 11) & 0xff) as u8)
            .collect()
    }

    fn run(len: usize, t: u16, cap: u32, drop: f64, start: u32) -> (Decoder, u32) {
        let p = payload(len);
        let enc = Encoder::new(&p, t, cap).unwrap();
        let mut dec = Decoder::new(enc.geometry()).unwrap();
        let mut rnd = SplitMix32::new(len as u32);
        let mut seq = start;
        while !dec.is_complete() {
            assert!(seq - start < enc.geometry().total_symbols() * 10 + 100);
            if f64::from(rnd.next()) / 4_294_967_296.0 >= drop {
                let (sbn, esi) = enc.payload_id(seq);
                dec.add(sbn, esi, &enc.encode(sbn, esi));
            }
            seq += 1;
        }
        assert_eq!(dec.payload().unwrap(), p);
        (dec, seq - start)
    }

    #[test]
    fn clean_sweep_needs_exactly_kt() {
        let (dec, seqs) = run(200_000, 1445, 8192, 0.0, 0);
        assert_eq!(u64::from(seqs), dec.frames_new());
        assert_eq!(seqs, dec.geometry().total_symbols());
    }

    #[test]
    fn heavy_loss_still_costs_almost_nothing_in_symbols() {
        for drop in [0.1, 0.3, 0.5] {
            let (dec, _) = run(300_000, 1000, 8192, drop, 0);
            let kt = dec.geometry().total_symbols();
            // Near-MDS: a handful of symbols over Kt per block at most.
            assert!(
                dec.frames_new() <= u64::from(kt) + 3 * u64::from(dec.geometry().source_blocks),
                "{drop}: {} vs {kt}",
                dec.frames_new()
            );
        }
    }

    #[test]
    fn repair_only_receiver_joining_after_the_sweep() {
        let enc_kt = Encoder::new(&payload(50_000), 997, 8192)
            .unwrap()
            .geometry()
            .total_symbols();
        let (dec, _) = run(50_000, 997, 8192, 0.2, enc_kt * 3);
        assert!(dec.frames_new() <= u64::from(enc_kt) + 2);
    }

    #[test]
    fn multiple_source_blocks() {
        let (dec, _) = run(400_000, 512, 300, 0.25, 7);
        assert!(dec.geometry().source_blocks > 1);
    }

    #[test]
    fn symbol_states_show_the_solve() {
        let p = payload(20_000);
        let enc = Encoder::new(&p, 1000, 8192).unwrap();
        let kt = enc.geometry().total_symbols();
        let mut dec = Decoder::new(enc.geometry()).unwrap();
        // Source symbols 0..kt except 3 and 7, then repairs.
        for esi in (0..kt).filter(|e| *e != 3 && *e != 7) {
            dec.add(0, esi, &enc.encode(0, esi));
        }
        let s = dec.symbol_states();
        assert_eq!(
            (s[3], s[7], s[0]),
            (
                BlockState::Missing,
                BlockState::Missing,
                BlockState::Received
            )
        );
        let mut esi = kt;
        while !dec.is_complete() {
            dec.add(0, esi, &enc.encode(0, esi));
            esi += 1;
        }
        let s = dec.symbol_states();
        assert_eq!((s[3], s[7]), (BlockState::Recovered, BlockState::Recovered));
        assert_eq!(
            s.iter().filter(|x| **x == BlockState::Received).count() as u32,
            kt - 2
        );
        assert!(dec.repair_symbols() >= 2);
    }

    #[test]
    fn tiny_payloads_and_bad_input() {
        run(1, 2931, 8192, 0.0, 0);
        run(7, 3, 8192, 0.5, 0);
        assert_eq!(
            Encoder::new(&[0; 70_000], 1, 256).err(),
            Some(CodecError::TooManyBlocks { needed: 274 })
        );
        let mut dec = Decoder::new(Geometry {
            transfer_length: 10,
            symbol_size: 5,
            source_blocks: 1,
        })
        .unwrap();
        assert_eq!(dec.add(1, 0, &[0; 5]), Added::Invalid);
        assert_eq!(dec.add(0, 0, &[0; 4]), Added::Invalid);
        assert_eq!(dec.add(0, 0, &[0; 5]), Added::Buffered);
        assert_eq!(dec.add(0, 0, &[0; 5]), Added::Duplicate);
    }
}
