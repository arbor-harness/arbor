//! Having the architect propose its own team, for a feature that is still being described.
//!
//! The architect is asked once, in a mode where it can change nothing, and answers with the
//! workers it wants and the order they should work in. What it says is a suggestion to the
//! person, who may change it before anything starts, so it is read forgivingly: whatever in it
//! cannot be used is left out rather than the whole of it refused.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::{ModelChoice, Role, Stage};
use crate::library::{self, LibraryAgent, Place};

/// More workers than this is a suggestion gone wrong, not a team.
const MOST_WORKERS: usize = 8;
/// The most times a suggested stage may send the work back.
const MOST_ROUNDS: u32 = 9;

/// A team as the architect proposed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suggestion {
    /// Why this team, in the architect's words to the person.
    pub reasoning: String,
    /// With none, the architect would rather do the work alone.
    pub workers: Vec<Role>,
    pub stages: Vec<Stage>,
    /// The agents from the person's library it wants as well, by their ids.
    pub library: Vec<u64>,
}

/// What the architect is asked. `models` are the ones it may give its workers. `library` is
/// what the person has already set up for it to use instead of proposing the like again.
/// `local` is what it is told of the models on the person's own computer, when there are any
/// to leave the small tasks to: see [`crate::local::for_a_team`].
pub fn prompt(
    description: &str,
    models: &[ModelChoice],
    library: &[LibraryAgent],
    local: Option<&str>,
) -> String {
    let mut offered = String::new();
    for model in models {
        offered.push_str(&format!("- \"{}\": {}.", model.id, model.label));
        if let Some(note) = model.note.as_deref().map(str::trim) {
            let note = note.trim_end_matches('.');
            if !note.is_empty() {
                offered.push_str(&format!(" {note}."));
            }
        }
        if !model.efforts.is_empty() {
            offered.push_str(&format!(" Effort levels: {}.", model.efforts.join(", ")));
        }
        offered.push('\n');
    }
    let models = if offered.is_empty() {
        "Leave every worker's \"model\" and \"effort\" null: the person will choose them.\n"
            .to_owned()
    } else {
        format!(
            "The models you can give a worker, by the name to use for each:\n{offered}A null \
             \"model\" gives the worker the model you run on yourself. Give narrow or read-only \
             work, such as finding things out or checking a small change, a cheaper and faster \
             model, and keep the most capable ones for work where a mistake is costly. \
             \"effort\" is one of that model's effort levels, or null for its usual one.\n"
        )
    };
    let library = library::for_a_team(library)
        .map(|told| format!("{told}\n"))
        .unwrap_or_default();
    // Only asked for where there is a library to name agents from.
    let wanted = if library.is_empty() {
        ""
    } else {
        ",\n  \"library\": [\"the-name-of-a-library-agent\"]"
    };
    let local = local
        .map(|local| format!("{local}\n\n"))
        .unwrap_or_default();
    format!(
        "You are going to lead the work on a feature in this folder as its architect: you plan \
         it, hand tasks to workers, check what comes back, and talk to the person. Before any of \
         that, the person wants you to propose the team you would like to have. Do not start on \
         the feature itself.\n\n\
         The feature, in the person's words:\n<feature>\n{description}\n</feature>\n\n\
         Look at the folder only as far as you need to judge how large the work is and what \
         kinds of work it involves. Change nothing.\n\n\
         A worker is a sub-agent you delegate to by name. Each has a description, which is what \
         you will read to decide when to use it, and standing instructions of its own, written \
         to the worker as \"you\". Shape the workers to this feature and this codebase, not a \
         team that would suit any feature. Propose as few as the work needs, and none at all if \
         you would do it better alone, as with a small change in one place.\n\n\
         {models}\n\
         {library}\
         {local}\
         Stages are the order the team works in. The workers of a stage work side by side, and \
         the stages follow one another. A worker belongs to at most one stage. A stage with no \
         workers is one you do yourself. A stage that checks the work can send it back to an \
         earlier stage while it finds problems: name that stage in \"back_to\", and say in \
         \"max_rounds\" how many times it may. Leave \"stages\" empty to decide the order as \
         you go.\n\n\
         Reply with one JSON object and nothing else: no plan, and no text before or after it.\n\
         {{\n  \
           \"reasoning\": \"Two or three sentences to the person: why this team for this feature.\",\n  \
           \"workers\": [\n    \
             {{ \"name\": \"letters-digits-and-dashes\", \"description\": \"When to use it.\", \
         \"instructions\": \"Its standing instructions.\", \"model\": null, \"effort\": null }}\n  \
           ],\n  \
           \"stages\": [\n    \
             {{ \"name\": \"Build\", \"workers\": [\"a-worker-name\"], \"back_to\": null, \
         \"max_rounds\": 3 }}\n  \
           ]{wanted}\n\
         }}"
    )
}

