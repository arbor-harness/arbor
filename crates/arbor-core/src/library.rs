//! Agents the person designed once, to use in any feature: the library.
//!
//! A worker designed for one feature lives in that feature's team and nowhere else. A library
//! agent is kept with the board instead, and a feature's team names the ones it uses. What a
//! team is started with is worked out afresh each time, from the library as it then stands
//! ([`staffed`]), so an agent put right once is right in every feature that has yet to start.
//!
//! A library agent says what it runs on: a provider, a model, an effort. In a feature that
//! runs on that provider it is one of the team's own workers, a sub-agent of the architect
//! like any other. In a feature that runs on another it is a worker that runs elsewhere, which
//! the application runs itself and the architect hands tasks through a tool: see
//! [`crate::outside`]. Either way it keeps its model wherever it is used.
//!
//! An agent can also be one that wraps the work up ([`Place::AtEnd`]). Those are given a stage
//! of their own after the team's last, which the feature is held to like any other.

use serde::{Deserialize, Serialize};

use crate::agent::{Role, Stage};
use crate::board::{Maker, TeamDesign};

/// What the stage of the agents that wrap a feature up is called.
pub const CLOSING_STAGE: &str = "Wrap up";
/// More than this in one team is a mistake, not a team.
const MOST_IN_A_TEAM: usize = 12;

/// When in a feature's work a library agent is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// Whenever the architect has a task that suits it.
    #[default]
    AnyTime,
    /// Once the rest of the work is finished, to wrap it up.
    AtEnd,
}

/// An agent kept in the library: what it is for, what it is told, and what it runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryAgent {
    pub id: u64,
    /// How an architect refers to it. Letters, digits, `-` and `_`.
    pub name: String,
    /// When to use it. An architect reads this to decide.
    pub description: String,
    /// Its own standing instructions.
    #[serde(default)]
    pub instructions: String,
    /// The provider that runs it, by name. `None` runs it on whichever provider the feature it
    /// is used in runs on, and on the architect's model.
    #[serde(default)]
    pub provider: Option<String>,
    /// The model it runs on, in the words of that provider's CLI. `None` leaves it to the CLI,
    /// or, as a worker of a team, to the architect.
    #[serde(default)]
    pub model: Option<String>,
    /// How hard it should think, in that CLI's words. `None` leaves it to the CLI.
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub place: Place,
    /// Whether a new feature is given it without anybody asking.
    #[serde(default)]
    pub every_feature: bool,
    /// Whose agent set it up with the application's tools. Only that one's agents may change or
    /// delete it, besides the person. `None` for what the person set up, and for anything set
    /// up before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<Maker>,
}

impl LibraryAgent {
    /// This agent as a worker of a team: what an architect and its CLI need to know of it.
    pub fn role(&self) -> Role {
        Role {
            name: self.name.clone(),
            description: self.description.clone(),
            instructions: self.instructions.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            runs_on: self.provider.clone(),
        }
    }
}

/// What a new or changed library agent is made of, as an interface sends it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AgentDraft {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub place: Place,
    #[serde(default)]
    pub every_feature: bool,
}

impl AgentDraft {
    /// Why this cannot be saved as it is, if it cannot. `taken` are the names of the other
    /// library agents, in lower case.
    pub fn problem(&self, taken: &[String]) -> Option<String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Some("Give it a name: it is what an architect calls it.".to_owned());
        }
        let fits = name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if !fits {
            return Some("The name may only use letters, digits, - and _.".to_owned());
        }
        if name.chars().count() > 40 {
            return Some("The name is too long: 40 characters at most.".to_owned());
        }
        if taken.contains(&name.to_lowercase()) {
            return Some(format!(
                "There is already an agent named {name} in the library."
            ));
        }
        if self.description.trim().is_empty() {
            return Some(
                "Say when to use it: an architect decides by that whether to hand it a task."
                    .to_owned(),
            );
        }
        None
    }

    /// The agent this draft describes, as `id`.
    pub fn settle(self, id: u64) -> LibraryAgent {
        let chosen = |text: Option<String>| {
            text.map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
        };
        let provider = chosen(self.provider);
        // A model's name means something to one CLI only: with none named, there is nothing
        // for it to mean.
        let (model, effort) = match provider {
            Some(_) => (chosen(self.model), chosen(self.effort)),
            None => (None, None),
        };
        LibraryAgent {
            id,
            name: self.name.trim().to_owned(),
            description: self.description.trim().to_owned(),
            instructions: self.instructions.trim().to_owned(),
            provider,
            model,
            effort,
            place: self.place,
            every_feature: self.every_feature,
            maker: None,
        }
    }
}

