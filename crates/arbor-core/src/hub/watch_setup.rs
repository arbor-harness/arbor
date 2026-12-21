//! Setting a watch up from one sentence, as the application does it: see
//! [`crate::watch::sentence`].
//!
//! The strongest model that is ready is asked, a turn at a time, and Arbor makes for it the
//! calls it asks for, of read-only tools alone. Nothing is kept here between one request and
//! the next: the interface holds the draft, and sends it back with what the person says
//! should change. A command or a web address the model proposes is handed back unread, and
//! is read only when the interface sends the draft again saying the person agreed.

use std::path::PathBuf;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::WeakUnboundedSender;

use super::watches::{Asker, SETUP_DEADLINE, WatchTry, resolved_plain, tried};
use super::{Change, Message, State};
use crate::agent::{PermissionMode, ProviderStatus, ToolServer};
use crate::local::{PROVIDER as LOCAL, Strength};
use crate::servers::{Secret, Values};
use crate::watch::read::{self, Resolved};
use crate::watch::reading::{Reading, shortened};
use crate::watch::sentence::{
    self, Known, MOST_LOOKUPS, MOST_OF_A_RESULT, MOST_TURNS, Step, Written, WrittenSource,
    WrittenStart, named,
};
use crate::watch::{
    Counts, LEAST_EVERY_SECS, MOST_EVERY_SECS, Model, Runs, SOONEST, Source, SourceDraft, Start,
    USUAL_EVERY_SECS, Watch, WatchDraft,
};

/// How many answers of the model that cannot be read are put up with.
const MOST_UNREAD: usize = 2;

/// What setting a watch up came to, for the person to look at: a draft, and never a saved
/// watch.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WatchSetUp {
    /// The draft. Its id is that of the watch being changed, and 0 for a new one.
    pub watch: Option<Watch>,
    /// The draft in plain words: what is read and how often, what is there now, and what is
    /// started.
    pub reads: String,
    pub found: String,
    pub starts: String,
    /// What reading the source once found. `None` while `confirm` waits.
    pub tried: Option<WatchTry>,
    /// The command or the web address the model proposed, in full. It has not been run or
    /// read, and is not until the person agrees.
    pub confirm: Option<String>,
    /// What the person named that cannot be found, and the nearest things there are.
    pub missing: Option<String>,
    pub nearest: Vec<String>,
    /// Something the person should know, in a line.
    pub note: String,
    /// What was looked up on the way, in words.
    pub looked_up: Vec<String>,
    /// The model that set it up.
    pub by: String,
    pub problem: Option<String>,
}

/// A model that can be asked to set a watch up.
struct Candidate {
    label: String,
    model: Model,
    asker: Asker,
}

/// Everything one setting up needs, taken when it was asked for.
struct SetUp {
    request: u64,
    http: reqwest::Client,
    /// The models to ask, in order. One that fails is not asked again.
    candidates: Vec<Candidate>,
    /// Why the model the person chose is not among them, if it is not.
    skipped: Option<String>,
    /// The tool servers that are switched on, each with how it is reached or why it cannot be.
    servers: Vec<(u64, String, Result<ToolServer, String>)>,
    agents: Vec<(u64, String, String)>,
    workflows: Vec<(u64, String, String)>,
    models: String,
    /// The local models that are ready, and the providers that are, each with its label.
    locals: Vec<String>,
    clis: Vec<(String, String)>,
    said: Vec<String>,
    /// The draft as it stands, and what its source is sent along.
    base: Option<Watch>,
    values: Values,
    id: u64,
    confirmed: bool,
    default_cwd: String,
    messages: WeakUnboundedSender<Message>,
}

