# phosphorous

Sans-io Rust codecs for moving a file over a screen-to-camera link as animated QR codes.

| crate | erasure code | wire format |
|---|---|---|
| [`decimen`](crates/decimen) | systematic LT carousel | [Decimen Optical Transfer](https://github.com/bashalarmistalt/decimen-optical-transfer) wire v3, byte-compatible with Decimen Optical Transfer (DOT) |
| [`luminifer`](crates/luminifer) | RaptorQ (RFC 6330) | own v2 header (`0xD1 0x4C`) and `LCF1` container |

Both codecs are `#![no_std]` + `alloc` and `#![forbid(unsafe_code)]`: no camera, screen, clock or RNG inside.

Adapters, for either codec:

| crate | tool | what it does |
|---|---|---|
| [`optic`](crates/optic) | `optic send` / `optic recv` | frames ↔ QR symbols ↔ greyscale images; a `Scanner` that routes Decimen and luminifer frames by magic |
| [`optic-window`](crates/optic-window) | `optic-show FILE` | live window (winit + softbuffer), paced by a timer; Space pause, F fullscreen, Esc quit |
| [`optic-movie`](crates/optic-movie) | `optic-movie encode` / `decode` | APNG natively; MP4/MOV/MKV (H.264) and WebM (VP9) through `ffmpeg` |
| [`optic-camera`](crates/optic-camera) | `optic-cam` | receive through a V4L2 camera (Linux), with a live preview outlining the codes it sees |
| [`optic-web`](crates/optic-web) | [luminifer.casaroja.es](https://luminifer.casaroja.es/) | luminifer in the browser (WebAssembly): a send page and a camera receive page, in [`web/`](web) |

```sh
cargo run --release -p optic-window --bin optic-show -- --codec luminifer --codes 4 FILE
cargo run --release -p optic-movie -- encode --codec luminifer FILE out.mp4
cargo run --release -p optic-movie -- decode out.mp4
cargo run --release -p optic-camera --bin optic-cam -- --out ~/Downloads
```

For a 720p webcam, send with `--frame-bytes 500` to `1000` so each module covers at least 3–4 camera pixels.

The technical report, ISSS-TR-0507, is in [`docs/`](docs): `typst compile docs/phosphorous.typ`.
Its outputs are recorded by `docs/record.sh`, and its listings and quotes are checked by
`docs/tools/check-snippets.py` and `docs/tools/check-quotes.py`.

## License

- `decimen` is **AGPL-3.0-or-later** ([`crates/decimen/LICENSE`](crates/decimen/LICENSE)): it follows
  [Decimen Optical Transfer](https://github.com/bashalarmistalt/decimen-optical-transfer)'s
  `protocol.ts` and `fountain.ts` closely and is a derivative of that AGPL code.
- Every other crate is **MIT OR Apache-2.0** ([`LICENSE-MIT`](LICENSE-MIT), [`LICENSE-APACHE`](LICENSE-APACHE)).

`luminifer` contains no `decimen` code. `optic` includes the Decimen codec through its default
`decimen` feature, so `optic` with default features, and the tools built on it, include AGPL code:
distributing such a program, or serving it over a network, means meeting the AGPL for the whole.
`optic-web`, and so the website, is built without that feature and includes no `decimen` code.
