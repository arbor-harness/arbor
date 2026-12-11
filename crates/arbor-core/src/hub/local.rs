//! Local models as the running application has them: the ones the person set up, what is known
//! of each right now, and the tasks architects have handed them.
//!
//! An architect hands a task over with a tool of the application's own. The task is then run
//! here, by [`crate::local::worker`], and what the worker does is fed into the architect's
//! session as if a sub-agent of its CLI had done it: the worker shows in that feature's tree,
//! its questions to the person show among the feature's approvals, and it stops when the
//! session does.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::{Notify, mpsc, oneshot};

use super::{Caller, Change, Message, State, now_ms};
use crate::agent::{PermissionMode, Role};
use crate::event::{NoticeLevel, SubagentOutcome};
use crate::images;
use crate::library::LibraryAgent;
use crate::local::chat::{self, Endpoint};
use crate::local::find::{self, Found, Tried};
use crate::local::lead;
use crate::local::worker::{self, Answers, Job, Limits, Outside};
use crate::local::{self, KEY, LocalDraft, LocalModel};
use crate::servers::Values;
use crate::tools::ToolReply;

/// The tool an architect hands a task to a local model with.
pub(super) const TOOL: &str = "local_task";
/// Tasks that may be waiting their turn at once, over every feature. An architect handed more
/// than this has stopped waiting for reports, and is better told so.
const MOST_WAITING: usize = 16;
/// How long a task may wait its turn before the architect is told to do without.
const LONGEST_WAIT: Duration = Duration::from_secs(30 * 60);
/// What whoever wanted something of a local model is told while they are all switched off.
pub(crate) const OFF: &str = "The person has switched local models off for now, to keep their \
     computer free.";

/// Everything about local models that an interface shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocalView {
    pub models: Vec<LocalModelView>,
    /// The servers found running on this computer when last looked for.
    pub found: Vec<Found>,
    /// They are being looked for.
    pub finding: bool,
    /// What every architect started from now on is told about the local models, word for word.
    /// `None` when there is none to tell of.
    pub brief: Option<String>,
    /// The person switched every local model off for now: none is given work.
    pub off: bool,
}

/// A local model as an interface is shown it. Its key, if it has one, is not here.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocalModelView {
    #[serde(flatten)]
    pub model: LocalModel,
    /// A key is kept for its server.
    pub has_key: bool,
    /// Its server is on this computer. What is sent to any other leaves the machine.
    pub on_this_computer: bool,
    /// Whether it is there is being asked.
    pub checking: bool,
    /// Why it cannot be given tasks as things stand, if it cannot.
    pub problem: Option<String>,
    /// It is being tried: asked something, to see whether it uses tools and how fast it is.
    pub trying: bool,
    /// What came of trying it last, since the application started.
    pub tried: Option<Tried>,
}

/// What is known of one local model beyond what is saved of it.
#[derive(Debug, Default)]
struct Known {
    /// The number of the look that is under way, which tells its answer from an earlier one's.
    checking: Option<u64>,
    /// Why its server or the model itself was not there when last looked for.
    unreachable: Option<String>,
    trying: Option<u64>,
    tried: Option<Tried>,
}

/// A task a local model was handed: at work, or waiting its turn.
struct Task {
    card: u64,
    generation: u64,
    stop: Arc<Notify>,
    /// The model it was handed to, and the server that one is at: see [`local::server`].
    model: u64,
    server: String,
    /// How many tasks that server took at once when this one was handed over. What the model
    /// is set to now counts, while it is there.
    at_once: u32,
    /// How it is told its turn has come, while it waits for it.
    turn: Option<oneshot::Sender<()>>,
}

/// Something a task that reports back has to say about local models.
#[derive(Debug)]
pub(super) enum News {
    Found(Vec<Found>),
    Listed {
        request: u64,
        outcome: Result<Found, String>,
    },
    Reached {
        id: u64,
        attempt: u64,
        outcome: Result<(), String>,
    },
    Tried {
        id: u64,
        attempt: u64,
        tried: Tried,
    },
    TaskOver {
        task: u64,
    },
}

/// What the hub keeps about local models while it runs.
pub(super) struct Local {
    /// For talking to model servers. `None` if it could not be made.
    pub(super) http: Option<reqwest::Client>,
    known: HashMap<u64, Known>,
    next_attempt: u64,
    found: Vec<Found>,
    finding: bool,
    /// The tasks handed over and not yet done, in the order they came in.
    tasks: BTreeMap<u64, Task>,
    next_task: u64,
    /// The questions local workers have for the person, each with the way to answer it.
    answers: Answers,
    /// Something an interface shows changed since the last flush.
    pub(super) dirty: bool,
    /// The person switched every local model off for now, as [`crate::board::Board::local_off`]
    /// has it. Kept here too for what runs apart from the hub: a task under way, and a lead.
    pub(super) off: Arc<AtomicBool>,
}

