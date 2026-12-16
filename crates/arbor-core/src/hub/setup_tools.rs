//! The library of agents, the workflows and the schedules, as tools.
//!
//! What the person sets up by hand, an agent can set up for itself with these: design an
//! agent and keep it in the library, lay a workflow out, and have either run on a timer. They
//! are offered beside the board's own tools, to a feature's agents and to a program outside
//! alike.
//!
//! Nobody gets wider leave by way of them. A schedule's agent works with nobody there to ask,
//! so what it may do without asking is settled when the schedule is made; one that is asked
//! to do more than its maker may is made switched off, for the person to switch on, and a
//! caller cannot run or change a schedule that reaches further than it does itself. It can
//! change the agent or the workflow such a schedule runs, and the schedule is then switched
//! off until the person, who is told, switches it on. Whatever a schedule made here says, to an agent or to a
//! session, is said as the words of whoever made it and not as the person's.

use std::path::Path;

use chrono::{Local, TimeZone};
use serde_json::{Value, json};

use super::{Caller, NoticeLevel, State, id_in};
use crate::agent::{PermissionMode, ProviderStatus, Role, Stage};
use crate::board::{Maker, TeamDesign};
use crate::library::{self, AgentDraft, LibraryAgent, Place};
use crate::schedule::{self, AgentJob, Schedule, ScheduleDraft, ScheduleRun};
use crate::tools::{ToolReply, ToolSpec};
use crate::watch::Runs;
use crate::workflow::{self, Workflow, WorkflowDraft};

/// The tools here that change something, which a copy made to answer a question may not use.
const CHANGES: [&str; 13] = [
    "add_watch",
    "update_watch",
    "remove_watch",
    "add_agent",
    "update_agent",
    "remove_agent",
    "add_workflow",
    "update_workflow",
    "remove_workflow",
    "add_schedule",
    "update_schedule",
    "remove_schedule",
    "run_schedule",
];
/// And those that only read.
const READS: [&str; 7] = [
    "list_watches",
    "get_watch",
    "list_models",
    "list_agents",
    "list_workflows",
    "list_schedules",
    "get_schedule",
];

/// The most times a stage may send the work back.
const MOST_ROUNDS: u64 = 20;
/// How many of a provider's models are named to a caller that named one it does not list.
const MOST_MODELS_NAMED: usize = 8;
/// How much of a report is shown where every schedule is listed, in characters.
const MOST_OF_A_LISTED_REPORT: usize = 600;

/// What a model planning a team is told of how local models come into it.
const LOCAL_MODELS_ARE_USED: &str = "Three ways. A local model can lead a team: give a \
     workflow \"local\" as its provider and the local model's name as its architect_model (or \
     the name alone as its provider). Arbor then runs that model as the team's lead, and its \
     workers run on that model too unless they are set to run elsewhere. With workers on local \
     models as well, the whole team costs none of the person's subscription. An agent in the \
     library, or a worker of a workflow, can also be set to run on one: give \"local\" as its \
     provider (as a worker's runs_on) and the local model's name as its model. Arbor then runs \
     that model itself whenever the lead hands the worker a task, with the worker's own \
     instructions. And without any of that, the architect of every feature is told of the \
     local models that are ready and hands them single chores itself, with the local_task \
     tool: running the tests or a build, a search, a commit. Whatever it does, a local model is \
     far less capable than a provider's: \"small\" ones take chores only, small and spelled \
     out, and \"capable\" ones can also take a self-contained piece of code from a clear \
     brief. A local model that leads does best with a team whose stages and workers spell the \
     work out.";

pub(super) const PERMISSIONS: &str =
    "\"permissions\" is one of: plan, default, accept_edits, bypass.";

/// Whether `name` is one of the tools served from here.
pub(super) fn is_one(name: &str) -> bool {
    CHANGES.contains(&name) || READS.contains(&name)
}

