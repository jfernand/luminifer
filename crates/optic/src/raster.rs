//! Symbols to pixels, and pixels back to QR payloads.

use crate::qr::Symbol;

/// An 8-bit greyscale image, row-major, 0 = black.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrayImage {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// `width * height` luminance values.
    pub pixels: Vec<u8>,
}

impl GrayImage {
    /// A white image.
    pub fn white(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![255; width * height],
        }
    }

    /// Luminance at `(x, y)`.
    pub fn get(&self, x: usize, y: usize) -> u8 {
        self.pixels[y * self.width + x]
    }
}

/// How symbols are laid out on a canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Pixels per module.
    pub module_px: usize,
    /// Quiet zone around each symbol, in modules. The QR specification asks for 4.
    pub quiet_modules: usize,
    /// Symbols per row of the grid; rows follow as needed.
    pub columns: usize,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            module_px: 4,
            quiet_modules: 4,
            columns: 1,
        }
    }
}

impl Layout {
    /// Side of one grid cell in pixels, for symbols `width` modules wide.
    pub fn cell_px(&self, width: usize) -> usize {
        (width + 2 * self.quiet_modules) * self.module_px
    }

    /// Canvas size for `n` symbols of `width` modules.
    pub fn canvas_px(&self, n: usize, width: usize) -> (usize, usize) {
        let cols = self.columns.clamp(1, n.max(1));
        let rows = n.div_ceil(cols).max(1);
        (cols * self.cell_px(width), rows * self.cell_px(width))
    }
}

/// Draw `symbols`, which must all have the same width, in a grid. Upstream's
/// grid mode does the same: each cell is an ordinary frame, so the receiver
/// needs no notion of layout.
pub fn render(symbols: &[Symbol], layout: &Layout) -> GrayImage {
    let width = symbols.first().map_or(21, Symbol::width);
    assert!(
        symbols.iter().all(|s| s.width() == width),
        "all symbols in one image must share a version"
    );
    let (w, h) = layout.canvas_px(symbols.len(), width);
    let mut img = GrayImage::white(w, h);
    let cols = layout.columns.clamp(1, symbols.len().max(1));
    let cell = layout.cell_px(width);
    let px = layout.module_px;
    for (i, s) in symbols.iter().enumerate() {
        let ox = (i % cols) * cell + layout.quiet_modules * px;
        let oy = (i / cols) * cell + layout.quiet_modules * px;
        for my in 0..width {
            for mx in 0..width {
                if s.is_dark(mx, my) {
                    for y in oy + my * px..oy + (my + 1) * px {
                        img.pixels[y * w + ox + mx * px..y * w + ox + (mx + 1) * px].fill(0);
                    }
                }
            }
        }
    }
    img
}

/// Decode every grid rqrr finds in a region; returns the payloads and how
/// many grids failed.
fn scan_region(
    width: usize,
    luma: &[u8],
    x0: usize,
    y0: usize,
    w: usize,
    h: usize,
) -> (Vec<Vec<u8>>, usize) {
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| luma[(y0 + y) * width + x0 + x]);
    let mut failed = 0;
    let found = prepared
        .detect_grids()
        .into_iter()
        .filter_map(|grid| {
            let mut out = Vec::new();
            let ok = grid.decode_to(&mut out).is_ok();
            failed += usize::from(!ok);
            ok.then_some(out)
        })
        .collect();
    (found, failed)
}

/// Every QR payload `rqrr` can read in a greyscale image. Codes that are
/// found but fail to decode are skipped silently, as a camera frame with a
/// half-visible code would be.
///
/// With several codes in view, rqrr sometimes groups finder patterns from
/// neighbouring codes into one false grid, and then misses a real code. So
/// when any grid fails, the image is scanned again in overlapping 2×2 and
/// 3×3 crops, and new payloads are added. Frames without a failure cost one
/// pass.
pub fn scan(width: usize, height: usize, luma: &[u8]) -> Vec<Vec<u8>> {
    assert_eq!(luma.len(), width * height);
    let (mut found, failed) = scan_region(width, luma, 0, 0, width, height);
    if failed == 0 {
        return found;
    }
    for n in [2, 3] {
        let (cw, ch) = (width / n, height / n);
        let (mx, my) = (cw / 4, ch / 4);
        for j in 0..n {
            for i in 0..n {
                let x0 = (i * cw).saturating_sub(mx);
                let y0 = (j * ch).saturating_sub(my);
                let x1 = ((i + 1) * cw + mx).min(width);
                let y1 = ((j + 1) * ch + my).min(height);
                for p in scan_region(width, luma, x0, y0, x1 - x0, y1 - y0).0 {
                    if !found.contains(&p) {
                        found.push(p);
                    }
                }
            }
        }
    }
    found
}

/// [`scan`] for a [`GrayImage`].
pub fn scan_image(img: &GrayImage) -> Vec<Vec<u8>> {
    scan(img.width, img.height, &img.pixels)
}
