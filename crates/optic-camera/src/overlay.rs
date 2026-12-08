//! A preview frame: the camera image, each code outlined (green when it
//! decoded, red when it was found but didn't), and a progress bar; and, with
//! [`compose`], a map of the file's blocks beside it.

use optic::{BlockMap, BlockState, Detection, GrayImage};

use crate::meter::Meter;
use crate::text::Typeface;

const GREEN: u32 = 0x0030_e060;
const RED: u32 = 0x00f0_4030;
const AMBER: u32 = 0x00f5_b800;

/// Render `img` as `0x00RRGGBB` pixels with `detections` outlined and a
/// progress bar for `progress` (have, need) along the bottom.
pub fn draw(img: &GrayImage, detections: &[Detection], progress: Option<(u64, u64)>) -> Vec<u32> {
    let (w, h) = (img.width, img.height);
    let mut px: Vec<u32> = img
        .pixels
        .iter()
        .map(|&v| u32::from(v) * 0x0001_0101)
        .collect();
    let thick = (w.max(h) / 400).max(2) as i32;
    for d in detections {
        let color = if d.payload.is_some() { GREEN } else { RED };
        for i in 0..4 {
            line(
                &mut px,
                w,
                h,
                d.corners[i],
                d.corners[(i + 1) % 4],
                thick,
                color,
            );
        }
    }
    if let Some((have, need)) = progress.filter(|&(_, n)| n > 0) {
        let bar = (h / 60).max(4);
        let filled = (w as u64 * have.min(need) / need) as usize;
        for y in h - bar..h {
            for x in 0..w {
                px[y * w + x] = if x < filled { AMBER } else { 0x0030_3030 };
            }
        }
    }
    px
}

