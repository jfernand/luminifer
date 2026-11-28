//! Photometry of a detected code: how its dark and light modules came out in
//! the camera image. This is what tells overexposure (light modules clipped
//! at white, bleeding into dark ones), underexposure (both crushed toward
//! black) and blur (low contrast) apart.

use optic::{Detection, GrayImage};

/// Pixels at or above this count as clipped (blown out).
pub const CLIP: u8 = 250;
/// Pixels at or below this count as crushed.
pub const CRUSH: u8 = 5;

/// Levels inside one code.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Meter {
    /// Mean level of the darker class (dark modules), 0–255.
    pub dark: f32,
    /// Mean level of the lighter class (light modules), 0–255.
    pub light: f32,
    /// Fraction of the code's pixels at or above [`CLIP`].
    pub clipped: f32,
    /// Fraction of the code's pixels at or below [`CRUSH`].
    pub crushed: f32,
    /// Pixels measured.
    pub pixels: u32,
}

impl Meter {
    /// Light minus dark: what the scanner has to separate modules with.
    pub fn contrast(&self) -> f32 {
        self.light - self.dark
    }
}

/// Mean level of the whole frame.
pub fn frame_mean(img: &GrayImage) -> f32 {
    let step = 7; // a sparse sample is plenty for a mean
    let (sum, n) = img
        .pixels
        .iter()
        .step_by(step)
        .fold((0u64, 0u64), |(s, n), &v| (s + u64::from(v), n + 1));
    sum as f32 / n.max(1) as f32
}

/// Measure the pixels inside `d`'s quadrilateral. The two classes are split
/// with Otsu's threshold, the level that best separates the histogram in two.
pub fn meter(img: &GrayImage, d: &Detection) -> Meter {
    let c = d.corners;
    let xs = c.map(|p| p.0);
    let ys = c.map(|p| p.1);
    let x0 = xs.iter().copied().min().unwrap_or(0).max(0) as usize;
    let x1 =
        (xs.iter().copied().max().unwrap_or(0).max(0) as usize).min(img.width.saturating_sub(1));
    let y0 = ys.iter().copied().min().unwrap_or(0).max(0) as usize;
    let y1 =
        (ys.iter().copied().max().unwrap_or(0).max(0) as usize).min(img.height.saturating_sub(1));
    let mut hist = [0u32; 256];
    let mut n = 0u32;
    // Sample every other pixel inside the (convex) quad.
    for y in (y0..=y1).step_by(2) {
        for x in (x0..=x1).step_by(2) {
            if inside(&c, x as i32, y as i32) {
                hist[usize::from(img.get(x, y))] += 1;
                n += 1;
            }
        }
    }
    if n == 0 {
        return Meter::default();
    }
    let t = otsu(&hist, n);
    let class = |r: std::ops::Range<usize>| {
        let (s, k) = r.fold((0u64, 0u64), |(s, k), v| {
            (s + v as u64 * u64::from(hist[v]), k + u64::from(hist[v]))
        });
        if k == 0 {
            None
        } else {
            Some(s as f32 / k as f32)
        }
    };
    let dark = class(0..t + 1).unwrap_or(0.0);
    let light = class(t + 1..256).unwrap_or(dark);
    let count =
        |r: std::ops::RangeInclusive<usize>| r.map(|v| hist[v]).sum::<u32>() as f32 / n as f32;
    Meter {
        dark,
        light,
        clipped: count(usize::from(CLIP)..=255),
        crushed: count(0..=usize::from(CRUSH)),
        pixels: n,
    }
}

/// Whether `(x, y)` is inside the convex quad `c` (either winding).
fn inside(c: &[(i32, i32); 4], x: i32, y: i32) -> bool {
    let mut sign = 0i64;
    for i in 0..4 {
        let (a, b) = (c[i], c[(i + 1) % 4]);
        let cross =
            i64::from(b.0 - a.0) * i64::from(y - a.1) - i64::from(b.1 - a.1) * i64::from(x - a.0);
        if cross != 0 {
            if sign == 0 {
                sign = cross.signum();
            } else if cross.signum() != sign {
                return false;
            }
        }
    }
    true
}

/// Otsu's threshold: the level `t` maximising between-class variance of
/// `[0, t]` and `[t+1, 255]`.
fn otsu(hist: &[u32; 256], n: u32) -> usize {
    let total: f64 = hist
        .iter()
        .enumerate()
        .map(|(v, &h)| v as f64 * f64::from(h))
        .sum();
    let (mut w0, mut sum0, mut best, mut best_t) = (0.0f64, 0.0f64, -1.0f64, 127usize);
    for (t, &h) in hist.iter().enumerate() {
        w0 += f64::from(h);
        sum0 += t as f64 * f64::from(h);
        let w1 = f64::from(n) - w0;
        if w0 == 0.0 || w1 == 0.0 {
            continue;
        }
        let (m0, m1) = (sum0 / w0, (total - sum0) / w1);
        let between = w0 * w1 * (m0 - m1) * (m0 - m1);
        if between > best {
            best = between;
            best_t = t;
        }
    }
    best_t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(dark: u8, light: u8) -> GrayImage {
        let (w, h) = (100, 100);
        let pixels = (0..w * h)
            .map(|i| {
                if (i % w / 10 + i / w / 10) % 2 == 0 {
                    dark
                } else {
                    light
                }
            })
            .collect();
        GrayImage {
            width: w,
            height: h,
            pixels,
        }
    }

    fn whole(img: &GrayImage) -> Detection {
        let (w, h) = (img.width as i32 - 1, img.height as i32 - 1);
        Detection {
            corners: [(0, 0), (w, 0), (w, h), (0, h)],
            payload: None,
        }
    }

    #[test]
    fn separates_dark_and_light() {
        let img = checker(40, 200);
        let m = meter(&img, &whole(&img));
        assert!(
            (m.dark - 40.0).abs() < 0.5 && (m.light - 200.0).abs() < 0.5,
            "{m:?}"
        );
        assert_eq!((m.clipped, m.crushed), (0.0, 0.0));
        assert!((m.contrast() - 160.0).abs() < 1.0);
    }

    #[test]
    fn reports_clipping_and_crushing() {
        let img = checker(0, 255);
        let m = meter(&img, &whole(&img));
        assert!(
            (m.clipped - 0.5).abs() < 0.05 && (m.crushed - 0.5).abs() < 0.05,
            "{m:?}"
        );
    }

    #[test]
    fn only_counts_pixels_inside_the_quad() {
        let mut img = checker(40, 200);
        // A diamond: corners at the edge midpoints, covering about half the image.
        let d = Detection {
            corners: [(50, 0), (99, 50), (50, 99), (0, 50)],
            payload: None,
        };
        let full = meter(&img, &whole(&img)).pixels;
        let diamond = meter(&img, &d).pixels;
        assert!(
            (diamond as f32 / full as f32 - 0.5).abs() < 0.05,
            "{diamond} of {full}"
        );
        img.pixels[0] = 255; // a corner pixel outside the diamond
        assert_eq!(meter(&img, &d).clipped, 0.0);
        assert!(frame_mean(&img) > 100.0);
    }
}