impl State {
    /// The models that can be asked to set a watch up, in the order they are asked: the one
    /// the person chose, if they chose one, and then the strongest first, which is each
    /// provider that is ready, on the model its CLI uses when none is named, and then the
    /// local models that are ready. With them, why the one chosen cannot be asked, if it
    /// cannot.
    fn setup_models(&self, chosen: Option<Model>) -> (Vec<Candidate>, Option<String>) {
        let mut found = Vec::new();
        let mut skipped = None;
        let chosen = chosen.map(|chosen| Model {
            provider: chosen.provider.trim().to_owned(),
            model: (chosen.model.as_deref().map(str::trim))
                .filter(|model| !model.is_empty())
                .map(str::to_owned),
        });
        if let Some(model) = &chosen {
            let provider = self.providers.iter().find(|one| one.id == model.provider);
            let label = match (provider, &model.model) {
                (Some(provider), Some(named)) => format!("{} ({named})", provider.label),
                (Some(provider), None) => provider.label.clone(),
                (None, Some(named)) => named.clone(),
                (None, None) => model.provider.clone(),
            };
            let ready = provider.is_none_or(|one| one.status == ProviderStatus::Ready);
            match self.asker(model) {
                Ok(asker) if ready => found.push(Candidate {
                    label,
                    model: model.clone(),
                    asker,
                }),
                Ok(_) => skipped = Some(format!("{label} is not ready")),
                Err(why) => skipped = Some(format!("{label} cannot be asked ({why})")),
            }
        }
        let ready =
            |provider: &&crate::agent::ProviderInfo| provider.status == ProviderStatus::Ready;
        for provider in self.providers.iter().filter(ready) {
            let model = Model {
                provider: provider.id.clone(),
                model: None,
            };
            if chosen.as_ref() == Some(&model) {
                continue;
            }
            if let Ok(asker) = self.asker(&model) {
                found.push(Candidate {
                    label: provider.label.clone(),
                    model,
                    asker,
                });
            }
        }
        let mut local = self.local_view().models;
        local.retain(|view| view.model.enabled && view.problem.is_none());
        local.sort_by_key(|view| view.model.strength != Strength::Capable);
        for view in local {
            let model = Model {
                provider: LOCAL.to_owned(),
                model: Some(view.model.name.clone()),
            };
            if chosen.as_ref() == Some(&model) {
                continue;
            }
            if let Ok(asker) = self.asker(&model) {
                found.push(Candidate {
                    label: view.model.name,
                    model,
                    asker,
                });
            }
        }
        (found, skipped)
    }

