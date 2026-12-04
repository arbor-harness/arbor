//! What Antigravity's sub-agents do, read from the notes the CLI keeps of them.
//!
//! Over the protocol, handing a task to a sub-agent is a tool call that is over as soon as the
//! sub-agent exists. The sub-agent then works by itself, in a conversation of its own, and
//! tells the agent what came of it in a message; none of that is reported. But the CLI writes
//! every conversation down as it goes, a step to a line, and lists beside a conversation the
//! sub-agents it started:
//!
//! ```text
//! brain/<conversation>/.system_generated/subagents/<sub-agent's conversation>.json
//! brain/<conversation>/.system_generated/logs/transcript.jsonl
//! ```
//!
//! [`Follower`] reads those, and [`Reader`] makes of a sub-agent's steps what the protocol
//! would have said of them: the model it runs on, each tool it calls, what it writes back,
//! and that it has finished. These files are the CLI's own business and may change with it,
//! so nothing here is relied on: a sub-agent whose notes cannot be found or read is one whose
//! end is taken from the turn ending, as before.
//!
//! As Antigravity 1.5.23 writes them.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::decode::Seen;
use crate::event::{AgentEvent, TextKind};
use crate::wire::{MAX_SUMMARY_CHARS, clip, owned, str_of, truncate_chars};

/// How often a sub-agent's conversation may be looked at and found to be nobody's before it
/// is left alone: one that was started in an earlier run of this conversation.
const TRIES: u8 = 20;

/// The tool a sub-agent writes to another agent with.
const MESSAGE: &str = "send_message";

/// Where the CLI keeps its notes unless told otherwise.
pub(crate) fn usual_notes() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join(".gemini").join("antigravity-cli"))
}

/// One sub-agent's conversation, being read as it grows.
#[derive(Debug)]
struct Followed {
    path: PathBuf,
    /// How much of the file has been read, and what of that has yet to end in a new line.
    read: u64,
    rest: Vec<u8>,
    reader: Reader,
}

#[derive(Debug)]
pub(crate) struct Follower {
    /// The CLI's `brain` directory. `None` when there is no telling where it is.
    brain: Option<PathBuf>,
    followed: Vec<Followed>,
    /// The sub-agents looked at that were nobody's, and how often.
    passed: HashMap<String, u8>,
}

impl Follower {
    /// `notes` is the CLI's own directory, the one its `brain` is in.
    pub fn new(notes: Option<PathBuf>) -> Self {
        Self {
            brain: notes.map(|notes| notes.join("brain")),
            followed: Vec::new(),
            passed: HashMap::new(),
        }
    }

    /// What has been written since the last look. `unfound` are the workers of `session`
    /// whose conversations are not known yet, each as the call that started it and the brief
    /// it was given.
    pub fn look(&mut self, session: &str, unfound: &[(String, String)]) -> Vec<Seen> {
        let mut seen = Vec::new();
        let Some(brain) = self.brain.clone() else {
            return seen;
        };
        // What comes from the CLI is a name, never a way out of the directory.
        if !is_name(session) {
            return seen;
        }
        if !unfound.is_empty() {
            self.find(&brain, session, unfound, &mut seen);
        }
        for followed in &mut self.followed {
            followed.catch_up(&mut seen);
        }
        seen
    }

    /// Match the sub-agents `session` has started to the workers they are. A sub-agent's
    /// conversation opens with the brief it was given, which is how it is known.
    fn find(
        &mut self,
        brain: &Path,
        session: &str,
        unfound: &[(String, String)],
        seen: &mut Vec<Seen>,
    ) {
        let listed = brain
            .join(session)
            .join(".system_generated")
            .join("subagents");
        let Ok(entries) = std::fs::read_dir(listed) else {
            return;
        };
        let mut conversations: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".json").map(str::to_owned)
            })
            .filter(|name| is_name(name))
            .filter(|name| {
                !self
                    .followed
                    .iter()
                    .any(|known| known.reader.conversation == *name)
            })
            .filter(|name| self.passed.get(name).is_none_or(|tries| *tries < TRIES))
            .collect();
        conversations.sort();
        let mut unfound: Vec<&(String, String)> = unfound.iter().collect();
        for conversation in conversations {
            let path = brain
                .join(&conversation)
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            // Not written yet: look again next time.
            let Some(opening) = first_line(&path) else {
                continue;
            };
            let brief = serde_json::from_str::<Value>(&opening)
                .ok()
                .and_then(|step| owned(&step["content"]))
                .unwrap_or_default();
            let whose = unfound.iter().position(|(_, task)| {
                let task = task.trim();
                !task.is_empty() && brief.contains(task)
            });
            let Some(at) = whose else {
                *self.passed.entry(conversation).or_default() += 1;
                continue;
            };
            let (worker, _) = unfound.remove(at);
            seen.push(Seen::Found {
                worker: worker.clone(),
                conversation: conversation.clone(),
            });
            self.followed.push(Followed {
                path,
                read: 0,
                rest: Vec::new(),
                reader: Reader::new(worker.clone(), conversation, session.to_owned()),
            });
        }
    }
}

