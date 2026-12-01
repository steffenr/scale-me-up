mod classical;
mod kandinsky;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use parking_lot::{Mutex, RwLock};
use scalemeup_core::{EngineChoice, Rect, Settings};
use serde::Serialize;

use crate::store::Store;
use kandinsky::KandinskyWorker;

pub const CLASSICAL_ID: &str = "classical-lanczos3-v1";

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub forced: EngineChoice,
    pub python: String,
    pub worker: PathBuf,
    /// Absolute folder picked in the studio settings. Weights are never bundled
    /// with the app and are never downloaded by the server.
    pub model: Option<String>,
    pub revision: String,
    pub device: String,
    pub dtype: String,
}

impl EngineConfig {
    pub fn from_env() -> Self {
        let forced = match std::env::var("SMU_ENGINE")
            .unwrap_or_else(|_| "auto".into())
            .to_lowercase()
            .as_str()
        {
            "kandinsky" | "model" => EngineChoice::Kandinsky,
            "classical" | "lanczos" => EngineChoice::Classical,
            _ => EngineChoice::Auto,
        };
        let revision = std::env::var("SMU_MODEL_REVISION")
            .unwrap_or_else(|_| "44f95143faaac940723baba66e82ad01e8f0cba7".into());
        let device = std::env::var("SMU_DEVICE").unwrap_or_else(|_| "auto".into());
        let dtype = std::env::var("SMU_DTYPE").unwrap_or_else(|_| "bfloat16".into());
        Self {
            forced,
            python: find_python(),
            worker: find_worker(),
            model: None,
            revision,
            device,
            dtype,
        }
    }
}

fn find_python() -> String {
    if let Ok(value) = std::env::var("SMU_PYTHON") {
        if !value.trim().is_empty() {
            return value;
        }
    }
    let candidates = [
        std::env::current_dir()
            .ok()
            .map(|d| d.join("engine/.venv/bin/python")),
        std::env::current_dir()
            .ok()
            .map(|d| d.join("engine/.venv/Scripts/python.exe")),
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine/.venv/bin/python")),
        Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine/.venv/Scripts/python.exe"),
        ),
    ];
    for candidate in candidates.into_iter().flatten() {
        // Keep the venv's symlink path. Resolving it would bypass pyvenv.cfg and
        // lose the venv's site-packages (torch, diffusers).
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    "python3".into()
}

fn find_worker() -> PathBuf {
    if let Ok(value) = std::env::var("SMU_WORKER") {
        if !value.trim().is_empty() {
            return PathBuf::from(value);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let candidate = cwd.join("engine/kandinsky_worker.py");
        if candidate.is_file() {
            return fs::canonicalize(&candidate).unwrap_or(candidate);
        }
    }
    let fallback =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine/kandinsky_worker.py");
    fs::canonicalize(&fallback).unwrap_or(fallback)
}

/// Validate a user-picked model folder. The studio only reads weights from
/// this folder; it never downloads or copies them into the application.
pub fn validate_model_dir(input: &str) -> Result<PathBuf, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("choose the folder that contains the downloaded model snapshot".into());
    }
    let mut path = PathBuf::from(trimmed);
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            path = PathBuf::from(home).join(rest);
        }
    }
    if !path.exists() {
        return Err(format!("folder not found: {}", path.display()));
    }
    let path = fs::canonicalize(&path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    if !path.is_dir() {
        return Err(format!("not a folder: {}", path.display()));
    }
    if !path.join("model_index.json").is_file() {
        return Err(format!(
            "{} is not a model snapshot (model_index.json is missing)",
            path.display()
        ));
    }
    for part in ["transformer", "vae"] {
        let directory = path.join(part);
        if !directory.is_dir() {
            return Err(format!(
                "{} is incomplete: the {part}/ folder is missing",
                path.display()
            ));
        }
        let has_weights = fs::read_dir(&directory)
            .map_err(|error| format!("could not read {}: {error}", directory.display()))?
            .flatten()
            .any(|entry| {
                entry.path().extension().and_then(|value| value.to_str()) == Some("safetensors")
                    && entry.path().is_file()
            });
        if !has_weights {
            return Err(format!(
                "{} is incomplete: no .safetensors weights in {part}/",
                path.display()
            ));
        }
    }
    Ok(path)
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineStatus {
    /// checking | installed | ready | missing | error | disabled
    pub state: String,
    pub available: bool,
    pub detail: String,
    pub device: Option<String>,
    pub model: String,
    pub model_configured: bool,
    pub python: String,
    pub worker: String,
}

impl EngineStatus {
    fn checking(model: Option<&str>, python: &str, worker: &Path) -> Self {
        Self {
            state: "checking".into(),
            available: false,
            detail: "Checking the Kandinsky runtime…".into(),
            device: None,
            model: model.unwrap_or("no model folder selected").into(),
            model_configured: model.is_some(),
            python: python.into(),
            worker: worker.display().to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Runtime {
    Kandinsky,
    Classical,
}

#[derive(Clone, Debug)]
pub struct EngineProgress {
    pub stage: String,
    pub done: u32,
    pub total: u32,
}

impl EngineProgress {
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f32 / self.total as f32).clamp(0.0, 1.0))
    }
}

pub struct UpscaleRequest<'a> {
    pub input: &'a Path,
    pub output: &'a Path,
    pub settings: Settings,
    pub source_hash: &'a str,
    pub crop: Rect,
}

