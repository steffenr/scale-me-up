use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

/// Small, user-owned studio configuration. Model weights never live here;
/// this file only stores the folder the user picked and export preferences.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct StudioConfig {
    #[serde(default)]
    model_dir: Option<String>,
    #[serde(default)]
    export: ExportSettings,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    #[default]
    Jpeg,
    Png,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct ExportSettings {
    pub auto_save: bool,
    pub directory: String,
    pub format: ExportFormat,
    pub jpeg_quality: u8,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            auto_save: true,
            directory: "~/Pictures/scale me up".into(),
            format: ExportFormat::Jpeg,
            jpeg_quality: 92,
        }
    }
}

impl ExportSettings {
    pub fn normalized(mut self) -> Result<Self> {
        self.directory = self.directory.trim().to_string();
        if self.auto_save && self.directory.is_empty() {
            bail!("choose an export folder, or turn off auto-save");
        }
        if !(1..=100).contains(&self.jpeg_quality) {
            bail!("JPEG quality must be between 1 and 100");
        }
        Ok(self)
    }
}

pub struct ConfigStore {
    path: PathBuf,
    value: RwLock<StudioConfig>,
}

impl ConfigStore {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("studio.json");
        let value = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                tracing::warn!("ignoring unreadable {}: {error}", path.display());
                StudioConfig::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => StudioConfig::default(),
            Err(error) => {
                tracing::warn!("could not read {}: {error}", path.display());
                StudioConfig::default()
            }
        };
        Self {
            path,
            value: RwLock::new(value),
        }
    }

    pub fn model_dir(&self) -> Option<String> {
        self.value.read().model_dir.clone()
    }

    pub fn export(&self) -> ExportSettings {
        self.value.read().export.clone()
    }

    #[cfg(test)]
    fn path(&self) -> &Path {
        &self.path
    }

    pub fn update(
        &self,
        model_dir: Option<Option<String>>,
        export: Option<ExportSettings>,
    ) -> Result<()> {
        let mut next = self.value.read().clone();
        if let Some(model_dir) = model_dir {
            next.model_dir = model_dir;
        }
        if let Some(export) = export {
            next.export = export;
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("could not create {}", parent.display()))?;
        }
        let temporary = self.path.with_extension("json.tmp");
        let text =
            serde_json::to_string_pretty(&next).context("could not encode studio settings")?;
        fs::write(&temporary, text)
            .with_context(|| format!("could not write {}", temporary.display()))?;
        fs::rename(&temporary, &self.path)
            .with_context(|| format!("could not replace {}", self.path.display()))?;
        *self.value.write() = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT_SCRATCH: AtomicU64 = AtomicU64::new(0);

    fn scratch() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let serial = NEXT_SCRATCH.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "smu-config-{}-{stamp}-{serial}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn model_folder_survives_a_reload() {
        let root = scratch();
        let store = ConfigStore::load(&root);
        assert!(store.model_dir().is_none());
        store.update(Some(Some("/tmp/model".into())), None).unwrap();
        assert_eq!(store.path().file_name().unwrap(), "studio.json");
        let reloaded = ConfigStore::load(&root);
        assert_eq!(reloaded.model_dir().as_deref(), Some("/tmp/model"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn export_defaults_to_jpeg_and_survives_a_reload() {
        let root = scratch();
        let store = ConfigStore::load(&root);
        assert_eq!(store.export(), ExportSettings::default());
        let next = ExportSettings {
            auto_save: false,
            directory: "~/Pictures/tests".into(),
            format: ExportFormat::Png,
            jpeg_quality: 88,
        };
        store.update(None, Some(next.clone())).unwrap();
        let reloaded = ConfigStore::load(&root);
        assert_eq!(reloaded.export(), next);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn legacy_config_keeps_export_defaults() {
        let root = scratch();
        fs::write(root.join("studio.json"), r#"{"model_dir":"/tmp/legacy"}"#).unwrap();
        let store = ConfigStore::load(&root);
        assert_eq!(store.model_dir().as_deref(), Some("/tmp/legacy"));
        assert!(store.export().auto_save);
        assert_eq!(store.export().format, ExportFormat::Jpeg);
        fs::remove_dir_all(root).ok();
    }
}
