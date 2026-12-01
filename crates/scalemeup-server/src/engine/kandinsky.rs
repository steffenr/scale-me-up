use std::collections::VecDeque;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use scalemeup_core::Settings;
use serde_json::{json, Value};

use super::{EngineConfig, EngineProgress};

pub struct KandinskyWorker {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    pub device: Option<String>,
    pub compat: Option<String>,
}

impl KandinskyWorker {
    pub fn spawn(
        cfg: &EngineConfig,
        stderr_tail: Arc<Mutex<VecDeque<String>>>,
        on_status: &mut dyn FnMut(String, Option<u32>, Option<u32>),
    ) -> Result<Self> {
        if !cfg.worker.is_file() {
            bail!("worker script not found at {}", cfg.worker.display());
        }
        let model = cfg
            .model
            .as_deref()
            .context("no model folder selected in the studio settings")?;
        let mut command = Command::new(&cfg.python);
        command
            .arg(&cfg.worker)
            .arg("--model")
            .arg(model)
            .arg("--revision")
            .arg(&cfg.revision)
            .arg("--device")
            .arg(&cfg.device)
            .arg("--dtype")
            .arg(&cfg.dtype)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONWARNINGS", "ignore")
            .env("TOKENIZERS_PARALLELISM", "false");
        if Path::new(model).is_dir() {
            command.env("HF_HUB_OFFLINE", "1");
        }

        let mut child = command
            .spawn()
            .with_context(|| format!("could not start the Kandinsky worker with {}", cfg.python))?;
        let stdin = child.stdin.take().context("worker stdin unavailable")?;
        let stdout = child.stdout.take().context("worker stdout unavailable")?;
        let stderr = child.stderr.take().context("worker stderr unavailable")?;

        let tail_ref = Arc::clone(&stderr_tail);
        std::thread::Builder::new()
            .name("kandinsky-stderr".into())
            .spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    let line = line.trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    tracing::info!(target: "kandinsky", "{line}");
                    let mut tail = tail_ref.lock();
                    tail.push_back(line);
                    while tail.len() > 120 {
                        tail.pop_front();
                    }
                }
            })
            .ok();

        let mut worker = Self {
            child,
            stdin: BufWriter::new(stdin),
            stdout: BufReader::new(stdout),
            stderr_tail,
            device: None,
            compat: None,
        };

        on_status("loading model".into(), None, None);
        let (device, compat) = worker.read_until_ready(on_status)?;
        worker.device = device;
        worker.compat = compat;
        Ok(worker)
    }

    fn read_until_ready(
        &mut self,
        on_status: &mut dyn FnMut(String, Option<u32>, Option<u32>),
    ) -> Result<(Option<String>, Option<String>)> {
        let mut line = String::new();
        loop {
            line.clear();
            let read = self
                .stdout
                .read_line(&mut line)
                .context("could not read worker stdout")?;
            if read == 0 {
                bail!(
                    "the Kandinsky worker exited while loading the model.\n{}",
                    self.tail_hint()
                );
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                tracing::warn!(target: "kandinsky", "worker said: {trimmed}");
                continue;
            };
            match value.get("type").and_then(Value::as_str) {
                Some("status") => {
                    let stage = value
                        .get("stage")
                        .and_then(Value::as_str)
                        .unwrap_or("loading");
                    let detail = value.get("detail").and_then(Value::as_str).unwrap_or("");
                    on_status(
                        if detail.is_empty() {
                            stage.to_string()
                        } else {
                            format!("{stage} · {detail}")
                        },
                        value.get("done").and_then(Value::as_u64).map(|v| v as u32),
                        value.get("total").and_then(Value::as_u64).map(|v| v as u32),
                    );
                }
                Some("ready") => {
                    let device = value
                        .get("device")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let compat = value
                        .get("compat")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    tracing::info!(
                        "Kandinsky worker ready on {}{}",
                        device.as_deref().unwrap_or("unknown device"),
                        compat
                            .as_deref()
                            .map(|c| format!(" ({c})"))
                            .unwrap_or_default()
                    );
                    return Ok((device, compat));
                }
                Some("error") => {
                    bail!(
                        "the Kandinsky worker could not start: {}",
                        value
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown error")
                    );
                }
                _ => {}
            }
        }
    }

    pub fn request<F>(
        &mut self,
        input: &Path,
        output: &Path,
        settings: &Settings,
        _cfg: &EngineConfig,
        progress: &mut F,
    ) -> Result<()>
    where
        F: FnMut(EngineProgress),
    {
        let request_id = uuid::Uuid::new_v4().simple().to_string();
        let payload = json!({
            "id": request_id,
            "cmd": "upscale",
            "input": input.to_string_lossy(),
            "output": output.to_string_lossy(),
            "scale": settings.scale,
            "creativity": settings.creativity,
            "tile_size": settings.tile_size,
            "overlap": settings.overlap,
        });
        let encoded = serde_json::to_string(&payload)?;
        self.stdin.write_all(encoded.as_bytes())?;
        self.stdin.write_all(b"\n")?;
        self.stdin.flush()?;

        let mut line = String::new();
        loop {
            line.clear();
            let read = self
                .stdout
                .read_line(&mut line)
                .context("could not read worker response")?;
            if read == 0 {
                bail!(
                    "the Kandinsky worker stopped unexpectedly.\n{}",
                    self.tail_hint()
                );
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                tracing::warn!(target: "kandinsky", "worker said: {trimmed}");
                continue;
            };
            let same_request = value
                .get("id")
                .and_then(Value::as_str)
                .map(|id| id == request_id)
                .unwrap_or(true);
            if !same_request {
                continue;
            }
            match value.get("type").and_then(Value::as_str) {
                Some("progress") => {
                    let stage = value
                        .get("stage")
                        .and_then(Value::as_str)
                        .unwrap_or("upscaling")
                        .to_string();
                    let done = value.get("done").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let total = value.get("total").and_then(Value::as_u64).unwrap_or(0) as u32;
                    progress(EngineProgress { stage, done, total });
                }
                Some("result") => {
                    if !output.is_file() {
                        bail!("the worker reported success but wrote no image");
                    }
                    return Ok(());
                }
                Some("error") => {
                    let message = value
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error");
                    bail!(
                        "Kandinsky inference failed: {message}\n{}",
                        self.tail_hint()
                    );
                }
                _ => {}
            }
        }
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn tail_hint(&self) -> String {
        let tail = self.stderr_tail.lock();
        if tail.is_empty() {
            return String::new();
        }
        let lines: Vec<String> = tail.iter().rev().take(12).cloned().collect();
        format!(
            "worker stderr (last {} lines):\n{}",
            lines.len(),
            lines.into_iter().rev().collect::<Vec<_>>().join("\n")
        )
    }
}

impl Drop for KandinskyWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