#[derive(Clone, Debug)]
pub struct UpscaleOutcome {
    pub cached: bool,
    pub engine: String,
}

pub struct EngineManager {
    cfg: RwLock<EngineConfig>,
    store: Arc<Store>,
    status: RwLock<EngineStatus>,
    worker: Mutex<Option<KandinskyWorker>>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    probe_lock: Mutex<()>,
    probed: AtomicBool,
}

impl EngineManager {
    pub fn new(cfg: EngineConfig, store: Arc<Store>) -> Arc<Self> {
        let status = EngineStatus::checking(cfg.model.as_deref(), &cfg.python, &cfg.worker);
        Arc::new(Self {
            cfg: RwLock::new(cfg),
            store,
            status: RwLock::new(status),
            worker: Mutex::new(None),
            stderr_tail: Arc::new(Mutex::new(VecDeque::with_capacity(120))),
            probe_lock: Mutex::new(()),
            probed: AtomicBool::new(false),
        })
    }

    pub fn status(&self) -> EngineStatus {
        self.status.read().clone()
    }

    pub fn model_dir(&self) -> Option<String> {
        self.cfg.read().model.clone()
    }

    pub fn revision(&self) -> String {
        self.cfg.read().revision.clone()
    }

    /// Switch the model folder without touching any weights. Active jobs are
    /// rejected by the API before this is called, so the worker can be dropped.
    pub fn set_model_dir(&self, model: Option<String>) {
        {
            let mut cfg = self.cfg.write();
            cfg.model = model;
        }
        *self.worker.lock() = None;
        self.probed.store(false, Ordering::SeqCst);
        let cfg = self.cfg.read();
        *self.status.write() =
            EngineStatus::checking(cfg.model.as_deref(), &cfg.python, &cfg.worker);
    }

    pub fn probe_async(self: &Arc<Self>) {
        let cfg = self.cfg.read().clone();
        if cfg.forced == EngineChoice::Classical {
            let mut status = self.status.write();
            status.state = "disabled".into();
            status.detail = "Classical engine forced by SMU_ENGINE=classical".into();
            return;
        }
        if cfg.model.is_none() {
            let mut status = self.status.write();
            status.state = "missing".into();
            status.available = false;
            status.detail = "No model folder selected. Open Settings → Model folder and point to your downloaded Kandinsky snapshot.".into();
            return;
        }
        let manager = Arc::clone(self);
        std::thread::Builder::new()
            .name("kandinsky-probe".into())
            .spawn(move || manager.probe_blocking())
            .ok();
    }

