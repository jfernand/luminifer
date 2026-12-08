//! A minimal flag parser shared by the optic tools: `--name value`, `--switch`,
//! and positional arguments, in any order.

use std::path::Path;

use crate::source::{media_type, session_id};
use crate::{AnySender, CodecChoice, Layout, Mask, QrConfig, Transmitter};

/// The valued flags [`transmitter`] reads: `--codec`, `--frame-bytes`,
/// `--codes`, `--px` (and the switch `--best-mask`).
pub const SEND_FLAGS: &[&str] = &["codec", "frame-bytes", "codes", "px"];

/// Parsed arguments.
pub struct Args {
    flags: Vec<(String, Option<String>)>,
    /// Positional arguments, in order.
    pub rest: Vec<String>,
}

impl Args {
    /// Parse `args`; flags named in `valued` take the next argument as their value.
    pub fn parse(args: &[String], valued: &[&str]) -> Result<Self, String> {
        let (mut flags, mut rest) = (Vec::new(), Vec::new());
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if let Some(name) = a.strip_prefix("--") {
                let v = if valued.contains(&name) {
                    Some(it.next().ok_or(format!("--{name} needs a value"))?.clone())
                } else {
                    None
                };
                flags.push((name.to_string(), v));
            } else {
                rest.push(a.clone());
            }
        }
        Ok(Self { flags, rest })
    }

    /// The last value given for `--name`.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .and_then(|(_, v)| v.as_deref())
    }

    /// Every value given for `--name`, in order (for flags that repeat).
    pub fn values(&self, name: &str) -> Vec<&str> {
        self.flags
            .iter()
            .filter(|(n, _)| n == name)
            .filter_map(|(_, v)| v.as_deref())
            .collect()
    }

    /// `--name` parsed, or `default`.
    pub fn parsed<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T, String> {
        self.value(name).map_or(Ok(default), |v| {
            v.parse().map_err(|_| format!("--{name}: cannot parse {v}"))
        })
    }

    /// Whether `--name` was given.
    pub fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|(n, _)| n == name)
    }
}

/// Read FILE and build the transmitter that `send`-like commands share,
/// from [`SEND_FLAGS`] and `--best-mask`. Prints the stream to stderr.
pub fn transmitter(o: &Args, file: &str) -> Result<Transmitter<AnySender>, String> {
    let path = Path::new(file);
    let bytes = std::fs::read(path).map_err(|e| format!("{file}: {e}"))?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("transfer.bin");
    #[cfg(feature = "decimen")]
    let default_codec = CodecChoice::Decimen;
    #[cfg(not(feature = "decimen"))]
    let default_codec = CodecChoice::Luminifer;
    let codec: CodecChoice = o.parsed("codec", default_codec)?;
    let sender = AnySender::from_file(
        codec,
        name,
        media_type(path),
        &bytes,
        o.parsed("frame-bytes", 2953)?,
        session_id(),
    )?;
    eprintln!("{}", sender.describe());
    let codes: usize = o.parsed("codes", 1usize)?.max(1);
    let qr = QrConfig {
        mask: if o.has("best-mask") {
            Mask::Best
        } else {
            QrConfig::default().mask
        },
        ..Default::default()
    };
    let layout = Layout {
        module_px: o.parsed("px", 4)?,
        columns: (codes as f64).sqrt().ceil() as usize,
        ..Default::default()
    };
    Transmitter::new(sender, qr, layout, codes).map_err(|e| e.to_string())
}
