use std::path::Path;

use anyhow::{Context, Result};
use image::imageops::FilterType;
use scalemeup_core::Settings;

use super::EngineProgress;
use crate::store;

/// A deterministic, dependency-free fallback. It is deliberately not sold as
/// the model: it exists so the studio, region workflow and cache work before
/// the 7.4 GiB runtime is installed.
pub fn run<F>(input: &Path, output: &Path, settings: &Settings, progress: &mut F) -> Result<()>
where
    F: FnMut(EngineProgress),
{
    progress(EngineProgress {
        stage: "reading source".into(),
        done: 0,
        total: 3,
    });
    let image = store::load_rgb(input)?;
    let factor = u32::from(settings.scale);
    let width = image.width() * factor;
    let height = image.height() * factor;
    store::validate_output(
        scalemeup_core::Rect::new(0, 0, image.width(), image.height()),
        settings.scale,
    )
    .map_err(|e| anyhow::anyhow!(e))?;

    progress(EngineProgress {
        stage: "resampling".into(),
        done: 1,
        total: 3,
    });
    let resized = if factor == 1 {
        image
    } else {
        image::imageops::resize(&image, width, height, FilterType::Lanczos3)
    };

    progress(EngineProgress {
        stage: "saving".into(),
        done: 2,
        total: 3,
    });
    store::save_png(&resized, output)
        .with_context(|| format!("could not write {}", output.display()))?;
    progress(EngineProgress {
        stage: "done".into(),
        done: 3,
        total: 3,
    });
    Ok(())
}
