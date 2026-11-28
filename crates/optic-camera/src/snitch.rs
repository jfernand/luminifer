//! The frame snitch: saves camera frames worth looking at, to diagnose why
//! codes weren't read.
//!
//! It saves a frame when a code was found but didn't decode, when codes stop
//! being found, and once every few seconds as a baseline. Each frame is
//! written twice, `NAME.png` (the raw camera luminance, for re-scanning) and
//! `NAME-marked.png` (codes outlined, with their meters), and listed in
//! `index.csv`. PNG encoding is slow, so it happens on a writer thread; when
//! that falls behind, frames are dropped rather than stalling the scanner.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::Duration;

use optic::{Detection, GrayImage};

use crate::meter::Meter;
use crate::pipeline::Update;

/// When to save.
#[derive(Clone, Copy, Debug)]
pub struct SnitchConfig {
    /// A baseline frame this often.
    pub every: Duration,
    /// At most one "undecoded" frame this often.
    pub undecoded_gap: Duration,
    /// Codes missing this long count as a drought; one frame is saved per
    /// this much drought.
    pub drought: Duration,
    /// Stop after this many frames.
    pub max_frames: usize,
}

impl Default for SnitchConfig {
    fn default() -> Self {
        Self {
            every: Duration::from_secs(1),
            undecoded_gap: Duration::from_millis(250),
            drought: Duration::from_secs(1),
            max_frames: 300,
        }
    }
}

/// Why a frame was saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The baseline.
    Periodic,
    /// A code was found but didn't decode.
    Undecoded,
    /// Codes had been found, but none for a while.
    Drought,
}

impl Reason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Periodic => "periodic",
            Self::Undecoded => "undecoded",
            Self::Drought => "drought",
        }
    }
}

struct Job {
    name: String,
    reason: Reason,
    t: Duration,
    image: Arc<GrayImage>,
    detections: Vec<Detection>,
    meters: Vec<Meter>,
    frame_mean: f32,
}

/// Decides which frames to save and hands them to a writer thread.
pub struct Snitch {
    config: SnitchConfig,
    queue: Option<SyncSender<Job>>,
    writer: Option<JoinHandle<std::io::Result<usize>>>,
    queued: usize,
    dropped: usize,
    last_periodic: Option<Duration>,
    last_undecoded: Option<Duration>,
    last_drought: Option<Duration>,
    last_found: Option<Duration>,
}

impl Snitch {
    /// Save into `dir` (created if needed).
    pub fn new(dir: &Path, config: SnitchConfig) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let mut index = std::io::BufWriter::new(std::fs::File::create(dir.join("index.csv"))?);
        writeln!(
            index,
            "file,reason,t_s,frame_mean,codes_found,codes_decoded,code,decoded,dark,light,contrast,clipped_pct,crushed_pct"
        )?;
        let (tx, rx) = mpsc::sync_channel::<Job>(8);
        let dir: PathBuf = dir.to_path_buf();
        let writer = std::thread::spawn(move || -> std::io::Result<usize> {
            let fonts = crate::text::Typeface::system();
            let mut written = 0;
            for job in rx {
                write_job(&dir, &mut index, &job, &fonts)?;
                written += 1;
            }
            index.flush()?;
            Ok(written)
        });
        Ok(Self {
            config,
            queue: Some(tx),
            writer: Some(writer),
            queued: 0,
            dropped: 0,
            last_periodic: None,
            last_undecoded: None,
            last_drought: None,
            last_found: None,
        })
    }

    /// Look at one scanned frame and save it if it's interesting.
    pub fn consider(&mut self, u: &Update) {
        let now = u.stats.elapsed;
        let since = |t: Option<Duration>| t.map_or(Duration::MAX, |t| now.saturating_sub(t));
        if !u.detections.is_empty() {
            self.last_found = Some(now);
        }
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
        let Some(reason) = reason else { return };
        if self.queued >= self.config.max_frames {
            return;
        }
        let Some(queue) = &self.queue else { return };
        let job = Job {
            name: format!("t{:08.3}-{}", now.as_secs_f64(), reason.as_str()),
            reason,
            t: now,
            image: u.image.clone(),
            detections: u.detections.clone(),
            meters: u.meters.clone(),
            frame_mean: u.frame_mean,
        };
        match queue.try_send(job) {
            Ok(()) => self.queued += 1,
            Err(TrySendError::Full(_)) => self.dropped += 1,
            Err(TrySendError::Disconnected(_)) => self.queue = None,
        }
    }

    /// Wait for the writer to finish; returns `(frames written, frames dropped
    /// because the writer was behind)`.
    pub fn finish(mut self) -> std::io::Result<(usize, usize)> {
        self.queue = None;
        let written = match self.writer.take() {
            Some(w) => w
                .join()
                .map_err(|_| std::io::Error::other("snitch writer panicked"))??,
            None => 0,
        };
        Ok((written, self.dropped))
    }
}

