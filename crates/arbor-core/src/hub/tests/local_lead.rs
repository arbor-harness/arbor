//! A local model at the head of a team: a feature, a workflow, and a schedule's run of one led
//! by a model on the person's own computer, with workers that are local models too. The model
//! servers are stand-ins.

use super::local_models::{offered, tried_well, with_servers};
use super::*;
use crate::local::stand_in::{self, StandIn, Turn};
use crate::workflow::WorkflowDraft;

/// A team led by the local model `lead`, with one worker that runs on the local model
/// `worker`, or on the lead's own with none.
fn led_by(lead: &str, worker: Option<&str>, title: &str) -> CardDraft {
    CardDraft {
        team: TeamDesign {
            provider: "local".into(),
            architect_model: Some(lead.into()),
            workers: vec![Role {
                name: "builder".into(),
                description: "Builds what it is asked to.".into(),
                instructions: "You build.".into(),
                model: worker.map(str::to_owned),
                effort: None,
                runs_on: None,
            }],
            ..TeamDesign::default()
        },
        permission_mode: PermissionMode::Bypass,
        ..draft(title)
    }
}

/// What the architect said, as its terminal shows it.
fn said(entries: &[Entry], part: &str) -> bool {
    entries.iter().any(|entry| {
        matches!(entry, Entry::Text { kind: TextKind::Assistant, text, .. } if text.contains(part))
    })
}

/// Everything the model was shown the last time it was asked, as one text.
fn last_shown(server: &StandIn) -> String {
    server.asked().last().unwrap()["messages"].to_string()
}

