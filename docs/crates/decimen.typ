#import "../lib.typ": *

= decimen <crate-decimen>

The `decimen` crate contains a reimplementation of the Decimen wire format, version 3, in Rust. It has five modules, one per layer, and a sixth with the integer primitives the format is defined in terms of. Its aim is narrow: agree with DOT's TypeScript on every byte, and do nothing DOT doesn't, except refuse inputs that would make it allocate without bound.

#spec(
  ("Source", [#repo("crates/decimen/src/"), 10 files, 2,691 lines with their unit tests]),
  ("Depends on", [`sha2`, `miniz_oxide`, `crc32fast`, all without `std`]),
  ("Used by", [`luminifer` (the `container` and `hash` modules)]),
  ("Tests", [30 unit tests, 3 conformance tests against DOT (@app-conformance), 1 doc test]),
)

== Frames

Every QR code carries one frame: a 22-byte header and one coded block. Since we are operating in a one-way channel, there is no handshake: the receiver can't tell the sender it is there, or ask what is being sent. So every header describes the whole stream, and a receiver starts from whichever frame it sees first. A new session ID, e.g. from a restarted sender, restarts the receiver.

#figure(bytefield(
  ("D1", "u8", 1), ("C3", "u8", 1), ("ver", "u8", 1), ("flags", "u8", 1), ("session", "u16", 2), ("seq", "u32", 4),
  ("k", "u16", 2), ("blockLen", "u16", 2), ("totalLen", "u32", 4), ("payloadFnv", "u32", 4),
), kind: image, caption: [The Decimen v3 header, little-endian, 22 bytes. The block follows; a frame is exactly `22 + blockLen` bytes.])

The first two bytes, `0xD1 0xC3`, are a magic number: they mark the start of a Decimen frame, so a receiver can tell it from any other QR code in view. The third byte is the version of the wire format, 3. The fourth holds flags: the low four bits are features a receiver must understand to decode the frame, the high four bits features it may ignore. `classify` checks the four bytes in that order:

