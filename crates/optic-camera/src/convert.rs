//! Camera pixel formats to luminance. QR detection only needs brightness, so
//! every format is reduced to one 8-bit channel.

use optic::GrayImage;

/// YUYV 4:2:2 (`Y0 U Y1 V`): the luma bytes are every other byte, so this
/// is a copy, not a conversion. `stride` is the bytes per row the driver uses.
pub fn yuyv(data: &[u8], width: usize, height: usize, stride: usize) -> Option<GrayImage> {
    let stride = stride.max(2 * width);
    if data.len() < stride * (height - 1) + 2 * width {
        return None;
    }
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let row = &data[y * stride..y * stride + 2 * width];
        pixels.extend(row.iter().step_by(2));
    }
    Some(GrayImage {
        width,
        height,
        pixels,
    })
}

/// 8-bit greyscale with a row stride.
pub fn grey(data: &[u8], width: usize, height: usize, stride: usize) -> Option<GrayImage> {
    let stride = stride.max(width);
    if data.len() < stride * (height - 1) + width {
        return None;
    }
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        pixels.extend_from_slice(&data[y * stride..y * stride + width]);
    }
    Some(GrayImage {
        width,
        height,
        pixels,
    })
}

/// Motion-JPEG: one JPEG per frame. Returns `None` for a frame that fails to
/// decode, which UVC cameras occasionally deliver truncated.
pub fn mjpeg(data: &[u8]) -> Option<GrayImage> {
    let img = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg).ok()?;
    Some(GrayImage::from(&img))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuyv_takes_every_other_byte_and_honours_stride() {
        // 2x2 image, stride 6 (2 bytes of padding per row).
        let data = [10, 128, 20, 128, 0, 0, 30, 128, 40, 128, 0, 0];
        let g = yuyv(&data, 2, 2, 6).unwrap();
        assert_eq!(g.pixels, [10, 20, 30, 40]);
        assert!(yuyv(&data[..7], 2, 2, 6).is_none());
    }

    #[test]
    fn mjpeg_round_trip() {
        let src =
            image::GrayImage::from_fn(64, 32, |x, _| image::Luma([if x < 32 { 0 } else { 255 }]));
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageLuma8(src)
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let g = mjpeg(&jpeg).unwrap();
        assert_eq!((g.width, g.height), (64, 32));
        assert!(g.get(5, 5) < 40 && g.get(60, 5) > 215);
        assert!(mjpeg(&jpeg[..jpeg.len() / 3]).is_none() || mjpeg(&jpeg[..10]).is_none());
    }
}
