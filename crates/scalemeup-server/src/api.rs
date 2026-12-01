use std::collections::HashMap;
use std::path::PathBuf;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use scalemeup_core::Rect;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_util::io::ReaderStream;

use crate::engine::validate_model_dir;
use crate::model::{
    now_ms, BatchRequest, BatchResponse, CreateJobRequest, CreateLayerRequest, Job, JobKind, Layer,
    MoveLayerRequest, Project, UpdateLayerRequest,
};
use crate::state::SharedState;
use crate::store;

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/health", get(health))
        .route("/settings", get(get_settings).put(update_settings))
        .route("/projects", get(list_projects).post(create_project))
        .route("/projects/{id}", get(get_project).delete(delete_project))
        .route("/projects/{id}/source", get(source_image))
        .route("/projects/{id}/thumb", get(project_thumb))
        .route("/projects/{id}/layers", post(create_layer))
        .route(
            "/projects/{id}/layers/{layer_id}",
            patch(update_layer).delete(delete_layer),
        )
        .route("/projects/{id}/layers/{layer_id}/move", post(move_layer))
        .route("/projects/{id}/jobs", get(list_jobs).post(create_job))
        .route("/jobs/{job_id}", get(get_job))
        .route("/projects/{id}/batches", post(create_batch))
        .route(
            "/projects/{id}/results/{result_id}/{variant}",
            get(serve_result),
        )
        .layer(DefaultBodyLimit::max(320 * 1024 * 1024))
        .fallback(not_found)
}

async fn not_found() -> ApiError {
    ApiError::not_found("endpoint not found")
}

pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub fn bad(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: message.into(),
        }
    }
    pub fn internal(error: impl std::fmt::Display) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: error.to_string(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        ApiError::internal(format!("{error:#}"))
    }
}

type ApiResult<T> = Result<T, ApiError>;

async fn health(State(state): State<SharedState>) -> ApiResult<Json<Value>> {
    let projects = state.store.list_projects().map(|p| p.len()).unwrap_or(0);
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "engine": state.engines.status(),
        "projects": projects,
        "active_jobs": state.jobs.active_count(),
        "max_output_pixels": scalemeup_core::MAX_OUTPUT_PIXELS,
        "worker_command": state.engines.worker_command(),
    })))
}

#[derive(Debug, Deserialize)]
struct UpdateSettingsRequest {
    #[serde(default)]
    model_dir: Option<String>,
}

fn model_download_command(revision: &str) -> String {
    format!(
        "hf download kandinskylab/Kandinsky-ImageSR-2.0 --revision {revision} --local-dir ~/Models/Kandinsky-ImageSR-2.0"
    )
}

fn settings_payload(state: &SharedState) -> Value {
    let model_dir = state.engines.model_dir();
    let (valid, error) = match model_dir.as_deref() {
        Some(path) => match validate_model_dir(path) {
            Ok(_) => (true, Value::Null),
            Err(error) => (false, Value::String(error)),
        },
        None => (false, Value::Null),
    };
    json!({
        "model_dir": model_dir,
        "valid": valid,
        "error": error,
        "revision": state.engines.revision(),
        "download_command": model_download_command(&state.engines.revision()),
        "model_card": "https://huggingface.co/kandinskylab/Kandinsky-ImageSR-2.0",
        "engine": state.engines.status(),
    })
}

async fn get_settings(State(state): State<SharedState>) -> ApiResult<Json<Value>> {
    Ok(Json(settings_payload(&state)))
}

async fn update_settings(
    State(state): State<SharedState>,
    Json(request): Json<UpdateSettingsRequest>,
) -> ApiResult<Json<Value>> {
    if state.jobs.active_count() > 0 {
        return Err(ApiError::conflict(
            "wait for the active preview or render to finish before changing the model folder",
        ));
    }
    let raw = request.model_dir.unwrap_or_default();
    let normalized = if raw.trim().is_empty() {
        None
    } else {
        Some(
            validate_model_dir(&raw)
                .map_err(ApiError::bad)?
                .to_string_lossy()
                .into_owned(),
        )
    };
    state
        .config
        .save_model_dir(normalized.clone())
        .map_err(ApiError::internal)?;
    state.engines.set_model_dir(normalized);
    state.engines.probe_async();
    Ok(Json(settings_payload(&state)))
}