    fn probe_blocking(&self) {
        if self.probed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _guard = self.probe_lock.lock();
        let cfg = self.cfg.read().clone();
        if cfg.forced == EngineChoice::Classical {
            return;
        }
        {
            let mut status = self.status.write();
            status.state = "checking".into();
            status.detail = "Importing torch and the Kandinsky runtime…".into();
        }
        let Some(model) = cfg.model.as_deref() else {
            let mut status = self.status.write();
            status.state = "missing".into();
            status.available = false;
            status.detail = "No model folder selected. Open Settings → Model folder and point to your downloaded Kandinsky snapshot.".into();
            return;
        };
        if let Err(detail) = validate_model_dir(model) {
            let mut status = self.status.write();
            status.state = "missing".into();
            status.available = false;
            status.detail = detail;
            return;
        }
        if !cfg.worker.is_file() {
            let mut status = self.status.write();
            status.state = "missing".into();
            status.available = false;
            status.detail = format!("Worker script not found at {}", cfg.worker.display());
            return;
        }

        let script = "import torch, diffusers, kandinsky_image_sr; print(torch.__version__ + '|' + diffusers.__version__)";
        let mut child = match std::process::Command::new(&cfg.python)
            .arg("-c")
            .arg(script)
            .env("PYTHONWARNINGS", "ignore")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                let mut status = self.status.write();
                status.state = "missing".into();
                status.detail = format!("Could not start {}: {error}", cfg.python);
                return;
            }
        };

        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if started.elapsed() < Duration::from_secs(90) => {
                    std::thread::sleep(Duration::from_millis(120));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let mut status = self.status.write();
                    status.state = "error".into();
                    status.detail = "Timed out while importing the Python runtime (90s)".into();
                    return;
                }
                Err(error) => {
                    let mut status = self.status.write();
                    status.state = "error".into();
                    status.detail = format!("Probe failed: {error}");
                    return;
                }
            }
        }

        let output = match child.wait_with_output() {
            Ok(output) => output,
            Err(error) => {
                let mut status = self.status.write();
                status.state = "error".into();
                status.detail = format!("Probe failed: {error}");
                return;
            }
        };
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let mut parts = text.split('|');
            let torch = parts.next().unwrap_or("torch");
            let diffusers = parts.next().unwrap_or("diffusers");
            let mut status = self.status.write();
            status.state = "installed".into();
            status.available = true;
            status.detail =
                format!("torch {torch} · diffusers {diffusers} · model loads on first run");
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let last = stderr
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("import failed");
            let mut status = self.status.write();
            status.state = "missing".into();
            status.detail = format!("Kandinsky runtime not importable: {last}");
        }
    }

    fn ensure_probe(&self) {
        if self.probed.load(Ordering::SeqCst) {
            // A background probe may still be importing torch. Wait for it so
            // a model switch never silently falls back to Lanczos mid-flight.
            let _guard = self.probe_lock.lock();
            return;
        }
        self.probe_blocking();
    }

    fn resolve(&self, choice: EngineChoice, cfg: &EngineConfig) -> Result<Runtime> {
        if cfg.forced == EngineChoice::Classical {
            return Ok(Runtime::Classical);
        }
        match choice {
            EngineChoice::Classical => Ok(Runtime::Classical),
            EngineChoice::Auto => {
                self.ensure_probe();
                if self.status().available {
                    Ok(Runtime::Kandinsky)
                } else {
                    Ok(Runtime::Classical)
                }
            }
            EngineChoice::Kandinsky => {
                self.ensure_probe();
                let status = self.status();
                if status.available {
                    Ok(Runtime::Kandinsky)
                } else {
                    bail!(
                        "Kandinsky is not available ({}). Choose the downloaded model folder in Settings, or use the classical engine. Worker: {}",
                        status.detail,
                        status.worker
                    )
                }
            }
        }
    }

    fn runtime_id(&self, runtime: Runtime, cfg: &EngineConfig) -> String {
        match runtime {
            Runtime::Kandinsky => format!(
                "kandinsky-2.0:{}:{}:{}:{}",
                cfg.model.as_deref().unwrap_or("no-model"),
                cfg.revision,
                cfg.device,
                cfg.dtype
            ),
            Runtime::Classical => CLASSICAL_ID.into(),
        }
    }

    pub fn upscale<F>(&self, req: UpscaleRequest<'_>, mut progress: F) -> Result<UpscaleOutcome>
    where
        F: FnMut(EngineProgress),
    {
        req.settings.validate().map_err(|e| anyhow!(e))?;
        let cfg = self.cfg.read().clone();
        let runtime = self.resolve(req.settings.engine, &cfg)?;
        let runtime_id = self.runtime_id(runtime, &cfg);
        let key = req
            .settings
            .cache_key(&runtime_id, req.source_hash, req.crop);

        if let Some(cached) = self.store.cache_get(&key) {
            std::fs::copy(&cached, req.output).context("could not copy cached tile")?;
            image::image_dimensions(req.output)?;
            progress(EngineProgress {
                stage: "cached".into(),
                done: 1,
                total: 1,
            });
            return Ok(UpscaleOutcome {
                cached: true,
                engine: runtime_id,
            });
        }

        match runtime {
            Runtime::Classical => {
                classical::run(req.input, req.output, &req.settings, &mut progress)?;
            }
            Runtime::Kandinsky => {
                let mut guard = self.worker.lock();
                if guard
                    .as_mut()
                    .map(|worker| !worker.alive())
                    .unwrap_or(false)
                {
                    *guard = None;
                }
                if guard.is_none() {
                    progress(EngineProgress {
                        stage: "loading model".into(),
                        done: 0,
                        total: 0,
                    });
                    let mut on_status = |stage: String, done: Option<u32>, total: Option<u32>| {
                        if let (Some(done), Some(total)) = (done, total) {
                            progress(EngineProgress { stage, done, total });
                        }
                    };
                    let worker =
                        KandinskyWorker::spawn(&cfg, Arc::clone(&self.stderr_tail), &mut on_status)
                            .map_err(|error| {
                                let mut status = self.status.write();
                                status.state = "error".into();
                                status.detail = error.to_string();
                                error
                            })?;
                    {
                        let mut status = self.status.write();
                        status.state = "ready".into();
                        status.available = true;
                        status.device = worker.device.clone();
                        let device = worker.device.clone().unwrap_or_else(|| "local".into());
                        status.detail = match worker.compat.as_deref() {
                            Some("mps-baked-table") => {
                                format!("{device} · model loaded · MPS baked-table compatibility")
                            }
                            Some(other) => format!("{device} · model loaded · {other}"),
                            None => format!("{device} · model loaded"),
                        };
                    }
                    *guard = Some(worker);
                }
                let worker = guard.as_mut().expect("worker was just installed");
                worker.request(req.input, req.output, &req.settings, &cfg, &mut progress)?;
            }
        }

        image::image_dimensions(req.output).with_context(|| {
            format!(
                "engine did not write a valid image to {}",
                req.output.display()
            )
        })?;
        if let Err(error) = self.store.cache_store(&key, req.output) {
            tracing::warn!("cache write failed: {error:#}");
        }
        progress(EngineProgress {
            stage: "done".into(),
            done: 1,
            total: 1,
        });
        Ok(UpscaleOutcome {
            cached: false,
            engine: runtime_id,
        })
    }

    pub fn stderr_tail(&self) -> Vec<String> {
        self.stderr_tail.lock().iter().cloned().collect()
    }

    pub fn worker_command(&self) -> String {
        let cfg = self.cfg.read();
        match cfg.model.as_deref() {
            Some(model) => format!("{} {} --model {}", cfg.python, cfg.worker.display(), model),
            None => "no model folder selected".into(),
        }
    }
}

