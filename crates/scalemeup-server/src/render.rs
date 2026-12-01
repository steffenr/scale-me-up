use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use scalemeup_core::{crop_rgb, Rect, Size};

use crate::config::ConfigStore;
use crate::engine::{EngineManager, EngineProgress, UpscaleRequest};
use crate::export;
use crate::jobs::{JobRegistry, RenderSpec};
use crate::model::{now_ms, Job, JobKind, JobStatus, ResultRecord};
use crate::store::{self, Store, TempPath};

const CONTEXT_PX: u32 = 64;

pub struct Renderer {
    pub store: Arc<Store>,
    pub engines: Arc<EngineManager>,
    pub jobs: Arc<JobRegistry>,
    pub config: Arc<ConfigStore>,
}

impl Renderer {
    pub fn new(
        store: Arc<Store>,
        engines: Arc<EngineManager>,
        jobs: Arc<JobRegistry>,
        config: Arc<ConfigStore>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            engines,
            jobs,
            config,
        })
    }

    pub fn process(&self, job_id: &str) {
        let Some(job) = self.jobs.get(job_id) else {
            return;
        };
        let spec = {
            let mut job = job.lock();
            if !matches!(job.status, JobStatus::Queued) {
                return;
            }
            job.status = JobStatus::Running;
            job.started_at = Some(now_ms());
            job.stage = "preparing".into();
            job.progress = 0.01;
            RenderSpec {
                project_id: job.project_id.clone(),
                kind: job.kind,
                settings: job.settings.clone(),
                rect: job.rect,
                label: Some(job.label.clone()),
                batch_id: job.batch_id.clone(),
            }
        };

        let started = Instant::now();
        let result = self.render(&job, &spec, started);
        let mut job = job.lock();
        match result {
            Ok(record) => {
                job.status = JobStatus::Done;
                job.stage = "done".into();
                job.progress = 1.0;
                job.result = Some(record);
                job.finished_at = Some(now_ms());
            }
            Err(error) => {
                let message = format!("{error:#}");
                tracing::warn!("job {job_id} failed: {message}");
                job.status = JobStatus::Error;
                job.stage = "error".into();
                job.error = Some(message);
                job.finished_at = Some(now_ms());
            }
        }
    }

    fn render(
        &self,
        job: &Arc<Mutex<Job>>,
        spec: &RenderSpec,
        started: Instant,
    ) -> Result<ResultRecord> {
        let project = self.store.load_project(&spec.project_id)?;
        let source_path = self.store.source_path(&project.id)?;
        let source = store::load_rgb(&source_path)?;
        let source_size = Size::new(project.source.width, project.source.height);

        let target = match spec.kind {
            JobKind::Preview => spec
                .rect
                .context("a preview needs a region")?
                .clamp(source_size),
            JobKind::Render => spec
                .rect
                .map(|rect| rect.clamp(source_size))
                .unwrap_or_else(|| Rect::new(0, 0, source_size.width, source_size.height)),
        };
        if target.is_empty() {
            bail!("the selected region is empty");
        }
        if spec.kind == JobKind::Preview && (target.w < 8 || target.h < 8) {
            bail!("selection must be at least 8 × 8 px");
        }
        store::validate_output(target, spec.settings.scale).map_err(|e| anyhow::anyhow!(e))?;

        {
            let mut job = job.lock();
            job.stage = "reconstructing".into();
            job.progress = 0.04;
        }

        let full = Rect::new(0, 0, source_size.width, source_size.height);
        let context = if target == full { 0 } else { CONTEXT_PX };
        let crop = target.expand(context, source_size);
        let crop_input = self.prepare_crop(&source, &source_path, crop, full)?;

        let base_out = self.store.temp_png()?;
        let mut base_progress = {
            let job = Arc::clone(job);
            move |progress: EngineProgress| {
                let fraction = progress.fraction().unwrap_or(0.0);
                let mut job = job.lock();
                job.stage = progress.stage;
                job.progress = (0.05 + 0.80 * fraction).min(0.85);
            }
        };
        let base_outcome = self.engines.upscale(
            UpscaleRequest {
                input: &crop_input.path,
                output: &base_out.path,
                settings: spec.settings.clone(),
                source_hash: &project.source.hash,
                crop,
            },
            &mut base_progress,
        )?;

        let mut canvas = store::load_rgb(&base_out.path)?;
        if crop != target {
            let offset_x = (target.x - crop.x) * u32::from(spec.settings.scale);
            let offset_y = (target.y - crop.y) * u32::from(spec.settings.scale);
            canvas = crop_rgb(
                &canvas,
                Rect::new(
                    offset_x,
                    offset_y,
                    target.w * u32::from(spec.settings.scale),
                    target.h * u32::from(spec.settings.scale),
                ),
            );
        }

        {
            let mut job = job.lock();
            job.stage = "saving".into();
            job.progress = 0.97;
        }

        let id = uuid::Uuid::new_v4().simple().to_string();
        let label = spec.label.clone().unwrap_or_else(|| {
            let prefix = match spec.kind {
                JobKind::Preview => "Preview · ",
                JobKind::Render => "",
            };
            format!("{prefix}{}", spec.settings.identity())
        });
        let engine = base_outcome.engine.clone();
        let mut record = ResultRecord {
            id,
            kind: match spec.kind {
                JobKind::Preview => "preview".into(),
                JobKind::Render => "render".into(),
            },
            label,
            created_at: now_ms(),
            width: canvas.width(),
            height: canvas.height(),
            hash: store::hash_image(&canvas),
            elapsed_ms: started.elapsed().as_millis() as u64,
            engine,
            cached: base_outcome.cached,
            settings: spec.settings.clone(),
            rect: (target != full).then_some(target),
            batch_id: spec.batch_id.clone(),
            export_path: None,
            export_error: None,
        };
        if spec.kind == JobKind::Render {
            let export = self.config.export();
            match export::save_render(&canvas, &project, &record.id, &export) {
                Ok(path) => record.export_path = path,
                Err(error) => {
                    let message = format!("{error:#}");
                    tracing::warn!("could not auto-save render: {message}");
                    record.export_error = Some(message);
                }
            }
        }
        let _ = self
            .engines
            .stderr_tail()
            .last()
            .map(|line| tracing::debug!("engine tail: {line}"));
        self.store
            .add_result(&project.id, &canvas, record.clone())
            .context("could not store the result")?;
        Ok(record)
    }

    fn prepare_crop(
        &self,
        source: &image::RgbImage,
        source_path: &Path,
        crop: Rect,
        full: Rect,
    ) -> Result<PreparedCrop> {
        if crop == full {
            return Ok(PreparedCrop {
                path: source_path.to_path_buf(),
                _temp: None,
            });
        }
        let temp = self.store.temp_png()?;
        let image = crop_rgb(source, crop);
        store::save_png(&image, &temp.path)?;
        Ok(PreparedCrop {
            path: temp.path.clone(),
            _temp: Some(temp),
        })
    }
}

struct PreparedCrop {
    path: PathBuf,
    _temp: Option<TempPath>,
}
