//! Ways of laying work out that the person set up once, to follow in any feature: workflows.
//!
//! A team designed for one feature lives in that feature and nowhere else. A workflow is such
//! a team kept with the board under a name: its workers, the stages they work in, where a
//! stage sends the work back to, and the library agents it uses. A feature is given one in
//! two ways. The person picks it, and the feature's team starts out as the workflow's
//! ([`Workflow::team_for`]). Or the feature is left for its architect to choose
//! ([`TeamDesign::choose_workflow`]), and when it is started the architect is asked which of
//! the workflows suits it ([`prompt`], [`read`]) before any work begins.
//!
//! Either way the feature has a team of its own from then on, which can be changed without
//! changing the workflow, and a workflow put right is right for every feature made after.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::Stage;
use crate::board::{Maker, TeamDesign};
use crate::library::{self, LibraryAgent};

/// A workflow: a team and the order it works in, under a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workflow {
    pub id: u64,
    /// What the person calls it: "Build and review".
    pub name: String,
    /// What kind of work it is for. An architect asked to choose reads this to decide.
    pub description: String,
    /// The team it gives a feature. Its provider is the one its model names belong to.
    pub team: TeamDesign,
    /// Whose agent set it up with the application's tools. Only that one's agents may change or
    /// delete it, besides the person. `None` for what the person set up, and for anything set
    /// up before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<Maker>,
}

/// What a new or changed workflow is made of, as an interface sends it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WorkflowDraft {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub team: TeamDesign,
}

impl WorkflowDraft {
    /// Why this cannot be saved as it is, if it cannot. `taken` are the names of the other
    /// workflows, in lower case. `library` is what its team may use agents from.
    pub fn problem(&self, taken: &[String], library: &[LibraryAgent]) -> Option<String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Some("Give it a name: it is what you pick it by.".to_owned());
        }
        if name.chars().count() > 60 {
            return Some("The name is too long: 60 characters at most.".to_owned());
        }
        if taken.contains(&name.to_lowercase()) {
            return Some(format!("There is already a workflow named {name}."));
        }
        if self.description.trim().is_empty() {
            return Some(
                "Say what kind of work it is for: an architect asked to choose a workflow \
                 decides by that."
                    .to_owned(),
            );
        }
        if self.team.workers.is_empty()
            && self.team.stages.is_empty()
            && library::used(&self.team, library).is_empty()
        {
            return Some(
                "It lays nothing out yet: give it workers, or stages for the architect to go \
                 through."
                    .to_owned(),
            );
        }
        self.team.problem(library)
    }

    /// The workflow this draft describes, as `id`.
    pub fn settle(self, id: u64) -> Workflow {
        Workflow {
            id,
            name: self.name.trim().to_owned(),
            description: self.description.trim().to_owned(),
            team: TeamDesign {
                // A workflow is not itself made from one, and has nothing left to choose.
                workflow: None,
                choose_workflow: false,
                ..self.team
            },
            maker: None,
        }
    }
}

impl Workflow {
    /// The team a feature gets by following this workflow. `onto` is the team the feature had:
    /// the provider it runs on, what was chosen for its architect, and the library agents it
    /// was given, all of which it keeps. `same_kind` says whether that provider is the CLI
    /// this workflow's model names belong to; if it is not, they mean nothing there, and the
    /// workers are left on the architect's model for the person to choose.
    pub fn team_for(&self, onto: &TeamDesign, same_kind: bool) -> TeamDesign {
        let own = &self.team;
        let workers = own
            .workers
            .iter()
            .cloned()
            .map(|mut worker| {
                // A worker that runs on another provider keeps its own model: it is not the
                // team's.
                let elsewhere = worker
                    .runs_on
                    .as_deref()
                    .is_some_and(|on| !on.trim().is_empty() && on != onto.provider);
                if !elsewhere {
                    worker.runs_on = None;
                    if !same_kind {
                        worker.model = None;
                        worker.effort = None;
                    }
                }
                worker
            })
            .collect();
        let chosen = |asked: &Option<String>, usual: &Option<String>| {
            let asked = asked.clone().filter(|text| !text.trim().is_empty());
            asked.or_else(|| usual.clone().filter(|_| same_kind))
        };
        let architect_model = chosen(&onto.architect_model, &own.architect_model);
        // An effort level is a level of one model: the workflow's goes with the workflow's.
        let architect_effort = match &onto.architect_model {
            Some(model) if !model.trim().is_empty() => onto.architect_effort.clone(),
            _ => chosen(&onto.architect_effort, &own.architect_effort),
        };
        let told: Vec<&str> = [&own.architect_instructions, &onto.architect_instructions]
            .into_iter()
            .filter_map(|text| text.as_deref().map(str::trim))
            .filter(|text| !text.is_empty())
            .collect();
        let mut library = own.library.clone();
        for id in &onto.library {
            if !library.contains(id) {
                library.push(*id);
            }
        }
        TeamDesign {
            provider: onto.provider.clone(),
            architect_model,
            architect_effort,
            architect_fast: onto.architect_fast,
            architect_instructions: Some(told.join("\n\n")).filter(|told| !told.is_empty()),
            workers,
            stages: own.stages.clone(),
            library,
            workflow: Some(self.id),
            choose_workflow: false,
            // The picture is laid out as the workflow's is.
            places: own.places.clone(),
        }
    }

