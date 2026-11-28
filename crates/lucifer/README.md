# lucifer

*Light-bringer.* The `decimen` transfer with RaptorQ ([RFC 6330](https://www.rfc-editor.org/rfc/rfc6330))
in place of the LT carousel. Same `DCF2` container, same FNV-1a + SHA-256 verification, same sans-io
`Sender` / `Receiver`. The wire format is its own: a 21-byte header with magic `0xD1 0x4C`, which carries
RaptorQ's OTI (`F`, `T`, `Z`) and the payload id (`SBN`, 24-bit `ESI`).

Near-MDS: a receiver completes after about `Kt` distinct frames, whichever were lost. At 1 MiB and 32 MiB with
5–50% random frame loss it needed 1.000–1.011 × Kt frames, where Decimen's LT carousel needed 1.17–1.64 × k on average
(`cargo run --release -p lucifer --example compare`).

`no_std` with `--no-default-features`; the default `std` feature only turns on `raptorq`'s SIMD.
