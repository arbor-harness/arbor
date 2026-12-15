//! Local models through the hub: set up, tried, told to architects, and given tasks. The
//! model server is a stand-in, and so is the architect's CLI.

use super::*;
use crate::local::stand_in::{self, StandIn, Turn};
use crate::local::{LocalDraft, Strength};

pub(super) fn local_draft(name: &str, url: &str) -> LocalDraft {
    LocalDraft {
        name: name.into(),
        url: url.into(),
        model: "stand-in".into(),
        enabled: true,
        strength: Strength::Small,
        tasks: "Git, and running the tests.".into(),
        effort: None,
        at_once: 1,
        key: Some("s3cret".into()),
    }
}

/// What a model that works answers when it is tried: the tool call, something to time, and a
/// colour it does not see.
pub(super) fn tried_well() -> Vec<Turn> {
    vec![
        Turn::calls(&[("report", json!({ "answer": "5" }))]),
        Turn::says("1 2 3 4 5 6 7 8 9 10"),
        Turn::says("I cannot see pictures."),
    ]
}

impl Fixture {
    pub(super) async fn local(&mut self, mut wanted: impl FnMut(&LocalView) -> bool) -> LocalView {
        self.next(|change| match change {
            Change::Local { local } if wanted(local) => Some(local.clone()),
            _ => None,
        })
        .await
    }

    /// Set a local model up on `server` and wait until it has been tried.
    pub(super) async fn with_local(
        &mut self,
        name: &'static str,
        server: &StandIn,
    ) -> LocalModelView {
        self.hub.command(Command::SaveLocalModel {
            id: None,
            draft: local_draft(name, &server.url),
            request: None,
        });
        let local = self
            .local(|local| {
                local
                    .models
                    .iter()
                    .any(|model| model.model.name == name && model.tried.is_some())
            })
            .await;
        local
            .models
            .into_iter()
            .find(|model| model.model.name == name)
            .unwrap()
    }
}

