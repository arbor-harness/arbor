//! Models that run on the person's own computer, as helpers for the small tasks of a feature.
//!
//! A team's architect and workers run on a subscription, and every task they do is paid for out
//! of it. A good deal of what a team does needs no such model: committing what was built,
//! running the tests and saying which failed, finding where a name is used. A model the person
//! runs themselves, with Ollama, LM Studio, llama.cpp, vLLM or anything else that speaks the
//! chat-completions protocol those all share, can do that for nothing.
//!
//! - [`LocalModel`]: one such model as the person set it up, kept with the board.
//! - [`brief`]: what an architect is told about the ones there are, and what to give them.
//! - [`find`]: finding the servers running on this computer, and trying a model out.
//! - [`chat`]: asking a model something and reading its answer as it arrives.
//! - [`worker`]: one task done by a local model, with tools to look and to act.
//! - [`lead`]: a local model at the head of a team, in place of a CLI's architect.
//! - [`served`]: the tool servers the person set up, as a local model reaches them.
//!
//! No CLI is involved. The application runs these workers itself, which is why they can be
//! used by a team of any CLI, and why what they may do is decided here: see [`worker`].

pub mod chat;
pub mod find;
pub mod lead;
pub(crate) mod served;
#[cfg(test)]
pub(crate) mod stand_in;
pub mod worker;

use serde::{Deserialize, Serialize};

/// How much a local model can be trusted with, in the person's judgement. It decides what the
/// architect is told to give it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strength {
    /// Chores: tasks that are small, spelled out, and easy to check.
    #[default]
    Small,
    /// A worker's tasks too: a self-contained piece of code from a clear brief.
    Capable,
}

/// A model on the person's own computer (or one they run elsewhere), set up to be given tasks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalModel {
    pub id: u64,
    /// How an architect refers to it. Letters, digits, `-` and `_`.
    pub name: String,
    /// Where its server takes chat completions from, up to and including the version:
    /// `http://127.0.0.1:11434/v1`.
    pub url: String,
    /// What the server calls the model.
    pub model: String,
    /// Switched off, it is kept but no architect is told of it.
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub strength: Strength,
    /// What to give it, in the person's own words, for the architect to read. May be empty.
    #[serde(default)]
    pub tasks: String,
    /// How hard it should think, in its server's words ("low", "high", …). `None` leaves that
    /// to the model.
    #[serde(default)]
    pub effort: Option<String>,
    /// Whether it called a tool when it was last tried. `None` until it has been tried. One
    /// that does not cannot run a command or open a file, and is given no tasks.
    #[serde(default)]
    pub tools: Option<bool>,
    /// Whether it read a picture when it was last tried. `None` until it has been tried. One
    /// that does is given the computer: it is shown the screen, and works the mouse and keys.
    #[serde(default)]
    pub sees: Option<bool>,
    /// How many tasks its server is given at once. The tasks of every model at that server
    /// count, and one handed over beyond that waits its turn.
    #[serde(default = "one")]
    pub at_once: u32,
}

/// The most tasks a server may be set to take at once.
pub const MOST_AT_ONCE: u32 = 16;

/// What an agent or a worker is said to run on when it runs on a local model: given where a
/// provider is named, with the local model's name as its model. No CLI is called this.
pub const PROVIDER: &str = "local";

impl LocalModel {
    /// Whether an architect is told of it: it is switched on, and not known to be unable to
    /// use tools.
    pub fn usable(&self) -> bool {
        self.enabled && self.tools != Some(false)
    }
}

fn yes() -> bool {
    true
}

fn one() -> u32 {
    1
}

/// What a new or changed local model is made of, as an interface sends it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct LocalDraft {
    pub name: String,
    pub url: String,
    pub model: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub strength: Strength,
    #[serde(default)]
    pub tasks: String,
    #[serde(default)]
    pub effort: Option<String>,
    /// How many tasks its server is given at once: see [`LocalModel::at_once`].
    #[serde(default = "one")]
    pub at_once: u32,
    /// The key its server wants, if it wants one. `None` keeps the one already saved; an empty
    /// one removes it. An interface is never told a key, so it cannot send back one the person
    /// left alone.
    #[serde(default)]
    pub key: Option<String>,
}