impl Drop for EngineManager {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.get_mut().take() {
            drop(worker);
        }
    }
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn is_send_sync<T: Send + Sync>() {}
    is_send_sync::<Store>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn scratch(name: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let serial = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "smu-{name}-{}-{stamp}-{serial}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn fake_snapshot() -> PathBuf {
        let root = scratch("snapshot");
        fs::write(root.join("model_index.json"), "{}").unwrap();
        for part in ["transformer", "vae"] {
            let directory = root.join(part);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("config.json"), "{}").unwrap();
            fs::write(directory.join("weights.safetensors"), b"not real weights").unwrap();
        }
        root
    }

    #[test]
    fn accepts_a_complete_snapshot_and_canonicalizes_it() {
        let root = fake_snapshot();
        let picked = validate_model_dir(root.to_str().unwrap()).unwrap();
        assert!(picked.is_absolute());
        assert_eq!(picked, fs::canonicalize(&root).unwrap());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn rejects_a_folder_without_weights() {
        let root = fake_snapshot();
        fs::remove_dir_all(root.join("vae")).unwrap();
        let error = validate_model_dir(root.to_str().unwrap()).unwrap_err();
        assert!(error.contains("vae"), "{error}");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn rejects_an_empty_selection() {
        assert!(validate_model_dir("   ").is_err());
    }
}