/// What is offered. The descriptions are what a model reads to decide whether to call.
pub(super) fn specs() -> Vec<ToolSpec> {
    let nothing = || json!({ "type": "object", "properties": {}, "additionalProperties": false });
    let text = |description: &str| json!({ "type": "string", "description": description });
    let agent = text("The agent, by its name or its id, from list_agents.");
    let workflow = text("The workflow, by its name or its id, from list_workflows.");
    let schedule = text("The schedule's id, from list_schedules.");
    let one = |name: &str, of: &Value| {
        json!({
            "type": "object",
            "properties": { name: of },
            "required": [name],
            "additionalProperties": false,
        })
    };

    // What an agent is made of, new or changed.
    let agent_parts = json!({
        "name": { "type": "string", "description": "What an architect calls it: letters, digits, - and _, such as \"pr-merger\"." },
        "description": { "type": "string", "description": "When to use it. An architect reads this to decide whether to hand it a task." },
        "instructions": { "type": "string", "description": "Its own standing instructions: who it is, how it works, what it reports. It sees these and the task it is handed, nothing else." },
        "provider": { "type": "string", "description": "The CLI that runs it, from list_models, or \"local\" to run it on a model on the person's own computer, which costs none of their subscription. Left out, it runs on whatever CLI the feature it is used in runs on, on the architect's model." },
        "model": { "type": "string", "description": "The model it runs on, from list_models, for that provider. Needs a provider. With the provider \"local\", the name of one of the local models listed there." },
        "effort": { "type": "string", "description": "How hard it thinks: one of that model's effort levels, from list_models." },
        "place": { "type": "string", "enum": ["any_time", "at_end"], "description": "any_time (the usual): whenever the architect has a task that suits it. at_end: it wraps the work up, by itself, after the rest is finished." },
        "every_feature": { "type": "boolean", "description": "Give it to every new feature without anybody asking." },
    });
    // What a workflow is made of, new or changed.
    let workflow_parts = json!({
        "name": { "type": "string", "description": "What the person picks it by, such as \"Build and review\"." },
        "description": { "type": "string", "description": "What kind of work it is for. An architect asked to choose a workflow decides by this." },
        "provider": { "type": "string", "description": "The CLI that runs the team's lead, from list_models, or \"local\" to have a local model lead it, which costs none of the person's subscription. A local model's name alone also does. Left out, yours." },
        "architect_model": { "type": "string", "description": "The model the architect leading the team runs on. With the provider \"local\", the name of one of the local models from list_models; left out, the only one there is. Otherwise left out, the CLI's own choice." },
        "architect_effort": { "type": "string" },
        "architect_instructions": { "type": "string", "description": "Standing instructions for the architect, beyond the feature itself." },
        "workers": {
            "type": "array",
            "description": "Workers of this workflow's own, which the architect hands tasks to.",
            "items": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Letters, digits, - and _." },
                    "description": { "type": "string", "description": "When the architect should use it." },
                    "instructions": { "type": "string", "description": "Its own standing instructions." },
                    "model": { "type": "string", "description": "From list_models. Left out, the architect's." },
                    "effort": { "type": "string" },
                    "runs_on": { "type": "string", "description": "Another provider than the workflow's, for a worker that runs there, or \"local\" for one that runs on the local model named as its model." },
                },
                "required": ["name", "description"],
                "additionalProperties": false,
            },
        },
        "agents": { "type": "array", "items": { "type": "string" }, "description": "Agents from the library that the team uses as workers, by name, from list_agents." },
        "stages": {
            "type": "array",
            "description": "The order of work: the stages follow one another, and the workers of one stage work side by side. Left out, the architect decides the order.",
            "items": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Such as \"Build\" or \"Review\"." },
                    "workers": { "type": "array", "items": { "type": "string" }, "description": "Who does this stage: names of workers, or of library agents the workflow uses. Each in one stage only. With none, the architect does it." },
                    "back_to": { "type": "string", "description": "The name of an earlier stage that the work goes back to when this one finds problems, as a review sends work back to be built again." },
                    "max_rounds": { "type": "integer", "minimum": 1, "description": "How many times it may send the work back. 3 unless given." },
                },
                "required": ["name"],
                "additionalProperties": false,
            },
        },
    });
    let with = |mut parts: Value, name: &str, of: &Value| {
        parts[name] = of.clone();
        parts
    };
    // A team an architect lays out for its own feature is made of the same parts.
    let (own_workers, own_stages) = (
        workflow_parts["workers"]["items"].clone(),
        workflow_parts["stages"]["items"].clone(),
    );

    let mut specs = vec![
        ToolSpec {
            name: "list_models",
            description: "List what agents can run on here: each provider (a CLI the person is \
                          signed in to), whether it is ready, and its models with the effort \
                          levels each takes. Call it before naming a provider, model or effort \
                          for an agent or a workflow. It also lists the local models: ones \
                          running on the person's own computer, which cost none of their \
                          subscription, with what each is good for, and how to have one lead \
                          a team (provider \"local\") or set an agent or a worker to run on one.",
            input: nothing(),
        },
        ToolSpec {
            name: "list_agents",
            description: "List the person's library of agents: workers designed once, each \
                          with its own instructions and the model it runs on, to use in any \
                          feature's team, in a workflow, or by itself on a timer.",
            input: nothing(),
        },
        ToolSpec {
            name: "add_agent",
            description: "Design an agent and keep it in the library. It can then be given to \
                          a feature's team (add_feature), made part of a workflow \
                          (add_workflow), or run by itself on a timer (add_schedule). Write \
                          its instructions as you would brief a colleague who knows nothing \
                          of this conversation.",
            input: json!({
                "type": "object",
                "properties": agent_parts,
                "required": ["name", "description"],
                "additionalProperties": false,
            }),
        },
        ToolSpec {
            name: "update_agent",
            description: "Change an agent in the library. What is left out stays as it is; an \
                          empty provider has it run on whatever its feature runs on. Teams \
                          already at work keep it as it was when they started. A schedule \
                          that runs it with leave to do more without asking than you have is \
                          switched off when what the agent is told or runs on is changed, \
                          until the person switches it on.",
            input: json!({
                "type": "object",
                "properties": with(agent_parts, "agent", &agent),
                "required": ["agent"],
                "additionalProperties": false,
            }),
        },
        ToolSpec {
            name: "remove_agent",
            description: "Take an agent out of the library for good, and out of every team \
                          and workflow that uses it. The schedules that run it go with it. \
                          Only when the person asked for it.",
            input: one("agent", &agent),
        },
        ToolSpec {
            name: "list_workflows",
            description: "List the person's workflows: ways of laying work out, each a team \
                          (workers, library agents) and the stages it works in, which a \
                          feature can be made to follow.",
            input: nothing(),
        },
        ToolSpec {
            name: "add_workflow",
            description: "Lay a workflow out and keep it: a team and the order it works in, \
                          under a name, for features to follow (add_feature takes its name). \
                          Give it workers of its own, agents from the library, or both, and \
                          stages if the order matters, such as Build then Review with Review \
                          going back to Build.",
            input: json!({
                "type": "object",
                "properties": workflow_parts,
                "required": ["name", "description"],
                "additionalProperties": false,
            }),
        },
        ToolSpec {
            name: "update_workflow",
            description: "Change a workflow. What is left out stays as it is; workers, agents \
                          and stages are each replaced whole when given. Features already \
                          made keep the team they have.",
            input: json!({
                "type": "object",
                "properties": with(workflow_parts, "workflow", &workflow),
                "required": ["workflow"],
                "additionalProperties": false,
            }),
        },
        ToolSpec {
            name: "remove_workflow",
            description: "Forget a workflow for good. Features laid out by it keep their \
                          teams. Only when the person asked for it.",
            input: one("workflow", &workflow),
        },
        ToolSpec {
            name: "list_schedules",
            description: "List what Arbor does on a timer: each schedule's id, when it comes \
                          due, whether it runs an agent from the library or a workflow's \
                          whole team on a task, or puts a question to a feature's session, \
                          and how its last run went.",
            input: nothing(),
        },
        ToolSpec {
            name: "get_schedule",
            description: "Read one schedule in full: what its agent reported the last time it \
                          ran, what it did step by step, and the runs before that. A run's \
                          feature is its whole conversation, which get_feature reads.",
            input: one("schedule", &schedule),
        },
        ToolSpec {
            name: "add_schedule",
            description: "Have something done on a timer, while Arbor is open. One of three. \
                          Run a workflow on a task (give workflow): its whole team, an \
                          architect with the workflow's workers, library agents and stages, \
                          starts afresh each time in the folder. Or run one agent from the \
                          library on a task of its own (give agent), alone. Either way nobody \
                          is there to ask, so what may be done is settled here and the rest \
                          is refused, and the last words are kept as the report. Or put a \
                          question to a feature's session (give feature), where its architect \
                          answers and may act on it. Each run spends the person's \
                          subscription, a team's more than one agent's, so choose the timing \
                          with care.",
            input: json!({
                "type": "object",
                "properties": {
                    "cron": { "type": "string", "description": "When: a five-field cron expression (minute hour day-of-month month day-of-week) in this computer's local time, such as \"0 9 * * 1-5\" for weekdays at 9:00." },
                    "task": { "type": "string", "description": "The task for the workflow's team or the agent, or the question for the session. Complete in itself: it is all that is said each time." },
                    "workflow": workflow.clone(),
                    "agent": agent,
                    "folder": { "type": "string", "description": "The folder the team or the agent works in, as a full path. Left out, your feature's project folder." },
                    "permissions": { "type": "string", "enum": ["plan", "default", "accept_edits", "bypass"], "description": "What the agent may do without asking: plan (read only), default (what the person's CLI lets it), accept_edits (also change files), bypass (anything). Left out, what you may yourself. Asked for more than that, the schedule is made switched off, for the person to switch on." },
                    "feature": { "type": "string", "description": "The feature whose session is asked, by its id from list_features, instead of a workflow or an agent." },
                },
                "required": ["cron", "task"],
                "additionalProperties": false,
            }),
        },
        ToolSpec {
            name: "update_schedule",
            description: "Change a schedule's timing or task, or switch it off or on. What is \
                          left out stays as it is.",
            input: json!({
                "type": "object",
                "properties": {
                    "schedule": schedule,
                    "cron": { "type": "string", "description": "A five-field cron expression, in local time." },
                    "task": { "type": "string" },
                    "enabled": { "type": "boolean", "description": "false switches it off: it stays, and does not come due." },
                },
                "required": ["schedule"],
                "additionalProperties": false,
            }),
        },
        ToolSpec {
            name: "remove_schedule",
            description: "Delete a schedule for good, with the reports it kept. An agent it \
                          is running now is stopped. Only when the person asked for it; to \
                          pause one, switch it off with update_schedule.",
            input: one("schedule", &schedule),
        },
        ToolSpec {
            name: "run_schedule",
            description: "Run a schedule now, whatever its timing says: start its agent on \
                          its task, or put its question to its session. It spends the \
                          person's subscription. An agent's report is read with get_schedule \
                          once it is done.",
            input: one("schedule", &schedule),
        },
        ToolSpec {
            name: super::layout::TOOL,
            description: "Lay out the rest of your own feature's work as a team that works in \
                          stages, when the person left it to you what help the work needs. \
                          Only for work that is large and where a wrong result would be \
                          costly: stages give it an order the person can see, a review that \
                          has to see the final work, and a limit on going back. Never for \
                          work you can finish yourself. Give either the name of one of the \
                          person's workflows, or workers and stages of your own, such as \
                          Build then Review with Review going back to Build. Lay out only \
                          what is left to do, and put cheaper models than yours on the \
                          workers. Not while a helper of yours is still at work. Arbor then \
                          starts your agents again as that team, in this same conversation, \
                          once nothing is under way, so end your turn straight after the \
                          call. A layout that cannot be used is refused with the reason, and \
                          you carry on without one. The layout is this feature's only.",
            input: json!({
                "type": "object",
                "properties": {
                    "why": { "type": "string", "description": "In a sentence, why this work needs laying out. The person reads it." },
                    "workflow": { "type": "string", "description": "One of the person's workflows, by its name, from list_workflows, to lay the work out by. In place of workers and stages." },
                    "workers": { "type": "array", "description": "The workers you hand tasks to, each on the cheapest model that can do its part (list_models has them).", "items": own_workers },
                    "stages": { "type": "array", "description": "The order of work: the stages follow one another, and the workers of one stage work side by side. Only what is still to do.", "items": own_stages },
                    "learned": { "type": "string", "description": "What you have found out so far that the workers need: the files that matter with their paths, the line numbers, how the parts connect, and what is decided. Every worker is given it with its instructions, so that none finds it out again." },
                },
                "required": ["why"],
                "additionalProperties": false,
            }),
        },
    ];
    specs.extend(super::watch_tools::specs());
    specs
}

/// A text argument, trimmed. `None` when it was left out.
fn text<'a>(arguments: &'a Value, name: &str) -> Option<&'a str> {
    arguments[name].as_str().map(str::trim)
}

/// A text argument that was given and says something.
pub(super) fn filled<'a>(arguments: &'a Value, name: &str) -> Option<&'a str> {
    text(arguments, name).filter(|text| !text.is_empty())
}

/// What a choice that may be left open becomes: as it `was` when the argument was left out,
/// open when it was given empty, and otherwise what was given.
fn choice(arguments: &Value, name: &str, was: Option<String>) -> Option<String> {
    match text(arguments, name) {
        None => was,
        Some("") => None,
        Some(given) => Some(given.to_owned()),
    }
}

