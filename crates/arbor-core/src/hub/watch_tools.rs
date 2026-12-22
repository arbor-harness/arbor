//! The tools that set up watches: `list_watches`, `get_watch`, `add_watch`, `update_watch` and
//! `remove_watch`, for agents, chats and programs outside.
//!
//! Nobody gets further by way of them than they may go themselves. A watch runs with nobody
//! there to ask, so one that lets what it starts do more without asking than its maker may is
//! made switched off, as a schedule is. And Arbor cannot tell that a command only reads, or
//! what answers at a web address: a watch on either that an agent or a chat makes or changes
//! is always switched off, and only the person switches it on.

use serde_json::{Value, json};

use super::setup_tools::{PERMISSIONS, at, filled, pretty};
use super::{Caller, State, id_in};
use crate::agent::PermissionMode;
use crate::servers::Secret;
use crate::tools::ToolSpec;
use crate::watch::reading::Reading;
use crate::watch::{
    Counts, Folder, LEAST_EVERY_SECS, Model, RunState, Runs, SOONEST, Source, SourceDraft, Start,
    Watch, WatchDraft,
};

/// How many lines of its log, and how many runs, a watch read in full is shown with.
const LOG_READ: usize = 40;
const RUNS_READ: usize = 12;

const READING: &str = "How what the source returns is read, with no model. A part is named by \
     the names that lead to it, joined by dots (data.items, head.sha, labels.*.name, where * \
     is every entry of a list); \"\" is the thing itself. {\"items\": where the items are (a \
     list there is one item for each entry, anything else is one item, which is there while \
     its condition holds and gone when it does not), \"split\": for text that holds several \
     items, {\"by\":\"lines\"}, {\"by\":\"table\"} or {\"by\":\"pattern\",\"pattern\":\"a \
     regular expression matching one item, whose named groups become its parts\"}, \"when\": \
     [{\"path\":\"status\",\"is\":\"not_equal\",\"value\":\"ok\"}] with \"is\" one of equal, \
     not_equal, above, below, at_least, at_most, contains, lacks, matches, present, absent, \
     all of which an item must meet to count ($status as the path is how a web address \
     answered or what a command exited with), \"id\": [the parts that identify an item and \
     never change], \"ignore\": [parts whose changes do not matter], \"title\": the part to \
     call an item by, \"time\": the part that says when it is from, \"pages\": \
     {\"argument\":\"cursor\",\"cursor\":\"where in a result the next one is\"} or \
     {\"argument\":\"page\",\"first\":1} for a source that returns a page at a time}. With no \
     \"id\", items are told apart by their whole text and a change cannot be told from a new \
     item.";