async fn list_projects(State(state): State<SharedState>) -> ApiResult<Json<Vec<Project>>> {
    let projects = state.store.list_projects()?;
    Ok(Json(projects))
}

async fn create_project(
    State(state): State<SharedState>,
    mut multipart: Multipart,
) -> ApiResult<Response> {
    let mut payload: Option<(String, Vec<u8>)> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad(format!("upload failed: {e}")))?
    {
        let name = field.name().unwrap_or_default().to_string();
        if name != "file" && name != "image" {
            continue;
        }
        let filename = field.file_name().unwrap_or("upload").to_string();
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad(format!("upload failed: {e}")))?;
        payload = Some((filename, bytes.to_vec()));
        break;
    }
    let (filename, bytes) =
        payload.ok_or_else(|| ApiError::bad("expected a multipart field named 'file'"))?;
    let store = state.store.clone();
    let project = tokio::task::spawn_blocking(move || store.create_project(&bytes, &filename))
        .await
        .map_err(|e| ApiError::internal(e))??;
    Ok((StatusCode::CREATED, Json(project)).into_response())
}

async fn get_project(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Project>> {
    Ok(Json(state.store.load_project(&id)?))
}

async fn delete_project(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.store.delete_project(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn source_image(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let path = state.store.source_path(&id)?;
    if !path.is_file() {
        return Err(ApiError::not_found("project not found"));
    }
    let project = state.store.load_project(&id).ok();
    let download = query.contains_key("download").then(|| {
        let name = project
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "image".into());
        format!("{name}-source.png")
    });
    serve_file(path, "image/png", true, download).await
}

async fn project_thumb(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let path = state.store.thumb_path(&id)?;
    serve_file(path, "image/jpeg", true, None).await
}

async fn serve_result(
    State(state): State<SharedState>,
    Path((id, result_id, variant)): Path<(String, String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let (ext, mime) = match variant.as_str() {
        "full" => ("png", "image/png"),
        "preview" => ("preview.jpg", "image/jpeg"),
        "thumb" => ("thumb.jpg", "image/jpeg"),
        _ => return Err(ApiError::not_found("unknown result variant")),
    };
    let path = state.store.result_path(&id, &result_id, ext)?;
    if !path.is_file() {
        return Err(ApiError::not_found("result not found"));
    }
    let download = query.contains_key("download").then(|| {
        let project = state.store.load_project(&id).ok();
        let stem = project
            .map(|p| p.name)
            .unwrap_or_else(|| "scale-me-up".into())
            .replace(['/', '\\', ':'], "-");
        format!("{stem}-{}.png", &result_id[..8.min(result_id.len())])
    });
    serve_file(path, mime, true, download).await
}

async fn serve_file(
    path: PathBuf,
    content_type: &'static str,
    immutable: bool,
    download_name: Option<String>,
) -> ApiResult<Response> {
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| ApiError::not_found("file not found"))?;
    let metadata = file.metadata().await.map_err(ApiError::internal)?;
    let stream = ReaderStream::new(file);
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, metadata.len().to_string())
        .header("x-content-type-options", "nosniff");
    builder = builder.header(
        header::CACHE_CONTROL,
        if immutable {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        },
    );
    if let Some(name) = download_name {
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || " ._-()".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{safe}\"")) {
            builder = builder.header(header::CONTENT_DISPOSITION, value);
        }
    }
    builder
        .body(Body::from_stream(stream))
        .map_err(|e| ApiError::internal(e))
}

fn clamp_rect(project: &Project, rect: Rect) -> ApiResult<Rect> {
    let clamped = rect.clamp(scalemeup_core::Size::new(
        project.source.width,
        project.source.height,
    ));
    if clamped.is_empty() {
        return Err(ApiError::bad("the selection is outside the image"));
    }
    Ok(clamped)
}