impl Followed {
    fn catch_up(&mut self, seen: &mut Vec<Seen>) {
        let Ok(mut file) = std::fs::File::open(&self.path) else {
            return;
        };
        let Ok(length) = file.metadata().map(|meta| meta.len()) else {
            return;
        };
        if length < self.read {
            // Written afresh. The reader knows which steps it has had.
            self.read = 0;
            self.rest.clear();
        }
        if length == self.read || file.seek(SeekFrom::Start(self.read)).is_err() {
            return;
        }
        let mut added = Vec::new();
        if file
            .take(length - self.read)
            .read_to_end(&mut added)
            .is_err()
        {
            return;
        }
        self.read += added.len() as u64;
        self.rest.extend(added);
        // A step is whole once its line has ended.
        while let Some(end) = self.rest.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.rest.drain(..=end).collect();
            if let Ok(step) = serde_json::from_slice::<Value>(&line) {
                self.reader.step(&step, seen);
            }
        }
    }
}

fn first_line(path: &Path) -> Option<String> {
    let mut line = String::new();
    BufReader::new(std::fs::File::open(path).ok()?)
        .read_line(&mut line)
        .ok()?;
    line.ends_with('\n').then_some(line)
}

/// Whether `text` is one plain name in a directory.
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text != "."
        && text != ".."
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// The steps of one sub-agent's conversation, turned into what it was seen to do. Does no
/// reading itself, so that all of it can be tested without a CLI.
#[derive(Debug)]
pub(crate) struct Reader {
    /// The call that started the sub-agent, which is what it goes by.
    worker: String,
    conversation: String,
    /// The conversation that started it, which is who it reports to.
    parent: String,
    /// The last step made something of.
    last: Option<u64>,
    /// The calls of the latest step that have yet to be answered, in order. `None` for one
    /// that is not shown as a call.
    waiting: VecDeque<Option<String>>,
    model: Option<String>,
    tokens: u64,
    tool_uses: u64,
    /// It has written to the agent since it last began.
    reported: bool,
    done: bool,
}

impl Reader {
    pub fn new(worker: String, conversation: String, parent: String) -> Self {
        Self {
            worker,
            conversation,
            parent,
            last: None,
            waiting: VecDeque::new(),
            model: None,
            tokens: 0,
            tool_uses: 0,
            reported: false,
            done: false,
        }
    }

    pub fn step(&mut self, step: &Value, seen: &mut Vec<Seen>) {
        let Some(index) = step["step_index"].as_u64() else {
            return;
        };
        if self.last.is_some_and(|last| index <= last) {
            return;
        }
        self.last = Some(index);
        match str_of(&step["type"]) {
            "PLANNER_RESPONSE" => self.said(index, step, seen),
            // What a call came to. They are answered in the order they were made.
            "GENERIC" => {
                if let Some(Some(id)) = self.waiting.pop_front() {
                    let output = result_of(str_of(&step["content"]));
                    seen.push(Seen::Event(AgentEvent::ToolResult {
                        id,
                        is_error: failed(&output),
                        output: clip(output),
                    }));
                }
            }
            // The model could not be reached. The CLI tries again by itself, so this is
            // where the sub-agent is and not yet how it ended.
            "ERROR_MESSAGE" => {
                let why = str_of(&step["error"]).lines().next().unwrap_or_default();
                if !why.is_empty() {
                    self.progress(Some(truncate_chars(why, MAX_SUMMARY_CHARS)), None, seen);
                }
            }
            // Its brief, which is known already, and what it is told later: that a command
            // of its own has ended, or what the agent wrote back.
            _ => {}
        }
    }

