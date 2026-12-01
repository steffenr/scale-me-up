use std::sync::Arc;

use crate::config::ConfigStore;
use crate::engine::EngineManager;
use crate::jobs::{JobQueue, JobRegistry};
use crate::store::Store;

pub struct AppState {
    pub store: Arc<Store>,
    pub engines: Arc<EngineManager>,
    pub jobs: Arc<JobRegistry>,
    pub queue: JobQueue,
    pub config: Arc<ConfigStore>,
}

pub type SharedState = Arc<AppState>;

impl AppState {
    pub fn new(
        store: Arc<Store>,
        engines: Arc<EngineManager>,
        jobs: Arc<JobRegistry>,
        queue: JobQueue,
        config: Arc<ConfigStore>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            engines,
            jobs,
            queue,
            config,
        })
    }
}
