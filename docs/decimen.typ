// (c) Javier Fernandez @ JotaSoft 2026
#import "isss-template.typ": *
#import "lib.typ": *

#show: isss-doc.with(
  title: "decimen",
  subtitle: "Files over light, sans-io: an LT carousel and a RaptorQ alternative",
  author: "Javier Fernandez",
  credit: "JAVIER FERNANDEZ, EDITOR",
  contact: "jotafernand.casaroja.es",
  date: "2026-11-28",
  docid: "ISSS-TR-0507",
  running: "decimen — a technical report",
  abstract: [
    decimen is a Rust workspace of five crates and about 6,400 lines that move a file from
    one device to another through a screen and a camera. `decimen` reimplements the
    wire format of Decimen Optical Transfer, a web application that streams a file as
    animated QR codes protected by a Luby-transform fountain code. `lucifer` keeps
    everything above the erasure code and replaces the code with RaptorQ. Three adapters
    turn either codec's frames into QR codes in a live window, in a movie file, or in
    PNG images, and read them back.

    The codecs are sans-io: bytes in, bytes and events out, with no camera, screen, clock
    or random numbers inside. We describe the crates module by module, show that
    `decimen` agrees with the TypeScript original byte for byte in both directions,
    and measure the two codes against each other under frame loss. At 1 MB and 32 MB,
    RaptorQ completed with 1.000–1.011 times the minimum number of frames, where the LT
    carousel needed 1.17–1.64 times on average, and up to 6.3 times under loss in step
    with its cycle. Every listing is from the working tree as of the
    date above, and every quoted output is from a recorded run.
  ],
  meta: (
    ("Status", [Describes the uncommitted working tree of 2026-11-28]),
    ("Targets", [Any Rust target with `alloc`; tested on x86_64 Linux, built for `thumbv7em-none-eabihf` and `wasm32-unknown-unknown`]),
    ("Upstream", [#link("https://github.com/bashalarmistalt/decimen-optical-transfer")]),
  ),
)

#show heading: it => { show raw.where(block: false): r => r.text; it }

#outline(title: none, depth: 1, indent: 1em)
#pagebreak()

#include "overview.typ"

#part("The Decimen format", [A faithful reimplementation of wire v3: frames, the LT carousel, the file container, and the machines that drive them.])
#include "crates/decimen.typ"

#part("RaptorQ", [The same transfer with a near-MDS code: a new header for RFC 6330's parameters, and the same container and verification above it.])
#include "crates/lucifer.typ"

#part("Adapters", [QR codes on a screen, in a movie, and in images, for either codec, and a scanner that reads both.])
#include "crates/adapters.typ"

#part("Measurements", [How many frames each code needs, and how long a sender must keep transmitting, when frames are lost.])
#include "crates/measurements.typ"

#show: appendices
#include "appendix-conformance.typ"
#include "appendix-issues.typ"
#include "appendix-method.typ"

#bibliography("refs.bib", title: "References", style: "ieee")
