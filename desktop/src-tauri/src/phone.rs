//! Arbor on a phone: while the person has it switched on, the desktop app serves its own
//! interface to devices on the same network. A phone opens it in its browser from a link shown
//! as a code to scan.
//!
//! The link carries a token, and whoever has it can run agents here. So this is off until asked
//! for, the token is the person's to renew, and nothing beyond the network is answered (see
//! `arbor_server::Callers::Network`).

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arbor_core::hub::Hub;
use arbor_server::{Callers, File, Served, Ui};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};

use crate::neighbours::Neighbours;

/// The port asked for first. Kept once it has worked, so a link saved on a phone stays good.
const PORT: u16 = 7717;

/// What is remembered between runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    on: bool,
    #[serde(default)]
    token: String,
    #[serde(default)]
    port: u16,
}

/// What the interface shows about it.
#[derive(Debug, Clone, Serialize)]
pub struct PhoneStatus {
    on: bool,
    /// What this computer is called on the phone, where there are several to choose from.
    name: String,
    /// The address to open on the phone, token included.
    link: Option<String>,
    /// That address as a code to scan: an SVG picture.
    code: Option<String>,
    /// How many phones (or browser tabs) are connected right now.
    connected: usize,
    /// Why it cannot be reached, when it cannot.
    problem: Option<String>,
}

struct Serving {
    stop: watch::Sender<bool>,
    served: Arc<Served>,
    port: u16,
}

struct State {
    settings: Settings,
    serving: Option<Serving>,
    problem: Option<String>,
}

pub struct Phone {
    hub: Hub,
    ui: Ui,
    file: PathBuf,
    /// The other computers a phone could switch to.
    neighbours: Neighbours,
    state: Mutex<State>,
}

impl Phone {
    /// Pick up where the last run left off: serving again if it was switched on.
    pub async fn start(hub: Hub, ui: Ui, file: PathBuf) -> Arc<Self> {
        let settings = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
            .unwrap_or_default();
        let phone = Arc::new(Self {
            hub,
            ui,
            file,
            neighbours: Neighbours::new(),
            state: Mutex::new(State {
                settings,
                serving: None,
                problem: None,
            }),
        });
        {
            let mut state = phone.state.lock().await;
            if state.settings.on {
                let before = (state.settings.token.clone(), state.settings.port);
                phone.serve(&mut state).await;
                // A token or a port made just now is the one a phone will be given: keep it.
                if before != (state.settings.token.clone(), state.settings.port) {
                    phone.save(&mut state);
                }
            }
        }
        phone
    }

    pub async fn status(&self) -> PhoneStatus {
        let state = self.state.lock().await;
        self.describe(&state)
    }

    /// Switch it on or off.
    pub async fn set(&self, on: bool) -> PhoneStatus {
        let mut state = self.state.lock().await;
        state.settings.on = on;
        if on {
            if state.serving.is_none() {
                self.serve(&mut state).await;
            }
        } else {
            hang_up(&mut state);
            state.problem = None;
        }
        self.save(&mut state);
        self.describe(&state)
    }

    /// A new token: every phone that had the old link is cut off and must scan again.
    pub async fn renew(&self) -> PhoneStatus {
        let mut state = self.state.lock().await;
        state.settings.token.clear();
        hang_up(&mut state);
        if state.settings.on {
            self.serve(&mut state).await;
        }
        self.save(&mut state);
        self.describe(&state)
    }

    async fn serve(&self, state: &mut State) {
        if state.settings.token.len() < 16 {
            match arbor_server::random_token() {
                Ok(token) => state.settings.token = token,
                Err(error) => {
                    state.problem = Some(error.to_string());
                    return;
                }
            }
        }
        let wanted = match state.settings.port {
            0 => PORT,
            port => port,
        };
        // Whatever else has taken the port, any free one will do; the phone then scans again.
        let listener = match listen(wanted).await {
            Ok(listener) => listener,
            Err(_) => match listen(0).await {
                Ok(listener) => listener,
                Err(error) => {
                    state.problem = Some(format!("Arbor could not listen for your phone: {error}"));
                    return;
                }
            },
        };
        let port = listener
            .local_addr()
            .map(|address| address.port())
            .unwrap_or(wanted);
        state.settings.port = port;
        state.problem = None;

        let (stop, stopped) = watch::channel(false);
        let served = Served::new(
            self.hub.clone(),
            state.settings.token.clone(),
            Callers::Network,
            self.ui.clone(),
            stopped,
        )
        // Dictation records at the computer, which is no use to someone holding a phone.
        .without_voice("Dictation listens at the computer Arbor runs on, so it is not offered on a phone. Your keyboard’s own dictation works in every box.");
        let neighbours = self.neighbours.clone();
        let served = Arc::new(served.with_computers(Arc::new(move || neighbours.list())));
        self.neighbours.announce(port, stop.subscribe());
        tauri::async_runtime::spawn(arbor_server::run(listener, served.clone()));
        state.serving = Some(Serving { stop, served, port });
    }

    fn save(&self, state: &mut State) {
        let text = serde_json::to_string_pretty(&state.settings).unwrap_or_default();
        if let Err(error) = write_private(&self.file, &text) {
            state.problem = Some(format!("Arbor could not save this setting: {error}"));
        }
    }

