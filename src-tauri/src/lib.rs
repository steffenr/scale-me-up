use std::sync::Mutex;

use scalemeup_server::{LocalServer, ServeOptions};
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

struct StudioServer(Mutex<Option<LocalServer>>);

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .on_window_event(|_window, _event| {
            #[cfg(target_os = "macos")]
            if let tauri::WindowEvent::CloseRequested { api, .. } = _event {
                api.prevent_close();
                let _ = _window.hide();
            }
        })
        .setup(|app| {
            let data = match std::env::var_os("SMU_DATA") {
                Some(value) if !value.is_empty() => std::path::PathBuf::from(value),
                _ => app.path().app_data_dir()?,
            };
            std::fs::create_dir_all(&data)?;

            let server = tauri::async_runtime::block_on(LocalServer::start(ServeOptions {
                bind: "127.0.0.1".into(),
                port: 0,
                data,
            }))
            .map_err(|error| anyhow::anyhow!("could not start the studio server: {error}"))?;
            let url = server.url().to_string();
            app.manage(StudioServer(Mutex::new(Some(server))));

            let target = url
                .parse()
                .map_err(|error| anyhow::anyhow!("invalid studio URL: {error}"))?;
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(target))
                .title("scale me up")
                .inner_size(1400.0, 900.0)
                .min_inner_size(960.0, 620.0)
                .resizable(true)
                .center()
                .theme(Some(tauri::Theme::Dark))
                .background_color(tauri::window::Color(12, 14, 11, 255))
                .disable_drag_drop_handler()
                .on_download(|_webview, _event| true)
                .on_navigation(|url| {
                    if is_local_studio(url) {
                        true
                    } else {
                        open_external(url.as_str());
                        false
                    }
                })
                .on_new_window(|url, _features| {
                    if !is_local_studio(&url) {
                        open_external(url.as_str());
                    }
                    tauri::webview::NewWindowResponse::Deny
                })
                .build()?;
            window.set_focus()?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building the desktop shell");

    app.run(|app_handle, event| match event {
        RunEvent::Exit => {
            if let Some(state) = app_handle.try_state::<StudioServer>() {
                if let Ok(mut guard) = state.0.lock() {
                    if let Some(mut server) = guard.take() {
                        server.stop();
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            if let Some(window) = app_handle.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
        _ => {}
    });
}

fn is_local_studio(url: &tauri::Url) -> bool {
    url.scheme() == "http" && url.host_str() == Some("127.0.0.1")
}

fn open_external(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };
    let _ = command.spawn();
}
