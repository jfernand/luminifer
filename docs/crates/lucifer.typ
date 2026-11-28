#import "../lib.typ": *

= lucifer <crate-lucifer>

`lucifer`, the light-bringer, is the same transfer as `decimen` with a different erasure code. It keeps the `DCF2` container, FNV-1a over the container, SHA-256 over the file, the no-handshake frames, the flag and versioning rules, and the sans-io `Sender` and `Receiver`. It replaces the LT carousel with RaptorQ @rfc6330, the systematic fountain code of RFC 6330, through the `raptorq` crate @berner2026raptorq. RaptorQ descends from Raptor codes @shokrollahi2006raptor, which add a high-rate precode to an LT code @luby2002lt so that a block can be recovered from almost exactly as many symbols as it has.

#spec(
  ("Source", [#repo("crates/lucifer/src/"), 5 files, 1,285 lines with their unit tests]),
  ("Depends on", [`decimen` (container, hashes), `raptorq` 2.0 without `std` unless the default `std` feature is on]),
  ("Used by", [`optic` and the adapters built on it]),
  ("Tests", [9 unit tests, 5 receiver tests, 1 doc test, and the `compare` example of @measurements]),
)

== Why a second code

A fountain code is judged by how many coded symbols a receiver needs beyond the `k` it is missing. An ideal code, called maximum distance separable (MDS), needs exactly `k`, whichever `k` arrive. Decimen's carousel reaches that only when the receiver catches a whole systematic sweep. Once a sweep frame is lost, the block it carried has to be peeled out of repair frames that XOR 4 to 24 blocks, most of which the receiver already has, and peeling needs a frame reduced to exactly one unknown block. RaptorQ is near-MDS: RFC 6330 requires a compliant decoder, given `K'` symbols with uniformly random ESIs (`K'` is `K` padded up to the next size in its table), to fail at most 1 time in 100, with `K' + 1` at most 1 in 10,000, and with `K' + 2` at most 1 in 1,000,000 (§5.8). The price is CPU. Decoding solves a sparse linear system over GF(2) and GF(256) for each block, where the LT decoder only XORs.

== Frames

RaptorQ needs different metadata from Decimen's. A receiver must know the object transmission information (OTI): the transfer length `F`, the symbol size `T`, the number of source blocks `Z`, the number of sub-blocks `N` and the symbol alignment `Al`. Each symbol must say which source block it belongs to (`SBN`, 8 bits) and its encoding symbol id (`ESI`, 24 bits). `lucifer` fixes `N = Al = 1` in its version 1, so that the whole frame budget is symbol, and carries the rest:

#figure(bytefield(
  ("D1", "u8", 1), ("4C", "u8", 1), ("ver", "u8", 1), ("flags", "u8", 1), ("session", "u16", 2), ("payloadFnv", "u32", 4),
  ("F", "u32", 4), ("T", "u16", 2), ("Z", "u8", 1), ("SBN", "u8", 1), ("ESI", "u24", 3),
), kind: image, caption: [The lucifer v1 header, little-endian, 21 bytes. The symbol follows; a frame is exactly `21 + T` bytes.])

The header is one byte shorter than Decimen's, so a 2,953-byte frame carries a 2,932-byte symbol. Its magic is `0xD1 0x4C` ('L'). Decimen's `classify` reads that as `Foreign`, and stays silent. `lucifer`'s `classify` recognises Decimen's `0xC3`, and its pre-versioning markers, and says so with `Rejection::DecimenStream`, which speaks: a user pointing a lucifer receiver at a Decimen sender learns why nothing happens. An adapter can also hold one receiver of each kind and route on that rejection.

