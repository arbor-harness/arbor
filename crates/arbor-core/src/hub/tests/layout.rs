//! An architect that was left to decide what help its feature needs, laying the rest of the
//! work out for itself with its tool.

use super::*;
use crate::agent::{Role, Stage};
use crate::workflow::WorkflowDraft;

const TOOL: &str = "lay_out_work";

/// Build, then a review that sends the work back: what an architect asks for.
fn build_then_review() -> Value {
    json!({
        "why": "It touches every adapter, and a mistake would lose conversations.",
        "learned": "The adapters are in src/adapters, one file each.",
        "workers": [
            { "name": "builder", "description": "Makes the change.", "instructions": "You build.", "model": "small" },
            { "name": "reviewer", "description": "Reviews the change." },
        ],
        "stages": [
            { "name": "Build", "workers": ["builder"] },
            { "name": "Review", "workers": ["Reviewer"], "back_to": "build", "max_rounds": 2 },
        ],
    })
}

/// The names of the tools the agent given `server` is listed.
async fn listed(server: &ToolServer) -> Vec<String> {
    let (url, auth) = reach(server);
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let (status, reply) = post(url, &[("Authorization", auth)], &list).await;
    assert_eq!(status, 200, "{reply}");
    reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect()
}

/// Where in `said` the first notice with `part` in it is.
fn notice_at(said: &[Entry], part: &str) -> usize {
    said.iter()
        .position(|entry| matches!(entry, Entry::Notice { text, .. } if text.contains(part)))
        .unwrap_or_else(|| panic!("no notice says {part:?}: {said:?}"))
}

/// What the architect answered with `part` in it.
fn answer(said: &[Entry], part: &str) -> Option<String> {
    said.iter().find_map(|entry| match entry {
        Entry::Text { text, .. } if text.contains(part) => Some(text.clone()),
        _ => None,
    })
}

