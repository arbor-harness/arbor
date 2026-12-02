//! Tool servers the person set up: tools from outside the application (an issue tracker, a
//! database, a script of their own) that every agent is given, whichever CLI runs it. Each is a
//! server speaking the Model Context Protocol, reached by running a command on this machine or
//! at a web address.
//!
//! What a server is called and how it is reached is kept with the board. What it is trusted
//! with (keys, tokens, the values of headers and of environment variables) is kept apart, in a
//! file only the person can read. Those values are never sent to an interface, and leave this
//! process only for the CLI that has to present them.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::agent::{ToolServer, Transport};

/// The longest one call to a tool of a server the person set up may take, in seconds.
pub const CALL_TIMEOUT_SECS: u64 = 150;
/// How long a name may be. A tool goes by `mcp__name__tool`, which has to stay short.
const MAX_NAME: usize = 32;
/// The name agents know the application's own tools by, which no other server may take.
pub(crate) const OWN: &str = "arbor";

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
    },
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
            Self::Url { url, headers } => shown(f, None, Some(url), headers),
        }
    }
}

impl std::fmt::Debug for ReachDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Command { command, env } => shown(f, Some(command), None, env),
            Self::Url { url, headers } => shown(f, None, Some(url), headers),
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

    /// Drop what is kept for every server but `servers`. Returns whether anything went.
    pub fn keep_only(&mut self, servers: &[Server]) -> bool {
        let before = self.0.len();
        self.0
            .retain(|id, _| servers.iter().any(|server| server.id == *id));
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
                    Ok(words) if words.first().is_none_or(|program| program.trim().is_empty()) => {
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
            ReachDraft::Url { url, headers } => {
                if let Some(problem) = url_problem(url.trim()) {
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
    /// value keeps the one in `kept`. Only for a draft that has no [`ServerDraft::problem`].
    pub fn settle(self, id: u64, kept: Option<&Values>) -> (Server, Values) {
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
            ReachDraft::Url { url, headers } => Reach::Url {
                url: url.trim().to_owned(),
                headers: names(headers),
            },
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
    if rest.split(['/', '?', '#']).next().unwrap_or_default().is_empty() {
        return Some("The address does not say which site the server is at.".to_owned());
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("The address may not have spaces in it.".to_owned());
    }
    None
}

impl Server {
    /// The server as an agent's CLI is given it, with the secrets it has to present. Says why
    /// not if something it needs is missing.
    pub fn tool(&self, secrets: Option<&Values>) -> Result<ToolServer, String> {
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
            Reach::Url { url, headers } => Transport::Http {
                url: url.clone(),
                headers: valued(headers, "header")?,
            },
        };
        Ok(ToolServer {
            name: self.name.clone(),
            transport,
            trusted: self.trusted,
            call_timeout_secs: CALL_TIMEOUT_SECS,
        })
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
                word.get_or_insert_default()
                    .extend(letters.next());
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
fn home() -> Option<String> {
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var(variable).ok().filter(|home| !home.is_empty())
}

/// `~` and `~/…` as the person's home folder: what they mean by it, with no shell there to
/// work it out.
fn at_home(word: String, home: Option<&str>) -> String {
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
            assert_eq!(split(r#""a \"quoted\" \\ $HOME""#), [r#"a "quoted" \ $HOME"#]);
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
        assert!(named(" ").problem(&[], None).unwrap().contains("needs a name"));
        assert!(named("my server").problem(&[], None).unwrap().contains("may only use"));
        assert!(named("a__b").problem(&[], None).unwrap().contains("two underscores"));
        assert!(named("notes_").problem(&[], None).unwrap().contains("begin and end"));
        assert!(named("-notes").problem(&[], None).unwrap().contains("begin and end"));
        assert!(named("Arbor").problem(&[], None).unwrap().contains("own tools"));
        assert!(named(&"x".repeat(33)).problem(&[], None).unwrap().contains("too long"));
        assert_eq!(named("my-server_2").problem(&[], None), None);

        let address = |url: &str| at(url, vec![]).problem(&[], None);
        assert!(address("mcp.linear.app/mcp").unwrap().contains("https://"));
        assert!(address("ftp://example.com").unwrap().contains("https://"));
        assert!(address("https://").unwrap().contains("which site"));
        assert!(address("https://a b.example/mcp").unwrap().contains("spaces"));
        assert_eq!(address("  HTTP://127.0.0.1:8080/mcp  "), None);

        let headers = |headers| at("https://example.com/mcp", headers).problem(&[], None);
        assert_eq!(headers(vec![secret("Authorization", Some("Bearer k"))]), None);
        assert!(headers(vec![secret("X Key", Some("k"))]).unwrap().contains("not a name a header"));
        assert!(
            headers(vec![secret("X-Key", Some("a")), secret("x-key", Some("b"))])
                .unwrap()
                .contains("twice")
        );
        assert!(headers(vec![secret("X-Key", None)]).unwrap().contains("a value"));
        assert!(headers(vec![secret("X-Key", Some("a\nb"))]).unwrap().contains("one line"));
        // A key pasted with its line end is fine: the end is taken off when it is kept.
        assert_eq!(headers(vec![secret("X-Key", Some("abc\n"))]), None);
        // One a CLI would rewrite is not taken; a dollar or a brace by itself is no harm.
        assert!(headers(vec![secret("X-Key", Some("a${HOME}b"))]).unwrap().contains("Claude Code"));
        assert_eq!(headers(vec![secret("X-Key", Some("a$b{c}"))]), None);

        let command = |line: &str| run(line, vec![]).problem(&[], None);
        assert_eq!(command("npx -y some-server"), None);
        assert!(command("   ").unwrap().contains("what command"));
        assert!(command("\"\" --flag").unwrap().contains("what command"));
        assert!(command("run 'this").unwrap().contains("quote"));

        let env = |env| run("server", env).problem(&[], None);
        assert_eq!(env(vec![secret("API_KEY", Some("k")), secret("_x1", Some(""))]), None);
        assert!(env(vec![secret("1KEY", Some("k"))]).unwrap().contains("not a name"));
        assert!(env(vec![secret("MY-KEY", Some("k"))]).unwrap().contains("not a name"));
        assert!(
            env(vec![secret("KEY", Some("a")), secret("KEY", Some("b"))])
                .unwrap()
                .contains("twice")
        );
        assert!(env(vec![secret("KEY", None)]).unwrap().contains("a value"));
    }

    #[test]
    fn a_secret_left_alone_keeps_its_value_and_one_left_out_goes() {
        let first = run(
            " python3 ~/server.py ",
            vec![secret(" API_KEY ", Some(" k-1\n")), secret("REGION", Some("eu"))],
        );
        assert_eq!(first.problem(&[], None), None);
        let (server, values) = first.settle(7, None);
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
        let (server, values) = again.settle(7, Some(&values));
        assert_eq!(values, Values::from([("API_KEY".to_owned(), "k-1".to_owned())]));
        assert!(matches!(&server.reach, Reach::Command { env, .. } if env == &["API_KEY"]));
    }

    #[test]
    fn a_server_is_handed_over_with_its_secrets_or_says_what_is_missing() {
        let (server, values) = at(
            "https://mcp.linear.app/mcp",
            vec![secret("Authorization", Some("Bearer lin_key"))],
        )
        .settle(1, None);
        let tool = server.tool(Some(&values)).unwrap();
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
        let missing = server.tool(None).unwrap_err();
        assert!(missing.contains("header Authorization"), "{missing}");
        assert!(missing.contains("enter it again"), "{missing}");

        let (server, values) = run(
            r#"node "my server.js" --root ~/notes"#,
            vec![secret("TOKEN", Some("t"))],
        )
        .settle(2, None);
        let Transport::Command { program, args, env } = server.tool(Some(&values)).unwrap().transport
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
        assert_eq!(format!("{:?}", secret("API_KEY", Some("k"))), "API_KEY: given");
        // Nor of an address beyond its site, or of a command beyond its program: either can
        // have a key in it.
        let draft = at(
            "https://me:pa55@mcp.example.com/s/k3y-in-path?key=k3y-in-query",
            vec![secret("Authorization", Some("Bearer t0ken"))],
        );
        let printed = format!("{draft:?} {:?}", draft.clone().settle(1, None).0);
        for hidden in ["pa55", "k3y", "t0ken"] {
            assert!(!printed.contains(hidden), "{printed}");
        }
        assert!(printed.contains("https://mcp.example.com") && printed.contains("Authorization"));
        let draft = run("notes-server --token arg-s3cret", vec![secret("KEY", Some("env-s3cret"))]);
        let printed = format!("{draft:?} {:?}", draft.clone().settle(1, None).0);
        assert!(!printed.contains("s3cret"), "{printed}");
        assert!(printed.contains("notes-server") && printed.contains("KEY"), "{printed}");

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
            }
        );
        assert!(!servers[1].enabled && servers[1].trusted);
        let again: Vec<Server> =
            serde_json::from_str(&serde_json::to_string(&servers).unwrap()).unwrap();
        assert_eq!(again, servers);

        let mut secrets = Secrets::default();
        secrets.set(1, Values::from([("Authorization".to_owned(), "k".to_owned())]));
        secrets.set(9, Values::from([("GONE".to_owned(), "k".to_owned())]));
        assert!(secrets.keep_only(&servers));
        assert!(secrets.of(1).is_some() && secrets.of(9).is_none());
        assert!(!secrets.keep_only(&servers));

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
