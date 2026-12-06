//! The other computers on the network that have Arbor open to a phone, so that one phone can
//! go from one to the other without their addresses being typed anywhere.
//!
//! Every few seconds each says, to the whole network, what it is called and which port it
//! serves on. Nothing secret is said: a phone still needs each computer's own code to get in.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::UdpSocket;
use tokio::sync::watch;

/// The port every Arbor says this on and listens on.
const PORT: u16 = 7717;
const EVERY: Duration = Duration::from_secs(3);
/// A computer not heard from for this long has gone.
const GONE_AFTER: Duration = Duration::from_secs(10);

/// What one Arbor says of itself.
#[derive(Debug, Serialize, Deserialize)]
struct Hello {
    /// Sets these messages apart from anything else sent to the port.
    arbor: String,
    /// Different for every running Arbor, so that each knows its own voice.
    id: String,
    name: String,
    port: u16,
}

const KIND: &str = "phone";

struct Heard {
    name: String,
    address: SocketAddr,
    at: Instant,
}

/// The computers heard from lately.
#[derive(Clone)]
pub struct Neighbours {
    name: String,
    heard: Arc<Mutex<HashMap<String, Heard>>>,
}

impl Neighbours {
    pub fn new() -> Self {
        Self {
            name: computer_name(),
            heard: Arc::default(),
        }
    }

    /// What this computer is called.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// This computer's name and the others a phone can switch to, by name.
    pub fn list(&self) -> Value {
        let heard = self
            .heard
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut others: Vec<(&str, String)> = heard
            .values()
            .filter(|other| other.at.elapsed() < GONE_AFTER)
            .map(|other| (other.name.as_str(), format!("http://{}", other.address)))
            .collect();
        others.sort();
        json!({
            "name": self.name,
            "others": others
                .into_iter()
                .map(|(name, address)| json!({ "name": name, "address": address }))
                .collect::<Vec<_>>(),
        })
    }

    /// Say that Arbor is served on `port`, and listen for the others, until `stop` turns true.
    /// Without a socket to do it on there is simply nobody to switch to.
    pub fn announce(&self, port: u16, mut stop: watch::Receiver<bool>) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let Some(socket) = socket() else { return };
            let id = arbor_server::random_token().unwrap_or_default();
            let hello = serde_json::to_vec(&Hello {
                arbor: KIND.to_owned(),
                id: id.clone(),
                name: me.name.clone(),
                port,
            })
            .unwrap_or_default();
            let mut tick = tokio::time::interval(EVERY);
            let mut packet = [0u8; 1024];
            loop {
                tokio::select! {
                    _ = stopped(&mut stop) => break,
                    _ = tick.tick() => {
                        say(&hello);
                    }
                    got = socket.recv_from(&mut packet) => {
                        let Ok((length, from)) = got else { continue };
                        me.hear(&packet[..length], from.ip(), &id);
                    }
                }
            }
            me.heard
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clear();
        });
    }

    fn hear(&self, packet: &[u8], from: IpAddr, own: &str) {
        let Ok(hello) = serde_json::from_slice::<Hello>(packet) else {
            return;
        };
        let IpAddr::V4(from) = from else { return };
        // Only a computer on this network, and not this one's own voice coming back.
        if hello.arbor != KIND || hello.id == own || !(from.is_private() || from.is_loopback()) {
            return;
        }
        let mut heard = self
            .heard
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        heard.retain(|_, other| other.at.elapsed() < GONE_AFTER);
        // What a name may hold is this computer's to decide, not the sender's.
        let name: String = hello
            .name
            .chars()
            .filter(|letter| !letter.is_control())
            .take(60)
            .collect();
        heard.insert(
            hello.id,
            Heard {
                name: if name.trim().is_empty() {
                    from.to_string()
                } else {
                    name
                },
                address: SocketAddr::from((from, hello.port)),
                at: Instant::now(),
            },
        );
    }
}

/// Say it on every home network this computer is on, from its address there: left to the
/// system, it would go out through a VPN when one is up, and nobody at home would hear.
fn say(hello: &[u8]) {
    for home in crate::network::homes() {
        let Ok(socket) = std::net::UdpSocket::bind((home.ip, 0)) else {
            continue;
        };
        // Off the network for a moment: the next one may get through.
        let _ = socket
            .set_broadcast(true)
            .and_then(|()| socket.send_to(hello, (home.everyone, PORT)));
    }
}

/// Returns once serving is over. The sender going away is a stop too.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stopped| *stopped).await;
}

/// A socket that hears what is said to the whole network, and may say things to it. More than
/// one Arbor on a machine may each have one.
fn socket() -> Option<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    socket.set_reuse_address(true).ok()?;
    #[cfg(unix)]
    socket.set_reuse_port(true).ok()?;
    socket.set_broadcast(true).ok()?;
    socket.set_nonblocking(true).ok()?;
    socket
        .bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT)).into())
        .ok()?;
    UdpSocket::from_std(socket.into()).ok()
}

/// What the person's computer is called, as its system has it.
fn computer_name() -> String {
    let asked = std::process::Command::new("hostname")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|name| !name.is_empty());
    let name = asked
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_else(|| "This computer".to_owned());
    // "jacobs-laptop.local" is "jacobs-laptop" to its owner.
    name.split('.').next().unwrap_or(&name).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(id: &str, name: &str, port: u16) -> Vec<u8> {
        serde_json::to_vec(&Hello {
            arbor: KIND.to_owned(),
            id: id.to_owned(),
            name: name.to_owned(),
            port,
        })
        .unwrap()
    }

    fn from(address: &str) -> IpAddr {
        address.parse().unwrap()
    }

    #[test]
    fn another_computer_on_the_network_is_listed_by_name() {
        let here = Neighbours::new();
        here.hear(&said("b", "studio", 7717), from("192.168.1.40"), "a");
        here.hear(&said("c", "laptop", 51000), from("192.168.1.41"), "a");
        // Said again, it is still one computer.
        here.hear(&said("b", "studio", 7717), from("192.168.1.40"), "a");
        let list = here.list();
        assert_eq!(
            list["others"],
            json!([
                { "name": "laptop", "address": "http://192.168.1.41:51000" },
                { "name": "studio", "address": "http://192.168.1.40:7717" },
            ])
        );
    }

    #[test]
    fn its_own_voice_and_strangers_are_not_listed() {
        let here = Neighbours::new();
        here.hear(&said("a", "me", 7717), from("192.168.1.20"), "a");
        here.hear(&said("b", "far away", 7717), from("8.8.8.8"), "a");
        here.hear(b"not arbor at all", from("192.168.1.40"), "a");
        here.hear(
            br#"{"arbor":"something else","id":"z","name":"x","port":1}"#,
            from("192.168.1.40"),
            "a",
        );
        assert_eq!(here.list()["others"], json!([]));
    }

    #[test]
    fn a_name_is_kept_short_and_plain() {
        let here = Neighbours::new();
        here.hear(
            &said("b", &format!("stu\u{7}dio{}", "x".repeat(200)), 7717),
            from("10.0.0.2"),
            "a",
        );
        let list = here.list();
        let name = list["others"][0]["name"].as_str().unwrap();
        assert!(name.starts_with("studiox"));
        assert_eq!(name.chars().count(), 60);
    }
}
