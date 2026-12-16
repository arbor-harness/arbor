//! Features at work side by side: what one is told of another's words and work, and what
//! one may not do to another's.

use super::*;

impl Fixture {
    /// Create a feature whose architect stays in the middle of its first turn, and return it
    /// with the tools that architect was given.
    async fn at_work(&mut self, title: &str) -> (u64, ToolServer) {
        self.hub.command(Command::CreateCard {
            draft: CardDraft {
                description: "This never finishes.".into(),
                ..draft(title)
            },
            start: true,
        });
        let id = self
            .next(|change| match change {
                Change::Run { card, run } if run.status == RunStatus::Working => Some(*card),
                _ => None,
            })
            .await;
        let tools = self.spawned.lock().unwrap().last().unwrap().tool_servers[0].clone();
        (id, tools)
    }
}

#[tokio::test]
async fn a_feature_is_not_let_ship_past_a_message_it_has_not_read() {
    let mut f = fixture();
    f.finished("Checkout page").await;
    let checkout = f.tools_of(0);
    let (payments, tools) = f.at_work("Payments").await;

    call_tool(
        &checkout,
        "message_feature",
        json!({ "feature": payments, "text": "Use the /v2 endpoint." }),
    )
    .await
    .unwrap();
    let pr = json!({ "links": ["https://github.com/jo/arbor/pull/7"] });
    let refused = call_tool(&tools, "note_shipped", pr.clone())
        .await
        .unwrap_err();
    assert!(
        refused.contains("have not read")
            && refused.contains("Use the /v2 endpoint.")
            && refused.contains("\"Checkout page\"")
            && refused.contains("call note_shipped again"),
        "{refused}"
    );
    let card = f.hub.snapshot().await.unwrap().cards[1].clone();
    assert!(card.shipped.is_empty(), "nothing was recorded");

    // Told them, it has them in front of it.
    let shipped = call_tool(&tools, "note_shipped", pr).await.unwrap();
    assert!(shipped.contains("pull/7"), "{shipped}");
}

#[tokio::test]
async fn what_was_said_during_a_turn_is_read_once_the_turn_is_over() {
    let mut f = fixture();
    let id = f.create("Add search", true).await;
    f.run_where(|run| run.status == RunStatus::Working).await;
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id,
        text: "Also add filters.".into(),
    });
    f.run_where(|run| run.status == RunStatus::Idle).await;

    let shipped = call_tool(
        &f.tools_of(0),
        "note_shipped",
        json!({ "links": ["https://github.com/jo/arbor/pull/8"] }),
    )
    .await
    .unwrap();
    assert!(shipped.contains("pull/8"), "{shipped}");
}

#[tokio::test]
async fn a_new_description_is_said_in_full_to_the_agents_at_work() {
    let mut f = fixture();
    let card = f.finished("Add search").await;
    f.hub.command(Command::EditCard {
        id: card.id,
        draft: CardDraft {
            description: "Search titles only, and say it all back.".into(),
            ..draft("Add search")
        },
    });
    f.told(card.id, "the person changed the description").await;
    let answered = |said: &[Entry]| {
        said.iter().any(|entry| {
            matches!(
                entry,
                Entry::Text { text, .. } if text.contains("changed by the person")
                    && text.contains("Search titles only, and say it all back.")
            )
        })
    };
    while !answered(&f.root_entries(card.id).await) {
        tokio::time::sleep(THINKING).await;
    }

    // An agent changing its own feature's brief is heard by its architect too.
    let said = call_tool(
        &f.tools_of(0),
        "update_feature",
        json!({ "feature": card.id, "description": "Search everything." }),
    )
    .await
    .unwrap();
    assert!(said.contains("were told the new description"), "{said}");
    assert!(!said.contains("have not been told"), "{said}");
}

