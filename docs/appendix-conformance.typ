#import "lib.typ": *

= Conformance with DOT <app-conformance>

DOT's `golden-vectors.md` lists what a second implementation is held to. @tbl-golden shows where each item is checked in `decimen`.

#figure(dtable(columns: (auto, 1fr), ("DOT vector", "Where it is checked"),
  [Canonical frame `d1 c3 03 00 ef be …`], [`frame::tests::canonical_frame_is_byte_exact`, both directions],
  [Ten classification vectors, and which of them speak], [`frame::tests::classification_vectors`],
  [A lone `0xD1` never names a version], [`frame::tests::a_stray_d1_never_produces_version_advice`, all 253 other values of byte 1],
  [Ignorable flags ride through to the parsed header], [`frame::tests::ignorable_flags_ride_through`],
  [Self-consistency: length, zero `k`, `blockLen`, `totalLen`], [`frame::tests::self_consistency`],
  [Stream identity, with ignorable flags excluded], [`frame::tests::stream_identity`, `receiver::tests::ignorable_flag_flip_keeps_the_stream`],
  [Encoded-stream fingerprints for `k` = 1, 23, 179, 716], [`codec::encoder::tests::encoded_stream_matches_upstream_fingerprints`],
  [The 300 KB round trip of `transfer.test.ts`], [`tests/conformance.rs`: `upstream_transfer_conformance`],
), kind: table, caption: [DOT's golden vectors and the tests that hold `decimen` to them.]) <tbl-golden>

Tests that pass against each other's output can still both be wrong, which is DOT's own warning about `packFrame` and `parseFrame`. So the round trip was also run across implementations, in both directions, with DOT's TypeScript executed under Node.

*TypeScript to Rust.* `tests/fixtures/ts-text-gzip.frames` and `ts-snippet.frames` were written by DOT's `packFile`, `LTEncoder` and `packFrame`, with gzip done by the browser-standard `CompressionStream`, and already thinned by a deterministic 15% loss. `decimen`'s receiver must decode them exactly, frame for frame, completing on the last one.

*Rust to TypeScript.* `record.sh` writes a lossy stream with `decimen`'s sender, a gzipped 43,890-byte text, and feeds it to DOT's `parseFrame`, `LTDecoder`, `unpackFile` and `verifyFile`:

#output(title: "TypeScript receiver on a Rust-sent stream")[```
from-rust.txt text/plain gzip 43890 sha ok: true
```]

*Byte identity.* The first 400 frames of DOT's 300 KB conformance transfer, as made by the TypeScript sender, hash to FNV-1a `0x65392713`. `upstream_transfer_conformance` asserts that `decimen`'s sender produces the same hash, which pins the container, the header, the carousel and the XOR order at once. It can hold only because the noise isn't compressed: `decimen`'s gzip output differs from the browser's, byte for byte, though each side reads the other's.

The `luminifer` crate has nothing to conform to: there is no other implementation of its format. Its canonical frame is pinned by `frame::tests::canonical_frame_is_byte_exact`, and its encoder by the round trips of `codec::tests`.
