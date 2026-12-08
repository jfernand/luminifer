#import "lib.typ": *

= Erasure codes and fountain codes <app-codes>

This appendix is the background the codec chapters assume: what kind of channel a screen and a camera make, why repeating a file over it is slow, and how fountain codes, from LT to RaptorQ, do better. It is a summary for readers of this report; MacKay's chapter @mackay2003information and Shokrollahi and Luby's monograph @shokrollahi2011raptor are the full treatments.

== The channel loses frames; it doesn't corrupt them

Every QR code carries Reed–Solomon error correction @reed1960polynomial inside the symbol @iso18004. At level L it repairs a few percent of wrong codewords; beyond that, the code doesn't decode at all. So from the receiver's side a frame arrives whole, or not at all: a blurred, torn or missed capture is a lost frame, not a wrong one. The channel above QR is therefore an *erasure channel*: each frame is lost with some probability $p$, the receiver knows which frames it has, and it never sees a wrong one. It is also one-way: the receiver cannot ask for a frame again. Both crates use QR's level L, the least correction and the most data per code, and leave the losses to the fountain code; @field-tears shows what such a lost frame looks like: a capture torn between two codes, which no amount of QR's correction could repair.

== Repeating the file is slow

The simplest sender cuts the file into $k$ blocks and shows them in a loop. A receiver then needs every one of the $k$ blocks, and a block lost in one pass has to wait for the next. With losses independent at rate $p$, the expected number of passes until every block has arrived is

$ E["passes"] = sum_(j >= 0) (1 - (1 - p^j)^k) approx (ln k + gamma) / (ln(1 \/ p)) + 1 / 2 $

with $gamma approx 0.577$, the coupon collector's problem again. An ideal code would need only $k$ frames that arrive, $1 \/ (1 - p)$ passes' worth. For the 616 blocks of the movie of @field:

#dtable(columns: (auto, auto, auto, auto), ("Loss", "Repeating loop", "Ideal code", "Loop's cost"),
  [5%], [2.86 passes], [1.05], [2.7×],
  [10%], [3.52], [1.11], [3.2×],
  [30%], [6.31], [1.43], [4.4×],
  [50%], [10.60], [2.00], [5.3×],
)

The loop's cost grows with $k$ too, as $ln k$, and loss in step with the loop can keep a block from ever arriving, as @measurements found even for the LT carousel. A code fixes both by making every frame useful whichever frames are lost.

== Erasure codes

An $(n, k)$ erasure code turns $k$ source symbols into $n$ encoded ones, and recovers the source from enough of them. The best possible is *maximum distance separable* (MDS): any $k$ of the $n$ suffice. Reed–Solomon codes are MDS. They treat the $k$ source symbols as the coefficients of a polynomial over a finite field and send its values at $n$ points; any $k$ values determine the polynomial again @reed1960polynomial. Over $"GF"(256)$, where each symbol is a byte, at most 255 points are distinct, so $n <= 255$. The rate $k \/ n$ is also fixed in advance: a sender that guesses the loss rate low runs out of symbols, and one that guesses high wastes them. QR uses Reed–Solomon within each symbol, where both limits are fine; across a whole file they are not.

== Fountain codes

A *fountain code* has no rate @byers1998digital @mackay2005fountain. The sender produces as many encoded symbols as anyone wants, each from the same $k$ source symbols, and a receiver that collects any $k (1 + epsilon)$ of them recovers the source, for a small overhead $epsilon$. The receiver doesn't care which symbols it got, so neither the sender nor the receiver needs to know the loss rate, and there is nothing to send back. This is exactly the screen-and-camera case: the sender just keeps going.

== LT codes <app-lt>

LT codes @luby2002lt, for _Luby transform_ after their inventor, Michael Luby, were the first practical fountain codes. Each encoded symbol is the XOR of $d$ source symbols, chosen at random, with the *degree* $d$ drawn from a degree distribution. The sender and the receiver derive the same choice from the symbol's number, so it never has to be sent.

The receiver decodes by *peeling*. A symbol of degree 1 is a source symbol; XORing it out of every other symbol that contains it lowers their degrees, and makes new symbols of degree 1, which are peeled in turn. Everything depends on the degree distribution. The *ideal soliton* distribution,

