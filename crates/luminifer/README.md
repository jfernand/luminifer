# luminifer

The `decimen` transfer with RaptorQ ([RFC 6330](https://www.rfc-editor.org/rfc/rfc6330)) in place of
the LT carousel: the same FNV-1a + SHA-256 verification and the same sans-io `Sender` / `Receiver`.
The wire format is its own, version 2: a 21-byte header with magic `0xD1 0x4C`, which carries
RaptorQ's OTI (`F`, `T`, `Z`) and the payload id (`SBN`, 24-bit `ESI`), and its own `LCF1` file
container (raw DEFLATE when it helps, SHA-256 of the file). It contains no `decimen` code, so it is
MIT OR Apache-2.0 alone; `decimen` is only a dev-dependency, for tests that keep the two formats apart.

Version 1 used `decimen`'s `DCF2` container. A version 2 receiver names a version 1 stream as older
rather than decoding it.

Near-MDS: a receiver completes after about `Kt` distinct frames, whichever were lost. At 1 MiB and 32 MiB with
5–50% random frame loss it needed 1.000–1.011 × Kt frames, where Decimen's LT carousel needed 1.17–1.64 × k on average
(`cargo run --release -p luminifer --example compare`).

`no_std` with `--no-default-features`; the default `std` feature only turns on `raptorq`'s SIMD.
