use serde::{Deserialize, Serialize};

/// An axis-aligned rectangle in source-image pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn size(self) -> Size {
        Size {
            width: self.w,
            height: self.h,
        }
    }

    pub fn right(self) -> u32 {
        self.x.saturating_add(self.w)
    }

    pub fn bottom(self) -> u32 {
        self.y.saturating_add(self.h)
    }

    pub fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub fn area(self) -> u64 {
        u64::from(self.w) * u64::from(self.h)
    }

    pub fn clamp(self, bounds: Size) -> Self {
        let x = self.x.min(bounds.width);
        let y = self.y.min(bounds.height);
        let w = self.w.min(bounds.width.saturating_sub(x));
        let h = self.h.min(bounds.height.saturating_sub(y));
        Self { x, y, w, h }
    }

    pub fn intersects(self, other: Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        if !self.intersects(other) {
            return None;
        }
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        Some(Self {
            x,
            y,
            w: right - x,
            h: bottom - y,
        })
    }

    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self {
            x,
            y,
            w: right - x,
            h: bottom - y,
        }
    }

    /// Grow by `margin` on every side, then clip to `bounds`.
    pub fn expand(self, margin: u32, bounds: Size) -> Self {
        let x = self.x.saturating_sub(margin);
        let y = self.y.saturating_sub(margin);
        let right = self.right().saturating_add(margin).min(bounds.width);
        let bottom = self.bottom().saturating_add(margin).min(bounds.height);
        Self {
            x,
            y,
            w: right.saturating_sub(x),
            h: bottom.saturating_sub(y),
        }
    }

    pub fn scaled(self, factor: u8) -> Self {
        let f = u32::from(factor);
        Self {
            x: self.x * f,
            y: self.y * f,
            w: self.w * f,
            h: self.h * f,
        }
    }

    /// Offset of `self` inside `outer` when `self` is known to be contained.
    pub fn offset_in(self, outer: Self) -> (i64, i64) {
        (
            i64::from(self.x) - i64::from(outer.x),
            i64::from(self.y) - i64::from(outer.y),
        )
    }

    pub fn contains(self, other: Self) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }
}

/// Width and height in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub fn pixels(self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_keeps_rect_inside() {
        let bounds = Size::new(100, 80);
        assert_eq!(
            Rect::new(90, 70, 40, 40).clamp(bounds),
            Rect::new(90, 70, 10, 10)
        );
        assert_eq!(
            Rect::new(200, 200, 10, 10).clamp(bounds),
            Rect::new(100, 80, 0, 0)
        );
    }

    #[test]
    fn expand_clips_at_canvas() {
        let bounds = Size::new(1024, 768);
        assert_eq!(
            Rect::new(100, 100, 200, 200).expand(64, bounds),
            Rect::new(36, 36, 328, 328)
        );
        assert_eq!(
            Rect::new(0, 0, 100, 100).expand(64, bounds),
            Rect::new(0, 0, 164, 164)
        );
    }

    #[test]
    fn intersection_and_union() {
        let a = Rect::new(10, 10, 100, 100);
        let b = Rect::new(50, 50, 100, 100);
        assert_eq!(a.intersection(b), Some(Rect::new(50, 50, 60, 60)));
        assert_eq!(a.union(b), Rect::new(10, 10, 140, 140));
        assert!(a.intersection(Rect::new(200, 200, 5, 5)).is_none());
    }

    #[test]
    fn scaled_rect() {
        assert_eq!(Rect::new(3, 4, 5, 6).scaled(4), Rect::new(12, 16, 20, 24));
        assert_eq!(
            Rect::new(3, 4, 5, 6).offset_in(Rect::new(1, 2, 10, 10)),
            (2, 2)
        );
    }
}
