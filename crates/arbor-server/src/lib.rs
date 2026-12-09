//! Arbor's interface served over HTTP and a WebSocket: to a browser tab on this machine by the
//! `arbor-server` program, and to a phone on the same network by the desktop app.
//!
//! Whoever can reach this can run agents, and agents can run commands. So every connection must
//! present the access token, and must come from where [`Callers`] says it may.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use arbor_core::hub::{Command, Hub, Update};
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tower_http::services::{ServeDir, ServeFile};

/// Who may connect, besides knowing the token.
#[derive(Debug, Clone)]
pub enum Callers {
    /// Pages served from these origins only, e.g. `http://127.0.0.1:4317`.
    Origins(Vec<String>),
    /// Devices on the same private network as this machine, and nothing further away.
    Network,
}

/// One file of the interface.
pub struct File {
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// Gives the file at a path, when there is one.
pub type Files = dyn Fn(&str) -> Option<File> + Send + Sync;

/// Where the interface's files come from.
#[derive(Clone)]
pub enum Ui {
    /// A folder on disk: the `dist` folder of `desktop`.
    Folder(PathBuf),
    /// Asked for by path, with any query, e.g. `/assets/index.js`. Called off the async runtime.
    Files(Arc<Files>),
}

/// Everything a connection needs.
pub struct Served {
    hub: Hub,
    token: String,
    callers: Callers,
    ui: Ui,
    /// Turns true when serving is over: every connection then closes.
    stop: watch::Receiver<bool>,
    connected: AtomicUsize,
    /// What to say of dictation where there is none.
    no_voice: String,
    /// This computer's name and the others on the network that can be switched to, where
    /// somebody keeps track of them.
    computers: Option<Arc<dyn Fn() -> Value + Send + Sync>>,
    #[cfg(feature = "dictation")]
    voice: Option<arbor_voice::Voice>,
}

impl Served {
    pub fn new(
        hub: Hub,
        token: String,
        callers: Callers,
        ui: Ui,
        stop: watch::Receiver<bool>,
    ) -> Self {
        Self {
            hub,
            token,
            callers,
            ui,
            stop,
            connected: AtomicUsize::new(0),
            no_voice: "This copy of Arbor was built without dictation.".to_owned(),
            computers: None,
            #[cfg(feature = "dictation")]
            voice: None,
        }
    }

    /// Offer no dictation, and say why to whoever asks for it.
    pub fn without_voice(mut self, why: &str) -> Self {
        self.no_voice = why.to_owned();
        self
    }

    /// Offer dictation, which records from the microphone of the machine this runs on.
    #[cfg(feature = "dictation")]
    pub fn with_voice(mut self, voice: arbor_voice::Voice) -> Self {
        self.voice = Some(voice);
        self
    }

    /// Answer `computers` with what this says: `{"name": …, "others": [{"name", "address"}]}`.
    pub fn with_computers(mut self, computers: Arc<dyn Fn() -> Value + Send + Sync>) -> Self {
        self.computers = Some(computers);
        self
    }

    /// How many interfaces are connected right now.
    pub fn connected(&self) -> usize {
        self.connected.load(Ordering::Relaxed)
    }
}

/// A token nobody could guess.
pub fn random_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no random source: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Serve until `served`'s stop turns true, then close every connection.
pub async fn run(listener: tokio::net::TcpListener, served: Arc<Served>) -> std::io::Result<()> {
    let mut stop = served.stop.clone();
    let router = match &served.ui {
        Ui::Folder(folder) => {
            let index = folder.join("index.html");
            Router::new()
                .route("/ws", get(connect))
                .fallback_service(ServeDir::new(folder).fallback(ServeFile::new(index)))
        }
        Ui::Files(_) => Router::new().route("/ws", get(connect)).fallback(file),
    }
    .with_state(served);
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move { stopped(&mut stop).await })
    .await
}

