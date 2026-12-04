use crate::codec::error::CodecError;
use crate::frame::{ESI_LIMIT, MAX_SOURCE_SYMBOLS_PER_BLOCK};
use crate::{Geometry, codec};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use raptorq::SourceBlockEncoder;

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
        let config = codec::oti(&geometry);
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