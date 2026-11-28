//! `optic-cam`: receive a file through the camera, with a live preview.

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
Codes outlined green decoded, red were found but didn't. Esc or Q closes the preview.";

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
}

impl Status {
    fn absorb(&mut self, u: &Update) {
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
        format!(
            "camera {:.1} fps · scan {:.1} fps ({} ms) · {} codes · {prog}",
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
    let outcome = if o.has("no-preview") {
        let mut status = Status::default();
        let last = last.clone();
        let outcome = run(Box::new(camera), &mut Scanner::new(), options, |u| {
            status.absorb(u);
            eprint!("\r{}   ", status.line(u));
            *last.lock().unwrap() = Some(u.image.clone());
            ControlFlow::Continue(())
        });
        eprintln!();
        outcome
    } else {
        // The window must own the main thread; the pipeline runs beside it.
        let (tx, rx) = mpsc::sync_channel::<ViewFrame>(2);
        let closed = Arc::new(AtomicBool::new(false));
        let pipeline = {
            let (closed, last) = (closed.clone(), last.clone());
            std::thread::spawn(move || {
                let mut status = Status::default();
                run(Box::new(camera), &mut Scanner::new(), options, |u| {
                    status.absorb(u);
                    let title = status.line(u);
                    let pixels = overlay::draw(&u.image, &u.detections, status.progress);
                    let _ = tx.try_send(ViewFrame {
                        width: u.image.width,
                        height: u.image.height,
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
            })
        };
        let end = view(rx, "optic-cam").map_err(|e| e.to_string())?;
        if end == ViewEnd::Closed {
            closed.store(true, Ordering::Relaxed);
        }
        pipeline
            .join()
            .map_err(|_| "the pipeline panicked".to_string())?
    }
    .map_err(|e| format!("camera: {e}"))?;

    if let (Some(path), Some(img)) = (&snapshot, last.lock().unwrap().as_ref()) {
        let g = image::GrayImage::from_raw(img.width as u32, img.height as u32, img.pixels.clone())
            .expect("dimensions");
        g.save(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("saved the last camera frame to {}", path.display());
    }

    match outcome {
        Outcome::Received(file, stats) => {
            eprintln!(
                "received in {:.1} s ({} camera frames, {} scanned, {} codes)",
                stats.elapsed.as_secs_f64(),
                stats.captured,
                stats.scanned,
                stats.codes
            );
            if let Some(text) = file.snippet_text() {
                println!("{text}");
                return Ok(());
            }
            let path = free_path(&out, &file.name);
            std::fs::write(&path, &file.bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            eprintln!(
                "wrote {} ({} bytes, {}, SHA-256 verified)",
                path.display(),
                file.bytes.len(),
                file.media_type
            );
            Ok(())
        }
        Outcome::Stopped(stats) => Err(format!(
            "stopped after {:.1} s without a complete file ({} camera frames, {} scanned, {} codes)",
            stats.elapsed.as_secs_f64(),
            stats.captured,
            stats.scanned,
            stats.codes
        )),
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
