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

use alloc::{boxed::Box, collections::BTreeSet, vec, vec::Vec};
use core::{fmt, ops::Deref};

use crate::frame::MAX_SOURCE_BLOCKS;
use crate::hash::{SplitMix32, frame_seed};

const REPAIR_DEGREE_MIN: u32 = 4;
const REPAIR_DEGREE_MAX: u32 = 24;

/// Frames per carousel cycle: one sweep of `k` blocks plus `k` repair frames.
pub const fn cycle_length(k: u16) -> u32 {
    2 * k as u32
}

/// The source block indices XORed into one frame. Never allocates.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Composition {
    len: u8,
    idx: [u16; REPAIR_DEGREE_MAX as usize],
}

impl Composition {
    fn single(b: u16) -> Self {
        let mut idx = [0; REPAIR_DEGREE_MAX as usize];
        idx[0] = b;
        Self { len: 1, idx }
    }

    /// Whether this is a systematic (single-block) frame.
    pub fn is_systematic(&self) -> bool {
        self.len == 1
    }
}

impl Deref for Composition {
    type Target = [u16];
    fn deref(&self) -> &[u16] {
        &self.idx[..usize::from(self.len)]
    }
}

impl fmt::Debug for Composition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// Block subset for frame `seq` of a `k`-block stream: systematic during the
/// sweep, mid-degree repair after.
///
/// # Panics
///
/// If `k == 0`.
pub fn frame_composition(k: u16, session_id: u16, seq: u32) -> Composition {
    assert!(k > 0, "k must be at least 1");
    let pos = seq % cycle_length(k);
    if pos < u32::from(k) {
        return Composition::single(pos as u16);
    }
    let k32 = u32::from(k);
    let mut rnd = SplitMix32::new(frame_seed(session_id, seq));
    let degree =
        k32.min(REPAIR_DEGREE_MIN + rnd.next() % (REPAIR_DEGREE_MAX - REPAIR_DEGREE_MIN + 1)) as u8;
    let mut c = Composition {
        len: 0,
        idx: [0; REPAIR_DEGREE_MAX as usize],
    };
    while c.len < degree {
        let b = (rnd.next() % k32) as u16;
        if !c.contains(&b) {
            c.idx[usize::from(c.len)] = b;
            c.len += 1;
        }
    }
    c
}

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
            xor_into(out, &self.blocks[off..off + bl]);
        }
    }

    /// The block for `seq`, exactly `block_len` bytes.
    pub fn encode(&self, seq: u32) -> Vec<u8> {
        let mut out = vec![0; usize::from(self.block_len)];
        self.encode_into(seq, &mut out);
        out
    }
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

struct Pending {
    /// Still-unsolved blocks this frame covers; always at least 2 while stored.
    idx: Vec<u16>,
    data: Box<[u8]>,
}

/// Peeling decoder for one stream.
pub struct Decoder {
    k: u16,
    block_len: u16,
    session_id: u16,
    total_len: u32,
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
    frames_new: u64,
    frames_dup: u64,
    frames_redundant: u64,
}

impl Decoder {
    /// A decoder for a stream of `k` blocks of `block_len` bytes carrying a
    /// `total_len`-byte payload. `k` must equal `ceil(total_len / block_len)`
    /// (or 1 for an empty payload).
    pub fn new(
        k: u16,
        block_len: u16,
        session_id: u16,
        total_len: u32,
    ) -> Result<Self, FountainError> {
        if block_len == 0 {
            return Err(FountainError::ZeroBlockLen);
        }
        if k == 0 {
            return Err(FountainError::ZeroBlocks);
        }
        let bl = usize::from(block_len);
        if (total_len as usize).div_ceil(bl).max(1) != usize::from(k) {
            return Err(FountainError::Geometry);
        }
        let ku = usize::from(k);
        Ok(Self {
            k,
            block_len,
            session_id,
            total_len,
            data: vec![0; ku * bl].into_boxed_slice(),
            solved: vec![false; ku].into_boxed_slice(),
            direct: vec![false; ku].into_boxed_slice(),
            solved_count: 0,
            by_block: (0..ku).map(|_| Vec::new()).collect(),
            pending: Vec::new(),
            seen: BTreeSet::new(),
            frames_new: 0,
            frames_dup: 0,
            frames_redundant: 0,
        })
    }

    /// Source block count.
    pub fn k(&self) -> u16 {
        self.k
    }

    /// Blocks solved so far.
    pub fn solved_count(&self) -> usize {
        self.solved_count
    }

    /// Distinct sequence numbers received.
    pub fn frames_new(&self) -> u64 {
        self.frames_new
    }