/// The library agents a team uses, in the order it lists them, each once. One that is no
/// longer in the library is passed over.
pub fn used<'a>(team: &TeamDesign, library: &'a [LibraryAgent]) -> Vec<&'a LibraryAgent> {
    let mut used: Vec<&LibraryAgent> = Vec::new();
    for id in &team.library {
        if let Some(agent) = library.iter().find(|agent| agent.id == *id)
            && !used.iter().any(|other| other.id == agent.id)
        {
            used.push(agent);
        }
    }
    used
}

/// Why `team` cannot use the library agents it lists, if it cannot.
pub fn problem(team: &TeamDesign, library: &[LibraryAgent]) -> Option<String> {
    let used = used(team, library);
    if used.len() > MOST_IN_A_TEAM {
        return Some(format!(
            "A team can use {MOST_IN_A_TEAM} agents from the library at most."
        ));
    }
    used.iter()
        .find(|agent| team.workers.iter().any(|worker| worker.name == agent.name))
        .map(|agent| {
            format!(
                "The team has a worker named {:?} and also uses the library agent of that name. \
                 Rename the worker, or take one of the two out.",
                agent.name
            )
        })
}

/// The team a feature is started with: `team` with the library agents it uses among its
/// workers, as the library has them now, and the ones that wrap the work up in a stage of
/// their own after its last. A worker set to another provider than the team's is one the
/// application runs itself, whether it came from the library or not: see [`crate::outside`].
pub fn staffed(team: &TeamDesign, library: &[LibraryAgent]) -> TeamDesign {
    let mut staffed = TeamDesign {
        library: Vec::new(),
        ..team.clone()
    };
    // The ones that wrap the work up, unless the person gave them a stage of their own.
    let mut closers = Vec::new();
    for agent in used(team, library) {
        if staffed
            .workers
            .iter()
            .any(|worker| worker.name == agent.name)
        {
            // `problem` refuses a team like this before it is started.
            continue;
        }
        staffed.workers.push(agent.role());
        let placed = team
            .stages
            .iter()
            .any(|stage| stage.workers.contains(&agent.name));
        if agent.place == Place::AtEnd && !placed {
            closers.push(agent.name.clone());
        }
    }
    if !closers.is_empty() {
        staffed.stages.push(Stage {
            name: CLOSING_STAGE.to_owned(),
            workers: closers,
            back_to: None,
            max_rounds: Stage::usual_rounds(),
            closing: true,
            at: None,
        });
    }
    staffed
}

