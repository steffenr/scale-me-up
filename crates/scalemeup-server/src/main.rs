mod api;
mod config;
mod engine;
mod jobs;
mod model;
mod render;
mod state;
mod store;
mod web;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use tower_http::compression::CompressionLayer;
use tower_http::trace::TraceLayer;

use crate::config::ConfigStore;
use crate::engine::{EngineConfig, EngineManager};
use crate::jobs::{JobQueue, JobRegistry};
use crate::render::Renderer;
use crate::state::AppState;
use crate::store::Store;

#[derive(Debug, Parser)]
#[command(
    name = "scale-me-up",
    version,
    about = "Local Kandinsky ImageSR studio: regions, layers, batches, browser.",
    long_about = None
)]
struct Cli {
    /// Port for the local studio.
    #[arg(short, long, default_value_t = 7777, env = "SMU_PORT")]
    port: u16,
    /// Interface to bind. Keep the default unless you deliberately want LAN access.
    #[arg(long, default_value = "127.0.0.1", env = "SMU_BIND")]
    bind: String,
    /// Data directory for projects, results and the tile cache.
    #[arg(long, env = "SMU_DATA")]
    data: Option<PathBuf>,
    /// Open the studio in the default browser.
    #[arg(long)]
    open: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = std::env::var("RUST_LOG")
        .unwrap_or_else(|_| "scale_me_up=info,tower_http=warn,info".into());
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(filter))
        .with_target(false)
        .compact()
        .init();

    let cli = Cli::parse();
    let data = cli.data.unwrap_or_else(|| PathBuf::from("data"));
    let store = Arc::new(Store::new(data.clone()).context("could not open the data directory")?);
    let studio_config = Arc::new(ConfigStore::load(&data));
    let mut engine_cfg = EngineConfig::from_env();
    engine_cfg.model = studio_config.model_dir();
    let engines = EngineManager::new(engine_cfg, Arc::clone(&store));
    engines.probe_async();

    let jobs = JobRegistry::new();
    let renderer = Renderer::new(Arc::clone(&store), Arc::clone(&engines), Arc::clone(&jobs));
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

    let address = format!("{}:{}", cli.bind, cli.port);
    let listener = tokio::net::TcpListener::bind(&address)
        .await
        .with_context(|| format!("could not bind {address}"))?;
    let local = listener.local_addr()?;
    let url = format!("http://{local}");
    let status = engines.status();

    println!();
    println!("  scale-me-up {}", env!("CARGO_PKG_VERSION"));
    println!("  {url}");
    println!("  data      {}", data.display());
    println!("  engine    {} — {}", status.state, status.detail);
    if status.state == "missing" {
        println!("            open Settings → Model folder and choose your downloaded snapshot");
    }
    println!();

    if cli.open {
        let url = url.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(350));
            open_browser(&url);
        });
    }

    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            println!("\n  stopping.");
        })
        .await
        .context("server error")?;
    Ok(())
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(target_os = "windows")]
    let program = "explorer";
    #[cfg(all(unix, not(target_os = "macos")))]
    let program = "xdg-open";
    let _ = std::process::Command::new(program).arg(url).spawn();
}