/// Without the key: a draft is part of a command, and commands get printed.
impl std::fmt::Debug for LocalDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let key = match self.key.as_deref() {
            Some("") => "removed",
            Some(_) => "given",
            None => "kept",
        };
        f.debug_struct("LocalDraft")
            .field("name", &self.name)
            .field("url", &crate::agent::origin(&self.url))
            .field("model", &self.model)
            .field("enabled", &self.enabled)
            .field("strength", &self.strength)
            .field("at_once", &self.at_once)
            .field("key", &key)
            .finish()
    }
}

/// The name a local model's key is kept under, among the application's secrets.
pub(crate) const KEY: &str = "key";

impl LocalDraft {
    /// Why this cannot be saved as it is, if it cannot. `taken` are the names of the other
    /// local models, in lower case.
    pub fn problem(&self, taken: &[String]) -> Option<String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Some("Give it a name: it is what the architect calls it.".to_owned());
        }
        let fits = name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if !fits {
            return Some("The name may only use letters, digits, - and _.".to_owned());
        }
        if name.chars().count() > 32 {
            return Some("The name is too long: 32 characters at most.".to_owned());
        }
        if taken.contains(&name.to_lowercase()) {
            return Some(format!("There is already a local model named {name}."));
        }
        if self.model.trim().is_empty() {
            return Some("Say which model: the name its server knows it by.".to_owned());
        }
        if !(1..=MOST_AT_ONCE).contains(&self.at_once) {
            return Some(format!(
                "It can be given from 1 to {MOST_AT_ONCE} tasks at once."
            ));
        }
        address(&self.url).err()
    }

    /// The model this draft describes, as `id`. `was` is the model it is a change to, if it is
    /// one: what was found out about that one still holds while it is the same model at the
    /// same place.
    pub fn settle(&self, id: u64, was: Option<&LocalModel>) -> LocalModel {
        // Checked by `problem` before anything is settled.
        let url = address(&self.url).unwrap_or_else(|_| self.url.trim().to_owned());
        let model = self.model.trim().to_owned();
        let same = was.filter(|was| was.url == url && was.model == model);
        let (tools, sees) = (
            same.and_then(|was| was.tools),
            same.and_then(|was| was.sees),
        );
        LocalModel {
            id,
            name: self.name.trim().to_owned(),
            url,
            model,
            enabled: self.enabled,
            strength: self.strength,
            tasks: self.tasks.trim().to_owned(),
            effort: self
                .effort
                .as_deref()
                .map(str::trim)
                .filter(|effort| !effort.is_empty())
                .map(str::to_owned),
            tools,
            sees,
            at_once: self.at_once,
        }
    }
}

/// Where a server takes chat completions from, worked out from what a person typed for it:
/// `localhost:11434`, `http://localhost:11434/`, `http://localhost:11434/v1` and
/// `http://localhost:11434/v1/chat/completions` are all `http://localhost:11434/v1`. An address
/// with a path of its own is kept as it is, since not every server puts its version at `/v1`.
pub fn address(typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err("Give the address of the model's server.".to_owned());
    }
    if typed.contains(char::is_whitespace) {
        return Err("An address has no spaces in it.".to_owned());
    }
    let with_scheme = if typed.contains("://") {
        typed.to_owned()
    } else {
        format!("http://{typed}")
    };
    let (scheme, rest) = with_scheme.split_once("://").unwrap_or(("http", typed));
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("A model's server is at an http:// or https:// address.".to_owned());
    }
    // Nothing after a `?` or `#` belongs to where the server is.
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = match rest.split_once('/') {
        Some((host, path)) => (host, path),
        None => (rest, ""),
    };
    if host.is_empty() {
        return Err("The address has no host in it.".to_owned());
    }
    let mut path = path.trim_end_matches('/');
    for ending in ["/chat/completions", "/completions", "/models"] {
        if let Some(before) = path.strip_suffix(ending) {
            path = before;
        }
    }
    let path = match path {
        "" | "chat/completions" | "models" => "v1",
        path => path,
    };
    Ok(format!("{scheme}://{host}/{path}"))
}

