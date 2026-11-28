//! Finding cameras, their modes, and a capture thread that keeps the latest
//! frame (as RGB) with a few measurements of it.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use v4l::buffer::Type;
use v4l::io::mmap::Stream;
use v4l::io::traits::CaptureStream;
use v4l::video::Capture as _;
use v4l::{Device, FourCC};

/// A video capture device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// e.g. `/dev/video2`.
    pub path: PathBuf,
    /// What the driver calls it.
    pub name: String,
}

/// Every `/dev/video*` node that can capture video (metadata nodes are left out).
pub fn devices() -> Vec<DeviceInfo> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir("/dev")
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    paths.retain(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("video"))
    });
    paths.sort_by_key(|p| {
        p.to_string_lossy()
            .trim_start_matches("/dev/video")
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });
    paths
        .into_iter()
        .filter_map(|path| {
            let dev = Device::with_path(&path).ok()?;
            let caps = dev.query_caps().ok()?;
            caps.capabilities
                .contains(v4l::capability::Flags::VIDEO_CAPTURE)
                .then(|| DeviceInfo {
                    name: caps.card.trim().to_string(),
                    path,
                })
        })
        .collect()
}

/// One capture mode: a pixel format at a size, with the frame rates offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mode {
    /// Pixel format.
    pub fourcc: FourCC,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Frame rates offered, highest first.
    pub fps: Vec<u32>,
}

impl Mode {
    /// e.g. `1920×1080 MJPG`.
    pub fn label(&self) -> String {
        format!("{}×{} {}", self.width, self.height, self.fourcc)
    }
}

/// The modes this viewer can decode (MJPEG, YUYV, GREY), largest first.
pub fn modes(path: &Path) -> io::Result<Vec<Mode>> {
    let dev = Device::with_path(path)?;
    let mut out = Vec::new();
    for f in dev.enum_formats()? {
        if !matches!(&f.fourcc.repr, b"MJPG" | b"YUYV" | b"GREY") {
            continue;
        }
        for size in dev.enum_framesizes(f.fourcc).unwrap_or_default() {
            for d in size.size.to_discrete() {
                let mut fps: Vec<u32> = dev
                    .enum_frameintervals(f.fourcc, d.width, d.height)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|i| match &i.interval {
                        v4l::frameinterval::FrameIntervalEnum::Discrete(r) if r.numerator > 0 => {
                            Some(r.denominator / r.numerator)
                        }
                        _ => None,
                    })
                    .collect();
                fps.sort_unstable_by(|a, b| b.cmp(a));
                fps.dedup();
                out.push(Mode {
                    fourcc: f.fourcc,
                    width: d.width,
                    height: d.height,
                    fps,
                });
            }
        }
    }
    out.sort_by_key(|m| std::cmp::Reverse(u64::from(m.width) * u64::from(m.height)));
    Ok(out)
}

/// Measurements of one frame, on its luminance.
#[derive(Clone, Debug, Default)]
pub struct FrameStats {
    /// Mean level, 0–255.
    pub mean: f32,
    /// Fraction of pixels at 250 or above.
    pub clipped: f32,
    /// Fraction of pixels at 5 or below.
    pub crushed: f32,
    /// Sharpness of the centre half of the frame: mean absolute Laplacian.
    /// Only meaningful relative to itself, for one scene: higher is sharper.
    pub focus: f32,
    /// Luminance histogram, 64 bins.
    pub histogram: Vec<u32>,
}

/// A decoded frame.
pub struct Frame {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// RGB, 3 bytes per pixel.
    pub rgb: Vec<u8>,
    /// Measurements.
    pub stats: FrameStats,
}

/// What the capture thread shares with the window.
#[derive(Default)]
pub struct Shared {
    /// The newest frame not yet shown.
    pub latest: Option<Frame>,
    /// Frames per second actually delivered.
    pub fps: f32,
    /// Why capture stopped, if it did.
    pub error: Option<String>,
    /// The negotiated mode, as the driver set it.
    pub negotiated: Option<String>,
}

