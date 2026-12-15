//! The library of agents, driven the way an interface and an architect drive it.

use super::*;
use crate::agent::{Role, Stage};
use crate::library::{AgentDraft, CLOSING_STAGE, Place};

/// An agent as a form would send it: for whichever CLI a feature runs on.
fn agent(name: &str) -> AgentDraft {
    AgentDraft {
        name: name.into(),
        description: "Merges what is approved.".into(),
        instructions: "You merge.".into(),
        provider: None,
        model: None,
        effort: None,
        place: Place::AnyTime,
        every_feature: false,
    }
}

/// The same, set to run on the second CLI these tests have, on a small model.
fn on_codex(name: &str) -> AgentDraft {
    AgentDraft {
        provider: Some("codex".into()),
        model: Some("gpt-small".into()),
        effort: Some("low".into()),
        ..agent(name)
    }
}

fn builder() -> Role {
    Role {
        name: "builder".into(),
        description: "Makes the change.".into(),
        instructions: "You build.".into(),
        model: None,
        effort: None,
        runs_on: None,
    }
}

impl Fixture {
    /// Put an agent in the library and return the library as it then is.
    async fn save_agent(&mut self, id: Option<u64>, draft: AgentDraft) -> Vec<LibraryAgent> {
        self.hub.command(Command::SaveAgent {
            id,
            draft,
            request: None,
        });
        self.next(|change| match change {
            Change::Agents { agents } => Some(agents.clone()),
            _ => None,
        })
        .await
    }

    /// Why the library would not take `draft`.
    async fn refused(&mut self, id: Option<u64>, draft: AgentDraft) -> String {
        self.hub.command(Command::SaveAgent {
            id,
            draft,
            request: Some(7),
        });
        self.next(|change| match change {
            Change::AgentSaved {
                request: 7,
                problem,
            } => problem.clone(),
            _ => None,
        })
        .await
    }

    /// Create a card whose team is `team`, on the first CLI.
    pub(super) async fn create_with(&mut self, title: &str, team: TeamDesign, start: bool) -> u64 {
        self.hub.command(Command::CreateCard {
            draft: CardDraft {
                team,
                ..draft(title)
            },
            start,
        });
        self.next(|change| match change {
            Change::Board { cards } => cards.iter().find(|c| c.title == title).map(|c| c.id),
            _ => None,
        })
        .await
    }

    /// Start a card that uses the library agents `library`, and wait for its architect to
    /// have answered.
    async fn started_with(&mut self, title: &str, library: Vec<u64>) -> u64 {
        let team = TeamDesign {
            workers: vec![builder()],
            library,
            ..TeamDesign::default()
        };
        let id = self.create_with(title, team, true).await;
        self.next(|change| match change {
            Change::Board { cards } => cards
                .iter()
                .find(|c| c.id == id && c.column == Column::Review)
                .map(|_| ()),
            _ => None,
        })
        .await;
        id
    }

    /// The agents of `card` as its tree has them, and each one's terminal.
    async fn agents_of(&self, card: u64) -> (Vec<NodeView>, Vec<Vec<Entry>>) {
        let snapshot = self.hub.snapshot().await.unwrap();
        let run = snapshot
            .runs
            .into_iter()
            .find(|run| run.card == card)
            .unwrap();
        (run.run.nodes, run.transcripts)
    }
}

/// The node of the agent called `role`.
fn node_of<'a>(nodes: &'a [NodeView], role: &str) -> &'a NodeView {
    nodes
        .iter()
        .find(|node| node.role.as_deref() == Some(role))
        .unwrap_or_else(|| panic!("no agent called {role} in {nodes:?}"))
}

