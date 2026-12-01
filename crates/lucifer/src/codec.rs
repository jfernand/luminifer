//! RaptorQ (RFC 6330) encoder and decoder, keyed by the wire's `(SBN, ESI)`.
//!
//! Unlike Decimen's LT carousel, no repeating schedule is needed: RaptorQ is
//! near-MDS, so *any* `K` (rarely `K + 1` or `K + 2`) distinct symbols of a
//! block recover it, whether source or repair. The sender's schedule
//! ([`Encoder::payload_id`]) is a systematic sweep followed by an endless run
//! of fresh repair symbols, interleaved round-robin across source blocks.

use alloc::{collections::BTreeSet, vec, vec::Vec};
use core::fmt;

use raptorq::{
    EncodingPacket, ObjectTransmissionInformation, PayloadId, SourceBlockDecoder,
    SourceBlockEncoder,
};

/// What is known about one source symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockState {
    /// Not known yet.
    Missing,
    /// Received in its own frame.
    Received,
    /// Recovered by decoding its block.
    Recovered,
}

use crate::frame::{ESI_LIMIT, Geometry, MAX_SOURCE_SYMBOLS_PER_BLOCK};

/// Errors constructing an [`Encoder`] or [`Decoder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecError {
    /// Empty payload, zero symbol size, or a block-size cap of zero.
    Empty,
    /// The payload needs more than 255 source blocks at this symbol size and
    /// block cap.
    TooManyBlocks {
        /// Blocks needed.
        needed: u32,
    },
    /// The payload is longer than a u32.
    TooLarge,
    /// The OTI is not encodable (see [`Geometry::is_valid`]).
    Geometry,
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty payload or zero symbol size"),
            Self::TooManyBlocks { needed } => write!(
                f,
                "payload needs {needed} source blocks, the wire allows 255"
            ),
            Self::TooLarge => f.write_str("payload longer than 4 GiB"),
            Self::Geometry => f.write_str("invalid RaptorQ geometry"),
        }
    }
}

impl core::error::Error for CodecError {}

fn oti(g: &Geometry) -> ObjectTransmissionInformation {
    ObjectTransmissionInformation::new(
        u64::from(g.transfer_length),
        g.symbol_size,
        g.source_blocks,
        1,
        1,
    )
}

/// RaptorQ encoder over a whole object. Construction does the expensive part
/// (intermediate-symbol generation for every block); each symbol after that is
/// cheap and can be produced for any `(SBN, ESI)` in any order.
pub struct Encoder {
    geometry: Geometry,
    /// `Kt * T` bytes, zero-padded; source symbols are sliced straight out.
    source: Vec<u8>,
    blocks: Vec<SourceBlockEncoder>,
}

impl Encoder {
    /// Encode `payload` with `symbol_size`-byte symbols and at most
    /// `max_block_symbols` source symbols per block (capped at K'max).
    pub fn new(
        payload: &[u8],
        symbol_size: u16,
        max_block_symbols: u32,
    ) -> Result<Self, CodecError> {
        if payload.is_empty() || symbol_size == 0 || max_block_symbols == 0 {
            return Err(CodecError::Empty);
        }
        let transfer_length = u32::try_from(payload.len()).map_err(|_| CodecError::TooLarge)?;
        let kt = transfer_length.div_ceil(u32::from(symbol_size));
        let needed = kt.div_ceil(max_block_symbols.min(MAX_SOURCE_SYMBOLS_PER_BLOCK));
        let source_blocks =
            u8::try_from(needed).map_err(|_| CodecError::TooManyBlocks { needed })?;
        let geometry = Geometry {
            transfer_length,
            symbol_size,
            source_blocks,
        };
        debug_assert!(geometry.is_valid());

        let t = usize::from(symbol_size);
        let mut source = vec![0u8; kt as usize * t];
        source[..payload.len()].copy_from_slice(payload);
        let config = oti(&geometry);
        let blocks = (0..source_blocks)
            .map(|sbn| {
                let start = geometry.block_first_symbol(sbn) as usize * t;
                let len = geometry.block_symbols(sbn) as usize * t;
                SourceBlockEncoder::new(sbn, &config, &source[start..start + len])
            })
            .collect();
        Ok(Self {
            geometry,
            source,
            blocks,
        })
    }

    /// The object transmission information.
    pub fn geometry(&self) -> Geometry {
        self.geometry
    }

    /// The `(SBN, ESI)` the sender emits at position `seq`: blocks round-robin,
    /// source symbols first, then repair symbols, wrapping the 24-bit ESI space.
    pub fn payload_id(&self, seq: u32) -> (u8, u32) {
        let z = u32::from(self.geometry.source_blocks);
        ((seq % z) as u8, (seq / z) % ESI_LIMIT)
    }

    /// Positions per full systematic sweep (every source symbol once).
    pub fn sweep_length(&self) -> u32 {
        self.geometry.block_symbols(0) * u32::from(self.geometry.source_blocks)
    }

    /// Write symbol `(sbn, esi)` into `out[..T]`.
    ///
    /// # Panics
    ///
    /// If `sbn >= Z`, `esi >= 2^24`, or `out` is shorter than `T`.
    pub fn encode_into(&self, sbn: u8, esi: u32, out: &mut [u8]) {
        assert!(esi < ESI_LIMIT, "ESI is 24-bit");
        let t = usize::from(self.geometry.symbol_size);
        let k = self.geometry.block_symbols(sbn);
        if esi < k {
            let start = (self.geometry.block_first_symbol(sbn) + esi) as usize * t;
            out[..t].copy_from_slice(&self.source[start..start + t]);
        } else {
            let packet = self.blocks[usize::from(sbn)]
                .repair_packets(esi - k, 1)
                .pop()
                .expect("one packet");
            out[..t].copy_from_slice(packet.data());
        }
    }