    /// Set a watch up from what the person said, or change `draft` as they said, and answer
    /// with [`Change::WatchSetUp`] under `request`. `said` is what they said since the draft
    /// was made, oldest first. `watch` is the saved watch being changed, if one is. With
    /// `confirmed` and nothing said, the person agreed to the draft's command being run or
    /// its address being read, and only that is done. `model` is the model the person chose
    /// to have set it up: it is asked first, and the others only if it cannot be.
    pub(super) fn set_up_watch(
        &mut self,
        request: u64,
        model: Option<Model>,
        said: Vec<String>,
        draft: Option<WatchDraft>,
        watch: Option<u64>,
        confirmed: bool,
    ) {
        let failed = |problem: &str| Change::WatchSetUp {
            request,
            set_up: Box::new(WatchSetUp {
                problem: Some(problem.to_owned()),
                ..WatchSetUp::default()
            }),
        };
        let said: Vec<String> = said
            .iter()
            .map(|line| line.trim().to_owned())
            .filter(|line| !line.is_empty())
            .collect();
        // Agreeing covers the draft as the person saw it, and nothing a model writes after.
        let confirmed = confirmed && said.is_empty() && draft.is_some();
        if said.is_empty() && !confirmed {
            let why = "Say what to watch, and what to do about it.";
            return self.outbox.push(failed(why));
        }
        let Some(http) = self.http.clone() else {
            let why = "This copy of Arbor cannot reach anything over the network.";
            return self.outbox.push(failed(why));
        };
        let (candidates, skipped) = self.setup_models(model);
        if candidates.is_empty() {
            let why = "No model is ready to set it up. Sign in to a provider, or switch a \
                       local model on, and try again.";
            return self.outbox.push(failed(why));
        }
        let saved = watch.and_then(|id| self.board.watch(id));
        let kept = saved.and_then(|saved| self.secrets.of(saved.id));
        let (base, values) = match draft {
            Some(draft) => {
                let (source, values) = draft.source.settle(kept);
                let base = Watch {
                    id: saved.map_or(0, |saved| saved.id),
                    name: draft.name.trim().to_owned(),
                    source,
                    words: draft.words.trim().to_owned(),
                    reading: draft.reading,
                    counts: draft.counts,
                    every_secs: draft.every_secs.unwrap_or(USUAL_EVERY_SECS),
                    brief: draft.brief.trim().to_owned(),
                    triage: draft.triage,
                    start: draft.start,
                    enabled: true,
                    made_by: None,
                    maker: None,
                    held: None,
                    examples: saved
                        .map(|saved| saved.examples.clone())
                        .unwrap_or_default(),
                };
                (Some(base), values)
            }
            None => (None, Values::new()),
        };
        let servers = self.board.servers.iter().filter(|server| server.enabled);
        let ready =
            |provider: &&crate::agent::ProviderInfo| provider.status == ProviderStatus::Ready;
        let job = SetUp {
            request,
            http,
            candidates,
            skipped,
            servers: servers
                .map(|server| (server.id, server.name.clone(), self.tool_of(server)))
                .collect(),
            agents: (self.board.agents.iter())
                .map(|agent| (agent.id, agent.name.clone(), agent.description.clone()))
                .collect(),
            workflows: (self.board.workflows.iter())
                .map(|flow| (flow.id, flow.name.clone(), flow.description.clone()))
                .collect(),
            models: self.list_models(),
            locals: (self.local_view().models.iter())
                .filter(|view| view.model.enabled && view.problem.is_none())
                .filter(|_| !self.board.local_off)
                .map(|view| view.model.name.clone())
                .collect(),
            clis: (self.providers.iter().filter(ready))
                .map(|provider| (provider.id.clone(), provider.label.clone()))
                .collect(),
            said,
            id: saved.map_or(0, |saved| saved.id),
            base,
            values,
            confirmed,
            default_cwd: self.config.default_cwd.clone(),
            messages: self.messages.clone(),
        };
        tokio::spawn(async move {
            let (request, messages) = (job.request, job.messages.clone());
            let set_up = Box::new(job.set_up().await);
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::WatchSetUp { request, set_up });
            }
        });
    }
}

impl SetUp {
    /// Tell the interface what is being done now.
    fn doing(&self, doing: String) {
        if let Some(messages) = self.messages.upgrade() {
            let _ = messages.send(Message::WatchSettingUp {
                request: self.request,
                doing,
            });
        }
    }

    /// Ask the strongest model left. One that cannot be asked is dropped for the next.
    async fn ask(&mut self, prompt: String) -> Result<String, String> {
        loop {
            let Some(candidate) = self.candidates.first() else {
                return Err("No model is ready to set it up.".to_owned());
            };
            let asker = candidate.asker.clone();
            match asker.ask(prompt.clone(), SETUP_DEADLINE).await {
                Ok(said) => return Ok(said.text),
                Err(why) => {
                    let gone = self.candidates.remove(0);
                    let Some(next) = self.candidates.first() else {
                        let label = gone.label;
                        return Err(format!("{label} could not be asked to set it up: {why}."));
                    };
                    let (gone, next) = (gone.label, &next.label);
                    self.doing(format!(
                        "{gone} could not be asked ({why}), so asking {next}…"
                    ));
                }
            }
        }
    }

    /// Where a command is run, and a tool server that is a program is started.
    fn folder(&self, cwd: &str) -> PathBuf {
        let cwd = match cwd.trim() {
            "" => self.default_cwd.as_str(),
            cwd => cwd,
        };
        Some(PathBuf::from(cwd))
            .filter(|folder| folder.is_dir())
            .unwrap_or_else(std::env::temp_dir)
    }