/// Whether `url` is on this computer, going by its host. What is sent to any other address
/// leaves the machine.
pub fn on_this_computer(url: &str) -> bool {
    let host = crate::agent::origin(url);
    let host = host
        .split_once("://")
        .map_or(host.as_str(), |(_, host)| host);
    // An IPv6 address is written in brackets, with any port after them.
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    let host = host.to_ascii_lowercase();
    host == "localhost"
        || host == "::1"
        || host == "0.0.0.0"
        || host.ends_with(".localhost")
        || host.starts_with("127.")
}

/// The server `url` is at, written one way however it was typed, so that two models at one
/// server are known to share it: this computer goes by more than one name.
pub fn server(url: &str) -> String {
    let origin = crate::agent::origin(url).to_ascii_lowercase();
    let (scheme, host) = origin
        .split_once("://")
        .unwrap_or(("http", origin.as_str()));
    for here in ["localhost", "[::1]", "0.0.0.0"] {
        if let Some(port) = host.strip_prefix(here)
            && (port.is_empty() || port.starts_with(':'))
        {
            return format!("{scheme}://127.0.0.1{port}");
        }
    }
    format!("{scheme}://{host}")
}

/// The tasks a small local model is given: each a kind of task, and what it covers. They are
/// what the architect is told, and what the person is shown.
pub const SMALL_TASKS: [(&str, &str); 6] = [
    (
        "Git chores",
        "status and diff summaries, staging, writing a commit message from the diff, committing, \
         making or switching a branch, pushing, fetching, tagging, finding when a line changed",
    ),
    (
        "Running a check and reporting",
        "tests, a linter, a type check, a build or a formatter, and which tests failed or which \
         lines the errors are on",
    ),
    (
        "Finding things",
        "where a name is defined or used, which files match a pattern, what a file or a folder \
         holds",
    ),
    (
        "Mechanical edits you spell out",
        "a rename across a few files, a version number, a changelog entry, a typo, an import, a \
         change you describe exactly",
    ),
    (
        "Boilerplate from a pattern",
        "a test case modelled on the one beside it, a config entry, comments for a function",
    ),
    (
        "Boiling output down",
        "the gist of a long log, the changes between two commits as a list, a draft of a pull \
         request description from the diff",
    ),
];

/// What a small local model is not given.
pub const NOT_FOR_SMALL: &str = "Keep for yourself and your workers anything that takes \
    judgement or an understanding of the whole codebase: design, a feature that spans files, a \
    bug whose cause is not yet known, a merge conflict, code where a mistake is costly or hard \
    to see.";