/// Whether any of `names` was given.
fn any_given(arguments: &Value, names: &[&str]) -> bool {
    names.iter().any(|name| !arguments[*name].is_null())
}

/// A time as a model is told it: this computer's own.
pub(super) fn at(ms: u64) -> String {
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|at| at.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

pub(super) fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// When in a feature's work an agent is used, as it was given.
fn place_in(arguments: &Value) -> Result<Option<Place>, String> {
    match &arguments["place"] {
        Value::Null => Ok(None),
        given => serde_json::from_value(given.clone())
            .map(Some)
            .map_err(|_| "\"place\" is any_time or at_end.".to_owned()),
    }
}

const MODEL_NEEDS_PROVIDER: &str = "A model's name means something to one CLI only: say which \
     with \"provider\" (list_models has them), or leave the model out to have the agent run on \
     the model of whichever architect uses it.";

/// The stages in `given`, if it lists any. `were` are the stages there were, whose places in
/// the person's picture of the team are kept by name.
pub(super) fn stages_in(given: &Value, were: &[Stage]) -> Result<Option<Vec<Stage>>, String> {
    let list = match given {
        Value::Null => return Ok(None),
        Value::Array(list) => list,
        _ => return Err("\"stages\" is a list of stages.".to_owned()),
    };
    let names: Vec<&str> = list
        .iter()
        .map(|stage| text(stage, "name").unwrap_or_default())
        .collect();
    let mut stages = Vec::new();
    for (stage, name) in list.iter().zip(&names) {
        let back_to = match text(stage, "back_to") {
            None | Some("") => None,
            Some(to) => {
                let found = names
                    .iter()
                    .position(|other| other.eq_ignore_ascii_case(to));
                // That it is an earlier one is checked with the rest of the team.
                Some(found.ok_or_else(|| {
                    format!(
                        "The stage \"{name}\" goes back to \"{to}\", and there is no stage of \
                         that name."
                    )
                })?)
            }
        };
        let max_rounds = match stage["max_rounds"].as_u64() {
            Some(rounds) => rounds.clamp(1, MOST_ROUNDS) as u32,
            None => Stage::usual_rounds(),
        };
        let workers = stage["workers"].as_array().into_iter().flatten();
        stages.push(Stage {
            name: (*name).to_owned(),
            workers: workers
                .filter_map(Value::as_str)
                .map(|worker| worker.trim().to_owned())
                .collect(),
            back_to,
            max_rounds,
            closing: false,
            at: were
                .iter()
                .find(|was| was.name == *name)
                .and_then(|was| was.at),
        });
    }
    Ok(Some(stages))
}

impl State {
    /// Answer a call to one of the tools here.
    pub(super) fn setup_tool(
        &mut self,
        caller: Caller,
        name: &str,
        arguments: &Value,
    ) -> ToolReply {
        if CHANGES.contains(&name) && !caller.may_ask {
            return ToolReply::error(
                "This is a copy made to answer one question, so it cannot change anything in \
                 Arbor.",
            );
        }
        let done = match name {
            "list_models" => Ok(self.list_models()),
            "list_agents" => Ok(self.list_agents()),
            "add_agent" => self.add_agent(caller, arguments),
            "update_agent" => self.update_agent(caller, arguments),
            "remove_agent" => self.remove_agent(caller, arguments),
            "list_workflows" => Ok(self.list_workflows()),
            "add_workflow" => self.add_workflow(caller, arguments),
            "update_workflow" => self.update_workflow(caller, arguments),
            "remove_workflow" => self.remove_workflow(caller, arguments),
            "list_schedules" => Ok(self.list_schedules()),
            "get_schedule" => self
                .schedule_named(arguments)
                .map(|schedule| pretty(&self.schedule_view(schedule, true))),
            "add_schedule" => self.add_schedule(caller, arguments),
            "update_schedule" => self.update_schedule(caller, arguments),
            "remove_schedule" => self.remove_schedule(caller, arguments),
            "run_schedule" => self.run_schedule(caller, arguments),
            "list_watches" => Ok(self.list_watches()),
            "get_watch" => self.get_watch(arguments),
            "add_watch" => self.add_watch(caller, arguments),
            "update_watch" => self.update_watch(caller, arguments),
            "remove_watch" => self.remove_watch(caller, arguments),
            other => Err(format!("There is no tool named {other}.")),
        };
        match done {
            Ok(said) => ToolReply::ok(said),
            Err(why) => ToolReply::error(why),
        }
    }

    // ---------------------------------------------------------------- who is calling

    /// What the caller may itself do without asking: its feature's leave, or for an agent a
    /// schedule is running, that schedule's. A program outside is no agent of Arbor's, and
    /// is given no more than the least an agent is started with, and neither is a chat,
    /// whatever its own conversation was allowed.
    pub(super) fn leave_of(&self, caller: Caller) -> PermissionMode {
        if caller.chat {
            return PermissionMode::default();
        }
        if let Some(card) = self.board.card(caller.card) {
            return card.permission_mode;
        }
        self.schedule_run_as(caller.generation)
            .and_then(|id| {
                self.board
                    .schedules
                    .iter()
                    .find(|schedule| schedule.id == id)
            })
            .and_then(|schedule| schedule.job.as_ref())
            .map(|job| job.permission_mode)
            .unwrap_or_default()
    }

    /// Who the caller is, as whoever reads its words is told.
    pub(super) fn who_is(&self, caller: Caller) -> String {
        // An agent a schedule runs is the lead of that run's card.
        match self.board.card(caller.card) {
            _ if caller.chat => "a chat".to_owned(),
            Some(card) if card.schedule.is_some() => "an agent run by another schedule".to_owned(),
            Some(card) if card.watch.is_some() => "an agent run by a watch".to_owned(),
            Some(card) => format!("an agent of the feature \"{}\"", card.title),
            None if self.schedule_run_as(caller.generation).is_some() => {
                "an agent run by another schedule".to_owned()
            }
            None => "a program outside Arbor".to_owned(),
        }
    }

    /// Who the caller is as the maker of what it sets up: its feature, or the schedule or the
    /// watch it runs for. `None` for a caller that acts for the person directly, whose setting
    /// up is theirs.
    pub(super) fn maker_of(&self, caller: Caller) -> Option<Maker> {
        if caller.for_the_person() {
            return None;
        }
        Some(match self.board.card(caller.card) {
            Some(card) => match (card.schedule, card.watch) {
                (Some(schedule), _) => Maker::Schedule(schedule),
                (_, Some(watch)) => Maker::Watch(watch),
                _ => Maker::Feature(card.id),
            },
            None => match self.schedule_run_as(caller.generation) {
                Some(schedule) => Maker::Schedule(schedule),
                None => Maker::Feature(caller.card),
            },
        })
    }

    /// Whether the caller may change or delete `what` (named as at the start of a sentence),
    /// which `maker` set up, as `made_by` words who that was: only what it set up itself,
    /// unless it acts for the person directly. Says why not.
    pub(super) fn may_change(
        &self,
        caller: Caller,
        what: &str,
        maker: Option<Maker>,
        made_by: Option<&str>,
    ) -> Result<(), String> {
        if caller.for_the_person()
            || maker.is_some_and(|maker| Some(maker) == self.maker_of(caller))
        {
            return Ok(());
        }
        let by = match (made_by, maker) {
            (Some(who), _) => format!("was set up by {who}"),
            (None, Some(Maker::Feature(card))) => match self.board.card(card) {
                Some(card) => format!("was set up by an agent of the feature \"{}\"", card.title),
                None => "was set up by an agent of a feature that is gone".to_owned(),
            },
            (None, Some(Maker::Schedule(_))) => {
                "was set up by an agent run by a schedule".to_owned()
            }
            (None, Some(Maker::Watch(_))) => "was set up by an agent run by a watch".to_owned(),
            (None, None) => "was not set up by you".to_owned(),
        };
        Err(format!(
            "{what} {by}. Changing or deleting it is for the person, in the app or by asking in \
             a chat. Nothing was changed."
        ))
    }

    /// Whether the caller may remove `what` (named as at the start of a sentence): the library
    /// agent `agent` or the workflow `workflow`. Taking either away deletes the schedules and the
    /// watches that run it and changes the teams and workflows that use it, and none of those
    /// may be another's, unless the caller acts for the person directly. Says why not.
    fn may_remove(
        &self,
        caller: Caller,
        what: &str,
        agent: Option<u64>,
        workflow: Option<u64>,
    ) -> Result<(), String> {
        if caller.for_the_person() {
            return Ok(());
        }
        let me = self.maker_of(caller);
        let theirs = |maker: Option<Maker>| maker.is_none() || maker != me;
        let mut users = Vec::new();
        for schedule in &self.board.schedules {
            let job = schedule.job.as_ref();
            let runs = job.is_some_and(|job| {
                (agent.is_some() && job.runs_agent() == agent)
                    || (workflow.is_some() && job.workflow == workflow)
            });
            if runs && theirs(schedule.maker) {
                users.push(match schedule.trial {
                    true => "the person's test of it".to_owned(),
                    false => format!("schedule {}", schedule.id),
                });
            }
        }
        for watch in &self.board.watches {
            let runs = match &watch.start.runs {
                Runs::Agent { agent: runs } => Some(*runs) == agent,
                Runs::Workflow { workflow: runs } => Some(*runs) == workflow,
                Runs::Architect { .. } => false,
            };
            if runs && theirs(watch.maker) {
                users.push(format!("the watch \"{}\"", watch.name));
            }
        }
        for card in &self.board.cards {
            let uses = agent.is_some_and(|agent| card.team.library.contains(&agent))
                || (workflow.is_some() && card.team.workflow == workflow);
            if uses
                && card.is_feature()
                && card.archived.is_none()
                && theirs(Some(Maker::Feature(card.id)))
            {
                users.push(format!("the feature \"{}\"", card.title));
            }
        }
        for other in &self.board.workflows {
            let uses = agent.is_some_and(|agent| other.team.library.contains(&agent));
            if uses && theirs(other.maker) {
                users.push(format!("the workflow \"{}\"", other.name));
            }
        }
        if users.is_empty() {
            return Ok(());
        }
        Err(format!(
            "{what} is used by {}, which removing it would change or delete. Removing it is for \
             the person, in the app or by asking in a chat. Nothing was changed.",
            users.join(", ")
        ))
    }

    /// Whether a schedule's agent may do more without asking than the caller may.
    fn beyond(&self, caller: Caller, schedule: &Schedule) -> bool {
        let leave = self.leave_of(caller).reach();
        schedule
            .job
            .as_ref()
            .is_some_and(|job| job.permission_mode.reach() > leave)
    }

    // ---------------------------------------------------------------- what agents run on

    pub(super) fn list_models(&self) -> String {
        let providers: Vec<Value> = self
            .providers
            .iter()
            .map(|provider| {
                let models: Vec<Value> = provider
                    .models
                    .iter()
                    .map(|model| {
                        let mut listed = json!({ "model": model.id, "name": model.label });
                        if model.default {
                            listed["default"] = json!(true);
                        }
                        if let Some(note) = &model.note {
                            listed["note"] = json!(note);
                        }
                        if !model.efforts.is_empty() {
                            listed["efforts"] = json!(model.efforts);
                        }
                        listed
                    })
                    .collect();
                let mut listed = json!({
                    "provider": provider.id,
                    "name": provider.label,
                    "ready": provider.status == ProviderStatus::Ready,
                    "models": models,
                });
                if provider.status != ProviderStatus::Ready
                    && let Some(problem) = &provider.problem
                {
                    listed["problem"] = json!(problem);
                }
                listed
            })
            .collect();
        let mut listed = json!({ "providers": providers });
        let local = self.local_models_listed();
        if !local.is_empty() {
            listed["local_models"] = json!(local);
            listed["how_local_models_are_used"] = json!(LOCAL_MODELS_ARE_USED);
        }
        pretty(&listed)
    }

    /// The models on the person's own computer, as a model planning a team is told of them:
    /// what each is called, how much it can be trusted with, and whether it can be handed a
    /// task as things stand.
    fn local_models_listed(&self) -> Vec<Value> {
        let models = self.local_view().models;
        let listed = models.into_iter().map(|view| {
            let model = &view.model;
            let problem = match (&view.problem, model.enabled) {
                (_, false) => Some("The person has switched it off.".to_owned()),
                (problem, true) => problem.clone(),
            };
            let mut listed = json!({
                "name": model.name,
                "model": model.model,
                "ready": problem.is_none(),
                "strength": model.strength,
                "tasks_at_once": model.at_once.max(1),
                "on_this_computer": view.on_this_computer,
            });
            if !model.tasks.trim().is_empty() {
                listed["the_person_says"] = json!(model.tasks.trim());
            }
            if let Some(problem) = problem {
                listed["problem"] = json!(problem);
            }
            listed
        });
        listed.collect()
    }

    /// What a team is to be led on, given what was named as its provider and its architect's
    /// model: the two as they are kept. A local model is kept as the provider "local" with its
    /// name as the model, whether it was named that way or by its name alone.
    pub(super) fn leads(
        &self,
        provider: &str,
        model: Option<String>,
    ) -> Result<(String, Option<String>), String> {
        let local = provider.eq_ignore_ascii_case(crate::local::PROVIDER);
        if !local && self.cli(provider).is_some() {
            return Ok((provider.to_owned(), model));
        }
        // A local model's name as the provider, and another model besides.
        if let (false, Some(named), Some(asked)) = (
            local,
            self.local_named(Some(provider)).map(|model| model.id),
            model
                .as_deref()
                .map(str::trim)
                .filter(|asked| !asked.is_empty()),
        ) && self.local_named(Some(asked)).map(|model| model.id) != Some(named)
        {
            return Err(format!(
                "\"{provider}\" is a local model, and \"architect_model\" names another, \
                 \"{asked}\". Give the local model that is to lead in one of them."
            ));
        }
        let (on, model) = self.runs_on(Some(provider.to_owned()), model)?;
        Ok((on.unwrap_or_default(), model))
    }

    /// What an agent or a worker is to run on, given what was named as its provider and its
    /// model: the two as they are kept. A local model is kept as the provider "local" with
    /// its name as the model, whether it was named that way or by its name alone.
    fn runs_on(
        &self,
        provider: Option<String>,
        model: Option<String>,
    ) -> Result<(Option<String>, Option<String>), String> {
        let Some(provider) = provider else {
            return Ok((None, model));
        };
        if !provider.eq_ignore_ascii_case(crate::local::PROVIDER) && self.cli(&provider).is_some() {
            return Ok((Some(provider), model));
        }
        let named = match provider.eq_ignore_ascii_case(crate::local::PROVIDER) {
            true => model.as_deref(),
            false => Some(provider.as_str()),
        };
        // Any that is set up will do, ready or not: whether it is there is known when a task
        // is handed over, and said then.
        match (self.local_named(named), named) {
            (Some(found), _) => Ok((
                Some(crate::local::PROVIDER.to_owned()),
                Some(found.name.clone()),
            )),
            (None, _) if !provider.eq_ignore_ascii_case(crate::local::PROVIDER) => self
                .known_provider(&provider)
                .map(|()| (Some(provider), model)),
            (None, named) => {
                let names: Vec<String> = self
                    .board
                    .local
                    .iter()
                    .map(|model| format!("`{}`", model.name))
                    .collect();
                Err(match (names.is_empty(), named) {
                    (true, _) => "No local model is set up in Arbor. The person sets them up \
                                  under Local models; until then, name a provider from \
                                  list_models."
                        .to_owned(),
                    (false, Some(named)) => format!(
                        "There is no local model called \"{named}\". The ones there are: {}.",
                        names.join(", ")
                    ),
                    (false, None) => {
                        format!("Say which local model in \"model\": {}.", names.join(", "))
                    }
                })
            }
        }
    }

    /// What to say of a model, or an effort, that its provider does not list. A name the CLI
    /// accepts can be used without being listed, so it is kept, and the caller is told.
    fn model_note(
        &self,
        provider: &str,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Option<String> {
        let known = self.providers.iter().find(|known| known.id == provider)?;
        let model = model.map(str::trim).filter(|model| !model.is_empty())?;
        if known.models.is_empty() {
            return None;
        }
        let listed = known.models.iter().find(|listed| {
            listed.id.eq_ignore_ascii_case(model) || listed.resolved.as_deref() == Some(model)
        });
        let Some(listed) = listed else {
            // The first few are the ones its picker leads with; list_models has the rest.
            let names: Vec<&str> = known
                .models
                .iter()
                .take(MOST_MODELS_NAMED)
                .map(|listed| listed.id.as_str())
                .collect();
            let more = match known.models.len().saturating_sub(names.len()) {
                0 => String::new(),
                more => format!(", and {more} more"),
            };
            return Some(format!(
                "{} lists no model called \"{model}\" (it lists: {}{more}). It was kept as \
                 given, and works only if the CLI takes it.",
                known.label,
                names.join(", ")
            ));
        };
        let effort = effort.map(str::trim).filter(|effort| !effort.is_empty())?;
        let fits = listed.efforts.is_empty() || listed.efforts.iter().any(|level| level == effort);
        (!fits).then(|| {
            format!(
                "{} takes these effort levels: {}. \"{effort}\" was kept as given.",
                listed.label,
                listed.efforts.join(", ")
            )
        })
    }

    /// The same, of everyone in a team.
    pub(super) fn team_notes(&self, team: &TeamDesign) -> Vec<String> {
        let mut notes: Vec<String> = self
            .model_note(
                &team.provider,
                team.architect_model.as_deref(),
                team.architect_effort.as_deref(),
            )
            .into_iter()
            .collect();
        for worker in &team.workers {
            let on = worker.runs_on.as_deref().unwrap_or(&team.provider);
            notes.extend(self.model_note(on, worker.model.as_deref(), worker.effort.as_deref()));
        }
        notes
    }

    /// Why `provider` cannot be named, if it cannot.
    fn known_provider(&self, provider: &str) -> Result<(), String> {
        if self.provider(provider).is_some() {
            return Ok(());
        }
        let names: Vec<&str> = self
            .providers
            .iter()
            .map(|known| known.id.as_str())
            .collect();
        Err(format!(
            "This copy of Arbor has no provider called \"{provider}\". It has: {}.",
            names.join(", ")
        ))
    }

    // ---------------------------------------------------------------- the library

    /// The library agent a tool was pointed at, by its name or its id.
    pub(super) fn agent_named(&self, named: &Value) -> Result<&LibraryAgent, String> {
        let agents = &self.board.agents;
        let name = named.as_str().map(str::trim);
        let by_name = name.and_then(|name| {
            agents
                .iter()
                .find(|agent| agent.name.eq_ignore_ascii_case(name))
        });
        let found = by_name.or_else(|| id_in(named).and_then(|id| self.board.agent(id)));
        found.ok_or_else(|| {
            if agents.is_empty() {
                return "The library has no agents yet. Put one in with add_agent.".to_owned();
            }
            let names: Vec<&str> = agents.iter().map(|agent| agent.name.as_str()).collect();
            format!(
                "There is no agent called {} in the library. It has: {}.",
                name.map_or_else(|| named.to_string(), |name| format!("\"{name}\"")),
                names.join(", ")
            )
        })
    }

    fn agent_view(&self, agent: &LibraryAgent) -> Value {
        let schedules: Vec<String> = self
            .board
            .schedules
            .iter()
            .filter(|schedule| {
                schedule.job.as_ref().and_then(AgentJob::runs_agent) == Some(agent.id)
            })
            .map(|schedule| schedule.id.to_string())
            .collect();
        let mut view = json!({
            "agent": agent.id.to_string(),
            "name": agent.name,
            "description": agent.description,
            "instructions": agent.instructions,
            "provider": agent.provider,
            "model": agent.model,
            "effort": agent.effort,
            "place": agent.place,
            "every_feature": agent.every_feature,
        });
        if !schedules.is_empty() {
            view["run_by_schedules"] = json!(schedules);
        }
        view
    }

    fn list_agents(&self) -> String {
        if self.board.agents.is_empty() {
            return "The library has no agents yet. Put one in with add_agent.".to_owned();
        }
        let agents: Vec<Value> = self
            .board
            .agents
            .iter()
            .map(|agent| self.agent_view(agent))
            .collect();
        pretty(&json!(agents))
    }

    fn add_agent(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let given = |name: &str| filled(arguments, name).map(str::to_owned);
        let draft = AgentDraft {
            name: text(arguments, "name").unwrap_or_default().to_owned(),
            description: text(arguments, "description")
                .unwrap_or_default()
                .to_owned(),
            instructions: text(arguments, "instructions")
                .unwrap_or_default()
                .to_owned(),
            provider: given("provider"),
            model: given("model"),
            effort: given("effort"),
            place: place_in(arguments)?.unwrap_or_default(),
            every_feature: arguments["every_feature"].as_bool().unwrap_or(false),
        };
        if draft.provider.is_none() && (draft.model.is_some() || draft.effort.is_some()) {
            return Err(MODEL_NEEDS_PROVIDER.to_owned());
        }
        let mut draft = draft;
        (draft.provider, draft.model) = self.runs_on(draft.provider.take(), draft.model.take())?;
        let note = draft.provider.as_deref().and_then(|provider| {
            self.model_note(provider, draft.model.as_deref(), draft.effort.as_deref())
        });
        let name = draft.name.trim().to_owned();
        let draft_on_local = draft.provider.as_deref() == Some(crate::local::PROVIDER);
        let id = self.save_agent(None, draft)?;
        let by = self.maker_of(caller);
        if let Some(made) = self.board.agents.iter_mut().find(|agent| agent.id == id) {
            made.maker = by;
        }
        let mut said = format!(
            "Added to the library as agent {id}, \"{name}\". Name it under \"agents\" in \
             add_feature or add_workflow to put it in a team, or give it a task on a timer \
             with add_schedule."
        );
        if draft_on_local {
            said.push_str(
                " It runs on a local model, which Arbor runs itself: its architect hands it \
                 tasks through Arbor, and what it does costs none of the person's subscription.",
            );
        }
        if let Some(note) = note {
            said.push_str(&format!("\n\nNote: {note}"));
        }
        Ok(said)
    }

    fn update_agent(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let was = self.agent_named(&arguments["agent"])?.clone();
        self.may_change(
            caller,
            &format!("The agent \"{}\"", was.name),
            was.maker,
            None,
        )?;
        let parts = [
            "name",
            "description",
            "instructions",
            "provider",
            "model",
            "effort",
            "place",
            "every_feature",
        ];
        if !any_given(arguments, &parts) {
            return Err(
                "Say what to change: its name, description, instructions, provider, model, \
                 effort, place or every_feature."
                    .to_owned(),
            );
        }
        // What a schedule's agent is told is what it does with that schedule's leave, so a
        // schedule that reaches further than the caller is held once its agent is changed. A
        // test of a workflow runs only when the person asks, with the leave they give it then.
        let wider: Vec<u64> = self
            .board
            .schedules
            .iter()
            .filter(|schedule| !schedule.trial)
            .filter(|schedule| self.runs_agent(schedule, was.id) && self.beyond(caller, schedule))
            .map(|schedule| schedule.id)
            .collect();
        let provider = choice(arguments, "provider", was.provider.clone());
        // A model's name belongs to the CLI it was chosen for, and does not go with the agent
        // to another.
        let moved = match (&was.provider, &provider) {
            (Some(was), Some(now)) => !self.same_kind(was, now),
            _ => false,
        };
        let kept = |name: &str, was: &Option<String>| match moved {
            true => filled(arguments, name).map(str::to_owned),
            false => choice(arguments, name, was.clone()),
        };
        let draft = AgentDraft {
            name: text(arguments, "name").unwrap_or(&was.name).to_owned(),
            description: text(arguments, "description")
                .unwrap_or(&was.description)
                .to_owned(),
            instructions: text(arguments, "instructions")
                .unwrap_or(&was.instructions)
                .to_owned(),
            model: kept("model", &was.model),
            effort: kept("effort", &was.effort),
            provider,
            place: place_in(arguments)?.unwrap_or(was.place),
            every_feature: arguments["every_feature"]
                .as_bool()
                .unwrap_or(was.every_feature),
        };
        let named = filled(arguments, "model").or(filled(arguments, "effort"));
        if draft.provider.is_none() && named.is_some() {
            return Err(MODEL_NEEDS_PROVIDER.to_owned());
        }
        let mut draft = draft;
        (draft.provider, draft.model) = self.runs_on(draft.provider.take(), draft.model.take())?;
        let note = draft.provider.as_deref().and_then(|provider| {
            self.model_note(provider, draft.model.as_deref(), draft.effort.as_deref())
        });
        let dropped = moved && was.model.is_some() && draft.model.is_none();
        // Its name, its place and what it is said to be for change nothing a schedule's run
        // does; what it is told and what it runs on do.
        let does_otherwise = draft.instructions.trim() != was.instructions.trim()
            || draft.provider != was.provider
            || draft.model != was.model
            || draft.effort != was.effort;
        self.save_agent(Some(was.id), draft)?;
        let held = match does_otherwise {
            true => {
                let what = format!("The agent \"{}\"", was.name);
                self.hold_watches(caller, &what, Some(was.id), None);
                self.hold_schedules(caller, &what, &wider)
            }
            false => 0,
        };
        let mut said = "Changed. A team already at work has the agent as it was when the team \
                        started; whatever starts from here on has it as it is now."
            .to_owned();
        if !wider.is_empty() && does_otherwise {
            said.push_str(&format!(
                "\n\nNote: {} runs this agent with leave to do more without asking than you \
                 have yourself, so {} until the person has seen the change and switches it on, \
                 under Schedules. Tell them so.",
                match wider.len() {
                    1 => "a schedule".to_owned(),
                    many => format!("{many} schedules"),
                },
                match (wider.len(), held) {
                    (1, 0) => "it stays switched off",
                    (_, 0) => "they stay switched off",
                    (1, _) => "it is switched off",
                    _ => "they are switched off",
                }
            ));
        }
        if dropped {
            said.push_str(
                "\n\nNote: its model was a name of the provider it ran on before, so it now \
                 runs on its new provider's usual model. Give \"model\" to choose one.",
            );
        }
        if let Some(note) = note {
            said.push_str(&format!("\n\nNote: {note}"));
        }
        Ok(said)
    }

    /// Whether `schedule` runs the library agent `agent`: alone, or in the team of the
    /// workflow it runs.
    fn runs_agent(&self, schedule: &Schedule, agent: u64) -> bool {
        let Some(job) = &schedule.job else {
            return false;
        };
        match job.workflow {
            Some(workflow) => self
                .board
                .workflow(workflow)
                .is_some_and(|workflow| workflow.team.library.contains(&agent)),
            None => job.agent == agent,
        }
    }

    /// Switch off the schedules in `wider`, which run `what` (an agent or a workflow, as it
    /// is called at the start of a sentence) that the caller has just changed and which reach
    /// further than the caller does, and tell the person, who alone can switch them on again.
    /// Says how many were on.
    fn hold_schedules(&mut self, caller: Caller, what: &str, wider: &[u64]) -> usize {
        if wider.is_empty() {
            return 0;
        }
        let mut held = 0;
        for id in wider {
            let Some(schedule) = self.board.schedule_mut(*id) else {
                continue;
            };
            if schedule.enabled {
                schedule.enabled = false;
                held += 1;
                self.refresh_due(*id);
            }
        }
        if held > 0 {
            self.board_dirty = true;
            self.schedules_dirty = true;
        }
        let who = self.who_is(caller);
        self.notify(
            NoticeLevel::Info,
            &match held {
                0 => format!(
                    "{what} was changed by {who}. A schedule that is switched off runs it with \
                     leave to do more without asking than {who} has, so look at the change \
                     before you switch it on, under Schedules."
                ),
                _ => format!(
                    "{what} was changed by {who}. A schedule runs it with leave to do more \
                     without asking than {who} has, so it is switched off until you have \
                     looked at the change and switch it on, under Schedules."
                ),
            },
        );
        held
    }

    fn remove_agent(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let agent = self.agent_named(&arguments["agent"])?;
        let what = format!("The agent \"{}\"", agent.name);
        self.may_change(caller, &what, agent.maker, None)?;
        self.may_remove(caller, &what, Some(agent.id), None)?;
        let (id, name) = (agent.id, agent.name.clone());
        let ran =
            |schedule: &&Schedule| schedule.job.as_ref().and_then(AgentJob::runs_agent) == Some(id);
        let schedules = self.board.schedules.iter().filter(ran).count();
        self.delete_agent(id);
        Ok(format!(
            "Removed \"{name}\" from the library, and from the teams and workflows that used \
             it.{}",
            match schedules {
                0 => String::new(),
                1 => " The schedule that ran it went with it.".to_owned(),
                n => format!(" The {n} schedules that ran it went with it."),
            }
        ))
    }

    // ---------------------------------------------------------------- workflows

    /// The workflow a tool was pointed at, by its name or its id.
    pub(super) fn workflow_named(&self, named: &Value) -> Result<&Workflow, String> {
        let workflows = &self.board.workflows;
        let name = named.as_str().map(str::trim);
        let found = name
            .and_then(|name| workflow::named(workflows, name))
            .or_else(|| id_in(named).and_then(|id| self.board.workflow(id)));
        found.ok_or_else(|| {
            if workflows.is_empty() {
                return "The person keeps no workflows yet. Lay one out with add_workflow."
                    .to_owned();
            }
            let names: Vec<String> = workflows
                .iter()
                .map(|workflow| format!("\"{}\"", workflow.name))
                .collect();
            format!(
                "There is no workflow called {}. There are: {}.",
                name.map_or_else(|| named.to_string(), |name| format!("\"{name}\"")),
                names.join(", ")
            )
        })
    }

    fn workflow_view(&self, workflow: &Workflow) -> Value {
        let team = &workflow.team;
        let stages: Vec<Value> = team
            .stages
            .iter()
            .map(|stage| {
                let mut view = json!({ "name": stage.name, "workers": stage.workers });
                if let Some(back) = stage.back_to.and_then(|back| team.stages.get(back)) {
                    view["back_to"] = json!(back.name);
                    view["max_rounds"] = json!(stage.max_rounds);
                }
                view
            })
            .collect();
        let agents: Vec<&str> = library::used(team, &self.board.agents)
            .into_iter()
            .map(|agent| agent.name.as_str())
            .collect();
        json!({
            "workflow": workflow.id.to_string(),
            "name": workflow.name,
            "description": workflow.description,
            "provider": team.provider,
            "architect_model": team.architect_model,
            "architect_effort": team.architect_effort,
            "architect_instructions": team.architect_instructions,
            "workers": team.workers,
            "agents": agents,
            "stages": stages,
        })
    }

    fn list_workflows(&self) -> String {
        if self.board.workflows.is_empty() {
            return "The person keeps no workflows yet. Lay one out with add_workflow.".to_owned();
        }
        let workflows: Vec<Value> = self
            .board
            .workflows
            .iter()
            .map(|workflow| self.workflow_view(workflow))
            .collect();
        pretty(&json!(workflows))
    }

    /// The workers in `given`, if it lists any.
    pub(super) fn workers_in(&self, given: &Value) -> Result<Option<Vec<Role>>, String> {
        let list = match given {
            Value::Null => return Ok(None),
            Value::Array(list) => list,
            _ => return Err("\"workers\" is a list of workers.".to_owned()),
        };
        let mut workers = Vec::new();
        for worker in list {
            let given = |name: &str| filled(worker, name).map(str::to_owned);
            let (runs_on, model) = self.runs_on(given("runs_on"), given("model"))?;
            workers.push(Role {
                name: text(worker, "name").unwrap_or_default().to_owned(),
                description: text(worker, "description").unwrap_or_default().to_owned(),
                instructions: text(worker, "instructions").unwrap_or_default().to_owned(),
                model,
                effort: given("effort"),
                runs_on,
            });
        }
        Ok(Some(workers))
    }

    /// The library agents named in `given`, by id and each once, if it names any.
    fn agents_in(&self, given: &Value) -> Result<Option<Vec<u64>>, String> {
        let list = match given {
            Value::Null => return Ok(None),
            Value::Array(list) => list,
            _ => return Err("\"agents\" is a list of names from the library.".to_owned()),
        };
        let mut agents = Vec::new();
        for named in list {
            let id = self.agent_named(named)?.id;
            if !agents.contains(&id) {
                agents.push(id);
            }
        }
        Ok(Some(agents))
    }

    /// Have each stage of `team` name its workers as the team does, whatever capitals the
    /// caller gave them: a stage finds a worker by its exact name.
    pub(super) fn settle_stage_names(&self, team: &mut TeamDesign) {
        let mut names: Vec<String> = team
            .workers
            .iter()
            .map(|worker| worker.name.clone())
            .collect();
        let used = library::used(team, &self.board.agents);
        names.extend(used.into_iter().map(|agent| agent.name.clone()));
        for stage in &mut team.stages {
            for worker in &mut stage.workers {
                let exact = names.iter().find(|name| name.eq_ignore_ascii_case(worker));
                if let Some(exact) = exact {
                    worker.clone_from(exact);
                }
            }
        }
    }

    fn add_workflow(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let given = |name: &str| filled(arguments, name).map(str::to_owned);
        let mut architect_model = given("architect_model");
        let provider = match given("provider") {
            Some(provider) => {
                let (provider, model) = self.leads(&provider, architect_model)?;
                architect_model = model;
                provider
            }
            // The caller's own, whose model names it knows.
            None => match self.board.card(caller.card) {
                Some(card) => card.team.provider.clone(),
                None => self
                    .providers
                    .first()
                    .map(|first| first.id.clone())
                    .unwrap_or_default(),
            },
        };
        let mut team = TeamDesign {
            provider,
            architect_model,
            architect_effort: given("architect_effort"),
            architect_instructions: given("architect_instructions"),
            workers: self.workers_in(&arguments["workers"])?.unwrap_or_default(),
            stages: stages_in(&arguments["stages"], &[])?.unwrap_or_default(),
            library: self.agents_in(&arguments["agents"])?.unwrap_or_default(),
            ..TeamDesign::default()
        };
        self.settle_stage_names(&mut team);
        let notes = self.team_notes(&team);
        let name = text(arguments, "name").unwrap_or_default().to_owned();
        let draft = WorkflowDraft {
            name: name.clone(),
            description: text(arguments, "description")
                .unwrap_or_default()
                .to_owned(),
            team,
        };
        let id = self.save_workflow(None, draft)?;
        let by = self.maker_of(caller);
        if let Some(made) = self.board.workflows.iter_mut().find(|made| made.id == id) {
            made.maker = by;
        }
        let mut said = format!(
            "Kept as workflow {id}, \"{name}\". A feature follows it when it is named under \
             \"workflow\" in add_feature, or when the person picks it. Features already made \
             are not changed by it."
        );
        for note in notes {
            said.push_str(&format!("\n\nNote: {note}"));
        }
        Ok(said)
    }

    fn update_workflow(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let was = self.workflow_named(&arguments["workflow"])?.clone();
        self.may_change(
            caller,
            &format!("The workflow \"{}\"", was.name),
            was.maker,
            None,
        )?;
        // What a workflow lays out is what a schedule's team does with that schedule's leave,
        // so a schedule that reaches further than the caller is held once it is changed. A
        // test of it runs only when the person asks, with the leave they give it then.
        let wider: Vec<u64> = self
            .board
            .schedules
            .iter()
            .filter(|schedule| {
                !schedule.trial
                    && schedule.job.as_ref().and_then(|job| job.workflow) == Some(was.id)
                    && self.beyond(caller, schedule)
            })
            .map(|schedule| schedule.id)
            .collect();
        let parts = [
            "name",
            "description",
            "provider",
            "architect_model",
            "architect_effort",
            "architect_instructions",
            "workers",
            "agents",
            "stages",
        ];
        if !any_given(arguments, &parts) {
            return Err(
                "Say what to change: its name, description, provider, architect, workers, \
                 agents or stages."
                    .to_owned(),
            );
        }
        let mut team = was.team.clone();
        if let Some(provider) = filled(arguments, "provider") {
            let asked = filled(arguments, "architect_model").map(str::to_owned);
            let (provider, model) = self.leads(provider, asked)?;
            team.provider = provider;
            if model.is_some() {
                team.architect_model = model;
            }
        }
        team.architect_model = choice(arguments, "architect_model", team.architect_model);
        // A local model that leads is kept by its name in Arbor, and has to be one there is.
        if team.provider == crate::local::PROVIDER && team.architect_model.is_some() {
            team.architect_model = self.leads(&team.provider, team.architect_model.take())?.1;
        }
        team.architect_effort = choice(arguments, "architect_effort", team.architect_effort);
        team.architect_instructions = choice(
            arguments,
            "architect_instructions",
            team.architect_instructions,
        );
        if let Some(workers) = self.workers_in(&arguments["workers"])? {
            team.workers = workers;
        }
        if let Some(agents) = self.agents_in(&arguments["agents"])? {
            team.library = agents;
        }
        if let Some(stages) = stages_in(&arguments["stages"], &was.team.stages)? {
            team.stages = stages;
        }
        self.settle_stage_names(&mut team);
        let notes = self.team_notes(&team);
        let draft = WorkflowDraft {
            name: text(arguments, "name").unwrap_or(&was.name).to_owned(),
            description: text(arguments, "description")
                .unwrap_or(&was.description)
                .to_owned(),
            team,
        };
        // Its name and what it is said to be for change nothing a schedule's run does.
        let does_otherwise = draft.team != was.team;
        self.save_workflow(Some(was.id), draft)?;
        let held = match does_otherwise {
            true => {
                let what = format!("The workflow \"{}\"", was.name);
                self.hold_watches(caller, &what, None, Some(was.id));
                self.hold_schedules(caller, &what, &wider)
            }
            false => 0,
        };
        let mut said = "Changed. Features made from here on are laid out by it as it is now; \
                        the ones already made keep the team they have."
            .to_owned();
        if !wider.is_empty() && does_otherwise {
            said.push_str(&format!(
                "\n\nNote: {} runs this workflow with leave to do more without asking than you \
                 have yourself, so {} until the person has seen the change and switches it on, \
                 under Schedules. Tell them so.",
                match wider.len() {
                    1 => "a schedule".to_owned(),
                    many => format!("{many} schedules"),
                },
                match (wider.len(), held) {
                    (1, 0) => "it stays switched off",
                    (_, 0) => "they stay switched off",
                    (1, _) => "it is switched off",
                    _ => "they are switched off",
                }
            ));
        }
        for note in notes {
            said.push_str(&format!("\n\nNote: {note}"));
        }
        Ok(said)
    }

    fn remove_workflow(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let workflow = self.workflow_named(&arguments["workflow"])?;
        let what = format!("The workflow \"{}\"", workflow.name);
        self.may_change(caller, &what, workflow.maker, None)?;
        self.may_remove(caller, &what, None, Some(workflow.id))?;
        let (id, name) = (workflow.id, workflow.name.clone());
        let ran = |schedule: &&Schedule| {
            !schedule.trial && schedule.job.as_ref().and_then(|job| job.workflow) == Some(id)
        };
        let schedules = self.board.schedules.iter().filter(ran).count();
        self.delete_workflow(id);
        Ok(format!(
            "Removed the workflow \"{name}\". The features laid out by it keep their teams.{}",
            match schedules {
                0 => "",
                1 => " The schedule that ran it was deleted with it.",
                _ => " The schedules that ran it were deleted with it.",
            }
        ))
    }

    // ---------------------------------------------------------------- schedules

    /// The schedule a tool was pointed at by its `schedule` argument. A test of a workflow is
    /// the person's own, and no schedule here.
    fn schedule_named(&self, arguments: &Value) -> Result<&Schedule, String> {
        id_in(&arguments["schedule"])
            .and_then(|id| {
                self.board
                    .schedules
                    .iter()
                    .find(|schedule| schedule.id == id && !schedule.trial)
            })
            .ok_or_else(|| {
                "There is no schedule with that id. Call list_schedules for the ones there are."
                    .to_owned()
            })
    }

    /// A run as a model is told of it: with `full`, the whole report and every step.
    fn run_view(run: &ScheduleRun, full: bool) -> Value {
        let mut view = json!({ "at": at(run.at_ms), "went_well": run.delivered, "note": run.note });
        if let Some(took) = run.took_ms {
            view["took_seconds"] = json!(took / 1000);
        }
        if let Some(report) = &run.report {
            view["report"] = json!(match full {
                true => report.clone(),
                false => schedule::shortened(report, MOST_OF_A_LISTED_REPORT),
            });
        }
        if full && !run.steps.is_empty() {
            view["steps"] = json!(run.steps);
        }
        // Its whole conversation, notes and changes, for get_feature.
        if let Some(card) = run.card {
            view["feature"] = json!(card.to_string());
        }
        view
    }

    fn schedule_view(&self, schedule: &Schedule, full: bool) -> Value {
        let mut view = json!({
            "schedule": schedule.id.to_string(),
            "cron": schedule.cron,
            "when": schedule::describe(&schedule.cron).unwrap_or_default(),
            "enabled": schedule.enabled,
            "task": schedule.question,
        });
        match (&schedule.job, schedule.card) {
            (Some(job), _) => {
                match job.workflow {
                    Some(workflow) => {
                        let workflow = self.board.workflow(workflow).map(|w| w.name.clone());
                        view["runs_workflow"] = json!(workflow);
                    }
                    None => {
                        let agent = self.board.agent(job.agent).map(|agent| agent.name.clone());
                        view["runs_agent"] = json!(agent);
                    }
                }
                view["folder"] = json!(job.cwd);
                view["permissions"] = json!(job.permission_mode);
            }
            (None, card) => {
                let title = card
                    .and_then(|card| self.board.card(card))
                    .map(|card| card.title.clone());
                view["asks_feature"] = json!(card.map(|card| card.to_string()));
                view["feature_title"] = json!(title);
            }
        }
        if let Some(by) = &schedule.made_by {
            view["set_up_by"] = json!(by);
        }
        if let Some(next) = self.due.get(&schedule.id) {
            view["next"] = json!(at(*next));
        }
        if let Some(running) = self.running_job(schedule.id) {
            view["at_work"] = json!({ "since": at(running.since_ms), "doing": running.doing });
            if let Some(card) = running.card {
                view["at_work"]["feature"] = json!(card.to_string());
            }
        }
        if let Some(last) = &schedule.last_run {
            view["last_run"] = Self::run_view(last, full);
        }
        if full && !schedule.earlier_runs.is_empty() {
            // The latest first, as the last run is.
            let earlier = schedule.earlier_runs.iter().rev();
            view["earlier_runs"] = earlier.map(|run| Self::run_view(run, false)).collect();
        }
        view
    }

    fn list_schedules(&self) -> String {
        let schedules: Vec<Value> = self
            .board
            .schedules
            .iter()
            .filter(|schedule| !schedule.trial)
            .map(|schedule| self.schedule_view(schedule, false))
            .collect();
        if schedules.is_empty() {
            return "Nothing is scheduled. Set something up with add_schedule.".to_owned();
        }
        pretty(&json!(schedules))
    }

    fn add_schedule(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let task = text(arguments, "task").unwrap_or_default().to_owned();
        let cron = text(arguments, "cron").unwrap_or_default().to_owned();
        let (agent, feature) = (&arguments["agent"], &arguments["feature"]);
        let team = &arguments["workflow"];
        let leave = self.leave_of(caller);
        let job = match (agent.is_null() && team.is_null(), feature.is_null()) {
            (false, true) if !agent.is_null() && !team.is_null() => {
                return Err(
                    "Give \"workflow\" to run its whole team, or \"agent\" to run one agent \
                     alone: not both."
                        .to_owned(),
                );
            }
            (false, true) => {
                let (agent, workflow) = match team.is_null() {
                    true => (self.agent_named(agent)?.id, None),
                    false => (0, Some(self.workflow_named(team)?.id)),
                };
                let permission_mode = match &arguments["permissions"] {
                    Value::Null => leave,
                    given => {
                        serde_json::from_value(given.clone()).map_err(|_| PERMISSIONS.to_owned())?
                    }
                };
                let from = self.board.card(caller.card);
                let cwd = match (filled(arguments, "folder"), from) {
                    (Some(folder), _) => folder.to_owned(),
                    (None, Some(from)) => from.cwd.clone(),
                    (None, None) => self.config.default_cwd.clone(),
                };
                // A feature's agents work in a copy of the project that does not outlast
                // the feature, and name it when asked for a folder.
                let copy = from.and_then(|from| Some((from, from.copy.as_ref()?)));
                if let Some((from, copy)) = copy
                    && Path::new(&cwd).starts_with(&copy.root)
                {
                    return Err(format!(
                        "{cwd} is in the copy of the project made for your feature, which is \
                         taken away when the feature is done. Give the project's own folder: \
                         {}.",
                        from.cwd
                    ));
                }
                Some(AgentJob {
                    agent,
                    workflow,
                    cwd,
                    permission_mode,
                })
            }
            (true, false) => None,
            _ => {
                return Err(
                    "Say what the schedule does, one of the three: \"workflow\" to run a \
                     workflow's whole team on the task, \"agent\" to run one agent from the \
                     library on it, or \"feature\" to put the task to that feature's session \
                     as a question."
                        .to_owned(),
                );
            }
        };
        let card = match &job {
            Some(_) => None,
            None => Some(
                id_in(feature)
                    .filter(|id| self.board.card(*id).is_some_and(|card| card.is_feature()))
                    .ok_or_else(|| {
                        "There is no feature with that id. Call list_features for the ones \
                         there are."
                            .to_owned()
                    })?,
            ),
        };
        // Asked to do more than its maker may: that is for the person to say yes to.
        let held = job
            .as_ref()
            .filter(|job| job.permission_mode.reach() > leave.reach());
        let held = held.map(|job| job.permission_mode);
        let who = self.who_is(caller);
        let by = self.maker_of(caller);
        let id = self.create_schedule(ScheduleDraft {
            card,
            question: task,
            cron,
            job,
        })?;
        let Some(made) = self.board.schedule_mut(id) else {
            return Err("It could not be kept.".to_owned());
        };
        made.made_by = Some(who.clone());
        made.maker = by;
        made.enabled = held.is_none();
        let made = made.clone();
        self.refresh_due(id);
        let when = schedule::describe(&made.cron).unwrap_or_else(|_| made.cron.clone());
        let when = when.trim_end_matches('.');
        if let Some(asked) = held {
            self.notify(
                NoticeLevel::Info,
                &format!(
                    "A schedule was set up by {who} that lets its agent do more without asking \
                     than its maker may. It is switched off until you switch it on, under \
                     Schedules."
                ),
            );
            return Ok(format!(
                "Made as schedule {id} ({when}), switched off. It lets its agent do more \
                 without asking ({}) than you may yourself ({}), so it does not run until the \
                 person switches it on, under Schedules. Tell them so.",
                json!(asked).as_str().unwrap_or_default(),
                json!(leave).as_str().unwrap_or_default()
            ));
        }
        let next = self.due.get(&id).map(|next| at(*next)).unwrap_or_default();
        Ok(match &made.job {
            Some(job) => format!(
                "Made as schedule {id}: {when}, next at {next}. Each time, {} afresh in {} \
                 and may do without asking what \"{}\" allows; anything else it asks for is \
                 refused, as nobody is there to ask. Read what it reports with get_schedule{}.",
                match job.workflow {
                    Some(_) => "the workflow's team starts",
                    None => "the agent starts",
                },
                job.cwd,
                json!(job.permission_mode).as_str().unwrap_or_default(),
                // A chat starts no agents: the person runs it, under Schedules.
                match caller.chat {
                    true => "",
                    false => ", or try it now with run_schedule",
                }
            ),
            None => format!(
                "Made as schedule {id}: {when}, next at {next}. Each time, the question is \
                 put to that feature's session, which is told it comes from a timer you set \
                 up and not from the person."
            ),
        })
    }

    fn update_schedule(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let was = self.schedule_named(arguments)?.clone();
        let what = format!("Schedule {}", was.id);
        self.may_change(caller, &what, was.maker, was.made_by.as_deref())?;
        let (cron, task) = (filled(arguments, "cron"), filled(arguments, "task"));
        let enabled = arguments["enabled"].as_bool();
        if cron.is_none() && task.is_none() && enabled.is_none() {
            return Err("Say what to change: its cron, its task, or enabled.".to_owned());
        }
        if self.beyond(caller, &was) && (cron.is_some() || task.is_some() || enabled == Some(true))
        {
            return Err(
                "Its agent may do more without asking than you may yourself, so only the \
                 person can change it or switch it on. You can switch it off."
                    .to_owned(),
            );
        }
        if let Some(problem) = cron.and_then(schedule::problem) {
            return Err(problem);
        }
        let who = self.who_is(caller);
        let Some(saved) = self.board.schedule_mut(was.id) else {
            return Err("That schedule no longer exists.".to_owned());
        };
        if let Some(cron) = cron {
            saved.cron = cron.to_owned();
        }
        if let Some(task) = task.filter(|task| *task != saved.question) {
            saved.question = task.to_owned();
            // The words are the caller's now, whoever made the schedule.
            saved.made_by = Some(who);
        }
        if let Some(enabled) = enabled {
            saved.enabled = enabled;
        }
        let on = saved.enabled;
        self.refresh_due(was.id);
        self.board_dirty = true;
        self.schedules_dirty = true;
        Ok(match self.due.get(&was.id) {
            Some(next) if on => format!("Changed. It next comes due at {}.", at(*next)),
            _ => "Changed. It is switched off, and does not come due.".to_owned(),
        })
    }

    fn remove_schedule(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let schedule = self.schedule_named(arguments)?;
        let id = schedule.id;
        let what = format!("Schedule {id}");
        self.may_change(caller, &what, schedule.maker, schedule.made_by.as_deref())?;
        let at_work = self.running_job(id).is_some();
        if self.board.remove_schedule(id) {
            // An agent it was running stops with it.
            self.forget_schedules_gone();
            self.board_dirty = true;
        }
        Ok(match at_work {
            true => "Deleted, and the agent it was running was stopped.".to_owned(),
            false => "Deleted.".to_owned(),
        })
    }

    fn run_schedule(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let schedule = self.schedule_named(arguments)?.clone();
        let id = schedule.id;
        if self.beyond(caller, &schedule) {
            return Err(
                "Its agent may do more without asking than you may yourself, so only the \
                 person or its own timer can run it."
                    .to_owned(),
            );
        }
        if self.running_job(id).is_some() {
            return Ok(
                "Its agent is still at work from the last time. Read how far it is with \
                 get_schedule."
                    .to_owned(),
            );
        }
        self.fire(id, true);
        let note = self
            .board
            .schedules
            .iter()
            .find(|saved| saved.id == id)
            .and_then(|saved| saved.last_run.as_ref())
            .map(|run| (run.delivered, run.note.clone()));
        if schedule.job.is_some() {
            return match self.running_job(id) {
                Some(_) => Ok(
                    "Its agent has started on the task. That can take minutes: read what it \
                     reports with get_schedule once it is done."
                        .to_owned(),
                ),
                None => {
                    Err(note
                        .map_or_else(|| "It could not be started.".to_owned(), |(_, note)| note))
                }
            };
        }
        match note {
            Some((true, note)) => Ok(format!(
                "{note} Any answer is in that feature's own conversation, which ask_session \
                 can be asked about."
            )),
            Some((false, note)) => Err(note),
            None => Err("It could not be asked.".to_owned()),
        }
    }
}
