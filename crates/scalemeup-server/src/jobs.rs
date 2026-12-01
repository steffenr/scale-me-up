use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;

use parking_lot::Mutex;
use scalemeup_core::Rect;

use crate::model::{Job, JobKind, JobStatus};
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
                    matches!(job.status, JobStatus::Done | JobStatus::Error)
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

#[derive(Clone, Debug)]
pub struct RenderSpec {
    pub project_id: String,
    pub kind: JobKind,
    pub settings: scalemeup_core::Settings,
    pub rect: Option<Rect>,
    pub include_layers: bool,
    pub label: Option<String>,
    pub batch_id: Option<String>,
}
