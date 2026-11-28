//! Anti-aliased text from the system's own fonts, for the stats card.
//!
//! Fonts are found among the installed system fonts with `fontdb` and
//! rasterised with `fontdue`, so nothing is bundled. Body text prefers a
//! monospace face, so columns of numbers line up; headings prefer a sans.
//! If no suitable font is installed, text falls back to the 8×8 bitmap font.

use fontdue::{Font, FontSettings};

/// Monospace faces to try for body text, best first.
const MONO: &[&str] = &[
    "IBM Plex Mono",
    "JetBrains Mono",
    "Fira Mono",
    "DejaVu Sans Mono",
    "Ubuntu Mono",
    "Liberation Mono",
];
/// Faces to try for headings, best first.
const SANS: &[&str] = &[
    "Space Grotesk",
    "IBM Plex Sans",
    "Inter",
    "Ubuntu",
    "DejaVu Sans",
    "Liberation Sans",
];

/// The fonts the card is drawn with.
pub struct Typeface {
    body: Option<Font>,
    heading: Option<Font>,
}

fn load(
    db: &fontdb::Database,
    names: &[&str],
    fallback: fontdb::Family,
    weight: u16,
) -> Option<Font> {
    let families: Vec<fontdb::Family> = names
        .iter()
        .map(|n| fontdb::Family::Name(n))
        .chain([fallback])
        .collect();
    let query = fontdb::Query {
        families: &families,
        weight: fontdb::Weight(weight),
        ..fontdb::Query::default()
    };
    let id = db.query(&query)?;
    db.with_face_data(id, |data, index| {
        Font::from_bytes(
            data,
            FontSettings {
                collection_index: index,
                ..FontSettings::default()
            },
        )
        .ok()
    })?
}

impl Typeface {
    /// Find fonts among the installed system fonts. This scans the font
    /// directories once, which takes a moment; do it once and keep the result.
    pub fn system() -> Self {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        Self {
            body: load(&db, MONO, fontdb::Family::Monospace, 400),
            heading: load(&db, SANS, fontdb::Family::SansSerif, 700),
        }
    }

    /// No fonts: everything uses the bitmap fallback.
    pub fn bitmap() -> Self {
        Self {
            body: None,
            heading: None,
        }
    }

    /// Whether real fonts were found.
    pub fn is_vector(&self) -> bool {
        self.body.is_some()
    }

    fn font(&self, heading: bool) -> Option<&Font> {
        if heading {
            self.heading.as_ref().or(self.body.as_ref())
        } else {
            self.body.as_ref()
        }
    }

    /// Width of `s` in pixels at `size`.
    pub fn measure(&self, s: &str, size: f32, heading: bool) -> f32 {
        match self.font(heading) {
            Some(f) => s.chars().map(|c| f.metrics(c, size).advance_width).sum(),
            None => (s.chars().count() * 8 * bitmap_scale(size)) as f32,
        }
    }

    /// Draw `s` with its baseline at `y` and its left edge at `x`, blending
    /// `color` into `px` by each pixel's coverage.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        px: &mut [u32],
        w: usize,
        h: usize,
        x: f32,
        y: f32,
        size: f32,
        color: u32,
        s: &str,
        heading: bool,
    ) {
        let Some(font) = self.font(heading) else {
            let scale = bitmap_scale(size);
            let top = (y - (7 * scale) as f32).max(0.0) as usize;
            crate::overlay::text(px, w, h, x.max(0.0) as usize, top, scale, color, s);
            return;
        };
        let mut pen = x;
        for c in s.chars() {
            let (m, coverage) = font.rasterize(c, size);
            let gx = pen.round() as i32 + m.xmin;
            let gy = y.round() as i32 - m.ymin - m.height as i32;
            for row in 0..m.height {
                for col in 0..m.width {
                    let a = u32::from(coverage[row * m.width + col]);
                    let (px_, py_) = (gx + col as i32, gy + row as i32);
                    if a == 0 || px_ < 0 || py_ < 0 || px_ as usize >= w || py_ as usize >= h {
                        continue;
                    }
                    let p = &mut px[py_ as usize * w + px_ as usize];
                    *p = blend(*p, color, a);
                }
            }
            pen += m.advance_width;
        }
    }
}

fn bitmap_scale(size: f32) -> usize {
    ((size / 10.0).round() as usize).max(1)
}

/// `fg` over `bg` with coverage `a` out of 255.
fn blend(bg: u32, fg: u32, a: u32) -> u32 {
    let mix = |shift: u32| {
        let (b, f) = ((bg >> shift) & 0xff, (fg >> shift) & 0xff);
        ((f * a + b * (255 - a)) / 255) << shift
    };
    mix(16) | mix(8) | mix(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_endpoints() {
        assert_eq!(blend(0x0000_0000, 0x00ff_8040, 255), 0x00ff_8040);
        assert_eq!(blend(0x0012_3456, 0x00ff_ffff, 0), 0x0012_3456);
    }

    #[test]
    fn bitmap_fallback_draws() {
        let t = Typeface::bitmap();
        let (w, h) = (200, 40);
        let mut px = vec![0; w * h];
        t.draw(&mut px, w, h, 2.0, 30.0, 20.0, 7, "ok", false);
        assert!(px.contains(&7));
        assert_eq!(t.measure("ok", 20.0, false), 32.0);
    }

    #[test]
    fn system_fonts_draw_smooth_text_when_installed() {
        let t = Typeface::system();
        if !t.is_vector() {
            eprintln!("no system fonts; skipped");
            return;
        }
        let (w, h) = (400, 60);
        let mut px = vec![0; w * h];
        t.draw(
            &mut px,
            w,
            h,
            4.0,
            44.0,
            32.0,
            0x00ff_ffff,
            "Transfer 616/616",
            false,
        );
        // Anti-aliasing leaves intermediate greys, not just on and off.
        let greys = px.iter().filter(|&&p| p != 0 && p != 0x00ff_ffff).count();
        assert!(greys > 50, "{greys}");
        assert!(t.measure("abc", 32.0, false) > 30.0);
    }
}
