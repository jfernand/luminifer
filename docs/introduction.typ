#import "lib.typ": *

#unnumbered[Introduction]

I was looking for a way to get data out of a computer after a very limited boot with a USB drive; this data was just a simple inventory of the machine's hardware. Writing to a USB device without OS support is possible with UEFI, but once the question popped into my head I was reminded of some device, back in the fogs of my memory, that could be programmed by a series of flashes#footnote[The Timex Datalink watch (1994), made with Microsoft. Held up to a CRT monitor, it read appointments, phone numbers and reminders from patterns of bars a PC program flashed on the screen: a one-way optical link from a screen to a sensor, like the one this report is about.], which in turn reminded me of a story of how radio amateurs were experimenting with laser line-of-sight technology, and had recently broken a distance record sending a (voice) message between two mountain peaks.

Curiosity led me to the Decimen repository @bashalarmistalt2026decimen, and the floodgates were open: my exploration of the world of coding pretty much stopped at Reed–Solomon codes, and here we had several decades of progress following those. It began as a simple "let's reimplement this in code, and let's do some reading about fountain codes, etc.", but eventually I had to try it for real, with Raptor codes as an improvement over what the folks behind Decimen had done.

The `decimen` crate is just a facsimile of their code, and it is attributed as such. The genius is theirs, as is the insanity of having done it in TypeScript. It truly boggles my mind to ponder the enormous amount of incredible engineering work that has been poured over the piddle puddle that is JavaScript.

#v(10pt)
#align(right)[_Javier, Thanksgiving 2026_]