    fn describe(&self, state: &State) -> PhoneStatus {
        let mut status = PhoneStatus {
            on: state.settings.on,
            name: self.neighbours.name().to_owned(),
            link: None,
            code: None,
            connected: 0,
            problem: state.problem.clone(),
        };
        let Some(serving) = &state.serving else {
            return status;
        };
        status.connected = serving.served.connected();
        match crate::network::homes().first().map(|home| home.ip) {
            Some(address) => {
                let link = format!(
                    "http://{address}:{}/#token={}",
                    serving.port, state.settings.token
                );
                status.code = code(&link);
                status.link = Some(link);
            }
            None => {
                status.problem = Some(
                    "This computer is not on a home network right now. Join your Wi-Fi and look again."
                        .to_owned(),
                );
            }
        }
        status
    }
}

fn hang_up(state: &mut State) {
    if let Some(serving) = state.serving.take() {
        let _ = serving.stop.send(true);
    }
}

async fn listen(port: u16) -> std::io::Result<tokio::net::TcpListener> {
    tokio::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))).await
}

/// A link as a code a phone's camera reads.
fn code(link: &str) -> Option<String> {
    use qrcode::render::svg;
    let code = qrcode::QrCode::new(link.as_bytes()).ok()?;
    Some(
        code.render::<svg::Color>()
            .min_dimensions(240, 240)
            .dark_color(svg::Color("#000000"))
            .light_color(svg::Color("#ffffff"))
            .build(),
    )
}

/// Write a file only this person can read: it holds the token.
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut opened = options.open(file)?;
    // A file that was already there keeps the permissions it had, unless told otherwise.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        opened.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    opened.write_all(text.as_bytes())
}

/// The interface's files, the same ones the window shows.
pub fn ui(app: tauri::AppHandle) -> Ui {
    // A development build shows what its dev server makes, and so must the phone.
    let dev = tauri::is_dev()
        .then(|| app.config().build.dev_url.clone())
        .flatten()
        .and_then(|url| Some((url.host_str()?.to_owned(), url.port_or_known_default()?)));
    Ui::Files(Arc::new(move |path| {
        if let Some((host, port)) = &dev {
            return from_dev_server(host, *port, path);
        }
        let plain = path.split(['?', '#']).next().unwrap_or(path);
        let asset = app.asset_resolver().get(plain.to_owned())?;
        Some(File {
            bytes: asset.bytes,
            mime: asset.mime_type,
        })
    }))
}

/// Ask the interface's development server for a file.
fn from_dev_server(host: &str, port: u16, path: &str) -> Option<File> {
    let mut stream = TcpStream::connect((host, port)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .ok()?;
    // The old protocol version, so the answer comes whole and the connection then closes.
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nHost: {host}:{port}\r\nAccept: */*\r\n\r\n"
    )
    .ok()?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).ok()?;
    let end = answer.windows(4).position(|bytes| bytes == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&answer[..end]).into_owned();
    let mut lines = head.lines();
    if lines.next()?.split_whitespace().nth(1)? != "200" {
        return None;
    }
    let mime = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.trim().to_owned())
        .unwrap_or_else(|| "application/octet-stream".to_owned());
    Some(File {
        bytes: answer[end + 4..].to_vec(),
        mime,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the server says to someone asking to connect with `token`: 101 lets them in.
    fn knock(port: u16, token: &str) -> Option<u16> {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        write!(
            stream,
            "GET /ws?token={token} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
             Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .ok()?;
        let mut answer = [0u8; 12];
        stream.read_exact(&mut answer).ok()?;
        String::from_utf8_lossy(&answer[9..12]).parse().ok()
    }

    #[test]
    fn a_phone_is_let_in_only_while_switched_on_and_only_with_the_newest_code() {
        let folder = std::env::temp_dir().join(format!("arbor-phone-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("phone.json");
        tauri::async_runtime::block_on(async {
            let hub = Hub::start(arbor_core::hub::HubConfig {
                providers: Vec::new(),
                store: folder.join("board.json"),
                default_cwd: folder.display().to_string(),
            });
            let ui = Ui::Files(Arc::new(|_| None));
            let phone = Phone::start(hub.clone(), ui.clone(), file.clone()).await;
            let now = |phone: Arc<Phone>| async move {
                let state = phone.state.lock().await;
                (state.settings.port, state.settings.token.clone())
            };

            // Off until asked for: nothing listens, and there is no link to give.
            let status = phone.status().await;
            assert!(!status.on && status.link.is_none());

            phone.set(true).await;
            let (port, first) = now(phone.clone()).await;
            assert_eq!(knock(port, &first), Some(101));
            assert_eq!(knock(port, "not-the-token"), Some(401));

            // A new code cuts off whoever had the old one.
            phone.renew().await;
            let (port, second) = now(phone.clone()).await;
            assert_ne!(first, second);
            assert_eq!(knock(port, &first), Some(401));
            assert_eq!(knock(port, &second), Some(101));

            // Arbor started again picks up where it left off, with the same code.
            phone.set(false).await;
            phone.set(true).await;
            drop(phone);
            let again = Phone::start(hub.clone(), ui, file.clone()).await;
            assert!(again.status().await.on);
            assert_eq!(now(again.clone()).await.1, second);

            again.set(false).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(knock(port, &second), None);
            hub.shutdown().await;
        });
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_link_becomes_a_picture_to_scan() {
        let picture = code("http://192.168.1.20:7717/#token=0123456789abcdef").unwrap();
        assert!(picture.contains("<svg"));
    }

    #[cfg(unix)]
    #[test]
    fn the_token_is_saved_where_only_its_owner_can_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let file = std::env::temp_dir().join(format!("arbor-phone-test-{}", std::process::id()));
        // Even when it was there before, readable by everyone.
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&file, "{}").unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(mode & 0o777, 0o600);
    }
}
