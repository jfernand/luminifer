#import "../lib.typ": *

= Field results <field>

Everything before this chapter ran on rendered images. This one is a phone and two cameras on 2026-11-28. An iPhone played a movie of this report as a luminifer stream: 500-byte frames (QR version 15 at level L), one code per frame, 10 frames a second, 616 symbols in all, an H.264 MP4 of 92.6 seconds made with `optic-movie` (@adapters). `luminifer` was called `lucifer` then, and the run logs use that name. The phone fetched it from the laptop over its USB cable. A laptop camera, and then an inspection camera, read it with `optic-cam`. The runs could not be scripted, so their outputs were saved as they happened; @app-method says how.

== Eight transfers

Seven of eight runs delivered the file, byte-identical and SHA-256-verified, every time. The first seven used the laptop's camera, a 720p "BisonCam" at 30 frames a second in MJPEG; the eighth used the second camera of @field-yw.

#dtable(columns: (auto, auto, auto, auto, 1fr), ("Run", "Camera", "Time", "Codes read", "Notes"),
  [1], [laptop], [150.2 s], [937], [the first transfer by camera],
  [2], [laptop], [242.9 s], [1,195], [slow; not instrumented yet],
  [3], [laptop], [112.4 s], [1,130], [block map: 433 received, 183 recovered],
  [4], [laptop], [stopped at 300 s], [904], [474 of 616 useful; 3 codes a second against 9–13 in other runs],
  [5], [laptop], [72.2 s], [975], [],
  [6], [laptop], [66.9 s], [1,058], [the snitch run of @field-tears],
  [7], [laptop], [78.2 s], [897], [the blocks-known run of @field-rate],
  [8], [YW3609A, 35 mm], [64.2 s], [1,192], [codes found in 99% of frames],
)

#output(title: "optic-cam, run 6 (laptop camera)")[```
Transfer complete
596086 bytes, application/pdf
SHA-256 verified (1af49d8f37854b03...)
  444 received, 172 recovered, 0 missing, 172 repair symbols
time: 66.9 s, 66.2 s from the first code
camera: 1994 frames at 29.8 fps, 1993 scanned
codes read: 1058, 616 useful
```]

Every completed run needed exactly 616 symbols, RaptorQ's minimum, as each block map's received plus repair counts show; run 3's card says 615 useful because the symbol that completed a transfer wasn't counted, a display bug fixed the same day. The camera's losses cost time, never extra symbols. What varied was how many codes a second the camera read, and the rest of this chapter is about why.

== Light <field-light>

The laptop camera has no exposure control at all: its controls are brightness, contrast, gamma and the like, applied after the sensor, plus a "dynamic framerate" switch that lets it slow down in dim light. A sweep of gamma and of that switch, 15 seconds per setting with the phone in place, gave:

#output(title: "field.py sweep (laptop camera, sunny)", size: 6.4pt)[```
dyn gamma  fps  found decoded codes/s  dark light contrast clipped
 1      4  29.0    49%     38%    10.9    59   231      172   21.8%
 1      8  29.0     6%      3%     1.0    67   230      163   19.3%
 1     12  29.0    70%     45%    13.1    97   235      138   21.8%
 1     16  28.9    80%     50%    14.4   116   236      120   20.5%
 0      4  29.0    56%     39%    11.3    55   226      170   15.3%
 0      8  28.9    72%     50%    14.5    65   227      163   15.2%
 0     12  29.0    55%     39%    11.2    95   232      137   17.3%
 0     16  28.9    73%     44%    12.8   111   231      121   11.9%
