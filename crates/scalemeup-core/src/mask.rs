use crate::{Rect, Size};

/// An 8-bit coverage mask for one rectangular layer patch.
///
/// Masks are generated in output pixels and only exist for the layer's own
/// patch, so a 10k × 3k canvas never allocates a full-canvas mask per layer.
#[derive(Clone, Debug)]
pub struct Mask {
    pub width: u32,
    pub height: u32,
    data: Vec<u8>,
}

impl Mask {
    pub fn filled(size: Size) -> Self {
        let len = (size.width as usize) * (size.height as usize);
        Self {
            width: size.width,
            height: size.height,
            data: vec![255; len],
        }
    }

    /// Rectangular mask with a smooth feather (in pixels) and an opacity.
    ///
    /// The outermost pixel is fully transparent so a feathered layer never
    /// produces a hard cut. With `feather == 0` the mask is a hard rectangle;
    /// opacity is the only blend.
    pub fn rect(size: Size, feather: u32, opacity: f32) -> Self {
        let opacity = opacity.clamp(0.0, 1.0);
        let mut data = vec![0u8; (size.width as usize) * (size.height as usize)];
        if size.width == 0 || size.height == 0 {
            return Self {
                width: size.width,
                height: size.height,
                data,
            };
        }
        let feather = feather as f32;
        let last_x = size.width.saturating_sub(1) as f32;
        let last_y = size.height.saturating_sub(1) as f32;
        for y in 0..size.height {
            for x in 0..size.width {
                let coverage = if feather <= 0.0 {
                    1.0
                } else {
                    let dx = (x as f32).min(last_x - x as f32);
                    let dy = (y as f32).min(last_y - y as f32);
                    let distance = dx.min(dy);
                    smoothstep(distance / feather)
                };
                let value = (coverage * opacity * 255.0).round().clamp(0.0, 255.0) as u8;
                data[(y as usize) * (size.width as usize) + x as usize] = value;
            }
        }
        Self {
            width: size.width,
            height: size.height,
            data,
        }
    }

    pub fn get(&self, x: u32, y: u32) -> u8 {
        if x >= self.width || y >= self.height {
            return 0;
        }
        self.data[(y as usize) * (self.width as usize) + x as usize]
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    pub fn size(&self) -> Size {
        Size::new(self.width, self.height)
    }
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A layer rectangle in output space, used by the compositor.
#[derive(Clone, Copy, Debug)]
pub struct MaskRect {
    pub rect: Rect,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_mask_is_full_inside() {
        let mask = Mask::rect(Size::new(8, 6), 0, 1.0);
        assert_eq!(mask.get(0, 0), 255);
        assert_eq!(mask.get(7, 5), 255);
        assert_eq!(mask.get(8, 5), 0);
    }

    #[test]
    fn feather_fades_to_the_edge() {
        let mask = Mask::rect(Size::new(64, 64), 16, 1.0);
        assert!((mask.get(32, 32) as i32 - 255).abs() <= 1);
        assert_eq!(mask.get(0, 32), 0);
        assert_eq!(mask.get(15, 32) < 255, true);
        assert!(mask.get(15, 32) > 0);
        assert_eq!(mask.get(16, 32), 255);
    }

    #[test]
    fn opacity_scales_coverage() {
        let mask = Mask::rect(Size::new(32, 32), 0, 0.5);
        assert!((mask.get(16, 16) as i32 - 128).abs() <= 1);
    }

    #[test]
    fn degenerate_masks_are_safe() {
        let mask = Mask::rect(Size::default(), 10, 1.0);
        assert_eq!(mask.as_slice().len(), 0);
        assert_eq!(mask.get(0, 0), 0);
    }
}
