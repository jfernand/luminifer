#import "lib.typ": *

= Known issues and limits <app-issues>

None of these is a known bug. They are decisions still open, and limits a user of the crates should know.

== The license is undecided

Upstream is AGPL-3.0-or-later as of its v0.4.0. Earlier releases, up to v0.3.0, were MIT. `decimen` follows upstream's `protocol.ts` and `fountain.ts` closely, function by function, and is very likely a derivative work of the AGPL code. `lucifer` depends on `decimen`. Neither `Cargo.toml` declares a license. This has to be settled before either crate is published, or combined with code under another license.

== Nothing is committed

The report describes the working tree. `pinned` in `lib.typ`, and `PIN` in the two listing tools, read `worktree`. Once the work is committed, setting them to the commit makes every listing checkable against it, as in green-tea.

== Behaviour that differs from upstream on purpose

- *Bounded allocation.* `decimen`'s `Decoder::new` refuses a `k` that disagrees with `ceil(totalLen / blockLen)`, and the receiver refuses a `totalLen` over `max_container_bytes`. Upstream accepts both, and allocates as frames arrive. No well-formed upstream stream is refused: upstream's sender always sets `k` that way.
- *After completion.* Upstream's receiver stops after its first file. Both receivers here report `StreamFinished` for the finished stream and start afresh on a different one.
- *Session ids.* Upstream draws one at random. Here the caller must, since the crates never draw randomness. A caller that reuses an id for a different file is still safe: the stream identity includes `payloadFnv` and the geometry.
- *v1 machinery.* Upstream keeps its v1 soliton distribution and deterministic logarithm, pinned by golden vectors but no longer sent. `decimen` leaves them out.

== Limits

- *Work on the calling thread.* Completion runs gzip inflation and SHA-256 inside `Receiver::receive`, and `lucifer` also runs each block's linear solve there. An adapter with a UI should call `receive` off the UI thread.
- *lucifer's encoder setup* happens in `Sender::new`, 274 ms for 32 MiB in @measurements. A sender should build it before it starts showing frames.
- *lucifer's capacity.* At most 255 source blocks of at most 56,403 symbols, from the 8-bit `SBN` and RFC 6330's K'max. At the default 8,192 symbols per block and 2,932-byte symbols that is about 6 GB, far past the container's 64 MiB, but small frames lower it: at 1-byte symbols it is about 2 MB.
- *lucifer's version 1 fixes `N = Al = 1`.* Sub-blocking matters for decoders with little working memory, which these crates don't target. A later version can carry `N` and `Al` behind a version bump.
- *Random bursts of loss are unmeasured.* @measurements uses independent losses, and periodic ones.
- *No camera adapter.* The adapters show and write QR codes, and scan images and movies, but nothing yet reads a live camera. `Scanner::scan` takes a frame's luminance, so a camera adapter is a capture loop around it.
- *The window's pacing is not vsynced.* Frames advance on a timer, so one can stay up a refresh more or less than its share.
- *Scanning has limits.* `rqrr` stopped finding codes in the simulated capture of @adapters at about 30 levels of noise on top of blur and low contrast, and needed a crop rescan to read grids of several codes.
