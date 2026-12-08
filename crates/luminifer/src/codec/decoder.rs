use crate::codec::error::CodecError;
use crate::frame::ESI_LIMIT;
use crate::{Geometry, codec};
use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use raptorq::{EncodingPacket, PayloadId, SourceBlockDecoder};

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
        let config = codec::oti(&geometry);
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