#[tokio::test(start_paused = true)]
async fn the_library_is_kept_and_a_change_to_it_reaches_the_teams_that_use_it() {
    let mut f = fixture();
    let library = f.save_agent(None, on_codex("pr-merger")).await;
    assert_eq!(library.len(), 1);
    let id = library[0].id;
    assert_eq!(library[0].model.as_deref(), Some("gpt-small"));

    // What cannot be saved is refused with the reason, and nothing changes.
    let why = f.refused(None, agent("PR-Merger")).await;
    assert!(why.contains("already an agent named PR-Merger"), "{why}");
    let nowhere = AgentDraft {
        provider: Some("nowhere".into()),
        ..agent("other")
    };
    let why = f.refused(None, nowhere).await;
    assert!(why.contains("does not have"), "{why}");
    let why = f.refused(Some(99), agent("other")).await;
    assert!(why.contains("no longer in the library"), "{why}");

    // A team that uses it, with a stage that names it.
    let team = TeamDesign {
        stages: vec![Stage {
            name: "Ship".into(),
            workers: vec!["pr-merger".into()],
            back_to: None,
            max_rounds: 3,
            closing: false,
            at: None,
        }],
        library: vec![id],
        ..TeamDesign::default()
    };
    let card = f.create_with("Add search", team, false).await;

    // Renamed in the library, it is the same agent to that team, under its new name.
    f.hub.command(Command::SaveAgent {
        id: Some(id),
        draft: on_codex("merger"),
        request: None,
    });
    let stages = f
        .next(|change| match change {
            Change::Board { cards } => cards
                .iter()
                .find(|c| c.id == card && c.team.stages[0].workers == ["merger"])
                .map(|c| c.team.stages.clone()),
            _ => None,
        })
        .await;
    assert_eq!(stages.len(), 1);

    // It is there when the application is next opened.
    f.hub.shutdown().await;
    let hub = start(&f.dir);
    let snapshot = hub.snapshot().await.unwrap();
    assert_eq!(snapshot.agents.len(), 1);
    assert_eq!(snapshot.agents[0].name, "merger");
    assert_eq!(snapshot.cards[0].team.library, [id]);

    // Taken out of the library, it is out of the team as well.
    let mut updates = hub.subscribe();
    hub.command(Command::DeleteAgent { id });
    let team = loop {
        if let Change::Board { cards } = updates.recv().await.unwrap().change {
            break cards[0].team.clone();
        }
    };
    assert!(team.library.is_empty());
    assert!(team.stages[0].workers.is_empty());
    assert!(hub.snapshot().await.unwrap().agents.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_feature_is_started_with_the_library_agents_its_team_uses() {
    let mut f = fixture();
    // One for whichever provider the feature runs on, and one for another, to wrap the work up.
    f.save_agent(None, agent("docs")).await;
    let closer = AgentDraft {
        place: Place::AtEnd,
        ..on_codex("pr-merger")
    };
    let library = f.save_agent(None, closer).await;
    let ids: Vec<u64> = library.iter().map(|agent| agent.id).collect();
    let card = f.started_with("Add search", ids).await;

    let spec = f.spawned.lock().unwrap()[0].clone();
    let names =
        |roles: &[Role]| -> Vec<String> { roles.iter().map(|role| role.name.clone()).collect() };
    // The one on the feature's own provider is a worker of the architect's like any other.
    assert_eq!(names(&spec.team), ["builder", "docs"]);
    // Followed by the person's own words, which every worker of a feature is handed.
    assert!(
        spec.team[1]
            .instructions
            .starts_with("You merge.\n\nWhat the person asked for")
    );
    // The other is not its CLI's to start: the architect is told how to hand it a task.
    assert_eq!(names(&spec.outside), ["pr-merger"]);
    let told = spec.instructions.unwrap();
    assert!(told.contains("call the hand_to_worker tool"), "{told}");
    assert!(
        told.contains("- pr-merger (runs on Fake): Merges what is approved."),
        "{told}"
    );
    // And it wraps the work up: the last stage is its own.
    assert_eq!(
        spec.stages,
        [Stage {
            name: CLOSING_STAGE.into(),
            workers: vec!["pr-merger".into()],
            back_to: None,
            max_rounds: 3,
            closing: true,
            at: None,
        }]
    );
    // All of them are in the tree before any has been given work.
    let (nodes, _) = f.agents_of(card).await;
    for name in ["builder", "docs", "pr-merger"] {
        assert_eq!(node_of(&nodes, name).state, NodeState::Planned, "{name}");
    }
    assert_eq!(node_of(&nodes, "pr-merger").stage, Some(0));
    // The card itself is as it was made: what it is staffed with is worked out at each start.
    let saved = f.hub.snapshot().await.unwrap().cards[0].clone();
    assert_eq!(names(&saved.team.workers), ["builder"]);
    assert!(saved.team.stages.is_empty());

    // The architect hands the library's agent a task, and it runs as the library has it: on
    // its own provider and model, with its own instructions.
    let task =
        json!({ "worker": "PR-Merger", "task": "Merge what is approved.\nReport the numbers." });
    let report = call_tool(&f.tools_of(0), "hand_to_worker", task)
        .await
        .unwrap();
    assert!(
        report.starts_with("Report from pr-merger (on Fake)."),
        "{report}"
    );
    assert!(
        report.ends_with("Done: Merge what is approved."),
        "{report}"
    );
    let ran = f.on_codex.lock().unwrap().clone();
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].model.as_deref(), Some("gpt-small"));
    assert_eq!(ran[0].effort.as_deref(), Some("low"));
    assert!(
        ran[0]
            .instructions
            .as_deref()
            .unwrap()
            .starts_with("You merge.")
    );
    // It shows in the feature's tree as the agent it is, in the stage that is its own.
    let run = f
        .run_where(|run| node_of(&run.nodes, "pr-merger").state == NodeState::Done)
        .await;
    assert_eq!(
        node_of(&run.nodes, "pr-merger").title,
        "Merge what is approved."
    );
    assert_eq!(run.plan.unwrap().current, Some(0));

    // Changed in the library, it is what the next feature to start is given.
    let changed = AgentDraft {
        instructions: "You merge, and say so.".into(),
        ..agent("docs")
    };
    f.save_agent(Some(1), changed).await;
    f.started_with("Add filters", vec![1]).await;
    let next = f.spawned.lock().unwrap()[1].clone();
    assert!(
        next.team[1]
            .instructions
            .starts_with("You merge, and say so.\n\n")
    );

    // A feature that uses none of them is started as it always was.
    f.finished("Fix a typo").await;
    let plain = f.spawned.lock().unwrap()[2].clone();
    assert!(plain.team.is_empty() && plain.outside.is_empty() && plain.stages.is_empty());
    assert!(
        !plain
            .instructions
            .unwrap_or_default()
            .contains("Some workers of your team")
    );
}

