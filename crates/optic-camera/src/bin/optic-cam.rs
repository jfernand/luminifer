//! `optic-cam`: receive a file through the camera, with a live preview.

use std::io::{IsTerminal, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use optic::Scanner;
use optic::args::Args;
use optic_camera::snitch::{Snitch, SnitchConfig};
use optic_camera::text::Typeface;
use optic_camera::v4l2::{CameraConfig, PixelFormat, V4l2Camera};
use optic_camera::{Options, Outcome, Update, overlay, run};
use optic_window::{ViewEnd, ViewFrame, view};

const USAGE: &str = "\
usage: optic-cam [options]          receive a decimen or luminifer stream through the camera
    --device PATH                   V4L2 device (default /dev/video0)
    --width N --height N            requested resolution (default 1280x720)
    --format mjpeg|yuyv             pixel format (default mjpeg; yuyv is raw but often slower)
    --fps N                         requested camera frame rate
    --workers N                     scan threads (default: cores - 1, at most 6)
    --out DIR                       where to write the received file (default .)
    --seconds N                     give up after N seconds
    --snapshot FILE.png             save the last camera frame on exit (for aiming problems)
    --no-preview                    no window; status on stderr only
    --control NAME=VALUE            set a camera control for this run (repeatable; restored
                                    on exit), e.g. --control gamma=4
    --list-controls                 list the camera's controls and exit
    --log FILE.csv                  one row per scanned frame: levels, codes, progress, rate
    --save-frames DIR               the frame snitch: save frames where a code didn't decode,
                                    where codes stopped being found, and a baseline (raw and
                                    marked PNGs, listed in DIR/index.csv)
    --save-every SECS               baseline interval for --save-frames (default 1)
    --save-max N                    stop saving after N frames (default 300)
Codes outlined green decoded, red were found but didn't. The panel on the right maps the
file's blocks: green arrived directly, blue recovered from repair frames, grey missing.
Esc or Q closes the preview while receiving. When the transfer ends, the window shows its
stats and stays open until a key is pressed (with --no-preview: until Enter, on a terminal).";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// What the status line and the window title show.
#[derive(Default)]
struct Status {
    progress: Option<(u64, u64)>,
    codec: &'static str,
    last_message: Option<String>,
    /// The latest block map.
    blocks: Option<optic::BlockMap>,
    /// When the first code was read, from the start.
    first_code: Option<Duration>,
    /// Container bytes per useful frame.
    bytes_per_frame: f64,
    /// `(elapsed, useful frames)` samples for the current rate.
    samples: std::collections::VecDeque<(Duration, u64)>,
    /// Current rate, file bytes per second over [`RATE_WINDOW`].
    rate: f64,
    /// Highest current rate seen.
    peak: f64,
}

/// The window over which the current rate is measured.
const RATE_WINDOW: Duration = Duration::from_secs(3);

impl Status {
    fn absorb(&mut self, u: &Update) {
        if self.first_code.is_none() && !u.events.is_empty() {
            self.first_code = Some(u.stats.elapsed);
        }
        if u.blocks.is_some() {
            self.blocks.clone_from(&u.blocks);
        }
        for e in &u.events {
            if let (Some((_, need)), Some(bytes)) = (e.progress(), e.stream_bytes()) {
                if need > 0 {
                    self.bytes_per_frame = bytes as f64 / need as f64;
                }
            }
            if let Some(p) = e.progress() {
                if self.progress.is_some_and(|(_, n)| n != p.1) {
                    self.samples.clear(); // a new stream
                }
                self.progress = Some(p);
                self.codec = match e {
                    optic::AnyEvent::Decimen(_) => "decimen",
                    optic::AnyEvent::Luminifer(_) => "luminifer",
                };
            }
            if let Some(m) = e
                .message()
                .filter(|m| self.last_message.as_ref() != Some(m))
            {
                eprintln!("\n{m}");
                self.last_message = Some(m);
            }
        }
        if let Some((have, _)) = self.progress {
            self.samples.push_back((u.stats.elapsed, have));
        }
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| u.stats.elapsed.saturating_sub(*t) > RATE_WINDOW)
        {
            self.samples.pop_front();
        }
        self.rate = self.measure(u.stats.elapsed);
        self.peak = self.peak.max(self.rate);
    }

    /// File bytes per second over the samples in the window.
    fn measure(&self, now: Duration) -> f64 {
        let (Some((t0, f0)), Some((have, _))) = (self.samples.front(), self.progress) else {
            return 0.0;
        };
        let dt = now.saturating_sub(*t0).as_secs_f64();
        if dt < 0.5 {
            return 0.0;
        }
        (have.saturating_sub(*f0)) as f64 * self.bytes_per_frame / dt
    }

    /// The status, as lines with every number in a fixed-width field: drawn
    /// in a monospace font under the preview, so nothing moves as values change.
    fn lines(&self, u: &Update) -> [String; 3] {
        let s = &u.stats;
        let (have, need) = self.progress.unwrap_or((0, 0));
        let codec = if self.codec.is_empty() {
            "waiting"
        } else {
            self.codec
        };
        let (got, rec, miss, rep) = u.blocks.as_ref().map_or((0, 0, 0, 0), |m| {
            let (g, r, x) = m.counts();
            (g, r, x, m.repair.unwrap_or(0))
        });
        let known = got + rec;
        let total = got + rec + miss;
        [
            format!(
                "{codec:<7}  symbols {:>6}/{:<6}  blocks known {:>6}/{:<6}  {:>6.1} KB/s now",
                have.min(need),
                need,
                known,
                total,
                self.rate / 1024.0
            ),
            format!(
                "blocks   {got:>6} received  {rec:>6} recovered  {miss:>6} missing  {rep:>6} repair"
            ),
            format!(
                "camera {:>5.1} fps  scan {:>5.1} fps {:>4} ms  level {:>3.0}  codes {:>7}",
                s.capture_fps(),
                s.scan_fps(),
                s.scan_time.as_millis(),
                u.frame_mean,
                s.codes
            ),
        ]
    }
}