#[tokio::test]
async fn a_local_model_is_set_up_tried_and_told_to_every_architect() {
    let mut f = fixture();
    f.providers_ready().await;
    let server = stand_in::serve(tried_well());

    // A draft that cannot be saved says why, to the form that sent it.
    f.hub.command(Command::SaveLocalModel {
        id: None,
        draft: local_draft("not a name", &server.url),
        request: Some(7),
    });
    let refused = f
        .next(|change| match change {
            Change::LocalSaved {
                request: 7,
                problem,
            } => Some(problem.clone()),
            _ => None,
        })
        .await;
    assert!(refused.unwrap().contains("letters, digits"));

    f.hub.command(Command::SaveLocalModel {
        id: None,
        draft: local_draft("tiny", &server.url.replace("/v1", "/v1/chat/completions")),
        request: Some(8),
    });
    let saved = f
        .next(|change| match change {
            Change::LocalSaved {
                request: 8,
                problem,
            } => Some(problem.clone()),
            _ => None,
        })
        .await;
    assert_eq!(saved, None);
    // It is tried at once, with the key it was given, and found to use tools.
    let tried = f
        .local(|local| {
            local
                .models
                .first()
                .is_some_and(|model| model.tried.is_some())
        })
        .await;
    assert_eq!(
        tried.models[0].model.url, server.url,
        "the address is kept as where it is asked"
    );
    let model = &tried.models[0];
    assert_eq!(
        (
            model.problem.as_deref(),
            model.model.tools,
            model.model.sees
        ),
        (None, Some(true), Some(false))
    );
    assert!(model.has_key && model.on_this_computer && !model.trying);
    assert_eq!(server.keys(), ["Bearer s3cret"; 3]);
    // The person is shown what architects will be told of it.
    let brief = tried.brief.clone().unwrap();
    assert!(brief.contains("- `tiny` (stand-in), small"), "{brief}");
    assert!(brief.contains("The person says of it: Git, and running the tests."));

    // The model is kept with the board, and its key apart from it.
    let board = std::fs::read_to_string(f.dir.path().join("board.json")).unwrap();
    assert!(
        board.contains("\"tiny\"") && !board.contains("s3cret"),
        "{board}"
    );
    let secrets = std::fs::read_to_string(f.dir.path().join("board.secrets.json")).unwrap();
    assert!(secrets.contains("s3cret"));

    // One that answers in words when offered a tool, and one that is not there, are kept
    // too, and no architect is told of either.
    let wordy = stand_in::serve(vec![Turn::says("The answer is 5.")]);
    let wordy_model = f.with_local("wordy", &wordy).await;
    assert_eq!(wordy_model.model.tools, Some(false));
    assert!(wordy_model.problem.unwrap().contains("answered in words"));
    f.hub.command(Command::SaveLocalModel {
        id: None,
        draft: local_draft("absent", "http://127.0.0.1:1"),
        request: None,
    });
    let local = f
        .local(|local| {
            local
                .models
                .iter()
                .any(|model| model.model.name == "absent" && model.tried.is_some())
        })
        .await;
    let absent = local
        .models
        .iter()
        .find(|model| model.model.name == "absent")
        .unwrap();
    assert!(
        absent
            .problem
            .as_ref()
            .unwrap()
            .contains("Nothing is answering")
    );
    assert_eq!(absent.model.tools, None);
    let brief = local.brief.clone().unwrap();
    assert!(brief.contains("`tiny`") && !brief.contains("`wordy`") && !brief.contains("`absent`"));

    // A feature's architect is told of the one that works, and how to hand it a task, and is
    // given long enough for a task to be done.
    let card = f.finished("Add search").await;
    let spec = f.spawned.lock().unwrap()[0].clone();
    let told = spec.instructions.unwrap();
    assert!(told.starts_with(PROGRESS_BRIEF), "{told}");
    assert!(told.contains("Local models. This computer runs models of its own"));
    assert!(told.contains("with the local_task tool of the arbor tools"));
    assert!(told.contains("- `tiny` (stand-in), small") && !told.contains("`wordy`"));
    assert!(spec.tool_servers[0].call_timeout_secs > 30 * 60);
    assert!(noticed(
        &f.root_entries(card.id).await,
        "The architect can hand small tasks to the local model on this computer: tiny."
    ));
    // And the tool is among those it is offered.
    let (url, auth) = reach(&spec.tool_servers[0]);
    let (_, listed) = post(
        url,
        &[("Authorization", auth)],
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    let tools: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(tools.contains(&"local_task"), "{tools:?}");

    // The workers of a team are told too, each after its own instructions: the chores are
    // mostly theirs, and they see nothing of what the architect was told.
    f.hub.command(Command::CreateCard {
        draft: CardDraft {
            team: TeamDesign {
                workers: vec![crate::agent::Role {
                    name: "builder".into(),
                    description: "Builds things.".into(),
                    instructions: "You only build.".into(),
                    model: None,
                    effort: None,
                    runs_on: None,
                }],
                ..TeamDesign::default()
            },
            ..draft("With a team")
        },
        start: true,
    });
    f.next(|change| match change {
        Change::Board { cards } => cards
            .iter()
            .find(|c| c.title == "With a team" && c.column == Column::Review)
            .map(|_| ()),
        _ => None,
    })
    .await;
    let spec = f.spawned.lock().unwrap()[1].clone();
    let theirs = &spec.team[0].instructions;
    assert!(
        theirs.starts_with("You only build.\n\n")
            && theirs.contains("\n\nLocal models. This computer runs"),
        "{theirs}"
    );
    assert!(
        theirs.contains("with the local_task tool of the arbor tools")
            && theirs.contains("`model`: `tiny`."),
        "{theirs}"
    );

    // Switched off, it is told to nobody; removed, it is gone, and its key with it.
    let id = tried.models[0].model.id;
    for other in local.models.iter().filter(|model| model.model.id != id) {
        f.hub
            .command(Command::DeleteLocalModel { id: other.model.id });
    }
    f.hub
        .command(Command::SetLocalModelEnabled { id, enabled: false });
    let off = f
        .local(|local| local.models.len() == 1 && !local.models[0].model.enabled)
        .await;
    assert_eq!(off.brief, None);
    f.hub.command(Command::CreateCard {
        draft: draft("Another"),
        start: true,
    });
    f.next(|change| match change {
        Change::Board { cards } => cards
            .iter()
            .find(|c| c.title == "Another" && c.column == Column::Review)
            .map(|_| ()),
        _ => None,
    })
    .await;
    let spec = f.spawned.lock().unwrap()[2].clone();
    let told = spec.instructions.unwrap();
    assert!(
        told.starts_with(PROGRESS_BRIEF) && !told.contains("Local models. This computer"),
        "{told}"
    );
    assert!(
        !told.contains("A local model, which costs nothing"),
        "{told}"
    );
    // Only as long as a worker on another provider may take, which is all it is left with.
    assert_eq!(
        spec.tool_servers[0].call_timeout_secs,
        crate::outside::DEADLINE_SECS + 60
    );

    f.hub.command(Command::DeleteLocalModel { id });
    let gone = f.local(|local| local.models.is_empty()).await;
    assert_eq!(gone.brief, None);
    f.hub.snapshot().await.unwrap();
    assert!(!f.dir.path().join("board.secrets.json").exists());
    let board = std::fs::read_to_string(f.dir.path().join("board.json")).unwrap();
    assert!(!board.contains("\"tiny\""));
}

#[tokio::test]
async fn whoever_plans_a_team_with_the_tools_is_told_of_the_local_models() {
    let mut f = fixture();
    let server = stand_in::serve(tried_well());
    let model = f.with_local("inkling", &server).await;
    let outside = outside_of(&mut f, true).await;

    let listed = call_tool(&outside, "list_models", json!({})).await.unwrap();
    assert!(
        !listed.contains("s3cret"),
        "its key is nobody's to read: {listed}"
    );
    let listed: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed["providers"][0]["provider"], "claude");
    let local = &listed["local_models"];
    assert_eq!(local.as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(local[0]["name"], "inkling");
    assert_eq!(local[0]["model"], "stand-in");
    assert_eq!(local[0]["ready"], true, "{listed}");
    assert_eq!(local[0]["strength"], "small");
    assert_eq!(local[0]["tasks_at_once"], 1);
    assert_eq!(local[0]["on_this_computer"], true);
    assert_eq!(local[0]["the_person_says"], "Git, and running the tests.");
    let how = listed["how_local_models_are_used"].as_str().unwrap();
    assert!(
        how.contains("local_task") && how.contains("\"local\" as its provider"),
        "{how}"
    );

    // An agent can be set to run on it: by "local" and its name, or by its name alone, or
    // by what its server calls it. It is kept one way.
    let on_it =
        json!({ "name": "tester", "description": "Runs the tests.", "provider": "Inkling" });
    let added = call_tool(&outside, "add_agent", on_it).await.unwrap();
    assert!(added.contains("runs on a local model"), "{added}");
    let spelled = json!({ "name": "linter", "description": "Lints.", "provider": "local", "model": "stand-in", "effort": "low" });
    call_tool(&outside, "add_agent", spelled).await.unwrap();
    let agents = f.hub.snapshot().await.unwrap().agents;
    for agent in &agents {
        assert_eq!(
            (agent.provider.as_deref(), agent.model.as_deref()),
            (Some("local"), Some("inkling"))
        );
    }
    assert_eq!(agents[1].effort.as_deref(), Some("low"));
    let nowhere =
        json!({ "name": "lost", "description": "Runs.", "provider": "local", "model": "nope" });
    let why = call_tool(&outside, "add_agent", nowhere).await.unwrap_err();
    assert_eq!(
        why,
        "There is no local model called \"nope\". The ones there are: `inkling`."
    );
    // So can a worker of a workflow, and so can its lead.
    let worker = json!({ "name": "Tested", "description": "Tests.", "workers": [{ "name": "checker", "description": "Runs the tests.", "runs_on": "local" }] });
    call_tool(&outside, "add_workflow", worker).await.unwrap();
    let workflows = f.hub.snapshot().await.unwrap().workflows;
    let checker = &workflows[0].team.workers[0];
    assert_eq!(
        (checker.runs_on.as_deref(), checker.model.as_deref()),
        (Some("local"), Some("inkling"))
    );
    let led = json!({ "name": "Led", "description": "Led by it.", "provider": "inkling", "stages": [{ "name": "Build" }] });
    call_tool(&outside, "add_workflow", led).await.unwrap();
    let workflows = f.hub.snapshot().await.unwrap().workflows;
    assert_eq!(
        (
            workflows[1].team.provider.as_str(),
            workflows[1].team.architect_model.as_deref()
        ),
        ("local", Some("inkling"))
    );
    // A local model that is not there, or two at once, cannot lead.
    let nobody = json!({ "name": "Lost", "description": "Led.", "provider": "local", "architect_model": "nope", "stages": [{ "name": "Build" }] });
    let why = call_tool(&outside, "add_workflow", nobody)
        .await
        .unwrap_err();
    assert_eq!(
        why,
        "There is no local model called \"nope\". The ones there are: `inkling`."
    );
    let both = json!({ "name": "Both", "description": "Led.", "provider": "inkling", "architect_model": "claude-big", "stages": [{ "name": "Build" }] });
    let why = call_tool(&outside, "add_workflow", both).await.unwrap_err();
    assert!(why.contains("names another"), "{why}");
    // Changing something else about the agent leaves it where it runs.
    let change = json!({ "agent": "tester", "instructions": "Run cargo test." });
    call_tool(&outside, "update_agent", change).await.unwrap();
    let tester = f.hub.snapshot().await.unwrap().agents[0].clone();
    assert_eq!(
        (tester.provider.as_deref(), tester.model.as_deref()),
        (Some("local"), Some("inkling"))
    );

    // Called something else, the model is still what they run on.
    f.hub.command(Command::SaveLocalModel {
        id: Some(model.model.id),
        draft: LocalDraft {
            key: None,
            ..local_draft("ink", &server.url)
        },
        request: None,
    });
    f.local(|local| local.models[0].model.name == "ink").await;
    let snapshot = f.hub.snapshot().await.unwrap();
    assert!(
        snapshot
            .agents
            .iter()
            .all(|agent| agent.model.as_deref() == Some("ink"))
    );
    assert_eq!(
        snapshot.workflows[0].team.workers[0].model.as_deref(),
        Some("ink")
    );
    assert_eq!(
        snapshot.workflows[1].team.architect_model.as_deref(),
        Some("ink"),
        "and so does what it leads"
    );

    // Switched off, it is still listed, and said not to be ready.
    f.hub.command(Command::SetLocalModelEnabled {
        id: model.model.id,
        enabled: false,
    });
    f.local(|local| !local.models[0].model.enabled).await;
    let listed = call_tool(&outside, "list_models", json!({})).await.unwrap();
    let listed: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed["local_models"][0]["ready"], false);
    let problem = listed["local_models"][0]["problem"].as_str().unwrap();
    assert!(problem.contains("switched it off"), "{problem}");
}