    fn server_name(&self, id: u64) -> Option<&str> {
        let found = self.servers.iter().find(|server| server.0 == id);
        found.map(|server| server.1.as_str())
    }

    fn source_in_words(&self, source: &Source) -> String {
        match source {
            Source::Tool { server, tool, .. } => match self.server_name(*server) {
                Some(name) => format!("the tool `{tool}` of the tool server \"{name}\""),
                None => format!("the tool `{tool}` of a tool server that is not there"),
            },
            Source::Address { url, .. } => format!("the web address {url}"),
            Source::Command { command, .. } => format!("the command `{command}`"),
        }
    }

    /// What a watch starts, in words.
    fn start_in_words(&self, runs: &Runs) -> String {
        let named = |all: &[(u64, String, String)], id: &u64| -> Option<String> {
            let found = all.iter().find(|one| one.0 == *id);
            found.map(|one| one.1.clone())
        };
        match runs {
            Runs::Agent { agent } => {
                named(&self.agents, agent).unwrap_or_else(|| "an agent".to_owned())
            }
            Runs::Workflow { workflow } => match named(&self.workflows, workflow) {
                Some(name) => format!("the workflow {name}"),
                None => "a workflow".to_owned(),
            },
            Runs::Architect { .. } if runs.soonest() => {
                "an architect, on whichever subscription's usage limit starts over soonest,"
                    .to_owned()
            }
            Runs::Architect { provider, .. } => {
                format!("an architect on {}", self.model_in_words(provider, None))
            }
        }
    }

    fn model_in_words(&self, provider: &str, model: Option<&str>) -> String {
        let label = self.clis.iter().find(|cli| cli.0 == provider);
        match (model, label) {
            (Some(model), _) if !model.trim().is_empty() => model.trim().to_owned(),
            (_, Some((_, label))) => label.clone(),
            _ => provider.to_owned(),
        }
    }

    /// The draft as the model is shown it, with everything by name.
    fn in_names(&self, watch: &Watch) -> Value {
        let source = match &watch.source {
            Source::Tool {
                server,
                tool,
                arguments,
            } => json!({
                "kind": "tool", "server": self.server_name(*server),
                "tool": tool, "arguments": arguments,
            }),
            Source::Address { url, .. } => json!({ "kind": "address", "url": url }),
            Source::Command { command, .. } => json!({ "kind": "command", "command": command }),
        };
        let name_of = |all: &[(u64, String, String)], id: &u64| -> Option<String> {
            let found = all.iter().find(|one| one.0 == *id);
            found.map(|one| one.1.clone())
        };
        let start = match &watch.start.runs {
            Runs::Agent { agent } => {
                json!({ "runs": "agent", "agent": name_of(&self.agents, agent) })
            }
            Runs::Workflow { workflow } => {
                json!({ "runs": "workflow", "workflow": name_of(&self.workflows, workflow) })
            }
            Runs::Architect { .. } if watch.start.runs.soonest() => {
                json!({ "runs": "architect", "soonest": true })
            }
            Runs::Architect { .. } => json!({ "runs": "architect" }),
        };
        let written = json!({
            "name": watch.name, "source": source, "every_secs": watch.every_secs,
            "brief": watch.brief, "triage": watch.triage, "start": start,
            "what_was_said_before": watch.words,
            "how_it_is_read": watch.reading, "counts": watch.counts,
        });
        serde_json::to_string_pretty(&written)
            .map(Value::String)
            .unwrap_or(written)
    }