impl Local {
    pub(super) fn new() -> Self {
        Self {
            http: chat::client().ok(),
            known: HashMap::new(),
            next_attempt: 0,
            found: Vec::new(),
            finding: false,
            tasks: BTreeMap::new(),
            next_task: 0,
            answers: Answers::default(),
            dirty: false,
            off: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Stop every task under way, as the application closes.
    pub(super) fn stop_all(&mut self) {
        for task in self.tasks.values() {
            task.stop.notify_one();
        }
    }

    /// How many tasks the server at `server` is at work on.
    fn at_work(&self, server: &str) -> usize {
        self.tasks
            .values()
            .filter(|task| task.turn.is_none() && task.server == server)
            .count()
    }
}

/// A worker of a team a local model leads, as it runs: one of the lead's own runs on a local
/// model, the one it names or failing that the lead's. One set to run on a CLI stays there.
pub(super) fn under_local_lead(mut role: Role, lead: &str) -> Role {
    let on = role.runs_on.as_deref().map(str::trim).unwrap_or_default();
    if on.is_empty() || on == local::PROVIDER {
        role.runs_on = Some(local::PROVIDER.to_owned());
        if role
            .model
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty)
        {
            role.model = Some(lead.to_owned());
        }
    }
    role
}

impl State {
    /// Where `model` is asked, with the key kept for it.
    pub(super) fn local_endpoint(&self, model: &LocalModel) -> Endpoint {
        Endpoint {
            url: model.url.clone(),
            model: model.model.clone(),
            key: self
                .secrets
                .of(model.id)
                .and_then(|kept| kept.get(KEY))
                .cloned(),
            at_once: model.at_once,
        }
    }

    /// Why `model` cannot be given tasks as things stand, if it cannot: it is not there, the
    /// last try of it failed, or it does not use tools.
    fn local_problem(&self, model: &LocalModel) -> Option<String> {
        let known = self.local.known.get(&model.id);
        known
            .and_then(|known| known.unreachable.clone())
            .or_else(|| known.and_then(|known| known.tried.as_ref()?.problem.clone()))
            .or_else(|| {
                (model.tools == Some(false)).then(|| {
                    "When it was tried it did not call the tool it was offered. A model that \
                     does not use tools cannot run a command or open a file, so it is given no \
                     tasks."
                        .to_owned()
                })
            })
    }

    /// The local models an architect is told of: switched on, and with nothing known to stand
    /// in the way of giving them a task. None while they are all switched off.
    pub(super) fn offered_local(&self) -> Vec<LocalModel> {
        self.board
            .local
            .iter()
            .filter(|model| {
                !self.board.local_off && model.enabled && self.local_problem(model).is_none()
            })
            .cloned()
            .collect()
    }

    /// The local models that can lead a team, as a provider of agents: the ones offered to an
    /// architect, as they are set up right now. `None` if this copy of Arbor cannot reach
    /// model servers at all.
    pub(super) fn local_lead(&self) -> Option<Arc<dyn crate::agent::Provider>> {
        let http = self.local.http.clone()?;
        let models = self
            .offered_local()
            .iter()
            .map(|model| lead::Model {
                name: model.name.clone(),
                model: model.model.clone(),
                at: self.local_endpoint(model),
                strength: model.strength,
                effort: model.effort.clone(),
                sees: model.sees == Some(true) && self.board.computer,
            })
            .collect();
        let sessions = self.config.store.parent().map_or_else(
            || Path::new("local-sessions").to_owned(),
            |folder| folder.join("local-sessions"),
        );
        Some(Arc::new(lead::Lead::new(
            models,
            http,
            sessions,
            self.local.off.clone(),
        )))
    }

