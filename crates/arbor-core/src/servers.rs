//! Tool servers the person set up: tools from outside the application (an issue tracker, a
//! database, a script of their own) that every agent is given, whichever CLI runs it. Each is a
//! server speaking the Model Context Protocol, reached by running a command on this machine or
//! at a web address.
//!
//! What a server is called and how it is reached is kept with the board. What it is trusted
//! with (keys, tokens, the values of headers and of environment variables) is kept apart, in a
//! file only the person can read. Those values are never sent to an interface, and leave this
//! process only for the CLI that has to present them.
//!
//! A server with no key to give is signed in to in the person's browser instead: see
//! [`crate::oauth`]. What signing in gave is kept with the server's other secrets, and is
//! handed to no CLI at all: agents reach such a server by way of [`crate::relay`].

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::agent::{ToolServer, Transport};
use crate::oauth::{Ask, Grant};

/// The longest one call to a tool of a server the person set up may take, in seconds.
pub const CALL_TIMEOUT_SECS: u64 = 150;
/// How long a name may be. A tool goes by `mcp__name__tool`, which has to stay short.
const MAX_NAME: usize = 32;
/// The name agents know the application's own tools by, which no other server may take.
pub(crate) const OWN: &str = "arbor";
/// What a sign-in is kept under among a server's secrets. Not a name a header can have.
const SIGN_IN: &str = ":sign-in";

/// A tool server as it is saved and shown: everything about it except its secrets, which are
/// here only as the names they go under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub id: u64,
    /// How its tools are grouped and named for agents. Letters, digits, `-` and `_`.
    pub name: String,
    /// Switched off, it is kept but no agent is given it.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Agents may call any of its tools without asking. Otherwise a tool is asked about first,
    /// unless the server marks it as only reading.
    #[serde(default)]
    pub trusted: bool,
    #[serde(flatten)]
    pub reach: Reach,
}

fn yes() -> bool {
    true
}

/// How a server is reached.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reach {
    /// A program run on this machine, written as it would be typed in a terminal.
    Command {
        command: String,
        /// The environment variables it is given, by name. Their values are secrets.
        #[serde(default)]
        env: Vec<String>,
    },
    /// A server at a web address.
    Url {
        url: String,
        /// The headers sent with every call, by name. Their values are secrets.
        #[serde(default)]
        headers: Vec<String>,
        /// It has no key to give: the person signs in to it in their browser.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sign_in: Option<SignIn>,
    },
}

/// How the application stands with a service the person signs in to in a browser. Most
/// services need none of it said: the application introduces itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignIn {
    /// The application as the service knows it, for a service that wants each application
    /// registered with it by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// A secret is kept to go with that.
    #[serde(default)]
    pub secret: bool,
    /// The port on this computer the browser comes back to, for a service that has to be told
    /// the whole return address ahead of time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// What to ask to be allowed, in place of what the server suggests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<String>,
}

/// [`SignIn`] as an interface sends it.
#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
pub struct SignInDraft {
    #[serde(default)]
    pub client_id: Option<String>,
    /// The secret that goes with the client ID, when one was typed.
    #[serde(default)]
    pub client_secret: Option<String>,
    /// With no secret typed: keep the one already saved. An interface is never told it, so
    /// it cannot send it back.
    #[serde(default)]
    pub keep_secret: bool,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub scopes: Option<String>,
}

/// Without the secret: a draft is part of a command, and commands get printed.
impl std::fmt::Debug for SignInDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let secret = match (&self.client_secret, self.keep_secret) {
            (Some(_), _) => "given",
            (None, true) => "kept",
            (None, false) => "none",
        };
        f.debug_struct("SignInDraft")
            .field("client_id", &self.client_id)
            .field("client_secret", &secret)
            .field("port", &self.port)
            .field("scopes", &self.scopes)
            .finish()
    }
}

/// What is kept of a sign-in, among a server's secrets.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Kept {
    /// The secret of an application registered by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// What signing in gave. `None` when nobody is signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<Grant>,
}

impl Kept {
    /// What is kept in `values`. Nothing, if nothing is or it cannot be read.
    pub fn of(values: Option<&Values>) -> Self {
        values
            .and_then(|values| values.get(SIGN_IN))
            .and_then(|kept| serde_json::from_str(kept).ok())
            .unwrap_or_default()
    }

    /// Put this among `values`, in place of what was kept there.
    fn keep(&self, values: &mut Values) {
        if *self == Self::default() {
            values.remove(SIGN_IN);
        } else if let Ok(kept) = serde_json::to_string(self) {
            values.insert(SIGN_IN.to_owned(), kept);
        }
    }
}

/// What a new or changed server is made of, as an interface sends it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ServerDraft {
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub trusted: bool,
    #[serde(flatten)]
    pub reach: ReachDraft,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReachDraft {
    Command {
        command: String,
        #[serde(default)]
        env: Vec<Secret>,
    },
    Url {
        url: String,
        #[serde(default)]
        headers: Vec<Secret>,
        #[serde(default)]
        sign_in: Option<SignInDraft>,
    },
}

/// What printing a server or a draft of one says of how it is reached: the site of an address
/// and the program of a command, and no more. An address can have a key in it, and so can a
/// command's arguments.
fn shown(
    f: &mut std::fmt::Formatter<'_>,
    command: Option<&str>,
    url: Option<&str>,
    names: &dyn std::fmt::Debug,
) -> std::fmt::Result {
    match (command, url) {
        (Some(command), _) => {
            let program = command.split_whitespace().next().unwrap_or_default();
            write!(f, "Command({program:?} …, {names:?})")
        }
        (None, Some(url)) => write!(f, "Url({:?}, {names:?})", crate::agent::origin(url)),
        (None, None) => Ok(()),
    }
}

