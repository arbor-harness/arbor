//! Arbor in a browser tab: the same application the desktop window shows, served on this
//! machine only. Useful for developing the interface, and for running Arbor on a machine
//! without a display.
//!
//! Whoever can reach this server can run agents, and agents can run commands. So it listens on
//! the loopback address only and every connection must present the token printed at startup.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use arbor_core::Provider;
use arbor_core::claude::ClaudeCode;
use arbor_core::codex::Codex;
use arbor_core::gemini::Gemini;
use arbor_core::hub::{Command, Hub, HubConfig, Update};
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use clap::Parser;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tower_http::services::{ServeDir, ServeFile};

/// Serve Arbor to a browser on this machine.
#[derive(Debug, Parser)]
#[command(name = "arbor-server", version)]
struct Cli {
    /// Port to listen on, on 127.0.0.1 only.
    #[arg(long, default_value_t = 4317)]
    port: u16,

    /// The built interface to serve (the `dist` folder of `desktop`).
    #[arg(long, value_name = "DIR", default_value = "desktop/dist")]
    ui: PathBuf,

    /// Folder offered for new features.
    #[arg(short = 'C', long, value_name = "DIR", default_value = ".")]
    cwd: PathBuf,

    /// File the board is saved in.
    #[arg(long, value_name = "FILE", default_value = "arbor-board.json")]
    board: PathBuf,

    /// The Claude Code executable.
    #[arg(
        long,
        env = "ARBOR_CLAUDE_BIN",
        value_name = "PATH",
        default_value = "claude"
    )]
    claude_bin: PathBuf,

    /// The Codex executable.
    #[arg(
        long,
        env = "ARBOR_CODEX_BIN",
        value_name = "PATH",
        default_value = "codex"
    )]
    codex_bin: PathBuf,

    /// The Antigravity CLI's executable, which Gemini runs through.
    #[arg(
        long,
        env = "ARBOR_GEMINI_BIN",
        value_name = "PATH",
        default_value = "agy"
    )]
    gemini_bin: PathBuf,

    /// An extra setting for Codex, as its own `-c` option takes it. Repeat for several.
    #[arg(long = "codex-config", value_name = "KEY=VALUE")]
    codex_config: Vec<String>,

    /// Let agents be billed per token: Claude Code may see ANTHROPIC_API_KEY, Codex may run
    /// while logged in with an API key instead of a ChatGPT account, and Antigravity may see
    /// GEMINI_API_KEY.
    #[arg(long)]
    allow_api_key: bool,

    /// Use this access token instead of a random one. For scripted use on a trusted machine.
    #[arg(
        long,
        env = "ARBOR_TOKEN",
        value_name = "TOKEN",
        hide_env_values = true
    )]
    token: Option<String>,

    /// Also accept connections from the interface's development server at this origin,
    /// e.g. http://localhost:5173.
    #[arg(long, value_name = "ORIGIN")]
    dev_origin: Option<String>,

    /// Where dictation keeps its speech model and settings. Dictation records from this
    /// machine's microphone, which is the machine the browser is on.
    #[cfg(feature = "dictation")]
    #[arg(long, value_name = "DIR")]
    speech_dir: Option<PathBuf>,
}

struct App {
    hub: Hub,
    token: String,
    /// Origins a browser may connect from.
    origins: Vec<String>,
    #[cfg(feature = "dictation")]
    voice: arbor_voice::Voice,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let cwd = cli
        .cwd
        .canonicalize()
        .with_context(|| format!("folder {}", cli.cwd.display()))?;
    let token = match cli.token {
        Some(token) if token.len() >= 16 => token,
        Some(_) => anyhow::bail!("--token must be at least 16 characters"),
        None => random_token()?,
    };

