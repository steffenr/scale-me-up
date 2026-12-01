use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use image::RgbImage;

use crate::config::{ExportFormat, ExportSettings};
use crate::model::Project;
use crate::store::{save_jpeg, save_png};

/// Write a completed full render to the user-selected folder. Previews are
/// intentionally not exported: they are scratch work, not deliverables.
pub fn save_render(
    image: &RgbImage,
    project: &Project,
    result_id: &str,
    settings: &ExportSettings,
) -> Result<Option<String>> {
    if !settings.auto_save {
        return Ok(None);
    }
    let directory = expand_home(&settings.directory);
    fs::create_dir_all(&directory)
        .with_context(|| format!("could not create export folder {}", directory.display()))?;
    let path = directory.join(filename(
        project,
        result_id,
        image.width(),
        image.height(),
        settings,
    ));
    match settings.format {
        ExportFormat::Jpeg => save_jpeg(image, &path, settings.jpeg_quality)?,
        ExportFormat::Png => save_png(image, &path)?,
    }
    Ok(Some(path.to_string_lossy().into_owned()))
}

fn filename(
    project: &Project,
    result_id: &str,
    width: u32,
    height: u32,
    settings: &ExportSettings,
) -> String {
    let name = slugify(&project.name);
    let short: String = result_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(10)
        .collect();
    let suffix = if short.is_empty() {
        "result".to_string()
    } else {
        short
    };
    format!(
        "scale-me-up-{}-{}x{}-{}.{}",
        name,
        width,
        height,
        suffix,
        settings.format.extension()
    )
}

fn slugify(value: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in value.chars() {
        if ch.is_alphanumeric() {
            for lowered in ch.to_lowercase() {
                out.push(lowered);
            }
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "image".to_string()
    } else {
        trimmed.chars().take(60).collect()
    }
}

pub fn expand_home(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        if let Ok(home) = env::var("HOME") {
            return PathBuf::from(home);
        }
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = env::var("HOME") {
            return Path::new(&home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_path_safe() {
        assert_eq!(slugify("My Image / 01"), "my-image-01");
        assert_eq!(slugify("  ...  "), "image");
        assert_eq!(slugify("Über\nBild"), "über-bild");
    }
}