impl std::fmt::Debug for Reach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Command { command, env } => shown(f, Some(command), None, env),
            Self::Url { url, headers, .. } => shown(f, None, Some(url), headers),
        }
    }
}

impl std::fmt::Debug for ReachDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Command { command, env } => shown(f, Some(command), None, env),
            Self::Url { url, headers, .. } => shown(f, None, Some(url), headers),
        }
    }
}

/// One secret of a server: an environment variable, or a header.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Secret {
    pub name: String,
    /// `None` keeps the value already saved under this name. An interface is never told a
    /// value, so it cannot send back the ones the person left alone.
    #[serde(default)]
    pub value: Option<String>,
}

/// Without the value: a draft is part of a command, and commands get printed.
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = match self.value {
            Some(_) => "given",
            None => "kept",
        };
        write!(f, "{}: {value}", self.name)
    }
}

/// The secret values of one server, by the name each goes under.
pub type Values = BTreeMap<String, String>;

/// The secret values of every server, by the server's id.
#[derive(Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secrets(BTreeMap<u64, Values>);

impl Secrets {
    /// Read them from `path`. A missing file is no secrets.
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Write them to `path`, readable by this user only. With none left, the file goes.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if self.0.is_empty() {
            return match std::fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        write_private(
            path,
            &serde_json::to_vec_pretty(self).map_err(io::Error::other)?,
        )
    }

    pub fn of(&self, server: u64) -> Option<&Values> {
        self.0.get(&server)
    }

    /// Replace what is kept for `server`. Returns whether that changed anything.
    pub fn set(&mut self, server: u64, values: Values) -> bool {
        if values.is_empty() {
            return self.0.remove(&server).is_some();
        }
        if self.0.get(&server) == Some(&values) {
            return false;
        }
        self.0.insert(server, values);
        true
    }

    /// Keep `grant` as what signing in to `server` gave, or with `None` nothing: nobody is
    /// signed in to it any more. Returns whether that changed anything.
    pub(crate) fn set_grant(&mut self, server: u64, grant: Option<Grant>) -> bool {
        let mut values = self.0.get(&server).cloned().unwrap_or_default();
        let mut kept = Kept::of(Some(&values));
        kept.grant = grant;
        kept.keep(&mut values);
        self.set(server, values)
    }

    /// Drop what is kept for everything but what has one of `ids`: the tool servers and the
    /// local models there are. Returns whether anything went.
    pub fn keep_only(&mut self, ids: &[u64]) -> bool {
        let before = self.0.len();
        self.0.retain(|id, _| ids.contains(id));
        self.0.len() != before
    }
}

/// Never the values.
impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secrets({} servers)", self.0.len())
    }
}

/// Write `bytes` to `path` so that only this user can read them, replacing the file in one step
/// so that a crash mid-write cannot leave half of it behind.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;

    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let staged = path.with_file_name(name);

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&staged)?;
    // A file left behind by an earlier, less careful write keeps the access it had.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    drop(file);
    std::fs::rename(staged, path)
}