    /// The name of the local model that is to lead `title`, given the one it is set to be led
    /// by, if any. Says why it cannot lead as things stand: it is not set up, switched off,
    /// not there, or none was named and there is not exactly one to choose.
    pub(super) fn lead_model(&self, title: &str, named: Option<&str>) -> Result<String, String> {
        if self.board.local_off {
            return Err(format!(
                "Cannot start \"{title}\": it is led by a local model, and local models are \
                 switched off for now. Switch them back on to start it."
            ));
        }
        let named = named.map(str::trim).filter(|named| !named.is_empty());
        let model = match (self.local_named(named), named) {
            (Some(model), _) => model,
            (None, Some(named)) => {
                return Err(format!(
                    "Cannot start \"{title}\": it is set to be led by the local model \
                     \"{named}\", which is not set up."
                ));
            }
            (None, None) => {
                let on: Vec<&LocalModel> = self
                    .board
                    .local
                    .iter()
                    .filter(|model| model.enabled)
                    .collect();
                match on.as_slice() {
                    [] => {
                        return Err(format!(
                            "Cannot start \"{title}\": it is set to be led by a local model, \
                             and none is set up."
                        ));
                    }
                    [only] => *only,
                    _ => {
                        let names: Vec<&str> = on.iter().map(|model| model.name.as_str()).collect();
                        return Err(format!(
                            "Cannot start \"{title}\": it is set to be led by a local model, \
                             but not which. Choose one of: {}.",
                            names.join(", ")
                        ));
                    }
                }
            }
        };
        if !model.enabled {
            return Err(format!(
                "Cannot start \"{title}\": the local model {} that is to lead it is switched off.",
                model.name
            ));
        }
        if self.local.http.is_none() {
            return Err(format!(
                "Cannot start \"{title}\": this copy of Arbor cannot reach model servers."
            ));
        }
        match self.local_problem(model) {
            Some(problem) => Err(format!(
                "Cannot start \"{title}\": the local model {} that is to lead it cannot be \
                 given work. {problem}",
                model.name
            )),
            None => Ok(model.name.clone()),
        }
    }

    /// The local model that is set up under `named`: its name here, or what its server calls
    /// it. With no name, the only one there is, if there is only one.
    pub(super) fn local_named(&self, named: Option<&str>) -> Option<&LocalModel> {
        let models = &self.board.local;
        match named.map(str::trim).filter(|named| !named.is_empty()) {
            Some(named) => models
                .iter()
                .find(|model| model.name.eq_ignore_ascii_case(named))
                .or_else(|| {
                    models
                        .iter()
                        .find(|model| model.model.eq_ignore_ascii_case(named))
                }),
            None => match models.as_slice() {
                [only] => Some(only),
                _ => None,
            },
        }
    }

    /// The task of an agent that runs on a local model and has no session to work for, as a
    /// schedule's has not: what the model is asked, and what to ask it with. Says why not if
    /// the model cannot be given a task as things stand.
    pub(super) fn local_job(
        &mut self,
        agent: &LibraryAgent,
        cwd: &str,
        permission: PermissionMode,
        task: String,
    ) -> Result<(reqwest::Client, Job, String), String> {
        if self.board.local_off {
            return Err(format!(
                "{} runs on a local model, and local models are switched off for now.",
                agent.name
            ));
        }
        let Some(model) = self.local_named(agent.model.as_deref()) else {
            return Err(match agent.model.as_deref() {
                Some(named) => format!(
                    "The local model \"{named}\", which {} runs on, is no longer set up.",
                    agent.name
                ),
                None => format!("{} runs on a local model, but not which.", agent.name),
            });
        };
        if !model.enabled {
            return Err(format!(
                "The local model {}, which {} runs on, is switched off.",
                model.name, agent.name
            ));
        }
        if let Some(problem) = self.local_problem(model) {
            return Err(format!(
                "The local model {}, which {} runs on, cannot be given a task. {problem}",
                model.name, agent.name
            ));
        }
        let Some(http) = self.local.http.clone() else {
            return Err("This copy of Arbor cannot reach model servers.".to_owned());
        };
        // The person's tool servers, as an agent of a CLI is given them.
        let (servers, without) = self.servers_given();
        let job = Job {
            id: format!("local-{}", now_ms()),
            at: self.local_endpoint(model),
            role: Some(agent.name.clone()),
            title: task
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(80)
                .collect(),
            task,
            cwd: cwd.into(),
            permission,
            effort: agent
                .effort
                .clone()
                .filter(|effort| !effort.trim().is_empty())
                .or_else(|| model.effort.clone()),
            limits: Limits::of(model.strength),
            instructions: Some(agent.instructions.clone()),
            servers,
            without,
            attachments: Some(images::folder(&self.config.store)),
            sees: model.sees == Some(true) && self.board.computer,
        };
        Ok((http, job, model.name.clone()))
    }

    /// What an architect started now is told about local models, if there are any to tell of.
    pub(super) fn local_brief(&self) -> Option<String> {
        local::brief(&self.offered_local(), TOOL)
    }

    /// How long a call to the application's own tools may take, in seconds: longer than any
    /// local task and the wait for its turn, when there is a local model to hand one to.
    pub(super) fn tool_call_secs(&self, usual: u64) -> u64 {
        if self.board.local.iter().any(LocalModel::usable) {
            usual.max((LONGEST_WAIT + Limits::longest()).as_secs() + 60)
        } else {
            usual
        }
    }

