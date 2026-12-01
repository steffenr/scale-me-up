//! Geometry, masks and pixel compositing for scale-me-up.
//!
//! Everything in this crate is deterministic and free of I/O. The server owns
//! model execution; this crate owns the parts that must stay exact: regions,
//! feathering, blending and cache identity.

pub mod compose;
pub mod geom;
pub mod mask;
pub mod settings;

pub use compose::{composite_layer, crop_rgb, resize_rgb};
pub use geom::{Rect, Size};
pub use mask::Mask;
pub use settings::{EngineChoice, Settings};

/// Maximum output edge accepted by the server.
pub const MAX_OUTPUT_SIDE: u32 = 16_384;
/// Maximum output pixels accepted by the server (about 150 MP).
pub const MAX_OUTPUT_PIXELS: u64 = 150_000_000;