impl ServerDraft {
    /// Why this cannot be saved as it is, if it cannot. `taken` are the names of the other
    /// servers, and `kept` the secrets already saved for the one being changed.
    pub fn problem(&self, taken: &[&str], kept: Option<&Values>) -> Option<String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Some("A server needs a name: agents see its tools under it.".to_owned());
        }
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Some(format!(
                "The name {name:?} may only use letters, digits, '-' and '_'."
            ));
        }
        // A tool goes by `mcp__name__tool`, and has to be told apart from its server there.
        if name.contains("__") || name.starts_with(['-', '_']) || name.ends_with(['-', '_']) {
            return Some(format!(
                "The name {name:?} has to begin and end with a letter or a digit, and may not \
                 have two underscores in a row: that is what sets a server's name apart from a \
                 tool's."
            ));
        }
        if name.len() > MAX_NAME {
            return Some(format!(
                "The name {name:?} is too long: {MAX_NAME} characters at most."
            ));
        }
        if name.eq_ignore_ascii_case(OWN) {
            return Some(format!(
                "{name:?} is what Arbor's own tools are called. Choose another name."
            ));
        }
        if taken.iter().any(|other| other.eq_ignore_ascii_case(name)) {
            return Some(format!("There is already a server named {name:?}."));
        }
        let has = |secret: &Secret| {
            secret.value.is_some() || kept.is_some_and(|kept| kept.contains_key(secret.name.trim()))
        };
        match &self.reach {
            ReachDraft::Command { command, env } => {
                match words(command) {
                    Err(problem) => return Some(problem),
                    // Nothing at all, or nothing where the program's name goes.
                    Ok(words)
                        if words
                            .first()
                            .is_none_or(|program| program.trim().is_empty()) =>
                    {
                        return Some("Say what command starts the server.".to_owned());
                    }
                    Ok(_) => {}
                }
                let mut seen: Vec<&str> = Vec::new();
                for variable in env {
                    let name = variable.name.trim();
                    let starts = name
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
                    if !starts || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                        return Some(format!(
                            "{name:?} is not a name an environment variable can have: letters, \
                             digits and '_', not starting with a digit."
                        ));
                    }
                    if seen.contains(&name) {
                        return Some(format!("The variable {name} is given twice."));
                    }
                    seen.push(name);
                    if !has(variable) {
                        return Some(format!("Give the variable {name} a value."));
                    }
                    if variable.value.as_deref().is_some_and(|v| v.contains('\0')) {
                        return Some(format!(
                            "The value of {name} has a character in it that cannot be passed on."
                        ));
                    }
                }
            }
            ReachDraft::Url {
                url,
                headers,
                sign_in,
            } => {
                if let Some(problem) = url_problem(url.trim()) {
                    return Some(problem);
                }
                if let Some(sign_in) = sign_in
                    && let Some(problem) = sign_in.problem(url.trim(), headers, kept)
                {
                    return Some(problem);
                }
                let mut seen: Vec<String> = Vec::new();
                for header in headers {
                    let name = header.name.trim();
                    if name.is_empty()
                        || !name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                    {
                        return Some(format!(
                            "{name:?} is not a name a header can have: letters, digits, '-' \
                             and '_'."
                        ));
                    }
                    if seen.contains(&name.to_ascii_lowercase()) {
                        return Some(format!("The header {name} is given twice."));
                    }
                    seen.push(name.to_ascii_lowercase());
                    if !has(header) {
                        return Some(format!("Give the header {name} a value."));
                    }
                    if header
                        .value
                        .as_deref()
                        .is_some_and(|v| v.trim().chars().any(char::is_control))
                    {
                        return Some(format!(
                            "The value of the header {name} may not run over more than one line."
                        ));
                    }
                    // Claude Code looks through a header's value for references to variables
                    // and fills them in, however the value reaches it. Every CLI is to send
                    // the same thing, so a value it would change is not taken.
                    if header.value.as_deref().is_some_and(|v| v.contains("${")) {
                        return Some(format!(
                            "The value of the header {name} has \"${{\" in it, which Claude Code \
                             would take for the name of a variable and replace. A key that \
                             really has that in it cannot be used here."
                        ));
                    }
                }
            }
        }
        None
    }

    /// The server this makes, numbered `id`, and the secrets to keep for it. A secret given no
    /// value keeps the one in `kept`, which is what was kept for the server as it `was`. A
    /// sign-in is kept while it is still a sign-in to the same thing as the same application.
    /// Only for a draft that has no [`ServerDraft::problem`].
    pub fn settle(self, id: u64, was: Option<&Server>, kept: Option<&Values>) -> (Server, Values) {
        let mut values = Values::new();
        let mut names = |secrets: Vec<Secret>| -> Vec<String> {
            secrets
                .into_iter()
                .map(|secret| {
                    let name = secret.name.trim().to_owned();
                    // A key pasted in tends to bring a space or a line end with it.
                    let value = secret
                        .value
                        .map(|value| value.trim().to_owned())
                        .or_else(|| kept.and_then(|kept| kept.get(&name).cloned()));
                    if let Some(value) = value {
                        values.insert(name.clone(), value);
                    }
                    name
                })
                .collect()
        };
        let reach = match self.reach {
            ReachDraft::Command { command, env } => Reach::Command {
                command: command.trim().to_owned(),
                env: names(env),
            },
            ReachDraft::Url {
                url,
                headers,
                sign_in,
            } => {
                let url = url.trim().to_owned();
                let headers = names(headers);
                let sign_in = sign_in.map(|draft| {
                    let before = Kept::of(kept);
                    let said = |text: Option<String>| {
                        text.map(|text| text.trim().to_owned())
                            .filter(|text| !text.is_empty())
                    };
                    let client_id = said(draft.client_id);
                    let client_secret = client_id.as_ref().and_then(|_| {
                        said(draft.client_secret)
                            .or_else(|| before.client_secret.clone().filter(|_| draft.keep_secret))
                    });
                    let sign_in = SignIn {
                        client_id,
                        secret: client_secret.is_some(),
                        port: draft.port,
                        scopes: said(draft.scopes),
                    };
                    // The port is only where the browser comes back to: changing it leaves
                    // whoever is signed in signed in.
                    let same = was.is_some_and(|was| match &was.reach {
                        Reach::Url {
                            url: old_url,
                            sign_in: Some(old),
                            ..
                        } => {
                            *old_url == url
                                && old.client_id == sign_in.client_id
                                && old.scopes == sign_in.scopes
                                && before.client_secret == client_secret
                        }
                        _ => false,
                    });
                    Kept {
                        client_secret,
                        grant: before.grant.filter(|_| same),
                    }
                    .keep(&mut values);
                    sign_in
                });
                Reach::Url {
                    url,
                    headers,
                    sign_in,
                }
            }
        };
        let server = Server {
            id,
            name: self.name.trim().to_owned(),
            enabled: self.enabled,
            trusted: self.trusted,
            reach,
        };
        (server, values)
    }
}

impl SignInDraft {
    /// Why a server at `url`, sent `headers`, cannot be signed in to as this says, if it
    /// cannot. `kept` are the secrets already saved for it.
    fn problem(&self, url: &str, headers: &[Secret], kept: Option<&Values>) -> Option<String> {
        let lower = url.to_ascii_lowercase();
        let here = ["http://localhost", "http://127.0.0.1", "http://[::1]"]
            .iter()
            .any(|local| {
                lower
                    .strip_prefix(local)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/', '?', '#']))
            });
        if !lower.starts_with("https://") && !here {
            return Some(
                "Signing in is only done with a server at an https:// address, or one on this \
                 computer."
                    .to_owned(),
            );
        }
        if headers
            .iter()
            .any(|header| header.name.trim().eq_ignore_ascii_case("authorization"))
        {
            return Some(
                "A server you sign in to is not given a key as well: signing in is what says \
                 who is calling. Remove the key, or set the server up with the key alone."
                    .to_owned(),
            );
        }
        let typed = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        let client_id = typed(&self.client_id);
        if let Some(id) = &client_id
            && id.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Some("The client ID may not have spaces in it.".to_owned());
        }
        let secret = typed(&self.client_secret);
        if client_id.is_none() && (secret.is_some() || self.keep_secret) {
            return Some("A client secret goes with a client ID: enter that too.".to_owned());
        }
        if secret
            .as_deref()
            .is_some_and(|secret| secret.chars().any(char::is_control))
        {
            return Some("The client secret may not run over more than one line.".to_owned());
        }
        if secret.is_none() && self.keep_secret && Kept::of(kept).client_secret.is_none() {
            return Some(
                "The client secret is no longer on this computer. Enter it again.".to_owned(),
            );
        }
        if self.port.is_some_and(|port| port < 1024) {
            return Some(
                "The port the browser comes back to has to be between 1024 and 65535.".to_owned(),
            );
        }
        if self
            .scopes
            .as_deref()
            .is_some_and(|scopes| scopes.chars().any(char::is_control))
        {
            return Some("What to ask to be allowed has to fit on one line.".to_owned());
        }
        None
    }
}

