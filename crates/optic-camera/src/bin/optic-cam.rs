//! `optic-cam`: receive a file through the camera, with a live preview.

use std::io::IsTerminal;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use optic::Scanner;
use optic::args::Args;
use optic_camera::v4l2::{CameraConfig, PixelFormat, V4l2Camera};
use optic_camera::{Options, Outcome, Update, overlay, run};
use optic_window::{ViewEnd, ViewFrame, view};

const USAGE: &str = "\
usage: optic-cam [options]          receive a decimen or lucifer stream through the camera
    --device PATH                   V4L2 device (default /dev/video0)
    --width N --height N            requested resolution (default 1280x720)
    --format mjpeg|yuyv             pixel format (default mjpeg; yuyv is raw but often slower)
    --fps N                         requested camera frame rate
    --workers N                     scan threads (default: cores - 1, at most 6)
    --out DIR                       where to write the received file (default .)
    --seconds N                     give up after N seconds
    --snapshot FILE.png             save the last camera frame on exit (for aiming problems)
    --no-preview                    no window; status on stderr only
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
}

impl Status {
    fn absorb(&mut self, u: &Update) {
        if self.first_code.is_none() && !u.events.is_empty() {
            self.first_code = Some(u.stats.elapsed);
        }
        if u.blocks.is_some() {
            self.blocks.clone_from(&u.blocks);
        }
        for e in &u.events {
            if let Some(p) = e.progress() {
                self.progress = Some(p);
                self.codec = match e {
                    optic::AnyEvent::Decimen(_) => "decimen",
                    optic::AnyEvent::Lucifer(_) => "lucifer",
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
    }

    fn line(&self, u: &Update) -> String {
        let s = &u.stats;
        let prog = self
            .progress
            .map_or("waiting for codes".to_string(), |(have, need)| {
                format!("{}/{need} frames ({})", have.min(need), self.codec)
            });
        let map = u.blocks.as_ref().map_or(String::new(), |m| {
            let (got, rec, miss) = m.counts();
            let repair = m.repair.map_or(String::new(), |r| format!(", {r} repair"));
            format!(" · blocks: {got} received, {rec} recovered, {miss} missing{repair}")
        });
        format!(
            "camera {:.1} fps · scan {:.1} fps ({} ms) · {} codes · {prog}{map}",
            s.capture_fps(),
            s.scan_fps(),
            s.scan_time.as_millis(),
            s.codes
        )
    }
}

fn cli(args: &[String]) -> Result<(), String> {
    let o = Args::parse(
        args,
        &[
            "device", "width", "height", "format", "fps", "workers", "out", "seconds", "snapshot",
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

    let camera =
        V4l2Camera::open(&config).map_err(|e| format!("{}: {e}", config.device.display()))?;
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
            eprint!("\r{}   ", status.line(u));
            *last.lock().unwrap() = Some(u.image.clone());
            ControlFlow::Continue(())
        });
        eprintln!();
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
                let outcome = run(Box::new(camera), &mut Scanner::new(), options, |u| {
                    status.absorb(u);
                    let title = status.line(u);
                    let (width, height, pixels) = overlay::compose(
                        &u.image,
                        &u.detections,
                        status.progress,
                        u.blocks.as_ref(),
                    );
                    shown = Some((width, height, pixels.clone()));
                    let _ = tx.try_send(ViewFrame {
                        width,
                        height,
                        pixels,
                        title: Some(format!("optic-cam — {title}")),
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
                // The last preview, dimmed, with the stats over it. The window
                // holds it until a key is pressed.
                if let Some((width, height, pixels)) = shown {
                    let mut lines = report.lines.clone();
                    lines.push((String::new(), overlay::TEXT));
                    lines.push(("press any key to close".into(), overlay::HEADING));
                    let pixels = overlay::card(width, height, pixels, &lines);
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
            lines.push(("TRANSFER COMPLETE".to_string(), overlay::GOOD));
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
        None => lines.push(("STOPPED: no complete file".to_string(), overlay::BAD)),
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
    }
    let secs = stats.elapsed.as_secs_f64();
    match (&file, status.first_code) {
        (Some(f), Some(first)) => {
            let active = (secs - first.as_secs_f64()).max(1e-3);
            lines.push(t(format!(
                "time: {secs:.1} s, {active:.1} s from the first code"
            )));
            lines.push(t(format!(
                "speed: {:.1} KB/s from the first code",
                f.bytes.len() as f64 / 1024.0 / active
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
