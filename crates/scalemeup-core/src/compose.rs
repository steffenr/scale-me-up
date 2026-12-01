use image::{imageops::FilterType, Rgb, RgbImage};

use crate::{Mask, Rect, Size};

/// Crop a rectangle that is already clamped to the image bounds.
pub fn crop_rgb(image: &RgbImage, rect: Rect) -> RgbImage {
    debug_assert!(rect.right() <= image.width() && rect.bottom() <= image.height());
    image::imageops::crop_imm(image, rect.x, rect.y, rect.w, rect.h).to_image()
}

/// Lanczos resize, used for layer patches whose scale differs from the canvas.
pub fn resize_rgb(image: &RgbImage, size: Size) -> RgbImage {
    if image.width() == size.width && image.height() == size.height {
        return image.clone();
    }
    image::imageops::resize(image, size.width, size.height, FilterType::Lanczos3)
}

/// Alpha-composite `patch` into `canvas` at a signed position using `mask`.
///
/// A signed origin lets a preview canvas cover only a region while a layer
/// patch extends past the region on any side. Pixel math is done in f32 and
/// rounded once, so the operation is deterministic across platforms.
pub fn composite_layer(
    canvas: &mut RgbImage,
    dst_x: i64,
    dst_y: i64,
    patch: &RgbImage,
    mask: &Mask,
) {
    if patch.width() != mask.width || patch.height() != mask.height {
        return;
    }
    let canvas_w = i64::from(canvas.width());
    let canvas_h = i64::from(canvas.height());
    let left = dst_x.max(0);
    let top = dst_y.max(0);
    let right = (dst_x + i64::from(patch.width())).min(canvas_w);
    let bottom = (dst_y + i64::from(patch.height())).min(canvas_h);
    if left >= right || top >= bottom {
        return;
    }
    for cy in top..bottom {
        for cx in left..right {
            let px = (cx - dst_x) as u32;
            let py = (cy - dst_y) as u32;
            let coverage = mask.get(px, py) as f32 / 255.0;
            if coverage <= 0.0 {
                continue;
            }
            let src = patch.get_pixel(px, py).0;
            let dst_px = canvas.get_pixel_mut(cx as u32, cy as u32);
            let dst_rgb = dst_px.0;
            let blend = |s: u8, d: u8| -> u8 {
                (f32::from(d) * (1.0 - coverage) + f32::from(s) * coverage)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            *dst_px = Rgb([
                blend(src[0], dst_rgb[0]),
                blend(src[1], dst_rgb[1]),
                blend(src[2], dst_rgb[2]),
            ]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_replaces_with_opaque_mask() {
        let mut canvas = RgbImage::from_pixel(10, 10, Rgb([0, 0, 0]));
        let patch = RgbImage::from_pixel(4, 4, Rgb([255, 128, 0]));
        let mask = Mask::rect(Size::new(patch.width(), patch.height()), 0, 1.0);
        composite_layer(&mut canvas, 2, 2, &patch, &mask);
        assert_eq!(*canvas.get_pixel(2, 2), Rgb([255, 128, 0]));
        assert_eq!(*canvas.get_pixel(5, 5), Rgb([255, 128, 0]));
        assert_eq!(*canvas.get_pixel(6, 6), Rgb([0, 0, 0]));
    }

    #[test]
    fn composite_clips_at_canvas_edge() {
        let mut canvas = RgbImage::from_pixel(4, 4, Rgb([0, 0, 0]));
        let patch = RgbImage::from_pixel(4, 4, Rgb([255, 255, 255]));
        let mask = Mask::rect(Size::new(patch.width(), patch.height()), 0, 1.0);
        composite_layer(&mut canvas, 2, 2, &patch, &mask);
        assert_eq!(*canvas.get_pixel(3, 3), Rgb([255, 255, 255]));
        assert_eq!(*canvas.get_pixel(0, 0), Rgb([0, 0, 0]));
    }

    #[test]
    fn composite_handles_negative_origin() {
        let mut canvas = RgbImage::from_pixel(4, 4, Rgb([0, 0, 0]));
        let patch = RgbImage::from_pixel(4, 4, Rgb([255, 255, 255]));
        let mask = Mask::rect(Size::new(patch.width(), patch.height()), 0, 1.0);
        composite_layer(&mut canvas, -2, -1, &patch, &mask);
        assert_eq!(*canvas.get_pixel(0, 0), Rgb([255, 255, 255]));
        assert_eq!(*canvas.get_pixel(1, 2), Rgb([255, 255, 255]));
        assert_eq!(*canvas.get_pixel(2, 3), Rgb([0, 0, 0]));
    }

    #[test]
    fn composite_midpoint_blends_exactly() {
        let mut canvas = RgbImage::from_pixel(8, 8, Rgb([0, 0, 0]));
        let patch = RgbImage::from_pixel(8, 8, Rgb([255, 255, 255]));
        let mask = Mask::rect(Size::new(8, 8), 0, 0.5);
        composite_layer(&mut canvas, 0, 0, &patch, &mask);
        assert_eq!(*canvas.get_pixel(4, 4), Rgb([128, 128, 128]));
    }

    #[test]
    fn crop_and_resize_keep_dimensions() {
        let image = RgbImage::from_pixel(100, 80, Rgb([10, 20, 30]));
        let crop = crop_rgb(&image, Rect::new(10, 10, 50, 40));
        assert_eq!((crop.width(), crop.height()), (50, 40));
        let resized = resize_rgb(&crop, Size::new(25, 20));
        assert_eq!((resized.width(), resized.height()), (25, 20));
    }

    #[test]
    fn full_opacity_does_not_drift() {
        let mut canvas = RgbImage::from_pixel(3, 3, Rgb([7, 9, 11]));
        let patch = RgbImage::from_pixel(3, 3, Rgb([200, 201, 202]));
        let mask = Mask::rect(Size::new(3, 3), 0, 1.0);
        composite_layer(&mut canvas, 0, 0, &patch, &mask);
        for pixel in canvas.pixels() {
            assert_eq!(pixel.0, [200, 201, 202]);
        }
    }
}
