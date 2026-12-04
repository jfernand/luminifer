use crate::hash::{SplitMix32, frame_seed};
use core::fmt;
use core::ops::Deref;

pub(crate) const REPAIR_DEGREE_MIN: u32 = 4;
pub(crate) const REPAIR_DEGREE_MAX: u32 = 24;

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
    let mut composition = Composition {
        len: 0,
        idx: [0; REPAIR_DEGREE_MAX as usize],
    };
    while composition.len < degree {
        let b = (rnd.next() % k32) as u16;
        if !composition.contains(&b) {
            composition.idx[usize::from(composition.len)] = b;
            composition.len += 1;
        }
    }
    composition
}

/// Frames per carousel cycle: one sweep of `k` blocks plus `k` repair frames.
pub const fn cycle_length(k: u16) -> u32 {
    2 * k as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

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
}
