use scalemeup_core::{Rect, Settings};
use serde::{Deserialize, Serialize};

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub width: u32,
    pub height: u32,
    pub hash: String,
    pub filename: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResultRecord {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub created_at: u64,
    pub width: u32,
    pub height: u32,
    pub hash: String,
    pub elapsed_ms: u64,
    pub engine: String,
    pub cached: bool,
    pub settings: Settings,
    pub rect: Option<Rect>,
    pub batch_id: Option<String>,
    #[serde(default)]
    pub export_path: Option<String>,
    #[serde(default)]
    pub export_error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub source: Source,
    #[serde(default)]
    pub results: Vec<ResultRecord>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobKind {
    Preview,
    Render,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Error,
    Cancelled,
}

#[derive(Clone, Debug, Serialize)]
pub struct Job {
    pub id: String,
    pub project_id: String,
    pub kind: JobKind,
    pub label: String,
    pub settings: Settings,
    pub rect: Option<Rect>,
    pub batch_id: Option<String>,
    pub status: JobStatus,
    pub stage: String,
    pub progress: f32,
    pub error: Option<String>,
    pub result: Option<ResultRecord>,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
}

impl Job {
    pub fn new(
        project_id: String,
        kind: JobKind,
        label: String,
        settings: Settings,
        rect: Option<Rect>,
        batch_id: Option<String>,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().simple().to_string(),
            project_id,
            kind,
            label,
            settings,
            rect,
            batch_id,
            status: JobStatus::Queued,
            stage: "queued".into(),
            progress: 0.0,
            error: None,
            result: None,
            created_at: now_ms(),
            started_at: None,
            finished_at: None,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateJobRequest {
    pub kind: JobKind,
    pub settings: Settings,
    #[serde(default)]
    pub rect: Option<Rect>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub batch_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BatchRequest {
    pub settings: Vec<Settings>,
    #[serde(default)]
    pub rect: Option<Rect>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct BatchResponse {
    pub batch_id: String,
    pub jobs: Vec<Job>,
}