#srcfile("crates/lucifer/src/frame.rs", lines: ((256, 285),), notes: ((260, [`0xD1` alone never speaks. Only `0xD1 0xC3`, `0xD1 0x0C` and `0xD1 0x0D`, Decimen's own markers, are named.]), (282, [Everything `raptorq` would panic on is refused here: an unencodable OTI, an `SBN` out of range, a symbol of the wrong length.]),))[```rust
pub fn classify(bytes: &[u8]) -> Result<(), Rejection> {
    if bytes.len() < 4 || bytes[0] != MAGIC0 {
        return Err(Rejection::Foreign);
    }
    if bytes[1] != MAGIC1 {
        return Err(if DECIMEN_MAGIC1.contains(&bytes[1]) {
            Rejection::DecimenStream
        } else {
            Rejection::Foreign
        });
    }
    match bytes[2] {
        0 => return Err(Rejection::Malformed),
        WIRE_VERSION => {}
        version => return Err(Rejection::NewerSender { version }),
    }
    let unknown_critical = bytes[3] & CRITICAL_FLAGS & !SUPPORTED_FLAGS;
    if unknown_critical != 0 {
        return Err(Rejection::UnsupportedFlags {
            flags: unknown_critical,
        });
    }
    if bytes.len() <= HEADER_LEN {
        return Err(Rejection::Malformed);
    }
    let h = FrameHeader::read_unchecked(bytes);
    if !h.geometry.is_valid() || h.sbn >= h.geometry.source_blocks || bytes.len() != h.frame_len() {
        return Err(Rejection::Malformed);
    }
    Ok(())
```]

`Geometry::is_valid` holds what RFC 6330 requires of the OTI, and what `raptorq`'s constructors assert:

#srcfile("crates/lucifer/src/frame.rs", lines: ((72, 79),), notes: ((78, [At least one symbol per block, and at most K'max = 56,403, the largest block RFC 6330 defines.]),))[```rust
pub const fn is_valid(&self) -> bool {
    if self.transfer_length == 0 || self.symbol_size == 0 || self.source_blocks == 0 {
        return false;
    }
    let kt = self.total_symbols();
    let z = self.source_blocks as u32;
    kt >= z && kt.div_ceil(z) <= MAX_SOURCE_SYMBOLS_PER_BLOCK
}
```]

The stream identity is the session id, `payloadFnv`, the OTI and the critical flags. Blocks are split with RFC 6330's `Partition` function (§4.4.1.2), which `frame::partition` implements, so the first `Z_L` blocks hold `K_L` symbols and the rest one fewer.

== The code

`codec::Encoder::new` chooses `Z` as the fewest blocks of at most `max_block_symbols` symbols each, 8,192 by default, and builds one `raptorq::SourceBlockEncoder` per block. That constructor does the expensive part, generating each block's intermediate symbols, and it took 274 ms for a 32 MiB container in @measurements. After that, symbols are cheap and random-access. The sender's schedule interleaves blocks round-robin, and walks each block's ESIs upward: first its `K` source symbols, then repair symbols forever.

#srcfile("crates/lucifer/src/codec.rs", lines: ((120, 123),))[```rust
pub fn payload_id(&self, seq: u32) -> (u8, u32) {
    let z = u32::from(self.geometry.source_blocks);
    ((seq % z) as u8, (seq / z) % ESI_LIMIT)
}
```]

There is no carousel. A repair symbol is exactly as useful as a source symbol, so a receiver that joins long after the sweep needs nothing from it. The ESI wraps after 2#super[24] positions per block, which at 60 frames a second is three days of a single-block stream.

Source symbols are sliced straight out of the encoder's own copy of the padded payload. `raptorq`'s `source_packets` would clone the whole block for one symbol:

#srcfile("crates/lucifer/src/codec.rs", lines: ((135, 150),), notes: ((144, [A repair symbol with ESI `e` is `raptorq`'s repair symbol `e - K`: the crate numbers repairs from the end of the source symbols.]),))[```rust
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

```]

The `Decoder` keeps one `raptorq::SourceBlockDecoder` per block, and its own set of seen ESIs per block for the statistics. When a block decodes, its bytes are copied into one flat buffer and the block decoder is dropped:

#srcfile("crates/lucifer/src/codec.rs", lines: ((263, 292),), notes: ((265, [The decoder is public, so it validates its input itself rather than relying on `classify`. `raptorq` panics on an out-of-range `SBN` or a short symbol.]), (281, [`raptorq` tries to solve as soon as a block holds `K` distinct symbols, and again on each further symbol if the system was rank-deficient. With few blocks of at most 8,192 symbols each, the work comes in a few bursts across the transfer instead of all at the end.]),))[```rust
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
    if self.is_complete() {
        self.seen = Vec::new();
    }
    Added::BlockDecoded
```]

== Sender and receiver

`Sender` and `Receiver` mirror `decimen`'s, method for method, with two changes. `Sender::sweep_length` replaces `cycle_length`, since the stream doesn't cycle: an exported animation should be about `Kt / (1 - p)` frames for an expected loss `p`, and needs no special length. `Progress` reports `symbols_needed` (`Kt`) and `blocks_done` in place of `k` and solved blocks. `useful_frames` over `symbols_needed` is an honest progress bar here, since completion arrives within a few symbols of `Kt`.

#output(title: "cargo test -p lucifer (excerpt)")[```
test codec::tests::clean_sweep_needs_exactly_kt ... ok
test codec::tests::heavy_loss_still_costs_almost_nothing_in_symbols ... ok
test codec::tests::repair_only_receiver_joining_after_the_sweep ... ok
test frame::tests::decimen_frames_are_named_not_decoded ... ok
test upstream_style_transfer_over_loss ... ok
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
```]

`upstream_style_transfer_over_loss` runs upstream's conformance scenario, 300 KB of noise in 2,953-byte frames with the same deterministic 15% loss, on the lucifer wire, and asserts that the receiver completes within `Kt + 2` frames. Decimen's version of the test allows 1.3 times `k`.

#output(title: "cargo build -p lucifer --no-default-features --target thumbv7em-none-eabihf")[```
$ cargo build --release -p lucifer --no-default-features --target thumbv7em-none-eabihf
```]

#takeaways(
  [Same container, same verification, same machines; a new 21-byte header carrying RaptorQ's OTI and `(SBN, ESI)` under the magic `0xD1 0x4C`.],
  [The two formats never misread each other: Decimen ignores lucifer frames silently, and lucifer names Decimen frames.],
  [Any `Kt` symbols, plus a handful, recover the file whatever was lost; the cost is an encoder setup of a few hundred milliseconds at 32 MiB and a linear solve per block.],
)
