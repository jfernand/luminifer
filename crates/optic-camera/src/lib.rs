//! Camera adapter for `optic`: receive a Decimen or luminifer stream through a
//! camera.
//!
//! [`pipeline::run`] captures frames on one thread, finds and decodes QR
//! codes on several, and feeds every payload to one [`optic::Scanner`] until a
//! verified file arrives. [`v4l2::V4l2Camera`] is the Linux camera; anything
//! that implements [`Capture`] can stand in for it, which is how the tests
//! run without hardware. [`overlay`] draws a preview frame with the codes
//! outlined, for `optic_window::view`.
//!
//! Aiming: a camera at 1280×720 resolves a code up to about version 20
//! (97 modules) with a few pixels per module to spare. Version 40, the
//! default 2,953-byte frame, needs the code to fill the frame and is not
//! reliable at 720p; send with `--frame-bytes 500` to `1000` instead.

pub mod convert;
pub mod meter;
pub mod overlay;
pub mod pipeline;
pub mod snitch;
pub mod text;
#[cfg(target_os = "linux")]
pub mod v4l2;

pub use pipeline::{Capture, Options, Outcome, Stats, Update, run};