pub(super) fn specs() -> Vec<ToolSpec> {
    let text = |description: &str| json!({ "type": "string", "description": description });
    let watch = text("The watch's id, from list_watches.");
    let one = json!({
        "type": "object",
        "properties": { "watch": watch },
        "required": ["watch"],
        "additionalProperties": false,
    });
    let parts = json!({
        "name": { "type": "string", "description": "A few words to call it by." },
        "source": {
            "type": "object",
            "description": "Where it reads, one of three. {\"kind\":\"tool\",\"server\":a tool server of the person's by name,\"tool\":one of its tools that the server marks read-only,\"arguments\":{…}}. Or {\"kind\":\"address\",\"url\":\"https://…\",\"headers\":{\"Name\":\"value\"}}, read with GET and nothing else. Or {\"kind\":\"command\",\"command\":\"program and its arguments\",\"env\":{\"NAME\":\"value\"}}, run on this computer with no shell, which prints what it finds. Header and variable values are kept as keys are and never shown again. A watch on an address or a command that you make or change is switched off until the person has looked at it and switches it on: tell them so.",
        },
        "reading": { "type": "object", "description": READING },
        "counts": { "type": "object", "description": "Which of these happening to an item counts: {\"appear\":true,\"change\":true,\"go\":true}. Left out, all three." },
        "every_secs": { "type": "integer", "minimum": LEAST_EVERY_SECS, "description": "How often it checks, in seconds. 60 unless given; 30 at the least. A check uses no model." },
        "brief": { "type": "string", "description": "What matters here, what does not, and what the started agent should do about it, for both the model that sorts what is found and the agent started. In the person's words where they gave them." },
        "triage": {
            "type": "object",
            "description": "The model that sorts what a check found, in one turn with no tools: {\"provider\":…,\"model\":…} from list_models. A local model is suggested, as {\"provider\":\"local\",\"model\":its name}: it costs none of the person's subscription.",
        },
        "workflow": text("What to start when something needs work: this workflow's whole team, by its name or id from list_workflows. Give one of workflow, agent and architect."),
        "agent": text("Or one agent from the library, alone, by its name or id from list_agents."),
        "architect": { "type": "object", "description": "Or an architect with no team, which may lay one out for itself: {\"provider\":…,\"model\":…} from list_models. {\"provider\":\"soonest\"} leaves it to be chosen each time a run starts: whichever subscription's usage limit starts over soonest, so that what is left of it is used first." },
        "folder": text("The folder what is started works in, as a full path. The project the work belongs to. Left out, your feature's project folder, if that is a git repository."),
        "other_folders": {
            "type": "array",
            "items": { "type": "object", "properties": { "folder": { "type": "string" }, "holds": { "type": "string" } }, "required": ["folder", "holds"] },
            "description": "For a source whose items belong to more than one project: the other folders work may be done in, each {\"folder\":a full path,\"holds\":what project or repository it is, in the words the items name it by}. The model that sorts an item says which folder its work is done in, and \"folder\" is the one for whatever belongs in none of these. Left out, everything is done in \"folder\".",
        },
        "permissions": { "type": "string", "enum": ["plan", "default", "accept_edits", "bypass"], "description": "What a run may do without asking; anything further is refused, since nobody is there to ask. Left out, what you may yourself. Asked for more than that, the watch is made switched off, for the person to switch on." },
    });
    let with = |more: Value, required: &[&str]| {
        let mut properties = parts.clone();
        if let (Some(properties), Some(more)) = (properties.as_object_mut(), more.as_object()) {
            properties.extend(more.clone());
        }
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        })
    };
    vec![
        ToolSpec {
            name: "list_watches",
            description: "List the person's watches: what each reads every so often with no \
                          model, whether it is switched on, how its last check went, how many \
                          items wait for triage, and its runs at work. A watch starts work \
                          when something appears, changes or goes away where it reads.",
            input: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        ToolSpec {
            name: "get_watch",
            description: "Read one watch in full: its source, how it reads it, its brief, what \
                          it found lately with each verdict and the reason, its runs with \
                          what each reported, and any trouble reading its source. A run's \
                          feature is its whole conversation, which get_feature reads.",
            input: one.clone(),
        },
        ToolSpec {
            name: "add_watch",
            description: "Have Arbor watch a source and start work when something appears, \
                          changes or goes away there. Arbor reads the source itself every \
                          so often, with no model, and remembers what it saw; only what is \
                          new goes to the triage model, in one turn, which says for each \
                          item whether to ignore it, note it, join it to a run already known \
                          or start work. Use it in place of a schedule that would wake a \
                          model just to look. What is there at its first check counts as \
                          seen. After adding one, read it with get_watch: it shows what the \
                          reading found, or why the source could not be read.",
            input: with(json!({}), &["source", "reading", "triage"]),
        },
        ToolSpec {
            name: "update_watch",
            description: "Change a watch, or switch it off. What is left out stays as it is. \
                          Changing where or how it reads makes it take what is there then as \
                          seen. Only the person switches on a watch that reads an address or \
                          a command, or one that was held for them to look at.",
            input: with(
                json!({
                    "watch": watch,
                    "enabled": { "type": "boolean", "description": "false switches it off: it stays, and does not check." },
                }),
                &["watch"],
            ),
        },
        ToolSpec {
            name: "remove_watch",
            description: "Delete a watch for good, with its log and what it remembered. Its \
                          runs at work are stopped. Only when the person asked for it; to \
                          pause one, switch it off with update_watch.",
            input: one,
        },
    ]
}