async fn create_job(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(request): Json<CreateJobRequest>,
) -> ApiResult<Response> {
    let project = state.store.load_project(&id)?;
    request
        .settings
        .validate()
        .map_err(|e| ApiError::bad(e.to_string()))?;
    let full = Rect::new(0, 0, project.source.width, project.source.height);
    let rect = match request.kind {
        JobKind::Preview => {
            let rect = request
                .rect
                .ok_or_else(|| ApiError::bad("a preview needs a rect"))?;
            Some(clamp_rect(&project, rect)?)
        }
        JobKind::Render => request
            .rect
            .map(|rect| clamp_rect(&project, rect))
            .transpose()?,
    };
    let target = rect.unwrap_or(full);
    if request.kind == JobKind::Preview && (target.w < 8 || target.h < 8) {
        return Err(ApiError::bad("selection must be at least 8 × 8 px"));
    }
    store::validate_output(target, request.settings.scale)
        .map_err(|e| ApiError::bad(e.to_string()))?;

    let label = request
        .label
        .map(|label| label.chars().take(120).collect::<String>())
        .unwrap_or_else(|| match request.kind {
            JobKind::Preview => format!("Preview · {}", request.settings.identity()),
            JobKind::Render => request.settings.identity(),
        });
    let job = Job::new(
        id,
        request.kind,
        label,
        request.settings,
        rect,
        request.include_layers,
        request.batch_id,
    );
    let id = job.id.clone();
    state.jobs.insert(job.clone());
    state.queue.enqueue(id).map_err(ApiError::internal)?;
    Ok((StatusCode::CREATED, Json(job)).into_response())
}

async fn create_batch(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(request): Json<BatchRequest>,
) -> ApiResult<Json<BatchResponse>> {
    let project = state.store.load_project(&id)?;
    if request.settings.is_empty() {
        return Err(ApiError::bad("a batch needs at least one settings entry"));
    }
    if request.settings.len() > 12 {
        return Err(ApiError::bad("a batch can contain at most 12 settings"));
    }
    let full = Rect::new(0, 0, project.source.width, project.source.height);
    let rect = request
        .rect
        .map(|rect| clamp_rect(&project, rect))
        .transpose()?;
    let target = rect.unwrap_or(full);
    let batch_id = uuid::Uuid::new_v4().simple().to_string();
    let mut jobs = Vec::with_capacity(request.settings.len());
    for (index, settings) in request.settings.into_iter().enumerate() {
        settings
            .validate()
            .map_err(|e| ApiError::bad(e.to_string()))?;
        store::validate_output(target, settings.scale).map_err(|e| ApiError::bad(e.to_string()))?;
        let label = request
            .label
            .clone()
            .map(|label| format!("{} · {}", label, settings.identity()))
            .unwrap_or_else(|| format!("Variation {} · {}", index + 1, settings.identity()));
        let job = Job::new(
            id.clone(),
            JobKind::Preview,
            label,
            settings,
            rect,
            request.include_layers,
            Some(batch_id.clone()),
        );
        let job_id = job.id.clone();
        state.jobs.insert(job.clone());
        state.queue.enqueue(job_id).map_err(ApiError::internal)?;
        jobs.push(job);
    }
    Ok(Json(BatchResponse { batch_id, jobs }))
}

