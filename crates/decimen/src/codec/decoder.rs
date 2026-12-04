use crate::codec;
use crate::codec::{FountainError};
use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use crate::codec::composition::{frame_composition, REPAIR_DEGREE_MAX};

struct Pending {
    /// Still-unsolved blocks this frame covers; always at least 2 while stored.
    idx: Vec<u16>,
    data: Box<[u8]>,
}

/// What [`Decoder::add`] did with a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    /// This `seq` was seen before.
    Duplicate,
    /// New `seq`, but it carried nothing new (all its blocks were solved, or
    /// the decoder was already complete).
    Redundant,
    /// Stored, waiting for more blocks to peel it.
    Buffered,
    /// Solved this many blocks (including any peeling cascade).
    Solved(usize),
}
/// What a receiver knows about one source block (or, for RaptorQ, one source
/// symbol), for drawing a map of the transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockState {
    /// Not known yet.
    Missing,
    /// Arrived directly: a systematic frame (or source symbol) carried it.
    Received,
    /// Reconstructed from repair frames.
    Recovered,
}


/// Peeling decoder for one stream.
pub struct Decoder {
    num_blocks: u16, // number of blocks in stream
    block_length: u16, // length of each block
    session_id: u16,
    total_length: u32, // length of the payload
    data: Box<[u8]>,
    solved: Box<[bool]>,
    /// Blocks solved by a frame that carried them alone.
    direct: Box<[bool]>,
    solved_count: usize,
    /// Pending-frame ids waiting on each block. Ids are never reused, so a
    /// stale id (its slot already `None`) is simply skipped.
    by_block: Vec<Vec<u32>>,
    pending: Vec<Option<Pending>>,
    seen: BTreeSet<u32>,
    new_frames: u64,
    duplicate_frames: u64,
    redundant_frames: u64,
}

impl Decoder {
    /// A decoder for a stream of `k` blocks of `block_len` bytes carrying a
    /// `total_len`-byte payload. `k` must equal `ceil(total_len / block_len)`
    /// (or 1 for an empty payload).
    pub fn new(
        num_blocks: u16,
        block_length: u16,
        session_id: u16,
        total_length: u32,
    ) -> Result<Self, FountainError> {
        if block_length == 0 {
            return Err(FountainError::ZeroBlockLen);
        }
        if num_blocks == 0 {
            return Err(FountainError::ZeroBlocks);
        }
        let block_length_usize = usize::from(block_length);
        if (total_length as usize).div_ceil(block_length_usize).max(1) != usize::from(num_blocks) {
            return Err(FountainError::Geometry);
        }
        let num_blocks_usize = usize::from(num_blocks);
        Ok(Self {
            num_blocks,
            block_length,
            session_id,
            total_length,
            data: vec![0; num_blocks_usize * block_length_usize].into_boxed_slice(),
            solved: vec![false; num_blocks_usize].into_boxed_slice(),
            direct: vec![false; num_blocks_usize].into_boxed_slice(),
            solved_count: 0,
            by_block: (0..num_blocks_usize).map(|_| Vec::new()).collect(),
            pending: Vec::new(),
            seen: BTreeSet::new(),
            new_frames: 0,
            duplicate_frames: 0,
            redundant_frames: 0,
        })
    }

    /// Source block count.
    pub fn num_blocks(&self) -> u16 {
        self.num_blocks
    }

    /// Blocks solved so far.
    pub fn solved_count(&self) -> usize {
        self.solved_count
    }

    /// Distinct sequence numbers received.
    pub fn new_frames(&self) -> u64 {
        self.new_frames
    }

    /// Repeated sequence numbers received.
    pub fn duplicate_frames(&self) -> u64 {
        self.duplicate_frames
    }

    /// New sequence numbers that carried no new information. Progress should
    /// be shown as `frames_new - frames_redundant`, not raw arrivals.
    pub fn redundant_frames(&self) -> u64 {
        self.redundant_frames
    }

    /// What is known about block `b`.
    ///
    /// # Panics
    ///
    /// If `b >= k`.
    pub fn block_state(&self, block_index: u16) -> BlockState {
        let idx = usize::from(block_index);
        match (self.solved[idx], self.direct[idx]) {
            (false, _) => BlockState::Missing,
            (true, true) => BlockState::Received,
            (true, false) => BlockState::Recovered,
        }
    }

