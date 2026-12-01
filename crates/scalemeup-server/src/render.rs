use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use scalemeup_core::{composite_layer, crop_rgb, resize_rgb, Mask, Rect, Size};

use crate::engine::{EngineManager, EngineProgress, UpscaleRequest};
use crate::jobs::{JobRegistry, RenderSpec};
use crate::model::{now_ms, Job, JobKind, JobStatus, Project, ResultRecord};
use crate::store::{self, Store, TempPath};

const CONTEXT_PX: u32 = 64;

pub struct Renderer {
    pub store: Arc<Store>,
    pub engines: Arc<EngineManager>,
    pub jobs: Arc<JobRegistry>,
}

impl Renderer {
    pub fn new(
        store: Arc<Store>,
        engines: Arc<EngineManager>,
        jobs: Arc<JobRegistry>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            engines,
            jobs,
        })
    }

    pub fn process(&self, job_id: &str) {
        let Some(job) = self.jobs.get(job_id) else {
            return;
        };
        let spec = {
            let mut job = job.lock();
            job.status = JobStatus::Running;
            job.started_at = Some(now_ms());
            job.stage = "preparing".into();
            job.progress = 0.01;
            RenderSpec {
                project_id: job.project_id.clone(),
                kind: job.kind,
                settings: job.settings.clone(),
                rect: job.rect,
                include_layers: job.include_layers,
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

        let mut layers_used = 0usize;
        let mut all_cached = base_outcome.cached;
        if spec.include_layers && !project.layers.is_empty() {
            let candidates: Vec<_> = project
                .layers
                .iter()
                .filter(|layer| layer.enabled)
                .filter(|layer| layer.rect.intersects(target))
                .filter(|layer| !(layer.settings == spec.settings && layer.rect.contains(target)))
                .cloned()
                .collect();
            let total = candidates.len();
            for (index, layer) in candidates.iter().enumerate() {
                store::validate_output(layer.rect, layer.settings.scale)
                    .map_err(|e| anyhow::anyhow!(e))?;
                {
                    let mut job = job.lock();
                    job.stage = format!("layer {}/{}", index + 1, total);
                    job.progress = 0.85 + 0.10 * (index as f32 / total.max(1) as f32);
                }
                let (patch, cached) = self.render_layer(
                    &project,
                    &source,
                    &source_path,
                    layer,
                    spec.settings.scale,
                    job,
                    index,
                    total,
                )?;
                all_cached &= cached;
                let feather = layer.feather.saturating_mul(u32::from(spec.settings.scale));
                let mask = Mask::rect(
                    Size::new(patch.width(), patch.height()),
                    feather,
                    layer.opacity,
                );
                let dst_x = (i64::from(layer.rect.x) - i64::from(target.x))
                    * i64::from(spec.settings.scale);
                let dst_y = (i64::from(layer.rect.y) - i64::from(target.y))
                    * i64::from(spec.settings.scale);
                composite_layer(&mut canvas, dst_x, dst_y, &patch, &mask);
                layers_used += 1;
            }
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
        let record = ResultRecord {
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
            cached: all_cached,
            settings: spec.settings.clone(),
            rect: (target != full).then_some(target),
            batch_id: spec.batch_id.clone(),
            layers: layers_used,
        };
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

    #[allow(clippy::too_many_arguments)]
    fn render_layer(
        &self,
        project: &Project,
        source: &image::RgbImage,
        source_path: &Path,
        layer: &crate::model::Layer,
        base_scale: u8,
        job: &Arc<Mutex<Job>>,
        index: usize,
        total: usize,
    ) -> Result<(image::RgbImage, bool)> {
        let source_size = Size::new(project.source.width, project.source.height);
        let full = Rect::new(0, 0, source_size.width, source_size.height);
        let crop = layer.rect.expand(CONTEXT_PX, source_size);
        let input = self.prepare_crop(source, source_path, crop, full)?;
        let output = self.store.temp_png()?;
        let mut on_progress = {
            let job = Arc::clone(job);
            move |progress: EngineProgress| {
                let fraction = progress.fraction().unwrap_or(0.0);
                let mut job = job.lock();
                job.stage = format!("layer {}/{} · {}", index + 1, total, progress.stage);
                let base = index as f32 / total.max(1) as f32;
                job.progress =
                    (0.85 + 0.10 * ((base + fraction / total.max(1) as f32).min(1.0))).min(0.95);
            }
        };
        let outcome = self.engines.upscale(
            UpscaleRequest {
                input: &input.path,
                output: &output.path,
                settings: layer.settings.clone(),
                source_hash: &project.source.hash,
                crop,
            },
            &mut on_progress,
        )?;
        let rendered = store::load_rgb(&output.path)?;
        let factor = u32::from(layer.settings.scale);
        let offset_x = (layer.rect.x - crop.x) * factor;
        let offset_y = (layer.rect.y - crop.y) * factor;
        let patch = crop_rgb(
            &rendered,
            Rect::new(
                offset_x,
                offset_y,
                layer.rect.w * factor,
                layer.rect.h * factor,
            ),
        );
        let target = Size::new(
            layer.rect.w * u32::from(base_scale),
            layer.rect.h * u32::from(base_scale),
        );
        Ok((resize_rgb(&patch, target), outcome.cached))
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