impl Fixture {
    /// Wait until `server` has `left` answers left to give and the card `id` is waiting for
    /// the person again.
    async fn answered(&mut self, id: u64, server: &StandIn, left: usize) {
        let waiting = async {
            loop {
                let snapshot = self.hub.snapshot().await.unwrap();
                let idle = snapshot
                    .runs
                    .iter()
                    .any(|run| run.card == id && run.run.live && run.run.status == RunStatus::Idle);
                if idle && server.left() == left {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .expect("it never answered");
    }

    /// Wait until the card `id` is waiting for the person, its turn over.
    async fn idle(&mut self, id: u64) -> RunView {
        self.next(|change| match change {
            Change::Run { card, run }
                if *card == id && run.live && run.status == RunStatus::Idle =>
            {
                Some(run.as_ref().clone())
            }
            _ => None,
        })
        .await
    }
}

#[tokio::test]
async fn a_feature_led_by_a_local_model_hands_work_to_a_local_worker_and_carries_on() {
    let mut f = fixture();
    let mut boss = tried_well();
    boss.extend([
        Turn::calls_saying(
            "Looking first.",
            &[("run", json!({ "command": "echo looked" }))],
        ),
        Turn::calls(&[(
            "hand_to_worker",
            json!({ "worker": "builder", "task": "Make made.txt with the word made in it." }),
        )]),
        Turn::says("The builder made made.txt."),
        Turn::says("The tests are next."),
        Turn::says("Back, and where I was."),
    ]);
    let boss = stand_in::serve(boss);
    let mut helper = tried_well();
    helper.extend([
        Turn::calls(&[("run", json!({ "command": "echo made > made.txt" }))]),
        Turn::says("Made made.txt."),
    ]);
    let helper = stand_in::serve(helper);
    f.with_local("boss", &boss).await;
    f.with_local("helper", &helper).await;

    f.hub.command(Command::CreateCard {
        draft: led_by("boss", Some("helper"), "Add search"),
        start: true,
    });
    let card = f
        .next(|change| match change {
            Change::Board { cards } => cards
                .iter()
                .find(|c| c.title == "Add search" && c.column == Column::Review)
                .cloned(),
            _ => None,
        })
        .await;
    // The worker did its task, on its own model, and the lead was told what came of it.
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("made.txt")).unwrap(),
        "made\n"
    );
    assert_eq!((boss.left(), helper.left()), (2, 0));
    let shown = last_shown(&boss);
    assert!(
        shown.contains("From your worker builder, which runs on a local model.")
            && shown.contains("Made made.txt."),
        "{shown}"
    );
    // It was offered its own four tools and four of Arbor's, and told of its worker.
    let asked = &boss.asked()[3];
    let mut tools: Vec<&str> = asked["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    tools.sort_unstable();
    assert_eq!(
        tools,
        [
            "edit",
            "hand_to_worker",
            "local_task",
            "note_progress",
            "note_shipped",
            "read",
            "run",
            "write"
        ]
    );
    let system = asked["messages"][0]["content"].as_str().unwrap();
    assert!(
        system.contains("You lead the work on a feature"),
        "{system}"
    );
    assert!(
        system.contains("- builder (runs on the local model helper"),
        "{system}"
    );
    assert_eq!(
        asked["messages"][1]["content"],
        "Add search\n\nThe details."
    );

    // What it did is in the session: its words, its tools, and its worker in the tree.
    let entries = f.root_entries(card.id).await;
    assert!(said(&entries, "The builder made made.txt."));
    let tools: Vec<&str> = entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Tool { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(tools, ["Bash", "hand_to_worker"]);
    let snapshot = f.hub.snapshot().await.unwrap();
    let run = snapshot
        .runs
        .iter()
        .find(|run| run.card == card.id)
        .unwrap();
    let builder = run
        .run
        .nodes
        .iter()
        .find(|node| node.role.as_deref() == Some("builder") && node.model.is_some())
        .expect("the worker in the tree");
    assert_eq!(builder.model.as_deref(), Some("stand-in (local)"));
    assert_eq!(
        run.run.info.as_ref().and_then(|info| info.model.as_deref()),
        Some("stand-in (local)")
    );

    // Its conversation is kept, and the next message carries it on.
    let session = card.session.clone().expect("a conversation to go on with");
    assert!(session.starts_with("local-"), "{session}");
    let kept = f
        .dir
        .path()
        .join("local-sessions")
        .join(format!("{session}.json"));
    assert!(kept.is_file());
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id: card.id,
        text: "And the tests?".into(),
    });
    f.answered(card.id, &boss, 1).await;
    let shown = last_shown(&boss);
    assert!(
        shown.contains("Add search") && shown.contains("And the tests?"),
        "{shown}"
    );

    // Stopped and continued, it picks the kept conversation up.
    f.hub.command(Command::StopCard { id: card.id });
    f.next(|change| match change {
        Change::Run { card: id, run } if *id == card.id && !run.live => Some(()),
        _ => None,
    })
    .await;
    f.hub.command(Command::ContinueCard { id: card.id });
    f.idle(card.id).await;
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id: card.id,
        text: "Are you back?".into(),
    });
    f.answered(card.id, &boss, 0).await;
    let shown = last_shown(&boss);
    assert!(
        shown.contains("And the tests?") && shown.contains("Are you back?"),
        "{shown}"
    );
    assert_eq!(boss.left(), 0);
    let entries = f.root_entries(card.id).await;
    assert!(said(&entries, "Back, and where I was."));
    let again = f.hub.snapshot().await.unwrap().cards[0].clone();
    assert_eq!(again.session.as_deref(), Some(session.as_str()));
}

#[tokio::test]
async fn a_local_lead_is_given_the_persons_tool_servers_after_arbors_own() {
    let mut f = fixture();
    let scripts = tempfile::tempdir().unwrap();
    with_servers(&mut f, scripts.path()).await;
    let mut boss = tried_well();
    boss.extend([
        Turn::calls(&[("mcp__notes__search", json!({ "text": "cats" }))]),
        Turn::says("Found cats."),
    ]);
    let boss = stand_in::serve(boss);
    f.with_local("boss", &boss).await;
    f.hub.command(Command::CreateCard {
        draft: led_by("boss", None, "Find cats"),
        start: true,
    });
    f.next(|change| match change {
        Change::Board { cards } => cards
            .iter()
            .find(|c| c.title == "Find cats" && c.column == Column::Review)
            .cloned(),
        _ => None,
    })
    .await;

    // Its own four tools, then Arbor's, then those of the server that is switched on.
    let tools = offered(&boss, 3);
    assert_eq!(tools[..4], ["run", "read", "write", "edit"]);
    let theirs = tools
        .iter()
        .position(|tool| tool.starts_with("mcp__"))
        .unwrap();
    assert!(
        tools[4..theirs].contains(&"hand_to_worker".to_owned()),
        "{tools:?}"
    );
    assert!(
        tools[4..theirs]
            .iter()
            .all(|tool| crate::local::lead::LEAD_TOOLS.contains(&tool.as_str()))
    );
    assert!(
        tools[theirs..]
            .iter()
            .all(|tool| tool.starts_with("mcp__notes__")),
        "{tools:?}"
    );
    let standing = boss.asked()[3]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        standing.contains("`mcp__notes__...` from notes"),
        "{standing}"
    );
    assert!(last_shown(&boss).contains("found: cats"));
}