fn cli(args: &[String]) -> Result<(), String> {
    let o = Args::parse(
        args,
        &[
            "device",
            "width",
            "height",
            "format",
            "fps",
            "workers",
            "out",
            "seconds",
            "snapshot",
            "control",
            "log",
            "save-frames",
            "save-every",
            "save-max",
        ],
    )?;
    if !o.rest.is_empty() {
        return Err(USAGE.to_string());
    }
    let config = CameraConfig {
        device: PathBuf::from(o.value("device").unwrap_or("/dev/video0")),
        width: o.parsed("width", 1280)?,
        height: o.parsed("height", 720)?,
        format: o.parsed("format", PixelFormat::Mjpeg)?,
        fps: o
            .value("fps")
            .map(str::parse)
            .transpose()
            .map_err(|_| "--fps: not a number".to_string())?,
    };
    let mut options = Options::default();
    options.workers = o.parsed("workers", options.workers)?;
    options.timeout = o
        .value("seconds")
        .map(|v| v.parse().map(Duration::from_secs_f64))
        .transpose()
        .map_err(|_| "--seconds: not a number".to_string())?;
    let out = PathBuf::from(o.value("out").unwrap_or("."));
    let snapshot = o.value("snapshot").map(PathBuf::from);

    let mut camera =
        V4l2Camera::open(&config).map_err(|e| format!("{}: {e}", config.device.display()))?;
    if o.has("list-controls") {
        for c in camera.controls().map_err(|e| format!("controls: {e}"))? {
            let menu = c
                .menu
                .iter()
                .map(|(i, m)| format!("{i}={m}"))
                .collect::<Vec<_>>()
                .join(", ");
            let value = c.value.map_or("?".to_string(), |v| v.to_string());
            println!(
                "{:<30} {:>6}   range {}..={}, default {}  {menu}",
                c.key, value, c.min, c.max, c.default
            );
        }
        return Ok(());
    }
    for spec in o.values("control") {
        let (key, value) = spec
            .rsplit_once('=')
            .ok_or(format!("--control {spec}: expected NAME=VALUE"))?;
        let value: i64 = value
            .trim()
            .parse()
            .map_err(|_| format!("--control {spec}: not a number"))?;
        camera
            .set_control(key.trim(), value)
            .map_err(|e| format!("--control {spec}: {e}"))?;
        eprintln!("set {} = {value} (restored on exit)", key.trim());
    }
    let mut log = match o.value("log") {
        Some(path) => Some(Log::create(Path::new(path))?),
        None => None,
    };
    let snitch_dir = o.value("save-frames").map(PathBuf::from);
    let mut snitch = match &snitch_dir {
        Some(dir) => {
            let config = SnitchConfig {
                every: Duration::from_secs_f64(o.parsed("save-every", 1.0)?),
                max_frames: o.parsed("save-max", 300)?,
                ..SnitchConfig::default()
            };
            Some(Snitch::new(dir, config).map_err(|e| format!("{}: {e}", dir.display()))?)
        }
        None => None,
    };
    eprintln!(
        "{}: {} ({}), {} scan workers",
        config.device.display(),
        camera.name,
        camera.describe(),
        options.workers
    );

    let last = Arc::new(Mutex::new(None));
    let report = if o.has("no-preview") {
        let mut status = Status::default();
        let last = last.clone();
        let outcome = run(Box::new(camera), &mut Scanner::new(), options, |u| {
            status.absorb(u);
            if let Some(log) = &mut log {
                log.row(u, &status);
            }
            if let Some(s) = &mut snitch {
                s.consider(u);
            }
            eprint!("\r{}   ", status.lines(u).join(" | "));
            *last.lock().unwrap() = Some(u.image.clone());
            ControlFlow::Continue(())
        });
        eprintln!();
        finish_snitch(snitch.take(), snitch_dir.as_deref());
        finish(outcome.map_err(|e| format!("camera: {e}"))?, &status, &out)
    } else {
        // The window must own the main thread; the pipeline runs beside it.
        let (tx, rx) = mpsc::sync_channel::<ViewFrame>(2);
        let closed = Arc::new(AtomicBool::new(false));
        let pipeline = {
            let (closed, last) = (closed.clone(), last.clone());
            std::thread::spawn(move || -> Result<Report, String> {
                let mut status = Status::default();
                let mut shown = None;
                let fonts = Typeface::system();
                let outcome = run(Box::new(camera), &mut Scanner::new(), options, |u| {
                    status.absorb(u);
                    if let Some(log) = &mut log {
                        log.row(u, &status);
                    }
                    if let Some(s) = &mut snitch {
                        s.consider(u);
                    }
                    let stats = status.lines(u);
                    let title = match status.progress {
                        Some((have, need)) if need > 0 => {
                            format!(
                                "optic-cam — {}% of {need} symbols",
                                100 * have.min(need) / need
                            )
                        }
                        _ => "optic-cam — waiting for codes".to_string(),
                    };
                    let (width, height, pixels) = overlay::compose(
                        &u.image,
                        &u.detections,
                        &u.meters,
                        status.progress,
                        u.blocks.as_ref(),
                        &fonts,
                    );
                    let (width, height, pixels) =
                        overlay::with_status(width, height, pixels, &stats, &fonts);
                    shown = Some((width, height, pixels.clone()));
                    let _ = tx.try_send(ViewFrame {
                        width,
                        height,
                        pixels,
                        title: Some(title),
                    });
                    *last.lock().unwrap() = Some(u.image.clone());
                    if closed.load(Ordering::Relaxed) {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                })
                .map_err(|e| format!("camera: {e}"))?;
                let report = finish(outcome, &status, &out);
                finish_snitch(snitch.take(), snitch_dir.as_deref());
                // The last preview, dimmed, with the stats over it. The window
                // holds it until a key is pressed.
                if let Some((width, height, pixels)) = shown {
                    let mut lines = report.lines.clone();
                    lines.push((String::new(), overlay::TEXT));
                    lines.push(("press any key to close".into(), overlay::HEADING));
                    let pixels = overlay::card(width, height, pixels, &lines, &fonts);
                    let title = if report.ok { "received" } else { "stopped" };
                    let _ = tx.send(ViewFrame {
                        width,
                        height,
                        pixels,
                        title: Some(format!("optic-cam — {title} — press any key to close")),
                    });
                }
                Ok(report)
            })
        };
        let end = view(rx, "optic-cam", true).map_err(|e| e.to_string())?;
        if end == ViewEnd::Closed {
            closed.store(true, Ordering::Relaxed);
        }
        pipeline
            .join()
            .map_err(|_| "the pipeline panicked".to_string())??
    };

    if let (Some(path), Some(img)) = (&snapshot, last.lock().unwrap().as_ref()) {
        let g = image::GrayImage::from_raw(img.width as u32, img.height as u32, img.pixels.clone())
            .expect("dimensions");
        g.save(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("saved the last camera frame to {}", path.display());
    }

    for (line, _) in &report.lines {
        eprintln!("{line}");
    }
    if let Some(text) = &report.snippet {
        println!("{text}");
    }
    // Without a window, wait for Enter, but only when someone is there to press it.
    if o.has("no-preview") && std::io::stdin().is_terminal() {
        eprint!("press Enter to exit");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    if report.ok {
        Ok(())
    } else {
        Err("no complete file was received".into())
    }
}

/// Wait for the snitch's writer and say what it saved.
fn finish_snitch(snitch: Option<Snitch>, dir: Option<&Path>) {
    let (Some(s), Some(dir)) = (snitch, dir) else {
        return;
    };
    match s.finish() {
        Ok((written, 0)) => eprintln!("saved {written} frames to {}", dir.display()),
        Ok((written, dropped)) => {
            eprintln!(
                "saved {written} frames to {} ({dropped} skipped: the writer fell behind)",
                dir.display()
            )
        }
        Err(e) => eprintln!("frame snitch: {e}"),
    }
}

/// `--log`: one CSV row per scanned frame, for studying exposure.
struct Log {
    out: std::io::BufWriter<std::fs::File>,
}

impl Log {
    fn create(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut out = std::io::BufWriter::new(file);
        writeln!(
            out,
            "t_s,frame_mean,codes_found,codes_decoded,dark,light,contrast,clipped_pct,crushed_pct,useful,needed,blocks_known,blocks,rate_kbs"
        )
        .map_err(|e| e.to_string())?;
        Ok(Self { out })
    }

    /// The meter of the first decoded code in the frame, or else the first code.
    fn row(&mut self, u: &Update, status: &Status) {
        let decoded = u.detections.iter().filter(|d| d.payload.is_some()).count();
        let pick = u
            .detections
            .iter()
            .position(|d| d.payload.is_some())
            .or((!u.meters.is_empty()).then_some(0));
        let meter = pick
            .and_then(|i| u.meters.get(i))
            .map_or(",,,,".to_string(), |m| {
                format!(
                    "{:.1},{:.1},{:.1},{:.2},{:.2}",
                    m.dark,
                    m.light,
                    m.contrast(),
                    m.clipped * 100.0,
                    m.crushed * 100.0
                )
            });
        let (have, need) = status.progress.unwrap_or((0, 0));
        let (known, blocks) = u.blocks.as_ref().map_or((0, 0), |m| {
            let (g, r, x) = m.counts();
            (g + r, g + r + x)
        });
        let _ = writeln!(
            self.out,
            "{:.3},{:.1},{},{decoded},{meter},{have},{need},{known},{blocks},{:.2}",
            u.stats.elapsed.as_secs_f64(),
            u.frame_mean,
            u.detections.len(),
            status.rate / 1024.0
        );
    }
}

/// How a run ended, as lines for the card and the terminal.
struct Report {
    ok: bool,
    lines: Vec<(String, u32)>,
    snippet: Option<String>,
}

/// Save a received file (never overwriting) and describe the run.
fn finish(outcome: Outcome, status: &Status, out: &Path) -> Report {
    let (stats, file) = match outcome {
        Outcome::Received(file, stats) => (stats, Some(file)),
        Outcome::Stopped(stats) => (stats, None),
    };
    let t = |s: String| (s, overlay::TEXT);
    let mut lines = Vec::new();
    let mut snippet = None;
    let mut ok = false;
    match &file {
        Some(file) => {
            let sha: String = file.sha256[..8]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            lines.push(("Transfer complete".to_string(), overlay::GOOD));
            lines.push(t(file.name.clone()));
            lines.push(t(format!(
                "{} bytes, {}",
                file.bytes.len(),
                file.media_type
            )));
            lines.push((format!("SHA-256 verified ({sha}...)"), overlay::GOOD));
            if let Some(text) = file.snippet_text() {
                lines.push(t("a text snippet (printed on stdout)".into()));
                snippet = Some(text.to_string());
                ok = true;
            } else {
                let path = free_path(out, &file.name);
                match std::fs::write(&path, &file.bytes) {
                    Ok(()) => {
                        lines.push(t(format!(
                            "saved to {}",
                            shorten(&path.display().to_string(), 44)
                        )));
                        ok = true;
                    }
                    Err(e) => lines.push((
                        format!("could not save to {}: {e}", path.display()),
                        overlay::BAD,
                    )),
                }
            }
        }
        None => lines.push(("Stopped: no complete file".to_string(), overlay::BAD)),
    }
    lines.push(t(String::new()));
    if let Some(map) = &status.blocks {
        let (got, rec, miss) = map.counts();
        lines.push(t(format!("{}: {} blocks", status.codec, map.states.len())));
        let repair = map
            .repair
            .map_or(String::new(), |r| format!(", {r} repair symbols"));
        lines.push(t(format!(
            "  {got} received, {rec} recovered, {miss} missing{repair}"
        )));
        lines.push(t(format!(
            "  {} of {} blocks known",
            got + rec,
            map.states.len()
        )));
    }
    let secs = stats.elapsed.as_secs_f64();
    match (&file, status.first_code) {
        (Some(f), Some(first)) => {
            let active = (secs - first.as_secs_f64()).max(1e-3);
            lines.push(t(format!(
                "time: {secs:.1} s, {active:.1} s from the first code"
            )));
            // The rate is in bytes sent (the packed, possibly gzipped
            // container), so the average must be too; the file rate is what
            // that comes to once unpacked.
            let sent = status.bytes_per_frame * status.progress.map_or(0, |(_, need)| need) as f64;
            lines.push(t(format!(
                "speed: {:.1} KB/s sent on average, peak {:.1} KB/s",
                sent / 1024.0 / active,
                status.peak / 1024.0
            )));
            lines.push(t(format!(
                "  {:.1} KB/s of file after unpacking ({} KB sent for {} KB)",
                f.bytes.len() as f64 / 1024.0 / active,
                (sent / 1024.0).round(),
                (f.bytes.len() as f64 / 1024.0).round()
            )));
        }
        _ => lines.push(t(format!("time: {secs:.1} s"))),
    }
    lines.push(t(format!(
        "camera: {} frames at {:.1} fps, {} scanned",
        stats.captured,
        stats.capture_fps(),
        stats.scanned
    )));
    let useful = status
        .progress
        .map_or(String::new(), |(have, _)| format!(", {have} useful"));
    lines.push(t(format!("codes read: {}{useful}", stats.codes)));
    Report { ok, lines, snippet }
}

/// Keep the end of a long string, which for a path is the informative part.
fn shorten(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        s.to_string()
    } else {
        format!("...{}", s.chars().skip(n - (max - 3)).collect::<String>())
    }
}

/// `dir/name`, or `dir/name (1)` etc. if that exists: never overwrite.
fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = name
        .rsplit_once('.')
        .map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    (1..)
        .map(|i| dir.join(format!("{stem} ({i}){ext}")))
        .find(|p| !p.exists())
        .expect("unbounded")
}