    pub(super) fn local_view(&self) -> LocalView {
        let models = self
            .board
            .local
            .iter()
            .map(|model| {
                let known = self.local.known.get(&model.id);
                LocalModelView {
                    model: model.clone(),
                    has_key: self
                        .secrets
                        .of(model.id)
                        .is_some_and(|kept| kept.contains_key(KEY)),
                    on_this_computer: local::on_this_computer(&model.url),
                    checking: known.is_some_and(|known| known.checking.is_some()),
                    problem: self.local_problem(model),
                    trying: known.is_some_and(|known| known.trying.is_some()),
                    tried: known.and_then(|known| known.tried.clone()),
                }
            })
            .collect();
        LocalView {
            models,
            found: self.local.found.clone(),
            finding: self.local.finding,
            brief: self.local_brief(),
            off: self.board.local_off,
        }
    }

    /// Set up a local model, or with `id` change the one there is. Says why not if it cannot
    /// be saved as it is.
    pub(super) fn save_local(&mut self, id: Option<u64>, draft: LocalDraft) -> Result<(), String> {
        let was = match id {
            Some(id) => Some(
                self.board
                    .local_model(id)
                    .cloned()
                    .ok_or("That local model no longer exists.")?,
            ),
            None => None,
        };
        let taken: Vec<String> = self
            .board
            .local
            .iter()
            .filter(|other| Some(other.id) != id)
            .map(|other| other.name.to_lowercase())
            .collect();
        if let Some(problem) = draft.problem(&taken) {
            return Err(problem);
        }
        let id = id.unwrap_or_else(|| self.board.new_server_id());
        let model = draft.settle(id, was.as_ref());
        // The key: a new one, none any more, or the one there was.
        if let Some(key) = &draft.key {
            let mut kept = Values::new();
            if !key.trim().is_empty() {
                kept.insert(KEY.to_owned(), key.trim().to_owned());
            }
            self.secrets_dirty |= self.secrets.set(id, kept);
        }
        // What was found out about another model, or the same one elsewhere, is of no use.
        let same = was
            .as_ref()
            .is_some_and(|was| was.url == model.url && was.model == model.model);
        if !same || draft.key.is_some() {
            self.local.known.remove(&id);
        }
        // Whoever was set to run on it goes on running on it under its new name.
        if let Some(was) = was.as_ref().filter(|was| was.name != model.name) {
            let (was, now) = (was.name.clone(), model.name.clone());
            let follow = |on: &Option<String>, named: &mut Option<String>| {
                if on.as_deref() == Some(local::PROVIDER) && named.as_deref() == Some(was.as_str())
                {
                    *named = Some(now.clone());
                }
            };
            for agent in &mut self.board.agents {
                follow(&agent.provider, &mut agent.model);
            }
            let cards = self.board.cards.iter_mut().map(|card| &mut card.team);
            let workflows = self
                .board
                .workflows
                .iter_mut()
                .map(|workflow| &mut workflow.team);
            for team in cards.chain(workflows) {
                // A team a local model leads: its lead, and the workers that run on what it
                // runs on.
                let led = team.provider == local::PROVIDER;
                let on = Some(local::PROVIDER.to_owned());
                if led {
                    follow(&on, &mut team.architect_model);
                }
                for worker in &mut team.workers {
                    let runs_on = match &worker.runs_on {
                        None if led => &on,
                        runs_on => runs_on,
                    };
                    follow(runs_on, &mut worker.model);
                }
            }
            self.agents_dirty = true;
            self.workflows_dirty = true;
        }
        match self.board.local_model_mut(id) {
            Some(saved) => *saved = model,
            None => self.board.local.push(model),
        }
        self.board_dirty = true;
        self.local.dirty = true;
        // Tried straight away, so that the person knows it works before a feature relies on it.
        if !same || draft.key.is_some() || was.is_some_and(|was| was.tools.is_none()) {
            self.try_local(id);
        } else {
            self.check_local(id);
        }
        Ok(())
    }

    pub(super) fn set_local_enabled(&mut self, id: u64, enabled: bool) {
        if let Some(model) = self.board.local_model_mut(id)
            && model.enabled != enabled
        {
            model.enabled = enabled;
            self.board_dirty = true;
            self.local.dirty = true;
            if enabled {
                self.check_local(id);
            }
        }
    }