    /// Make the call the model asked for, if it is of a tool that only reads, and say what
    /// came back, or why nothing was called.
    async fn look_up(
        &self,
        known: &Known,
        (server, tool, arguments): (&str, &str, Value),
        lookups: &mut usize,
        looked_up: &mut Vec<String>,
    ) -> String {
        if *lookups >= MOST_LOOKUPS {
            return "No more can be looked up. Write the watch with what you know, or say what \
                    is missing."
                .to_owned();
        }
        let found = match server_named(known, server) {
            Ok(found) => found,
            Err(why) => return why,
        };
        let reached = self.servers.iter().find(|one| one.0 == found.id);
        let reached = match reached.map(|one| &one.2) {
            // The gate: nothing is called that its server does not list as only reading.
            Some(Ok(reached)) if found.reads_with(tool) => reached.clone(),
            Some(Err(why)) => {
                return format!("The tool server \"{}\" cannot be used. {why}", found.name);
            }
            _ => return not_read_only(found, tool),
        };
        *lookups += 1;
        self.doing(format!("Looking up with {tool} of {}…", found.name));
        let with = match arguments.as_object().is_some_and(|given| !given.is_empty()) {
            true => format!(" with {}", shortened(&arguments.to_string(), 120)),
            false => String::new(),
        };
        looked_up.push(format!("{tool} of {}{with}", found.name));
        let source = Resolved::Tool {
            server: reached,
            tool: tool.to_owned(),
            arguments,
        };
        let cwd = self.folder("");
        match read::read(&self.http, &source, &Reading::default(), &cwd).await {
            Ok(read) if read.sample.trim().is_empty() => "(It returned nothing.)".to_owned(),
            Ok(read) => shortened(read.sample.trim(), MOST_OF_A_RESULT),
            Err(failure) => format!("It failed. {}", failure.why),
        }
    }

