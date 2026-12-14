//! Arbor's desktop window. Everything the app does lives in `arbor-core`; this starts it, shows
//! the interface in a native window, and passes messages between the two.

// No console window alongside the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod brought;
#[cfg(target_os = "linux")]
mod desktop_entry;
mod neighbours;
mod network;
mod phone;
mod shell_env;

use std::path::PathBuf;
use std::sync::Arc;

use arbor_core::Provider;
use arbor_core::claude::ClaudeCode;
use arbor_core::codex::Codex;
use arbor_core::gemini::Gemini;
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

/// A Markdown file, to be shown formatted. `folder` is what a relative `path` is relative to.
#[tauri::command]
async fn read_document(
    folder: String,
    path: String,
) -> Result<arbor_core::document::Document, String> {
    arbor_core::document::read(&folder, &path).await
}

/// A picture an agent made, as a `data:` address to be shown. `folder` is what a relative
/// `path` is relative to.
#[tauri::command]
async fn read_picture(folder: String, path: String) -> Result<String, String> {
    arbor_core::document::picture(&folder, &path).await
}

/// Keep an image or other file the person put in with what they said: `data` is it in base64,
/// `name` what their file was called.
#[tauri::command]
async fn keep_image(
    hub: tauri::State<'_, Hub>,
    name: String,
    data: String,
) -> Result<arbor_core::images::Image, String> {
    hub.keep_image(&name, &data).await
}

/// A kept image as a `data:` address, to be shown.
#[tauri::command]
async fn read_image(hub: tauri::State<'_, Hub>, image: String) -> Result<String, String> {
    hub.read_image(&image).await
}

/// A feature's conversation as a story to read through, for one that was put away.
#[tauri::command]
async fn read_story(
    hub: tauri::State<'_, Hub>,
    card: u64,
) -> Result<Vec<arbor_core::history::StoryLine>, String> {
    Ok(hub.read_story(card).await)
}

/// What a feature's agents used, split by agent and by model; every feature's with no `card`.
#[tauri::command]
async fn read_spend(
    hub: tauri::State<'_, Hub>,
    card: Option<u64>,
) -> Result<Vec<arbor_core::spend::FeatureSpend>, String> {
    hub.read_spend(card).await
}

/// What changed in the repository `folder` is in, to be reviewed.
#[tauri::command]
async fn read_changes(
    folder: String,
    scope: arbor_core::changes::Scope,
) -> Result<arbor_core::changes::Changes, String> {
    arbor_core::changes::read(&folder, &scope).await
}

/// What dictation is doing, or why there is none.
#[cfg(feature = "dictation")]
#[tauri::command]
async fn voice_status(
    voice: tauri::State<'_, arbor_voice::Voice>,
) -> Result<arbor_voice::VoiceStatus, String> {
    voice
        .status()
        .await
        .ok_or_else(|| "Arbor is shutting down.".to_owned())
}

/// Something the person asked of dictation.
#[cfg(feature = "dictation")]
#[tauri::command]
fn voice(voice: tauri::State<'_, arbor_voice::Voice>, command: arbor_voice::VoiceCommand) {
    voice.command(command);
}

/// Whether a phone may reach Arbor, and the link it opens when it may.
#[tauri::command]
async fn phone_status(
    phone: tauri::State<'_, Arc<phone::Phone>>,
) -> Result<phone::PhoneStatus, ()> {
    Ok(phone.status().await)
}

/// Let a phone on the same network reach Arbor, or stop letting it.
#[tauri::command]
async fn phone_set(
    phone: tauri::State<'_, Arc<phone::Phone>>,
    on: bool,
) -> Result<phone::PhoneStatus, ()> {
    Ok(phone.set(on).await)
}

/// Make the link a phone was given stop working, and give a new one.
#[tauri::command]
async fn phone_renew(phone: tauri::State<'_, Arc<phone::Phone>>) -> Result<phone::PhoneStatus, ()> {
    Ok(phone.renew().await)
}

#[cfg(not(feature = "dictation"))]
#[tauri::command]
fn voice_status() -> serde_json::Value {
    serde_json::json!({ "unavailable": "This copy of Arbor was built without dictation." })
}