/// Wait until the architect of `card` has answered with `part` in what it says, for that.
async fn answered(f: &Fixture, card: u64, part: &str) -> String {
    let waiting = async {
        loop {
            if let Some(said) = answer(&f.root_entries(card).await, part) {
                return said;
            }
            tokio::time::sleep(THINKING).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .unwrap_or_else(|_| panic!("the architect never said {part:?}"))
}

/// Wait until the only card is the person's to look at, with nothing under way.
async fn in_review(f: &Fixture) -> Snapshot {
    let waiting = async {
        loop {
            let snapshot = f.hub.snapshot().await.unwrap();
            if snapshot.cards[0].column == Column::Review
                && snapshot.runs[0].run.status == RunStatus::Idle
            {
                return snapshot;
            }
            tokio::time::sleep(THINKING).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .expect("the feature was never handed over")
}

/// A hub whose only provider is called `name`, as a fixture.
fn only(name: &'static str) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let spawned: Arc<Mutex<Vec<AgentSpec>>> = Arc::default();
    let hub = Hub::start(HubConfig {
        providers: vec![Arc::new(FakeProvider {
            name,
            of: None,
            label: "Fake",
            spawned: spawned.clone(),
        })],
        store: dir.path().join("board.json"),
        default_cwd: dir.path().display().to_string(),
    });
    Fixture {
        updates: hub.subscribe(),
        hub,
        dir,
        spawned,
        on_codex: Arc::default(),
    }
}

#[tokio::test]
async fn an_architect_left_to_decide_lays_the_rest_out_and_carries_on_as_that_team() {
    let mut f = fixture();
    f.providers_ready().await;
    let card = f.finished("Rework the adapters").await;
    let alone = f.tools_of(0);
    // It is told it may, and how, and is listed the tool.
    let told = f.spawned.lock().unwrap()[0].instructions.clone().unwrap();
    assert!(
        told.contains("call the lay_out_work tool of the arbor tools"),
        "{told}"
    );
    assert!(listed(&alone).await.contains(&TOOL.to_owned()));

    // Asked for in the middle of a turn, the layout is saved and waits for the turn to end.
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id: card.id,
        text: "Now the rest".into(),
    });
    f.run_where(|run| run.status == RunStatus::Working).await;
    let said = call_tool(&alone, TOOL, build_then_review()).await.unwrap();
    assert!(
        said.starts_with("The work is laid out in the stages Build → Review."),
        "{said}"
    );
    assert!(said.contains("end your turn now"), "{said}");
    let snapshot = f.hub.snapshot().await.unwrap();
    let team = &snapshot.cards[0].team;
    let names: Vec<&str> = team.workers.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["builder", "reviewer"]);
    assert_eq!(team.workers[0].model.as_deref(), Some("small"));
    assert_eq!(team.stages.len(), 2);
    // Its stages name the workers as the team does, and the review goes back to the build.
    assert_eq!(team.stages[1].workers, ["reviewer"]);
    assert_eq!(
        (team.stages[1].back_to, team.stages[1].max_rounds),
        (Some(0), 2)
    );
    assert_eq!(
        snapshot.cards[0].found.as_deref(),
        Some("The adapters are in src/adapters, one file each.")
    );
    // It is this feature's only: no workflow was kept of it.
    assert!(snapshot.workflows.is_empty());
    assert!(snapshot.runs[0].run.switching);
    assert_eq!(f.spawned.lock().unwrap().len(), 1);

    // The turn ending hands nothing over: the feature stays where the work is, and its
    // agents are started again as the team, in the conversation they had.
    f.run_where(|run| run.status == RunStatus::Idle && run.switching)
        .await;
    let snapshot = f.hub.snapshot().await.unwrap();
    assert_eq!(snapshot.cards[0].column, Column::InProgress);
    f.run_where(|run| !run.switching && run.live).await;
    let spawned = f.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].resume.as_deref(), Some("conversation-1"));
    let names: Vec<&str> = spawned[1].team.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["builder", "reviewer"]);
    assert_eq!(spawned[1].stages.len(), 2);
    // Each worker starts from what the architect had found out.
    for worker in &spawned[1].team {
        assert!(
            worker
                .instructions
                .contains("Work from it, and do not look it up again:\nThe adapters are in"),
            "{worker:?}"
        );
    }
    assert!(spawned[1].team[0].instructions.starts_with("You build."));
    // It leads a team now: it is told so, and no longer how to bring in help on its own, and
    // it is not offered the tool again.
    let told = spawned[1].instructions.clone().unwrap();
    assert!(told.contains(crate::forward::ARCHITECT), "{told}");
    assert!(
        !told.contains("Help you can bring in") && !told.contains(TOOL),
        "{told}"
    );
    let team = spawned[1].tool_servers[0].clone();
    assert!(!listed(&team).await.contains(&TOOL.to_owned()));
    let why = call_tool(&team, TOOL, build_then_review())
        .await
        .unwrap_err();
    assert!(why.contains("has a team already"), "{why}");

    // Told that the team is there, it carries on. This CLI is briefed again when it starts,
    // so the handover says no more of the team than that.
    let handed = answered(&f, card.id, "The work is laid out as you asked").await;
    assert!(
        handed.contains("Your instructions now describe that team") && handed.contains("Carry on"),
        "{handed}"
    );
    in_review(&f).await;

    // The run follows the stages: work done in the first is not handed over until the last
    // has seen it, which the architect is sent back for.
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id: card.id,
        text: "Build it, and skip the review".into(),
    });
    f.told(card.id, "run the plan's last stage").await;
    let snapshot = in_review(&f).await;
    let run = &snapshot.runs[0].run;
    let plan = run.plan.as_ref().expect("the stages it laid out");
    assert_eq!(
        (plan.begun.as_slice(), plan.current),
        ([1, 1].as_slice(), Some(1))
    );
    // The team is in the picture, each worker in its stage.
    let stage_of = |role: &str| {
        run.nodes
            .iter()
            .find(|node| node.role.as_deref() == Some(role))
            .unwrap_or_else(|| panic!("{role} is not in the tree"))
            .stage
    };
    assert_eq!(
        (stage_of("builder"), stage_of("reviewer")),
        (Some(0), Some(1))
    );

    // One terminal throughout, in order: what was said before, the layout and its reason,
    // the agents coming back, and the review Arbor asked for.
    let said = f.root_entries(card.id).await;
    assert!(matches!(&said[0], Entry::User { text, .. } if text.starts_with("Rework")));
    let laid_out = notice_at(
        &said,
        "The architect laid the rest of the work out itself, in the stages Build → Review. Its \
         reason: It touches every adapter, and a mistake would lose conversations.",
    );
    let back = notice_at(
        &said,
        "The agents are back, as the team the architect laid out.",
    );
    let reviewed = notice_at(&said, "run the plan's last stage");
    assert!(laid_out < back && back < reviewed, "{said:?}");
}

