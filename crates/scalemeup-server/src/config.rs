use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

/// Small, user-owned studio configuration. Model weights never live here;
/// this file only stores the folder the user picked.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct StudioConfig {
    #[serde(default)]
    model_dir: Option<String>,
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

    #[cfg(test)]
    fn path(&self) -> &Path {
        &self.path
    }

    pub fn save_model_dir(&self, model_dir: Option<String>) -> Result<()> {
        let next = StudioConfig { model_dir };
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
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("smu-config-{stamp}"));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn model_folder_survives_a_reload() {
        let root = scratch();
        let store = ConfigStore::load(&root);
        assert!(store.model_dir().is_none());
        store.save_model_dir(Some("/tmp/model".into())).unwrap();
        assert_eq!(store.path().file_name().unwrap(), "studio.json");
        let reloaded = ConfigStore::load(&root);
        assert_eq!(reloaded.model_dir().as_deref(), Some("/tmp/model"));
        fs::remove_dir_all(root).ok();
    }
}