/// What an architect choosing its team is told about the library, or `None` when the library
/// is empty.
pub fn for_a_team(library: &[LibraryAgent]) -> Option<String> {
    if library.is_empty() {
        return None;
    }
    let mut told = String::from(
        "The person keeps a library of agents they have already set up, each with its own \
         instructions and the model it runs on. Use one of these rather than proposing a new \
         worker for the same job: name the ones you want in \"library\", by the names below, \
         and do not repeat them under \"workers\". You may put one in a stage, by its name, as \
         you would a worker.\n",
    );
    for agent in library {
        told.push_str(&format!(
            "- \"{}\": {}",
            agent.name,
            agent.description.trim()
        ));
        if agent.place == Place::AtEnd {
            told.push_str(
                " It wraps the work up: it runs by itself after your last stage, so give it no \
                 stage.",
            );
        }
        if agent.every_feature {
            told.push_str(" It is part of every team already.");
        }
        told.push('\n');
    }
    Some(told)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: u64, name: &str) -> LibraryAgent {
        LibraryAgent {
            id,
            name: name.into(),
            description: format!("What {name} is for."),
            instructions: format!("You are {name}."),
            provider: None,
            model: None,
            effort: None,
            place: Place::AnyTime,
            every_feature: false,
            maker: None,
        }
    }

    fn worker(name: &str) -> Role {
        Role {
            name: name.into(),
            description: "Does things.".into(),
            instructions: String::new(),
            model: None,
            effort: None,
            runs_on: None,
        }
    }

    fn stage(name: &str, workers: &[&str]) -> Stage {
        Stage {
            name: name.into(),
            workers: workers.iter().map(|w| (*w).to_owned()).collect(),
            back_to: None,
            max_rounds: 3,
            closing: false,
            at: None,
        }
    }

    fn draft(name: &str) -> AgentDraft {
        AgentDraft {
            name: name.into(),
            description: "Merges what is approved.".into(),
            instructions: String::new(),
            provider: None,
            model: None,
            effort: None,
            place: Place::AnyTime,
            every_feature: false,
        }
    }

    #[test]
    fn a_draft_says_what_is_wrong_with_it() {
        assert_eq!(draft("pr-merger").problem(&[]), None);
        assert!(draft(" ").problem(&[]).unwrap().contains("name"));
        assert!(draft("pr merger").problem(&[]).unwrap().contains("letters"));
        let taken = ["pr-merger".to_owned()];
        assert!(
            draft("PR-Merger")
                .problem(&taken)
                .unwrap()
                .contains("already")
        );
        let blank = AgentDraft {
            description: "  ".into(),
            ..draft("pr-merger")
        };
        assert!(blank.problem(&[]).unwrap().contains("when to use it"));
    }

    #[test]
    fn a_model_is_kept_only_with_the_cli_whose_word_it_is() {
        let on_codex = AgentDraft {
            provider: Some(" codex ".into()),
            model: Some("gpt-small".into()),
            effort: Some("low".into()),
            ..draft("pr-merger")
        };
        let saved = on_codex.clone().settle(3);
        assert_eq!(saved.id, 3);
        assert_eq!(saved.provider.as_deref(), Some("codex"));
        assert_eq!(saved.model.as_deref(), Some("gpt-small"));
        assert_eq!(saved.effort.as_deref(), Some("low"));

        let anywhere = AgentDraft {
            provider: Some("  ".into()),
            ..on_codex
        };
        let saved = anywhere.settle(3);
        assert_eq!(
            (saved.provider, saved.model, saved.effort),
            (None, None, None)
        );
    }

    #[test]
    fn a_team_is_staffed_with_its_workers_and_the_library_agents_it_uses() {
        let library = [
            agent(1, "docs"),
            LibraryAgent {
                provider: Some("codex".into()),
                model: Some("gpt-small".into()),
                ..agent(2, "linter")
            },
            agent(3, "unused"),
        ];
        let team = TeamDesign {
            workers: vec![worker("builder")],
            stages: vec![stage("Build", &["builder", "linter"])],
            // One that is gone from the library, and one listed twice.
            library: vec![2, 9, 1, 2],
            ..TeamDesign::default()
        };
        assert_eq!(problem(&team, &library), None);
        let staffed = staffed(&team, &library);
        let names: Vec<&str> = staffed.workers.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["builder", "linter", "docs"]);
        // Each as the library has it, on what the library says it runs on.
        let linter = &staffed.workers[1];
        assert_eq!(linter.instructions, "You are linter.");
        assert_eq!(linter.model.as_deref(), Some("gpt-small"));
        assert_eq!(linter.runs_on.as_deref(), Some("codex"));
        // On another provider than the team's, it is the application's to run.
        assert!(staffed.outside(linter) && !staffed.outside(&staffed.workers[2]));
        // Nobody wraps up, so the stages are the person's own.
        assert_eq!(staffed.stages, team.stages);
        // What it is staffed with is all there: nothing is left to look up.
        assert!(staffed.library.is_empty());
        assert_eq!(staffed.problem(&[]), None);
    }

    #[test]
    fn agents_that_wrap_up_get_the_last_stage() {
        let closer = |id, name: &str| LibraryAgent {
            place: Place::AtEnd,
            ..agent(id, name)
        };
        let library = [closer(1, "pr-merger"), closer(2, "changelog")];
        let wrap_up = |workers: &[&str]| Stage {
            closing: true,
            at: None,
            ..stage(CLOSING_STAGE, workers)
        };

        // With no stages of the person's, it is the only stage.
        let team = TeamDesign {
            library: vec![1],
            ..TeamDesign::default()
        };
        assert_eq!(staffed(&team, &library).stages, [wrap_up(&["pr-merger"])]);

        // After the person's own, and not for one they gave a stage themselves.
        let team = TeamDesign {
            workers: vec![worker("builder")],
            stages: vec![stage("Build", &["builder", "changelog"])],
            library: vec![1, 2],
            ..TeamDesign::default()
        };
        assert_eq!(
            staffed(&team, &library).stages,
            [
                stage("Build", &["builder", "changelog"]),
                wrap_up(&["pr-merger"])
            ]
        );
    }

    #[test]
    fn a_worker_and_a_library_agent_cannot_share_a_name() {
        let library = [agent(1, "builder")];
        let team = TeamDesign {
            workers: vec![worker("builder")],
            library: vec![1],
            ..TeamDesign::default()
        };
        assert!(problem(&team, &library).unwrap().contains("\"builder\""));
        // Started all the same, the team's own worker is the one it has.
        assert_eq!(staffed(&team, &library).workers, [worker("builder")]);
    }

    #[test]
    fn an_architect_choosing_its_team_is_told_what_the_library_holds() {
        assert_eq!(for_a_team(&[]), None);
        let library = [
            agent(1, "docs"),
            LibraryAgent {
                place: Place::AtEnd,
                every_feature: true,
                ..agent(2, "pr-merger")
            },
        ];
        let told = for_a_team(&library).unwrap();
        assert!(told.contains("- \"docs\": What docs is for.\n"), "{told}");
        assert!(told.contains("- \"pr-merger\": What pr-merger is for. It wraps the work up"));
        assert!(told.contains("It is part of every team already.\n"));
    }
}
