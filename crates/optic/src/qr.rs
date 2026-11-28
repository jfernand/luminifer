//! Frame bytes to QR symbols: byte mode only, one version for a whole stream.

use qrcode::bits::Bits;
use qrcode::canvas::{Canvas, MaskPattern};
use qrcode::{EcLevel, QrCode, Version};

pub use qrcode::types::QrError;

/// Mask choice.
#[derive(Clone, Copy, Debug)]
pub enum Mask {
    /// Evaluate all eight masks and keep the best-scoring one, as the QR
    /// specification describes. Slower, and gives scanners the easiest symbol.
    Best,
    /// Use one mask for every symbol. Any declared mask is valid to a decoder;
    /// upstream Decimen pins its mask for roughly 4× faster generation.
    Pinned(MaskPattern),
}

/// QR parameters for a stream.
#[derive(Clone, Copy, Debug)]
pub struct QrConfig {
    /// Error correction. Upstream uses L: the fountain code handles erasures,
    /// and a frame either decodes whole or is dropped.
    pub ec_level: EcLevel,
    /// Mask policy.
    pub mask: Mask,
}

impl Default for QrConfig {
    fn default() -> Self {
        Self {
            ec_level: EcLevel::L,
            mask: Mask::Pinned(MaskPattern::Checkerboard),
        }
    }
}

fn byte_bits(data: &[u8], version: Version, ec: EcLevel) -> Result<Bits, QrError> {
    let mut bits = Bits::new(version);
    bits.push_byte_data(data)?;
    bits.push_terminator(ec)?;
    Ok(bits)
}

/// The smallest QR version whose byte-mode capacity holds `len` bytes at
/// `ec`, or `None` if even version 40 is too small (more than 2,953 bytes
/// at L).
pub fn version_for(len: usize, ec: EcLevel) -> Option<Version> {
    let probe = vec![0u8; len];
    (1..=40)
        .map(Version::Normal)
        .find(|&v| byte_bits(&probe, v, ec).is_ok())
}

/// One QR symbol as a square grid of modules, without its quiet zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    width: usize,
    dark: Vec<bool>,
}

impl Symbol {
    /// Encode `data` in byte mode at exactly `version`.
    ///
    /// Byte mode is forced: a mixed-mode encoder may pick Kanji mode for a
    /// binary byte pair that happens to be valid Shift JIS, and a decoder
    /// would hand that back transcoded.
    pub fn encode(data: &[u8], version: Version, config: &QrConfig) -> Result<Self, QrError> {
        let bits = byte_bits(data, version, config.ec_level)?;
        let colors = match config.mask {
            Mask::Best => QrCode::with_bits(bits, config.ec_level)?.into_colors(),
            Mask::Pinned(pattern) => {
                let (data, ec) =
                    qrcode::ec::construct_codewords(&bits.into_bytes(), version, config.ec_level)?;
                let mut canvas = Canvas::new(version, config.ec_level);
                canvas.draw_all_functional_patterns();
                canvas.draw_data(&data, &ec);
                canvas.apply_mask(pattern);
                canvas.into_colors()
            }
        };
        let width = version.width() as usize;
        Ok(Self {
            width,
            dark: colors
                .into_iter()
                .map(|c| c == qrcode::Color::Dark)
                .collect(),
        })
    }

    /// Modules per side.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Whether module `(x, y)` is dark.
    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.width + x]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_40_at_l_holds_exactly_decimen_default_frame() {
        assert_eq!(version_for(2953, EcLevel::L), Some(Version::Normal(40)));
        assert_eq!(version_for(2954, EcLevel::L), None);
        assert_eq!(version_for(17, EcLevel::L), Some(Version::Normal(1)));
        assert_eq!(version_for(18, EcLevel::L), Some(Version::Normal(2)));
    }

    #[test]
    fn pinned_and_best_masks_both_encode() {
        let data = [0xd1u8, 0xc3, 3, 0, 0x93, 0xe5]; // Shift-JIS-looking pairs included
        for mask in [Mask::Best, Mask::Pinned(MaskPattern::Diamonds)] {
            let s = Symbol::encode(
                &data,
                Version::Normal(2),
                &QrConfig {
                    mask,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(s.width(), 25);
        }
    }
}