fn line(px: &mut [u32], w: usize, h: usize, a: (i32, i32), b: (i32, i32), thick: i32, color: u32) {
    let (dx, dy) = ((b.0 - a.0).abs(), -(b.1 - a.1).abs());
    let (sx, sy) = (
        if a.0 < b.0 { 1 } else { -1 },
        if a.1 < b.1 { 1 } else { -1 },
    );
    let (mut x, mut y, mut err) = (a.0, a.1, dx + dy);
    for _ in 0..=(dx.max(-dy) as usize) {
        for oy in -thick / 2..=thick / 2 {
            for ox in -thick / 2..=thick / 2 {
                let (px_, py_) = (x + ox, y + oy);
                if px_ >= 0 && py_ >= 0 && (px_ as usize) < w && (py_ as usize) < h {
                    px[py_ as usize * w + px_ as usize] = color;
                }
            }
        }
        if x == b.0 && y == b.1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

const PANEL: u32 = 0x0018_1818;
const MISSING: u32 = 0x0034_3434;
const RECEIVED: u32 = 0x0030_c060;
const RECOVERED: u32 = 0x0040_90ff;

/// The preview of [`draw`] with a block map to its right: one cell per source
/// block (Decimen) or source symbol (luminifer), in file order, row by row.
/// Green arrived directly, blue was recovered from repair frames, grey is
/// still missing. Returns `(width, height, pixels)`.
pub fn compose(
    img: &GrayImage,
    detections: &[Detection],
    meters: &[Meter],
    progress: Option<(u64, u64)>,
    blocks: Option<&BlockMap>,
    fonts: &Typeface,
) -> (usize, usize, Vec<u32>) {
    let mut left = draw(img, detections, progress);
    let (w, h) = (img.width, img.height);
    label_meters(&mut left, w, h, detections, meters, fonts);
    let pw = h * 3 / 4;
    let cw = w + pw;
    let mut px = vec![PANEL; cw * h];
    for y in 0..h {
        px[y * cw..y * cw + w].copy_from_slice(&left[y * w..(y + 1) * w]);
    }
    if let Some(map) = blocks.filter(|m| !m.states.is_empty()) {
        let margin = (h / 40).max(4);
        let (aw, ah) = (pw - 2 * margin, h - 2 * margin);
        let (side, cols) = grid(map.states.len(), aw, ah);
        let gap = usize::from(side >= 5);
        for (i, s) in map.states.iter().enumerate() {
            let (cx, cy) = (w + margin + (i % cols) * side, margin + (i / cols) * side);
            let color = match s {
                BlockState::Missing => MISSING,
                BlockState::Received => RECEIVED,
                BlockState::Recovered => RECOVERED,
            };
            for y in cy..cy + side - gap {
                px[y * cw + cx..y * cw + cx + side - gap].fill(color);
            }
        }
    }
    (cw, h, px)
}

/// The largest square cell side, and the columns, that fit `n` cells in
/// `w` by `h` pixels.
fn grid(n: usize, w: usize, h: usize) -> (usize, usize) {
    let mut side = (((w * h) as f64 / n.max(1) as f64).sqrt() as usize + 1)
        .min(w)
        .min(h);
    loop {
        let cols = (w / side.max(1)).max(1);
        if side <= 1 || n.div_ceil(cols) * side <= h {
            return (side.max(1), cols);
        }
        side -= 1;
    }
}

/// Add a status strip under a canvas: `lines` in the body font (monospace,
/// so fixed-width fields stay put as values change). Returns the taller
/// canvas.
pub fn with_status(
    w: usize,
    h: usize,
    mut px: Vec<u32>,
    lines: &[String],
    fonts: &Typeface,
) -> (usize, usize, Vec<u32>) {
    // As large as fits the width, but no larger than a comfortable 1/30 of the height.
    let mut size = (h as f32 / 30.0).max(11.0);
    while size > 9.0
        && lines
            .iter()
            .any(|l| fonts.measure(l, size, false) > w as f32 * 0.97)
    {
        size -= 0.5;
    }
    let line_h = size * 1.45;
    let pad = size * 0.6;
    let strip = (line_h * lines.len() as f32 + 2.0 * pad).ceil() as usize;
    px.resize(w * (h + strip), 0x0012_1212);
    let h2 = h + strip;
    for (i, line) in lines.iter().enumerate() {
        let baseline = h as f32 + pad + line_h * (i as f32 + 1.0) - size * 0.4;
        let color = if i == 0 { AMBER } else { TEXT };
        fonts.draw(&mut px, w, h2, pad, baseline, size, color, line, false);
    }
    (w, h2, px)
}

/// The camera frame with codes outlined and their meters labelled, without
/// the progress bar or block map: what the frame snitch saves.
pub fn annotate(
    img: &GrayImage,
    detections: &[Detection],
    meters: &[Meter],
    fonts: &Typeface,
) -> Vec<u32> {
    let mut px = draw(img, detections, None);
    label_meters(&mut px, img.width, img.height, detections, meters, fonts);
    px
}

/// Above each code, its meter: dark and light levels, and how much of it is
/// clipped to white. Amber when more than 5% is clipped or crushed.
fn label_meters(
    px: &mut [u32],
    w: usize,
    h: usize,
    detections: &[Detection],
    meters: &[Meter],
    fonts: &Typeface,
) {
    let size = (h as f32 / 36.0).max(11.0);
    for (d, m) in detections.iter().zip(meters) {
        let x = d.corners.iter().map(|c| c.0).min().unwrap_or(0).max(0) as f32;
        let top = d.corners.iter().map(|c| c.1).min().unwrap_or(0) as f32;
        let y = (top - size * 0.5).max(size * 1.2);
        let s = format!(
            "dark {:.0}  light {:.0}  clip {:.0}%  crush {:.0}%",
            m.dark,
            m.light,
            m.clipped * 100.0,
            m.crushed * 100.0
        );
        let warn = m.clipped > 0.05 || m.crushed > 0.05;
        let color = if warn {
            AMBER
        } else if d.payload.is_some() {
            GREEN
        } else {
            RED
        };
        let tw = fonts.measure(&s, size, false);
        let (bx0, by0) = (x.max(0.0) as usize, (y - size * 1.1).max(0.0) as usize);
        for yy in by0..((y + size * 0.35) as usize).min(h) {
            for xx in bx0..((x + tw + size * 0.4) as usize).min(w) {
                px[yy * w + xx] = 0x0010_1010;
            }
        }
        fonts.draw(px, w, h, x + size * 0.2, y, size, color, &s, false);
    }
}

/// White, for card text.
pub const TEXT: u32 = 0x00f0_ebe1;
/// Amber, for card headings.
pub const HEADING: u32 = AMBER;
/// Green, for good news on a card.
pub const GOOD: u32 = RECEIVED;
/// Red, for bad news on a card.
pub const BAD: u32 = RED;

fn glyph(c: char) -> [u8; 8] {
    use font8x8::UnicodeFonts;
    font8x8::BASIC_FONTS
        .get(c)
        .or_else(|| font8x8::LATIN_FONTS.get(c))
        .or_else(|| font8x8::BASIC_FONTS.get('?'))
        .unwrap_or([0; 8])
}

/// Draw `s` with its top-left corner at `(x, y)`, each font pixel `scale`
/// pixels square. Characters outside the canvas are clipped.
#[allow(clippy::too_many_arguments)]
pub fn text(
    px: &mut [u32],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    scale: usize,
    color: u32,
    s: &str,
) {
    for (i, c) in s.chars().enumerate() {
        let gx = x + i * 8 * scale;
        for (row, bits) in glyph(c).iter().enumerate() {
            for col in 0..8 {
                if bits >> col & 1 == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let (px_, py_) = (gx + col * scale + dx, y + row * scale + dy);
                        if px_ < w && py_ < h {
                            px[py_ * w + px_] = color;
                        }
                    }
                }
            }
        }
    }
}

