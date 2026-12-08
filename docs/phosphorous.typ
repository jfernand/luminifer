// (c) Javier Fernandez @ JotaSoft 2026
#import "isss-template.typ": *
#import "lib.typ": *

#show: isss-doc.with(
  title: "phosphorous",
  subtitle: "Files over light, sans-io: an LT carousel and a RaptorQ alternative",
  author: "Javier Fernandez",
  credit: "JAVIER FERNANDEZ, EDITOR",
  contact: "jotafernand.casaroja.es",
  date: "2026-11-28",
  docid: "ISSS-TR-0507",
  running: "phosphorous — a technical report",
  abstract: [
    phosphorous is a Rust workspace of seven crates and about 10,400 lines that move a file from
    one device to another through a screen and a camera. `decimen` reimplements the
    wire format of Decimen Optical Transfer, a web application that streams a file as
    animated QR codes protected by a Luby-transform fountain code. `luminifer` keeps
    everything above the erasure code and replaces the code with RaptorQ. Three adapters
    turn either codec's frames into QR codes in a live window, in a movie file, or in
    PNG images, and read them back; a fourth receives them through a camera, with the
    instruments to see why codes fail, and a viewer sets cameras up.

    The codecs are sans-io: bytes in, bytes and events out, with no camera, screen, clock
    or random numbers inside. We describe the crates module by module, show that
    `decimen` agrees with the TypeScript original byte for byte in both directions,
    and measure the two codes against each other under frame loss. At 1 MB and 32 MB,
    RaptorQ completed with 1.000–1.011 times the minimum number of frames, where the LT
    carousel needed 1.17–1.64 times on average, and up to 6.3 times under loss in step
    with its cycle. Live, an iPhone delivered this report to a laptop camera byte-identical
    in seven of eight runs, each needing exactly RaptorQ's minimum of symbols; the failed
    captures were blown-out codes in sun and, otherwise, captures spanning a change of code.
    Every listing is from commit #raw(pinned), and every quoted output is from a recorded run.
  ],
  meta: (
    ("Status", [Describes commit #raw(pinned)]),
    ("Targets", [Any Rust target with `alloc`; tested on x86_64 Linux, built for `thumbv7em-none-eabihf` and `wasm32-unknown-unknown`]),
    ("DOT", [#link("https://github.com/bashalarmistalt/decimen-optical-transfer")]),
  ),
)

#show heading: it => { show raw.where(block: false): r => r.text; it }

#outline(title: none, depth: 1, indent: 1em)
#pagebreak()

#include "introduction.typ"
#pagebreak()

#include "overview.typ"

#show: part.with("I", "The Decimen format", [A faithful reimplementation of wire v3: frames, the LT carousel, the file container, and the machines that drive them.])
#include "crates/decimen.typ"

#show: part.with("II", "RaptorQ", [The same transfer with a near-MDS code: a new header for RFC 6330's parameters, and the same container and verification above it.])
#include "crates/luminifer.typ"

#show: part.with("III", "Adapters", [QR codes on a screen, in a movie, and in images, for either codec, and a scanner that reads both.])
#include "crates/adapters.typ"

#show: part.with("IV", "Cameras", [Receiving through a camera, the instruments that show why codes fail, and a viewer to set cameras up with.])
#include "crates/camera.typ"

#show: part.with("V", "Measurements", [How many frames each code needs when frames are lost, and what happened with a real phone and real cameras.])
#include "crates/measurements.typ"
#include "crates/field.typ"

#show: appendices
#include "appendix-codes.typ"
#include "appendix-conformance.typ"
#include "appendix-issues.typ"
#include "appendix-method.typ"

#bibliography("refs.bib", title: "References", style: "ieee")
