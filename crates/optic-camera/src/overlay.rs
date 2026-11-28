//! A preview frame: the camera image, each code outlined (green when it
//! decoded, red when it was found but didn't), and a progress bar.

use optic::{Detection, GrayImage};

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
