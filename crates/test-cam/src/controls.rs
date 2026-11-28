//! The camera's controls, as the driver describes them, and setting them.

use std::io;
use std::path::Path;

use v4l::Device;
use v4l::control::{Control, Flags, Type, Value};

/// What kind of widget a control needs.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A number in a range.
    Int { min: i64, max: i64, step: i64 },
    /// On or off.
    Bool,
    /// One of a few named values.
    Menu(Vec<(i64, String)>),
    /// A button with no value.
    Button,
}

/// One control.
#[derive(Clone, Debug)]
pub struct Ctl {
    /// Driver id.
    pub id: u32,
    /// The driver's name, e.g. `Exposure Time, Absolute`.
    pub name: String,
    /// The `optic-cam --control` key, e.g. `exposure_time_absolute`.
    pub key: String,
    /// Widget.
    pub kind: Kind,
    /// Driver default.
    pub default: i64,
    /// Current value.
    pub value: i64,
    /// Value when the viewer opened the camera.
    pub initial: i64,
    /// Not changeable right now (e.g. exposure time while auto exposure is on).
    pub inactive: bool,
    /// Never changeable.
    pub read_only: bool,
}

/// `Exposure Time, Absolute` → `exposure_time_absolute`, as `optic-cam` takes it.
pub fn key(name: &str) -> String {
    name.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

fn as_int(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(i) => Some(*i),
        Value::Boolean(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// The camera's controls, current values included.
pub fn query(dev: &Device) -> io::Result<Vec<Ctl>> {
    Ok(dev
        .query_controls()?
        .into_iter()
        .filter(|c| !matches!(c.typ, Type::CtrlClass) && !c.flags.contains(Flags::DISABLED))
        .filter_map(|c| {
            let kind = match c.typ {
                Type::Integer | Type::Integer64 => Kind::Int {
                    min: c.minimum,
                    max: c.maximum,
                    step: (c.step as i64).max(1),
                },
                Type::Boolean => Kind::Bool,
                Type::Menu | Type::IntegerMenu => Kind::Menu(
                    c.items
                        .as_ref()
                        .map(|items| {
                            items
                                .iter()
                                .map(|(i, m)| (i64::from(*i), m.to_string()))
                                .collect()
                        })
                        .unwrap_or_default(),
                ),
                Type::Button => Kind::Button,
                _ => return None,
            };
            let value = if kind == Kind::Button {
                0
            } else {
                dev.control(c.id).ok().and_then(|v| as_int(&v.value))?
            };
            Some(Ctl {
                id: c.id,
                key: key(&c.name),
                name: c.name,
                kind,
                default: c.default,
                value,
                initial: value,
                inactive: c.flags.contains(Flags::INACTIVE),
                read_only: c.flags.contains(Flags::READ_ONLY),
            })
        })
        .collect())
}

/// Set a control.
pub fn set(dev: &Device, ctl: &Ctl, value: i64) -> io::Result<()> {
    let value = match ctl.kind {
        Kind::Bool => Value::Boolean(value != 0),
        Kind::Button => Value::None,
        _ => Value::Integer(value),
    };
    dev.set_control(Control { id: ctl.id, value })
}

/// Open a second handle on the camera just for controls, so they can change
/// while another handle streams.
pub fn open(path: &Path) -> io::Result<Device> {
    Device::with_path(path)
}

/// The `optic-cam` flags that reproduce every control changed from its
/// driver default.
pub fn optic_cam_flags(ctls: &[Ctl]) -> String {
    ctls.iter()
        .filter(|c| !matches!(c.kind, Kind::Button) && !c.read_only && c.value != c.default)
        .map(|c| format!("--control {}={}", c.key, c.value))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_match_optic_cam() {
        assert_eq!(key("Exposure Time, Absolute"), "exposure_time_absolute");
        assert_eq!(key("White Balance, Automatic"), "white_balance_automatic");
    }
}