/// Names with their values, as a model gives the headers of an address or the variables of a
/// command: `{"Name": "value"}`. A name given no value keeps the one already kept.
fn secrets_in(given: &Value, what: &str) -> Result<Vec<Secret>, String> {
    match given {
        Value::Null => Ok(Vec::new()),
        Value::Object(named) => Ok(named
            .iter()
            .map(|(name, value)| Secret {
                name: name.clone(),
                value: value.as_str().map(str::to_owned),
            })
            .collect()),
        _ => Err(format!(
            "\"{what}\" is names with their values: {{\"Name\": \"value\"}}."
        )),
    }
}

impl State {
    fn watch_named(&self, arguments: &Value) -> Result<&Watch, String> {
        id_in(&arguments["watch"])
            .and_then(|id| self.board.watch(id))
            .ok_or_else(|| {
                "There is no watch with that id. Call list_watches for the ones there are."
                    .to_owned()
            })
    }

    /// A watch as a model reads it, with how it stands. `full` adds its log and its runs'
    /// reports.
    fn watch_read_view(&self, watch: &Watch, full: bool) -> Value {
        let view = self
            .watch_views()
            .into_iter()
            .find(|view| view.watch.id == watch.id);
        let Some(view) = view else {
            return Value::Null;
        };
        let runs_at_work = view
            .runs
            .iter()
            .filter(|run| run.state == RunState::AtWork)
            .count();
        let mut read = json!({
            "watch": watch.id.to_string(),
            "name": watch.name,
            "reads": view.from,
            "enabled": watch.enabled,
            "every_secs": watch.every_secs,
            "items_there_now": view.here,
            "items_waiting_for_triage": view.waiting,
            "runs_at_work": runs_at_work,
        });
        let mut put = |name: &str, value: Value| {
            if !value.is_null() {
                read[name] = value;
            }
        };
        put("switched_off_because", json!(watch.held));
        put("set_up_by", json!(watch.made_by));
        put("last_read", json!(view.last_ok_ms.map(at)));
        put("next_check", json!(view.next_check_ms.map(at)));
        if !view.settled && watch.enabled && view.trouble.is_none() {
            put(
                "note",
                json!("It has not made its first check yet. Read it again in a moment."),
            );
        }
        if let Some(trouble) = &view.trouble {
            put(
                "trouble_reading_its_source",
                json!({ "why": trouble.why, "since": at(trouble.since_ms) }),
            );
        }
        put("trouble_with_triage", json!(view.triage_trouble));
        if view.by_text {
            put(
                "note_on_identity",
                json!(
                    "Nothing identifies its items but their own text, so a change to one cannot be told from a new item."
                ),
            );
        }
        if !full {
            return read;
        }
        put("source", json!(watch.source));
        put("reading", json!(watch.reading));
        put("counts", json!(watch.counts));
        put("brief", json!(watch.brief));
        put("triage", json!(watch.triage));
        put("starts", json!(watch.start));
        put("verdicts_marked_wrong", json!(watch.examples));
        put("triage_used", json!(view.spent));
        let runs: Vec<Value> = view
            .runs
            .iter()
            .rev()
            .take(RUNS_READ)
            .map(|run| {
                json!({
                    "run": run.n,
                    "about": run.title,
                    "items": run.items,
                    "state": run.state,
                    "began": at(run.began_ms),
                    "ended": run.ended_ms.map(at),
                    "how_it_went": run.note,
                    "reported": run.report,
                    "feature": run.card.map(|card| card.to_string()),
                    "folder": run.cwd.as_deref().unwrap_or(&watch.start.cwd),
                })
            })
            .collect();
        put("runs", json!(runs));
        let log: Vec<Value> = view
            .log
            .iter()
            .rev()
            .take(LOG_READ)
            .map(|line| {
                json!({
                    "at": at(line.at_ms),
                    "item": line.title,
                    "identity": line.id,
                    "happened": line.what,
                    "verdict": line.verdict,
                    "why": line.why,
                    "run": line.run,
                    "marked_wrong_should_be": line.should,
                })
            })
            .collect();
        put("log", json!(log));
        read
    }

