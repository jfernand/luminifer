#import "../lib.typ": *

= optic-camera <optic-camera>

The `optic-camera` crate receives a stream through a camera. It contains the last adapter, and the only one that has to cope with the world: a lens, a sensor with its own ideas about exposure, a screen that changes while the camera reads it, and light that comes and goes. Its tool, `optic-cam`, shows what the camera sees with every code outlined, a map of the file filling in, and the numbers it runs on. Its instruments, a meter, a log and a frame snitch, are how the findings of @field were made.

#spec(
  ("Source", [#repo("crates/optic-camera/"), 10 files, 2,446 lines with their tests: the library (`pipeline`, `v4l2`, `convert`, `meter`, `overlay`, `text`, `snitch`) and the `optic-cam` tool]),
  ("Depends on", [`optic`, `optic-window` (the preview), `v4l` @hesse2024v4l (Linux capture), `image` (MJPEG), `fontdb` and `fontdue` @cumbo2026fontdue (text), `font8x8` (fallback text)]),
  ("Tests", [13, two of them against a simulated camera, and the live runs of @field]),
)

== Capture, scan, receive

The camera adapter is three kinds of thread. One captures frames and keeps only the newest. Several scan frames for codes in parallel. The calling thread feeds every payload to one `Scanner`, in whatever order the scans finish, which a fountain code doesn't mind.

The capture thread puts each frame in a one-frame slot, replacing a frame nobody has taken yet:

#srcfile("crates/optic-camera/src/pipeline.rs", lines: ((141, 153),), notes: ((147, [Replacing rather than queueing: scanning is slower than capture at 1080p, and a fountain code wants fresh frames, not a backlog. `skipped` counts what was replaced.]),))[```rust
thread::spawn(move || -> io::Result<()> {
    while !stop.load(Ordering::Relaxed) {
        let Some(img) = capture.next_frame()? else {
            continue;
        };
        captured.fetch_add(1, Ordering::Relaxed);
        if slot.frame.lock().unwrap().replace(Arc::new(img)).is_some() {
            skipped.fetch_add(1, Ordering::Relaxed);
        }
        slot.ready.notify_one();
    }
    Ok(())
})
```]

Workers take the frame, find codes, and meter each one they find:

#srcfile("crates/optic-camera/src/pipeline.rs", lines: ((160, 178),), notes: ((175, [`optic::detect` (@adapters) returns each code's corners as well as its payload, which is what lets the next lines meter it, and the preview outline it.]),))[```rust
let img = {
    let mut f = slot.frame.lock().unwrap();
    while f.is_none() && !stop.load(Ordering::Relaxed) {
        f = slot
            .ready
            .wait_timeout(f, Duration::from_millis(100))
            .unwrap()
            .0;
    }
    match f.take() {
        Some(img) => img,
        None => return,
    }
};
let t = Instant::now();
let found = optic::detect(img.width, img.height, &img.pixels);
let scan_time = t.elapsed();
let meters = found.iter().map(|d| meter(&img, d)).collect();
let mean = frame_mean(&img);
```]

A `Capture` trait stands between the pipeline and the camera, so tests drive the same pipeline with a simulated camera: a QR movie resampled to 3.5 pixels per module with an area average (which blurs as a lens and sensor do), placed in a 1280×720 frame, with noise. The test receives a whole file through it, and another checks that a caller can stop the pipeline at will.

== Cameras on Linux

Almost every USB camera follows the USB Video Class @usb2012universal, which Linux drives through Video4Linux2. `v4l2::V4l2Camera` opens such a device @linux2026video and streams MJPEG, YUYV or greyscale, which `convert` reduces to luminance: QR detection needs nothing else. YUYV costs a copy of every other byte; MJPEG, the only full-rate format on most USB 2.0 webcams, a JPEG decode.

Cameras expose controls (exposure, gain, white balance, gamma, mains frequency) @linux2026user @linux2026camera, and `optic-cam --list-controls` lists them under the names `--control NAME=VALUE` takes. Controls outlive the program that sets them, so the camera notes each original value and puts it back when it is dropped. One camera of @field taught a second rule: its USB bridge sometimes reset our settings when streaming started. Requested controls are therefore applied again once frames flow:

#srcfile("crates/optic-camera/src/v4l2.rs", lines: ((246, 257),), notes: ((248, [The 2nd frame, because the first `next` is what starts streaming; the 15th, because the reset was not always immediate.]),))[```rust
fn next_frame(&mut self) -> io::Result<Option<GrayImage>> {
    self.frames += 1;
    if matches!(self.frames, 2 | 15) {
        // Streaming has started (the first `next` turns it on): apply
        // the requested controls again, in the order they were asked for.
        for &(id, raw, is_bool) in &self.requested {
            let _ = self.device.set_control(v4l::control::Control {
                id,
                value: control_value(raw, is_bool),
            });
        }
    }
```]

== The meter

Each code found is metered: how its dark and light modules came out. The pixels inside the code's quadrilateral are split into two classes with Otsu's threshold @otsu1979threshold, the level that best separates the histogram in two, and the class means are the dark and light levels:

#srcfile("crates/optic-camera/src/meter.rs", lines: ((72, 93),), notes: ((90, [Clipped: at 250 or above. A screen exposed for a dim room blows out, and bright light modules then bleed into dark ones.]), (91, [Crushed: at 5 or below, the opposite failure.]),))[```rust
let t = otsu(&hist, n);
let class = |r: std::ops::Range<usize>| {
    let (s, k) = r.fold((0u64, 0u64), |(s, k), v| {
        (s + v as u64 * u64::from(hist[v]), k + u64::from(hist[v]))
    });
    if k == 0 {
        None
    } else {
        Some(s as f32 / k as f32)
    }
};
let dark = class(0..t + 1).unwrap_or(0.0);
let light = class(t + 1..256).unwrap_or(dark);
let count =
    |r: std::ops::RangeInclusive<usize>| r.map(|v| hist[v]).sum::<u32>() as f32 / n as f32;
Meter {
    dark,
    light,
    clipped: count(usize::from(CLIP)..=255),
    crushed: count(0..=usize::from(CRUSH)),
    pixels: n,
}
```]

Light minus dark is the contrast the scanner separates modules with. Together with the clipped and crushed fractions it tells overexposure, underexposure and blur apart, which is what the question "is it the light?" needed in @field.

== What optic-cam shows

The preview shows the camera image with each code outlined, green when it decoded and red when it was found but didn't, and labelled with its meter. Beside it is a block map: one cell per source block (Decimen) or source symbol (luminifer), in file order, green when it arrived directly, blue when it was recovered from repair frames, grey while missing. The decoders gained the bookkeeping for this: a Decimen block is "received" when a sweep frame carried it alone (@crate-decimen), and luminifer reports its source symbols:

#srcfile("crates/luminifer/src/codec/decoder.rs", lines: ((79, 94),))[```rust
pub fn symbol_states(&self) -> Vec<BlockState> {
    let mut out = Vec::with_capacity(self.geometry.total_symbols() as usize);
    for (b, block) in self.blocks.iter().enumerate() {
        let done = matches!(block, Block::Done);
        for esi in 0..self.geometry.block_symbols(b as u8) {
            out.push(if self.seen[b].contains(&esi) {
                BlockState::Received
            } else if done {
                BlockState::Recovered
            } else {
                BlockState::Missing
            });
        }
    }
    out
}
```]

#figure(image("../figures/block-maps.png", width: 100%), caption: [Block maps of a simulated transfer of this report with 30% of frames lost, Decimen above and luminifer below, after 100 and 226 frames and at completion. Both receive the same 208 blocks directly. Decimen's peeling recovers the other 94 at the very end, after 380 frames. luminifer's solve recovers them in one step at 302, the minimum.]) <fig-block-maps>

Under the preview, a strip carries the numbers in a monospace font, every field a fixed width so nothing moves as values change. It shows symbols received next to blocks known (received plus recovered), the current rate, the counts of the block map, the camera and scan rates, the frame's level and the codes read. Symbols and blocks known differ for a reason: with RaptorQ, repair symbols count as they arrive, but reveal no block until the final solve.

#figure(image("../figures/stats-strip.png", width: 100%), caption: [The stats strip, mid-transfer: 571 of 616 symbols received, but only 357 blocks known. The other 214 arrive as one jump when the solve runs.]) <fig-strip>

When the transfer ends, the preview dims and a card shows what happened, and stays until a key is pressed: the file, its SHA-256, where it was saved, the block map's counts, the time from the first code, the rate in bytes sent and in file bytes, and the camera's numbers. Text is drawn with the system's own fonts, found with `fontdb` and rasterised with `fontdue`, preferring IBM Plex Mono and Space Grotesk; `font8x8` stands in when neither is installed.

#figure(image("../figures/stats-card.png", width: 100%), caption: [The card at the end of a transfer (the numbers of a real run, drawn over a sample preview).]) <fig-card>

== The log and the snitch

`--log` writes one row per scanned frame: time, frame level, codes found and decoded, the meter of the first code, symbols and blocks known, and the current rate. `--save-frames` is the frame snitch. It saves a frame when a code was found but didn't decode, when codes have stopped being found for a second, and once a second as a baseline, each as a raw image to re-scan and a marked copy, listed in an index:

#srcfile("crates/optic-camera/src/snitch.rs", lines: ((133, 150),), notes: ((133, [At most four "undecoded" frames a second: failures come in runs, and the first of a run says as much as the rest.]),))[```rust
let reason = if u.detections.iter().any(|d| d.payload.is_none())
    && since(self.last_undecoded) >= self.config.undecoded_gap
{
    self.last_undecoded = Some(now);
    Some(Reason::Undecoded)
} else if self.last_found.is_some()
    && u.detections.is_empty()
    && since(self.last_found) >= self.config.drought
    && since(self.last_drought) >= self.config.drought
{
    self.last_drought = Some(now);
    Some(Reason::Drought)
} else if since(self.last_periodic) >= self.config.every {
    self.last_periodic = Some(now);
    Some(Reason::Periodic)
} else {
    None
};
```]

PNG encoding is slow, so the snitch writes on its own thread, drops frames rather than stall the scanner when it falls behind, and stops at a cap (300 frames by default).

#output(title: "cargo test -p optic-camera (excerpt)")[```
test meter::tests::separates_dark_and_light ... ok
test snitch::tests::saves_baseline_undecoded_and_drought_frames ... ok
test receives_a_luminifer_movie_through_a_simulated_camera ... ok
test breaking_stops_the_pipeline ... ok
```]

#takeaways(
  [The `optic-camera` crate runs a capture thread keeping only the newest frame, parallel scanners, and one receiver; a `Capture` trait lets tests use a simulated camera.],
  [Every code is metered (dark and light levels by Otsu split, clipped and crushed fractions), and the log and the frame snitch record what the camera saw, which is how the field results were found.],
  [The preview shows codes, a block map, a fixed-layout stats strip and, at the end, a card; `test-cam` sets a camera up and hands its settings to `optic-cam`.],
)

= test-cam <test-cam>

The `test-cam` crate contains a live camera viewer, with every control the camera reports as a widget. The viewer is for setting a camera up before `optic-cam` uses it: aiming and focusing, exposure, and the mains frequency, then copying the flags that reproduce the settings.

#spec(
  ("Source", [#repo("crates/test-cam/"), 3 files, 989 lines]),
  ("Depends on", [`eframe` and `egui` @ernerfeldt2026egui, `v4l`, `image`]),
  ("Tests", [3]),
)

The controls are not hard-coded. The driver describes each one, with a type, a range and flags, and `test-cam` builds the widget from that: a slider for a number, a checkbox for a switch, a menu for a menu, a button for a button. A control the driver marks inactive, such as exposure time while automatic exposure is on, is shown greyed:

#srcfile("crates/test-cam/src/controls.rs", lines: ((69, 89),))[```rust
let kind = match c.typ {
    Type::Integer | Type::Integer64 => Kind::Int {
        min: c.minimum,
        max: c.maximum,
        step: (c.step as i64).max(1),
    },
    Type::Boolean => Kind::Bool,
    Type::Menu | Type::IntegerMenu => Kind::Menu(
        c.items
            .as_ref()
            .map(|items| {
                items
                    .iter()
                    .map(|(i, m)| (i64::from(*i), m.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
    ),
    Type::Button => Kind::Button,
    _ => return None,
};
```]

The window also measures each frame: its mean level, the fractions clipped and crushed, a histogram, and a focus score, the mean absolute Laplacian of the centre half of the image:

#srcfile("crates/test-cam/src/camera.rs", lines: ((332, 345),))[```rust
let (mut lap, mut m) = (0u64, 0u64);
for y in (h / 4..3 * h / 4).step_by(2) {
    for x in (w / 4..3 * w / 4).step_by(2) {
        if x == 0 || y == 0 || x + 1 >= w || y + 1 >= h {
            continue;
        }
        let c = 4 * luma(x, y) as i64;
        let around = luma(x - 1, y) as i64
            + luma(x + 1, y) as i64
            + luma(x, y - 1) as i64
            + luma(x, y + 1) as i64;
        lap += (c - around).unsigned_abs();
        m += 1;
    }
```]

The score has no meaning in itself, but for one scene it rises as the image sharpens, so `test-cam` shows it against the best seen: turn the focus ring until the bar is full. A display-only mirror helps with aiming. "For optic-cam" prints the flags for the device, mode and every control changed from its default, with a Copy button. Controls are applied live and persist in the camera until it is unplugged; "Restore" puts back what it had when the viewer opened it.