/// What an architect is told about the local models it can hand tasks to, or `None` when none
/// of `models` is to be used. `tool` is how its CLI names the tool it hands them over with.
pub fn brief(models: &[LocalModel], tool: &str) -> Option<String> {
    let on: Vec<&LocalModel> = models.iter().filter(|model| model.usable()).collect();
    if on.is_empty() {
        return None;
    }
    let mut brief = format!(
        "Local models. This computer runs models of its own, which cost none of the person's \
         subscription. The person set them up so that a feature's small tasks are done there \
         and not by you. They are far less capable than you, and good enough for tasks that are \
         small and well defined. So before you run the tests, a build, a linter or a search \
         yourself, or make a commit, a branch or a push, hand that to a local model instead, \
         with the {tool} tool of the arbor tools (look it up by that name if it is not among \
         your tools yet). Do so even when the task looks quick: what is done there is not paid \
         for, and neither is reading what it printed. Keep for yourself only what you have to \
         see with your own eyes to decide what comes next, such as a look at one file.\n\n\
         What suits a small local model:\n"
    );
    for (kind, covers) in SMALL_TASKS {
        brief.push_str(&format!("- {kind}: {covers}.\n"));
    }
    brief.push_str(&format!("{NOT_FOR_SMALL}\n\nThe local models there are:\n"));
    for model in &on {
        let strength = match model.strength {
            Strength::Small => "small: give it the tasks above".to_owned(),
            Strength::Capable => "capable: besides the tasks above, it can take a \
                                  self-contained piece of code from a clear brief, such as one \
                                  function, the tests for one module, or a fix whose cause you \
                                  already know"
                .to_owned(),
        };
        brief.push_str(&format!(
            "- `{}` ({}), {strength}.",
            model.name, model.model
        ));
        brief.push_str(&match model.at_once {
            0 | 1 => " It does one task at a time: wait for its report before you hand it another."
                .to_owned(),
            most => format!(" It does up to {most} tasks at once."),
        });
        if !model.tasks.is_empty() {
            brief.push_str(&format!(
                " The person says of it: {}",
                model.tasks.trim_end_matches('.')
            ));
            brief.push('.');
        }
        brief.push('\n');
    }
    brief.push_str(
        "\nA local model sees nothing but the task you write, so make it complete: what to do, \
         in which files, and what to report back. One task to a call, small enough to finish in \
         a few steps. A task handed over while its model has as many as it does at once waits \
         its turn, and the call returns that much later. It works in this folder with its own tools: it can run commands and read, \
         write and edit files, under the same permissions as you. Its report comes back with \
         Arbor's own record of the commands it ran and how each ended, and the files it changed. \
         Go by that record, and look at the result yourself where it matters: a small model \
         sometimes says a thing is done when it is not. If its report begins \"Needs more:\", or \
         a task has come back wrong, do not send it again unchanged: do it yourself or give it \
         to a worker.",
    );
    brief.push_str(&format!(
        "\n\nMost of a feature's chores are done by whoever you hand the work to, not by you, \
         so the local models are theirs to use as well. The workers set up for you have been \
         told so. A helper you bring in yourself has not: end its brief by telling it to hand \
         its own test runs, builds, searches and git chores to a local model with the {tool} \
         tool of the arbor tools, under the name of the model, and to go by the record that \
         comes back."
    ));
    Some(brief)
}

/// What a worker of a team is told about the local models, after its own standing
/// instructions, or `None` when none of `models` is to be used. A worker does most of a
/// feature's chores, and sees nothing of what its architect was told. `tool` is how its CLI
/// names the tool tasks are handed over with.
pub fn for_a_worker(models: &[LocalModel], tool: &str) -> Option<String> {
    let on: Vec<String> = models
        .iter()
        .filter(|model| model.usable())
        .map(|model| format!("`{}`", model.name))
        .collect();
    if on.is_empty() {
        return None;
    }
    Some(format!(
        "Local models. This computer runs models of its own, which cost none of the person's \
         subscription, and the person wants the small chores of the work done there. So before \
         you run the tests, a build, a linter or a search across the project yourself, or make \
         a commit, hand that to one of them with the {tool} tool of the arbor tools (look it \
         up by that name if it is not among your tools yet), naming it in `model`: {}. It sees \
         nothing but the task you write, so say what to do, in which files, and what to report \
         back. It works in this folder and can run commands and read and edit files. Its \
         report comes back with Arbor's own record of the commands it ran and how each ended: \
         go by that record. Do the chore yourself only if you have no such tool, or once a \
         task has come back wrong. What takes judgement stays with you.",
        on.join(", ")
    ))
}