async fn list_jobs(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Json<Vec<Job>>> {
    state.store.load_project(&id)?;
    let limit = query
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(80)
        .min(200);
    Ok(Json(state.jobs.list(&id, limit)))
}

async fn get_job(
    State(state): State<SharedState>,
    Path(job_id): Path<String>,
) -> ApiResult<Json<Job>> {
    let job = state
        .jobs
        .get(&job_id)
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    let snapshot = job.lock().clone();
    Ok(Json(snapshot))
}

async fn create_layer(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(request): Json<CreateLayerRequest>,
) -> ApiResult<Json<Project>> {
    let project = state.store.load_project(&id)?;
    request
        .settings
        .validate()
        .map_err(|e| ApiError::bad(e.to_string()))?;
    let rect = clamp_rect(&project, request.rect)?;
    if rect.w < 8 || rect.h < 8 {
        return Err(ApiError::bad("a layer must be at least 8 × 8 px"));
    }
    store::validate_output(rect, request.settings.scale)
        .map_err(|e| ApiError::bad(e.to_string()))?;
    let layer = Layer {
        id: uuid::Uuid::new_v4().simple().to_string(),
        name: request
            .name
            .map(|name| name.trim().chars().take(80).collect())
            .filter(|name: &String| !name.is_empty())
            .unwrap_or_else(|| format!("Region {}", project.layers.len() + 1)),
        rect,
        settings: request.settings,
        enabled: true,
        opacity: request.opacity.clamp(0.0, 1.0),
        feather: request.feather.min(256),
        created_at: now_ms(),
    };
    let updated = state.store.update_project(&id, |project| {
        project.layers.push(layer);
        Ok(())
    })?;
    Ok(Json(updated))
}

async fn update_layer(
    State(state): State<SharedState>,
    Path((id, layer_id)): Path<(String, String)>,
    Json(request): Json<UpdateLayerRequest>,
) -> ApiResult<Json<Project>> {
    let project = state.store.load_project(&id)?;
    if !project.layers.iter().any(|layer| layer.id == layer_id) {
        return Err(ApiError::not_found("layer not found"));
    }
    if let Some(settings) = &request.settings {
        settings
            .validate()
            .map_err(|e| ApiError::bad(e.to_string()))?;
    }
    let rect = match request.rect {
        Some(rect) => {
            let clamped = clamp_rect(&project, rect)?;
            if clamped.w < 8 || clamped.h < 8 {
                return Err(ApiError::bad("a layer must be at least 8 × 8 px"));
            }
            Some(clamped)
        }
        None => None,
    };
    let updated = state.store.update_project(&id, |project| {
        let layer = project
            .layers
            .iter_mut()
            .find(|layer| layer.id == layer_id)
            .ok_or_else(|| anyhow::anyhow!("layer not found"))?;
        if let Some(name) = request.name {
            let name = name.trim().chars().take(80).collect::<String>();
            if !name.is_empty() {
                layer.name = name;
            }
        }
        if let Some(rect) = rect {
            layer.rect = rect;
        }
        if let Some(settings) = request.settings {
            layer.settings = settings;
        }
        if let Some(enabled) = request.enabled {
            layer.enabled = enabled;
        }
        if let Some(opacity) = request.opacity {
            layer.opacity = opacity.clamp(0.0, 1.0);
        }
        if let Some(feather) = request.feather {
            layer.feather = feather.min(256);
        }
        Ok(())
    })?;
    Ok(Json(updated))
}

async fn delete_layer(
    State(state): State<SharedState>,
    Path((id, layer_id)): Path<(String, String)>,
) -> ApiResult<Json<Project>> {
    let project = state.store.load_project(&id)?;
    if !project.layers.iter().any(|layer| layer.id == layer_id) {
        return Err(ApiError::not_found("layer not found"));
    }
    let updated = state.store.update_project(&id, |project| {
        project.layers.retain(|layer| layer.id != layer_id);
        Ok(())
    })?;
    Ok(Json(updated))
}

async fn move_layer(
    State(state): State<SharedState>,
    Path((id, layer_id)): Path<(String, String)>,
    Json(request): Json<MoveLayerRequest>,
) -> ApiResult<Json<Project>> {
    let project = state.store.load_project(&id)?;
    if !project.layers.iter().any(|layer| layer.id == layer_id) {
        return Err(ApiError::not_found("layer not found"));
    }
    if request.direction != "up" && request.direction != "down" {
        return Err(ApiError::bad("direction must be up or down"));
    }
    let updated = state.store.update_project(&id, |project| {
        let index = project
            .layers
            .iter()
            .position(|layer| layer.id == layer_id)
            .ok_or_else(|| anyhow::anyhow!("layer not found"))?;
        let other = match request.direction.as_str() {
            "up" if index + 1 < project.layers.len() => Some(index + 1),
            "down" if index > 0 => Some(index - 1),
            "up" | "down" => None,
            _ => None,
        };
        if let Some(other) = other {
            project.layers.swap(index, other);
        }
        Ok(())
    })?;
    Ok(Json(updated))
}
