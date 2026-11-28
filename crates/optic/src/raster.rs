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

/// A QR code found in an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detection {
    /// The code's four corners in image pixels, in rqrr's order (top-left,
    /// top-right, bottom-right, bottom-left of the symbol).
    pub corners: [(i32, i32); 4],
    /// Its payload, or `None` if it was found but did not decode.
    pub payload: Option<Vec<u8>>,
}

/// Every grid rqrr finds in a region, with corners in whole-image coordinates.
fn detect_region(
    width: usize,
    luma: &[u8],
    x0: usize,
    y0: usize,
    w: usize,
    h: usize,
) -> Vec<Detection> {
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| luma[(y0 + y) * width + x0 + x]);
    prepared
        .detect_grids()
        .into_iter()
        .map(|grid| {
            let mut out = Vec::new();
            let payload = grid.decode_to(&mut out).is_ok().then_some(out);
            let corners = grid.bounds.map(|p| (p.x + x0 as i32, p.y + y0 as i32));
            Detection { corners, payload }
        })
        .collect()
}

/// Retry a grid that was found but didn't decode: crop it with a margin,
/// enlarge the crop 2× with bilinear smoothing, and detect again. rqrr reads
/// soft-edged modules of 3 to 4 pixels (a camera's) noticeably better when
/// they are twice as large.
fn retry_enlarged(width: usize, height: usize, luma: &[u8], d: &Detection) -> Option<Vec<u8>> {
    let (xs, ys) = (d.corners.map(|c| c.0), d.corners.map(|c| c.1));
    let (x0, x1) = (*xs.iter().min()?, *xs.iter().max()?);
    let (y0, y1) = (*ys.iter().min()?, *ys.iter().max()?);
    let m = ((x1 - x0).max(y1 - y0) / 8).max(8);
    let x0 = (x0 - m).clamp(0, width as i32 - 1) as usize;
    let y0 = (y0 - m).clamp(0, height as i32 - 1) as usize;
    let x1 = ((x1 + m).max(0) as usize).min(width - 1);
    let y1 = ((y1 + m).max(0) as usize).min(height - 1);
    let (w, h) = ((x1.checked_sub(x0)?) * 2, (y1.checked_sub(y0)?) * 2);
    if w < 42 || h < 42 || w * h > 4096 * 4096 {
        return None;
    }
    let at = |x: usize, y: usize| f32::from(luma[y.min(height - 1) * width + x.min(width - 1)]);
    let mut big = vec![0u8; w * h];
    for y in 0..h {
        let fy = y0 as f32 + y as f32 / 2.0;
        let (iy, ay) = (fy as usize, fy.fract());
        for x in 0..w {
            let fx = x0 as f32 + x as f32 / 2.0;
            let (ix, ax) = (fx as usize, fx.fract());
            let v = at(ix, iy) * (1.0 - ax) * (1.0 - ay)
                + at(ix + 1, iy) * ax * (1.0 - ay)
                + at(ix, iy + 1) * (1.0 - ax) * ay
                + at(ix + 1, iy + 1) * ax * ay;
            big[y * w + x] = v as u8;
        }
    }
    detect_region(w, &big, 0, 0, w, h)
        .into_iter()
        .find_map(|d| d.payload)
}

/// Every QR code rqrr can find in a greyscale image, decoded or not.
///
/// A grid that is found but doesn't decode is retried once, enlarged 2×
/// (see `retry_enlarged`); this recovers some codes a camera sees at 3 to 6
/// pixels per module.
///
/// With several codes in view, rqrr sometimes groups finder patterns from
/// neighbouring codes into one false grid, and then misses a real code. So
/// when any grid fails, the image is scanned again in overlapping 2×2 and
/// 3×3 crops, and codes with new payloads are added. Frames without a failure
/// cost one pass.
pub fn detect(width: usize, height: usize, luma: &[u8]) -> Vec<Detection> {
    assert_eq!(luma.len(), width * height);
    let mut found = detect_region(width, luma, 0, 0, width, height);
    for d in found.iter_mut().filter(|d| d.payload.is_none()) {
        d.payload = retry_enlarged(width, height, luma, d);
    }
    if found.iter().all(|d| d.payload.is_some()) {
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
                for d in detect_region(width, luma, x0, y0, x1 - x0, y1 - y0) {
                    let new = d
                        .payload
                        .as_ref()
                        .is_some_and(|p| !found.iter().any(|f| f.payload.as_ref() == Some(p)));
                    if new {
                        found.push(d);
                    }
                }
            }
        }
    }
    found
}

/// Every QR payload rqrr can read in a greyscale image (see [`detect`]).
/// Codes that are found but fail to decode are skipped silently, as a camera
/// frame with a half-visible code would be.
pub fn scan(width: usize, height: usize, luma: &[u8]) -> Vec<Vec<u8>> {
    detect(width, height, luma)
        .into_iter()
        .filter_map(|d| d.payload)
        .collect()
}

/// [`scan`] for a [`GrayImage`].
pub fn scan_image(img: &GrayImage) -> Vec<Vec<u8>> {
    scan(img.width, img.height, &img.pixels)
}
