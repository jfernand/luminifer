//! Conversions to and from the `image` crate.

use crate::raster::GrayImage;

impl From<GrayImage> for image::GrayImage {
    fn from(g: GrayImage) -> Self {
        image::GrayImage::from_raw(g.width as u32, g.height as u32, g.pixels)
            .expect("buffer matches dimensions")
    }
}

impl From<&image::DynamicImage> for GrayImage {
    fn from(img: &image::DynamicImage) -> Self {
        let luma = img.to_luma8();
        Self {
            width: luma.width() as usize,
            height: luma.height() as usize,
            pixels: luma.into_raw(),
        }
    }
}