#[tokio::test(start_paused = true)]
async fn a_library_agent_on_a_provider_that_is_gone_keeps_the_feature_from_starting() {
    let mut f = fixture();
    let library = f.save_agent(None, on_codex("pr-merger")).await;
    let id = library[0].id;
    // Saved while its provider was there, and pointed at one that is not by hand, as a board
    // file carried over from another machine would have it.
    f.hub.shutdown().await;
    let path = f.dir.path().join("board.json");
    let board = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        board.replace("\"provider\": \"codex\"", "\"provider\": \"nowhere\""),
    )
    .unwrap();
    let hub = start(&f.dir);
    let mut updates = hub.subscribe();
    hub.command(Command::CreateCard {
        draft: CardDraft {
            team: TeamDesign {
                library: vec![id],
                ..TeamDesign::default()
            },
            ..draft("Lost")
        },
        start: true,
    });
    let why = loop {
        if let Change::Notice { text, .. } = updates.recv().await.unwrap().change {
            break text;
        }
    };
    assert!(
        why.contains("\"pr-merger\" is set to run on \"nowhere\""),
        "{why}"
    );
}

#[tokio::test(start_paused = true)]
async fn new_features_are_given_the_library_agents_meant_for_every_feature() {
    let mut f = fixture();
    let always = AgentDraft {
        every_feature: true,
        place: Place::AtEnd,
        ..agent("pr-merger")
    };
    let library = f.save_agent(None, always).await;
    let library = f
        .save_agent(None, agent("docs"))
        .await
        .len()
        .max(library.len());
    assert_eq!(library, 2);

    // A team the architect proposes comes with them.
    f.suggest(1, "Add search", "claude");
    let team = f
        .next(|change| match change {
            Change::TeamSuggested { team, .. } => team.clone(),
            _ => None,
        })
        .await;
    assert_eq!(team.library, [1]);

    // So does a feature an agent adds with Arbor's tools.
    f.finished("Add search").await;
    let added = json!({ "title": "Add filters", "description": "Filter the results." });
    call_tool(&f.tools_of(1), "add_feature", added)
        .await
        .unwrap();
    let card = f
        .next(|change| match change {
            Change::Board { cards } => cards.iter().find(|c| c.title == "Add filters").cloned(),
            _ => None,
        })
        .await;
    assert_eq!(card.team.library, [1]);
}