#[tokio::test]
async fn a_feature_whose_local_lead_is_not_set_up_says_why() {
    let mut f = fixture();
    f.hub.command(Command::CreateCard {
        draft: led_by("ghost", None, "Haunted"),
        start: true,
    });
    let why = f.notice().await;
    assert_eq!(
        why,
        "Cannot start \"Haunted\": it is set to be led by the local model \"ghost\", which is \
         not set up."
    );

    let mut nobody = led_by("ghost", None, "Unled");
    nobody.team.architect_model = None;
    f.hub.command(Command::CreateCard {
        draft: nobody,
        start: true,
    });
    let why = f.notice().await;
    assert!(
        why.contains("led by a local model, and none is set up"),
        "{why}"
    );

    // Two to choose from, and none chosen.
    let one = stand_in::serve(tried_well());
    let other = stand_in::serve(tried_well());
    f.with_local("one", &one).await;
    f.with_local("other", &other).await;
    let mut unsure = led_by("ghost", None, "Unsure");
    unsure.team.architect_model = None;
    f.hub.command(Command::CreateCard {
        draft: unsure,
        start: true,
    });
    let why = f.notice().await;
    assert!(
        why.ends_with("but not which. Choose one of: one, other."),
        "{why}"
    );
}

#[tokio::test]
async fn a_workflow_kept_with_a_local_lead_leads_the_features_that_follow_it() {
    let mut f = fixture();
    let mut boss = tried_well();
    boss.push(Turn::says("Done, on my own."));
    let boss = stand_in::serve(boss);
    f.with_local("boss", &boss).await;
    let outside = outside_of(&mut f, true).await;

    let workflow = json!({
        "name": "Free",
        "description": "Costs nothing.",
        "provider": "local",
        "architect_model": "BOSS",
        "workers": [{ "name": "builder", "description": "Builds." }],
    });
    call_tool(&outside, "add_workflow", workflow).await.unwrap();
    let kept = f.hub.snapshot().await.unwrap().workflows[0].clone();
    assert_eq!(
        (
            kept.team.provider.as_str(),
            kept.team.architect_model.as_deref()
        ),
        ("local", Some("boss"))
    );

    let feature =
        json!({ "title": "Tidy", "description": "Tidy up.", "workflow": "Free", "start": true });
    let added = call_tool(&outside, "add_feature", feature).await.unwrap();
    assert!(
        added.contains("a team of agents has started on it"),
        "{added}"
    );
    let card = f
        .next(|change| match change {
            Change::Board { cards } => cards
                .iter()
                .find(|c| c.title == "Tidy" && c.column == Column::Review)
                .cloned(),
            _ => None,
        })
        .await;
    assert_eq!(card.team.provider, "local");
    assert_eq!(card.team.architect_model.as_deref(), Some("boss"));
    assert!(said(&f.root_entries(card.id).await, "Done, on my own."));
    assert_eq!(boss.left(), 0);
    // No CLI was asked to lead it.
    assert!(f.spawned.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_schedule_runs_a_workflow_a_local_model_leads_on_that_model() {
    let mut f = fixture();
    let mut boss = tried_well();
    boss.push(Turn::says("Nothing needed updating."));
    let boss = stand_in::serve(boss);
    f.with_local("boss", &boss).await;
    let workflow = f
        .kept_workflow(WorkflowDraft {
            name: "Free check".into(),
            description: "A check that costs nothing.".into(),
            team: TeamDesign {
                provider: "local".into(),
                architect_model: Some("boss".into()),
                workers: vec![Role {
                    name: "checker".into(),
                    description: "Checks.".into(),
                    instructions: String::new(),
                    model: None,
                    effort: None,
                    runs_on: None,
                }],
                ..TeamDesign::default()
            },
        })
        .await;
    f.hub
        .command(f.team_job(workflow, "See whether anything needs updating."));
    let made = f.schedule_when(|_| true).await;
    f.hub.command(Command::RunSchedule {
        id: made.schedule.id,
    });
    let done = f.schedule_when(|s| s.schedule.last_run.is_some()).await;
    let run = done.schedule.last_run.unwrap();
    assert!(run.delivered, "{}", run.note);
    assert!(
        run.report
            .as_deref()
            .is_some_and(|report| report.contains("Nothing needed updating.")),
        "{run:?}"
    );
    assert_eq!(boss.left(), 0);
    let shown = last_shown(&boss);
    assert!(
        shown.contains("See whether anything needs updating."),
        "{shown}"
    );
    // Its worker is the lead's own, on the lead's model, and no CLI ran any of it.
    assert!(
        shown.contains("- checker (runs on the local model boss"),
        "{shown}"
    );
    assert!(f.spawned.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_local_model_can_be_asked_for_a_team_and_moved_to_and_between() {
    let mut f = fixture();
    let mut boss = tried_well();
    boss.extend([
        Turn::says(
            r#"{ "reasoning": "One builder will do.", "workers": [
                { "name": "builder", "description": "Makes the change.", "instructions": "You build.", "model": null, "effort": null }
            ], "stages": [] }"#,
        ),
        Turn::says("Taking over from where it stood."),
    ]);
    let boss = stand_in::serve(boss);
    let mut other = tried_well();
    other.push(Turn::says("Still the same conversation."));
    let other = stand_in::serve(other);
    f.with_local("boss", &boss).await;
    f.with_local("other", &other).await;

    // Asked to propose a team, as a CLI's architect is.
    f.hub.command(Command::SuggestTeam {
        request: 3,
        description: "Add a dark theme.".into(),
        cwd: String::new(),
        provider: "local".into(),
        model: Some("boss".into()),
        effort: None,
    });
    let (team, problem) = f
        .next(|change| match change {
            Change::TeamSuggested {
                request: 3,
                team,
                problem,
                ..
            } => Some((team.clone(), problem.clone())),
            _ => None,
        })
        .await;
    assert_eq!(problem, None);
    let team = team.unwrap();
    assert_eq!(team.provider, "local");
    assert_eq!(team.workers[0].name, "builder");
    // It was asked to change nothing, and its conversation was not kept.
    assert!(!f.dir.path().join("local-sessions").exists());

    // A feature on a CLI moved to a local model: its new lead is told what was asked for.
    let card = f.finished("Add search").await;
    f.hub.command(Command::SetProvider {
        id: card.id,
        provider: "local".into(),
        model: Some("boss".into()),
        effort: None,
        fast: false,
    });
    f.answered(card.id, &boss, 0).await;
    let shown = last_shown(&boss);
    assert!(shown.contains("You are taking over work"), "{shown}");
    let moved = f.hub.snapshot().await.unwrap().cards[0].clone();
    assert_eq!(moved.team.provider, "local");
    assert_eq!(moved.team.architect_model.as_deref(), Some("boss"));
    let session = moved.session.clone().expect("its own conversation now");

    // Moved from one local model to another, it is started again on it, with the
    // conversation it had.
    f.hub.command(Command::SetProvider {
        id: card.id,
        provider: "local".into(),
        model: Some("other".into()),
        effort: None,
        fast: false,
    });
    let waiting = async {
        while f.hub.snapshot().await.unwrap().cards[0]
            .team
            .architect_model
            .as_deref()
            .is_none_or(|model| model != "other")
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .unwrap();
    // Once it is back, on the new model.
    let back = async {
        loop {
            let snapshot = f.hub.snapshot().await.unwrap();
            let run = &snapshot.runs[0];
            let restarted = run.transcripts[ROOT].iter().any(|entry| {
                matches!(entry, Entry::Notice { text, .. } if text.starts_with("The agents are back"))
            });
            if restarted && run.run.live && run.run.status == RunStatus::Idle {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), back)
        .await
        .unwrap();
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id: card.id,
        text: "Are you the other one?".into(),
    });
    f.answered(card.id, &other, 0).await;
    let shown = last_shown(&other);
    assert!(
        shown.contains("You are taking over work") && shown.contains("Are you the other one?"),
        "{shown}"
    );
    assert_eq!(
        f.hub.snapshot().await.unwrap().cards[0].session.as_deref(),
        Some(session.as_str())
    );
}

#[tokio::test]
async fn library_agents_in_a_team_a_local_model_leads_are_its_workers() {
    let mut f = fixture();
    let mut boss = tried_well();
    boss.extend([
        Turn::calls(&[(
            "hand_to_worker",
            json!({ "worker": "tester", "task": "Run the tests." }),
        )]),
        Turn::calls(&[(
            "hand_to_worker",
            json!({ "worker": "reviewer", "task": "Review it." }),
        )]),
        // The reviewer, which runs on what the lead runs on.
        Turn::says("Looks fine."),
        Turn::says("Tested and reviewed."),
    ]);
    let boss = stand_in::serve(boss);
    let mut helper = tried_well();
    helper.push(Turn::says("Tested: all pass."));
    let helper = stand_in::serve(helper);
    f.with_local("boss", &boss).await;
    f.with_local("helper", &helper).await;
    let agent = |name: &str, provider: Option<&str>, model: Option<&str>| Command::SaveAgent {
        id: None,
        draft: crate::library::AgentDraft {
            name: name.into(),
            description: format!("The {name}."),
            instructions: String::new(),
            provider: provider.map(str::to_owned),
            model: model.map(str::to_owned),
            effort: None,
            place: crate::library::Place::default(),
            every_feature: false,
        },
        request: None,
    };
    f.hub
        .command(agent("tester", Some("local"), Some("helper")));
    f.hub.command(agent("reviewer", None, None));
    let library: Vec<u64> = f
        .hub
        .snapshot()
        .await
        .unwrap()
        .agents
        .iter()
        .map(|agent| agent.id)
        .collect();
    assert_eq!(library.len(), 2);

    let mut draft = led_by("boss", None, "Check it");
    draft.team.workers.clear();
    draft.team.library = library;
    f.hub.command(Command::CreateCard { draft, start: true });
    f.next(|change| match change {
        Change::Board { cards } => cards
            .iter()
            .find(|c| c.title == "Check it" && c.column == Column::Review)
            .map(|_| ()),
        _ => None,
    })
    .await;
    assert_eq!((boss.left(), helper.left()), (0, 0));
    let shown = last_shown(&boss);
    assert!(
        shown.contains("Tested: all pass.") && shown.contains("Looks fine."),
        "{shown}"
    );
    // The reviewer was asked on the lead's own model, as a worker and not as the lead.
    let reviewer = &boss.asked()[5];
    assert_eq!(reviewer["messages"][1]["content"], "Review it.");
}

#[tokio::test]
async fn a_session_a_local_model_leads_stops_while_local_models_are_switched_off() {
    let mut f = fixture();
    let mut boss = tried_well();
    boss.extend([Turn::Hangs, Turn::says("Back at it.")]);
    let boss = stand_in::serve(boss);
    f.with_local("boss", &boss).await;
    f.hub.command(Command::CreateCard {
        draft: led_by("boss", None, "Add search"),
        start: true,
    });
    // Its lead is in the middle of a turn, its model asked and not yet answering.
    let id = f
        .next(|change| match change {
            Change::Run { card, run } if run.live && run.status == RunStatus::Working => {
                Some(*card)
            }
            _ => None,
        })
        .await;
    while boss.left() > 1 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Switched off, the turn stops where it was, and the person is told why.
    f.hub.command(Command::SetLocalModelsOff { off: true });
    f.idle(id).await;
    let noticed = |entries: &[Entry], part: &str| {
        entries
            .iter()
            .any(|entry| format!("{entry:?}").contains(part))
    };
    let entries = f.root_entries(id).await;
    assert!(
        noticed(&entries, "Local models were switched off"),
        "{entries:?}"
    );

    // A message sent meanwhile is not given to the model.
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id,
        text: "Carry on.".into(),
    });
    let waiting = async {
        loop {
            let entries = f.root_entries(id).await;
            if noticed(&entries, "the message was not given to the model") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .expect("it never said why the message went nowhere");
    assert_eq!(boss.left(), 1, "the model was asked nothing");

    // Back on, it goes on with the next message.
    f.hub.command(Command::SetLocalModelsOff { off: false });
    f.local(|local| !local.off).await;
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id,
        text: "Carry on now.".into(),
    });
    f.answered(id, &boss, 0).await;
    let entries = f.root_entries(id).await;
    assert!(said(&entries, "Back at it."));
}