    /// The watch the model wrote, with what its source is sent along, or why it cannot be
    /// one, in words the model can be told. What its runs may do without asking is never the
    /// model's to say: it stays what the person had, and is the least for a new watch.
    fn watch_of(&self, known: &Known, written: &Written) -> Result<(Watch, Values), String> {
        let secrets = |names: &[String]| -> Vec<Secret> {
            let secret = |name: &String| Secret {
                name: name.clone(),
                value: None,
            };
            names.iter().map(secret).collect()
        };
        let source = match &written.source {
            WrittenSource::Tool {
                server,
                tool,
                arguments,
            } => {
                let found = server_named(known, &named(server))?;
                if !found.reads_with(tool.trim()) {
                    return Err(not_read_only(found, tool));
                }
                SourceDraft::Tool {
                    server: found.id,
                    tool: tool.clone(),
                    arguments: arguments.clone(),
                }
            }
            WrittenSource::Address { url, headers } => SourceDraft::Address {
                url: url.clone(),
                headers: secrets(headers),
            },
            WrittenSource::Command { command, env } => SourceDraft::Command {
                command: command.clone(),
                env: secrets(env),
            },
        };
        if let Some(problem) = source.problem() {
            return Err(problem);
        }
        let (source, values) = source.settle(Some(&self.values));
        let base = self.base.as_ref();
        let by_name = |all: &[(u64, String, String)], name: &str, what: &str| {
            let found = all
                .iter()
                .find(|one| one.1.eq_ignore_ascii_case(name.trim()));
            found.map(|one| one.0).ok_or_else(|| {
                let names: Vec<String> = all.iter().map(|one| format!("\"{}\"", one.1)).collect();
                match names.is_empty() {
                    true => format!("There is no {what} \"{name}\": there is none at all."),
                    false => format!(
                        "There is no {what} \"{name}\". There are: {}.",
                        names.join(", ")
                    ),
                }
            })
        };
        let runs = match (&written.start, base.map(|base| &base.start.runs)) {
            (WrittenStart::Agent { agent }, _) => Runs::Agent {
                agent: by_name(&self.agents, agent, "agent")?,
            },
            (WrittenStart::Workflow { workflow }, _) => Runs::Workflow {
                workflow: by_name(&self.workflows, workflow, "workflow")?,
            },
            (WrittenStart::Architect { soonest: true }, _) => Runs::Architect {
                provider: SOONEST.to_owned(),
                model: None,
                effort: None,
            },
            (WrittenStart::Architect { .. }, Some(kept @ Runs::Architect { .. }))
                if !kept.soonest() =>
            {
                kept.clone()
            }
            (WrittenStart::Architect { .. }, _) => {
                // On what set the watch up, but on its usual model: the one chosen to set
                // it up was chosen for that alone.
                let on = self.candidates.first().map(|candidate| &candidate.model);
                Runs::Architect {
                    provider: on.map(|on| on.provider.clone()).unwrap_or_default(),
                    model: (on.filter(|on| on.provider == LOCAL)).and_then(|on| on.model.clone()),
                    effort: None,
                }
            }
        };
        let ready = |model: &Model| match model.provider == LOCAL {
            true => (model.model.as_deref()).is_some_and(|name| {
                self.locals
                    .iter()
                    .any(|local| local.eq_ignore_ascii_case(name))
            }),
            false => self.clis.iter().any(|cli| cli.0 == model.provider),
        };
        let triage = (written.triage.clone().filter(ready))
            .or_else(|| base.map(|base| base.triage.clone()))
            .or_else(|| {
                // A local model if one is ready, since triage is asked for ever.
                self.locals.first().map(|local| Model {
                    provider: LOCAL.to_owned(),
                    model: Some(local.clone()),
                })
            })
            .or_else(|| self.candidates.first().map(|one| one.model.clone()))
            .unwrap_or_default();
        let or_kept = |new: &str, kept: Option<&String>| match new.trim() {
            "" => kept.cloned().unwrap_or_default(),
            new => new.to_owned(),
        };
        let mut words: Vec<&str> = base.map(|base| base.words.as_str()).into_iter().collect();
        words.extend(self.said.iter().map(String::as_str));
        words.retain(|line| !line.trim().is_empty());
        let every = (written.every_secs)
            .or(base.map(|base| base.every_secs))
            .unwrap_or(USUAL_EVERY_SECS);
        let watch = Watch {
            id: self.id,
            name: match or_kept(&written.name, base.map(|base| &base.name)) {
                name if name.is_empty() => "Watch".to_owned(),
                name => name,
            },
            source,
            words: words.join("\n"),
            reading: base.map(|base| base.reading.clone()).unwrap_or_default(),
            counts: base.map(|base| base.counts).unwrap_or_default(),
            every_secs: every.clamp(LEAST_EVERY_SECS, MOST_EVERY_SECS),
            brief: or_kept(&written.brief, base.map(|base| &base.brief)),
            triage,
            start: Start {
                runs,
                cwd: match base.map(|base| base.start.cwd.trim()) {
                    Some(cwd) if !cwd.is_empty() => cwd.to_owned(),
                    _ => self.default_cwd.clone(),
                },
                other_folders: base
                    .map(|base| base.start.other_folders.clone())
                    .unwrap_or_default(),
                permission_mode: base
                    .map_or(PermissionMode::Default, |base| base.start.permission_mode),
            },
            enabled: true,
            made_by: None,
            maker: None,
            held: None,
            examples: base.map(|base| base.examples.clone()).unwrap_or_default(),
        };
        Ok((watch, values))
    }

