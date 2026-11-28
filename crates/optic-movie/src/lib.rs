//! Movie adapter for `optic`: a stream of QR images written as a movie file,
//! and movie files read back into a [`Scanner`].
//!
//! Upstream Decimen exports a looping APNG, or a PNG sequence for video
//! editors, and "any camera pointed at the file playing receives it like the
//! live sender". This crate writes APNG itself (pure Rust, lossless, loops
//! forever) and everything else through the `ffmpeg` command: MP4 and MKV with
//! H.264, WebM with VP9.
//!
//! How many frames: a Decimen movie of one carousel cycle loops cleanly. A
//! lucifer stream doesn't cycle, so its movie should simply be long enough:
//! [`optic::AnySender::finite_frames`] gives 1.5 × Kt, which survives a third
//! of the frames being missed on one pass.

use std::fmt;
use std::io::{self, BufWriter, Read, Write};
use std::ops::ControlFlow;
use std::path::Path;
use std::process::{Command, Stdio};

use optic::{FrameSource, GrayImage, Scanner, Transmitter};

/// How to write a movie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovieConfig {
    /// Frames (images) per second.
    pub fps: u32,
    /// Number of images to write.
    pub frames: u32,
    /// Lossless video (H.264 `-qp 0`, VP9 `-lossless 1`). APNG is always
    /// lossless. Lossless H.264 needs the High 4:4:4 Predictive profile, which
    /// many hardware players lack, so the default is visually lossless instead.
    pub lossless: bool,
}

/// The container, chosen from the file extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `.apng` or `.png`: animated PNG, written natively.
    Apng,
    /// `.mp4`, `.mov` or `.mkv`: H.264 through ffmpeg.
    H264,
    /// `.webm`: VP9 through ffmpeg.
    Vp9,
}

impl Format {
    /// The format for `path`'s extension.
    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "apng" | "png" => Some(Self::Apng),
            "mp4" | "mov" | "mkv" => Some(Self::H264),
            "webm" => Some(Self::Vp9),
            _ => None,
        }
    }
}

/// Movie errors.
#[derive(Debug)]
pub enum MovieError {
    /// The extension names no format this crate writes.
    UnknownFormat,
    /// A file or pipe failed.
    Io(io::Error),
    /// The PNG encoder failed.
    Png(String),
    /// ffmpeg or ffprobe failed (or isn't installed).
    Ffmpeg(String),
    /// The QR layer failed.
    Qr(optic::LinkError),
}