/// The reply as the architect wrote it, before anything in it has been checked.
#[derive(Debug, Deserialize)]
struct Reply {
    #[serde(default)]
    reasoning: Value,
    workers: Vec<Value>,
    #[serde(default)]
    stages: Vec<Value>,
    #[serde(default)]
    library: Vec<Value>,
}

/// Make a team out of what the architect replied. Models and effort levels the provider does
/// not offer are left for the person to choose, and anything else that could not be used as
/// it stands is dropped. `library` is what the architect could name agents from. `Err` says why
/// there is no suggestion at all.
pub fn read(
    reply: &str,
    models: &[ModelChoice],
    library: &[LibraryAgent],
) -> Result<Suggestion, String> {
    let Some(reply) = find_reply(reply) else {
        return Err("The architect did not answer with a team. Ask it again.".to_owned());
    };
    let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_owned();

    // The library agents it named, each once.
    let in_library = |called: &str| {
        library
            .iter()
            .find(|agent| agent.name.eq_ignore_ascii_case(called))
    };
    let mut wanted: Vec<&LibraryAgent> = Vec::new();
    for agent in reply
        .library
        .iter()
        .filter_map(|name| in_library(&text(name)))
    {
        if !wanted.iter().any(|other| other.id == agent.id) {
            wanted.push(agent);
        }
    }

    let mut workers: Vec<Role> = Vec::new();
    // What the architect called each worker it proposed, against what it is called now.
    let mut names: Vec<(String, String)> = Vec::new();
    for worker in &reply.workers {
        let called = text(&worker["name"]);
        // One it listed as a worker although the library has it is the library's.
        if let Some(agent) = in_library(&called) {
            if !wanted.iter().any(|other| other.id == agent.id) {
                wanted.push(agent);
            }
            continue;
        }
        let name = usable_name(&called);
        let instructions = text(&worker["instructions"]);
        let mut description = text(&worker["description"]);
        if description.is_empty() {
            description = instructions.lines().next().unwrap_or_default().to_owned();
        }
        if name.is_empty()
            || description.is_empty()
            || workers.iter().any(|other| other.name == name)
            || workers.len() == MOST_WORKERS
        {
            continue;
        }
        let model = known_model(models, &text(&worker["model"]));
        let effort = model.and_then(|model| {
            let wanted = text(&worker["effort"]).to_lowercase();
            model.efforts.iter().find(|effort| **effort == wanted)
        });
        names.push((called, name.clone()));
        workers.push(Role {
            name,
            description,
            instructions,
            model: model.map(|model| model.id.clone()),
            effort: effort.cloned(),
            runs_on: None,
        });
    }

    // A library agent goes in a stage as a worker does, unless it is one that wraps the work
    // up, which has a stage of its own after these.
    for agent in wanted.iter().filter(|agent| agent.place == Place::AnyTime) {
        names.push((agent.name.clone(), agent.name.clone()));
    }

    let mut stages: Vec<Stage> = Vec::new();
    // Where each stage the architect listed ended up, for the ones that go back by number.
    let mut kept: Vec<Option<usize>> = Vec::new();
    let mut placed: Vec<String> = Vec::new();
    for stage in &reply.stages {
        let name = text(&stage["name"]);
        // Without workers there is nothing to put in an order.
        if name.is_empty() || names.is_empty() {
            kept.push(None);
            continue;
        }
        let mut of_stage = Vec::new();
        for worker in stage["workers"].as_array().into_iter().flatten() {
            let called = text(worker);
            let known = names
                .iter()
                .find(|(was, now)| *was == called || now.eq_ignore_ascii_case(&called))
                .map(|(_, now)| now.clone());
            // A worker belongs to one stage: the first that lists it.
            if let Some(name) = known
                && !placed.contains(&name)
            {
                placed.push(name.clone());
                of_stage.push(name);
            }
        }
        let back_to = match &stage["back_to"] {
            Value::String(earlier) => stages
                .iter()
                .position(|stage| stage.name.eq_ignore_ascii_case(earlier.trim())),
            Value::Number(at) => at
                .as_u64()
                .and_then(|at| kept.get(at as usize).copied().flatten()),
            _ => None,
        };
        let max_rounds = stage["max_rounds"]
            .as_u64()
            .map_or_else(Stage::usual_rounds, |rounds| {
                rounds.clamp(1, u64::from(MOST_ROUNDS)) as u32
            });
        kept.push(Some(stages.len()));
        stages.push(Stage {
            name,
            workers: of_stage,
            back_to,
            max_rounds,
            closing: false,
            at: None,
        });
    }

    Ok(Suggestion {
        reasoning: text(&reply.reasoning),
        workers,
        stages,
        library: wanted.iter().map(|agent| agent.id).collect(),
    })
}

