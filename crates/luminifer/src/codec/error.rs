use core::fmt;

/// Errors constructing an [`Encoder`](super::Encoder) or [`Decoder`](super::Decoder).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecError {
    /// Empty payload, zero symbol size, or a block-size cap of zero.
    Empty,
    /// The payload needs more than 255 source blocks at this symbol size and
    /// block cap.
    TooManyBlocks {
        /// Blocks needed.
        needed: u32,
    },
    /// The payload is longer than a u32.
    TooLarge,
    /// The OTI is not encodable (see [`Geometry::is_valid`](crate::Geometry::is_valid)).
    Geometry,
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty payload or zero symbol size"),
            Self::TooManyBlocks { needed } => write!(
                f,
                "payload needs {needed} source blocks, the wire allows 255"
            ),
            Self::TooLarge => f.write_str("payload longer than 4 GiB"),
            Self::Geometry => f.write_str("invalid RaptorQ geometry"),
        }
    }
}

impl core::error::Error for CodecError {}