#import "../lib.typ": *

= Measurements <measurements>

The `compare` example in `crates/luminifer/examples/` sends the same container through both crates' full stacks, sender to receiver, over a channel that drops each frame independently with probability `p`. It counts two things until the receiver reports `Completed`:

- *fed*, the frames the receiver actually saw, divided by the source block count (`k` for Decimen, `Kt` for luminifer). It measures the code's overhead. 1.000 is the floor for any code.
- *emitted*, the frames the sender had to show, received or not, divided by the same count. It measures wall-clock time at a fixed frame rate. The floor for any code is `1 / (1 - p)`: 1.053 at 5% loss, 1.111 at 10%, 1.250 at 20%, 1.429 at 30% and 2.000 at 50%.

The payload is incompressible noise, so both containers hold the same bytes, at DOT's default frame size of 2,953 bytes. Each trial uses a different loss pattern and, for Decimen, a different session id. Both codes see the same loss pattern in a trial. The milliseconds are wall-clock for one whole simulated transfer on one core, packing excluded, and are examples of one run.

== 1 MiB, ten trials

#output(title: "compare 1048576 2953 10", size: 5.1pt)[```
payload 1048576 B, frame 2953 B, LT k = 358, RaptorQ Kt = 358 (Z = 1), raptorq encoder setup 5.6 ms
| loss | LT fed/k (mean · worst) | RQ fed/Kt (mean · worst) | LT emitted/k (mean · worst) | RQ emitted/Kt (mean · worst) | LT ms | RQ ms |
| 0% | 1.000 · 1.000 | 1.000 · 1.000 | 1.000 · 1.000 | 1.000 · 1.000 | 5 | 3 |
| 5% | 1.186 · 1.307 | 1.000 · 1.000 | 1.244 · 1.372 | 1.047 · 1.078 | 5 | 6 |
| 10% | 1.207 · 1.483 | 1.000 · 1.000 | 1.337 · 1.656 | 1.107 · 1.145 | 5 | 5 |
| 20% | 1.168 · 1.265 | 1.000 · 1.000 | 1.461 · 1.656 | 1.248 · 1.293 | 6 | 6 |
| 30% | 1.200 · 1.427 | 1.000 · 1.000 | 1.712 · 2.070 | 1.423 · 1.469 | 6 | 6 |
| 50% | 1.390 · 1.458 | 1.000 · 1.000 | 2.769 · 3.061 | 1.994 · 2.134 | 6 | 6 |
```]

With 358 symbols in one block, RaptorQ completed with exactly `Kt` frames in all sixty trials. Its emitted column sits just below the `1 / (1 - p)` floor in all five lossy rows. That floor is an expectation, not a bound, and the ten trials use the same ten loss seeds at every rate, so their deviations are correlated from row to row. The LT carousel needed 17% to 39% more frames on average, and up to 48% more in the worst trial.

== 32 MiB, three trials

#output(title: "compare 33554432 2953 3", size: 5.1pt)[```
payload 33554432 B, frame 2953 B, LT k = 11449, RaptorQ Kt = 11445 (Z = 2), raptorq encoder setup 196.5 ms
| loss | LT fed/k (mean · worst) | RQ fed/Kt (mean · worst) | LT emitted/k (mean · worst) | RQ emitted/Kt (mean · worst) | LT ms | RQ ms |
| 0% | 1.000 · 1.000 | 1.000 · 1.000 | 1.000 · 1.000 | 1.000 · 1.000 | 176 | 140 |
| 5% | 1.391 · 1.436 | 1.002 · 1.003 | 1.464 · 1.508 | 1.053 · 1.056 | 219 | 204 |
| 10% | 1.359 · 1.400 | 1.004 · 1.006 | 1.511 · 1.551 | 1.115 · 1.119 | 216 | 208 |
| 20% | 1.458 · 1.651 | 1.004 · 1.006 | 1.822 · 2.072 | 1.257 · 1.266 | 247 | 209 |
| 30% | 1.335 · 1.443 | 1.002 · 1.004 | 1.904 · 2.072 | 1.434 · 1.444 | 243 | 206 |
| 50% | 1.644 · 1.682 | 1.006 · 1.011 | 3.284 · 3.363 | 2.005 · 2.008 | 229 | 211 |
```]

At 32 MiB the container is two RaptorQ blocks of about 5,700 symbols each (`Kt` is four less than Decimen's `k` because luminifer's symbols are one byte longer). RaptorQ needed at most 1.1% more frames than `Kt`, which is the price of two blocks each needing its own `K` while loss falls unevenly between them. The LT carousel needed 34% to 64% more on average, and 68% more in the worst trial. In wall-clock terms, a Decimen sender at 20% loss has to keep transmitting for 1.82 times as long as a loss-free transfer would take, a luminifer sender for 1.26 times.

== Where the time goes

The CPU columns are close. In these runs neither code's decoder dominates: most of the time goes to producing and parsing frames, which both crates do the same way, and to hashing and copying. RaptorQ's costs show up in two places the table only hints at. Its encoder setup took 197 ms at 32 MiB, before the first frame, where Decimen's took none. And its decoder works in bursts, one linear solve per block, where Decimen's peels a little on every frame. Neither is large next to a transfer that takes many seconds at 60 frames a second. A 32 MiB transfer at 60 frames a second takes 3 minutes 11 seconds even without loss.

== Loss in step with the carousel

Losses on a real link are not independent, and one pattern is especially bad for the carousel: loss that repeats with a period dividing the cycle length. A display and a camera running at related rates produce exactly that. It came up while testing `optic` (@adapters), when deleting every third image of four codes, 12 frames in every 36, failed to deliver an 18-block Decimen file even from two cycles: the cycle is 36 frames, so the same sweep positions were lost in every cycle, and only repair frames were left to recover them.

The `aliasing` example measures it: lose `g` consecutive frames out of every `3g`, a third of the stream, with an 18-block file.

#output(title: "aliasing", size: 6.4pt)[```
| group g | loss pattern | LT emitted (k = 18) | RQ emitted (Kt) |
| 1 | lose frames 1..1 of every 3 | 169 | 27 (Kt = 18) |
| 2 | lose frames 2..3 of every 6 | 96 | 26 (Kt = 18) |
| 4 | lose frames 4..7 of every 12 | 96 | 26 (Kt = 18) |
| 6 | lose frames 6..11 of every 18 | 34 | 24 (Kt = 18) |
```]

No code can finish before the 18th frame that gets through, which these patterns deliver at positions 27, 26, 26 and 24. RaptorQ finished at exactly those positions: periodic loss cost it nothing beyond the loss itself. The LT carousel needed 34 to 169 frames, up to 6.3 times as many, because a sweep position lost in one cycle is lost in every cycle, and those blocks can only be peeled out of repair frames. How bad it gets depends on how the lost positions fall across the sweep and the repairs, which this table doesn't separate.

== What this does not show

The channel is a simulation. Apart from the periodic patterns above, losses are independent; a real camera also loses frames in bursts, and catches some twice. Random bursts were not measured. Frame rate, capture rate, QR detection and multi-code layouts are outside both crates and outside these numbers.

#takeaways(
  [RaptorQ needed 1.000–1.011 times the minimum frames in every run; the LT carousel needed 1.17–1.64 times on average.],
  [luminifer's sender time tracks the `1 / (1 - p)` floor; Decimen's sits 17–64% above it under loss.],
  [The CPU cost of RaptorQ is a one-time encoder setup (197 ms at 32 MiB) and a solve per block, small next to the transfer itself.],
)
