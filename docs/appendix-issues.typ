#import "lib.typ": *

= Known issues and limits <app-issues>

None of these is a known bug. They are decisions, and limits a user of the crates should know.

== Licenses

Upstream is AGPL-3.0-or-later as of its v0.4.0; earlier releases, up to v0.3.0, were MIT. `decimen` follows upstream's `protocol.ts` and `fountain.ts` closely, function by function, and is a derivative work of the AGPL code, so it is AGPL-3.0-or-later as well, with the license's text in `crates/decimen/LICENSE`. Every other crate is MIT OR Apache-2.0, with the two texts at the workspace's root.

That split has a consequence. `lucifer`, `optic` and everything built on them depend on `decimen`: for its container and hashes, and, in the adapters, for the Decimen codec itself. Their own source is MIT/Apache, but every program built from them, `optic-cam` included, contains `decimen`, and distributing such a program, or letting others use it over a network, means meeting the AGPL for the whole. Freeing `lucifer` of that would take a container and hashes of its own, not derived from upstream's, and adapters built without the Decimen codec.

== Behaviour that differs from upstream on purpose

- *Bounded allocation.* `decimen`'s `Decoder::new` refuses a `k` that disagrees with `ceil(totalLen / blockLen)`, and the receiver refuses a `totalLen` over `max_container_bytes`. Upstream accepts both, and allocates as frames arrive. No well-formed upstream stream is refused: upstream's sender always sets `k` that way.
- *After completion.* Upstream's receiver stops after its first file. Both receivers here report `StreamFinished` for the finished stream and start afresh on a different one.
- *Session ids.* Upstream draws one at random. Here the caller must, since the crates never draw randomness. A caller that reuses an id for a different file is still safe: the stream identity includes `payloadFnv` and the geometry.
- *v1 machinery.* Upstream keeps its v1 soliton distribution and deterministic logarithm, pinned by golden vectors but no longer sent. `decimen` leaves them out.

== Limits

- *Work on the calling thread.* Completion runs gzip inflation and SHA-256 inside `Receiver::receive`, and `lucifer` also runs each block's linear solve there. An adapter with a UI should call `receive` off the UI thread.
- *lucifer's encoder setup* happens in `Sender::new`, 226 ms for 32 MiB in @measurements. A sender should build it before it starts showing frames.
- *lucifer's capacity.* At most 255 source blocks of at most 56,403 symbols, from the 8-bit `SBN` and RFC 6330's K'max. At the default 8,192 symbols per block and 2,932-byte symbols that is about 6 GB, far past the container's 64 MiB, but small frames lower it: at 1-byte symbols it is about 2 MB.
- *lucifer's version 1 fixes `N = Al = 1`.* Sub-blocking matters for decoders with little working memory, which these crates don't target. A later version can carry `N` and `Al` behind a version bump.
- *Random bursts of loss are unmeasured in simulation.* @measurements uses independent losses, and periodic ones; @field has real cameras, whose losses were tears.
- *The window's pacing is not vsynced.* Frames advance on a timer, so one can stay up a refresh more or less than its share.
- *Scanning has limits.* `rqrr` stopped finding codes in the simulated capture of @adapters at about 30 levels of noise on top of blur and low contrast, and needed a crop rescan to read grids of several codes. It reads soft camera modules poorly below about 3.5 pixels per module.
- *Captures spanning a change of code fail.* With a rolling-shutter camera about a third of captures catch the phone between codes (@field-tears). The receiver can't avoid them without a camera that takes a trigger; staggered multi-code grids, which change one code at a time, would make each tear cost one code instead of a capture. On rendered grids the decoder already reads them, but `rqrr` reports false grids on every grid image, which makes each scan about five times slower; that and the sender's side of staggering are future work.
- *Camera support is Linux only, and camera quirks vary.* `optic-camera` uses V4L2. The laptop camera had no exposure control at all, so a bright screen in sun clipped whatever its settings; the YW3609A's exposure values don't follow V4L2's units, and its bridge sometimes reset controls at stream start, worked around by applying them again. Camera settings persist until a camera is unplugged, and unplugging resets them.
- *The YW3609A's microphone doesn't work.* It is declared and Linux makes a sound card of it, but no sample ever arrives (@field-yw).