    let providers: Vec<Arc<dyn Provider>> = vec![
        Arc::new(ClaudeCode {
            binary: cli.claude_bin,
            subscription_only: !cli.allow_api_key,
            ..ClaudeCode::default()
        }),
        Arc::new(Codex {
            binary: cli.codex_bin,
            subscription_only: !cli.allow_api_key,
            config: cli.codex_config,
            ..Codex::default()
        }),
        Arc::new(Gemini {
            binary: cli.gemini_bin,
            subscription_only: !cli.allow_api_key,
            ..Gemini::default()
        }),
    ];
    let hub = Hub::start(HubConfig {
        providers,
        store: cli.board,
        default_cwd: cwd.display().to_string(),
    });

    let mut origins = vec![
        format!("http://127.0.0.1:{}", cli.port),
        format!("http://localhost:{}", cli.port),
    ];
    origins.extend(cli.dev_origin);
    let app = Arc::new(App {
        hub: hub.clone(),
        token: token.clone(),
        origins,
        #[cfg(feature = "dictation")]
        voice: arbor_voice::Voice::start(arbor_voice::VoiceConfig::on_this_machine(
            cli.speech_dir.unwrap_or_else(arbor_voice::default_dir),
        )),
    });

    let index = cli.ui.join("index.html");
    let router = Router::new()
        .route("/ws", get(connect))
        .fallback_service(ServeDir::new(&cli.ui).fallback(ServeFile::new(index)))
        .with_state(app);

    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, cli.port));
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("listening on {address}"))?;
    println!("Arbor is at http://{address}/#token={token}");
    println!("Keep that link to yourself: it controls agents that can run commands here.");

    axum::serve(listener, router)
        .with_graceful_shutdown(stop_signal())
        .await?;
    hub.shutdown().await;
    Ok(())
}

fn random_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no random source: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

async fn stop_signal() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate()).expect("signal handler");
        tokio::select! {
            _ = interrupt => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = interrupt.await;
}

#[derive(Deserialize)]
struct Access {
    #[serde(default)]
    token: String,
}

async fn connect(
    State(app): State<Arc<App>>,
    Query(access): Query<Access>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !same(access.token.as_bytes(), app.token.as_bytes()) {
        return (StatusCode::UNAUTHORIZED, "missing or wrong token").into_response();
    }
    // A browser always says which page is connecting. Refusing other pages stops a website
    // from driving Arbor even if it somehow learned the token.
    if let Some(origin) = headers.get(header::ORIGIN) {
        let allowed = origin
            .to_str()
            .is_ok_and(|origin| app.origins.iter().any(|allowed| allowed == origin));
        if !allowed {
            return (
                StatusCode::FORBIDDEN,
                "connections from this page are not allowed",
            )
                .into_response();
        }
    }
    upgrade.on_upgrade(move |socket| serve(socket, app))
}

/// Compare without stopping at the first difference, so timing says nothing about the token.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// One interface's connection: answer its requests and pass on every update.
async fn serve(mut socket: WebSocket, app: Arc<App>) {
    let mut updates = app.hub.subscribe();
    #[cfg(feature = "dictation")]
    let mut heard = app.voice.subscribe();
    loop {
        // Without dictation there is nothing to hear, ever.
        #[cfg(feature = "dictation")]
        let dictation = heard.recv();
        #[cfg(not(feature = "dictation"))]
        let dictation = std::future::pending::<Result<Value, RecvError>>();

        let reply = tokio::select! {
            update = updates.recv() => match update {
                Ok(update) => update_message(&update),
                // Too far behind to catch up from updates: the interface starts over.
                Err(RecvError::Lagged(_)) => json!({ "resync": true }),
                Err(RecvError::Closed) => break,
            },
            update = dictation => match update {
                Ok(update) => json!({ "voice": update }),
                // A missed loudness reading or two is of no consequence.
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => match request(&app, text.as_str()).await {
                    Some(reply) => reply,
                    None => continue,
                },
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => continue,
            },
        };
        if socket
            .send(Message::Text(reply.to_string().into()))
            .await
            .is_err()
        {
            break;
        }
    }
}

fn update_message(update: &Update) -> Value {
    json!({ "update": update })
}