$ rho(d) = cases(1 \/ k & "if" d = 1, 1 \/ (d (d - 1)) & "if" 2 <= d <= k) $

releases, on average, exactly one new degree-1 symbol per symbol peeled, and fails on the first unlucky gap. The *robust soliton* adds a margin $tau$ and normalises the sum:

$ tau(d) = cases(R \/ (d k) & "if" d < k \/ R, R ln(R \/ delta) \/ k & "if" d = k \/ R, 0 & "if" d > k \/ R) quad "with" quad R = c ln(k \/ delta) sqrt(k) $

With it, $k + O(sqrt(k) ln^2(k \/ delta))$ symbols suffice with probability at least $1 - delta$, at a cost of $O(ln(k \/ delta))$ XORs per symbol. DOT's first wire format used the robust soliton with $c = 0.1$ and $delta = 0.5$. Sender and receiver had to compute the distribution bit for bit alike, which is why DOT wrote its own logarithm: JavaScript engines may round `Math.log` differently, and one ulp moved a boundary of the distribution and desynchronised the two ends (@crate-decimen).

== Systematic codes, and Decimen's carousel <app-carousel>

A *systematic* code sends the source symbols themselves among the encoded ones, so a receiver that loses nothing decodes for free. A *carousel* is a sender that sends the same sequence of frames over and over, in a loop, so a receiver can join at any point and wait for what it missed to come round again. Decimen's carousel, since its wire v2, is a systematic LT code arranged in cycles of $2k$ frames: the $k$ source blocks in order, then $k$ repair frames, each the XOR of 4 to 24 blocks, uniformly. Uniform mid-range degrees replaced the soliton because, after a sweep, the receiver already holds most blocks; a repair frame's useful degree is the number of its blocks still missing, and low-degree soliton frames mostly repeated blocks it had. A clean sweep costs exactly $k$ frames. Under loss the repairs must be peeled, and @measurements found the carousel needing 1.17 to 1.64 times $k$ frames on average, and up to 6.3 times under loss in step with the cycle.

== Raptor codes and RaptorQ

Raptor codes @shokrollahi2006raptor put a *precode* in front of an LT code. The source symbols are first extended, by a high-rate code, into somewhat more *intermediate* symbols, and an LT code with a constant average degree is run on those. The LT stage then only needs to recover most of the intermediate symbols, which a constant degree can do, and the precode recovers the rest. Encoding and decoding take linear time, and the overhead is small and fixed rather than growing with $k$.

RaptorQ @rfc6330 is the second standardised Raptor code, after R10 @rfc5053. Its precode mixes sparse binary (LDPC) rows with dense rows over $"GF"(256)$ (HDPC), and its decoder solves the resulting linear system by *inactivation decoding*: peeling as far as it goes, then Gaussian elimination over a small set of "inactivated" symbols. It is systematic. A source block holds up to 56,403 symbols, and an object up to 256 blocks. Its failure probability is what makes it *near-MDS*: a compliant decoder given $K'$ symbols, the block's $K$ padded up to a table size, must fail at most once in 100 times, given $K' + 1$ once in 10,000, and given $K' + 2$ once in a million (RFC 6330, §5.8). In @measurements and @field, `luminifer` completed with exactly $K$ symbols, or at most 1.1% more where a file was split into two blocks.

== The codes compared

#dtable(columns: (1fr, 1.5fr, 1.1fr, 1.3fr, 1.2fr), ("Code", "Symbols needed", "Rate", "Decoding", "In this workspace"),
  [Repeating loop], [every one of $k$], [fixed], [none], [nowhere: the baseline above],
  [Reed–Solomon], [any $k$ (MDS)], [fixed, $n <= 255$ over GF(256)], [$O(k^2)$ field operations], [inside each QR code, against errors],
  [LT, robust soliton], [$k + O(sqrt(k) ln^2(k \/ delta))$], [none], [peeling, $O(k ln(k \/ delta))$ XORs], [DOT's wire v1, no longer sent],
  [LT carousel], [$k$ on a clean sweep, more under loss], [none], [peeling, degrees 4–24], [`decimen`],
  [RaptorQ], [$K'$, rarely $K' + 1$ or $+ 2$], [none], [inactivation, about linear], [`luminifer`, through `raptorq`],
)