impl fmt::Display for MovieError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownFormat => {
                f.write_str("unknown movie format (use .apng, .mp4, .mov, .mkv or .webm)")
            }
            Self::Io(e) => write!(f, "{e}"),
            Self::Png(e) => write!(f, "PNG: {e}"),
            Self::Ffmpeg(e) => write!(f, "ffmpeg: {e}"),
            Self::Qr(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for MovieError {}

impl From<io::Error> for MovieError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Write `config.frames` images of `tx`, from tick 0, to `path`.
pub fn write_movie<S: FrameSource>(
    tx: &mut Transmitter<S>,
    path: &Path,
    config: &MovieConfig,
) -> Result<(), MovieError> {
    match Format::from_path(path).ok_or(MovieError::UnknownFormat)? {
        Format::Apng => write_apng(tx, path, config),
        format => write_ffmpeg(tx, path, config, format),
    }
}

fn write_apng<S: FrameSource>(
    tx: &mut Transmitter<S>,
    path: &Path,
    config: &MovieConfig,
) -> Result<(), MovieError> {
    let (w, h) = tx.image_px();
    let png_err = |e: png::EncodingError| MovieError::Png(e.to_string());
    let mut enc = png::Encoder::new(
        BufWriter::new(std::fs::File::create(path)?),
        w as u32,
        h as u32,
    );
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_animated(config.frames, 0).map_err(png_err)?; // 0 plays: loop forever
    enc.set_frame_delay(1, config.fps as u16).map_err(png_err)?;
    let mut writer = enc.write_header().map_err(png_err)?;
    for tick in 0..config.frames {
        let img = tx.image(tick).map_err(MovieError::Qr)?;
        writer.write_image_data(&img.pixels).map_err(png_err)?;
    }
    writer.finish().map_err(png_err)?;
    Ok(())
}

fn write_ffmpeg<S: FrameSource>(
    tx: &mut Transmitter<S>,
    path: &Path,
    config: &MovieConfig,
    format: Format,
) -> Result<(), MovieError> {
    let (w, h) = tx.image_px();
    let fps = config.fps.to_string();
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
    ])
    .args(["-s", &format!("{w}x{h}"), "-r", &fps, "-i", "-"])
    // 4:2:0 needs even dimensions; pad with white, which is quiet zone anyway.
    .args([
        "-vf",
        "pad=ceil(iw/2)*2:ceil(ih/2)*2:color=white",
        "-pix_fmt",
        "yuv420p",
        "-g",
        &fps,
    ]);
    match (format, config.lossless) {
        (Format::H264, false) => cmd.args([
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "12",
            "-tune",
            "stillimage",
        ]),
        (Format::H264, true) => cmd.args(["-c:v", "libx264", "-preset", "medium", "-qp", "0"]),
        (Format::Vp9, false) => cmd.args([
            "-c:v",
            "libvpx-vp9",
            "-b:v",
            "0",
            "-crf",
            "18",
            "-row-mt",
            "1",
        ]),
        (Format::Vp9, true) => cmd.args(["-c:v", "libvpx-vp9", "-lossless", "1", "-row-mt", "1"]),
        (Format::Apng, _) => unreachable!("APNG is written natively"),
    };
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("mov"))
    {
        cmd.args(["-movflags", "+faststart"]);
    }
    let mut child = cmd
        .arg(path)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| MovieError::Ffmpeg(format!("cannot run ffmpeg: {e}")))?;
    let mut stdin = child.stdin.take().expect("piped");
    let mut written = Ok(());
    for tick in 0..config.frames {
        let img = tx.image(tick).map_err(MovieError::Qr)?;
        if let Err(e) = stdin.write_all(&img.pixels) {
            written = Err(e);
            break;
        }
    }
    drop(stdin);
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(MovieError::Ffmpeg(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    written.map_err(MovieError::Io)
}

/// Read every frame of a movie, in order, until `each` breaks.
pub fn read_movie(
    path: &Path,
    mut each: impl FnMut(GrayImage) -> ControlFlow<()>,
) -> Result<(), MovieError> {
    match Format::from_path(path).ok_or(MovieError::UnknownFormat)? {
        Format::Apng => {
            use image::AnimationDecoder;
            let file = io::BufReader::new(std::fs::File::open(path)?);
            let dec = image::codecs::png::PngDecoder::new(file)
                .map_err(|e| MovieError::Png(e.to_string()))?;
            let frames = dec
                .apng()
                .map_err(|e| MovieError::Png(e.to_string()))?
                .into_frames();
            for frame in frames {
                let frame = frame.map_err(|e| MovieError::Png(e.to_string()))?;
                let img = image::DynamicImage::ImageRgba8(frame.into_buffer());
                if each(GrayImage::from(&img)).is_break() {
                    break;
                }
            }
            Ok(())
        }
        _ => read_ffmpeg(path, each),
    }
}

fn read_ffmpeg(
    path: &Path,
    mut each: impl FnMut(GrayImage) -> ControlFlow<()>,
) -> Result<(), MovieError> {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .map_err(|e| MovieError::Ffmpeg(format!("cannot run ffprobe: {e}")))?;
    let dims = String::from_utf8_lossy(&probe.stdout);
    let (w, h) = dims
        .trim()
        .split_once(',')
        .and_then(|(w, h)| Some((w.parse::<usize>().ok()?, h.parse::<usize>().ok()?)))
        .ok_or_else(|| {
            MovieError::Ffmpeg(format!(
                "cannot read dimensions: {}",
                String::from_utf8_lossy(&probe.stderr)
            ))
        })?;
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| MovieError::Ffmpeg(format!("cannot run ffmpeg: {e}")))?;
    let mut stdout = child.stdout.take().expect("piped");
    let mut buf = vec![0u8; w * h];
    loop {
        match stdout.read_exact(&mut buf) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        }
        if each(GrayImage {
            width: w,
            height: h,
            pixels: buf.clone(),
        })
        .is_break()
        {
            break;
        }
    }
    drop(stdout);
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}

/// Play a movie into `scanner` until a file completes. Returns the file and
/// the number of movie frames read, or `None` if the movie ended first.
pub fn receive_movie(
    path: &Path,
    scanner: &mut Scanner,
) -> Result<Option<(decimen::File, u32)>, MovieError> {
    let mut got = None;
    let mut n = 0;
    read_movie(path, |img| {
        n += 1;
        match scanner
            .scan_image(&img)
            .into_iter()
            .find_map(|e| e.file().cloned())
        {
            Some(f) => {
                got = Some((f, n));
                ControlFlow::Break(())
            }
            None => ControlFlow::Continue(()),
        }
    })?;
    Ok(got)
}