#srcfile("crates/decimen/src/frame.rs", lines: ((208, 244),), notes: ((213, [Both magic bytes before any version. `0x0C` and `0x0D` in byte 1 are the markers of the pre-versioning formats v1 and v2, reserved forever so that a receiver can name an old sender.]), (230, [Only unknown _critical_ bits reject. No critical bit is supported yet; `0x01` is reserved by DOT for encryption.]), (240, [`k = 0` would divide by zero downstream. A frame whose length disagrees with its header is silent, not loud.]),))[```rust
pub fn classify(bytes: &[u8]) -> Result<(), Rejection> {
    if bytes.len() < 4 || bytes[0] != MAGIC0 {
        return Err(Rejection::Foreign);
    }
    if bytes[1] != MAGIC1 {
        // Both magic bytes must match before any version is named.
        return match LEGACY_MAGIC1.iter().find(|(m, _)| *m == bytes[1]) {
            Some(&(_, version)) => Err(Rejection::OlderSender { version }),
            None => Err(Rejection::Foreign),
        };
    }
    let version = bytes[2];
    if version == 0 {
        return Err(Rejection::Malformed);
    }
    if version != WIRE_VERSION {
        return Err(if version > WIRE_VERSION {
            Rejection::NewerSender { version }
        } else {
            Rejection::OlderSender { version }
        });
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
    if h.k == 0 || h.block_len == 0 || h.total_len == 0 || bytes.len() != h.frame_len() {
        return Err(Rejection::Malformed);
    }
    Ok(())
}
```]

`Rejection::speaks` says which rejections a user should see. `Foreign` and `Malformed` must stay silent, since a receiver decodes every QR code in view, shop signs included. `OlderSender`, `NewerSender` and `UnsupportedFlags` speak, and `Rejection::message` gives DOT's English wording for them.

A stream's identity, `StreamId`, is every header field that must stay constant: the session id, `k`, `blockLen`, `totalLen`, `payloadFnv`, and the critical half of the flags. `seq` is the one field that varies. Ignorable flags are left out, so that a sender flipping one mid-stream doesn't throw away the blocks already recovered. DOT builds the identity as a string; here it is a struct, so the collision DOT guards against, `{k: 1, blockLen: 23}` against `{k: 12, blockLen: 3}`, can't happen.

== Hashes and the PRNG

`hash` holds FNV-1a @rfc9923, which the header carries over the whole container, and splitmix32, a 32-bit member of the SplitMix family @steele2014fast that drives the choice of repair blocks. Both are written with wrapping `u32` arithmetic, which is what DOT's `Math.imul` and `>>> 0` amount to.#footnote[JavaScript has no integer types: every number is a 64-bit float, exact only up to $2^53$. The product of two 32-bit integers can exceed that, so `a * b` loses its low bits; `Math.imul(a, b)` multiplies as 32-bit integers instead, and `x >>> 0` reinterprets a result as unsigned 32-bit. Piddle puddle.] The seed of each frame mixes the session id and the absolute sequence number:

#srcfile("crates/decimen/src/hash.rs", lines: ((69, 74),))[```rust
pub(crate) fn frame_seed(session_id: u16, seq: u32) -> u32 {
    let mut h =
        (u32::from(session_id) + 1).wrapping_mul(0x9e37_79b1) ^ seq.wrapping_add(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}
```]

Sender and receiver each compute every frame's block subset from these functions, without exchanging it, so they must compute it identically. A change to either function breaks compatibility without any error: the receiver just never completes. DOT's v1 format also had a robust-soliton distribution#footnote[Soliton degree distributions, ideal and robust, are explained in @app-lt.] with a hand-written logarithm, because JavaScript engines disagree about `Math.log` by an ulp#footnote[piddle puddle]. v2 dropped it from the wire, and `decimen` does not carry it.

== The LT carousel

The `codec` module implements a Luby-transform (LT) code#footnote[LT codes are explained in @app-lt.] @luby2002lt, arranged as a carousel#footnote[A carousel sends its frames in a repeating loop; Decimen's is explained in @app-carousel.]. A cycle is `2k` frames: a systematic sweep that sends each of the `k` source blocks once, then `k` repair frames, each the XOR of 4 to 24 blocks chosen by the PRNG. Repair frames are seeded from the absolute `seq`, so every cycle's repairs are new.

#srcfile("crates/decimen/src/codec/composition.rs", lines: ((47, 68),), notes: ((49, [The position in the cycle decides the kind of frame. The first `k` positions are the sweep.]), (55, [A uniform degree from 4 to 24, not a soliton. DOT measured this against soliton repairs: after a sweep, the receiver already holds most blocks, and low degrees mostly resend them.]), (61, [Rejection sampling for distinct blocks, as DOT's `Set` does. An XOR gives the same result in any order; only which blocks are chosen changes the frame.]),))[```rust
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
```]

`Composition` holds at most 24 indices in a fixed array, so composing a frame never allocates. The `Encoder` keeps the payload as `k` zero-padded blocks and XORs the chosen ones into the output. Since `encode_into` takes `seq` and `&self`, frames can be made in any order, on any thread.

The `Decoder` is a peeling decoder. A new frame first has every already-solved block XORed out of it. If none remain, the frame was redundant. If one remains, that block is solved. Otherwise the frame waits, filed under each block it still covers:

#srcfile("crates/decimen/src/codec/decoder.rs", lines: ((154, 198),), notes: ((155, [Sequence numbers are remembered in a `BTreeSet`, so a frame the camera reads twice counts as a duplicate, not as progress.]), (171, [A block carried alone by a sweep frame is marked as received directly; one solved any other way is reported as recovered. This feeds the block map of the camera chapter.]), (185, [`redundant_frames` is what DOT's progress bar subtracts: on a lossy stream the carousel re-sweeps blocks the receiver already has, under fresh sequence numbers.]),))[```rust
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
```]

Solving a block starts a cascade. Every frame waiting on that block is reduced, and any frame reduced to one block solves that block in turn:

#srcfile("crates/decimen/src/codec/decoder.rs", lines: ((201, 237),), notes: ((216, [`by_block` hands over its list, so each waiting frame is visited once per solved block.]), (217, [Pending frames live in a slab whose slots are never reused, so an id left behind in another block's list finds an empty slot and is skipped. That replaces DOT's deletions from `Set`s.]),))[```rust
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
```]

`Decoder::new` checks that `k` equals `ceil(totalLen / blockLen)`. DOT doesn't, and a hostile frame with `k = 65535`, `blockLen = 65535` would otherwise ask for 4 GiB. `payload` returns the recovered bytes as a slice of the decoder's own buffer, without a copy.

== The container

`container` is DOT's `DCF2` format: a 49-byte header, the file name, the media type, and the transmitted bytes.

#figure(bytefield(
  ("DCF2", "[u8;4]", 4), ("gz", "u8", 1), ("nameLen", "u16", 2), ("typeLen", "u16", 2),
  ("fileLen", "u32", 4), ("txLen", "u32", 4), ("sha256", "[u8;32]", 9),
), kind: image, caption: [The `DCF2` header, little-endian. Name, media type and transmitted bytes follow.])

`pack` gzips with the same policy as DOT: only inputs of at least 768 bytes, only media types that are not already entropy-coded (`is_precompressed_type` copies DOT's list), and only when the result saves more than 64 bytes. Gzip is written by hand around `miniz_oxide`'s raw deflate @rfc1951, with a CRC-32 trailer.

`unpack` trusts nothing in the container. The trailer's declared size has to match the header, and inflation stops at that size whatever the stream says, so an 80 KB payload can't inflate to gigabytes:

#srcfile("crates/decimen/src/container.rs", lines: ((483, 490),), notes: ((483, [`decompress_to_vec_with_limit` fails with `HasMoreOutput` the moment the output would pass the limit. The browser version counts bytes off a `DecompressionStream` instead.]),))[```rust
let out = miniz_oxide::inflate::decompress_to_vec_with_limit(&body[pos..], expected_len)
    .map_err(|e| {
        if e.status == miniz_oxide::inflate::TINFLStatus::HasMoreOutput {
            UnpackError::InflateOverflow
        } else {
            UnpackError::BadGzip
        }
    })?;
```]

The header parser accepts the optional gzip fields (`FEXTRA`, `FNAME`, `FCOMMENT`, `FHCRC`), so containers gzipped by other tools decode too. Browsers' `CompressionStream`, which DOT uses, sets none of them.

The receiver reduces the name to a bare basename whatever the sender did, since it arrived over the air:

#srcfile("crates/decimen/src/container.rs", lines: ((216, 230),), notes: ((222, [DOT calls JavaScript's `trim`, whose idea of whitespace differs from Rust's `char::is_whitespace` in two code points: JavaScript trims U+FEFF and keeps U+0085.]),))[```rust
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|&c| !matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'))
        .collect();
    // ECMAScript's String.prototype.trim set: Unicode White_Space minus U+0085,
    // plus U+FEFF.
    let trimmed =
        cleaned.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
    match trimmed {
        "" | "." | ".." => DEFAULT_FILE_NAME.to_string(),
        s => s.to_string(),
    }
}
```]

A text snippet is a file with media type `application/vnd.decimen.snippet`. `pack_snippet` and `File::snippet_text` handle it.

== The sender

`Sender` holds an `Encoder` and a header template, and nothing else. Frame `seq` is a pure function of them:

#srcfile("crates/decimen/src/sender.rs", lines: ((188, 194),))[```rust
pub fn write_frame(&self, seq: u32, out: &mut [u8]) -> usize {
    let len = self.frame_len();
    let out = &mut out[..len];
    out[..HEADER_LEN].copy_from_slice(&FrameHeader { seq, ..self.header }.to_bytes());
    self.encoder.encode_into(seq, &mut out[HEADER_LEN..]);
    len
}
```]

So an adapter can pace frames as it likes, tile several codes on screen by handing out consecutive sequence numbers (DOT's grid mode does exactly this), or export an animation of `cycle_length()` frames that carries the file when looped. `Sender::new` refuses a frame size that leaves no room for a block, and a payload that needs more than 65,535 blocks, in which case the error names the smallest frame size that would fit, as DOT's sender does.

== The receiver

`Receiver` has three states: idle, receiving one stream, and finished with one stream. A frame either fails to parse (`Event::Rejected`), belongs to the current stream, starts a new one, or belongs to a stream that has already finished (`Event::StreamFinished`):

#srcfile("crates/decimen/src/receiver.rs", lines: ((235, 241),))[```rust
fn accept(&mut self, header: &FrameHeader, block: &[u8]) -> Event {
    let id = header.stream_id();
    let new_stream = match &self.state {
        State::Receiving { id: cur, .. } => *cur != id,
        State::Finished { id: cur, .. } if *cur == id => return Event::StreamFinished,
        _ => true,
    };
```]

A new stream is checked before anything is allocated: its `totalLen` against `ReceiverConfig::max_container_bytes`, which defaults to the largest container a 64 MiB file can produce, and its geometry against `Decoder::new`. When the decoder completes, the receiver verifies the payload in the same order DOT does:

#srcfile("crates/decimen/src/receiver.rs", lines: ((289, 302),))[```rust
let payload = decoder.payload().expect("complete");
let result = if fnv1a(payload) != header.payload_fnv {
    Err(TransferError::ChecksumMismatch)
} else {
    container::unpack(payload)
        .map_err(TransferError::Container)
        .and_then(|file| {
            if file.verify() {
                Ok(file)
            } else {
                Err(TransferError::Sha256Mismatch)
            }
        })
};
```]

Only a verified file leaves as `Event::Completed`. A failure leaves as `Event::Failed` and marks the stream finished, so that the rest of a corrupt stream doesn't fail again on every frame, while a different stream still starts fresh. DOT instead stops listening after the first completion. An adapter that wants that behaviour stops feeding frames.

#output(title: "cargo test -p decimen (excerpt)")[```
test codec::encoder::tests::encoded_stream_matches_upstream_fingerprints ... ok
test frame::tests::canonical_frame_is_byte_exact ... ok
test frame::tests::classification_vectors ... ok
test receiver::tests::hostile_geometry_is_refused_before_allocating ... ok
test result: ok. 30 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.11s
test decodes_typescript_gzip_stream_with_loss ... ok
test upstream_transfer_conformance ... ok
```]

#takeaways(
  [Every header field, flag rule and stream-identity rule of DOT's golden vectors holds, and the encoder reproduces DOT's recorded stream fingerprints.],
  [The decoder peels with XOR only. It never allocates more than the stream's declared size, and refuses a declared size that disagrees with `k` and `blockLen`.],
  [The sender is random-access and stateless, and the receiver is a three-state machine that hands out nothing unverified.],
)