    pub(super) fn list_watches(&self) -> String {
        let watches: Vec<Value> = self
            .board
            .watches
            .iter()
            .map(|watch| self.watch_read_view(watch, false))
            .collect();
        if watches.is_empty() {
            return "There are no watches yet. add_watch makes one.".to_owned();
        }
        pretty(&json!(watches))
    }

    pub(super) fn get_watch(&self, arguments: &Value) -> Result<String, String> {
        let watch = self.watch_named(arguments)?;
        Ok(pretty(&self.watch_read_view(watch, true)))
    }

    /// The source a model gave, with the values it gave for what is sent along.
    fn source_in(&self, given: &Value) -> Result<SourceDraft, String> {
        let said = |name: &str| given[name].as_str().map(str::trim).unwrap_or_default();
        match said("kind") {
            "tool" => {
                let named = &given["server"];
                let servers = &self.board.servers;
                let by_name = named.as_str().map(str::trim).and_then(|name| {
                    servers
                        .iter()
                        .find(|server| server.name.eq_ignore_ascii_case(name))
                });
                let found = by_name.or_else(|| id_in(named).and_then(|id| self.board.server(id)));
                let Some(server) = found else {
                    let names: Vec<String> = servers
                        .iter()
                        .map(|server| format!("`{}`", server.name))
                        .collect();
                    return Err(match names.is_empty() {
                        true => "The person has set up no tool servers, so there is no tool \
                                 to read with. They add one under MCP servers; or read an \
                                 address or a command."
                            .to_owned(),
                        false => format!(
                            "There is no tool server of that name. The person has: {}.",
                            names.join(", ")
                        ),
                    });
                };
                Ok(SourceDraft::Tool {
                    server: server.id,
                    tool: said("tool").to_owned(),
                    arguments: given["arguments"].clone(),
                })
            }
            "address" => Ok(SourceDraft::Address {
                url: said("url").to_owned(),
                headers: secrets_in(&given["headers"], "headers")?,
            }),
            "command" => Ok(SourceDraft::Command {
                command: said("command").to_owned(),
                env: secrets_in(&given["env"], "env")?,
            }),
            _ => {
                Err("\"source\" needs a \"kind\": \"tool\", \"address\" or \"command\".".to_owned())
            }
        }
    }

    /// A source as it stands, as a draft that keeps every value it has.
    fn source_kept(source: &Source) -> SourceDraft {
        let kept = |names: &[String]| {
            names
                .iter()
                .map(|name| Secret {
                    name: name.clone(),
                    value: None,
                })
                .collect()
        };
        match source {
            Source::Tool {
                server,
                tool,
                arguments,
            } => SourceDraft::Tool {
                server: *server,
                tool: tool.clone(),
                arguments: arguments.clone(),
            },
            Source::Address { url, headers } => SourceDraft::Address {
                url: url.clone(),
                headers: kept(headers),
            },
            Source::Command { command, env } => SourceDraft::Command {
                command: command.clone(),
                env: kept(env),
            },
        }
    }

    /// The model a caller named, as `{"provider": …, "model": …}`.
    fn model_in(&self, given: &Value, what: &str) -> Result<(String, Option<String>), String> {
        let Some(provider) = given["provider"]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        else {
            return Err(format!(
                "\"{what}\" is {{\"provider\": …, \"model\": …}}, from list_models."
            ));
        };
        let model = given["model"].as_str().map(|model| model.trim().to_owned());
        self.leads(provider, model.filter(|model| !model.is_empty()))
    }