    /// The model's turn in the conversation: what it thought and wrote, and the tools it
    /// asked for.
    fn said(&mut self, index: u64, step: &Value, seen: &mut Vec<Seen>) {
        let worker = self.worker.clone();
        if self.done {
            self.done = false;
            self.reported = false;
            seen.push(Seen::Resumed {
                worker: worker.clone(),
            });
        }
        // Calls the last turn made that were never answered are over all the same.
        self.settle(seen);

        let model = owned(&step["model"]).filter(|model| self.model.as_ref() != Some(model));
        if model.is_some() {
            self.model = model.clone();
        }
        // What the conversation has come to: all the model was sent this time, and its answer.
        let count = |name: &str| step[name].as_u64().unwrap_or(0);
        let tokens = count("input_tokens") + count("cache_read_tokens") + count("output_tokens");
        if tokens > 0 {
            self.tokens = tokens;
        }

        let text = |kind: TextKind, tag: &str, text: &str| {
            Seen::Event(AgentEvent::Text {
                item: format!("{worker}-{index}-{tag}"),
                kind,
                text: text.to_owned(),
                parent: Some(worker.clone()),
            })
        };
        if let Some(thought) = owned(&step["thinking"]) {
            seen.push(text(TextKind::Reasoning, "thought", thought.trim_end()));
        }
        if let Some(wrote) = owned(&step["content"]) {
            seen.push(text(TextKind::Assistant, "said", &wrote));
        }

        let calls = step["tool_calls"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut doing = None;
        for (at, call) in calls.iter().enumerate() {
            let name = str_of(&call["name"]);
            let input = arguments(&call["args"]);
            if name == MESSAGE {
                // Written to another agent: to the one that started it, this is its report.
                if str_of(&input["Recipient"]) == self.parent {
                    self.reported = true;
                }
                if let Some(message) = owned(&input["Message"]) {
                    seen.push(text(
                        TextKind::Assistant,
                        &format!("message-{at}"),
                        &message,
                    ));
                }
                self.waiting.push_back(None);
                continue;
            }
            let id = format!("{}:{index}:{at}", self.conversation);
            let (shown, summary) = call_shown(name, &input);
            self.tool_uses += 1;
            self.waiting.push_back(Some(id.clone()));
            doing = Some(summary.clone());
            seen.push(Seen::Event(AgentEvent::ToolCall {
                id,
                name: shown.to_owned(),
                summary,
                input,
                parent: Some(worker.clone()),
            }));
        }
        self.progress(doing, model, seen);

        // With nothing more to call for, it waits: for a command of its own to end, or, its
        // report made, for nothing at all.
        if calls.is_empty() && self.reported && str_of(&step["status"]) != "RUNNING" {
            self.done = true;
            seen.push(Seen::Done { worker });
        }
    }

    fn settle(&mut self, seen: &mut Vec<Seen>) {
        for id in self.waiting.drain(..).flatten() {
            seen.push(Seen::Event(AgentEvent::ToolResult {
                id,
                output: String::new(),
                is_error: false,
            }));
        }
    }

    fn progress(&self, activity: Option<String>, model: Option<String>, seen: &mut Vec<Seen>) {
        seen.push(Seen::Event(AgentEvent::SubagentProgress {
            id: self.worker.clone(),
            activity,
            model,
            tokens: (self.tokens > 0).then_some(self.tokens),
            tool_uses: (self.tool_uses > 0).then_some(self.tool_uses),
        }));
    }
}

/// A call's arguments. The notes keep each as the JSON it was written in, inside a string.
fn arguments(args: &Value) -> Value {
    let Some(args) = args.as_object() else {
        return args.clone();
    };
    args.iter()
        .map(|(name, value)| {
            let read = value
                .as_str()
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .unwrap_or_else(|| value.clone());
            (name.clone(), read)
        })
        .collect::<serde_json::Map<String, Value>>()
        .into()
}

/// What a call is shown as: the kind of tool, in the words the protocol's own kinds are shown
/// in, and a line saying what it is on. The notes give only the tool's own name.
fn call_shown(name: &str, input: &Value) -> (&'static str, String) {
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    let shown = if has(&["command", "shell", "terminal"]) {
        "Run"
    } else if has(&["write", "edit", "replace", "create", "patch"]) {
        "Edit"
    } else if has(&["delete", "remove"]) {
        "Delete"
    } else if has(&["search", "grep", "find", "glob"]) {
        "Search"
    } else if has(&["read", "view", "list"]) {
        "Read"
    } else if has(&["fetch", "url", "browse"]) {
        "Fetch"
    } else {
        "Tool"
    };
    let field = |names: &[&str]| names.iter().find_map(|name| owned(&input[*name]));
    let path = || {
        field(&[
            "Path",
            "AbsolutePath",
            "TargetFile",
            "File",
            "DirectoryPath",
        ])
    };
    let summary = match shown {
        "Run" => field(&["CommandLine", "Command"]),
        "Read" | "Edit" | "Delete" => path().map(|path| {
            format!(
                "File {}",
                path.rsplit(['/', '\\']).next().unwrap_or_default()
            )
        }),
        _ => None,
    }
    .or_else(|| field(&["toolSummary", "Query", "Url"]))
    .unwrap_or_else(|| format!("Run {name}"));
    (shown, truncate_chars(&summary, MAX_SUMMARY_CHARS))
}

/// What a call came to, without the lines the notes put before it saying when.
fn result_of(content: &str) -> String {
    content
        .lines()
        .skip_while(|line| line.starts_with("Created At:") || line.starts_with("Completed At:"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether a result says, in the CLI's own words, that a command did not end well.
fn failed(output: &str) -> bool {
    output
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("Command exited with code "))
        .is_some_and(|code| code.trim_end_matches('.').trim() != "0")
}

#[cfg(test)]
mod tests;
