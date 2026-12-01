use std::path::PathBuf;

use clap::Parser;
use scalemeup_server::{LocalServer, ServeOptions};

#[derive(Debug, Parser)]
#[command(
    name = "scale-me-up",
    version,
    about = "Local Kandinsky ImageSR studio: regions, layers, batches, browser.",
    long_about = None
)]
struct Cli {
    /// Port for the local studio. 0 asks the system for a free port.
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
    let mut server = LocalServer::start(ServeOptions {
        bind: cli.bind,
        port: cli.port,
        data: data.clone(),
    })
    .await?;
    let url = server.url().to_string();
    let status = server.engine_status();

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

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            println!("\n  stopping.");
            server.stop();
        }
        result = server.wait() => {
            result?;
            return Ok(());
        }
    }
    let _ = server.wait().await;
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