    /// Switch every local model off for now, or back on. Off, what they are at work on stops:
    /// the tasks architects handed them, the schedules' agents that run on one, and the turn
    /// of any session one leads. Nothing is given to one until they are on again.
    pub(super) fn set_local_off(&mut self, off: bool) {
        if std::mem::replace(&mut self.board.local_off, off) == off {
            return;
        }
        self.local.off.store(off, Ordering::Relaxed);
        self.board_dirty = true;
        self.local.dirty = true;
        if !off {
            // Whether they are still there, and what was never found out while they were off.
            let untried: Vec<u64> = self
                .board
                .local
                .iter()
                .filter(|model| model.enabled && model.tools.is_none())
                .map(|model| model.id)
                .collect();
            for id in untried {
                self.try_local(id);
            }
            return self.check_local_models();
        }
        // At work or waiting their turn: each tells its architect why it stopped.
        self.local.stop_all();
        self.stop_local_jobs();
        let led: Vec<u64> = self
            .board
            .cards
            .iter()
            .filter(|card| card.team.provider == local::PROVIDER)
            .map(|card| card.id)
            .collect();
        for id in led {
            if let Some(tracked) = self.runs.get_mut(&id).filter(|t| t.run.is_live()) {
                tracked.run.interrupt();
                tracked.run.notice(
                    NoticeLevel::Warn,
                    "Local models were switched off, and a local model leads this work, so it \
                     has stopped where it was. Switch them back on and send a message to go on.",
                );
                tracked.dirty = true;
            }
        }
    }

    pub(super) fn delete_local(&mut self, id: u64) {
        let before = self.board.local.len();
        self.board.local.retain(|model| model.id != id);
        if self.board.local.len() != before {
            self.local.known.remove(&id);
            self.secrets_dirty |= self.secrets.keep_only(&self.board.kept_for());
            self.board_dirty = true;
            self.local.dirty = true;
        }
    }