/// A running capture; stops when dropped.
pub struct Capture {
    stop: Arc<AtomicBool>,
    /// Shared with the capture thread.
    pub shared: Arc<Mutex<Shared>>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Open `path` in `mode` at `fps` (if the camera honours it) and capture
    /// until dropped. `on_frame` is called after each frame (to request a repaint).
    pub fn start(
        path: PathBuf,
        mode: Mode,
        fps: Option<u32>,
        on_frame: impl Fn() + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Shared::default()));
        let thread = {
            let (stop, shared) = (stop.clone(), shared.clone());
            std::thread::spawn(move || {
                if let Err(e) = run(&path, &mode, fps, &stop, &shared, &on_frame) {
                    shared.lock().unwrap().error = Some(format!("{}: {e}", path.display()));
                    on_frame();
                }
            })
        };
        Self {
            stop,
            shared,
            thread: Some(thread),
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(
    path: &Path,
    mode: &Mode,
    fps: Option<u32>,
    stop: &AtomicBool,
    shared: &Mutex<Shared>,
    on_frame: &dyn Fn(),
) -> io::Result<()> {
    let dev = Device::with_path(path)?;
    let mut fmt = dev.format()?;
    fmt.width = mode.width;
    fmt.height = mode.height;
    fmt.fourcc = mode.fourcc;
    let fmt = dev.set_format(&fmt)?;
    if let Some(fps) = fps {
        let _ = dev.set_params(&v4l::video::capture::Parameters::with_fps(fps));
    }
    let actual_fps = dev.params().ok().map(|p| {
        let f = p.interval;
        if f.numerator > 0 {
            f.denominator as f32 / f.numerator as f32
        } else {
            0.0
        }
    });
    shared.lock().unwrap().negotiated = Some(format!(
        "{}×{} {}{}",
        fmt.width,
        fmt.height,
        fmt.fourcc,
        actual_fps.map_or(String::new(), |f| format!(" at {f:.0} fps"))
    ));
    let (w, h, stride) = (fmt.width as usize, fmt.height as usize, fmt.stride as usize);
    let mut stream = Stream::with_buffers(&dev, Type::VideoCapture, 4)?;
    let mut window = (Instant::now(), 0u32);
    while !stop.load(Ordering::Relaxed) {
        let (buf, meta) = stream.next()?;
        let data = &buf[..(meta.bytesused as usize).min(buf.len())];
        let Some(rgb) = decode(&fmt.fourcc, data, w, h, stride) else {
            continue;
        };
        let stats = measure(&rgb, w, h);
        window.1 += 1;
        let elapsed = window.0.elapsed().as_secs_f32();
        let mut s = shared.lock().unwrap();
        if elapsed >= 1.0 {
            s.fps = window.1 as f32 / elapsed;
            window = (Instant::now(), 0);
        }
        s.latest = Some(Frame {
            width: w,
            height: h,
            rgb,
            stats,
        });
        drop(s);
        on_frame();
    }
    Ok(())
}

fn decode(fourcc: &FourCC, data: &[u8], w: usize, h: usize, stride: usize) -> Option<Vec<u8>> {
    match &fourcc.repr {
        b"MJPG" => {
            let img = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg).ok()?;
            let rgb = img.to_rgb8();
            (rgb.width() as usize == w && rgb.height() as usize == h).then(|| rgb.into_raw())
        }
        b"YUYV" => {
            let stride = stride.max(2 * w);
            if data.len() < stride * (h - 1) + 2 * w {
                return None;
            }
            let mut out = Vec::with_capacity(w * h * 3);
            for y in 0..h {
                let row = &data[y * stride..y * stride + 2 * w];
                for px in row.chunks_exact(4) {
                    let (y0, u, y1, v) = (px[0], px[1], px[2], px[3]);
                    for yy in [y0, y1] {
                        out.extend(yuv_to_rgb(yy, u, v));
                    }
                }
            }
            Some(out)
        }
        _ => {
            let stride = stride.max(w);
            if data.len() < stride * (h - 1) + w {
                return None;
            }
            Some(
                (0..h)
                    .flat_map(|y| {
                        data[y * stride..y * stride + w]
                            .iter()
                            .flat_map(|&v| [v, v, v])
                    })
                    .collect(),
            )
        }
    }
}

/// BT.601 limited-range YUV to RGB.
fn yuv_to_rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let (c, d, e) = (i32::from(y) - 16, i32::from(u) - 128, i32::from(v) - 128);
    let clamp = |x: i32| ((x + 128) >> 8).clamp(0, 255) as u8;
    [
        clamp(298 * c + 409 * e),
        clamp(298 * c - 100 * d - 208 * e),
        clamp(298 * c + 516 * d),
    ]
}

fn measure(rgb: &[u8], w: usize, h: usize) -> FrameStats {
    let luma = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        (77 * u32::from(rgb[i]) + 150 * u32::from(rgb[i + 1]) + 29 * u32::from(rgb[i + 2])) >> 8
    };
    let mut histogram = vec![0u32; 64];
    let (mut sum, mut n, mut clipped, mut crushed) = (0u64, 0u64, 0u64, 0u64);
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let v = luma(x, y);
            histogram[(v >> 2) as usize] += 1;
            sum += u64::from(v);
            n += 1;
            clipped += u64::from(v >= 250);
            crushed += u64::from(v <= 5);
        }
    }
    // Sharpness over the centre half: a sharp image has strong local
    // second differences; defocus smooths them away.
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
    }
    let n = n.max(1) as f32;
    FrameStats {
        mean: sum as f32 / n,
        clipped: clipped as f32 / n,
        crushed: crushed as f32 / n,
        focus: lap as f32 / m.max(1) as f32,
        histogram,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuv_endpoints() {
        assert_eq!(yuv_to_rgb(16, 128, 128), [0, 0, 0]);
        assert_eq!(yuv_to_rgb(235, 128, 128), [255, 255, 255]);
    }

    #[test]
    fn focus_rises_with_detail() {
        let (w, h) = (64, 64);
        let flat = vec![128u8; w * h * 3];
        let checker: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let v = if (i % w / 4 + i / w / 4) % 2 == 0 {
                    0
                } else {
                    255
                };
                [v, v, v]
            })
            .collect();
        assert!(measure(&checker, w, h).focus > 10.0 * (measure(&flat, w, h).focus + 1.0));
        let s = measure(&checker, w, h);
        assert!((s.clipped - 0.5).abs() < 0.01 && (s.crushed - 0.5).abs() < 0.01);
    }
}