    /// [`Self::block_state`] for every block, in order.
    pub fn block_states(&self) -> Vec<BlockState> {
        (0..self.num_blocks).map(|b| self.block_state(b)).collect()
    }

    /// Every block is solved.
    pub fn is_complete(&self) -> bool {
        self.solved_count >= usize::from(self.num_blocks)
    }

    /// Feed one frame's block. `block` should be exactly `block_len` bytes;
    /// a shorter one is zero-extended, a longer one truncated.
    pub fn add(&mut self, seq: u32, block: &[u8]) -> Added {
        if !self.seen.insert(seq) {
            self.duplicate_frames += 1;
            return Added::Duplicate;
        }
        self.new_frames += 1;
        if self.is_complete() {
            return Added::Redundant;
        }

        let block_len = usize::from(self.block_length);
        let mut data = vec![0u8; block_len].into_boxed_slice();
        let n = block.len().min(block_len);
        data[..n].copy_from_slice(&block[..n]);

        let mut idx = Vec::with_capacity(REPAIR_DEGREE_MAX as usize);
        let composition = frame_composition(self.num_blocks, self.session_id, seq);
        if composition.is_systematic() && !self.solved[usize::from(composition[0])] {
            self.direct[usize::from(composition[0])] = true;
        }
        for &b in composition.iter() {
            if self.solved[usize::from(b)] {
                let off = usize::from(b) * block_len;
                codec::xor_into(&mut data, &self.data[off..off + block_len]);
            } else {
                idx.push(b);
            }
        }

        match idx.len() {
            0 => {
                self.redundant_frames += 1;
                Added::Redundant
            }
            1 => Added::Solved(self.resolve(idx[0], data)),
            _ => {
                let id = self.pending.len() as u32;
                for &b in &idx {
                    self.by_block[usize::from(b)].push(id);
                }
                self.pending.push(Some(Pending { idx, data }));
                Added::Buffered
            }
        }
    }

    /// Peeling cascade: solve a block, reduce every frame waiting on it, repeat.
    fn resolve(&mut self, b0: u16, w0: Box<[u8]>) -> usize {
        let bl = usize::from(self.block_length);
        let mut queue = vec![(b0, w0)];
        let mut newly = 0;
        while let Some((b, w)) = queue.pop() {
            let bu = usize::from(b);
            if self.solved[bu] {
                continue;
            }
            let range = bu * bl..(bu + 1) * bl;
            self.data[range.clone()].copy_from_slice(&w);
            self.solved[bu] = true;
            self.solved_count += 1;
            newly += 1;

            for id in core::mem::take(&mut self.by_block[bu]) {
                let Some(pf) = self.pending[id as usize].as_mut() else {
                    continue;
                };
                codec::xor_into(&mut pf.data, &self.data[range.clone()]);
                pf.idx.retain(|&x| x != b);
                if pf.idx.len() == 1 {
                    let r = pf.idx[0];
                    let pf = self.pending[id as usize]
                        .take()
                        .expect("slot checked above");
                    if !self.solved[usize::from(r)] {
                        queue.push((r, pf.data));
                    }
                }
            }
        }
        if self.is_complete() {
            // Nothing left to peel; drop the bookkeeping.
            self.pending = Vec::new();
            self.by_block = Vec::new();
        }
        newly
    }

    /// The recovered payload, once complete.
    pub fn payload(&self) -> Option<&[u8]> {
        self.is_complete()
            .then(|| &self.data[..self.total_length as usize])
    }

    /// Take the recovered payload, once complete.
    #[allow(clippy::result_large_err)] // hands the decoder back intact
    pub fn into_payload(self) -> Result<Vec<u8>, Self> {
        if !self.is_complete() {
            return Err(self);
        }
        let mut v = self.data.into_vec();
        v.truncate(self.total_length as usize);
        Ok(v)
    }
}

impl fmt::Debug for Decoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decoder")
            .field("num_blocks", &self.num_blocks)
            .field("block_length", &self.block_length)
            .field("session_id", &self.session_id)
            .field("total_length", &self.total_length)
            .field("solved", &self.solved_count)
            .field("new_frames", &self.new_frames)
            .finish_non_exhaustive()
    }
}