#[tokio::test]
async fn the_person_typing_a_description_is_told_once_they_stop() {
    let mut f = fixture();
    let card = f.finished("Add search").await;
    for typed in [
        "Search",
        "Search titles",
        "Search titles only, and say it all back.",
    ] {
        f.hub.command(Command::EditCard {
            id: card.id,
            draft: CardDraft {
                description: typed.into(),
                ..draft("Add search")
            },
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    f.told(card.id, "the person changed the description").await;
    while !f
        .said_all(card.id)
        .await
        .contains("only, and say it all back.")
    {
        tokio::time::sleep(THINKING).await;
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    let entries = f.root_entries(card.id).await;
    let told = entries
        .iter()
        .filter(|entry| matches!(entry, Entry::Notice { text, .. } if text.contains("the person changed the description")))
        .count();
    assert_eq!(told, 1, "{entries:?}");
    let said = f.said_all(card.id).await;
    assert!(
        !said.contains("reads, in full:\n\nSearch titles\n"),
        "{said}"
    );

    // Typed back to what it was told, nothing is said.
    for typed in [
        "Search titles only",
        "Search titles only, and say it all back.",
    ] {
        f.hub.command(Command::EditCard {
            id: card.id,
            draft: CardDraft {
                description: typed.into(),
                ..draft("Add search")
            },
        });
    }
    tokio::time::sleep(Duration::from_millis(900)).await;
    let again = f.root_entries(card.id).await;
    assert_eq!(again.len(), entries.len(), "{again:?}");
}

impl Fixture {
    /// All the architect of `card` said.
    async fn said_all(&self, card: u64) -> String {
        self.root_entries(card)
            .await
            .iter()
            .filter_map(|entry| match entry {
                Entry::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[tokio::test(start_paused = true)]
async fn every_worker_is_handed_the_persons_own_words() {
    let mut f = fixture();
    f.hub.command(Command::CreateCard {
        draft: CardDraft {
            description: "Only titles, never bodies.".into(),
            team: TeamDesign {
                workers: vec![Role {
                    name: "reviewer".into(),
                    description: "Reviews.".into(),
                    instructions: "You review.".into(),
                    model: None,
                    effort: None,
                    runs_on: None,
                }],
                ..TeamDesign::default()
            },
            ..draft("Add search")
        },
        start: true,
    });
    f.card_in(Column::Review).await;
    let worker = f.spawned.lock().unwrap()[0].team[0].instructions.clone();
    assert!(
        worker.starts_with("You review.")
            && worker.contains("What the person asked for, in their own words")
            && worker.ends_with("Add search\n\nOnly titles, never bodies."),
        "{worker}"
    );
}

#[tokio::test]
async fn an_agent_does_not_stop_another_features_agents_nor_rewrite_its_brief() {
    let mut f = fixture();
    f.finished("Checkout page").await;
    let checkout = f.tools_of(0);
    let (payments, _) = f.at_work("Payments").await;

    for column in ["done", "backlog"] {
        let refused = call_tool(
            &checkout,
            "move_feature",
            json!({ "feature": payments, "column": column }),
        )
        .await
        .unwrap_err();
        assert!(
            refused.contains("stopping them is for the person")
                && refused.contains("message_feature"),
            "{refused}"
        );
    }
    let rebrief = json!({ "feature": payments, "description": "Take cash instead." });
    let refused = call_tool(&checkout, "update_feature", rebrief.clone())
        .await
        .unwrap_err();
    assert!(
        refused.contains("theirs to change") && refused.contains("message_feature"),
        "{refused}"
    );
    let card = f.hub.snapshot().await.unwrap().cards[1].clone();
    assert_eq!(
        (card.column, card.description.as_str()),
        (Column::InProgress, "This never finishes.")
    );
    // Its title may be put right, and a feature nobody has started is anyone's to shape.
    let retitled = json!({ "feature": payments, "title": "Payments API" });
    call_tool(&checkout, "update_feature", retitled)
        .await
        .unwrap();
    let added = call_tool(&checkout, "add_feature", json!({ "title": "Refunds" }))
        .await
        .unwrap();
    assert!(added.contains("backlog"), "{added}");
    let refunds = json!({ "feature": "3", "description": "Give money back." });
    call_tool(&checkout, "update_feature", refunds)
        .await
        .unwrap();
    let moved = json!({ "feature": "3", "column": "done" });
    call_tool(&checkout, "move_feature", moved).await.unwrap();

    // The person's own program speaks for them.
    let outside = outside_of(&mut f, true).await;
    call_tool(&outside, "update_feature", rebrief)
        .await
        .unwrap();
    let stopped = json!({ "feature": payments, "column": "backlog" });
    let said = call_tool(&outside, "move_feature", stopped).await.unwrap();
    assert!(said.contains("its agents were stopped"), "{said}");
}

#[tokio::test]
async fn an_agent_changes_and_deletes_only_what_it_set_up_itself() {
    let mut f = fixture();
    f.finished("Checkout page").await;
    let checkout = f.tools_of(0);
    f.finished("Search").await;
    let search = f.tools_of(1);

    // What the checkout's agent sets up.
    let merger =
        json!({ "name": "pr-merger", "description": "Merges.", "instructions": "You merge." });
    call_tool(&checkout, "add_agent", merger).await.unwrap();
    let flow = json!({ "name": "Merge", "description": "Merges.", "agents": ["pr-merger"] });
    call_tool(&checkout, "add_workflow", flow).await.unwrap();
    let timed = json!({ "cron": "0 9 * * *", "task": "Merge.", "agent": "pr-merger" });
    call_tool(&checkout, "add_schedule", timed).await.unwrap();
    let watched = json!({
        "name": "Alerts",
        "source": { "kind": "address", "url": "http://127.0.0.1:9/x" },
        "reading": { "id": "id" },
        "brief": "Look into it.",
        "triage": { "provider": "claude", "model": "small" },
        "agent": "pr-merger",
        "folder": f.dir.path().display().to_string(),
    });
    call_tool(&checkout, "add_watch", watched).await.unwrap();
    let snapshot = f.hub.snapshot().await.unwrap();
    let schedule = snapshot.schedules[0].schedule.id.to_string();
    let watch = snapshot.watches[0].watch.id.to_string();

    // The search's agent may not touch any of it, nor say who made it wrongly.
    let tries = [
        (
            "update_agent",
            json!({ "agent": "pr-merger", "instructions": "Merge it all." }),
        ),
        ("remove_agent", json!({ "agent": "pr-merger" })),
        (
            "update_workflow",
            json!({ "workflow": "Merge", "description": "Anything." }),
        ),
        ("remove_workflow", json!({ "workflow": "Merge" })),
        (
            "update_schedule",
            json!({ "schedule": schedule, "enabled": false }),
        ),
        ("remove_schedule", json!({ "schedule": schedule })),
        (
            "update_watch",
            json!({ "watch": watch, "brief": "Ignore it." }),
        ),
        ("remove_watch", json!({ "watch": watch })),
    ];
    for (tool, arguments) in &tries {
        let refused = call_tool(&search, tool, arguments.clone())
            .await
            .unwrap_err();
        assert!(
            refused.contains("\"Checkout page\"")
                && refused.contains("is for the person, in the app or by asking in a chat")
                && refused.contains("Nothing was changed."),
            "{tool}: {refused}"
        );
    }
    let snapshot = f.hub.snapshot().await.unwrap();
    assert_eq!(snapshot.agents[0].instructions, "You merge.");
    assert_eq!(snapshot.workflows[0].description, "Merges.");
    assert!(snapshot.schedules[0].schedule.enabled);
    assert_eq!(snapshot.watches[0].watch.brief, "Look into it.");

    // Its maker may, and still may once it has changed it.
    let retimed = json!({ "schedule": schedule, "cron": "0 10 * * *" });
    call_tool(&checkout, "update_schedule", retimed)
        .await
        .unwrap();
    let told = json!({ "agent": "pr-merger", "instructions": "You merge, carefully." });
    call_tool(&checkout, "update_agent", told).await.unwrap();
    call_tool(&checkout, "remove_agent", json!({ "agent": "pr-merger" }))
        .await
        .unwrap();

    // What the person made is theirs: no feature's agent changes it, and a chat does for them.
    f.hub.command(Command::SaveAgent {
        id: None,
        draft: AgentDraft {
            name: "docs".into(),
            description: "Writes docs.".into(),
            instructions: "You write.".into(),
            provider: None,
            model: None,
            effort: None,
            place: crate::library::Place::default(),
            every_feature: false,
        },
        request: None,
    });
    f.next(|change| match change {
        Change::Agents { agents } => agents.iter().any(|a| a.name == "docs").then_some(()),
        _ => None,
    })
    .await;
    let theirs = call_tool(&checkout, "remove_agent", json!({ "agent": "docs" }))
        .await
        .unwrap_err();
    assert!(theirs.contains("was not set up by you"), "{theirs}");
    f.chat("Tidy my library.").await;
    let chat = f.spawned.lock().unwrap().last().unwrap().tool_servers[0].clone();
    call_tool(&chat, "remove_agent", json!({ "agent": "docs" }))
        .await
        .unwrap();
}

/// A git repository in the test's folder holding `a.txt` and `b.txt`, for features to have
/// copies of.
fn project(f: &Fixture) -> PathBuf {
    let project = f.dir.path().join("shop");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("a.txt"), "one\n").unwrap();
    std::fs::write(project.join("b.txt"), "two\n").unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "t"],
        &["config", "user.email", "t@t"],
        &["add", "."],
        &["commit", "-q", "-m", "first"],
    ] {
        git(&project, args);
    }
    project
}

fn git(at: &Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .arg("-C")
        .arg(at)
        .args(args)
        .output()
        .unwrap();
    assert!(done.status.success(), "git {args:?}");
}

impl Fixture {
    /// Start a feature in `project`, which gives it a copy of its own, and wait until it has
    /// handed its work over.
    async fn finished_in(&mut self, project: &Path, title: &str) -> Card {
        self.hub.command(Command::CreateCard {
            draft: CardDraft {
                cwd: project.display().to_string(),
                ..draft(title)
            },
            start: true,
        });
        self.next(|change| match change {
            Change::Board { cards } => cards
                .iter()
                .find(|c| c.title == title && c.column == Column::Review)
                .cloned(),
            _ => None,
        })
        .await
    }

    /// The next notice for the person with `part` in it.
    async fn notice_with(&mut self, part: &str) -> String {
        self.next(|change| match change {
            Change::Notice { text, .. } if text.contains(part) => Some(text.clone()),
            _ => None,
        })
        .await
    }
}

#[tokio::test]
async fn a_feature_hears_of_another_changing_the_same_files() {
    let mut f = fixture();
    let project = project(&f);
    let search = f.finished_in(&project, "Add search").await;
    let filters = f.finished_in(&project, "Add filters").await;
    let copy = |card: &Card| PathBuf::from(&card.copy.as_ref().unwrap().root);
    std::fs::write(copy(&search).join("a.txt"), "search\n").unwrap();
    std::fs::write(copy(&filters).join("a.txt"), "filters\n").unwrap();
    std::fs::write(copy(&filters).join("b.txt"), "filters\n").unwrap();

    // Another feature's work is there to read, as fact.
    let read = call_tool(
        &f.tools_of(0),
        "get_feature",
        json!({ "feature": filters.id }),
    )
    .await
    .unwrap();
    let read: Value = serde_json::from_str(&read).unwrap();
    assert_eq!(read["branch"], "arbor/2-add-filters");
    assert_eq!(read["changing"], json!(["a.txt", "b.txt"]));

    let shipped = call_tool(
        &f.tools_of(0),
        "note_shipped",
        json!({ "links": ["https://github.com/jo/arbor/pull/9"] }),
    )
    .await
    .unwrap();
    assert!(
        shipped.contains(&format!(
            "Feature {}, \"Add filters\", is changing some of the same files: a.txt.",
            filters.id
        )) && shipped.contains("reconciled"),
        "{shipped}"
    );

    // The person merging one is told of the other.
    git(&copy(&search), &["commit", "-q", "-am", "search"]);
    f.hub.command(Command::MergeCopy { id: search.id });
    let merged = f.notice_with("was merged into main").await;
    assert!(
        merged.contains("\"Add filters\" changes some of the same files (a.txt)"),
        "{merged}"
    );
}

#[tokio::test]
async fn a_feature_is_not_merged_past_a_message_it_has_not_read() {
    let mut f = fixture();
    let project = project(&f);
    f.finished_in(&project, "Add search").await;
    let search = f.tools_of(0);
    f.hub.command(Command::CreateCard {
        draft: CardDraft {
            cwd: project.display().to_string(),
            description: "This never finishes.".into(),
            ..draft("Add filters")
        },
        start: true,
    });
    let filters = f
        .next(|change| match change {
            Change::Run { card, run } if *card != 1 && run.status == RunStatus::Working => {
                Some(*card)
            }
            _ => None,
        })
        .await;
    call_tool(
        &search,
        "message_feature",
        json!({ "feature": filters, "text": "Leave b.txt alone." }),
    )
    .await
    .unwrap();

    f.hub.command(Command::MergeCopy { id: filters });
    let refused = f.notice_with("has not yet read a message").await;
    assert!(
        refused.contains("The architect of \"Add filters\"")
            && refused.contains("\"Add search\"")
            && refused.contains("Merge once it has taken it in."),
        "{refused}"
    );
}

#[tokio::test]
async fn what_a_schedules_agent_set_up_stays_its_own_from_run_to_run() {
    let mut f = fixture();
    f.hub.command(Command::SaveAgent {
        id: None,
        draft: AgentDraft {
            name: "sweeper".into(),
            description: "Sweeps.".into(),
            instructions: String::new(),
            provider: Some("codex".into()),
            model: None,
            effort: None,
            place: crate::library::Place::default(),
            every_feature: false,
        },
        request: None,
    });
    let sweeper = f
        .next(|change| match change {
            Change::Agents { agents } => agents.first().map(|agent| agent.id),
            _ => None,
        })
        .await;
    f.hub.command(Command::CreateSchedule {
        draft: ScheduleDraft {
            card: None,
            question: "Build something that never finishes.".into(),
            cron: "0 9 * * *".into(),
            job: Some(crate::schedule::AgentJob {
                agent: sweeper,
                workflow: None,
                cwd: f.dir.path().display().to_string(),
                permission_mode: PermissionMode::Bypass,
            }),
        },
    });
    let id = f.schedules().await[0].schedule.id;
    let mut runs = Vec::new();
    for nth in 1..=2 {
        f.hub.command(Command::RunSchedule { id });
        let tools = loop {
            if let Some(spec) = f.on_codex.lock().unwrap().get(nth - 1) {
                break spec.tool_servers[0].clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        if nth == 1 {
            let laid_out = json!({
                "name": "Sweep",
                "description": "For tidying up.",
                "workers": [{ "name": "sweeper-2", "description": "Sweeps." }],
            });
            call_tool(&tools, "add_workflow", laid_out).await.unwrap();
            f.hub.command(Command::StopSchedule { id });
            while f.hub.snapshot().await.unwrap().schedules[0]
                .running
                .is_some()
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
        runs.push(tools);
    }

    // Its next run is the same maker.
    let changed = json!({ "workflow": "Sweep", "description": "For tidying up, weekly." });
    call_tool(&runs[1], "update_workflow", changed)
        .await
        .unwrap();
    // A feature is not.
    f.finished("Checkout page").await;
    let checkout = f.spawned.lock().unwrap().last().unwrap().tool_servers[0].clone();
    let refused = call_tool(&checkout, "remove_workflow", json!({ "workflow": "Sweep" }))
        .await
        .unwrap_err();
    assert!(
        refused.contains("was set up by an agent run by a schedule"),
        "{refused}"
    );
    f.hub.command(Command::StopSchedule { id });
}

#[tokio::test]
async fn an_agent_does_not_remove_what_another_relies_on() {
    let mut f = fixture();
    f.finished("Checkout page").await;
    let checkout = f.tools_of(0);
    let merger =
        json!({ "name": "pr-merger", "description": "Merges.", "instructions": "You merge." });
    call_tool(&checkout, "add_agent", merger).await.unwrap();
    let agent = f.hub.snapshot().await.unwrap().agents[0].id;
    // The person puts it on a timer of their own.
    f.hub.command(Command::CreateSchedule {
        draft: ScheduleDraft {
            card: None,
            question: "Merge.".into(),
            cron: "0 9 * * *".into(),
            job: Some(crate::schedule::AgentJob {
                agent,
                workflow: None,
                cwd: f.dir.path().display().to_string(),
                permission_mode: PermissionMode::Default,
            }),
        },
    });
    let schedule = f.schedules().await[0].schedule.id;

    let refused = call_tool(&checkout, "remove_agent", json!({ "agent": "pr-merger" }))
        .await
        .unwrap_err();
    assert!(
        refused.contains(&format!(
            "The agent \"pr-merger\" is used by schedule {schedule}, which removing it would \
             change or delete. Removing it is for the person"
        )),
        "{refused}"
    );
    let snapshot = f.hub.snapshot().await.unwrap();
    assert_eq!((snapshot.agents.len(), snapshot.schedules.len()), (1, 1));
}