    /// Have the model write the watch, looking up what it asks to, and put what it wrote in
    /// `out`. `None` when it came to no watch, and `out` says why.
    async fn written(&mut self, out: &mut WatchSetUp) -> Option<(Watch, Values, Written)> {
        self.doing("Seeing what your tool servers can read…".to_owned());
        let cwd = self.folder("");
        let listing: Vec<_> = (self.servers.iter())
            .map(|(id, name, reached)| {
                let (http, reached, cwd) = (self.http.clone(), reached.clone(), cwd.clone());
                let tools = tokio::spawn(async move {
                    match reached {
                        Ok(reached) => read::tools(&http, &reached, &cwd).await,
                        Err(why) => Err(why),
                    }
                });
                (*id, name.clone(), tools)
            })
            .collect();
        let mut known = Known {
            agents: (self.agents.iter())
                .map(|agent| (agent.1.clone(), agent.2.clone()))
                .collect(),
            workflows: (self.workflows.iter())
                .map(|flow| (flow.1.clone(), flow.2.clone()))
                .collect(),
            models: self.models.clone(),
            ..Known::default()
        };
        for (id, name, tools) in listing {
            let tools = match tools.await {
                Ok(tools) => tools,
                Err(_) => Err("They could not be listed.".to_owned()),
            };
            known.servers.push(sentence::Server { id, name, tools });
        }
        let current = self.base.as_ref().map(|base| self.in_names(base));
        let (mut steps, mut lookups, mut unread) = (Vec::new(), 0, 0);
        for _ in 0..MOST_TURNS {
            if let Some(candidate) = self.candidates.first() {
                out.by = candidate.label.clone();
                let skipped = self.skipped.take();
                self.doing(match (steps.is_empty(), skipped) {
                    (_, Some(skipped)) => format!("{skipped}, so asking {}…", out.by),
                    (true, None) => format!("Asking {} how to set it up…", out.by),
                    (false, None) => format!("{} is working it out…", out.by),
                });
            }
            let left = MOST_LOOKUPS - lookups;
            let prompt = sentence::prompt(&self.said, current.as_ref(), &known, &steps, left);
            let text = match self.ask(prompt).await {
                Ok(text) => text,
                Err(why) => {
                    out.problem = Some(why);
                    return None;
                }
            };
            // Whoever answered, which is another when the first could not be asked.
            if let Some(candidate) = self.candidates.first() {
                out.by = candidate.label.clone();
            }
            let back = match sentence::read_step(&text) {
                Err(why) if unread == MOST_UNREAD => {
                    out.problem = Some(format!(
                        "{} could not set it up: what it answered could not be used ({why}).",
                        out.by
                    ));
                    return None;
                }
                Err(why) => {
                    unread += 1;
                    format!(
                        "That could not be used: {why}. Answer with one JSON object, as described."
                    )
                }
                Ok(Step::Missing { what, nearest }) => {
                    out.missing = Some(match what.trim() {
                        "" => "Something you named could not be found.".to_owned(),
                        what => what.to_owned(),
                    });
                    out.nearest = nearest;
                    return None;
                }
                Ok(Step::Call {
                    server,
                    tool,
                    arguments,
                }) => {
                    let call = (server.as_str(), tool.as_str(), arguments);
                    self.look_up(&known, call, &mut lookups, &mut out.looked_up)
                        .await
                }
                Ok(Step::Watch(written)) => match self.watch_of(&known, &written) {
                    Ok((watch, values)) => return Some((watch, values, *written)),
                    Err(why) => format!("That cannot be the watch. {why}"),
                },
            };
            steps.push((shortened(text.trim(), 2_000), back));
        }
        out.problem = Some(format!(
            "{} could not settle on a watch in {MOST_TURNS} turns. Say it another way, or open \
             the details and fill them in.",
            out.by
        ));
        None
    }