/// What dictation is doing, or why there is none.
async fn voice_status(app: &App) -> Result<Value, String> {
    #[cfg(feature = "dictation")]
    return match app.voice.status().await {
        Some(status) => Ok(serde_json::to_value(status).unwrap_or(Value::Null)),
        None => Err("Arbor is shutting down".to_owned()),
    };
    #[cfg(not(feature = "dictation"))]
    {
        let _ = app;
        Ok(json!({ "unavailable": "This copy of Arbor was built without dictation." }))
    }
}

fn voice_command(app: &App, command: Value) -> Result<Value, String> {
    #[cfg(feature = "dictation")]
    return serde_json::from_value::<arbor_voice::VoiceCommand>(command)
        .map(|command| {
            app.voice.command(command);
            Value::Null
        })
        .map_err(|error| format!("not a dictation command: {error}"));
    #[cfg(not(feature = "dictation"))]
    {
        let _ = (app, command);
        Err("This copy of Arbor was built without dictation.".to_owned())
    }
}

/// Handle `{"id": n, "method": "snapshot"}`, `{"id": n, "method": "command", "command": …}`,
/// the same pair for dictation, `voice_status` and `voice`, and
/// `{"id": n, "method": "read_document", "folder": …, "path": …}` for a Markdown file, and
/// `{"id": n, "method": "read_changes", "folder": …, "scope": …}` for what changed in a folder.
/// An image goes in with `{"id": n, "method": "keep_image", "name": …, "data": …}`, in base64,
/// and is read back with `{"id": n, "method": "read_image", "image": …}`.
async fn request(app: &App, text: &str) -> Option<Value> {
    let hub = &app.hub;
    let request: Value = serde_json::from_str(text).ok()?;
    let id = request.get("id")?.clone();
    let result = match request.get("method").and_then(Value::as_str) {
        Some("voice_status") => voice_status(app).await,
        Some("voice") => voice_command(app, request.get("command").cloned().unwrap_or(Value::Null)),
        Some("snapshot") => match hub.snapshot().await {
            Some(snapshot) => Ok(serde_json::to_value(snapshot).unwrap_or(Value::Null)),
            None => Err("Arbor is shutting down".to_owned()),
        },
        Some("command") => {
            let command = request.get("command").cloned().unwrap_or(Value::Null);
            serde_json::from_value::<Command>(command)
                .map(|command| {
                    hub.command(command);
                    Value::Null
                })
                .map_err(|error| format!("not a command: {error}"))
        }
        Some("read_document") => {
            let field = |name| {
                request
                    .get(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            };
            arbor_core::document::read(field("folder"), field("path"))
                .await
                .map(|document| serde_json::to_value(document).unwrap_or(Value::Null))
        }
        Some("keep_image") => {
            let field = |name| {
                request
                    .get(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            };
            hub.keep_image(field("name"), field("data"))
                .await
                .map(|image| serde_json::to_value(image).unwrap_or(Value::Null))
        }
        Some("read_image") => {
            let image = request
                .get("image")
                .and_then(Value::as_str)
                .unwrap_or_default();
            hub.read_image(image).await.map(Value::String)
        }
        Some("read_changes") => {
            let folder = request
                .get("folder")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let scope = request.get("scope").cloned().unwrap_or(Value::Null);
            match serde_json::from_value::<arbor_core::changes::Scope>(scope) {
                Ok(scope) => arbor_core::changes::read(folder, &scope)
                    .await
                    .map(|changes| serde_json::to_value(changes).unwrap_or(Value::Null)),
                Err(error) => Err(format!("not a scope: {error}")),
            }
        }
        _ => Err("unknown method".to_owned()),
    };
    Some(match result {
        Ok(result) => json!({ "id": id, "result": result }),
        Err(error) => json!({ "id": id, "error": error }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_must_match_exactly() {
        assert!(same(b"abcdef", b"abcdef"));
        assert!(!same(b"abcdef", b"abcdeg"));
        assert!(!same(b"abcdef", b"abcde"));
        assert!(!same(b"", b"abcdef"));
    }

    #[test]
    fn random_tokens_are_long_and_differ() {
        let (a, b) = (random_token().unwrap(), random_token().unwrap());
        assert_eq!(a.len(), 48);
        assert_ne!(a, b);
    }
}