/// Why `url` is not the address of a server, if it is not.
fn url_problem(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    let Some(rest) = rest else {
        return Some(
            "A server's address starts with https:// (or http:// for one on this computer)."
                .to_owned(),
        );
    };
    if rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .is_empty()
    {
        return Some("The address does not say which site the server is at.".to_owned());
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("The address may not have spaces in it.".to_owned());
    }
    None
}

impl Server {
    /// The server as an agent's CLI is given it, with the secrets it has to present. Says why
    /// not if something it needs is missing. A server the person signs in to is reached by
    /// way of the relay, at the `door` it has for this server: an address on this machine and
    /// the `Authorization` to send there.
    pub fn tool(
        &self,
        secrets: Option<&Values>,
        door: Option<(String, String)>,
    ) -> Result<ToolServer, String> {
        let valued = |names: &[String], what: &str| -> Result<Vec<(String, String)>, String> {
            names
                .iter()
                .map(|name| {
                    secrets
                        .and_then(|secrets| secrets.get(name))
                        .map(|value| (name.clone(), value.clone()))
                        .ok_or_else(|| {
                            format!(
                                "The value of its {what} {name} is no longer on this computer. \
                                 Open the server and enter it again."
                            )
                        })
                })
                .collect()
        };
        let transport = match &self.reach {
            Reach::Command { command, env } => {
                let home = home();
                let mut words = words(command)?
                    .into_iter()
                    .map(|word| at_home(word, home.as_deref()));
                let Some(program) = words.next() else {
                    return Err("It has no command to start it with.".to_owned());
                };
                Transport::Command {
                    program,
                    args: words.collect(),
                    env: valued(env, "variable")?,
                }
            }
            Reach::Url {
                url,
                headers,
                sign_in: None,
            } => Transport::Http {
                url: url.clone(),
                headers: valued(headers, "header")?,
            },
            Reach::Url { headers, .. } => {
                valued(headers, "header")?;
                if Kept::of(secrets).grant.is_none() {
                    return Err(NOT_SIGNED_IN.to_owned());
                }
                let Some((url, authorization)) = door else {
                    return Err(
                        "Arbor could not open the way its agents reach a server that is signed \
                         in to. Starting Arbor again may put that right."
                            .to_owned(),
                    );
                };
                Transport::Http {
                    url,
                    headers: vec![("Authorization".to_owned(), authorization)],
                }
            }
        };
        Ok(ToolServer {
            name: self.name.clone(),
            transport,
            trusted: self.trusted,
            call_timeout_secs: CALL_TIMEOUT_SECS,
        })
    }
}

/// What is said of a server nobody is signed in to.
pub(crate) const NOT_SIGNED_IN: &str =
    "Nobody is signed in to it. Sign in to it under MCP servers.";

/// A server the person signs in to, as the relay and the sign-in need it.
pub(crate) struct SignedInTo {
    pub url: String,
    /// Sent with every call besides the token, as (name, value).
    pub headers: Vec<(String, String)>,
    pub sign_in: SignIn,
    pub kept: Kept,
}

impl Server {
    /// This server as one the person signs in to, with what is kept for it in `secrets`.
    /// `None` if it is not such a server, or a header it is to be sent is no longer here.
    pub(crate) fn signed_in_to(&self, secrets: Option<&Values>) -> Option<SignedInTo> {
        let Reach::Url {
            url,
            headers,
            sign_in: Some(sign_in),
        } = &self.reach
        else {
            return None;
        };
        let headers = headers
            .iter()
            .map(|name| Some((name.clone(), secrets?.get(name)?.clone())))
            .collect::<Option<Vec<_>>>()?;
        Some(SignedInTo {
            url: url.clone(),
            headers,
            sign_in: sign_in.clone(),
            kept: Kept::of(secrets),
        })
    }
}

impl SignedInTo {
    /// What to ask of the sign-in.
    pub fn ask(&self) -> Ask {
        Ask {
            url: self.url.clone(),
            client_id: self.sign_in.client_id.clone(),
            client_secret: self.kept.client_secret.clone(),
            port: self.sign_in.port,
            scopes: self.sign_in.scopes.clone(),
        }
    }
}