    /// The order it works in, in a line: "Explore (explorer) → Build (implementer) → Review
    /// (reviewer), which sends the work back to Build while it finds problems".
    fn order(&self) -> String {
        let stages = &self.team.stages;
        let step = |stage: &Stage| {
            let who = match stage.workers.as_slice() {
                [] => "the architect".to_owned(),
                workers => workers.join(", "),
            };
            let mut step = format!("{} ({who})", stage.name.trim());
            if let Some(back) = stage.back_to.and_then(|back| stages.get(back)) {
                step.push_str(&format!(
                    ", which sends the work back to {} while it finds problems",
                    back.name.trim()
                ));
            }
            step
        };
        stages.iter().map(step).collect::<Vec<_>>().join(" → ")
    }
}

/// The workflow called `name`, whatever its capitals.
pub fn named<'a>(workflows: &'a [Workflow], name: &str) -> Option<&'a Workflow> {
    let name = name.trim();
    workflows
        .iter()
        .find(|workflow| workflow.name.eq_ignore_ascii_case(name))
}

/// What the architect of a feature is asked, to have it choose the workflow the feature
/// follows. `feature` is the feature in the person's words.
pub fn prompt(feature: &str, workflows: &[Workflow], library: &[LibraryAgent]) -> String {
    let mut offered = String::new();
    for workflow in workflows {
        offered.push_str(&format!(
            "- \"{}\": {}",
            workflow.name,
            workflow.description.trim()
        ));
        let mut workers: Vec<&str> = workflow
            .team
            .workers
            .iter()
            .map(|worker| worker.name.as_str())
            .collect();
        workers.extend(
            library::used(&workflow.team, library)
                .into_iter()
                .map(|agent| agent.name.as_str()),
        );
        if workflow.team.stages.is_empty() {
            if !workers.is_empty() {
                offered.push_str(&format!(
                    " Workers: {}. You decide the order.",
                    workers.join(", ")
                ));
            }
        } else {
            offered.push_str(&format!(" Order of work: {}.", workflow.order()));
        }
        offered.push('\n');
    }
    format!(
        "You are going to lead the work on a feature in this folder as its architect: you plan \
         it, hand tasks to workers, check what comes back, and talk to the person. The person \
         keeps workflows: ways of laying work out that they want followed, each with its own \
         workers and the order they work in. Before anything else, choose the workflow this \
         feature should follow. Do not start on the feature itself.\n\n\
         The feature, in the person's words:\n<feature>\n{feature}\n</feature>\n\n\
         The workflows, by name:\n{offered}\n\
         Choose by what the person wrote. Look at the folder only if you cannot tell without \
         it, and change nothing. Choose the one whose description fits this kind of work. If \
         none of them fits, such as when the work is far smaller than any of them is meant \
         for, choose none: you will then decide for yourself what help to bring in.\n\n\
         Reply with one JSON object and nothing else: no plan, and no text before or after it.\n\
         {{ \"workflow\": \"the name of the one you choose, or null for none\", \"reasoning\": \
         \"One or two sentences to the person: why.\" }}"
    )
}

/// What an architect asked to choose a workflow answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The one it chose, by id. `None`: none of them fits.
    pub workflow: Option<u64>,
    /// Why, in its words to the person.
    pub reasoning: String,
}

/// The reply as the architect wrote it.
#[derive(Debug, Deserialize)]
struct Reply {
    workflow: Value,
    #[serde(default)]
    reasoning: Value,
}

