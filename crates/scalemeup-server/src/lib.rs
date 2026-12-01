mod api;
mod config;
mod engine;
mod export;
mod jobs;
mod model;
mod render;
mod state;
mod store;
mod web;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tower_http::compression::CompressionLayer;
use tower_http::trace::TraceLayer;

use crate::config::ConfigStore;
use crate::engine::{EngineConfig, EngineManager};
use crate::jobs::{JobQueue, JobRegistry};
use crate::render::Renderer;
use crate::state::AppState;
use crate::store::Store;

pub use engine::EngineStatus;

/// Where the local studio should keep its state and which loopback address it
/// should listen on. Port 0 asks the operating system for a free port.
#[derive(Clone, Debug)]
pub struct ServeOptions {
    pub bind: String,
    pub port: u16,
    pub data: PathBuf,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1".into(),
            port: 0,
            data: PathBuf::from("data"),
        }
    }
}

/// A running local studio. The browser binary uses [`LocalServer::wait`]; the
/// desktop shell keeps it alive and calls [`LocalServer::stop`] on exit.
pub struct LocalServer {
    url: String,
    engine: Arc<EngineManager>,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<Result<()>>,
}

impl LocalServer {
    pub async fn start(options: ServeOptions) -> Result<Self> {
        let data = options.data;
        let store =
            Arc::new(Store::new(data.clone()).context("could not open the data directory")?);
        let studio_config = Arc::new(ConfigStore::load(&data));
        let mut engine_cfg = EngineConfig::from_env();
        engine_cfg.model = studio_config.model_dir();
        let engines = EngineManager::new(engine_cfg, Arc::clone(&store));
        engines.probe_async();

        let jobs = JobRegistry::new();
        let renderer = Renderer::new(
            Arc::clone(&store),
            Arc::clone(&engines),
            Arc::clone(&jobs),
            Arc::clone(&studio_config),
        );
        let queue = JobQueue::start(renderer);
        let state = AppState::new(
            Arc::clone(&store),
            Arc::clone(&engines),
            jobs,
            queue,
            studio_config,
        );

        let app = axum::Router::new()
            .nest("/api", api::router())
            .fallback(web::handler)
            .layer(CompressionLayer::new())
            .layer(TraceLayer::new_for_http())
            .with_state(state);

        let address = format!("{}:{}", options.bind, options.port);
        let listener = TcpListener::bind(&address)
            .await
            .with_context(|| format!("could not bind {address}"))?;
        let local = listener.local_addr()?;
        let url = format!("http://{local}");
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
                .context("server error")
        });

        Ok(Self {
            url,
            engine: engines,
            shutdown: Some(shutdown),
            task,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn engine_status(&self) -> EngineStatus {
        self.engine.status()
    }

    pub fn stop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }

    pub async fn wait(&mut self) -> Result<()> {
        match (&mut self.task).await {
            Ok(result) => result,
            Err(error) => Err(anyhow!("server task stopped: {error}")),
        }
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn scratch() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("smu-server-{stamp}"));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[tokio::test]
    async fn binds_a_free_loopback_port_and_serves_health() {
        let data = scratch();
        let mut server = LocalServer::start(ServeOptions {
            bind: "127.0.0.1".into(),
            port: 0,
            data: data.clone(),
        })
        .await
        .unwrap();
        let url = server.url().to_string();
        assert!(url.starts_with("http://127.0.0.1:"));

        let address = url.strip_prefix("http://").unwrap();
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream
            .write_all(b"GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.contains("\"version\""), "{response}");
        server.stop();
        let _ = server.wait().await;
        std::fs::remove_dir_all(data).ok();
    }
}