#[tokio::test]
async fn a_layout_that_cannot_be_used_is_refused_with_the_reason_and_the_work_goes_on() {
    let mut f = fixture();
    let card = f.finished("Rework the adapters").await;
    let alone = f.tools_of(0);
    let refused = |arguments: Value| {
        let alone = alone.clone();
        async move { call_tool(&alone, TOOL, arguments).await.unwrap_err() }
    };

    // A stage for a worker the team does not have.
    let mut nobody = build_then_review();
    nobody["stages"][0]["workers"] = json!(["nobody"]);
    let why = refused(nobody).await;
    assert!(why.contains("not in the team"), "{why}");
    assert!(why.contains("Nothing was changed. Carry on"), "{why}");
    // A review that goes back to a stage after it.
    let mut forward = build_then_review();
    forward["stages"][0]["back_to"] = json!("Review");
    let why = refused(forward).await;
    assert!(why.starts_with("That layout cannot be used."), "{why}");
    // A worker with no description, a provider that is not there, and no reason given.
    let mut unsaid = build_then_review();
    unsaid["workers"][1]["description"] = json!("");
    let why = refused(unsaid).await;
    assert!(why.contains("needs a description"), "{why}");
    let mut nowhere = build_then_review();
    nowhere["workers"][1]["runs_on"] = json!("nowhere");
    refused(nowhere).await;
    let mut no_reason = build_then_review();
    no_reason["why"] = json!(" ");
    let why = refused(no_reason).await;
    assert!(why.contains("why this work needs laying out"), "{why}");
    // Neither a workflow nor workers, both at once, and a workflow there is not.
    let why = refused(json!({ "why": "It is large." })).await;
    assert!(why.contains("A layout needs workers"), "{why}");
    let mut both = build_then_review();
    both["workflow"] = json!("Build and review");
    let why = refused(both).await;
    assert!(why.contains("not both"), "{why}");
    let why = refused(json!({ "why": "It is large.", "workflow": "Build and review" })).await;
    assert!(why.contains("keeps no workflows yet"), "{why}");

    // Nothing came of any of it: the feature is as it was, and its agents go on.
    let snapshot = f.hub.snapshot().await.unwrap();
    assert_eq!(snapshot.cards[0].team, TeamDesign::default());
    assert_eq!(snapshot.cards[0].found, None);
    assert!(!snapshot.runs[0].run.switching && snapshot.runs[0].run.live);
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id: card.id,
        text: "Carry on".into(),
    });
    f.card_in(Column::InProgress).await;
    f.card_in(Column::Review).await;
    assert_eq!(f.spawned.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_work_is_not_laid_out_while_a_helper_is_running() {
    let mut f = fixture();
    // Its architect hands a task to a helper and is still waiting on it.
    f.create("It never finishes", true).await;
    f.run_where(|run| {
        run.nodes
            .iter()
            .any(|node| node.parent.is_some() && node.state == NodeState::Working)
    })
    .await;
    let why = call_tool(&f.tools_of(0), TOOL, build_then_review())
        .await
        .unwrap_err();
    assert!(why.contains("A helper of yours is still at work"), "{why}");
    let snapshot = f.hub.snapshot().await.unwrap();
    assert_eq!(snapshot.cards[0].team, TeamDesign::default());
    assert!(!snapshot.runs[0].run.switching);
}

#[tokio::test]
async fn an_architect_with_a_team_is_not_offered_the_tool() {
    let mut f = fixture();
    f.providers_ready().await;
    // One the person gave a worker.
    f.hub.command(Command::CreateCard {
        draft: with_builder("claude", "Add search"),
        start: true,
    });
    f.card_in(Column::Review).await;
    // And one they gave stages to work through by itself.
    let stage = Stage {
        name: "Build".into(),
        workers: Vec::new(),
        back_to: None,
        max_rounds: 2,
        closing: false,
        at: None,
    };
    f.hub.command(Command::CreateCard {
        draft: CardDraft {
            team: TeamDesign {
                stages: vec![stage],
                ..TeamDesign::default()
            },
            ..draft("Add filters")
        },
        start: true,
    });
    f.next(|change| match change {
        Change::Board { cards } => (cards.len() == 2
            && cards.iter().all(|card| card.column == Column::Review))
        .then_some(()),
        _ => None,
    })
    .await;
    let teams: Vec<TeamDesign> = {
        let snapshot = f.hub.snapshot().await.unwrap();
        snapshot
            .cards
            .iter()
            .map(|card| card.team.clone())
            .collect()
    };
    for nth in 0..2 {
        let theirs = f.tools_of(nth);
        let tools = listed(&theirs).await;
        assert!(!tools.contains(&TOOL.to_owned()), "{tools:?}");
        // The rest is there as ever.
        assert!(tools.contains(&"note_progress".to_owned()), "{tools:?}");
        let told = f.spawned.lock().unwrap()[nth].instructions.clone().unwrap();
        assert!(!told.contains(TOOL), "{told}");
        // Called all the same, it is refused, and the team stays the person's.
        let why = call_tool(&theirs, TOOL, build_then_review())
            .await
            .unwrap_err();
        assert!(why.contains("has a team already"), "{why}");
    }
    let snapshot = f.hub.snapshot().await.unwrap();
    let after: Vec<TeamDesign> = snapshot
        .cards
        .iter()
        .map(|card| card.team.clone())
        .collect();
    assert_eq!(after, teams);
    assert!(snapshot.runs.iter().all(|run| !run.run.switching));
}

#[tokio::test]
async fn a_layout_by_a_saved_workflow_is_the_team_picking_it_by_hand_gives() {
    let mut f = fixture();
    let worker = |name: &str| Role {
        name: name.into(),
        description: format!("What {name} does."),
        instructions: String::new(),
        model: Some("small".into()),
        effort: None,
        runs_on: None,
    };
    let stage = |name: &str, worker: &str, back_to| Stage {
        name: name.into(),
        workers: vec![worker.into()],
        back_to,
        max_rounds: 2,
        closing: false,
        at: None,
    };
    f.hub.command(Command::SaveWorkflow {
        id: None,
        draft: WorkflowDraft {
            name: "Build and review".into(),
            description: "For changes that want a second pair of eyes.".into(),
            team: TeamDesign {
                workers: vec![worker("builder"), worker("reviewer")],
                stages: vec![
                    stage("Build", "builder", None),
                    stage("Review", "reviewer", Some(0)),
                ],
                ..TeamDesign::default()
            },
        },
        request: None,
    });
    let kept = f
        .next(|change| match change {
            Change::Workflows { workflows } => Some(workflows.clone()),
            _ => None,
        })
        .await;
    let card = f.finished("Rework the adapters").await;
    let said = call_tool(
        &f.tools_of(0),
        TOOL,
        json!({ "workflow": "build and review", "why": "It wants a second pair of eyes." }),
    )
    .await
    .unwrap();
    assert!(said.contains("in the stages Build → Review"), "{said}");
    let snapshot = f.hub.snapshot().await.unwrap();
    assert_eq!(snapshot.cards[0].team, kept[0].team_for(&card.team, true));
    assert_eq!(snapshot.cards[0].team.workflow, Some(kept[0].id));
    // The person's workflows are as they were.
    assert_eq!(snapshot.workflows, kept);
    assert!(noticed(
        &f.root_entries(card.id).await,
        "The architect laid the rest of the work out by your workflow \"Build and review\", in \
         the stages Build → Review. Its reason: It wants a second pair of eyes."
    ));
    f.run_where(|run| run.switching).await;
    f.run_where(|run| !run.switching && run.live).await;
    assert_eq!(f.spawned.lock().unwrap()[1].stages, kept[0].team.stages);
}

#[tokio::test]
async fn the_agents_come_back_as_the_team_in_the_same_conversation_on_every_provider() {
    for provider in ["claude", "codex", "gemini"] {
        let mut f = only(provider);
        f.hub.command(Command::CreateCard {
            draft: on(provider, "Rework the adapters"),
            start: true,
        });
        let card = f.card_in(Column::Review).await;
        call_tool(&f.tools_of(0), TOOL, build_then_review())
            .await
            .unwrap();
        f.run_where(|run| run.switching).await;
        f.run_where(|run| !run.switching && run.live).await;
        // A CLI that is told its brief once, when a conversation begins, is told of its team
        // in the conversation; one briefed each time it starts only that the team is there.
        let handed = answered(&f, card.id, "The work is laid out as you asked").await;
        let said_here = handed.contains("This is what your instructions say of it.");
        assert_eq!(said_here, provider != "claude", "{provider}: {handed}");
        in_review(&f).await;

        let spawned = f.spawned.lock().unwrap().clone();
        assert_eq!(spawned.len(), 2, "{provider}");
        assert_eq!(
            spawned[1].resume.as_deref(),
            Some("conversation-1"),
            "{provider}"
        );
        assert_eq!(spawned[1].team.len(), 2, "{provider}");
        assert_eq!(spawned[1].stages.len(), 2, "{provider}");
        // One card and one session, with everything said in the one terminal.
        let snapshot = f.hub.snapshot().await.unwrap();
        assert_eq!((snapshot.cards.len(), snapshot.runs.len()), (1, 1));
        assert_eq!(snapshot.cards[0].session.as_deref(), Some("conversation-1"));
        let said = f.root_entries(card.id).await;
        assert!(matches!(&said[0], Entry::User { text, .. } if text.starts_with("Rework")));
        let laid_out = notice_at(&said, "The architect laid the rest of the work out itself");
        let back = notice_at(
            &said,
            "The agents are back, as the team the architect laid out.",
        );
        assert!(laid_out < back, "{provider}: {said:?}");
    }
}

#[tokio::test]
async fn an_architect_laying_out_a_large_team_is_told_what_that_costs() {
    let mut f = fixture();
    f.providers_ready().await;
    f.finished("Rework the adapters").await;
    let workers: Vec<Value> = (1..=6)
        .map(|n| json!({ "name": format!("builder-{n}"), "description": "Builds." }))
        .collect();
    let large = json!({ "why": "There is a lot of it.", "workers": workers });
    let said = call_tool(&f.tools_of(0), TOOL, large).await.unwrap();
    assert!(
        said.contains("larger teams leave more of their workers idle"),
        "{said}"
    );
}