/// A file of the interface, or its front page for any address that is not a file.
async fn file(State(served): State<Arc<Served>>, uri: Uri) -> Response {
    let Ui::Files(files) = served.ui.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let asked = uri
        .path_and_query()
        .map(|path| path.as_str().to_owned())
        .unwrap_or_else(|| "/".to_owned());
    let found = tokio::task::spawn_blocking(move || {
        let page = if asked == "/" { "/index.html" } else { &asked };
        files(page).or_else(|| files("/index.html"))
    })
    .await
    .ok()
    .flatten();
    match found {
        Some(file) => (
            [
                (header::CONTENT_TYPE, file.mime),
                // The page changes whenever Arbor is updated; its address does not.
                (header::CACHE_CONTROL, "no-cache".to_owned()),
            ],
            file.bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct Access {
    #[serde(default)]
    token: String,
}

async fn connect(
    State(served): State<Arc<Served>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(access): Query<Access>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !same(access.token.as_bytes(), served.token.as_bytes()) {
        return (StatusCode::UNAUTHORIZED, "missing or wrong token").into_response();
    }
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let origin = text(header::ORIGIN);
    let allowed = match &served.callers {
        // A browser always says which page is connecting. Refusing other pages stops a website
        // from driving Arbor even if it somehow learned the token.
        Callers::Origins(origins) => {
            origin.is_none_or(|origin| origins.iter().any(|allowed| allowed == origin))
        }
        Callers::Network => on_network(peer.ip(), text(header::HOST), origin),
    };
    if !allowed {
        return (
            StatusCode::FORBIDDEN,
            "connections from here are not allowed",
        )
            .into_response();
    }
    upgrade.on_upgrade(move |socket| serve(socket, served))
}

/// Whether a connection is from this machine's own network and from Arbor's own page.
///
/// The device must have a private address. The page must have been opened at this machine's
/// address as a number, and be the page that is connecting: a website elsewhere fails the
/// second, and a name made to point here (which is how a website would get around that) fails
/// the first.
fn on_network(peer: IpAddr, host: Option<&str>, origin: Option<&str>) -> bool {
    let Some(host) = host else { return false };
    let at = host
        .parse::<SocketAddr>()
        .map(|address| address.ip())
        .or_else(|_| host.parse::<IpAddr>());
    let Ok(at) = at else { return false };
    private(peer) && private(at) && origin.is_none_or(|origin| origin == format!("http://{host}"))
}

/// An address that only exists inside a home or office network, or on this machine.
fn private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => private(IpAddr::V4(v4)),
            None => v6.is_loopback(),
        },
    }
}

/// Compare without stopping at the first difference, so timing says nothing about the token.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// Returns once serving is over. The sender going away is a stop too.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stopped| *stopped).await;
}

/// Counts a connection for as long as it lasts.
struct Counted<'a>(&'a AtomicUsize);