    /// What a watch starts, as a caller gave it: one of a workflow, an agent and an
    /// architect. `None` when none was given.
    fn runs_in(&self, arguments: &Value) -> Result<Option<Runs>, String> {
        let given = ["workflow", "agent", "architect"]
            .iter()
            .filter(|name| !arguments[**name].is_null())
            .count();
        if given > 1 {
            return Err(
                "Give one of \"workflow\", \"agent\" and \"architect\" as what to start, not \
                 several."
                    .to_owned(),
            );
        }
        if !arguments["workflow"].is_null() {
            let workflow = self.workflow_named(&arguments["workflow"])?.id;
            return Ok(Some(Runs::Workflow { workflow }));
        }
        if !arguments["agent"].is_null() {
            let agent = self.agent_named(&arguments["agent"])?.id;
            return Ok(Some(Runs::Agent { agent }));
        }
        if arguments["architect"]["provider"].as_str().map(str::trim) == Some(SOONEST) {
            return Ok(Some(Runs::Architect {
                provider: SOONEST.to_owned(),
                model: None,
                effort: None,
            }));
        }
        if !arguments["architect"].is_null() {
            let (provider, model) = self.model_in(&arguments["architect"], "architect")?;
            let effort = arguments["architect"]["effort"].as_str().map(str::to_owned);
            return Ok(Some(Runs::Architect {
                provider,
                model,
                effort,
            }));
        }
        Ok(None)
    }

    /// The folder a caller's watch works in: the one it named, or its feature's project.
    fn watch_folder(&self, caller: Caller, arguments: &Value) -> Result<Option<String>, String> {
        let from = self.board.card(caller.card);
        let Some(folder) = filled(arguments, "folder") else {
            // With none named it is the caller's project, and never a folder that is no
            // project at all: work started there has nowhere to be put.
            let usual = from.map_or(self.config.default_cwd.as_str(), |from| from.cwd.as_str());
            if !std::path::Path::new(usual)
                .ancestors()
                .any(|above| above.join(".git").exists())
            {
                return Err(format!(
                    "Say the folder what it starts works in, with \"folder\": the full path of \
                     the project the work belongs to. You are working in {usual}, which is not a \
                     git repository, so it is not taken as that folder."
                ));
            }
            return Ok(Some(usual.to_owned()));
        };
        // A feature's agents work in a copy of the project that does not outlast the feature.
        let copy = from.and_then(|from| Some((from, from.copy.as_ref()?)));
        if let Some((from, copy)) = copy
            && std::path::Path::new(folder).starts_with(&copy.root)
        {
            return Err(format!(
                "{folder} is in the copy of the project made for your feature, which is taken \
                 away when the feature is done. Give the project's own folder: {}.",
                from.cwd
            ));
        }
        Ok(Some(folder.to_owned()))
    }

    /// The other folders a caller's watch may work in, when it gave any.
    fn other_folders_in(
        &self,
        caller: Caller,
        arguments: &Value,
    ) -> Result<Option<Vec<Folder>>, String> {
        let given = match &arguments["other_folders"] {
            Value::Null => return Ok(None),
            Value::Array(given) => given,
            _ => {
                return Err("\"other_folders\" is a list of {\"folder\":…,\"holds\":…}.".to_owned());
            }
        };
        let copy = self
            .board
            .card(caller.card)
            .and_then(|from| from.copy.as_ref());
        let mut folders = Vec::new();
        for one in given {
            let Some(cwd) = filled(one, "folder") else {
                return Err(
                    "Each of \"other_folders\" needs its \"folder\", a full path.".to_owned(),
                );
            };
            if copy.is_some_and(|copy| std::path::Path::new(cwd).starts_with(&copy.root)) {
                return Err(format!(
                    "{cwd} is in the copy of the project made for your feature, which is taken \
                     away when the feature is done. Give the project's own folder."
                ));
            }
            folders.push(Folder {
                cwd: cwd.to_owned(),
                about: filled(one, "holds").unwrap_or_default().to_owned(),
            });
        }
        Ok(Some(folders))
    }

