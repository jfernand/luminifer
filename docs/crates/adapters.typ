#import "../lib.typ": *

= Adapters <adapters>

The codecs stop at frame bytes. Four crates take them the rest of the way to light and back. The `optic` crate turns frames into QR symbols and greyscale images, and finds and decodes QR codes in images, for either codec. The `optic-window` crate shows a stream live in a window. The `optic-movie` crate writes a stream as a movie file, and plays movie files back into a receiver. Each of these comes with a command-line tool. The `optic-web` crate puts luminifer in a web browser.

#spec(
  ("Source", [#repo("crates/optic/"), 1,510 lines · #repo("crates/optic-movie/"), 494 lines · #repo("crates/optic-window/"), 595 lines · #repo("crates/optic-web/"), 401 lines, with their tests]),
  ("Depends on", [`qrcode` (encoding), `rqrr` (detection and decoding), `image` and `png` (files), `winit` and `softbuffer` (the window), the `ffmpeg` command (video)]),
  ("Tools", [`optic send` / `optic recv` (PNG frames), `optic-show` (live window), `optic-movie encode` / `decode`, and the pages of `luminifer.casaroja.es`]),
  ("Tests", [10 for `optic`, 3 for `optic-movie`, 5 for `optic-web`, and the recorded runs below]),
)

== QR symbols

`optic::qr` encodes one frame as one QR symbol, the way DOT does: error correction level L, a version fixed for the whole stream, and a pinned mask. Level L suits this channel because the fountain code already handles loss: a frame is either decoded whole or dropped. The version is the smallest whose byte-mode capacity holds the frame, so the default 2,953-byte frame takes version 40 exactly, and `version_for` is tested on that boundary.

Two choices keep the symbols correct. Byte mode is forced, since a general-purpose encoder may switch to Kanji mode for a pair of binary bytes that happens to be valid Shift JIS, and a decoder would hand it back transcoded. And the mask can be pinned, which DOT does for about four times faster generation, since any declared mask is valid to a decoder:

#srcfile("crates/optic/src/qr.rs", lines: ((69, 82),), notes: ((73, [The pinned path builds the symbol from `qrcode`'s public pieces, codewords, canvas and mask, skipping the eight-way mask evaluation. `Mask::Best` keeps it for the fussiest scanners.]),))[```rust
pub fn encode(data: &[u8], version: Version, config: &QrConfig) -> Result<Self, QrError> {
    let bits = byte_bits(data, version, config.ec_level)?;
    let colors = match config.mask {
        Mask::Best => QrCode::with_bits(bits, config.ec_level)?.into_colors(),
        Mask::Pinned(pattern) => {
            let (data, ec) =
                qrcode::ec::construct_codewords(&bits.into_bytes(), version, config.ec_level)?;
            let mut canvas = Canvas::new(version, config.ec_level);
            canvas.draw_all_functional_patterns();
            canvas.draw_data(&data, &ec);
            canvas.apply_mask(pattern);
            canvas.into_colors()
        }
    };
```]

`raster::render` draws symbols in a grid with a quiet zone around each, which is DOT's multi-code mode: every cell is an ordinary frame, so a receiver needs no notion of layout. `Transmitter` puts these together. Image number `tick` carries frames `tick·n` to `tick·n + n − 1` for `n` codes per image, and, like the senders it wraps, it holds no cursor.

== Finding codes

`raster::detect` hands a greyscale image to `rqrr` @wanzenbug2026rqrr, which finds finder patterns, groups them into candidate grids, and decodes each. It returns every code it found as a `Detection`: four corners in image pixels, and a payload if the code decoded. `raster::scan` keeps only the payloads. The corners serve the camera adapter of @optic-camera, which outlines codes and meters their pixels.

Two things go wrong, and `detect` answers each. A camera's modules have soft edges, and at 3 to 4 pixels each `rqrr` often finds a code without decoding it; enlarging that one code 2× and trying again recovers some of them. With several codes in view, `rqrr` sometimes groups finder patterns from neighbouring codes into one false grid and then misses a real one. In a recorded case, one 2×2 image of version-40 codes lost one code whatever the gap between codes or the module size, although that code decoded alone. A wider quiet zone happened to fix the first payload it was tried on, and not the next. So when a grid still fails, the image is scanned again in crops:

#srcfile("crates/optic/src/raster.rs", lines: ((178, 209),), notes: ((181, [A code that is found but doesn't decode is retried first on its own, enlarged 2× with bilinear smoothing (`retry_enlarged`). That recovers some soft, camera-sized modules.]), (184, [A frame in which every grid decoded costs one pass, which is the common case.]), (187, [Overlapping 2×2 and 3×3 crops cover grids of up to nine codes. Codes are added only if their payload is new, since a code inside an overlap is found twice.]),))[```rust
pub fn detect(width: usize, height: usize, luma: &[u8]) -> Vec<Detection> {
    assert_eq!(luma.len(), width * height);
    let mut found = detect_region(width, luma, 0, 0, width, height);
    for d in found.iter_mut().filter(|d| d.payload.is_none()) {
        d.payload = retry_enlarged(width, height, luma, d);
    }
    if found.iter().all(|d| d.payload.is_some()) {
        return found;
    }
    for n in [2, 3] {
        let (cw, ch) = (width / n, height / n);
        let (mx, my) = (cw / 4, ch / 4);
        for j in 0..n {
            for i in 0..n {
                let x0 = (i * cw).saturating_sub(mx);
                let y0 = (j * ch).saturating_sub(my);
                let x1 = ((i + 1) * cw + mx).min(width);
                let y1 = ((j + 1) * ch + my).min(height);
                for d in detect_region(width, luma, x0, y0, x1 - x0, y1 - y0) {
                    let new = d
                        .payload
                        .as_ref()
                        .is_some_and(|p| !found.iter().any(|f| f.payload.as_ref() == Some(p)));
                    if new {
                        found.push(d);
                    }
                }
            }
        }
    }
    found
}
```]

`Scanner` routes each payload by its magic. `0xD1 0x4C` goes to a luminifer receiver; everything else goes to a Decimen receiver, whose `classify` rejects foreign codes silently. One scanner therefore receives either codec, and ignores URLs and shop signs. `AnyEvent` gives the file, a message to show (rejections that speak, and failures), or progress.

#output(title: "cargo test -p optic (excerpt)")[```
test decimen_at_version_40 ... ok
test every_code_in_a_2x2_version_40_grid_decodes ... ok
test luminifer_grid_of_four_with_dropped_images ... ok
test mixed_codecs_and_foreign_codes_in_one_scanner ... ok
test survives_a_degraded_capture ... ok
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 8.83s
```]

`survives_a_degraded_capture` scales each image to three quarters with a box filter, squeezes it into grey levels 40 to 200, and adds noise of up to 12 levels. `rqrr` stopped finding codes at about 30 levels of noise on top of the same blur and contrast. A real camera's noise after its own processing is usually lower, but this is a simulation, not a camera.

`optic send` writes PNG frames and `optic recv` reads them. Recorded with a 50,000-byte file, four codes per image, and every fifth image deleted:

#output(title: "optic recv, every fifth image deleted")[```
received after 5 images, 20 codes
identical: yes
received after 5 images, 18 codes
identical: yes
```]

The first is Decimen (`k` = 18), the second luminifer (`Kt` = 18). luminifer completed on exactly the 18th code it saw.

== A live window

`optic-window` opens a window with `winit` and draws into it with `softbuffer`, a plain pixel buffer, so it needs no GPU. A worker thread renders images ahead through a bounded queue of eight, so QR encoding never stalls the event loop. Each image is scaled by the largest whole number that fits, which keeps every module the same size on screen, and centred on white. Frames advance on a timer:

#srcfile("crates/optic-window/src/lib.rs", lines: ((299, 313),), notes: ((306, [The renderer fell behind; the current image stays up one more period. `ShowStats::late` counts these.]), (310, [After a stall, the clock restarts instead of flashing the missed frames to catch up.]),))[```rust
let now = Instant::now();
if !self.paused && now >= self.next_at {
    match self.recv.try_recv() {
        Ok(img) => {
            self.current = Some(img);
            self.stats.shown += 1;
        }
        Err(TryRecvError::Empty) => self.stats.late += 1,
        Err(TryRecvError::Disconnected) => {}
    }
    self.next_at += self.period;
    if self.next_at < now {
        // Fell more than a period behind (a stalled compositor, a
        // drag): restart the clock rather than flash frames to catch up.
        self.next_at = now + self.period;
```]

The timer is not tied to the display's vertical sync. A frame can therefore stay up one refresh more or less than its share. DOT's advice stands: at least two refreshes per frame, which means 30 frames a second or fewer on a 60 Hz display. `optic-show` defaults to 15. `Space` pauses, `F` toggles fullscreen, and `Esc` quits.

#output(title: "optic-show --codec luminifer --codes 4 --fps 20 --exit-after 4")[```
shown 80 images in 4 s (0 late)
```]

Separately, a screenshot of the live window, taken with ImageMagick's `import` while it showed a four-code luminifer stream, decoded to four frames with `optic recv`. That run was not recorded by `record.sh`, since it depends on the desktop.

== Movies

`optic-movie` writes `n` images of a `Transmitter` as a movie, choosing the format from the extension. DOT exports a looping animation, and "any camera pointed at the file playing receives it like the live sender".

#dtable(columns: (auto, auto, 1fr), ("Extension", "Written by", "Settings"),
  [`.apng`, `.png`], [`png` crate], [Greyscale, lossless, loops forever],
  [`.mp4`, `.mov`, `.mkv`], [`ffmpeg`, `libx264`], [`yuv420p`, CRF 12, `-tune stillimage`; with `--lossless`, `-qp 0`],
  [`.webm`], [`ffmpeg`, `libvpx-vp9`], [`yuv420p`, CRF 18; with `--lossless`, `-lossless 1`],
)

Frames go to `ffmpeg` as raw greyscale on a pipe, so the crate needs no video library. The image is padded with white to even dimensions, which 4:2:0 chroma requires. Since the codes are grey, chroma subsampling loses nothing. Lossy settings are the default because lossless H.264 requires the High 4:4:4 Predictive profile, which many hardware players lack.

How long a movie should be depends on the codec. One Decimen cycle, `2k` frames, loops cleanly, as DOT's export does. luminifer has no cycle, so its movie should simply be long enough: `AnySender::finite_frames` is 1.5 times `Kt`, which survives a third of the frames being missed in one pass.

`read_movie` plays a movie back, APNG through the `image` crate and everything else through `ffmpeg`, and `receive_movie` feeds it to a `Scanner`:

#output(title: "optic-movie encode, then decode (luminifer, four codes per frame)")[```
wrote $TMP/loop.apng: 8 frames of 1480x1480 at 15 fps (0.5 s, 407552 bytes, 32 QR codes of 2953 bytes)
received after 5 movie frames
wrote $TMP/clip.mp4: 8 frames of 1480x1480 at 15 fps (0.5 s, 502721 bytes, 32 QR codes of 2953 bytes)
received after 5 movie frames
```]

The test suite also round-trips Decimen through APNG and MP4, lossless MKV, and WebM.

== In the browser <optic-web>

The `optic-web` crate compiles luminifer and `optic` to WebAssembly, through `wasm-bindgen`, for a static website with two pages. The send page packs a file and draws its QR codes on a canvas, one after another. The receive page opens the camera, finds and decodes codes, and downloads the file once its SHA-256 checks. Nothing is uploaded: the file goes from screen to camera, and both ends run in the browser.

The crate builds `optic` without its `decimen` feature, so the page carries luminifer only, and no AGPL code. Without that feature `optic`'s `Scanner` sends every frame to luminifer's receiver, which names a Decimen frame and ignores anything else. `optic` owns the `File` and `BlockState` types its adapters see, so they don't depend on which codec is compiled in.

JavaScript keeps the DOM, the timer and the camera; the crate's interface is numbers, strings and byte arrays. `u64` counters are returned as `u32`, since a `u64` reaches JavaScript as a `BigInt`, which doesn't mix with ordinary numbers. `scan_rgba` keeps no state, so a pool of Web Workers can run it on several camera frames at once. Each worker takes the newest frame when it is free, as `optic-cam`'s scanner threads do, so a slow scan skips frames rather than queueing them. One `WebReceiver` on the page's thread takes every result:

#srcfile("crates/optic-web/src/lib.rs", lines: ((103, 120),))[```rust
pub fn scan_rgba(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    let luma = rgba_to_luma(rgba);
    if luma.len() < width * height {
        return Vec::new();
    }
    let mut out = Vec::new();
    for d in optic::detect(width, height, &luma[..width * height]) {
        out.push(u8::from(d.payload.is_some()));
        for (x, y) in d.corners {
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&y.to_le_bytes());
        }
        let payload = d.payload.unwrap_or_default();
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
    }
    out
}
```]

The receive page reports the speed in bytes of the packed container per second, counting only useful symbols, over the last 3 seconds and since the first code. In headless Chrome, with a fake camera playing a recorded luminifer stream, a 29.3 KB file arrived byte-identical in 6.1 s, at 4.8 KB/s on average. That run was not recorded by `record.sh`, and no phone has been measured yet.

#takeaways(
  [The `optic` crate works with either codec: frames to QR images and back, with one `Scanner` that routes Decimen and luminifer frames by magic and stays silent on everything else.],
  [`rqrr` can misgroup finder patterns between neighbouring codes; the scanner rescans in crops when any grid fails, and grids of four version-40 codes then decoded in full.],
  [The window and the movie writer are thin: a timer and a pixel buffer, and a pipe to `ffmpeg`. Both round-trip real files.],
  [`optic-web` runs luminifer in a browser, without the Decimen codec, so the website contains no AGPL code.],
)