impl<'a> Counted<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// One interface's connection: answer its requests and pass on every update.
async fn serve(mut socket: WebSocket, served: Arc<Served>) {
    let _counted = Counted::new(&served.connected);
    let mut updates = served.hub.subscribe();
    let mut stop = served.stop.clone();
    #[cfg(feature = "dictation")]
    let mut heard = served.voice.as_ref().map(arbor_voice::Voice::subscribe);
    loop {
        // Without dictation there is nothing to hear, ever.
        #[cfg(feature = "dictation")]
        let dictation = async {
            match heard.as_mut() {
                Some(heard) => heard.recv().await.map(|update| json!(update)),
                None => std::future::pending().await,
            }
        };
        #[cfg(not(feature = "dictation"))]
        let dictation = std::future::pending::<Result<Value, RecvError>>();

        let reply = tokio::select! {
            _ = stopped(&mut stop) => break,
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
                Some(Ok(Message::Text(text))) => match request(&served, text.as_str()).await {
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
async fn voice_status(served: &Served) -> Result<Value, String> {
    #[cfg(feature = "dictation")]
    if let Some(voice) = &served.voice {
        return match voice.status().await {
            Some(status) => Ok(serde_json::to_value(status).unwrap_or(Value::Null)),
            None => Err("Arbor is shutting down".to_owned()),
        };
    }
    Ok(json!({ "unavailable": served.no_voice }))
}

fn voice_command(served: &Served, command: Value) -> Result<Value, String> {
    #[cfg(feature = "dictation")]
    if let Some(voice) = &served.voice {
        return serde_json::from_value::<arbor_voice::VoiceCommand>(command)
            .map(|command| {
                voice.command(command);
                Value::Null
            })
            .map_err(|error| format!("not a dictation command: {error}"));
    }
    let _ = command;
    Err(served.no_voice.clone())
}

/// Handle `{"id": n, "method": "snapshot"}`, `{"id": n, "method": "command", "command": …}`,
/// the same pair for dictation, `voice_status` and `voice`, and
/// `{"id": n, "method": "read_document", "folder": …, "path": …}` for a Markdown file, and
/// `{"id": n, "method": "read_changes", "folder": …, "scope": …}` for what changed in a folder.
/// An image or other file goes in with `{"id": n, "method": "keep_image", "name": …, "data": …}`,
/// in base64, and an image is read back with `{"id": n, "method": "read_image", "image": …}`.
/// `{"id": n, "method": "read_story", "card": …}` reads a feature's conversation as a story.
/// `{"id": n, "method": "read_spend", "card": …}` reads what a feature's agents used, and every
/// feature's when no card is named.
/// `{"id": n, "method": "computers"}` asks which computers a phone can switch between.
async fn request(served: &Served, text: &str) -> Option<Value> {
    let hub = &served.hub;
    let request: Value = serde_json::from_str(text).ok()?;
    let id = request.get("id")?.clone();
    let field = |name| {
        request
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let result = match request.get("method").and_then(Value::as_str) {
        Some("computers") => match &served.computers {
            Some(computers) => Ok(computers()),
            None => Err("unknown method".to_owned()),
        },
        Some("voice_status") => voice_status(served).await,
        Some("voice") => voice_command(
            served,
            request.get("command").cloned().unwrap_or(Value::Null),
        ),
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
        Some("read_document") => arbor_core::document::read(field("folder"), field("path"))
            .await
            .map(|document| serde_json::to_value(document).unwrap_or(Value::Null)),
        Some("read_picture") => arbor_core::document::picture(field("folder"), field("path"))
            .await
            .map(Value::String),
        Some("keep_image") => hub
            .keep_image(field("name"), field("data"))
            .await
            .map(|image| serde_json::to_value(image).unwrap_or(Value::Null)),
        Some("read_story") => {
            let card = request
                .get("card")
                .and_then(Value::as_u64)
                .unwrap_or_default();
            Ok(serde_json::to_value(hub.read_story(card).await).unwrap_or(Value::Null))
        }
        Some("read_spend") => hub
            .read_spend(request.get("card").and_then(Value::as_u64))
            .await
            .map(|spend| serde_json::to_value(spend).unwrap_or(Value::Null)),
        Some("read_image") => hub.read_image(field("image")).await.map(Value::String),
        Some("read_changes") => {
            let scope = request.get("scope").cloned().unwrap_or(Value::Null);
            match serde_json::from_value::<arbor_core::changes::Scope>(scope) {
                Ok(scope) => arbor_core::changes::read(field("folder"), &scope)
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

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn a_phone_on_the_same_network_may_connect_from_arbors_own_page() {
        let host = Some("192.168.1.20:7717");
        assert!(on_network(
            ip("192.168.1.31"),
            host,
            Some("http://192.168.1.20:7717")
        ));
        // Something that is not a browser says no origin; the token is what it has to know.
        assert!(on_network(ip("10.0.0.7"), host, None));
        assert!(on_network(
            ip("::ffff:192.168.1.31"),
            host,
            Some("http://192.168.1.20:7717")
        ));
    }

    #[test]
    fn nothing_from_beyond_the_network_may_connect() {
        let host = Some("192.168.1.20:7717");
        let page = Some("http://192.168.1.20:7717");
        // A device out on the internet.
        assert!(!on_network(ip("8.8.8.8"), host, page));
        assert!(!on_network(ip("2001:db8::1"), host, page));
        // Another website open on the phone.
        assert!(!on_network(
            ip("192.168.1.31"),
            host,
            Some("https://example.com")
        ));
        // A name a website made point at this machine, to pass as Arbor's own page.
        assert!(!on_network(
            ip("192.168.1.31"),
            Some("arbor.example.com:7717"),
            Some("http://arbor.example.com:7717")
        ));
        // This machine reached at an address the internet can see.
        assert!(!on_network(
            ip("192.168.1.31"),
            Some("203.0.113.5:7717"),
            Some("http://203.0.113.5:7717")
        ));
        assert!(!on_network(ip("192.168.1.31"), None, None));
    }
}
