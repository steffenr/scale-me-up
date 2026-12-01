use serde::{Deserialize, Serialize};

/// Which runtime should perform the reconstruction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineChoice {
    /// Kandinsky when the runtime is installed, otherwise the classical fallback.
    #[default]
    Auto,
    /// Require the Kandinsky transformer. Fails with a clear error when unavailable.
    Kandinsky,
    /// Deterministic Lanczos + gentle detail pass. Fast, local, no model download.
    Classical,
}

impl EngineChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Kandinsky => "kandinsky",
            Self::Classical => "classical",
        }
    }
}

fn default_scale() -> u8 {
    4
}

fn default_creativity() -> u8 {
    4
}

fn default_tile_size() -> u32 {
    1024
}

fn default_overlap() -> f32 {
    0.25
}

/// Settings that fully describe one reconstruction.
///
/// There is deliberately no seed: the model is a one-step flow model with a
/// baked timestep schedule, and every setting maps to a fixed computation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub engine: EngineChoice,
    /// 1 = enhance at native size, 2 = ×2, 4 = ×4.
    pub scale: u8,
    /// Calibrated model strength, 0 (faithful) to 8 (creative).
    pub creativity: u8,
    /// Output tile edge. The baked release requires 1024.
    pub tile_size: u32,
    /// Tile overlap fraction, 0.0 to 0.5.
    pub overlap: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            engine: EngineChoice::Auto,
            scale: default_scale(),
            creativity: default_creativity(),
            tile_size: default_tile_size(),
            overlap: default_overlap(),
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.scale, 1 | 2 | 4) {
            return Err(format!("scale must be 1, 2 or 4, got {}", self.scale));
        }
        if self.creativity > 8 {
            return Err(format!("creativity must be 0..8, got {}", self.creativity));
        }
        if self.tile_size != 1024 {
            return Err(format!(
                "the baked Kandinsky release requires tile_size 1024, got {}",
                self.tile_size
            ));
        }
        if !(0.0..=0.5).contains(&self.overlap) {
            return Err(format!(
                "overlap must be between 0.0 and 0.5, got {}",
                self.overlap
            ));
        }
        Ok(())
    }

    /// Human-readable identity used in the UI and the result record.
    pub fn identity(&self) -> String {
        format!("x{} · c{}", self.scale, self.creativity)
    }

    /// Content hash for one source crop. The cache is intentionally keyed by
    /// the *resolved* runtime id so switching engines cannot reuse pixels from
    /// a different reconstruction.
    pub fn cache_key(&self, runtime_id: &str, source_hash: &str, crop: crate::Rect) -> String {
        let canonical = format!(
            "smu/v1|runtime={runtime_id}|source={source_hash}|rect={},{},{},{}|scale={}|creativity={}|tile={}|overlap={:.4}",
            crop.x, crop.y, crop.w, crop.h, self.scale, self.creativity, self.tile_size, self.overlap
        );
        blake3::hash(canonical.as_bytes()).to_hex().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_calibrated_model_defaults() {
        let s = Settings::default();
        assert_eq!(s.scale, 4);
        assert_eq!(s.creativity, 4);
        assert_eq!(s.tile_size, 1024);
        assert!((s.overlap - 0.25).abs() < f32::EPSILON);
        assert_eq!(s.engine, EngineChoice::Auto);
    }

    #[test]
    fn validation_rejects_unusable_values() {
        let mut s = Settings::default();
        s.scale = 3;
        assert!(s.validate().is_err());
        s.scale = 4;
        s.creativity = 9;
        assert!(s.validate().is_err());
        s.creativity = 4;
        s.overlap = 0.9;
        assert!(s.validate().is_err());
    }

    #[test]
    fn cache_key_is_stable_and_setting_sensitive() {
        let rect = crate::Rect::new(10, 20, 300, 200);
        let a = Settings::default();
        let b = Settings::default();
        assert_eq!(a.cache_key("k", "src", rect), b.cache_key("k", "src", rect));

        let mut c = a.clone();
        c.creativity = 5;
        assert_ne!(a.cache_key("k", "src", rect), c.cache_key("k", "src", rect));
        assert_ne!(
            a.cache_key("k", "src", rect),
            a.cache_key("other", "src", rect)
        );
        assert_ne!(
            a.cache_key("k", "src", rect),
            a.cache_key("k", "src", crate::Rect::new(11, 20, 300, 200))
        );
    }

    #[test]
    fn serde_defaults_fill_missing_fields() {
        let s: Settings = serde_json::from_str(r#"{"scale":2}"#).unwrap();
        assert_eq!(s.scale, 2);
        assert_eq!(s.creativity, 4);
        assert_eq!(s.engine, EngineChoice::Auto);
    }
}