/// What an architect that is proposing a team is told about the local models, so that it does
/// not propose a worker for what they will do. `None` when none of `models` is switched on.
pub fn for_a_team(models: &[LocalModel]) -> Option<String> {
    let on: Vec<String> = models
        .iter()
        .filter(|model| model.usable())
        .map(|model| format!("`{}` ({})", model.name, model.model))
        .collect();
    if on.is_empty() {
        return None;
    }
    let chores: Vec<String> = SMALL_TASKS
        .iter()
        .map(|(kind, _)| kind.to_lowercase())
        .collect();
    Some(format!(
        "Besides the workers you propose, this computer runs local models that cost none of the \
         person's subscription: {}. Once the work starts you will hand them the small tasks \
         with a tool of their own ({}). Propose no worker for such tasks, and say in your \
         reasoning what you would leave to a local model.",
        on.join(", "),
        chores.join("; "),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(name: &str, url: &str, model: &str) -> LocalDraft {
        LocalDraft {
            name: name.into(),
            url: url.into(),
            model: model.into(),
            enabled: true,
            strength: Strength::Small,
            tasks: String::new(),
            effort: None,
            at_once: 1,
            key: None,
        }
    }

    #[test]
    fn an_address_is_taken_however_it_was_typed() {
        for typed in [
            "localhost:11434",
            "http://localhost:11434",
            "http://localhost:11434/",
            "http://localhost:11434/v1",
            "http://localhost:11434/v1/",
            "http://localhost:11434/v1/chat/completions",
            "http://localhost:11434/v1/models",
            "  HTTP://localhost:11434/v1?x=1  ",
        ] {
            assert_eq!(
                address(typed).unwrap(),
                "http://localhost:11434/v1",
                "{typed}"
            );
        }
        // A server that keeps its version elsewhere is taken at its word.
        assert_eq!(
            address("http://localhost:12434/engines/v1").unwrap(),
            "http://localhost:12434/engines/v1"
        );
        assert_eq!(
            address("https://box.example/api/v3/chat/completions").unwrap(),
            "https://box.example/api/v3"
        );
        for typed in ["", "   ", "ftp://box/v1", "http://", "http://a b/v1"] {
            assert!(address(typed).is_err(), "{typed}");
        }
    }

    #[test]
    fn an_address_on_this_computer_is_told_from_one_elsewhere() {
        for url in [
            "http://127.0.0.1:11434/v1",
            "http://localhost:1234/v1",
            "http://[::1]:8080/v1",
            "http://127.1.2.3/v1",
        ] {
            assert!(on_this_computer(url), "{url}");
        }
        for url in [
            "http://192.168.1.20:11434/v1",
            "https://models.example.com/v1",
            "http://localhost.example.com/v1",
        ] {
            assert!(!on_this_computer(url), "{url}");
        }
    }

    #[test]
    fn two_models_at_one_server_are_known_to_share_it() {
        let one = server("http://localhost:11434/v1");
        assert_eq!(one, "http://127.0.0.1:11434");
        for same in [
            "http://127.0.0.1:11434/engines/v1",
            "HTTP://LOCALHOST:11434/v1",
            "http://0.0.0.0:11434/v1",
        ] {
            assert_eq!(server(same), one, "{same}");
        }
        assert_eq!(server("http://[::1]:8080/v1"), "http://127.0.0.1:8080");
        for other in [
            "http://localhost:1234/v1",
            "http://localhost.example.com:11434/v1",
            "https://localhost:11434/v1",
        ] {
            assert_ne!(server(other), one, "{other}");
        }
    }

    /// One that was set up before there was a number of tasks to set does one at a time.
    #[test]
    fn a_model_saved_without_a_number_of_tasks_does_one_at_a_time() {
        let saved: LocalModel = serde_json::from_str(
            r#"{ "id": 1, "name": "old", "url": "http://127.0.0.1:11434/v1", "model": "m" }"#,
        )
        .unwrap();
        assert_eq!(saved.at_once, 1);
    }

    #[test]
    fn a_draft_says_what_stands_in_its_way() {
        let taken = vec!["inkling".to_owned()];
        assert_eq!(
            draft("qwen", "localhost:11434", "qwen3:4b").problem(&taken),
            None
        );
        let problem = |draft: LocalDraft| draft.problem(&taken).unwrap_or_default();
        assert!(problem(draft("", "localhost:1", "m")).contains("name"));
        assert!(problem(draft("my model", "localhost:1", "m")).contains("letters"));
        assert!(problem(draft("Inkling", "localhost:1", "m")).contains("already"));
        assert!(problem(draft("qwen", "localhost:1", " ")).contains("which model"));
        assert!(problem(draft("qwen", "ftp://x", "m")).contains("http://"));
        for at_once in [0, 17] {
            let wrong = LocalDraft {
                at_once,
                ..draft("qwen", "localhost:1", "m")
            };
            assert!(problem(wrong).contains("from 1 to 16 tasks"));
        }

        let mut typed = draft(" qwen ", "localhost:11434", " qwen3:4b ");
        typed.effort = Some(" low ".into());
        typed.at_once = 3;
        let mut settled = typed.settle(7, None);
        assert_eq!(settled.id, 7);
        assert_eq!(settled.name, "qwen");
        assert_eq!(settled.url, "http://localhost:11434/v1");
        assert_eq!(settled.model, "qwen3:4b");
        assert_eq!(settled.effort.as_deref(), Some("low"));
        assert_eq!(settled.tools, None);
        assert_eq!(settled.at_once, 3);

        // What was found out about a model holds while it is the same one at the same place.
        settled.tools = Some(true);
        typed.name = "renamed".into();
        typed.effort = Some("  ".into());
        let renamed = typed.settle(7, Some(&settled));
        assert_eq!((renamed.tools, renamed.effort), (Some(true), None));
        typed.model = "another".into();
        assert_eq!(typed.settle(7, Some(&settled)).tools, None);
    }

    #[test]
    fn a_draft_is_printed_without_its_key() {
        let mut with_key = draft("qwen", "http://me:pa55@box.example/v1", "m");
        with_key.key = Some("s3cret".into());
        let printed = format!("{with_key:?}");
        assert!(
            !printed.contains("s3cret") && !printed.contains("pa55"),
            "{printed}"
        );
        assert!(printed.contains("given"));
    }

    fn model(name: &str, strength: Strength, enabled: bool, tasks: &str) -> LocalModel {
        LocalModel {
            id: 1,
            name: name.into(),
            url: "http://127.0.0.1:11434/v1".into(),
            model: format!("{name}:latest"),
            enabled,
            strength,
            tasks: tasks.into(),
            effort: None,
            tools: None,
            sees: None,
            at_once: 1,
        }
    }

    #[test]
    fn an_architect_is_told_of_the_models_that_are_on_and_what_suits_them() {
        assert_eq!(brief(&[], "local_task"), None);
        assert_eq!(
            brief(&[model("off", Strength::Small, false, "")], "local_task"),
            None
        );

        let models = [
            model(
                "inkling",
                Strength::Small,
                true,
                "Git and running the tests.",
            ),
            LocalModel {
                at_once: 3,
                ..model("big", Strength::Capable, true, "")
            },
            model("off", Strength::Small, false, ""),
            // One that was tried and does not call tools is given nothing.
            LocalModel {
                tools: Some(false),
                ..model("mute", Strength::Small, true, "")
            },
        ];
        let told = brief(&models, "local_task").unwrap();
        assert!(
            told.contains("with the local_task tool of the arbor tools (look it up"),
            "{told}"
        );
        // Whoever it brings in itself is to be told, since nobody else tells them.
        assert!(
            told.contains("A helper you bring in yourself has not: end its brief"),
            "{told}"
        );

        // A worker is told in fewer words, and of the ones in use only.
        assert_eq!(for_a_worker(&models[2..], "local_task"), None);
        let worker = for_a_worker(&models, "local_task").unwrap();
        assert!(
            worker.contains("with the local_task tool of the arbor tools"),
            "{worker}"
        );
        assert!(told.contains("Git chores"));
        assert!(told.contains("- `inkling` (inkling:latest), small"));
        assert!(told.contains("The person says of it: Git and running the tests.\n"));
        assert!(told.contains("- `big` (big:latest), capable"));
        assert!(
            told.contains("small: give it the tasks above. It does one task at a time: wait"),
            "{told}"
        );
        assert!(
            told.contains("already know. It does up to 3 tasks at once.\n"),
            "{told}"
        );
        assert!(!told.contains("`off`") && !told.contains("`mute`"));
        assert!(told.contains("Needs more:"));

        let team = for_a_team(&models).unwrap();
        assert!(team.contains("`inkling`") && team.contains("`big`"));
        assert!(!team.contains("`off`") && !team.contains("`mute`"));
        assert!(team.contains("git chores"));
        assert_eq!(for_a_team(&[]), None);
    }
}
