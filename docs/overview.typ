#import "lib.typ": *

= Overview <overview>

A screen and a camera make a one-way channel. The sender cannot learn which frames arrived, and the receiver will miss some: motion blur, a capture that straddles a refresh, autofocus hunting. Decimen Optical Transfer (DOT) @bashalarmistalt2026decimen solves this with a fountain code @byers1998digital @mackay2005fountain. The sender never stops emitting new frames, each one useful, and the receiver rebuilds the file from whichever frames it happens to catch. No pairing, no network and no acknowledgement are involved.

DOT is a TypeScript web application. Its protocol lives in two files, `shared/protocol.ts` and `shared/fountain.ts`, and its contract is written down in two documents, `protocol.md` and `golden-vectors.md`, which say that "a non-TypeScript client is correct when it agrees with everything on this page". This workspace is such a client, and then a variation on it.

== The workspace

The workspace is eight crates under `crates/`: two codecs, five adapters and a camera viewer. None is published.

#dtable(columns: (auto, auto, 1fr), ("Crate", "Lines", "What it is"),
  [#link(<crate-decimen>)[`decimen`]], [2,800], [Decimen wire v3: frame header, systematic LT carousel, `DCF2` container, sans-io sender and receiver],
  [#link(<crate-luminifer>)[`luminifer`]], [2,216], [The same transfer on RaptorQ (RFC 6330 @rfc6330), with its own frame header and `LCF1` container],
  [#link(<adapters>)[`optic`]], [1,510], [Frames to QR images and back, for either codec; the `optic` tool for PNG frames],
  [#link(<adapters>)[`optic-window`]], [595], [A live window showing the stream, and a viewer for frames it is sent; the `optic-show` tool],
  [#link(<adapters>)[`optic-movie`]], [494], [The stream as APNG, MP4, MKV or WebM, and back; the `optic-movie` tool],
  [#link(<optic-camera>)[`optic-camera`]], [2,446], [Receiving through a V4L2 camera, with a meter, a log, a frame snitch, a block map and stats; the `optic-cam` tool],
  [#link(<test-cam>)[`test-cam`]], [989], [A camera viewer with every control the camera reports, a histogram and a focus score],
  [#link(<optic-web>)[`optic-web`]], [401], [luminifer in the browser, as WebAssembly: the send and receive pages of `luminifer.casaroja.es`],
)

Line counts include tests and examples. `decimen` depends on `sha2`, `miniz_oxide` and `crc32fast`. `luminifer` depends on `decimen` and on the `raptorq` crate @berner2026raptorq. The adapters depend on both codecs and on the QR, image, window and video libraries named in @adapters.

#figure(layers(
  ("Adapters", [`optic` (QR symbols, images, scanning) · `optic-window` (live) · `optic-movie` (files) · `optic-camera` (cameras); these do I/O], "light"),
  ("Machines", [`Sender` (random access by `seq`) and `Receiver` (frames in, `Event`s out), one pair per crate], "amber"),
  ("Frames", [`decimen::frame` (22-byte header, `0xD1 0xC3`) · `luminifer::frame` (21-byte header, `0xD1 0x4C`)], "dark"),
  ("Erasure code", [`decimen::codec` (LT carousel, XOR peeling) · `luminifer::codec` (RaptorQ over `raptorq`)], "dark"),
  ("Container", [`decimen::container` (`DCF2`: name, media type, optional gzip, SHA-256) · `luminifer::container` (`LCF1`: the same, with raw DEFLATE)], "light"),
), kind: image, caption: [The layers, top first. Everything below the adapters is sans-io.]) <fig-layers>

== What sans-io means here

Neither codec performs input or output, reads a clock or draws a random number. A sender is a pure function from a payload, a configuration and a sequence number to a frame. A receiver is a state machine that consumes one decoded QR payload at a time and returns one event. Everything the outside world supplies is an argument: the session id a sender uses is chosen by the caller, and so is the pace at which frames are shown. This is the style of the Sans-I/O protocol guidelines @cannon2016writing.

Both codecs are `#![no_std]` with `alloc`, and `#![forbid(unsafe_code)]`. They build for `thumbv7em-none-eabihf` and `wasm32-unknown-unknown`. `luminifer` has a default `std` feature that only switches on the SIMD paths of `raptorq`.

== Why sans-io?

Because doing it differently would be doing it worse.

== How a transfer flows

A file goes through the same four steps in both crates.

+ *Pack.* The file is wrapped in a container, `DCF2` for Decimen and `LCF1` for luminifer: its sanitised name, its media type, its SHA-256 @nist2015secure, and its bytes, compressed when that helps.
+ *Encode.* The container is cut into fixed-size blocks or symbols, and the erasure code turns a sequence number into one coded block.
+ *Frame.* A header that describes the whole stream is put in front of every coded block, so that any single frame tells a receiver everything it needs to start.
+ *Receive.* The receiver classifies each frame, feeds it to the decoder of its stream, and, when the decoder completes, checks FNV-1a over the container and SHA-256 over the file before handing the file out.

The QR layer, in `optic`, follows DOT: byte mode at error-correction level L @iso18004, one version for the whole stream, and the default frame size, 2,953 bytes, is exactly the capacity of a version-40 symbol.

== Related work

Fountain codes for one-way bulk delivery go back to Byers, Luby, Mitzenmacher and Rege @byers1998digital, and MacKay gives a short introduction @mackay2005fountain and a textbook chapter @mackay2003information. LT codes @luby2002lt were the first practical rateless codes, and Raptor codes @shokrollahi2006raptor @shokrollahi2011raptor put a precode in front of them; RaptorQ @rfc6330 is the second standardised Raptor code, after R10 @rfc5053. DOT lists two projects that sent files over animated codes before it: txqr @danyliuk2019txqr, an animated QR transfer with fountain codes in Go, whose author's write-ups @danyliuk2018animated @danyliuk2018fountain explain why a fountain beats a looped sequence, and libcimbar @sz32026libcimbar, which replaces QR with a denser colour code of its own. DOT's own protocol overview @bashalarmistalt2026protocol and golden vectors @bashalarmistalt2026golden are the specification `decimen` follows.

== Licenses

`decimen` follows the `protocol.ts` and `fountain.ts` of Decimen Optical Transfer, which is AGPL-3.0-or-later, so it is licensed AGPL-3.0-or-later too. Every other crate is MIT OR Apache-2.0. `luminifer` contains no `decimen` code. `optic` includes the Decimen codec through a default feature, so a program built from it with that feature includes AGPL code; @app-issues says what that means.
