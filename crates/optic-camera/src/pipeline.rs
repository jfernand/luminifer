//! Capture → scan → receive, on separate threads.
//!
//! The capture thread puts each frame in a one-frame slot, replacing any
//! frame no scanner has taken yet: scanning is slower than capture, and a
//! fountain code wants fresh frames, not a backlog. Several scan workers take
//! frames from the slot and run QR detection in parallel. The calling thread
//! feeds the payloads to one [`Scanner`], in whatever order they finish, which
//! a fountain code doesn't mind.

use std::io;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use optic::{AnyEvent, BlockMap, Detection, GrayImage, Scanner};

use crate::meter::{Meter, frame_mean, meter};

/// A source of camera frames.
pub trait Capture: Send {
    /// The next frame. `Ok(None)` is a frame that couldn't be converted (a
    /// truncated JPEG, say), which is skipped; an error ends the capture.
    fn next_frame(&mut self) -> io::Result<Option<GrayImage>>;
}

/// Counters, as of one [`Update`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Frames delivered by the camera.
    pub captured: u64,
    /// Frames scanned for codes.
    pub scanned: u64,
    /// Frames replaced in the slot before any worker took them.
    pub skipped: u64,
    /// QR codes decoded.
    pub codes: u64,
    /// Time the last scan took.
    pub scan_time: Duration,
    /// Since the pipeline started.
    pub elapsed: Duration,
}

impl Stats {
    /// Camera frames per second so far.
    pub fn capture_fps(&self) -> f64 {
        self.captured as f64 / self.elapsed.as_secs_f64().max(1e-3)
    }
    /// Scanned frames per second so far.
    pub fn scan_fps(&self) -> f64 {
        self.scanned as f64 / self.elapsed.as_secs_f64().max(1e-3)
    }
}

/// One scanned frame and what came of it.
pub struct Update {
    /// The frame.
    pub image: Arc<GrayImage>,
    /// The codes found in it.
    pub detections: Vec<Detection>,
    /// Photometry of each code, in the same order as `detections`.
    pub meters: Vec<Meter>,
    /// Mean level of the whole frame, 0–255.
    pub frame_mean: f32,
    /// Receiver events, one per decoded code.
    pub events: Vec<AnyEvent>,
    /// Which blocks of the file are in, for the stream that last accepted a
    /// frame (its final map once it completes).
    pub blocks: Option<BlockMap>,
    /// Counters.
    pub stats: Stats,
}

/// Pipeline options.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Scan threads.
    pub workers: usize,
    /// Give up after this long.
    pub timeout: Option<Duration>,
}

impl Default for Options {
    fn default() -> Self {
        let cores = thread::available_parallelism().map_or(2, |n| n.get());
        Self {
            workers: cores.saturating_sub(1).clamp(1, 6),
            timeout: None,
        }
    }
}

/// How a run ended.
pub enum Outcome {
    /// A verified file arrived.
    Received(decimen::File, Stats),
    /// `on_update` broke, or the timeout passed.
    Stopped(Stats),
}

/// What a scan worker hands back.
struct Scanned {
    img: Arc<GrayImage>,
    found: Vec<Detection>,
    meters: Vec<Meter>,
    mean: f32,
    scan_time: Duration,
}

struct Slot {
    frame: Mutex<Option<Arc<GrayImage>>>,
    ready: Condvar,
}

/// Run until a file arrives, `on_update` breaks, or the timeout passes.
/// `on_update` sees every scanned frame, for a preview or a status line.
pub fn run(
    mut capture: Box<dyn Capture>,
    scanner: &mut Scanner,
    options: Options,
    mut on_update: impl FnMut(&Update) -> ControlFlow<()>,
) -> io::Result<Outcome> {
    let start = Instant::now();
    let stop = Arc::new(AtomicBool::new(false));
    let slot = Arc::new(Slot {
        frame: Mutex::new(None),
        ready: Condvar::new(),
    });
    let (captured, skipped) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let (results_tx, results) = mpsc::channel::<Scanned>();

    let capture_thread = {
        let (stop, slot, captured, skipped) = (
            stop.clone(),
            slot.clone(),
            captured.clone(),
            skipped.clone(),
        );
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
    };
    let workers: Vec<_> = (0..options.workers.max(1))
        .map(|_| {
            let (stop, slot, tx) = (stop.clone(), slot.clone(), results_tx.clone());
            thread::spawn(move || {
                loop {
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
                    if tx
                        .send(Scanned {
                            found,
                            meters,
                            mean,
                            scan_time,
                            img,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            })
        })
        .collect();
    drop(results_tx);

    let mut stats = Stats::default();
    let outcome = loop {
        if options.timeout.is_some_and(|t| start.elapsed() >= t) {
            break Outcome::Stopped(stats);
        }
        let Scanned {
            img: image,
            found: detections,
            meters,
            mean: frame_mean,
            scan_time,
        } = match results.recv_timeout(Duration::from_millis(200)) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) if !capture_thread.is_finished() => continue,
            Err(_) => break Outcome::Stopped(stats),
        };
        let events: Vec<AnyEvent> = detections
            .iter()
            .filter_map(|d| d.payload.as_deref())
            .map(|p| scanner.receive(p))
            .collect();
        stats = Stats {
            captured: captured.load(Ordering::Relaxed),
            scanned: stats.scanned + 1,
            skipped: skipped.load(Ordering::Relaxed),
            codes: stats.codes + events.len() as u64,
            scan_time,
            elapsed: start.elapsed(),
        };
        let file = events.iter().find_map(|e| e.file().cloned());
        let blocks = scanner.block_map();
        let update = Update {
            image,
            detections,
            meters,
            frame_mean,
            events,
            blocks,
            stats,
        };
        let flow = on_update(&update);
        if let Some(file) = file {
            break Outcome::Received(file, stats);
        }
        if flow.is_break() {
            break Outcome::Stopped(stats);
        }
    };

    stop.store(true, Ordering::Relaxed);
    slot.ready.notify_all();
    for w in workers {
        let _ = w.join();
    }
    match capture_thread.join() {
        Ok(Err(e)) if !matches!(outcome, Outcome::Received(..)) && stats.captured == 0 => Err(e),
        _ => Ok(outcome),
    }
}