/// The words of a command line, split the way a shell would in the simple cases: spaces
/// separate, quotes group, and a backslash takes the next character as it is. Nothing is
/// expanded and nothing is run: no variables, no pipes.
pub fn words(line: &str) -> Result<Vec<String>, String> {
    // On Windows a backslash is what separates the folders of a path.
    const ESCAPES: bool = cfg!(not(windows));
    #[derive(PartialEq)]
    enum In {
        Nothing,
        Single,
        Double,
    }
    let mut words = Vec::new();
    // `Some` once a word has begun, which `""` does without adding a letter.
    let mut word: Option<String> = None;
    let mut within = In::Nothing;
    let mut letters = line.chars().peekable();
    while let Some(c) = letters.next() {
        match within {
            In::Nothing if c.is_whitespace() => words.extend(word.take()),
            In::Nothing if c == '\'' => {
                word.get_or_insert_default();
                within = In::Single;
            }
            In::Nothing if c == '"' => {
                word.get_or_insert_default();
                within = In::Double;
            }
            In::Nothing if c == '\\' && ESCAPES => {
                word.get_or_insert_default()
                    .push(letters.next().unwrap_or('\\'));
            }
            In::Single if c == '\'' => within = In::Nothing,
            In::Double if c == '"' => within = In::Nothing,
            // Between double quotes a backslash only counts before a quote or another one.
            In::Double if c == '\\' && ESCAPES && matches!(letters.peek(), Some('"' | '\\')) => {
                word.get_or_insert_default().extend(letters.next());
            }
            _ => word.get_or_insert_default().push(c),
        }
    }
    if within != In::Nothing {
        return Err("The command has a quote that is never closed.".to_owned());
    }
    words.extend(word);
    Ok(words)
}

/// The person's home folder, if this machine says where it is.
pub(crate) fn home() -> Option<String> {
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var(variable).ok().filter(|home| !home.is_empty())
}

