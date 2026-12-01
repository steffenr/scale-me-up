use image::RgbImage;

use crate::Rect;

/// Crop a rectangle that is already clamped to the image bounds.
pub fn crop_rgb(image: &RgbImage, rect: Rect) -> RgbImage {
    debug_assert!(rect.right() <= image.width() && rect.bottom() <= image.height());
    image::imageops::crop_imm(image, rect.x, rect.y, rect.w, rect.h).to_image()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn crop_keeps_dimensions() {
        let image = RgbImage::from_pixel(100, 80, Rgb([10, 20, 30]));
        let crop = crop_rgb(&image, Rect::new(10, 10, 50, 40));
        assert_eq!((crop.width(), crop.height()), (50, 40));
    }
}