    /// Look for model servers in the usual places on this computer.
    pub(super) fn find_local(&mut self) {
        let Some(http) = self.local.http.clone() else {
            return;
        };
        if std::mem::replace(&mut self.local.finding, true) {
            return;
        }
        self.local.dirty = true;
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let found = find::find(&http).await;
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::Local(News::Found(found)));
            }
        });
    }

    /// List the models of the server at an address the person typed. With `id` and no `key`,
    /// the key kept for that local model is presented.
    pub(super) fn list_local(
        &mut self,
        request: u64,
        url: &str,
        key: Option<String>,
        id: Option<u64>,
    ) {
        let refuse = |state: &mut Self, why: String| {
            state.outbox.push(Change::LocalListed {
                request,
                server: None,
                problem: Some(why),
            });
        };
        let url = match local::address(url) {
            Ok(url) => url,
            Err(why) => return refuse(self, why),
        };
        let Some(http) = self.local.http.clone() else {
            return refuse(
                self,
                "This copy of Arbor cannot reach model servers.".to_owned(),
            );
        };
        let key = key.filter(|key| !key.trim().is_empty()).or_else(|| {
            let kept = self.secrets.of(id?)?;
            kept.get(KEY).cloned()
        });
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let outcome = find::models_at(&http, &url, key.as_deref()).await;
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::Local(News::Listed { request, outcome }));
            }
        });
    }

    /// Ask whether the local model `id` is there. Costs its server next to nothing.
    pub(super) fn check_local(&mut self, id: u64) {
        let (Some(http), Some(model)) = (self.local.http.clone(), self.board.local_model(id))
        else {
            return;
        };
        let at = self.local_endpoint(model);
        self.local.next_attempt += 1;
        let attempt = self.local.next_attempt;
        self.local.known.entry(id).or_default().checking = Some(attempt);
        self.local.dirty = true;
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let outcome = find::reach(&http, &at).await;
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::Local(News::Reached {
                    id,
                    attempt,
                    outcome,
                }));
            }
        });
    }

    /// Ask whether each local model that is switched on is there.
    pub(super) fn check_local_models(&mut self) {
        let ids: Vec<u64> = self
            .board
            .local
            .iter()
            .filter(|model| model.enabled)
            .map(|model| model.id)
            .collect();
        for id in ids {
            // One look at a time is enough.
            if self
                .local
                .known
                .get(&id)
                .is_none_or(|known| known.checking.is_none())
            {
                self.check_local(id);
            }
        }
    }

    /// Have the local model `id` answer something, to find out whether it uses tools and how
    /// fast it is. Its server loads it for this, which can take a while.
    pub(super) fn try_local(&mut self, id: u64) {
        // Not while they are all switched off: loading one is what the person wants none of.
        // Whether it is there is asked instead, and it is tried when they are on again.
        if self.board.local_off {
            return self.check_local(id);
        }
        let (Some(http), Some(model)) = (self.local.http.clone(), self.board.local_model(id))
        else {
            return;
        };
        if self
            .local
            .known
            .get(&id)
            .is_some_and(|known| known.trying.is_some())
        {
            return;
        }
        let at = self.local_endpoint(model);
        let effort = model.effort.clone();
        self.local.next_attempt += 1;
        let attempt = self.local.next_attempt;
        let known = self.local.known.entry(id).or_default();
        known.trying = Some(attempt);
        // Whatever a look under way finds, the try will know better.
        known.checking = None;
        self.local.dirty = true;
        let messages = self.messages.clone();
        tokio::spawn(async move {
            // A try is asked of the server like anything else, so it waits its turn there.
            let _place = chat::place(&at).await;
            let tried = find::try_model(&http, &at, effort.as_deref()).await;
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::Local(News::Tried { id, attempt, tried }));
            }
        });
    }

    pub(super) fn local_news(&mut self, news: News) {
        match news {
            News::Found(found) => {
                self.local.found = found;
                self.local.finding = false;
                self.local.dirty = true;
            }
            News::Listed { request, outcome } => {
                let (server, problem) = match outcome {
                    Ok(server) => (Some(server), None),
                    Err(why) => (None, Some(why)),
                };
                self.outbox.push(Change::LocalListed {
                    request,
                    server,
                    problem,
                });
            }
            News::Reached {
                id,
                attempt,
                outcome,
            } => {
                let Some(known) = self
                    .local
                    .known
                    .get_mut(&id)
                    .filter(|known| known.checking == Some(attempt))
                else {
                    return;
                };
                known.checking = None;
                known.unreachable = outcome.err();
                // A try that failed before it could tell anything about the model, as when
                // its server was not running, says nothing now that the model is there.
                let told_nothing = |tried: &Tried| tried.tools.is_none() && tried.problem.is_some();
                if known.unreachable.is_none() && known.tried.as_ref().is_some_and(told_nothing) {
                    known.tried = None;
                }
                self.local.dirty = true;
            }
            News::Tried { id, attempt, tried } => {
                let Some(known) = self
                    .local
                    .known
                    .get_mut(&id)
                    .filter(|known| known.trying == Some(attempt))
                else {
                    return;
                };
                known.trying = None;
                // What the try found is what is known now.
                known.unreachable = None;
                if let Some(tools) = tried.tools
                    && let Some(model) = self.board.local_model_mut(id)
                    && model.tools != Some(tools)
                {
                    // Kept with the model: it holds until the model is tried again.
                    model.tools = Some(tools);
                    self.board_dirty = true;
                }
                if let Some(sees) = tried.sees
                    && let Some(model) = self.board.local_model_mut(id)
                    && model.sees != Some(sees)
                {
                    model.sees = Some(sees);
                    self.board_dirty = true;
                }
                known.tried = Some(tried);
                self.local.dirty = true;
            }
            News::TaskOver { task } => {
                self.local.tasks.remove(&task);
                self.start_waiting_local();
            }
        }
    }

    /// Tell each task that waits its turn, and whose server now has room for it, to start.
    /// The longest waiting go first.
    fn start_waiting_local(&mut self) {
        let waiting: Vec<u64> = self
            .local
            .tasks
            .iter()
            .filter(|(_, task)| task.turn.is_some())
            .map(|(number, _)| *number)
            .collect();
        for number in waiting {
            let Some(task) = self.local.tasks.get(&number) else {
                continue;
            };
            let at_once = self
                .board
                .local_model(task.model)
                .map_or(task.at_once, |model| model.at_once);
            if self.local.at_work(&task.server) >= at_once.max(1) as usize {
                continue;
            }
            let started = self
                .local
                .tasks
                .get_mut(&number)
                .and_then(|task| task.turn.take())
                .is_some_and(|turn| turn.send(()).is_ok());
            if !started {
                // It gave up waiting, and will say so itself. It holds no place meanwhile.
                self.local.tasks.remove(&number);
            }
        }
    }

    /// Stop the local tasks of `card`: those of its `generation`-th run, or with `None` all.
    pub(super) fn stop_local_tasks(&mut self, card: u64, generation: Option<u64>) {
        for task in self.local.tasks.values() {
            if task.card == card
                && generation.is_none_or(|generation| task.generation == generation)
            {
                task.stop.notify_one();
            }
        }
    }

    /// Give a local worker of `card` the person's answer to its question `request`. Returns
    /// whether it was a local worker's question at all.
    pub(super) fn answer_local(&mut self, card: u64, request: &str, allow: bool) -> bool {
        let waiting = self
            .local
            .answers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(request);
        let Some(answer) = waiting else {
            return false;
        };
        let _ = answer.send(allow);
        if let Some(tracked) = self.runs.get_mut(&card) {
            tracked.dirty |= tracked.run.approval_answered(request);
        }
        true
    }

    /// Hand a task to a local model on behalf of the architect that asked, and answer the
    /// architect with the model's report once it is done.
    pub(super) fn local_task(
        &mut self,
        caller: Caller,
        arguments: &Value,
        reply: oneshot::Sender<ToolReply>,
    ) {
        let text = |name: &str| {
            arguments[name]
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let Some(task) = text("task") else {
            let why = "Give the task: what to do, in which files, and what to report back.";
            let _ = reply.send(ToolReply::error(why.to_owned()));
            return;
        };
        self.hand_to_local(
            caller,
            text("model"),
            None,
            text("title"),
            task.to_owned(),
            reply,
        );
    }

    /// Have a local model do `task` for the session of `caller`, and answer `reply` with its
    /// report once it is done. `wanted` names the model, and may be left out when there is
    /// only one. With `worker`, the model does it as that worker of the team, one set to run
    /// on a local model: under its name, and with its standing instructions.
    pub(super) fn hand_to_local(
        &mut self,
        caller: Caller,
        wanted: Option<&str>,
        worker: Option<&Role>,
        title: Option<&str>,
        task: String,
        reply: oneshot::Sender<ToolReply>,
    ) {
        let refuse = |reply: oneshot::Sender<ToolReply>, why: String| {
            let _ = reply.send(ToolReply::error(match worker {
                Some(worker) => format!("{} was not given the task. {why}", worker.name),
                None => why,
            }));
        };
        if !caller.may_ask {
            return refuse(
                reply,
                "This is a copy made to answer one question, and is to change nothing: it cannot \
                 hand tasks on. Answer from what you know."
                    .to_owned(),
            );
        }
        if self.board.local_off {
            return refuse(
                reply,
                format!("{OFF} Do the task yourself, or give it to a worker that runs elsewhere."),
            );
        }
        let usable: Vec<&LocalModel> = self
            .board
            .local
            .iter()
            .filter(|model| model.usable())
            .collect();
        let names = || {
            let names: Vec<String> = usable
                .iter()
                .map(|model| format!("`{}`", model.name))
                .collect();
            names.join(", ")
        };
        let wanted = wanted.map(str::trim).filter(|name| !name.is_empty());
        let model = match (wanted, usable.as_slice()) {
            (_, []) => {
                return refuse(
                    reply,
                    "No local model is set up in Arbor, or none that can use tools. Do the task \
                     yourself, or give it to a worker."
                        .to_owned(),
                );
            }
            (None, [only]) => *only,
            (None, _) if worker.is_some() => {
                return refuse(
                    reply,
                    format!(
                        "It is set to run on a local model, but not which, and there are several: \
                         {}. The person can choose one for it. Until then, give the task to \
                         another worker or do it yourself.",
                        names()
                    ),
                );
            }
            (None, _) => {
                return refuse(
                    reply,
                    format!("Say which local model in `model`: {}.", names()),
                );
            }
            (Some(name), _) => {
                let found = usable.iter().find(|model| {
                    model.name.eq_ignore_ascii_case(name) || model.model.eq_ignore_ascii_case(name)
                });
                match found {
                    Some(model) => *model,
                    None => {
                        return refuse(
                            reply,
                            format!(
                                "There is no local model called {name}. The ones there are: {}.",
                                names()
                            ),
                        );
                    }
                }
            }
        };
        let Some(card) = self.board.card(caller.card) else {
            return refuse(reply, "That feature no longer exists.".to_owned());
        };
        // The session that asked has to be there still: its tree is where the worker shows.
        let running = self.runs.get(&caller.card).is_some_and(|tracked| {
            tracked.generation == caller.generation && tracked.run.is_live()
        });
        if !running {
            return refuse(
                reply,
                "This session's agents are no longer running.".to_owned(),
            );
        }
        // Where its agents work, which is its own copy of the project if it has one.
        let place = card.place().to_owned();
        if !Path::new(&place).is_dir() {
            return refuse(reply, format!("The feature's folder {place} is gone."));
        }
        let Some(http) = self.local.http.clone() else {
            return refuse(
                reply,
                "This copy of Arbor cannot reach model servers. Do the task yourself.".to_owned(),
            );
        };
        // Its server does so many at once, and no more. One beyond that waits its turn.
        let server = local::server(&model.url);
        let free = self.local.at_work(&server) < model.at_once.max(1) as usize
            // Nor does it go ahead of one that is waiting for the same server.
            && !self.local.tasks.values().any(|task| task.turn.is_some() && task.server == server);
        let waiting = self
            .local
            .tasks
            .values()
            .filter(|task| task.turn.is_some())
            .count();
        if !free && waiting >= MOST_WAITING {
            return refuse(
                reply,
                format!(
                    "The local models are busy, and {waiting} tasks are waiting their turn already. \
                     Do this one yourself, or hand it over again when a report has come back."
                ),
            );
        }

        let title = title
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| task.lines().next().unwrap_or_default());
        let title: String = title.chars().take(80).collect();
        let (servers, without) = self.servers_given();
        self.local.next_task += 1;
        let number = self.local.next_task;
        let job = Job {
            // Unlike any other worker's of this session, before or after the application was
            // last closed: a worker's events are matched to its place in the tree by it.
            id: format!("local-{}-{number}", now_ms()),
            at: self.local_endpoint(model),
            role: Some(match worker {
                // The worker it is: that is its place in the tree, and along the stages.
                Some(worker) => worker.name.clone(),
                // Never the name of one of the team's own workers: the tree tells workers
                // apart by it, and a local model is not one of the CLI's.
                None if card
                    .team
                    .workers
                    .iter()
                    .any(|worker| worker.name == model.name) =>
                {
                    format!("local-{}", model.name)
                }
                None => model.name.clone(),
            }),
            title,
            task,
            cwd: place.into(),
            permission: card.permission_mode,
            // How hard the worker was set to think, or failing that the model.
            effort: worker
                .and_then(|worker| worker.effort.clone())
                .filter(|effort| !effort.trim().is_empty())
                .or_else(|| model.effort.clone()),
            limits: Limits::of(model.strength),
            instructions: worker.map(|worker| worker.instructions.clone()),
            servers,
            without,
            attachments: Some(images::folder(&self.config.store)),
            sees: model.sees == Some(true) && self.board.computer,
        };
        let (name, called) = (model.name.clone(), model.model.clone());
        let who = worker.map(|worker| worker.name.clone());
        let stop = Arc::new(Notify::new());
        let (turn, my_turn) = oneshot::channel();
        self.local.tasks.insert(
            number,
            Task {
                card: caller.card,
                generation: caller.generation,
                stop: stop.clone(),
                model: model.id,
                server,
                at_once: model.at_once,
                turn: (!free).then_some(turn),
            },
        );
        let (told, mut events) = mpsc::unbounded_channel();
        let outside = Outside {
            events: told,
            answers: self.local.answers.clone(),
            stop: stop.clone(),
        };

        // What the worker does reaches the session as what one of its own agents did.
        let messages = self.messages.clone();
        let (card, generation) = (caller.card, caller.generation);
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let Some(messages) = messages.upgrade() else {
                    break;
                };
                let _ = messages.send(Message::Agent {
                    card,
                    generation,
                    event,
                });
            }
        });
        let messages = self.messages.clone();
        let off = self.local.off.clone();
        tokio::spawn(async move {
            let mut reply = reply;
            // Stopped because the person switched local models off, the architect is told so:
            // it is to do without them, not to hand the task over again.
            let switched_off = || {
                off.load(Ordering::Relaxed).then(|| {
                    format!(
                        "{OFF} Do the task yourself, or give it to a worker that runs elsewhere."
                    )
                })
            };
            let over = || {
                if let Some(messages) = messages.upgrade() {
                    let _ = messages.send(Message::Local(News::TaskOver { task: number }));
                }
            };
            if !free {
                // The sender is kept with the task until its turn comes: gone without a word,
                // the task was dropped.
                let why_not = tokio::select! {
                    turn = my_turn => turn.err().map(|_| "It was stopped before its turn came."),
                    () = stop.notified() => Some("It was stopped before its turn came."),
                    () = reply.closed() => Some(""),
                    () = tokio::time::sleep(LONGEST_WAIT) => Some(
                        "Do it yourself, or hand it over again when the model is free.",
                    ),
                };
                if let Some(why_not) = why_not {
                    let _ = reply.send(ToolReply::error(switched_off().unwrap_or_else(|| {
                        format!(
                            "The local model `{name}` ({called}) was busy with other tasks, and \
                             this one was not started. {why_not}"
                        )
                    })));
                    return over();
                }
            }
            let done = {
                let work = worker::run(&http, job, outside);
                tokio::pin!(work);
                tokio::select! {
                    done = &mut work => done,
                    // The architect is no longer waiting for the answer: it was interrupted,
                    // or gave up. Nobody is left to hand the work to.
                    () = reply.closed() => {
                        stop.notify_one();
                        work.await
                    }
                }
            };
            let mut told = done.told(&name, &called);
            if let Some(who) = &who {
                told = format!("From your worker {who}, which runs on a local model.\n\n{told}");
            }
            let _ = reply.send(match done.outcome {
                SubagentOutcome::Completed => ToolReply::ok(told),
                SubagentOutcome::Failed | SubagentOutcome::Stopped => {
                    ToolReply::error(match switched_off() {
                        Some(why) => format!("{why} The task was stopped partway.\n\n{told}"),
                        None => told,
                    })
                }
            });
            over();
        });
    }

    /// Say in the terminal of `card` which local models its architect was told of.
    pub(super) fn note_local(&self, offered: &[LocalModel]) -> Option<(NoticeLevel, String)> {
        let names: Vec<&str> = offered.iter().map(|model| model.name.as_str()).collect();
        (!names.is_empty()).then(|| {
            (
                NoticeLevel::Info,
                format!(
                    "The architect can hand small tasks to {} on this computer: {}.",
                    if names.len() == 1 {
                        "the local model"
                    } else {
                        "the local models"
                    },
                    names.join(", ")
                ),
            )
        })
    }
}