    /// Repeated sequence numbers received.
    pub fn frames_dup(&self) -> u64 {
        self.frames_dup
    }

    /// New sequence numbers that carried no new information. Progress should
    /// be shown as `frames_new - frames_redundant`, not raw arrivals.
    pub fn frames_redundant(&self) -> u64 {
        self.frames_redundant
    }

    /// What is known about block `b`.
    ///
    /// # Panics
    ///
    /// If `b >= k`.
    pub fn block_state(&self, b: u16) -> BlockState {
        let b = usize::from(b);
        match (self.solved[b], self.direct[b]) {
            (false, _) => BlockState::Missing,
            (true, true) => BlockState::Received,
            (true, false) => BlockState::Recovered,
        }
    }

    /// [`Self::block_state`] for every block, in order.
    pub fn block_states(&self) -> Vec<BlockState> {
        (0..self.k).map(|b| self.block_state(b)).collect()
    }

    /// Every block is solved.
    pub fn is_complete(&self) -> bool {
        self.solved_count >= usize::from(self.k)
    }

    /// Feed one frame's block. `block` should be exactly `block_len` bytes;
    /// a shorter one is zero-extended, a longer one truncated.
    pub fn add(&mut self, seq: u32, block: &[u8]) -> Added {
        if !self.seen.insert(seq) {
            self.frames_dup += 1;
            return Added::Duplicate;
        }
        self.frames_new += 1;
        if self.is_complete() {
            return Added::Redundant;
        }

        let bl = usize::from(self.block_len);
        let mut data = vec![0u8; bl].into_boxed_slice();
        let n = block.len().min(bl);
        data[..n].copy_from_slice(&block[..n]);

        let mut idx = Vec::with_capacity(REPAIR_DEGREE_MAX as usize);
        let composition = frame_composition(self.k, self.session_id, seq);
        if composition.is_systematic() && !self.solved[usize::from(composition[0])] {
            self.direct[usize::from(composition[0])] = true;
        }
        for &b in composition.iter() {
            if self.solved[usize::from(b)] {
                let off = usize::from(b) * bl;
                xor_into(&mut data, &self.data[off..off + bl]);
            } else {
                idx.push(b);
            }
        }

        match idx.len() {
            0 => {
                self.frames_redundant += 1;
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
        let bl = usize::from(self.block_len);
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
                xor_into(&mut pf.data, &self.data[range.clone()]);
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
            .then(|| &self.data[..self.total_len as usize])
    }

    /// Take the recovered payload, once complete.
    #[allow(clippy::result_large_err)] // hands the decoder back intact
    pub fn into_payload(self) -> Result<Vec<u8>, Self> {
        if !self.is_complete() {
            return Err(self);
        }
        let mut v = self.data.into_vec();
        v.truncate(self.total_len as usize);
        Ok(v)
    }
}

impl fmt::Debug for Decoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decoder")
            .field("k", &self.k)
            .field("block_len", &self.block_len)
            .field("session_id", &self.session_id)
            .field("total_len", &self.total_len)
            .field("solved", &self.solved_count)
            .field("frames_new", &self.frames_new)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::{SplitMix32, fnv1a};

    /// Upstream's deterministic filler; the fingerprints are recorded against it.
    fn test_payload(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| ((i * 37 + (i >> 8) * 11) & 0xff) as u8)
            .collect()
    }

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

    #[test]
    fn composition_is_systematic_then_mid_degree() {
        for k in [1u16, 17, 179, 4096] {
            for pos in [0, k / 2, k - 1] {
                assert_eq!(&*frame_composition(k, 9, u32::from(pos)), &[pos]);
                assert_eq!(
                    &*frame_composition(k, 9, u32::from(pos) + 6 * cycle_length(k)),
                    &[pos]
                );
            }
            for seq in [u32::from(k), u32::from(k) + 1, 2 * u32::from(k) - 1] {
                let c = frame_composition(k, 9, seq);
                assert!(c.len() >= usize::from(k.min(4)) && c.len() <= usize::from(k.min(24)));
                let mut s: Vec<_> = c.to_vec();
                s.sort();
                s.dedup();
                assert_eq!(s.len(), c.len());
                assert!(c.iter().all(|&b| b < k));
            }
        }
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
        let k = f64::from(dec.k());
        assert!(
            f64::from(seq) / k < 2.8,
            "wall clock {}",
            f64::from(seq) / k
        );
        assert!(dec.frames_new() as f64 / k < 1.8);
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
        assert_eq!(dec.frames_new(), u64::from(enc.k()));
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
            (dec.frames_new(), dec.frames_dup(), dec.frames_redundant()),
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