```]

In that light, 12–22% of each code's pixels were clipped to white whatever the setting. Gamma moved only the dark modules (55 to 116), at the cost of contrast, and could not unclip the white: a camera that cannot shorten its exposure cannot stop a bright screen blowing out. The frame rate held at 29 frames a second, so the dynamic-framerate switch made no difference in that light.

One run read almost nothing. Its frame level, second by second, shows no change of light, and its code levels matched its neighbours', so whatever stopped it was invisible to whole-code averages. The sun moving in and out of clouds was the likely cause, though this log can't confirm it:

#output(title: "field.py sweep, the worst run", size: 5pt)[```
dyn=1 gamma=8, per second: level / frames with a code found
  0s 109/2  1s 120/2  2s 126/2  3s 127/1  4s 127/2  5s 127/1  6s 127/0  7s 127/2  8s 126/1  9s 126/1  10s 126/2  11s 126/3  12s 126/1  13s 126/1  14s 126/2  15s 125/1
```]

A later run, in other light, was clipped by nothing: its decoded and undecoded codes had the same levels, so its failures had another cause.

#output(title: "field.py snitch (run 6)")[```
decoded   codes  46: dark  55.2 light 214.1 contrast 158.9 clipped  0.1%
undecoded codes 223: dark  59.4 light 206.3 contrast 146.9 clipped  0.0%
frames saved by reason: periodic 65, undecoded 209
```]

== Tears <field-tears>

The snitch's pictures of those failures show the cause. A camera with a rolling shutter @liang2008analysis reads its sensor row by row, over most of a frame period, and the phone switches codes every 100 ms. A capture that spans a switch sees the old code above, the new one below, and a band of half-grey modules where the switch happened. QR's error correction at level L cannot absorb that.

#figure(image("../figures/torn-frames.png", width: 100%), caption: [A decoded frame (left) and four that weren't, from run 6. The strips show the share of half-grey pixels in each band of rows: a band near the top (two frames), two bands, a band at the bottom.]) <fig-torn>

All 223 failed codes of run 6 had the extra grey; none failed while crisp. At 30 captures a second and 10 codes a second, almost every switch tears one of the three captures of its code, which predicts about a third of captures torn: run 6 found a code in 89% of frames and decoded one in 53%.

The receiver cannot time its captures to miss the switches. A USB webcam runs on its own clock with no trigger, the phone switches on its own clock with no way to ask it to wait, and a rolling-shutter readout of about 30 ms in every 33 ms leaves almost no safe window. But tears cost little: each code is on screen for three captures, and the other two are usually clean, so the receiver caught about 93% of the symbols sent. The cures are on the sending side, staggered multi-code grids among them (@app-issues), or a global-shutter machine-vision camera with a trigger input, which Linux can drive through Aravis @pacaud2026aravis; such a camera could be fired between the phone's switches, once the receiver has learned their timing from the blended captures it sees.

== Rate and blocks known <field-rate>

Useful symbols arrived at a steady rate through run 6, and the live rate, in bytes sent over a 3-second window, stayed steady with them:

#output(title: "field.py rate (run 6)")[```
t= 6s useful  35  live rate  3.5 KB/s
t=30s useful 262  live rate  4.7 KB/s
t=66s useful 606  live rate  4.6 KB/s
live rate: mean 4.38 KB/s, max 4.97 KB/s
```]

Blocks known tell another story. A source symbol is a block the moment it arrives; a repair symbol reveals nothing until RaptorQ solves, and then everything at once. Run 7 logged both:

#output(title: "field.py blocks (run 7)")[```
t= 78.13s symbols 615/616  blocks known 374/616
t= 78.18s symbols 616/616  blocks known 616/616
```]

The 616th symbol completed the set, and 242 blocks, 39% of the file, became known on that one frame. A first version of the stats card compared the live rate with an average that divided the unpacked file size by the time, and showed an impossible peak below the average; the file is gzipped to about half its size, and both are now in bytes sent.

== A second camera <field-yw>

The second camera was a "YW3609A": a USB inspection camera on a Z-Star bridge chip, MJPEG only (3840×2160 at 10 frames a second, 1920×1080 at 30), with a C-mount 35 mm f/1.6 lens about a metre from the phone. The lens focused only once a 5 mm spacer ring went on: the camera has a CS-mount flange, 5 mm shorter than C. Unlike the laptop camera it has manual exposure, though no gain:

#output(title: "optic-cam --list-controls (YW3609A)")[```
auto_exposure                       3   range 0..=3, default 3  1=Manual Mode, 3=Aperture Priority Mode
exposure_time_absolute          10000   range 312..=80000, default 156
```]

Its exposure values do not follow the V4L2 convention of 100 µs units @linux2026camera: at 80000, eight seconds by that convention, the frame rate stayed at 30 frames a second. In about a third of runs its manual exposure didn't take, the camera staying in automatic exposure for the whole run; that is why `optic-cam` now applies requested controls again once frames flow (@optic-camera). With manual exposure set in `test-cam`, run 8 compared with the laptop camera's run 6:

#output(title: "field.py compare", size: 6.4pt)[```
laptop webcam, 720p      scanned 29.8/s  found  89%  decoded  53%  useful  9.3/s  dark  56.9  light 211.4  contrast 154.4  clipped  0.1%
YW3609A + 35 mm, 1080p   scanned 29.3/s  found  99%  decoded  63%  useful  9.7/s  dark  48.0  light 161.0  contrast 113.1  clipped  0.0%
```]

With the code filling the frame at about 12 pixels per module, it found a code in 99% of frames and caught 9.7 of the 10 symbols sent each second, so the receiver is now limited by the sender. The failures that remain are again switches between codes, here mostly blended over the whole code rather than torn, as a longer exposure spans more of each switch.

#figure(image("../figures/yw3609a-frames.png", width: 100%), caption: [Run 8: a decoded frame (left) and three that weren't, with half-grey modules where the phone switched codes during the exposure.]) <fig-yw>

Its 4K mode is worse for this. At 8.6 frames a second each readout takes so long that almost every capture spans a switch:

#output(title: "optic-cam at 3840×2160 (YW3609A)")[```
camera: 33 frames at 8.6 fps, 26 scanned
codes read: 0
```]

Is the 4K real? Nothing the camera reports names its sensor; an IMX415 @sony2019imx415, common in such cameras, would fit. Three checks on one scene: the 1080p mode shows the same field as 4K, so it is scaled from the whole sensor, not cropped; 4K has sharper edges; and it has 2.8 times the pixel-level noise of 1080p, which upscaling cannot create. So the 4K pixels are real samples, of a sensor of more than 2 megapixels, though the lens and the MJPEG compression needed for USB 2.0 soften them.

#output(title: "sensor.py (defocused still scene, then the phone)", size: 6.4pt)[```
4K shrunk vs 1080p: mean abs difference 0.87
4K centre crop vs 1080p: mean abs difference 34.79
edge width (4K px): 4K median 3.68, 1080p median 5.21, ratio 1.42
4K     pixel noise sd 2.78, neighbour correlation lag1 +0.47, lag2 -0.18
1080p  pixel noise sd 0.99, neighbour correlation lag1 +0.47, lag2 +0.16
```]

#figure(image("../figures/sensor-patch.png", width: 70%), caption: [The same part of the code at 4K (left) and at 1080p enlarged 2× (right), both shown at 3×: the 4K has finer grain and edges, the 1080p blockier ones.]) <fig-sensor>

Its USB descriptors also declare a microphone, and Linux makes a sound card of it, but every read fails and no sample ever arrives, with video streaming or without. The bridge's firmware declares a microphone that the board doesn't seem to have:

#output(title: "the YW3609A's microphone")[```
arecord: pcm_read:2240: read error: Input/output error
bytes recorded: 0
```]

#takeaways(
  [Seven of eight live transfers delivered the report byte-identical, each with exactly the 616 symbols RaptorQ needs; a camera's losses cost time, never symbols.],
  [In sun, a camera without exposure control clipped 12–22% of each code; otherwise the failures were captures spanning a switch of codes, which cost little because each code is captured about three times.],
  [An inspection camera with manual exposure and a 35 mm lens found a code in 99% of frames and caught 97% of the symbols sent: the receiver is now faster than the sender.],
)