    fn permissions_in(arguments: &Value) -> Result<Option<PermissionMode>, String> {
        match &arguments["permissions"] {
            Value::Null => Ok(None),
            given => serde_json::from_value(given.clone())
                .map(Some)
                .map_err(|_| PERMISSIONS.to_owned()),
        }
    }

    fn reading_in(given: &Value) -> Result<Reading, String> {
        serde_json::from_value(given.clone())
            .map_err(|error| format!("\"reading\" could not be read: {error}. {READING}"))
    }

    fn counts_in(given: &Value) -> Result<Counts, String> {
        serde_json::from_value(given.clone()).map_err(|_| {
            "\"counts\" is {\"appear\": true, \"change\": true, \"go\": true}.".to_owned()
        })
    }

    pub(super) fn add_watch(
        &mut self,
        caller: Caller,
        arguments: &Value,
    ) -> Result<String, String> {
        let maker = self.watch_maker(caller);
        let source = self.source_in(&arguments["source"])?;
        let reading = Self::reading_in(&arguments["reading"])?;
        let counts = match &arguments["counts"] {
            Value::Null => Counts::default(),
            given => Self::counts_in(given)?,
        };
        let (provider, model) = self.model_in(&arguments["triage"], "triage")?;
        let Some(runs) = self.runs_in(arguments)? else {
            return Err(
                "Say what to start when something needs work: \"workflow\" for a workflow's \
                 whole team, \"agent\" for one agent from the library, or \"architect\" for \
                 an architect with no team."
                    .to_owned(),
            );
        };
        let cwd = self
            .watch_folder(caller, arguments)?
            .unwrap_or_else(|| self.config.default_cwd.clone());
        let draft = WatchDraft {
            name: filled(arguments, "name").unwrap_or_default().to_owned(),
            source,
            words: String::new(),
            reading,
            counts,
            every_secs: arguments["every_secs"].as_u64(),
            brief: filled(arguments, "brief").unwrap_or_default().to_owned(),
            triage: Model { provider, model },
            start: Start {
                runs,
                cwd,
                other_folders: self
                    .other_folders_in(caller, arguments)?
                    .unwrap_or_default(),
                permission_mode: Self::permissions_in(arguments)?.unwrap_or(maker.1),
            },
        };
        let who = maker.0.clone();
        let id = self.create_watch(draft, Some(maker))?;
        let by = self.maker_of(caller);
        if let Some(made) = self.board.watch_mut(id) {
            made.maker = by;
        }
        self.said_of_watch(id, &who, "Made as")
    }

    /// What a caller is told of the watch it just made or changed, and the person with it
    /// when it is held for them.
    fn said_of_watch(&mut self, id: u64, who: &str, did: &str) -> Result<String, String> {
        let Some(watch) = self.board.watch(id).cloned() else {
            return Err("It could not be kept.".to_owned());
        };
        if let Some(why) = &watch.held {
            let text = format!(
                "The watch \"{}\" was set up or changed by {who}, and is switched off until \
                 you have looked at it and switch it on, under Watches. It reads {}.",
                watch.name,
                self.source_in_words(&watch.source)
            );
            self.notify(crate::event::NoticeLevel::Info, &text);
            return Ok(format!(
                "{did} watch {id}, switched off. {why} Tell the person so: they switch it on \
                 under Watches."
            ));
        }
        Ok(format!(
            "{did} watch {id}{}. It checks every {} seconds with no model, and what is there \
             at its first check counts as seen. Read it with get_watch in a moment to see \
             what its reading found, or why its source could not be read.",
            match watch.enabled {
                true => "",
                false => ", which is switched off",
            },
            watch.every_secs
        ))
    }

