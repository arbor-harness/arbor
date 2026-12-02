//! Arbor's desktop window. Everything the app does lives in `arbor-core`; this starts it, shows
//! the interface in a native window, and passes messages between the two.

// No console window alongside the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod shell_env;

use std::path::PathBuf;
use std::sync::Arc;

use arbor_core::Provider;
use arbor_core::claude::ClaudeCode;
use arbor_core::codex::Codex;
use arbor_core::hub::{Command, Hub, HubConfig, Snapshot};
use tauri::{Emitter, Manager, RunEvent};
use tokio::sync::broadcast::error::RecvError;

/// Everything the interface needs to draw from nothing.
#[tauri::command]
async fn snapshot(hub: tauri::State<'_, Hub>) -> Result<Snapshot, String> {
    hub.snapshot()
        .await
        .ok_or_else(|| "Arbor is shutting down.".to_owned())
}

/// Something the person did in the interface.
#[tauri::command]
fn command(hub: tauri::State<'_, Hub>, command: Command) {
    hub.command(command);
}

fn main() {
    // Before the window opens: where the CLIs are, and the PATH their agents should see.
    let path = shell_env::agent_path(&["claude", "codex"]);
    let locate = |name: &str, variable: &str| {
        std::env::var_os(variable)
            .map(PathBuf::from)
            .or_else(|| shell_env::find(name, &path))
            .unwrap_or_else(|| PathBuf::from(name))
    };
    let claude = ClaudeCode {
        binary: locate("claude", "ARBOR_CLAUDE_BIN"),
        env: vec![("PATH".to_owned(), path.clone())],
        ..ClaudeCode::default()
    };
    let codex = Codex {
        binary: locate("codex", "ARBOR_CODEX_BIN"),
        env: vec![("PATH".to_owned(), path.clone())],
        // Extra Codex settings, one `key=value` per line, for trying things out.
        config: std::env::var("ARBOR_CODEX_CONFIG")
            .map(|settings| {
                settings
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        ..Codex::default()
    };
    let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(claude), Arc::new(codex)];

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            let paths = app.path();
            let store = match std::env::var_os("ARBOR_BOARD") {
                Some(file) => PathBuf::from(file),
                None => paths.app_data_dir()?.join("board.json"),
            };
            let default_cwd = std::env::var_os("ARBOR_DEFAULT_FOLDER")
                .map(PathBuf::from)
                .or_else(|| paths.home_dir().ok())
                .map(|dir| dir.display().to_string())
                .unwrap_or_default();

            // The hub's tasks live on Tauri's async runtime.
            let hub = tauri::async_runtime::block_on(async {
                Hub::start(HubConfig {
                    providers,
                    store,
                    default_cwd,
                })
            });

            // Pass every change on to the interface.
            let mut updates = hub.subscribe();
            let window = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let sent = match updates.recv().await {
                        Ok(update) => window.emit("arbor://update", &update),
                        // Too far behind to catch up: the interface fetches everything afresh.
                        Err(RecvError::Lagged(_)) => window.emit("arbor://resync", ()),
                        Err(RecvError::Closed) => break,
                    };
                    if sent.is_err() {
                        break;
                    }
                }
            });
            app.manage(hub);

            // Being told to quit from outside (logging out, `kill`) goes through the same exit
            // as closing the window, so the agents are stopped either way.
            #[cfg(unix)]
            {
                use tokio::signal::unix::{SignalKind, signal};
                let app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let (Ok(mut terminate), Ok(mut interrupt), Ok(mut hangup)) = (
                        signal(SignalKind::terminate()),
                        signal(SignalKind::interrupt()),
                        signal(SignalKind::hangup()),
                    ) else {
                        return;
                    };
                    tokio::select! {
                        _ = terminate.recv() => {}
                        _ = interrupt.recv() => {}
                        _ = hangup.recv() => {}
                    }
                    app.exit(0);
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![snapshot, command])
        .build(tauri::generate_context!())
        .expect("Arbor could not start");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            // Agents must not outlive the app: stop them and wait until they have gone.
            if let Some(hub) = app.try_state::<Hub>() {
                tauri::async_runtime::block_on(hub.shutdown());
            }
        }
    });
}