/// A card over a dimmed frame: `lines` of `(text, colour)`, centred on the
/// canvas, sized to fit. The first line is a heading.
pub fn card(
    w: usize,
    h: usize,
    mut px: Vec<u32>,
    lines: &[(String, u32)],
    fonts: &crate::text::Typeface,
) -> Vec<u32> {
    for p in &mut px {
        let (r, g, b) = (*p >> 16 & 0xff, *p >> 8 & 0xff, *p & 0xff);
        *p = ((r / 4) << 16) | ((g / 4) << 8) | (b / 4);
    }
    if lines.is_empty() {
        return px;
    }
    // Size the text so the widest line fills at most 80% of the width and
    // all lines at most 80% of the height.
    let heading_scale = 1.4;
    let line_height = 1.5;
    let widest = |size: f32| {
        lines
            .iter()
            .enumerate()
            .map(|(i, (s, _))| {
                let hd = i == 0;
                fonts.measure(s, if hd { size * heading_scale } else { size }, hd)
            })
            .fold(0.0, f32::max)
    };
    let tall = |size: f32| size * line_height * (lines.len() as f32 - 1.0 + heading_scale);
    let mut size = 40.0;
    while size > 9.0 && (widest(size) > w as f32 * 0.8 || tall(size) > h as f32 * 0.8) {
        size -= 1.0;
    }
    let (tw, th) = (widest(size), tall(size));
    let (x0, y0) = ((w as f32 - tw) / 2.0, (h as f32 - th) / 2.0);
    let pad = size * 1.2;
    let (bx0, by0) = ((x0 - pad).max(0.0) as usize, (y0 - pad).max(0.0) as usize);
    let (bx1, by1) = (
        ((x0 + tw + pad) as usize).min(w),
        ((y0 + th + pad) as usize).min(h),
    );
    for y in by0..by1 {
        for x in bx0..bx1 {
            px[y * w + x] = 0x0012_1212;
        }
    }
    // An amber rule under the heading, as in the report's style.
    let mut y = y0;
    for (i, (s, color)) in lines.iter().enumerate() {
        let hd = i == 0;
        let sz = if hd { size * heading_scale } else { size };
        y += sz * line_height;
        fonts.draw(&mut px, w, h, x0, y - sz * 0.45, sz, *color, s, hd);
        if hd {
            let ry = (y - sz * 0.15) as usize;
            for yy in ry..(ry + (size / 8.0).max(2.0) as usize).min(h) {
                for x in x0 as usize..((x0 + tw) as usize).min(w) {
                    px[yy * w + x] = AMBER;
                }
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_fits() {
        for n in [1, 7, 101, 616, 11_445, 65_535] {
            let (side, cols) = grid(n, 500, 680);
            assert!(
                side == 1 || (cols * side <= 500 && n.div_ceil(cols) * side <= 680),
                "n={n}"
            );
        }
        assert_eq!(grid(1, 500, 680).0, 500);
    }

    #[test]
    fn text_draws_and_clips() {
        let (w, h) = (40, 10);
        let mut px = vec![0u32; w * h];
        text(&mut px, w, h, 0, 0, 1, 7, "HI");
        assert!(px.contains(&7));
        text(&mut px, w, h, 35, 5, 3, 9, "clipped"); // must not panic
        let out = card(
            w,
            h,
            vec![0x00ff_ffff; w * h],
            &[("ok".into(), 5)],
            &crate::text::Typeface::bitmap(),
        );
        assert!(out.contains(&5) && out.iter().all(|&p| p != 0x00ff_ffff));
    }
}
