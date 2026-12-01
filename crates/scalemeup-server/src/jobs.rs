use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;

use parking_lot::Mutex;
use scalemeup_core::Rect;

use crate::model::{now_ms, Job, JobKind, JobStatus};
use crate::render::Renderer;

pub struct JobRegistry {
    jobs: Mutex<HashMap<String, Arc<Mutex<Job>>>>,
}

impl JobRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            jobs: Mutex::new(HashMap::new()),
        })
    }

    pub fn insert(&self, job: Job) -> Arc<Mutex<Job>> {
        let id = job.id.clone();
        let created = job.created_at;
        let entry = Arc::new(Mutex::new(job));
        let mut jobs = self.jobs.lock();
        jobs.insert(id.clone(), Arc::clone(&entry));
        if jobs.len() > 320 {
            let mut finished: Vec<(u64, String)> = jobs
                .iter()
                .filter_map(|(id, job)| {
                    let job = job.lock();
                    matches!(
                        job.status,
                        JobStatus::Done | JobStatus::Error | JobStatus::Cancelled
                    )
                    .then(|| (job.created_at, id.clone()))
                })
                .collect();
            finished.sort_by_key(|(created, _)| *created);
            for (_, old) in finished.into_iter().take(jobs.len().saturating_sub(280)) {
                jobs.remove(&old);
            }
        }
        let _ = created;
        entry
    }

    pub fn get(&self, id: &str) -> Option<Arc<Mutex<Job>>> {
        self.jobs.lock().get(id).cloned()
    }

    pub fn list(&self, project_id: &str, limit: usize) -> Vec<Job> {
        let jobs = self.jobs.lock();
        let mut out: Vec<Job> = jobs
            .values()
            .filter_map(|job| {
                let job = job.lock();
                (job.project_id == project_id).then(|| job.clone())
            })
            .collect();
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        out.truncate(limit);
        out
    }

    /// Skip a job that has not started yet. Running work is not interrupted: the
    /// queue is single-threaded and the current render must finish or fail first.
    pub fn cancel_queued(&self, project_id: &str, job_id: &str) -> Result<Job, String> {
        let Some(entry) = self.get(job_id) else {
            return Err("job not found".into());
        };
        let mut job = entry.lock();
        if job.project_id != project_id {
            return Err("job not found in this project".into());
        }
        match job.status {
            JobStatus::Queued => {
                job.status = JobStatus::Cancelled;
                job.stage = "skipped".into();
                job.progress = 0.0;
                job.finished_at = Some(now_ms());
                Ok(job.clone())
            }
            JobStatus::Running => {
                Err("this image is already rendering and cannot be skipped".into())
            }
            _ => Err("this job has already finished".into()),
        }
    }

    pub fn active_count(&self) -> usize {
        self.jobs
            .lock()
            .values()
            .filter(|job| matches!(job.lock().status, JobStatus::Queued | JobStatus::Running))
            .count()
    }
}

pub struct JobQueue {
    tx: Sender<String>,
}

impl JobQueue {
    pub fn start(renderer: Arc<Renderer>) -> Self {
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::Builder::new()
            .name("scale-me-up-worker".into())
            .spawn(move || {
                while let Ok(id) = rx.recv() {
                    renderer.process(&id);
                }
            })
            .expect("could not start render worker");
        Self { tx }
    }

    pub fn enqueue(&self, id: String) -> Result<(), String> {
        self.tx
            .send(id)
            .map_err(|_| "render worker is not running".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Job, JobKind};
    use scalemeup_core::Settings;

    fn job(project: &str) -> Job {
        Job::new(
            project.into(),
            JobKind::Render,
            "Full render".into(),
            Settings::default(),
            None,
            None,
        )
    }

    #[test]
    fn queued_job_can_be_skipped() {
        let registry = JobRegistry::new();
        let job = job("project");
        let id = job.id.clone();
        registry.insert(job);
        let cancelled = registry.cancel_queued("project", &id).expect("cancel");
        assert_eq!(cancelled.status, JobStatus::Cancelled);
        assert_eq!(registry.active_count(), 0);
    }

    #[test]
    fn other_project_cannot_skip_a_job() {
        let registry = JobRegistry::new();
        let job = job("project");
        let id = job.id.clone();
        registry.insert(job);
        assert!(registry.cancel_queued("other", &id).is_err());
        assert_eq!(registry.active_count(), 1);
    }
}

#[derive(Clone, Debug)]
pub struct RenderSpec {
    pub project_id: String,
    pub kind: JobKind,
    pub settings: scalemeup_core::Settings,
    pub rect: Option<Rect>,
    pub label: Option<String>,
    pub batch_id: Option<String>,
}