    async fn set_up(mut self) -> WatchSetUp {
        let mut out = WatchSetUp::default();
        let (mut watch, values, written) = match (self.said.is_empty(), self.base.clone()) {
            // The person agreed to the source being read. Only that is left.
            (true, Some(base)) => {
                let written = Written {
                    reread: base.reading == Reading::default(),
                    ..Written::default()
                };
                (base, self.values.clone(), written)
            }
            _ => match self.written(&mut out).await {
                Some(written) => written,
                None => return out,
            },
        };
        out.note = written.note.trim().to_owned();
        let from = self.source_in_words(&watch.source);
        let moved = (self.base.as_ref()).is_none_or(|base| base.source != watch.source);
        let work_out = written.reread || moved;
        let reads = match written.reads.trim() {
            "" => from.as_str(),
            reads => reads,
        };
        out.reads = sentence::reads(reads, watch.every_secs);
        let said = |watch: &Watch, counts: Counts| {
            let triage = self.model_in_words(&watch.triage.provider, watch.triage.model.as_deref());
            sentence::starts(&self.start_in_words(&watch.start.runs), counts, &triage)
        };
        if watch.source.unchecked() && moved && !self.confirmed {
            out.confirm = Some(match &watch.source {
                Source::Address { url, .. } => url.clone(),
                Source::Command { command, .. } => command.clone(),
                Source::Tool { tool, .. } => tool.clone(),
            });
            // How it is read is worked out once it has been.
            watch.reading = Reading::default();
            watch.counts = Counts::default();
            let new = Counts {
                appear: true,
                change: false,
                go: false,
            };
            out.starts = said(&watch, new);
            out.watch = Some(watch);
            return out;
        }
        self.doing(format!("Reading {reads} once…"));
        let resolved = match &watch.source {
            Source::Tool {
                server,
                tool,
                arguments,
            } => match self.servers.iter().find(|one| one.0 == *server) {
                Some((_, _, Ok(reached))) => Ok(Resolved::Tool {
                    server: reached.clone(),
                    tool: tool.clone(),
                    arguments: arguments.clone(),
                }),
                Some((_, name, Err(why))) => {
                    Err(format!("The tool server `{name}` cannot be used. {why}"))
                }
                None => Err("Its tool server is no longer there, or is switched off.".to_owned()),
            },
            plain => resolved_plain(plain, Some(&values)).map_err(|failure| failure.why),
        };
        let found = match resolved {
            Ok(resolved) => {
                let asker = self.candidates.first().map(|one| one.asker.clone());
                if let Some(candidate) = self.candidates.first().filter(|_| work_out) {
                    out.by = candidate.label.clone();
                }
                let work_out = asker
                    .filter(|_| work_out)
                    .map(|asker| (watch.words.clone(), asker));
                let cwd = self.folder(&watch.start.cwd);
                let reading = watch.reading.clone();
                tried(&self.http, &resolved, reading, &cwd, &from, work_out).await
            }
            Err(why) => WatchTry {
                problem: Some(why),
                ..WatchTry::default()
            },
        };
        if let Some(proposed) = &found.proposed {
            watch.reading = proposed.reading.clone();
            watch.counts = proposed.counts;
            if watch.name == "Watch" && !proposed.name.trim().is_empty() {
                watch.name = proposed.name.trim().to_owned();
            }
            if out.note.is_empty() {
                out.note = proposed.note.trim().to_owned();
            }
        }
        if found.problem.is_none() {
            // As many as an interface is sent, which may not be all there are.
            let more = found.cut || found.items.len() >= 50;
            out.found = sentence::found(&found.items, more, &written.items);
        }
        out.starts = said(&watch, watch.counts);
        out.tried = Some(found);
        out.watch = Some(watch);
        out
    }
}

/// The tool server the model named, by its name or its id, or what to tell the model.
fn server_named<'a>(known: &'a Known, name: &str) -> Result<&'a sentence::Server, String> {
    let found = known.servers.iter().find(|server| {
        server.name.eq_ignore_ascii_case(name.trim()) || server.id.to_string() == name.trim()
    });
    found.ok_or_else(|| {
        let names: Vec<String> = (known.servers.iter())
            .map(|server| format!("\"{}\"", server.name))
            .collect();
        match names.is_empty() {
            true => format!("There is no tool server \"{name}\": none is set up."),
            false => format!(
                "There is no tool server \"{name}\". There are: {}.",
                names.join(", ")
            ),
        }
    })
}

/// What the model is told of a tool that may not be called.
fn not_read_only(server: &sentence::Server, tool: &str) -> String {
    format!(
        "The tool server \"{}\" does not list a tool `{tool}` as read-only, so it is not called \
         and cannot be what a watch reads. Its read-only tools: {}.",
        server.name,
        server.tool_names()
    )
}