/// The JSON object in what the architect said, which may have words or a code fence around it.
fn find_reply(said: &str) -> Option<Reply> {
    said.char_indices()
        .filter(|(_, c)| *c == '{')
        .find_map(|(at, _)| {
            serde_json::Deserializer::from_str(&said[at..])
                .into_iter::<Reply>()
                .next()?
                .ok()
        })
}

/// A worker's name with only what a name may have: letters, digits, `-` and `_`.
fn usable_name(called: &str) -> String {
    let name: String = called
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    name.trim_matches('-').to_owned()
}

/// The model the architect meant, if the provider offers it: by its name, or by its label.
fn known_model<'a>(models: &'a [ModelChoice], wanted: &str) -> Option<&'a ModelChoice> {
    if wanted.is_empty() {
        return None;
    }
    models
        .iter()
        .find(|model| model.id.eq_ignore_ascii_case(wanted))
        .or_else(|| {
            models
                .iter()
                .find(|model| model.label.eq_ignore_ascii_case(wanted))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, efforts: &[&str]) -> ModelChoice {
        ModelChoice {
            id: id.to_owned(),
            label: format!("The {id} model"),
            note: Some("Good at things".to_owned()),
            default: false,
            delegates: true,
            resolved: None,
            efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(),
            default_effort: None,
            fast: false,
        }
    }

    fn models() -> Vec<ModelChoice> {
        vec![model("opus", &["low", "high"]), model("haiku", &[])]
    }

    #[test]
    fn the_architect_is_told_the_feature_and_the_models_it_can_hand_out() {
        let asked = prompt("Add a dark theme.", &models(), &[], None);
        assert!(asked.contains("<feature>\nAdd a dark theme.\n</feature>"));
        assert!(
            asked.contains("- \"opus\": The opus model. Good at things. Effort levels: low, high.")
        );
        assert!(asked.contains("- \"haiku\": The haiku model. Good at things.\n"));
        // What it is shown as the shape of its answer is itself an answer that can be read.
        let example = &asked[asked.rfind("{\n  \"reasoning\"").unwrap()..];
        let team = read(example, &models(), &[]).unwrap();
        assert_eq!(team.workers[0].name, "letters-digits-and-dashes");
        assert_eq!(team.stages.len(), 1);
    }

    #[test]
    fn with_no_models_known_the_choice_is_left_to_the_person() {
        let asked = prompt("Add a dark theme.", &[], &[], None);
        assert!(asked.contains("the person will choose them"));
        assert!(!asked.contains("local model"));

        // With models on the person's own computer, it is told what to leave to them.
        let asked = prompt(
            "Add a dark theme.",
            &[],
            &[],
            Some("This computer runs local models: `tiny`."),
        );
        assert!(
            asked.contains("\nThis computer runs local models: `tiny`.\n\nStages are the order"),
            "{asked}"
        );
    }

    #[test]
    fn a_reply_becomes_a_team() {
        let said = r#"Here is the team:
```json
{
  "reasoning": "Two parts that do not touch, then a check.",
  "workers": [
    { "name": "styles", "description": "Writes the theme's CSS.", "instructions": "You write CSS.", "model": "haiku", "effort": null },
    { "name": "toggle", "description": "Builds the switch.", "instructions": "You build the switch.", "model": "OPUS", "effort": "High" },
    { "name": "checker", "description": "Checks both.", "instructions": "You review.", "model": null, "effort": "high" }
  ],
  "stages": [
    { "name": "Build", "workers": ["styles", "toggle"], "back_to": null, "max_rounds": 3 },
    { "name": "Check", "workers": ["checker"], "back_to": "Build", "max_rounds": 2 }
  ]
}
```"#;
        let team = read(said, &models(), &[]).unwrap();
        assert_eq!(team.reasoning, "Two parts that do not touch, then a check.");
        let names: Vec<&str> = team.workers.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["styles", "toggle", "checker"]);
        assert_eq!(team.workers[0].model.as_deref(), Some("haiku"));
        assert_eq!(team.workers[1].model.as_deref(), Some("opus"));
        assert_eq!(team.workers[1].effort.as_deref(), Some("high"));
        // An effort level means nothing without the model it is a level of.
        assert_eq!(
            (&team.workers[2].model, &team.workers[2].effort),
            (&None, &None)
        );
        assert_eq!(team.stages[0].workers, ["styles", "toggle"]);
        assert_eq!(team.stages[1].back_to, Some(0));
        assert_eq!(team.stages[1].max_rounds, 2);
        assert_eq!(crate::plan::problem(&team.stages, &team.workers), None);
    }

    #[test]
    fn what_cannot_be_used_is_left_out_and_the_rest_kept() {
        let said = r#"{
  "reasoning": 7,
  "workers": [
    { "name": "UI builder!", "description": "", "instructions": "You build the interface.\nCarefully.", "model": "gpt-9", "effort": "max" },
    { "name": "UI builder!", "description": "The same again." },
    { "name": "", "description": "Nameless." },
    { "name": "silent" },
    { "name": "tester", "description": "Runs the tests.", "model": "haiku", "effort": "high" }
  ],
  "stages": [
    { "name": "", "workers": ["tester"] },
    { "name": "Build", "workers": ["UI builder!", "stranger"], "back_to": "Later" },
    { "name": "Test", "workers": ["tester", "UI-builder"], "back_to": 1, "max_rounds": 500 },
    { "name": "Ship", "workers": [], "back_to": 0 }
  ]
}"#;
        let team = read(said, &models(), &[]).unwrap();
        assert_eq!(team.reasoning, "");
        let names: Vec<&str> = team.workers.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["UI-builder", "tester"]);
        assert_eq!(team.workers[0].description, "You build the interface.");
        assert_eq!(
            (&team.workers[0].model, &team.workers[0].effort),
            (&None, &None)
        );
        // haiku has no effort levels to ask for.
        assert_eq!(team.workers[1].effort, None);
        let stages: Vec<&str> = team.stages.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(stages, ["Build", "Test", "Ship"]);
        assert_eq!(team.stages[0].workers, ["UI-builder"]);
        assert_eq!(team.stages[0].back_to, None);
        // Counted as the architect listed them, where the nameless stage came first.
        assert_eq!(team.stages[1].workers, ["tester"]);
        assert_eq!(team.stages[1].back_to, Some(0));
        assert_eq!(team.stages[1].max_rounds, MOST_ROUNDS);
        // It went back to a stage that was dropped, so it goes back to none.
        assert_eq!(team.stages[2].back_to, None);
        assert_eq!(crate::plan::problem(&team.stages, &team.workers), None);
    }

    #[test]
    fn an_architect_may_want_no_team_at_all() {
        let said = r#"{ "reasoning": "One small change: I will do it myself.", "workers": [], "stages": [{ "name": "Do it", "workers": [] }] }"#;
        let team = read(said, &models(), &[]).unwrap();
        assert!(team.workers.is_empty() && team.stages.is_empty());
        assert_eq!(team.reasoning, "One small change: I will do it myself.");
    }

    #[test]
    fn a_reply_with_no_team_in_it_is_not_a_suggestion() {
        assert!(read("I would use {} and a reviewer.", &models(), &[]).is_err());
        assert!(read("", &models(), &[]).is_err());
    }

    #[test]
    fn the_architect_can_name_agents_from_the_library() {
        let agent = |id, name: &str, place| LibraryAgent {
            id,
            name: name.into(),
            description: format!("What {name} is for."),
            instructions: String::new(),
            provider: None,
            model: None,
            effort: None,
            place,
            every_feature: false,
            maker: None,
        };
        let library = [
            agent(4, "docs", Place::AnyTime),
            agent(7, "pr-merger", Place::AtEnd),
            agent(9, "unwanted", Place::AnyTime),
        ];
        let asked = prompt("Add a dark theme.", &models(), &library, None);
        assert!(asked.contains("- \"docs\": What docs is for.\n"), "{asked}");
        assert!(
            asked.contains("- \"unwanted\": What unwanted is for.\n\nStages are the order"),
            "{asked}"
        );
        assert!(
            asked.contains("\"library\": [\"the-name-of-a-library-agent\"]"),
            "{asked}"
        );
        // With nothing in the library, nothing is said of one.
        assert!(!prompt("Add a dark theme.", &models(), &[], None).contains("library"));

        let said = r#"{ "reasoning": "Build it, then write it up.",
            "workers": [
              { "name": "builder", "description": "Builds.", "instructions": "", "model": null, "effort": null },
              { "name": "Docs", "description": "Mine, not the library's.", "instructions": "", "model": null, "effort": null }
            ],
            "stages": [
              { "name": "Build", "workers": ["builder"], "back_to": null, "max_rounds": 3 },
              { "name": "Write up", "workers": ["docs", "pr-merger"], "back_to": null, "max_rounds": 3 }
            ],
            "library": ["PR-Merger", "nobody", "pr-merger"] }"#;
        let team = read(said, &models(), &library).unwrap();
        // The worker it proposed under a library agent's name is the library's agent.
        let names: Vec<&str> = team.workers.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["builder"]);
        assert_eq!(team.library, [7, 4]);
        // The one that wraps up is given no stage here: it has its own, after these.
        assert_eq!(team.stages[1].workers, ["docs"]);

        // Only library agents, and no workers of its own, can still be put in stages.
        let said = r#"{ "workers": [], "library": ["docs"],
            "stages": [ { "name": "Write up", "workers": ["docs"] } ] }"#;
        let team = read(said, &models(), &library).unwrap();
        assert_eq!((team.library, team.stages.len()), (vec![4], 1));
    }
}