fn write_job(
    dir: &Path,
    index: &mut impl std::io::Write,
    job: &Job,
    fonts: &crate::text::Typeface,
) -> std::io::Result<()> {
    let img = &job.image;
    let raw = image::GrayImage::from_raw(img.width as u32, img.height as u32, img.pixels.clone())
        .ok_or_else(|| std::io::Error::other("frame size"))?;
    let save = |path: PathBuf, r: image::ImageResult<()>| {
        r.map_err(|e| std::io::Error::other(format!("{}: {e}", path.display())))
    };
    let raw_path = dir.join(format!("{}.png", job.name));
    save(raw_path.clone(), raw.save(&raw_path))?;
    let marked = crate::overlay::annotate(img, &job.detections, &job.meters, fonts);
    let rgb = image::RgbImage::from_fn(img.width as u32, img.height as u32, |x, y| {
        let p = marked[y as usize * img.width + x as usize];
        image::Rgb([(p >> 16) as u8, (p >> 8) as u8, p as u8])
    });
    let marked_path = dir.join(format!("{}-marked.png", job.name));
    save(marked_path.clone(), rgb.save(&marked_path))?;

    let decoded = job
        .detections
        .iter()
        .filter(|d| d.payload.is_some())
        .count();
    let head = format!(
        "{}.png,{},{:.3},{:.1},{},{decoded}",
        job.name,
        job.reason.as_str(),
        job.t.as_secs_f64(),
        job.frame_mean,
        job.detections.len()
    );
    if job.detections.is_empty() {
        writeln!(index, "{head},,,,,,,")?;
    }
    for (i, (d, m)) in job.detections.iter().zip(&job.meters).enumerate() {
        writeln!(
            index,
            "{head},{i},{},{:.1},{:.1},{:.1},{:.2},{:.2}",
            u8::from(d.payload.is_some()),
            m.dark,
            m.light,
            m.contrast(),
            m.clipped * 100.0,
            m.crushed * 100.0
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::Stats;

    fn update(t_ms: u64, detections: Vec<Detection>) -> Update {
        let meters = detections
            .iter()
            .map(|_| Meter {
                dark: 30.0,
                light: 220.0,
                ..Meter::default()
            })
            .collect();
        Update {
            image: Arc::new(GrayImage::white(64, 48)),
            detections,
            meters,
            frame_mean: 200.0,
            events: Vec::new(),
            blocks: None,
            stats: Stats {
                elapsed: Duration::from_millis(t_ms),
                ..Stats::default()
            },
        }
    }

    fn code(decoded: bool) -> Detection {
        Detection {
            corners: [(5, 5), (40, 5), (40, 40), (5, 40)],
            payload: decoded.then(Vec::new),
        }
    }

    #[test]
    fn saves_baseline_undecoded_and_drought_frames() {
        let dir = std::env::temp_dir().join(format!("snitch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Snitch::new(&dir, SnitchConfig::default()).unwrap();
        s.consider(&update(0, vec![code(true)])); // baseline (first frame)
        s.consider(&update(100, vec![code(true)])); // nothing new
        s.consider(&update(200, vec![code(false)])); // undecoded
        s.consider(&update(300, vec![code(false)])); // undecoded, but too soon after the last
        s.consider(&update(800, vec![])); // codes gone, but not for a second yet
        s.consider(&update(1300, vec![])); // drought
        s.consider(&update(1400, vec![])); // drought again too soon; baseline due though
        let (written, dropped) = s.finish().unwrap();
        assert_eq!((written, dropped), (4, 0));
        let index = std::fs::read_to_string(dir.join("index.csv")).unwrap();
        let reasons: Vec<&str> = index
            .lines()
            .skip(1)
            .map(|l| l.split(',').nth(1).unwrap())
            .collect();
        assert_eq!(reasons, ["periodic", "undecoded", "drought", "periodic"]);
        assert!(dir.join("t0000.200-undecoded.png").exists());
        assert!(dir.join("t0000.200-undecoded-marked.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