#[tokio::test]
async fn an_architect_hands_a_task_to_a_local_model_and_gets_its_report() {
    let mut f = fixture();
    let mut turns = tried_well();
    turns.extend([
        Turn::calls_saying("On it.", &[("run", json!({ "command": "git status" }))]),
        Turn::calls(&[("run", json!({ "command": "echo made > made.txt" }))]),
        Turn::says("Made made.txt."),
    ]);
    let server = stand_in::serve(turns);
    f.with_local("tiny", &server).await;
    let card = f.finished("Add search").await;
    let tools = f.tools_of(0);

    // The call does not return until the task is done, and the task waits on the person.
    let call = tokio::spawn(async move {
        call_tool(
            &tools,
            "local_task",
            json!({ "task": "Make made.txt.", "title": "Make a file" }),
        )
        .await
    });
    // Looking was not asked about. Writing is: this feature asks first.
    let asking = f.run_where(|run| !run.approvals.is_empty()).await;
    let approval = &asking.approvals[0];
    assert_eq!(
        (approval.tool.as_str(), approval.detail.as_str()),
        ("Bash", "echo made > made.txt")
    );
    let worker = &asking.nodes[approval.node];
    assert_eq!(worker.role.as_deref(), Some("tiny"));
    assert_eq!(worker.model.as_deref(), Some("stand-in (local)"));
    assert_eq!(
        (worker.state, worker.parent),
        (NodeState::Working, Some(ROOT))
    );
    assert!(worker.awaiting_approval);
    assert!(!f.dir.path().join("made.txt").exists());

    f.hub.command(Command::AnswerApproval {
        id: card.id,
        request: approval.id.clone(),
        allow: true,
    });
    let told = call.await.unwrap().unwrap();
    assert!(
        told.starts_with("The local model `tiny` (stand-in) reports:\n\nMade made.txt.\n"),
        "{told}"
    );
    assert!(told.contains("- ran `git status`: exit"), "{told}");
    assert!(told.contains("- ran `echo made > made.txt`: exit 0\n"));
    assert!(told.contains("It took 3 of its 30 steps."));
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("made.txt")).unwrap(),
        "made\n"
    );

    // It shows as a worker of that feature, with a terminal of its own.
    let done = f
        .run_where(|run| {
            run.nodes
                .iter()
                .any(|node| node.role.as_deref() == Some("tiny") && node.state == NodeState::Done)
        })
        .await;
    assert!(done.approvals.is_empty());
    let node = done
        .nodes
        .iter()
        .find(|node| node.role.as_deref() == Some("tiny"))
        .unwrap();
    assert_eq!(node.title, "Make a file");
    assert_eq!(node.tool_uses, Some(2));
    assert!(node.tokens.is_some_and(|tokens| tokens > 0));
    let snapshot = f.hub.snapshot().await.unwrap();
    let said = &snapshot
        .runs
        .iter()
        .find(|run| run.card == card.id)
        .unwrap()
        .transcripts[node.id];
    assert_eq!(
        said[0],
        Entry::User {
            images: Vec::new(),
            text: "Make made.txt.".into(),
            from: Sender::Person,
        }
    );
    let texts: Vec<&str> = said
        .iter()
        .filter_map(|entry| match entry {
            Entry::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["On it.", "Made made.txt."]);
    let commands: Vec<(&str, &str, bool)> = said
        .iter()
        .filter_map(|entry| match entry {
            Entry::Tool {
                name,
                summary,
                state,
            } => Some((
                name.as_str(),
                summary.as_str(),
                matches!(
                    state,
                    ToolState::Done {
                        is_error: false,
                        ..
                    }
                ),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(commands[1], ("Bash", "echo made > made.txt", true));
    assert_eq!(commands.len(), 2);

    // All of it is kept: opened again, the worker is there with what it did.
    let reopened = reopened(f);
    let snapshot = reopened.hub.snapshot().await.unwrap();
    let run = snapshot
        .runs
        .iter()
        .find(|run| run.card == card.id)
        .unwrap();
    let node = run
        .run
        .nodes
        .iter()
        .find(|node| node.role.as_deref() == Some("tiny"))
        .unwrap();
    assert_eq!(
        (node.state, node.title.as_str()),
        (NodeState::Done, "Make a file")
    );
    assert!(run.transcripts[node.id].len() >= 5);
    assert_eq!(snapshot.local.models[0].model.name, "tiny");
}

/// The stand-in tool server, set up in Arbor as a program called `notes`, and a server at an
/// address that nothing answers at, called `linear` and switched off. The program is written
/// into `dir`.
pub(super) async fn with_servers(f: &mut Fixture, dir: &Path) {
    let script = crate::local::served::stub::script(dir);
    f.save(
        None,
        running("notes", &format!("sh {}", script.display()), Some("k3y")),
    );
    f.save(
        None,
        at("linear", "http://127.0.0.1:1/mcp", Some("lin_k3y")),
    );
    let servers = f.servers(|servers| servers.len() == 2).await;
    let linear = servers.iter().find(|s| s.server.name == "linear").unwrap();
    f.hub.command(Command::SetServerEnabled {
        id: linear.server.id,
        enabled: false,
    });
    f.servers(|servers| servers.iter().any(|s| !s.server.enabled))
        .await;
}

/// The names of the tools the model was offered when it was asked the `nth` time.
pub(super) fn offered(server: &StandIn, nth: usize) -> Vec<String> {
    server.asked()[nth]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_task_handed_to_a_local_model_carries_the_tool_servers_that_are_switched_on() {
    let mut f = fixture();
    let scripts = tempfile::tempdir().unwrap();
    with_servers(&mut f, scripts.path()).await;
    let mut turns = tried_well();
    turns.extend([
        Turn::calls(&[("mcp__notes__search", json!({ "text": "cats" }))]),
        Turn::says("Found cats."),
    ]);
    let server = stand_in::serve(turns);
    f.with_local("tiny", &server).await;
    f.finished("Add search").await;

    let told = call_tool(
        &f.tools_of(0),
        "local_task",
        json!({ "task": "Look for cats in the notes." }),
    )
    .await
    .unwrap();
    assert!(told.contains("- called `search` of `notes`\n"), "{told}");
    // Its own four, and the tools of the server that is switched on. Not Arbor's own: a
    // worker hands nothing on.
    let tools = offered(&server, 3);
    assert_eq!(tools[..4], ["run", "read", "write", "edit"]);
    assert!(
        tools[4..]
            .iter()
            .all(|tool| tool.starts_with("mcp__notes__"))
            && tools.len() > 4,
        "{tools:?}"
    );
    let shown = server.asked().last().unwrap()["messages"].to_string();
    assert!(shown.contains("found: cats"), "{shown}");
}

#[tokio::test]
async fn a_task_stops_with_the_turn_and_one_that_cannot_be_given_says_why() {
    let mut f = fixture();
    let mut turns = tried_well();
    turns.push(Turn::Hangs);
    let server = stand_in::serve(turns);
    let model = f.with_local("tiny", &server).await;
    let card = f.finished("Add search").await;
    let tools = f.tools_of(0);

    // Its model never answers. The person stops the turn, and the task goes with it.
    let call = {
        let tools = tools.clone();
        tokio::spawn(async move {
            call_tool(&tools, "local_task", json!({ "task": "Wait for ever." })).await
        })
    };
    let working = f
        .run_where(|run| {
            run.nodes.iter().any(|node| {
                node.role.as_deref() == Some("tiny") && node.state == NodeState::Working
            })
        })
        .await;
    assert_eq!(working.nodes.last().unwrap().title, "Wait for ever.");
    f.hub.command(Command::Interrupt { id: card.id });
    let stopped = call.await.unwrap().unwrap_err();
    assert!(
        stopped.starts_with("The local model `tiny` (stand-in) did not finish the task. It was stopped before it had finished."),
        "{stopped}"
    );
    assert!(stopped.contains("- nothing: it ran no command and changed no file"));
    f.run_where(|run| {
        run.nodes
            .iter()
            .any(|node| node.role.as_deref() == Some("tiny") && node.state == NodeState::Stopped)
    })
    .await;

    // What cannot be handed over is refused with the reason, for the architect to act on.
    let refused = |arguments: Value| {
        let tools = tools.clone();
        async move {
            call_tool(&tools, "local_task", arguments)
                .await
                .unwrap_err()
        }
    };
    assert!(
        refused(json!({ "task": "  " }))
            .await
            .contains("Give the task")
    );
    assert_eq!(
        refused(json!({ "task": "x", "model": "nope" })).await,
        "There is no local model called nope. The ones there are: `tiny`."
    );
    f.hub.command(Command::SetLocalModelEnabled {
        id: model.model.id,
        enabled: false,
    });
    f.local(|local| !local.models[0].model.enabled).await;
    assert!(
        refused(json!({ "task": "x" }))
            .await
            .contains("No local model is set up")
    );
}

#[tokio::test]
async fn local_models_switched_off_stop_what_they_do_and_are_given_nothing_until_back_on() {
    let mut f = fixture();
    let mut turns = tried_well();
    turns.push(Turn::Hangs);
    turns.extend([Turn::says("Done after all.")]);
    let server = stand_in::serve(turns);
    f.with_local("tiny", &server).await;
    let card = f.finished("Add search").await;
    let tools = f.tools_of(0);

    // A task is under way when the person switches local models off: it stops, and the
    // architect is told why and what to do instead.
    let call = {
        let tools = tools.clone();
        tokio::spawn(async move {
            call_tool(&tools, "local_task", json!({ "task": "Wait for ever." })).await
        })
    };
    f.run_where(|run| {
        run.nodes
            .iter()
            .any(|node| node.role.as_deref() == Some("tiny") && node.state == NodeState::Working)
    })
    .await;
    f.hub.command(Command::SetLocalModelsOff { off: true });
    let stopped = call.await.unwrap().unwrap_err();
    assert!(
        stopped.starts_with(
            "The person has switched local models off for now, to keep their computer free. Do \
             the task yourself, or give it to a worker that runs elsewhere. The task was stopped \
             partway."
        ),
        "{stopped}"
    );
    let off = f.local(|local| local.off).await;
    assert_eq!(off.brief, None, "no architect is told of one meanwhile");
    assert!(off.models[0].model.enabled, "its own switch is as it was");

    // Nothing is handed to one while they are off, and none is loaded to be tried.
    let asked = server.asked().len();
    let refused = call_tool(&tools, "local_task", json!({ "task": "x" }))
        .await
        .unwrap_err();
    assert!(
        refused.starts_with("The person has switched local models off for now"),
        "{refused}"
    );
    f.hub.command(Command::TryLocalModel {
        id: off.models[0].model.id,
    });
    f.hub.command(Command::CreateCard {
        draft: CardDraft {
            team: TeamDesign {
                provider: "local".into(),
                architect_model: Some("tiny".into()),
                ..TeamDesign::default()
            },
            ..draft("Led locally")
        },
        start: true,
    });
    let why = f.notice().await;
    assert_eq!(
        why,
        "Cannot start \"Led locally\": it is led by a local model, and local models are \
         switched off for now. Switch them back on to start it."
    );
    assert_eq!(server.asked().len(), asked, "the model was asked nothing");

    // Back on, they are offered and given tasks as before.
    f.hub.command(Command::SetLocalModelsOff { off: false });
    let on = f.local(|local| !local.off).await;
    assert!(on.brief.is_some());
    let _ = card;
    let done = call_tool(&tools, "local_task", json!({ "task": "Finish up." }))
        .await
        .unwrap();
    assert!(done.contains("Done after all."), "{done}");
}

#[tokio::test]
async fn an_agent_set_to_run_on_a_local_model_is_run_by_it_when_handed_a_task() {
    let mut f = fixture();
    let mut turns = tried_well();
    turns.extend([
        Turn::calls(&[("run", json!({ "command": "git status" }))]),
        Turn::says("All 12 tests pass."),
    ]);
    let server = stand_in::serve(turns);
    f.with_local("tiny", &server).await;
    let outside = outside_of(&mut f, true).await;

    // A program outside designs the agent, and puts it in a feature's team.
    let tester = json!({
        "name": "tester", "description": "Runs the tests and says which failed.",
        "instructions": "Run cargo test. Report only the failures.",
        "provider": "local", "model": "tiny",
    });
    call_tool(&outside, "add_agent", tester).await.unwrap();
    let feature = json!({ "title": "Tested", "description": "Add search.", "agents": ["tester"], "start": true });
    call_tool(&outside, "add_feature", feature).await.unwrap();
    let card = f
        .next(|change| match change {
            Change::Board { cards } => cards
                .iter()
                .find(|c| c.title == "Tested" && c.column == Column::Review)
                .cloned(),
            _ => None,
        })
        .await;

    // Its architect is told of it as a worker the application runs, and its CLI is not.
    let spec = f.spawned.lock().unwrap()[0].clone();
    let told = spec.instructions.clone().unwrap();
    assert!(told.contains("- tester (runs on the local model tiny, on the person's own computer and free): Runs the tests"), "{told}");
    assert!(spec.team.iter().all(|role| role.name != "tester"));

    let tools = f.tools_of(0);
    let report = call_tool(
        &tools,
        "hand_to_worker",
        json!({ "worker": "Tester", "task": "Run the tests.\nAll of them." }),
    )
    .await
    .unwrap();
    assert!(
        report.starts_with("From your worker tester, which runs on a local model.\n\nThe local model `tiny` (stand-in) reports:\n\nAll 12 tests pass.\n"),
        "{report}"
    );
    assert!(report.contains("- ran `git status`: exit"), "{report}");
    // The model was told the agent's own instructions before the task.
    let asked = server.asked();
    let first = &asked[asked.len() - 2]["messages"];
    let standing = first[0]["content"].as_str().unwrap();
    assert!(standing.contains("Your standing instructions, which hold for every task you are given:\nRun cargo test. Report only the failures."), "{standing}");
    assert_eq!(first[1]["content"], "Run the tests.\nAll of them.");
    // It shows as that worker of the feature.
    let done = f
        .run_where(|run| {
            run.nodes
                .iter()
                .any(|node| node.role.as_deref() == Some("tester") && node.state == NodeState::Done)
        })
        .await;
    let node = done
        .nodes
        .iter()
        .find(|node| node.role.as_deref() == Some("tester"))
        .unwrap();
    assert_eq!(
        (node.title.as_str(), node.model.as_deref()),
        ("Run the tests.", Some("stand-in (local)"))
    );
    assert_eq!(card.team.library.len(), 1);

    // With the model gone, the worker says why it took no task, and the feature cannot be
    // started again until it is given something to run on.
    let id = f.hub.snapshot().await.unwrap().local.models[0].model.id;
    f.hub
        .command(Command::SetLocalModelEnabled { id, enabled: false });
    f.local(|local| !local.models[0].model.enabled).await;
    let why = call_tool(
        &tools,
        "hand_to_worker",
        json!({ "worker": "tester", "task": "Again." }),
    )
    .await
    .unwrap_err();
    assert!(
        why.starts_with("tester was not given the task. No local model is set up"),
        "{why}"
    );
    // A local model is not brought in as a provider is.
    let why = call_tool(
        &tools,
        "hand_to_worker",
        json!({ "provider": "local", "task": "Again." }),
    )
    .await
    .unwrap_err();
    assert!(why.contains("local_task"), "{why}");
}

#[tokio::test]
async fn a_schedule_runs_an_agent_on_a_local_model_and_refuses_what_it_would_ask() {
    let mut f = fixture();
    let mut turns = tried_well();
    turns.extend([
        Turn::calls(&[("run", json!({ "command": "git status" }))]),
        Turn::calls(&[("write", json!({ "path": "out.txt", "content": "x" }))]),
        Turn::says("Looked. Could not write out.txt."),
    ]);
    let server = stand_in::serve(turns);
    f.with_local("tiny", &server).await;
    let outside = outside_of(&mut f, true).await;
    let looker = json!({ "name": "looker", "description": "Looks.", "instructions": "Look.", "provider": "local", "model": "tiny" });
    call_tool(&outside, "add_agent", looker).await.unwrap();
    let timed = json!({ "agent": "looker", "task": "Look around.", "cron": "0 9 * * *" });
    call_tool(&outside, "add_schedule", timed).await.unwrap();
    let id = f.hub.snapshot().await.unwrap().schedules[0].schedule.id;

    f.hub.command(Command::RunSchedule { id });
    let run = f
        .next(|change| match change {
            Change::Schedules { schedules } => schedules[0].schedule.last_run.clone(),
            _ => None,
        })
        .await;
    assert_eq!(run.note, "Finished, with one thing refused.");
    assert_eq!(
        run.report.as_deref(),
        Some("Looked. Could not write out.txt.")
    );
    assert_eq!(run.steps.len(), 3, "{:?}", run.steps);
    assert!(run.steps[0].contains("git status"), "{:?}", run.steps);
    assert!(
        run.steps
            .iter()
            .any(|step| step.starts_with("Refused, with nobody there to ask: Write out.txt")),
        "{:?}",
        run.steps
    );
    assert!(!f.dir.path().join("out.txt").exists());
    let standing = server.asked()[3]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(standing.ends_with("\nLook."), "{standing}");
}

/// How many workers of the local model `tiny` the feature `card` has had, in all.
async fn tiny_workers(f: &Fixture, card: u64) -> usize {
    let snapshot = f.hub.snapshot().await.unwrap();
    let run = snapshot.runs.iter().find(|run| run.card == card).unwrap();
    run.run
        .nodes
        .iter()
        .filter(|node| node.role.as_deref() == Some("tiny"))
        .count()
}

#[tokio::test]
async fn trying_a_model_waits_its_turn_at_its_server() {
    let mut f = fixture();
    let server = stand_in::serve(tried_well());
    // Something else has the one request the server is sent at once.
    let place = crate::local::chat::place(&server.endpoint()).await;
    f.hub.command(Command::SaveLocalModel {
        id: None,
        draft: local_draft("tiny", &server.url),
        request: None,
    });
    f.local(|local| local.models.iter().any(|model| model.trying))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(server.asked().is_empty(), "{:?}", server.asked());
    // Once that is over, it is tried.
    drop(place);
    f.local(|local| local.models.iter().any(|model| model.tried.is_some()))
        .await;
    assert_eq!(server.asked().len(), 3);
}

#[tokio::test]
async fn a_task_beyond_what_a_server_does_at_once_waits_its_turn() {
    let mut f = fixture();
    let mut turns = tried_well();
    turns.extend([
        Turn::calls(&[("run", json!({ "command": "echo one > one.txt" }))]),
        Turn::says("One is done."),
        Turn::says("Two is done."),
        Turn::Hangs,
    ]);
    let server = stand_in::serve(turns);
    let model = f.with_local("tiny", &server).await;
    assert_eq!(model.model.at_once, 1);
    let card = f.finished("Add search").await;
    let tools = f.tools_of(0);
    let hand = |task: &'static str| {
        let tools = tools.clone();
        tokio::spawn(async move { call_tool(&tools, "local_task", json!({ "task": task })).await })
    };

    // The first is at work, waiting on the person. The second is handed over meanwhile, and
    // is not started: the model does one at a time.
    let first = hand("Make one.txt.");
    let asking = f.run_where(|run| !run.approvals.is_empty()).await;
    let second = hand("Say two.");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(tiny_workers(&f, card.id).await, 1);
    assert!(!second.is_finished());

    // Once the first is done the second has its turn, and both report.
    f.hub.command(Command::AnswerApproval {
        id: card.id,
        request: asking.approvals[0].id.clone(),
        allow: true,
    });
    assert!(first.await.unwrap().unwrap().contains("One is done."));
    assert!(second.await.unwrap().unwrap().contains("Two is done."));
    assert_eq!(tiny_workers(&f, card.id).await, 2);

    // One that waits stops with the turn, as one at work does, and says it never started.
    let third = hand("Wait for ever.");
    f.run_where(|run| {
        run.nodes
            .iter()
            .filter(|node| node.state == NodeState::Working && node.role.as_deref() == Some("tiny"))
            .count()
            == 1
    })
    .await;
    let fourth = hand("Never begun.");
    tokio::time::sleep(Duration::from_millis(300)).await;
    f.hub.command(Command::Interrupt { id: card.id });
    assert!(
        third
            .await
            .unwrap()
            .unwrap_err()
            .contains("did not finish the task")
    );
    assert_eq!(
        fourth.await.unwrap().unwrap_err(),
        "The local model `tiny` (stand-in) was busy with other tasks, and this one was not started. It was stopped \
         before its turn came."
    );
    assert_eq!(tiny_workers(&f, card.id).await, 3);
}

#[tokio::test]
async fn a_server_set_to_do_more_at_once_is_given_that_many() {
    let mut f = fixture();
    // Each of the two models is tried as it is set up.
    let mut turns = tried_well();
    turns.extend(tried_well());
    turns.extend([Turn::Hangs, Turn::Hangs]);
    let server = stand_in::serve(turns);
    let model = f.with_local("tiny", &server).await;
    // Another model at the same server, by another of its names, shares what it does at once.
    let mut two = local_draft("tiny", &server.url);
    (two.at_once, two.key) = (2, None);
    f.hub.command(Command::SaveLocalModel {
        id: Some(model.model.id),
        draft: two,
        request: None,
    });
    let mut other = local_draft("other", &server.url.replace("127.0.0.1", "localhost"));
    (other.at_once, other.key) = (2, None);
    f.hub.command(Command::SaveLocalModel {
        id: None,
        draft: other,
        request: None,
    });
    let local = f
        .local(|local| {
            local.models.len() == 2
                && local
                    .models
                    .iter()
                    .all(|model| model.model.at_once == 2 && model.model.tools == Some(true))
        })
        .await;
    assert!(
        local
            .brief
            .unwrap()
            .contains("It does up to 2 tasks at once.")
    );
    let card = f.finished("Add search").await;
    let tools = f.tools_of(0);
    let hand = |model: &'static str| {
        let tools = tools.clone();
        tokio::spawn(async move {
            call_tool(
                &tools,
                "local_task",
                json!({ "task": "Wait for ever.", "model": model }),
            )
            .await
        })
    };

    let (first, second, third) = (hand("tiny"), hand("other"), hand("tiny"));
    f.run_where(|run| {
        run.nodes
            .iter()
            .filter(|node| node.state == NodeState::Working && node.parent == Some(ROOT))
            .count()
            == 2
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let snapshot = f.hub.snapshot().await.unwrap();
    let run = snapshot
        .runs
        .iter()
        .find(|run| run.card == card.id)
        .unwrap();
    assert_eq!(
        run.run
            .nodes
            .iter()
            .filter(|node| node.parent == Some(ROOT))
            .count(),
        2
    );

    f.hub.command(Command::Interrupt { id: card.id });
    let ended = [
        first.await.unwrap().unwrap_err(),
        second.await.unwrap().unwrap_err(),
        third.await.unwrap().unwrap_err(),
    ];
    assert_eq!(
        ended
            .iter()
            .filter(|ended| ended.contains("did not finish the task"))
            .count(),
        2,
        "{ended:?}"
    );
    assert_eq!(
        ended
            .iter()
            .filter(|ended| ended.contains("this one was not started"))
            .count(),
        1,
        "{ended:?}"
    );
}

#[test]
fn what_is_sent_about_local_models_has_the_shape_the_interface_expects() {
    let save: Command = serde_json::from_value(json!({
        "type": "save_local_model", "id": null, "request": 7,
        "draft": { "name": "tiny", "url": "localhost:11434", "model": "qwen3:4b", "enabled": true,
                   "strength": "capable", "tasks": "", "effort": "low", "key": null },
    }))
    .unwrap();
    let Command::SaveLocalModel {
        id: None,
        draft,
        request: Some(7),
    } = save
    else {
        panic!("{save:?}");
    };
    assert_eq!(
        (draft.strength, draft.effort.as_deref(), draft.key),
        (Strength::Capable, Some("low"), None)
    );
    // An interface that says nothing of how many tasks at once means one.
    assert_eq!(draft.at_once, 1);
    for (command, wanted) in [
        (
            json!({ "type": "set_local_model_enabled", "id": 3, "enabled": false }),
            Command::SetLocalModelEnabled {
                id: 3,
                enabled: false,
            },
        ),
        (
            json!({ "type": "delete_local_model", "id": 3 }),
            Command::DeleteLocalModel { id: 3 },
        ),
        (
            json!({ "type": "find_local_models" }),
            Command::FindLocalModels,
        ),
        (
            json!({ "type": "try_local_model", "id": 3 }),
            Command::TryLocalModel { id: 3 },
        ),
        (
            json!({ "type": "check_local_models" }),
            Command::CheckLocalModels,
        ),
        (
            json!({ "type": "set_local_models_off", "off": true }),
            Command::SetLocalModelsOff { off: true },
        ),
        (
            json!({ "type": "list_local_models", "request": 4, "url": "localhost:1234", "key": null, "id": null }),
            Command::ListLocalModels {
                request: 4,
                url: "localhost:1234".into(),
                key: None,
                id: None,
            },
        ),
    ] {
        assert_eq!(serde_json::from_value::<Command>(command).unwrap(), wanted);
    }

    let model = local_draft("tiny", "http://127.0.0.1:11434").settle(3, None);
    let change = Change::Local {
        local: LocalView {
            models: vec![LocalModelView {
                model,
                has_key: true,
                on_this_computer: true,
                checking: false,
                problem: None,
                trying: false,
                tried: Some(crate::local::find::Tried {
                    problem: None,
                    tools: Some(true),
                    sees: Some(false),
                    tokens_per_second: Some(42),
                    notes: vec!["Slow.".into()],
                }),
            }],
            found: vec![Found {
                label: "Ollama".into(),
                url: "http://127.0.0.1:11434/v1".into(),
                models: vec![crate::local::find::FoundModel {
                    id: "qwen3:4b".into(),
                    note: Some("4.0B".into()),
                    elsewhere: false,
                }],
            }],
            finding: false,
            brief: None,
            off: false,
        },
    };
    assert_eq!(
        serde_json::to_value(&change).unwrap(),
        json!({
            "type": "local",
            "local": {
                "models": [{
                    "id": 3, "name": "tiny", "url": "http://127.0.0.1:11434/v1", "model": "stand-in",
                    "enabled": true, "strength": "small", "tasks": "Git, and running the tests.",
                    "effort": null, "tools": null, "sees": null, "at_once": 1,
                    "has_key": true, "on_this_computer": true, "checking": false, "problem": null,
                    "trying": false,
                    "tried": { "problem": null, "tools": true, "sees": false, "tokens_per_second": 42, "notes": ["Slow."] },
                }],
                "found": [{ "label": "Ollama", "url": "http://127.0.0.1:11434/v1",
                            "models": [{ "id": "qwen3:4b", "note": "4.0B", "elsewhere": false }] }],
                "finding": false,
                "brief": null,
                "off": false,
            },
        })
    );
    let listed = Change::LocalListed {
        request: 4,
        server: None,
        problem: Some("Nobody there.".into()),
    };
    assert_eq!(
        serde_json::to_value(&listed).unwrap(),
        json!({ "type": "local_listed", "request": 4, "server": null, "problem": "Nobody there." })
    );
    let saved = Change::LocalSaved {
        request: 7,
        problem: None,
    };
    assert_eq!(
        serde_json::to_value(&saved).unwrap(),
        json!({ "type": "local_saved", "request": 7, "problem": null })
    );
}