/// Read what the architect replied. `Err` says why there is no choice in it.
pub fn read(reply: &str, workflows: &[Workflow]) -> Result<Choice, String> {
    let found = reply
        .char_indices()
        .filter(|(_, c)| *c == '{')
        .find_map(|(at, _)| {
            serde_json::Deserializer::from_str(&reply[at..])
                .into_iter::<Reply>()
                .next()?
                .ok()
        });
    let Some(reply) = found else {
        return Err("it did not answer with a workflow".to_owned());
    };
    let reasoning = reply
        .reasoning
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_owned();
    let workflow = match &reply.workflow {
        Value::String(name) if !matches!(name.trim(), "" | "null" | "none") => {
            match named(workflows, name) {
                Some(workflow) => Some(workflow.id),
                None => {
                    return Err(format!(
                        "it chose \"{}\", and there is no workflow of that name",
                        name.trim()
                    ));
                }
            }
        }
        _ => None,
    };
    Ok(Choice {
        workflow,
        reasoning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Role;
    use crate::library::Place;

    fn worker(name: &str, model: Option<&str>) -> Role {
        Role {
            name: name.into(),
            description: format!("What {name} does."),
            instructions: String::new(),
            model: model.map(str::to_owned),
            effort: None,
            runs_on: None,
        }
    }

    fn stage(name: &str, workers: &[&str], back_to: Option<usize>) -> Stage {
        Stage {
            name: name.into(),
            workers: workers.iter().map(|w| (*w).to_owned()).collect(),
            back_to,
            max_rounds: 2,
            closing: false,
            at: None,
        }
    }

    /// Build, then a review that sends the work back, on Claude's models.
    fn team() -> TeamDesign {
        TeamDesign {
            architect_model: Some("opus".into()),
            architect_effort: Some("high".into()),
            architect_instructions: Some("Small commits.".into()),
            workers: vec![
                worker("builder", Some("sonnet")),
                worker("reviewer", Some("haiku")),
            ],
            stages: vec![
                stage("Build", &["builder"], None),
                stage("Review", &["reviewer"], Some(0)),
            ],
            library: vec![4],
            ..TeamDesign::default()
        }
    }

    fn draft(name: &str) -> WorkflowDraft {
        WorkflowDraft {
            name: name.into(),
            description: "For changes that want a second pair of eyes.".into(),
            team: team(),
        }
    }

    fn workflow(id: u64, name: &str) -> Workflow {
        draft(name).settle(id)
    }

    #[test]
    fn a_draft_says_what_is_wrong_with_it() {
        assert_eq!(draft("Build and review").problem(&[], &[]), None);
        assert!(draft("  ").problem(&[], &[]).unwrap().contains("name"));
        let taken = ["build and review".to_owned()];
        let twice = draft("Build and Review").problem(&taken, &[]).unwrap();
        assert!(twice.contains("already"), "{twice}");
        let blank = WorkflowDraft {
            description: " ".into(),
            ..draft("Build and review")
        };
        assert!(
            blank
                .problem(&[], &[])
                .unwrap()
                .contains("what kind of work")
        );
        let empty = WorkflowDraft {
            team: TeamDesign::default(),
            ..draft("Nothing")
        };
        assert!(
            empty
                .problem(&[], &[])
                .unwrap()
                .contains("lays nothing out")
        );
        // Its team is held to what any team is.
        let mut broken = draft("Broken");
        broken.team.stages[1].workers = vec!["nobody".into()];
        assert!(
            broken
                .problem(&[], &[])
                .unwrap()
                .contains("not in the team")
        );
    }

    #[test]
    fn a_feature_on_the_same_cli_gets_the_workflow_as_it_is() {
        let saved = WorkflowDraft {
            team: TeamDesign {
                workflow: Some(9),
                choose_workflow: true,
                ..team()
            },
            ..draft(" Build and review ")
        }
        .settle(3);
        assert_eq!(saved.name, "Build and review");
        assert_eq!(
            (saved.team.workflow, saved.team.choose_workflow),
            (None, false)
        );

        // The feature's own account of that CLI, and one library agent it was given.
        let onto = TeamDesign {
            provider: "claude-2".into(),
            library: vec![7, 4],
            choose_workflow: true,
            ..TeamDesign::default()
        };
        let given = saved.team_for(&onto, true);
        assert_eq!(given.provider, "claude-2");
        assert_eq!(given.architect_model.as_deref(), Some("opus"));
        assert_eq!(given.architect_effort.as_deref(), Some("high"));
        assert_eq!(
            given.architect_instructions.as_deref(),
            Some("Small commits.")
        );
        assert_eq!(given.workers, team().workers);
        assert_eq!(given.stages, team().stages);
        assert_eq!(given.library, [4, 7]);
        assert_eq!((given.workflow, given.choose_workflow), (Some(3), false));
        assert_eq!(given.problem(&[]), None);
    }

    #[test]
    fn what_the_feature_chose_for_its_architect_is_kept() {
        let onto = TeamDesign {
            architect_model: Some("sonnet".into()),
            architect_instructions: Some("Ask before deleting.".into()),
            ..TeamDesign::default()
        };
        let given = workflow(1, "Build and review").team_for(&onto, true);
        assert_eq!(given.architect_model.as_deref(), Some("sonnet"));
        // The workflow's effort was a level of the workflow's model.
        assert_eq!(given.architect_effort, None);
        assert_eq!(
            given.architect_instructions.as_deref(),
            Some("Small commits.\n\nAsk before deleting.")
        );
    }

    #[test]
    fn on_another_cli_the_models_are_left_to_choose() {
        let mut saved = workflow(1, "Build and review");
        // One worker that runs on Codex wherever it is used, and one set to Claude itself.
        saved.team.workers.push(Role {
            runs_on: Some("codex".into()),
            ..worker("second-opinion", Some("gpt-big"))
        });
        let onto = TeamDesign {
            provider: "gemini".into(),
            ..TeamDesign::default()
        };
        let given = saved.team_for(&onto, false);
        assert_eq!(
            (&given.architect_model, &given.architect_effort),
            (&None, &None)
        );
        assert_eq!(given.workers[0].model, None);
        assert_eq!(given.workers[2].model.as_deref(), Some("gpt-big"));
        assert_eq!(given.workers[2].runs_on.as_deref(), Some("codex"));
        // The order of work has nothing to do with whose models do it.
        assert_eq!(given.stages, saved.team.stages);

        // In a feature on Codex that worker is one of the team's own.
        let onto = TeamDesign {
            provider: "codex".into(),
            ..TeamDesign::default()
        };
        let given = saved.team_for(&onto, false);
        assert_eq!(
            (&given.workers[2].runs_on, &given.workers[2].model),
            (&None, &None)
        );
    }

    #[test]
    fn an_architect_is_asked_to_choose_among_them() {
        let closer = LibraryAgent {
            id: 4,
            name: "pr-merger".into(),
            description: "Merges.".into(),
            instructions: String::new(),
            provider: None,
            model: None,
            effort: None,
            place: Place::AtEnd,
            every_feature: false,
            maker: None,
        };
        let loose = Workflow {
            team: TeamDesign {
                workers: vec![worker("explorer", None)],
                library: vec![4],
                ..TeamDesign::default()
            },
            ..workflow(2, "Look first")
        };
        let asked = prompt(
            "Add a dark theme.",
            &[workflow(1, "Build and review"), loose],
            &[closer],
        );
        assert!(
            asked.contains("<feature>\nAdd a dark theme.\n</feature>"),
            "{asked}"
        );
        assert!(
            asked.contains(
                "- \"Build and review\": For changes that want a second pair of eyes. Order of \
                 work: Build (builder) → Review (reviewer), which sends the work back to Build \
                 while it finds problems.\n"
            ),
            "{asked}"
        );
        assert!(
            asked.contains("Workers: explorer, pr-merger. You decide the order.\n"),
            "{asked}"
        );
    }

    #[test]
    fn its_answer_is_a_workflow_or_none() {
        let workflows = [workflow(1, "Build and review"), workflow(5, "Spike")];
        let said = "Here you go:\n```json\n{ \"workflow\": \"spike\", \"reasoning\": \"It is \
                    an experiment.\" }\n```";
        assert_eq!(
            read(said, &workflows),
            Ok(Choice {
                workflow: Some(5),
                reasoning: "It is an experiment.".into()
            })
        );
        let none = read(
            r#"{ "workflow": null, "reasoning": "A one-line fix." }"#,
            &workflows,
        );
        assert_eq!(none.unwrap().workflow, None);
        let none = read(r#"{ "workflow": "none" }"#, &workflows).unwrap();
        assert_eq!((none.workflow, none.reasoning.as_str()), (None, ""));

        assert!(
            read(r#"{ "workflow": "Waterfall" }"#, &workflows)
                .unwrap_err()
                .contains("Waterfall")
        );
        assert!(read("I would use {} and a reviewer.", &workflows).is_err());
        // What it is shown as the shape of its answer names no workflow there is.
        let asked = prompt("Anything.", &workflows, &[]);
        assert!(read(&asked[asked.rfind("{ \"workflow\"").unwrap()..], &workflows).is_err());
    }
}
