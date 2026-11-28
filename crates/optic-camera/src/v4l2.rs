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
    // Declared in drop order: the stream must stop before the device closes.
    stream: Stream<'static>,
    device: Device,
    /// Controls changed through [`V4l2Camera::set_control`], with their
    /// original values, restored on drop.
    changed: Vec<(u32, v4l::control::Value)>,
    /// Controls as requested, in order, re-applied once streaming has
    /// started: some UVC bridges (seen on a Z-Star "Venus" camera) reset
    /// their controls at stream start, intermittently.
    requested: Vec<(u32, i64, bool)>,
    /// Frames delivered so far.
    frames: u64,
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
            device,
            changed: Vec::new(),
            requested: Vec::new(),
            frames: 0,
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

/// One camera control, as [`V4l2Camera::controls`] lists it.
#[derive(Clone, Debug)]
pub struct ControlInfo {
    /// The name the driver gives it, e.g. `Exposure, Dynamic Framerate`.
    pub name: String,
    /// The same name as `--control` takes it: lower case, words joined by
    /// `_`, e.g. `exposure_dynamic_framerate`.
    pub key: String,
    /// Current value (booleans as 0 or 1).
    pub value: Option<i64>,
    /// Lowest value.
    pub min: i64,
    /// Highest value.
    pub max: i64,
    /// The driver's default.
    pub default: i64,
    /// Menu entries, for menu controls.
    pub menu: Vec<(u32, String)>,
}

/// `Exposure, Dynamic Framerate` → `exposure_dynamic_framerate`.
pub fn control_key(name: &str) -> String {
    name.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

fn control_value(raw: i64, is_bool: bool) -> v4l::control::Value {
    if is_bool {
        v4l::control::Value::Boolean(raw != 0)
    } else {
        v4l::control::Value::Integer(raw)
    }
}

fn as_int(v: &v4l::control::Value) -> Option<i64> {
    match v {
        v4l::control::Value::Integer(i) => Some(*i),
        v4l::control::Value::Boolean(b) => Some(i64::from(*b)),
        _ => None,
    }
}

impl V4l2Camera {
    /// The camera's settable controls (control-class headers left out).
    pub fn controls(&self) -> io::Result<Vec<ControlInfo>> {
        use v4l::control::Type;
        Ok(self
            .device
            .query_controls()?
            .into_iter()
            .filter(|c| !matches!(c.typ, Type::CtrlClass))
            .map(|c| ControlInfo {
                key: control_key(&c.name),
                value: self
                    .device
                    .control(c.id)
                    .ok()
                    .and_then(|v| as_int(&v.value)),
                menu: c.items.as_ref().map_or(Vec::new(), |items| {
                    items.iter().map(|(i, m)| (*i, m.to_string())).collect()
                }),
                name: c.name,
                min: c.minimum,
                max: c.maximum,
                default: c.default,
            })
            .collect())
    }

    /// Set the control whose [`ControlInfo::key`] is `key`. The original value
    /// is restored when the camera is dropped.
    pub fn set_control(&mut self, key: &str, value: i64) -> io::Result<()> {
        use v4l::control::{Control, Type};
        let key = control_key(key);
        let desc = self
            .device
            .query_controls()?
            .into_iter()
            .find(|c| control_key(&c.name) == key)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("no control {key} (see --list-controls)"),
                )
            })?;
        if value < desc.minimum || value > desc.maximum {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{key} takes {}..={}", desc.minimum, desc.maximum),
            ));
        }
        let original = self.device.control(desc.id)?.value;
        let (raw, is_bool) = (value, matches!(desc.typ, Type::Boolean));
        let value = control_value(raw, is_bool);
        self.device.set_control(Control { id: desc.id, value })?;
        self.requested.retain(|(id, _, _)| *id != desc.id);
        self.requested.push((desc.id, raw, is_bool));
        if !self.changed.iter().any(|(id, _)| *id == desc.id) {
            self.changed.push((desc.id, original));
        }
        Ok(())
    }
}

impl Drop for V4l2Camera {
    fn drop(&mut self) {
        // Leave the camera as we found it: these settings outlive the process.
        for (id, value) in self.changed.drain(..).rev() {
            let _ = self.device.set_control(v4l::control::Control { id, value });
        }
    }
}

impl Capture for V4l2Camera {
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
        let (buf, meta) = self.stream.next()?;
        let data = &buf[..(meta.bytesused as usize).min(buf.len())];
        Ok(match &self.fourcc.repr {
            b"MJPG" => convert::mjpeg(data),
            b"YUYV" => convert::yuyv(data, self.width, self.height, self.stride),
            _ => convert::grey(data, self.width, self.height, self.stride),
        })
    }
}