    pub(super) fn update_watch(
        &mut self,
        caller: Caller,
        arguments: &Value,
    ) -> Result<String, String> {
        let was = self.watch_named(arguments)?.clone();
        let what = format!("The watch \"{}\"", was.name);
        self.may_change(caller, &what, was.maker, was.made_by.as_deref())?;
        let maker = self.watch_maker(caller);
        let parts = [
            "name",
            "source",
            "reading",
            "counts",
            "every_secs",
            "brief",
            "triage",
            "workflow",
            "agent",
            "architect",
            "folder",
            "other_folders",
            "permissions",
        ];
        let changes = parts.iter().any(|name| !arguments[*name].is_null());
        let enabled = arguments["enabled"].as_bool();
        if !changes && enabled.is_none() {
            return Err("Say what to change.".to_owned());
        }
        if changes {
            let triage = match &arguments["triage"] {
                Value::Null => was.triage.clone(),
                given => {
                    let (provider, model) = self.model_in(given, "triage")?;
                    Model { provider, model }
                }
            };
            let draft = WatchDraft {
                name: filled(arguments, "name").unwrap_or(&was.name).to_owned(),
                source: match &arguments["source"] {
                    Value::Null => Self::source_kept(&was.source),
                    given => self.source_in(given)?,
                },
                words: was.words.clone(),
                reading: match &arguments["reading"] {
                    Value::Null => was.reading.clone(),
                    given => Self::reading_in(given)?,
                },
                counts: match &arguments["counts"] {
                    Value::Null => was.counts,
                    given => Self::counts_in(given)?,
                },
                every_secs: arguments["every_secs"].as_u64().or(Some(was.every_secs)),
                brief: match arguments["brief"].as_str() {
                    Some(brief) => brief.trim().to_owned(),
                    None => was.brief.clone(),
                },
                triage,
                start: Start {
                    runs: self.runs_in(arguments)?.unwrap_or(was.start.runs.clone()),
                    cwd: match filled(arguments, "folder") {
                        Some(_) => self.watch_folder(caller, arguments)?,
                        None => None,
                    }
                    .unwrap_or(was.start.cwd.clone()),
                    other_folders: self
                        .other_folders_in(caller, arguments)?
                        .unwrap_or(was.start.other_folders.clone()),
                    permission_mode: Self::permissions_in(arguments)?
                        .unwrap_or(was.start.permission_mode),
                },
            };
            self.change_watch(was.id, draft, Some(maker.clone()))?;
        }
        match enabled {
            Some(false) => {
                if let Some(watch) = self.board.watch_mut(was.id) {
                    watch.enabled = false;
                }
                self.board_dirty = true;
                self.watch_switched(was.id);
            }
            Some(true) => {
                let Some(now) = self.board.watch(was.id).cloned() else {
                    return Err("That watch no longer exists.".to_owned());
                };
                // Only the person switches on what was held for them to look at, or what
                // reads where Arbor cannot tell what is read, or what reaches further than
                // the caller.
                let beyond = now.start.permission_mode.reach() > maker.1.reach();
                if now.held.is_some() || now.source.unchecked() || beyond {
                    return Err(
                        "Only the person switches this watch on, under Watches: it reads a \
                         command or an address, or lets what it starts do more without asking \
                         than you may, or was held for them to look at. Tell them so."
                            .to_owned(),
                    );
                }
                if let Some(watch) = self.board.watch_mut(was.id) {
                    watch.enabled = true;
                }
                self.board_dirty = true;
                self.watch_switched(was.id);
            }
            None => {}
        }
        self.said_of_watch(was.id, &maker.0, "Changed")
    }

    pub(super) fn remove_watch(
        &mut self,
        caller: Caller,
        arguments: &Value,
    ) -> Result<String, String> {
        let watch = self.watch_named(arguments)?;
        let id = watch.id;
        let what = format!("The watch \"{}\"", watch.name);
        self.may_change(caller, &what, watch.maker, watch.made_by.as_deref())?;
        self.delete_watch(id);
        Ok("Removed, with its log and what it remembered.".to_owned())
    }
}
