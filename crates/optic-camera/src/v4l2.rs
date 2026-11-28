//! Video4Linux2 capture (Linux).

use std::io;
use std::path::PathBuf;

use optic::GrayImage;
use v4l::buffer::Type;
use v4l::io::mmap::Stream;
use v4l::io::traits::CaptureStream;
use v4l::video::Capture as _;
use v4l::{Device, FourCC};

use crate::convert;
use crate::pipeline::Capture;

/// Which pixel format to ask the camera for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// Motion-JPEG: usually the only format at full frame rate on USB 2 webcams.
    Mjpeg,
    /// Raw YUYV 4:2:2: no compression artifacts, often a lower frame rate.
    Yuyv,
}

impl std::str::FromStr for PixelFormat {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "mjpeg" | "mjpg" => Ok(Self::Mjpeg),
            "yuyv" => Ok(Self::Yuyv),
            other => Err(format!("unknown pixel format {other} (mjpeg or yuyv)")),
        }
    }
}

/// What to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraConfig {
    /// Device node, e.g. `/dev/video0`.
    pub device: PathBuf,
    /// Requested width; the driver picks the nearest it supports.
    pub width: u32,
    /// Requested height.
    pub height: u32,
    /// Requested pixel format.
    pub format: PixelFormat,
    /// Requested frames per second, if any.
    pub fps: Option<u32>,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            device: PathBuf::from("/dev/video0"),
            width: 1280,
            height: 720,
            format: PixelFormat::Mjpeg,
            fps: None,
        }
    }
}

/// An open V4L2 camera, streaming through memory-mapped buffers.
pub struct V4l2Camera {
    // Field order matters: the stream must stop before the device closes.
    stream: Stream<'static>,
    _device: Device,
    fourcc: FourCC,
    width: usize,
    height: usize,
    stride: usize,
    /// The device's name, as it reports it.
    pub name: String,
}

impl V4l2Camera {
    /// Open and start streaming.
    pub fn open(config: &CameraConfig) -> io::Result<Self> {
        let device = Device::with_path(&config.device)?;
        let name = device.query_caps().map(|c| c.card).unwrap_or_default();
        let mut fmt = device.format()?;
        fmt.width = config.width;
        fmt.height = config.height;
        fmt.fourcc = FourCC::new(match config.format {
            PixelFormat::Mjpeg => b"MJPG",
            PixelFormat::Yuyv => b"YUYV",
        });
        let fmt = device.set_format(&fmt)?;
        if !matches!(&fmt.fourcc.repr, b"MJPG" | b"YUYV" | b"GREY") {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("camera offers {} only", fmt.fourcc),
            ));
        }
        if let Some(fps) = config.fps {
            // Best effort: some drivers ignore it.
            let _ = device.set_params(&v4l::video::capture::Parameters::with_fps(fps));
        }
        let stream = Stream::with_buffers(&device, Type::VideoCapture, 4)?;
        Ok(Self {
            stream,
            _device: device,
            fourcc: fmt.fourcc,
            width: fmt.width as usize,
            height: fmt.height as usize,
            stride: fmt.stride as usize,
            name,
        })
    }

    /// Negotiated size and format, e.g. `1280x720 MJPG`.
    pub fn describe(&self) -> String {
        format!("{}x{} {}", self.width, self.height, self.fourcc)
    }
}

impl Capture for V4l2Camera {
    fn next_frame(&mut self) -> io::Result<Option<GrayImage>> {
        let (buf, meta) = self.stream.next()?;
        let data = &buf[..(meta.bytesused as usize).min(buf.len())];
        Ok(match &self.fourcc.repr {
            b"MJPG" => convert::mjpeg(data),
            b"YUYV" => convert::yuyv(data, self.width, self.height, self.stride),
            _ => convert::grey(data, self.width, self.height, self.stride),
        })
    }
}