#[cfg(not(feature = "dictation"))]
#[tauri::command]
fn voice(command: serde_json::Value) {
    let _ = command;
}

fn main() {
    // Before the window opens: where the CLIs are, and the PATH their agents should see.
    let path = shell_env::agent_path(&["claude", "codex", "agy"]);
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
    let gemini = Gemini {
        binary: locate("agy", "ARBOR_GEMINI_BIN"),
        env: vec![("PATH".to_owned(), path.clone())],
        ..Gemini::default()
    };
    let providers: Vec<Arc<dyn Provider>> =
        vec![Arc::new(claude), Arc::new(codex), Arc::new(gemini)];

    // Before the window opens, so the desktop knows whose window it is and shows Arbor's icon.
    // A development build is not offered as something to launch: it needs its dev server.
    #[cfg(target_os = "linux")]
    desktop_entry::register(!tauri::is_dev());

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("stay")
                .on_navigation(|_, url| {
                    let stays = stays_in_window(url);
                    if !stays {
                        let _ = tauri_plugin_opener::open_url(url.as_str(), None::<&str>);
                    }
                    stays
                })
                .build(),
        )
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
            // What a phone is given is kept beside the board.
            let phone_file = store.with_file_name("phone.json");
            let hub = tauri::async_runtime::block_on(async {
                Hub::start(HubConfig {
                    providers,
                    store,
                    default_cwd,
                })
            });
            let phone = tauri::async_runtime::block_on(phone::Phone::start(
                hub.clone(),
                phone::ui(app.handle().clone()),
                phone_file,
            ));
            app.manage(phone);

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

            // Dictation keeps its speech model beside the board, and reports as it goes.
            #[cfg(feature = "dictation")]
            {
                let speech = match std::env::var_os("ARBOR_SPEECH_DIR") {
                    Some(dir) => PathBuf::from(dir),
                    None => paths.app_data_dir()?.join("speech"),
                };
                let voice = tauri::async_runtime::block_on(async {
                    arbor_voice::Voice::start(arbor_voice::VoiceConfig::on_this_machine(speech))
                });
                let mut heard = voice.subscribe();
                let window = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        match heard.recv().await {
                            Ok(update) => {
                                if window.emit("arbor://voice", &update).is_err() {
                                    break;
                                }
                            }
                            // A missed loudness reading or two is of no consequence.
                            Err(RecvError::Lagged(_)) => {}
                            Err(RecvError::Closed) => break,
                        }
                    }
                });
                app.manage(voice);
            }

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
        .invoke_handler(tauri::generate_handler![
            snapshot,
            command,
            read_document,
            read_picture,
            read_changes,
            keep_image,
            read_image,
            brought::read_image_file,
            brought::clipboard_image,
            brought::clipboard_files,
            read_story,
            read_spend,
            voice_status,
            voice,
            phone_status,
            phone_set,
            phone_renew
        ])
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

/// Whether the window may go to `url`: Arbor's own pages, and Arbor on another computer of
/// the home network. Anything else on the web belongs in the person's browser, since the
/// window has no way back from it.
fn stays_in_window(url: &tauri::Url) -> bool {
    use std::net::IpAddr;
    if !matches!(url.scheme(), "http" | "https") {
        return true;
    }
    let Some(host) = url.host_str() else {
        return true;
    };
    match host.trim_matches(['[', ']']).parse() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback() || matches!(ip.segments()[0] & 0xfe00, 0xfc00 | 0xfe00)
        }
        Err(_) => host == "localhost" || host.ends_with(".localhost"),
    }
}

#[cfg(test)]
mod stay_tests {
    use super::stays_in_window;

    fn stays(url: &str) -> bool {
        stays_in_window(&url.parse().unwrap())
    }

    #[test]
    fn only_arbor_itself_keeps_the_window() {
        assert!(stays("tauri://localhost/"));
        assert!(stays("http://tauri.localhost/"));
        assert!(stays("http://localhost:5173/"));
        assert!(stays("http://192.168.1.41:51000/"));
        assert!(!stays("https://github.com/arbor-harness/arbor/pull/32"));
        assert!(!stays("http://8.8.8.8/"));
    }
}