/// `~` and `~/…` as the person's home folder: what they mean by it, with no shell there to
/// work it out.
pub(crate) fn at_home(word: String, home: Option<&str>) -> String {
    let Some(home) = home else {
        return word;
    };
    match word.strip_prefix('~') {
        Some("") => home.to_owned(),
        Some(rest) if rest.starts_with('/') || rest.starts_with(std::path::MAIN_SEPARATOR) => {
            format!("{home}{rest}")
        }
        _ => word,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(name: &str, value: Option<&str>) -> Secret {
        Secret {
            name: name.into(),
            value: value.map(str::to_owned),
        }
    }

    fn at(url: &str, headers: Vec<Secret>) -> ServerDraft {
        ServerDraft {
            name: "linear".into(),
            enabled: true,
            trusted: false,
            reach: ReachDraft::Url {
                url: url.into(),
                headers,
                sign_in: None,
            },
        }
    }

    fn run(command: &str, env: Vec<Secret>) -> ServerDraft {
        ServerDraft {
            name: "notes".into(),
            enabled: true,
            trusted: false,
            reach: ReachDraft::Command {
                command: command.into(),
                env,
            },
        }
    }

    #[test]
    fn a_command_line_is_split_as_a_shell_would() {
        let split = |line: &str| words(line).unwrap();
        assert_eq!(split("npx -y some-server"), ["npx", "-y", "some-server"]);
        assert_eq!(split("  spaced   out  "), ["spaced", "out"]);
        assert_eq!(
            split(r#"python3 "my server.py" --title 'It said "hi"' "#),
            ["python3", "my server.py", "--title", r#"It said "hi""#]
        );
        assert_eq!(split(r#"run "" ''"#), ["run", "", ""]);
        assert_eq!(split(r#"a"b c"d'e f'"#), ["ab cde f"]);
        if cfg!(not(windows)) {
            assert_eq!(split(r"one\ word two"), ["one word", "two"]);
            assert_eq!(
                split(r#""a \"quoted\" \\ $HOME""#),
                [r#"a "quoted" \ $HOME"#]
            );
            assert_eq!(split(r#""kept \n as is""#), [r"kept \n as is"]);
        }
        assert_eq!(split(""), Vec::<String>::new());
        assert!(words("say 'never closed").unwrap_err().contains("quote"));
        assert!(words(r#"say "never closed"#).unwrap_err().contains("quote"));
    }

    #[test]
    fn a_tilde_is_the_home_folder() {
        let home = Some("/home/me");
        assert_eq!(at_home("~".into(), home), "/home/me");
        assert_eq!(at_home("~/notes".into(), home), "/home/me/notes");
        assert_eq!(at_home("~other/notes".into(), home), "~other/notes");
        assert_eq!(at_home("a~/b".into(), home), "a~/b");
        assert_eq!(at_home("~/notes".into(), None), "~/notes");
    }

    #[test]
    fn a_draft_that_cannot_work_says_why() {
        let ok = at("https://mcp.linear.app/mcp", vec![]);
        assert_eq!(ok.problem(&[], None), None);
        assert_eq!(ok.problem(&["github"], None), None);
        assert!(ok.problem(&["Linear"], None).unwrap().contains("already"));

        let named = |name: &str| ServerDraft {
            name: name.into(),
            ..ok.clone()
        };
        assert!(
            named(" ")
                .problem(&[], None)
                .unwrap()
                .contains("needs a name")
        );
        assert!(
            named("my server")
                .problem(&[], None)
                .unwrap()
                .contains("may only use")
        );
        assert!(
            named("a__b")
                .problem(&[], None)
                .unwrap()
                .contains("two underscores")
        );
        assert!(
            named("notes_")
                .problem(&[], None)
                .unwrap()
                .contains("begin and end")
        );
        assert!(
            named("-notes")
                .problem(&[], None)
                .unwrap()
                .contains("begin and end")
        );
        assert!(
            named("Arbor")
                .problem(&[], None)
                .unwrap()
                .contains("own tools")
        );
        assert!(
            named(&"x".repeat(33))
                .problem(&[], None)
                .unwrap()
                .contains("too long")
        );
        assert_eq!(named("my-server_2").problem(&[], None), None);

        let address = |url: &str| at(url, vec![]).problem(&[], None);
        assert!(address("mcp.linear.app/mcp").unwrap().contains("https://"));
        assert!(address("ftp://example.com").unwrap().contains("https://"));
        assert!(address("https://").unwrap().contains("which site"));
        assert!(
            address("https://a b.example/mcp")
                .unwrap()
                .contains("spaces")
        );
        assert_eq!(address("  HTTP://127.0.0.1:8080/mcp  "), None);

        let headers = |headers| at("https://example.com/mcp", headers).problem(&[], None);
        assert_eq!(
            headers(vec![secret("Authorization", Some("Bearer k"))]),
            None
        );
        assert!(
            headers(vec![secret("X Key", Some("k"))])
                .unwrap()
                .contains("not a name a header")
        );
        assert!(
            headers(vec![secret("X-Key", Some("a")), secret("x-key", Some("b"))])
                .unwrap()
                .contains("twice")
        );
        assert!(
            headers(vec![secret("X-Key", None)])
                .unwrap()
                .contains("a value")
        );
        assert!(
            headers(vec![secret("X-Key", Some("a\nb"))])
                .unwrap()
                .contains("one line")
        );
        // A key pasted with its line end is fine: the end is taken off when it is kept.
        assert_eq!(headers(vec![secret("X-Key", Some("abc\n"))]), None);
        // One a CLI would rewrite is not taken; a dollar or a brace by itself is no harm.
        assert!(
            headers(vec![secret("X-Key", Some("a${HOME}b"))])
                .unwrap()
                .contains("Claude Code")
        );
        assert_eq!(headers(vec![secret("X-Key", Some("a$b{c}"))]), None);

        let command = |line: &str| run(line, vec![]).problem(&[], None);
        assert_eq!(command("npx -y some-server"), None);
        assert!(command("   ").unwrap().contains("what command"));
        assert!(command("\"\" --flag").unwrap().contains("what command"));
        assert!(command("run 'this").unwrap().contains("quote"));

        let env = |env| run("server", env).problem(&[], None);
        assert_eq!(
            env(vec![secret("API_KEY", Some("k")), secret("_x1", Some(""))]),
            None
        );
        assert!(
            env(vec![secret("1KEY", Some("k"))])
                .unwrap()
                .contains("not a name")
        );
        assert!(
            env(vec![secret("MY-KEY", Some("k"))])
                .unwrap()
                .contains("not a name")
        );
        assert!(
            env(vec![secret("KEY", Some("a")), secret("KEY", Some("b"))])
                .unwrap()
                .contains("twice")
        );
        assert!(env(vec![secret("KEY", None)]).unwrap().contains("a value"));
    }

    /// `draft` as one that is signed in to in a browser, as `sign_in` says.
    fn signing_in(mut draft: ServerDraft, sign_in: SignInDraft) -> ServerDraft {
        if let ReachDraft::Url {
            sign_in: wanted, ..
        } = &mut draft.reach
        {
            *wanted = Some(sign_in);
        }
        draft
    }

    fn grant() -> Grant {
        Grant {
            access_token: "acc3ss".into(),
            refresh_token: Some("r3fresh".into()),
            expires_at_ms: Some(1),
            token_endpoint: "https://example.com/token".into(),
            client_id: "app".into(),
            client_secret: None,
            secret_in_body: false,
            resource: "https://example.com/mcp".into(),
        }
    }

    #[test]
    fn a_server_that_is_signed_in_to_is_checked_like_any_other() {
        let problem =
            |url: &str, headers, sign_in| signing_in(at(url, headers), sign_in).problem(&[], None);
        let plain = SignInDraft::default;
        assert_eq!(problem("https://example.com/mcp", vec![], plain()), None);
        assert_eq!(problem("http://localhost:8080/mcp", vec![], plain()), None);
        assert!(
            problem("http://example.com/mcp", vec![], plain())
                .unwrap()
                .contains("https://")
        );
        assert!(
            problem("http://localhost.example.com/mcp", vec![], plain())
                .unwrap()
                .contains("https://")
        );
        // Signing in is what says who is calling: a key as well is one too many.
        let key = vec![secret("authorization", Some("Bearer k"))];
        assert!(
            problem("https://example.com/mcp", key, plain())
                .unwrap()
                .contains("not given a key as well")
        );
        let other = vec![secret("X-Team", Some("blue"))];
        assert_eq!(problem("https://example.com/mcp", other, plain()), None);

        let with = |sign_in| problem("https://example.com/mcp", vec![], sign_in);
        let secret_alone = SignInDraft {
            client_secret: Some("s".into()),
            ..plain()
        };
        assert!(
            with(secret_alone)
                .unwrap()
                .contains("goes with a client ID")
        );
        let spaced = SignInDraft {
            client_id: Some("my app".into()),
            ..plain()
        };
        assert!(with(spaced).unwrap().contains("spaces"));
        let low = SignInDraft {
            port: Some(80),
            ..plain()
        };
        assert!(with(low).unwrap().contains("between 1024 and 65535"));
        // A secret to be kept has to be there to keep.
        let keeping = SignInDraft {
            client_id: Some("app".into()),
            keep_secret: true,
            ..plain()
        };
        assert!(
            with(keeping)
                .unwrap()
                .contains("no longer on this computer")
        );
        let whole = SignInDraft {
            client_id: Some(" 123.456 ".into()),
            client_secret: Some("s3cret".into()),
            port: Some(3118),
            scopes: Some("chat:write search:read.public".into()),
            keep_secret: false,
        };
        assert_eq!(with(whole), None);
    }

    #[test]
    fn a_sign_in_is_kept_while_it_is_a_sign_in_to_the_same_thing() {
        let app = || SignInDraft {
            client_id: Some(" app ".into()),
            client_secret: Some(" s3cret ".into()),
            port: Some(3118),
            ..SignInDraft::default()
        };
        let draft =
            |url: &str, sign_in| signing_in(at(url, vec![secret("X-Team", Some("blue"))]), sign_in);
        let (server, mut values) = draft("https://example.com/mcp", app()).settle(4, None, None);
        assert_eq!(
            server.reach,
            Reach::Url {
                url: "https://example.com/mcp".into(),
                headers: vec!["X-Team".into()],
                sign_in: Some(SignIn {
                    client_id: Some("app".into()),
                    secret: true,
                    port: Some(3118),
                    scopes: None,
                }),
            }
        );
        assert_eq!(
            Kept::of(Some(&values)).client_secret.as_deref(),
            Some("s3cret")
        );
        // Nobody is signed in yet, so agents go without it, and the relay has nothing to pass on.
        assert_eq!(server.tool(Some(&values), None).unwrap_err(), NOT_SIGNED_IN);
        let to = server.signed_in_to(Some(&values)).unwrap();
        assert_eq!(to.ask().client_secret.as_deref(), Some("s3cret"));
        assert_eq!(to.ask().port, Some(3118));
        assert!(to.kept.grant.is_none());

        // Somebody signs in.
        let mut secrets = Secrets::default();
        secrets.set(4, values);
        assert!(secrets.set_grant(4, Some(grant())));
        assert!(!secrets.set_grant(4, Some(grant())));
        values = secrets.of(4).unwrap().clone();
        assert_eq!(values["X-Team"], "blue");

        // An agent's CLI is given the door on this machine, and not the token.
        let door = (
            "http://127.0.0.1:9/4/mcp".to_owned(),
            "Bearer relay".to_owned(),
        );
        let tool = server.tool(Some(&values), Some(door)).unwrap();
        assert_eq!(
            tool.transport,
            Transport::Http {
                url: "http://127.0.0.1:9/4/mcp".into(),
                headers: vec![("Authorization".into(), "Bearer relay".into())],
            }
        );
        assert!(
            server
                .tool(Some(&values), None)
                .unwrap_err()
                .contains("could not open the way")
        );

        // Changed with the secret left alone and another port: still signed in.
        let kept_secret = || SignInDraft {
            client_secret: None,
            keep_secret: true,
            port: Some(4000),
            ..app()
        };
        let (again, kept) =
            draft("https://example.com/mcp", kept_secret()).settle(4, Some(&server), Some(&values));
        assert_eq!(Kept::of(Some(&kept)).grant, Some(grant()));
        assert_eq!(
            Kept::of(Some(&kept)).client_secret.as_deref(),
            Some("s3cret")
        );
        assert!(matches!(
            &again.reach,
            Reach::Url {
                sign_in: Some(SignIn {
                    port: Some(4000),
                    secret: true,
                    ..
                }),
                ..
            }
        ));

        // Another address, another application or other things asked for: a new sign-in.
        for changed in [
            draft("https://example.com/v2", kept_secret()),
            draft(
                "https://example.com/mcp",
                SignInDraft {
                    client_id: Some("other".into()),
                    ..kept_secret()
                },
            ),
            draft(
                "https://example.com/mcp",
                SignInDraft {
                    client_secret: Some("new".into()),
                    ..kept_secret()
                },
            ),
            draft(
                "https://example.com/mcp",
                SignInDraft {
                    scopes: Some("read".into()),
                    ..kept_secret()
                },
            ),
        ] {
            let (_, kept) = changed.settle(4, Some(&server), Some(&values));
            assert_eq!(Kept::of(Some(&kept)).grant, None);
        }
        // No longer signed in to at all: nothing of the sign-in is kept.
        let (plain, kept) =
            at("https://example.com/mcp", vec![]).settle(4, Some(&server), Some(&values));
        assert!(kept.is_empty());
        assert!(plain.signed_in_to(None).is_none());

        // Neither the tokens nor the secret are ever printed.
        let printed = format!("{:?} {:?} {:?}", app(), grant(), secrets);
        assert!(
            !printed.contains("s3cret")
                && !printed.contains("acc3ss")
                && !printed.contains("r3fresh"),
            "{printed}"
        );
    }

    #[test]
    fn a_secret_left_alone_keeps_its_value_and_one_left_out_goes() {
        let first = run(
            " python3 ~/server.py ",
            vec![
                secret(" API_KEY ", Some(" k-1\n")),
                secret("REGION", Some("eu")),
            ],
        );
        assert_eq!(first.problem(&[], None), None);
        let (server, values) = first.settle(7, None, None);
        assert_eq!(server.id, 7);
        assert_eq!(
            server.reach,
            Reach::Command {
                command: "python3 ~/server.py".into(),
                env: vec!["API_KEY".into(), "REGION".into()],
            }
        );
        assert_eq!(values.get("API_KEY").map(String::as_str), Some("k-1"));

        // Changed without the key being typed again, and with one variable taken away.
        let again = run("python3 ~/server.py --fast", vec![secret("API_KEY", None)]);
        assert_eq!(again.problem(&[], Some(&values)), None);
        let (server, values) = again.settle(7, Some(&server), Some(&values));
        assert_eq!(
            values,
            Values::from([("API_KEY".to_owned(), "k-1".to_owned())])
        );
        assert!(matches!(&server.reach, Reach::Command { env, .. } if env == &["API_KEY"]));
    }

    #[test]
    fn a_server_is_handed_over_with_its_secrets_or_says_what_is_missing() {
        let (server, values) = at(
            "https://mcp.linear.app/mcp",
            vec![secret("Authorization", Some("Bearer lin_key"))],
        )
        .settle(1, None, None);
        let tool = server.tool(Some(&values), None).unwrap();
        assert_eq!(tool.name, "linear");
        assert!(!tool.trusted);
        assert_eq!(tool.call_timeout_secs, CALL_TIMEOUT_SECS);
        assert_eq!(
            tool.transport,
            Transport::Http {
                url: "https://mcp.linear.app/mcp".into(),
                headers: vec![("Authorization".into(), "Bearer lin_key".into())],
            }
        );
        let missing = server.tool(None, None).unwrap_err();
        assert!(missing.contains("header Authorization"), "{missing}");
        assert!(missing.contains("enter it again"), "{missing}");

        let (server, values) = run(
            r#"node "my server.js" --root ~/notes"#,
            vec![secret("TOKEN", Some("t"))],
        )
        .settle(2, None, None);
        let Transport::Command { program, args, env } =
            server.tool(Some(&values), None).unwrap().transport
        else {
            panic!("a command");
        };
        assert_eq!(program, "node");
        assert_eq!(args[..2], ["my server.js", "--root"]);
        if let Some(home) = home() {
            assert_eq!(args[2], format!("{home}/notes"));
        }
        assert_eq!(env, [("TOKEN".to_owned(), "t".to_owned())]);
    }

    #[test]
    fn secrets_are_kept_in_a_file_only_this_user_can_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep").join("board.secrets.json");
        assert_eq!(Secrets::load(&path).unwrap(), Secrets::default());

        let mut secrets = Secrets::default();
        assert!(secrets.set(3, Values::from([("API_KEY".to_owned(), "k".to_owned())])));
        assert!(!secrets.set(3, Values::from([("API_KEY".to_owned(), "k".to_owned())])));
        secrets.save(&path).unwrap();
        assert_eq!(Secrets::load(&path).unwrap(), secrets);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Nothing is said of them where a value could be read off a screen or a log.
        assert_eq!(format!("{secrets:?}"), "Secrets(1 servers)");
        assert_eq!(
            format!("{:?}", secret("API_KEY", Some("k"))),
            "API_KEY: given"
        );
        // Nor of an address beyond its site, or of a command beyond its program: either can
        // have a key in it.
        let draft = at(
            "https://me:pa55@mcp.example.com/s/k3y-in-path?key=k3y-in-query",
            vec![secret("Authorization", Some("Bearer t0ken"))],
        );
        let printed = format!("{draft:?} {:?}", draft.clone().settle(1, None, None).0);
        for hidden in ["pa55", "k3y", "t0ken"] {
            assert!(!printed.contains(hidden), "{printed}");
        }
        assert!(printed.contains("https://mcp.example.com") && printed.contains("Authorization"));
        let draft = run(
            "notes-server --token arg-s3cret",
            vec![secret("KEY", Some("env-s3cret"))],
        );
        let printed = format!("{draft:?} {:?}", draft.clone().settle(1, None, None).0);
        assert!(!printed.contains("s3cret"), "{printed}");
        assert!(
            printed.contains("notes-server") && printed.contains("KEY"),
            "{printed}"
        );

        // The last secret gone, so is the file.
        assert!(secrets.set(3, Values::new()));
        secrets.save(&path).unwrap();
        assert!(!path.exists());
        secrets.save(&path).unwrap();
    }

    #[test]
    fn a_file_written_before_is_made_private_when_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("board.json");
        std::fs::write(&path, "old").unwrap();
        std::fs::write(dir.path().join("board.json.tmp"), "left behind").unwrap();
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(!dir.path().join("board.json.tmp").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_saved_server_reads_back_and_older_ones_are_switched_on() {
        let saved = r#"[
            { "id": 1, "name": "linear", "kind": "url", "url": "https://mcp.linear.app/mcp" },
            { "id": 2, "name": "notes", "enabled": false, "trusted": true, "kind": "command",
              "command": "notes-server", "env": ["NOTES_DIR"] }
        ]"#;
        let servers: Vec<Server> = serde_json::from_str(saved).unwrap();
        assert!(servers[0].enabled && !servers[0].trusted);
        assert_eq!(
            servers[0].reach,
            Reach::Url {
                url: "https://mcp.linear.app/mcp".into(),
                headers: vec![],
                sign_in: None,
            }
        );
        assert!(!servers[1].enabled && servers[1].trusted);
        let again: Vec<Server> =
            serde_json::from_str(&serde_json::to_string(&servers).unwrap()).unwrap();
        assert_eq!(again, servers);

        let mut secrets = Secrets::default();
        secrets.set(
            1,
            Values::from([("Authorization".to_owned(), "k".to_owned())]),
        );
        secrets.set(9, Values::from([("GONE".to_owned(), "k".to_owned())]));
        let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
        assert!(secrets.keep_only(&ids));
        assert!(secrets.of(1).is_some() && secrets.of(9).is_none());
        assert!(!secrets.keep_only(&ids));

        let draft: ServerDraft = serde_json::from_str(
            r#"{ "name": "notes", "kind": "command", "command": "notes-server",
                 "env": [{ "name": "NOTES_DIR", "value": "/tmp" }, { "name": "KEPT" }] }"#,
        )
        .unwrap();
        assert!(draft.enabled && !draft.trusted);
        assert_eq!(
            draft.reach,
            ReachDraft::Command {
                command: "notes-server".into(),
                env: vec![secret("NOTES_DIR", Some("/tmp")), secret("KEPT", None)],
            }
        );
    }
}