    /// Symbol `(sbn, esi)` as a new vector.
    pub fn encode(&self, sbn: u8, esi: u32) -> Vec<u8> {
        let mut out = vec![0; usize::from(self.geometry.symbol_size)];
        self.encode_into(sbn, esi, &mut out);
        out
    }
}

impl fmt::Debug for Encoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Encoder")
            .field("geometry", &self.geometry)
            .finish_non_exhaustive()
    }
}

/// What [`Decoder::add`] did with a symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    /// This `(SBN, ESI)` was seen before.
    Duplicate,
    /// New, but its block was already recovered.
    Redundant,
    /// Stored; its block still needs more symbols.
    Buffered,
    /// This symbol completed its block.
    BlockDecoded,
    /// `sbn` out of range or symbol of the wrong length; ignored.
    Invalid,
}

enum Block {
    Pending(SourceBlockDecoder),
    Done,
}

/// RaptorQ decoder for one object.
pub struct Decoder {
    geometry: Geometry,
    data: Vec<u8>,
    blocks: Vec<Block>,
    seen: Vec<BTreeSet<u32>>,
    blocks_done: usize,
    frames_new: u64,
    frames_dup: u64,
    frames_redundant: u64,
}

impl Decoder {
    /// A decoder for `geometry`.
    pub fn new(geometry: Geometry) -> Result<Self, CodecError> {
        if !geometry.is_valid() {
            return Err(CodecError::Geometry);
        }
        let config = oti(&geometry);
        let t = u64::from(geometry.symbol_size);
        let z = geometry.source_blocks;
        Ok(Self {
            geometry,
            data: vec![0; geometry.total_symbols() as usize * usize::from(geometry.symbol_size)],
            blocks: (0..z)
                .map(|sbn| {
                    Block::Pending(SourceBlockDecoder::new(
                        sbn,
                        &config,
                        u64::from(geometry.block_symbols(sbn)) * t,
                    ))
                })
                .collect(),
            seen: (0..z).map(|_| BTreeSet::new()).collect(),
            blocks_done: 0,
            frames_new: 0,
            frames_dup: 0,
            frames_redundant: 0,
        })
    }

    /// The OTI being decoded.
    pub fn geometry(&self) -> Geometry {
        self.geometry
    }

    /// Source blocks recovered so far.
    pub fn blocks_done(&self) -> usize {
        self.blocks_done
    }

    /// Distinct `(SBN, ESI)` received.
    pub fn frames_new(&self) -> u64 {
        self.frames_new
    }

    /// Repeated `(SBN, ESI)` received.
    pub fn frames_dup(&self) -> u64 {
        self.frames_dup
    }

    /// New symbols for blocks that were already recovered.
    pub fn frames_redundant(&self) -> u64 {
        self.frames_redundant
    }

    /// What is known about each source symbol of the object, in order:
    /// received directly, recovered by decoding its block, or missing. Repair
    /// symbols have no place in this map; see [`Self::repair_symbols`].
    pub fn symbol_states(&self) -> Vec<BlockState> {
        let mut out = Vec::with_capacity(self.geometry.total_symbols() as usize);
        for (b, block) in self.blocks.iter().enumerate() {
            let done = matches!(block, Block::Done);
            for esi in 0..self.geometry.block_symbols(b as u8) {
                out.push(if self.seen[b].contains(&esi) {
                    BlockState::Received
                } else if done {
                    BlockState::Recovered
                } else {
                    BlockState::Missing
                });
            }
        }
        out
    }

    /// Distinct repair symbols received, over all blocks.
    pub fn repair_symbols(&self) -> u64 {
        (0..self.blocks.len())
            .map(|b| {
                self.seen[b]
                    .range(self.geometry.block_symbols(b as u8)..)
                    .count() as u64
            })
            .sum()
    }

    /// Every block recovered.
    pub fn is_complete(&self) -> bool {
        self.blocks_done == self.blocks.len()
    }

    /// Feed one symbol.
    ///
    /// When a block reaches `K` symbols, this runs the RaptorQ solver on the
    /// calling thread (and again on each further symbol in the rare case the
    /// first attempt is rank-deficient).
    pub fn add(&mut self, sbn: u8, esi: u32, symbol: &[u8]) -> Added {
        let b = usize::from(sbn);
        if b >= self.blocks.len()
            || esi >= ESI_LIMIT
            || symbol.len() != usize::from(self.geometry.symbol_size)
        {
            return Added::Invalid;
        }
        if !self.seen[b].insert(esi) {
            self.frames_dup += 1;
            return Added::Duplicate;
        }
        self.frames_new += 1;
        let Block::Pending(dec) = &mut self.blocks[b] else {
            self.frames_redundant += 1;
            return Added::Redundant;
        };
        let packet = EncodingPacket::new(PayloadId::new(sbn, esi), symbol.to_vec());
        let Some(block) = dec.decode(core::iter::once(packet)) else {
            return Added::Buffered;
        };
        let start =
            self.geometry.block_first_symbol(sbn) as usize * usize::from(self.geometry.symbol_size);
        self.data[start..start + block.len()].copy_from_slice(&block);
        self.blocks[b] = Block::Done;
        self.blocks_done += 1;
        Added::BlockDecoded
    }

    /// The recovered object, once complete.
    pub fn payload(&self) -> Option<&[u8]> {
        self.is_complete()
            .then(|| &self.data[..self.geometry.transfer_length as usize])
    }
}

impl fmt::Debug for Decoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decoder")
            .field("geometry", &self.geometry)
            .field("blocks_done", &self.blocks_done)
            .field("frames_new", &self.frames_new)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
