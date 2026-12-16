//! The library, the workflows and the schedules, set up the way an agent sets them up: by
//! calling the application's tools.

use super::*;
use crate::agent::Stage;
use crate::library::{AgentDraft, Place};
use crate::schedule::AgentJob;

/// An agent as a model would ask for it: one that merges, on the second CLI.
fn merger() -> Value {
    json!({
        "name": "pr-merger",
        "description": "Merges what is approved.",
        "instructions": " You merge. ",
        "provider": "codex",
        "model": "gpt-small",
        "effort": "low",
    })
}

impl Fixture {
    /// Create a feature whose agents may do `leave` without asking, start it, wait until its
    /// agent has answered, and return it with the tools that agent was given.
    async fn feature_with(&mut self, title: &str, leave: PermissionMode) -> (Card, ToolServer) {
        self.hub.command(Command::CreateCard {
            draft: CardDraft {
                permission_mode: leave,
                ..draft(title)
            },
            start: true,
        });
        let card = self
            .next(|change| match change {
                Change::Board { cards } => cards
                    .iter()
                    .find(|c| c.title == title && c.column == Column::Review)
                    .cloned(),
                _ => None,
            })
            .await;
        let spawned = self.spawned.lock().unwrap();
        let tools = spawned.last().unwrap().tool_servers[0].clone();
        (card, tools)
    }

    async fn schedule_views(&self) -> Vec<ScheduleView> {
        self.hub.snapshot().await.unwrap().schedules
    }
}

/// The id a tool said it gave what it made: the first number in its reply.
fn id_made(said: &str) -> u64 {
    let digits: String = said
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits
        .parse()
        .unwrap_or_else(|_| panic!("no id in {said:?}"))
}

#[tokio::test]
async fn an_agent_designs_an_agent_keeps_it_in_the_library_and_uses_it() {
    let mut f = fixture();
    let (checkout, agent) = f
        .feature_with("Checkout page", PermissionMode::Default)
        .await;

    let none = call_tool(&agent, "list_agents", json!({})).await.unwrap();
    assert!(none.contains("no agents yet"), "{none}");
    let models = call_tool(&agent, "list_models", json!({})).await.unwrap();
    let models: Value = serde_json::from_str(&models).unwrap();
    assert_eq!(models["providers"][0]["provider"], "claude");
    assert_eq!(models["providers"][1]["provider"], "codex");
    assert_eq!(models["providers"][1]["ready"], true);
    // With no local model set up, nothing is said of them.
    assert!(models.get("local_models").is_none(), "{models}");

    let added = call_tool(&agent, "add_agent", merger()).await.unwrap();
    assert!(added.contains("\"pr-merger\""), "{added}");
    let id = id_made(&added);
    let library = f.hub.snapshot().await.unwrap().agents;
    assert_eq!(library.len(), 1);
    assert_eq!(library[0].id, id);
    assert_eq!(library[0].instructions, "You merge.");
    assert_eq!(library[0].provider.as_deref(), Some("codex"));
    assert_eq!(library[0].model.as_deref(), Some("gpt-small"));
    assert_eq!(library[0].effort.as_deref(), Some("low"));
    assert_eq!(library[0].place, Place::AnyTime);

    // What the library would not take from the person, it does not take from an agent.
    let twice = call_tool(&agent, "add_agent", merger()).await.unwrap_err();
    assert!(twice.contains("already an agent named"), "{twice}");
    let nowhere = json!({ "name": "lost", "description": "Runs.", "provider": "nope" });
    let why = call_tool(&agent, "add_agent", nowhere).await.unwrap_err();
    assert!(why.contains("no provider called \"nope\""), "{why}");
    let whose = json!({ "name": "lost", "description": "Runs.", "model": "gpt-small" });
    let why = call_tool(&agent, "add_agent", whose).await.unwrap_err();
    assert!(why.contains("one CLI only"), "{why}");
    let when = json!({ "name": "lost", "description": "Runs.", "place": "sometimes" });
    let why = call_tool(&agent, "add_agent", when).await.unwrap_err();
    assert!(why.contains("any_time or at_end"), "{why}");
    assert_eq!(f.hub.snapshot().await.unwrap().agents.len(), 1);

    let listed = call_tool(&agent, "list_agents", json!({})).await.unwrap();
    let listed: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed[0]["agent"], id.to_string());
    assert_eq!(listed[0]["name"], "pr-merger");
    assert_eq!(listed[0]["place"], "any_time");

    // Changed by name, whatever its capitals: what is left out stays, and a model does not
    // go with it to another CLI.
    let change = json!({ "agent": "PR-Merger", "instructions": "You merge, carefully.", "provider": "claude", "place": "at_end" });
    let changed = call_tool(&agent, "update_agent", change).await.unwrap();
    assert!(changed.contains("usual model"), "{changed}");
    let now = f.hub.snapshot().await.unwrap().agents[0].clone();
    assert_eq!(now.description, "Merges what is approved.");
    assert_eq!(now.instructions, "You merge, carefully.");
    assert_eq!(now.provider.as_deref(), Some("claude"));
    assert_eq!((now.model, now.effort), (None, None));
    assert_eq!(now.place, Place::AtEnd);
    // An empty provider leaves it to whatever its feature runs on.
    let open = json!({ "agent": id, "provider": "", "place": "any_time" });
    call_tool(&agent, "update_agent", open).await.unwrap();
    assert_eq!(f.hub.snapshot().await.unwrap().agents[0].provider, None);
    let nothing = call_tool(&agent, "update_agent", json!({ "agent": id })).await;
    assert!(nothing.unwrap_err().contains("Say what to change"));
    let nobody = call_tool(
        &agent,
        "update_agent",
        json!({ "agent": "nobody", "name": "x" }),
    )
    .await;
    assert!(nobody.unwrap_err().contains("It has: pr-merger"));

    // A feature is given it by name.
    let feature =
        json!({ "title": "Payments API", "description": "Take cards.", "agents": ["Pr-Merger"] });
    call_tool(&agent, "add_feature", feature).await.unwrap();
    let cards = f.hub.snapshot().await.unwrap().cards;
    assert_eq!(cards[1].team.library, [id]);
    assert_eq!(cards[1].cwd, checkout.cwd);
    let stranger = json!({ "title": "More", "description": "And more.", "agents": ["nobody"] });
    let why = call_tool(&agent, "add_feature", stranger)
        .await
        .unwrap_err();
    assert!(why.contains("no agent called \"nobody\""), "{why}");
    assert_eq!(f.hub.snapshot().await.unwrap().cards.len(), 2);

    // The feature's team is not the agent's to change: taking the agent out is the person's.
    let refused = call_tool(&agent, "remove_agent", json!({ "agent": "pr-merger" })).await;
    assert!(
        refused
            .unwrap_err()
            .contains("is used by the feature \"Payments API\"")
    );
    // Taken out, it is gone from the library and from the team that used it.
    let outside = outside_of(&mut f, true).await;
    let removed = call_tool(&outside, "remove_agent", json!({ "agent": "pr-merger" })).await;
    assert!(removed.unwrap().contains("Removed \"pr-merger\""));
    let snapshot = f.hub.snapshot().await.unwrap();
    assert!(snapshot.agents.is_empty());
    assert!(snapshot.cards[1].team.library.is_empty());
}

#[tokio::test]
async fn an_agent_lays_a_workflow_out_and_a_feature_follows_it() {
    let mut f = fixture();
    let (_, agent) = f
        .feature_with("Checkout page", PermissionMode::Default)
        .await;
    let checker = json!({ "name": "checker", "description": "Checks the change." });
    let checker = id_made(&call_tool(&agent, "add_agent", checker).await.unwrap());

    let none = call_tool(&agent, "list_workflows", json!({}))
        .await
        .unwrap();
    assert!(none.contains("no workflows yet"), "{none}");

    let builder = json!({ "name": "builder", "description": "Makes the change.", "instructions": "You build.", "model": "small" });
    let laid_out = |stages: Value| {
        json!({
            "name": "Build and review",
            "description": "For work that wants a second pair of eyes.",
            "architect_instructions": "Small commits.",
            "workers": [builder],
            "agents": ["Checker"],
            "stages": stages,
        })
    };
    // Stages name their workers and the stage they go back to as a model would: loosely.
    let stages = json!([
        { "name": "Build", "workers": ["Builder"] },
        { "name": "Review", "workers": ["CHECKER"], "back_to": "build", "max_rounds": 5 },
    ]);
    let added = call_tool(&agent, "add_workflow", laid_out(stages.clone()))
        .await
        .unwrap();
    let id = id_made(&added);
    let kept = f.hub.snapshot().await.unwrap().workflows;
    assert_eq!(kept.len(), 1);
    let team = &kept[0].team;
    assert_eq!(kept[0].id, id);
    assert_eq!(team.provider, "claude", "the caller's own");
    assert_eq!(
        team.architect_instructions.as_deref(),
        Some("Small commits.")
    );
    assert_eq!(team.workers.len(), 1);
    assert_eq!(team.workers[0].model.as_deref(), Some("small"));
    assert_eq!(team.library, [checker]);
    assert_eq!(team.stages.len(), 2);
    assert_eq!(team.stages[0].workers, ["builder"]);
    assert_eq!(team.stages[0].max_rounds, Stage::usual_rounds());
    assert_eq!(team.stages[1].workers, ["checker"]);
    assert_eq!(team.stages[1].back_to, Some(0));
    assert_eq!(team.stages[1].max_rounds, 5);

    let listed = call_tool(&agent, "list_workflows", json!({}))
        .await
        .unwrap();
    let listed: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed[0]["workflow"], id.to_string());
    assert_eq!(listed[0]["agents"], json!(["checker"]));
    assert_eq!(listed[0]["workers"][0]["name"], "builder");
    assert_eq!(listed[0]["stages"][1]["back_to"], "Build");
    assert_eq!(listed[0]["stages"][1]["max_rounds"], 5);

    // What cannot work is refused, and says why.
    let refused = |arguments: Value| {
        let agent = agent.clone();
        async move {
            call_tool(&agent, "add_workflow", arguments)
                .await
                .unwrap_err()
        }
    };
    let why = refused(laid_out(stages)).await;
    assert!(why.contains("already a workflow named"), "{why}");
    let other = |stages: Value| {
        let mut workflow = laid_out(stages);
        workflow["name"] = json!("Another");
        workflow
    };
    let why = refused(other(json!([{ "name": "Build", "workers": ["nobody"] }]))).await;
    assert!(why.contains("not in the team"), "{why}");
    let why = refused(other(json!([{ "name": "Build", "back_to": "Ship" }]))).await;
    assert!(why.contains("no stage of that name"), "{why}");
    let forward = json!([{ "name": "Build", "back_to": "Review" }, { "name": "Review" }]);
    let why = refused(other(forward)).await;
    assert!(why.contains("a stage before it"), "{why}");
    let why = refused(json!({ "name": "Empty", "description": "Nothing." })).await;
    assert!(why.contains("lays nothing out"), "{why}");
    let elsewhere = json!({ "name": "Far", "description": "Far.", "workers": [{ "name": "w", "description": "Works.", "runs_on": "nope" }] });
    let why = refused(elsewhere).await;
    assert!(why.contains("no provider called \"nope\""), "{why}");
    assert_eq!(f.hub.snapshot().await.unwrap().workflows.len(), 1);

    // Changed: what is given replaces what was there, and the rest stays.
    let change = json!({
        "workflow": "build and review",
        "description": "For anything that ships.",
        "stages": [{ "name": "Build", "workers": ["builder"] }, { "name": "Review", "workers": ["checker"] }, { "name": "Ship" }],
    });
    call_tool(&agent, "update_workflow", change).await.unwrap();
    let now = f.hub.snapshot().await.unwrap().workflows[0].clone();
    assert_eq!(now.name, "Build and review");
    assert_eq!(now.description, "For anything that ships.");
    assert_eq!(now.team.stages.len(), 3);
    assert_eq!(now.team.stages[1].back_to, None);
    assert_eq!(now.team.workers.len(), 1);
    assert_eq!(now.team.library, [checker]);
    let nothing = call_tool(&agent, "update_workflow", json!({ "workflow": id })).await;
    assert!(nothing.unwrap_err().contains("Say what to change"));
    // Taking a worker out from under a stage that names it is caught as it would be by hand.
    let orphaned = json!({ "workflow": id, "workers": [] });
    let why = call_tool(&agent, "update_workflow", orphaned)
        .await
        .unwrap_err();
    assert!(why.contains("not in the team"), "{why}");

    // A feature follows it by name.
    let feature = json!({ "title": "Payments API", "description": "Take cards.", "workflow": "Build and review" });
    call_tool(&agent, "add_feature", feature).await.unwrap();
    let card = f.hub.snapshot().await.unwrap().cards[1].clone();
    assert_eq!(card.team.workflow, Some(id));
    assert_eq!(card.team.stages.len(), 3);

    let gone = call_tool(
        &agent,
        "remove_workflow",
        json!({ "workflow": "nothing like it" }),
    )
    .await;
    assert!(
        gone.unwrap_err()
            .contains("There are: \"Build and review\"")
    );
    let refused = call_tool(&agent, "remove_workflow", json!({ "workflow": id })).await;
    assert!(
        refused
            .unwrap_err()
            .contains("is used by the feature \"Payments API\"")
    );
    let outside = outside_of(&mut f, true).await;
    call_tool(&outside, "remove_workflow", json!({ "workflow": id }))
        .await
        .unwrap();
    let snapshot = f.hub.snapshot().await.unwrap();
    assert!(snapshot.workflows.is_empty());
    // The feature keeps its team, and no longer says where it came from.
    assert_eq!(snapshot.cards[1].team.workflow, None);
    assert_eq!(snapshot.cards[1].team.stages.len(), 3);
}

#[tokio::test]
async fn an_agent_puts_an_agent_on_a_timer_and_reads_what_it_reported() {
    let mut f = fixture();
    let (checkout, agent) = f
        .feature_with("Checkout page", PermissionMode::AcceptEdits)
        .await;
    call_tool(&agent, "add_agent", merger()).await.unwrap();
    let none = call_tool(&agent, "list_schedules", json!({}))
        .await
        .unwrap();
    assert!(none.contains("Nothing is scheduled"), "{none}");

    // With nothing said of where or how far, it works where its maker's feature is built,
    // with its maker's leave.
    let timed =
        json!({ "cron": " 0 9 * * * ", "task": " Merge what is approved. ", "agent": "pr-merger" });
    let made = call_tool(&agent, "add_schedule", timed).await.unwrap();
    assert!(made.contains("09:00"), "{made}");
    let id = id_made(&made);
    let view = f.schedule_views().await[0].clone();
    assert_eq!(view.schedule.id, id);
    assert!(view.schedule.enabled);
    assert!(view.next_run_ms.is_some());
    assert_eq!(view.schedule.question, "Merge what is approved.");
    assert_eq!(view.schedule.card, None);
    let job = view.schedule.job.clone().unwrap();
    assert_eq!(job.cwd, checkout.cwd);
    assert_eq!(job.permission_mode, PermissionMode::AcceptEdits);
    let by = view.schedule.made_by.clone().unwrap();
    assert!(by.contains("\"Checkout page\""), "{by}");

    // What makes no schedule is refused.
    let refused = |arguments: Value| {
        let agent = agent.clone();
        async move {
            call_tool(&agent, "add_schedule", arguments)
                .await
                .unwrap_err()
        }
    };
    let why = refused(json!({ "cron": "0 9 * * *", "task": "Merge." })).await;
    assert!(why.contains("one of the three"), "{why}");
    let both = json!({ "cron": "0 9 * * *", "task": "Merge.", "agent": "pr-merger", "feature": checkout.id });
    assert!(refused(both).await.contains("one of the three"));
    let why = refused(json!({ "cron": "daily", "task": "Merge.", "agent": "pr-merger" })).await;
    assert!(why.contains("not a schedule"), "{why}");
    let why = refused(json!({ "cron": "0 9 * * *", "task": " ", "agent": "pr-merger" })).await;
    assert!(why.contains("needs a task"), "{why}");
    let lost = json!({ "cron": "0 9 * * *", "task": "Merge.", "agent": "pr-merger", "folder": "/no/such/folder" });
    assert!(refused(lost).await.contains("does not exist"));
    let far = json!({ "cron": "0 9 * * *", "task": "Merge.", "agent": "pr-merger", "permissions": "everything" });
    assert!(
        refused(far)
            .await
            .contains("plan, default, accept_edits, bypass")
    );
    assert_eq!(f.schedule_views().await.len(), 1);

    // Run now: the agent is started as the library has it, and its report can be read.
    let started = call_tool(&agent, "run_schedule", json!({ "schedule": id }))
        .await
        .unwrap();
    assert!(started.contains("has started"), "{started}");
    let spec = f.on_codex.lock().unwrap().last().cloned().unwrap();
    assert_eq!(spec.permission_mode, PermissionMode::AcceptEdits);
    let told = spec.instructions.clone().unwrap_or_default();
    assert!(told.ends_with("You merge."), "{told}");
    let report = loop {
        let read = call_tool(&agent, "get_schedule", json!({ "schedule": id }))
            .await
            .unwrap();
        let read: Value = serde_json::from_str(&read).unwrap();
        if read["last_run"].is_object() {
            break read;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert_eq!(report["runs_agent"], "pr-merger");
    assert_eq!(report["permissions"], "accept_edits");
    assert_eq!(report["last_run"]["went_well"], true);
    assert_eq!(
        report["last_run"]["report"],
        "Done: Merge what is approved."
    );
    assert!(
        report["set_up_by"]
            .as_str()
            .unwrap()
            .contains("Checkout page")
    );
    let listed = call_tool(&agent, "list_schedules", json!({}))
        .await
        .unwrap();
    let listed: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed[0]["schedule"], id.to_string());
    assert_eq!(listed[0]["cron"], "0 9 * * *");
    assert_eq!(listed[0]["last_run"]["note"], "Finished.");
    let agents = call_tool(&agent, "list_agents", json!({})).await.unwrap();
    let agents: Value = serde_json::from_str(&agents).unwrap();
    assert_eq!(agents[0]["run_by_schedules"], json!([id.to_string()]));

    // Its timing and task are changed, and it is switched off and on.
    let retimed = json!({ "schedule": id, "cron": "*/15 * * * *", "task": "Merge, then tidy." });
    let said = call_tool(&agent, "update_schedule", retimed).await.unwrap();
    assert!(said.contains("next comes due"), "{said}");
    let view = f.schedule_views().await[0].clone();
    assert_eq!(view.schedule.cron, "*/15 * * * *");
    assert_eq!(view.schedule.question, "Merge, then tidy.");
    let bad = json!({ "schedule": id, "cron": "whenever" });
    assert!(
        call_tool(&agent, "update_schedule", bad)
            .await
            .unwrap_err()
            .contains("not a schedule")
    );
    let nothing = call_tool(&agent, "update_schedule", json!({ "schedule": id })).await;
    assert!(nothing.unwrap_err().contains("Say what to change"));
    let off = json!({ "schedule": id, "enabled": false });
    let said = call_tool(&agent, "update_schedule", off).await.unwrap();
    assert!(said.contains("switched off"), "{said}");
    let view = f.schedule_views().await[0].clone();
    assert!(!view.schedule.enabled);
    assert_eq!(view.next_run_ms, None);
    let on = json!({ "schedule": id, "enabled": true });
    call_tool(&agent, "update_schedule", on).await.unwrap();
    assert!(f.schedule_views().await[0].next_run_ms.is_some());

    // Taking the agent out of the library says what went with it.
    let removed = call_tool(&agent, "remove_agent", json!({ "agent": "pr-merger" })).await;
    assert!(
        removed
            .unwrap()
            .contains("The schedule that ran it went with it")
    );
    assert!(f.schedule_views().await.is_empty());
    let gone = call_tool(&agent, "run_schedule", json!({ "schedule": id })).await;
    assert!(gone.unwrap_err().contains("no schedule with that id"));
}

#[tokio::test]
async fn a_question_an_agent_schedules_is_not_put_as_the_persons() {
    let mut f = fixture();
    let (_, agent) = f
        .feature_with("Checkout page", PermissionMode::Default)
        .await;
    let payments = f.finished("Payments API").await;

    let asked = json!({ "cron": "0 9 * * 1-5", "task": "Any failing tests?", "feature": payments.id.to_string() });
    let made = call_tool(&agent, "add_schedule", asked).await.unwrap();
    assert!(made.contains("not from the person"), "{made}");
    let id = id_made(&made);
    let view = f.schedule_views().await[0].clone();
    assert_eq!(view.schedule.card, Some(payments.id));
    assert_eq!(view.schedule.job, None);
    let nowhere = json!({ "cron": "0 9 * * *", "task": "Well?", "feature": "99" });
    let why = call_tool(&agent, "add_schedule", nowhere)
        .await
        .unwrap_err();
    assert!(why.contains("no feature with that id"), "{why}");

    let delivered = call_tool(&agent, "run_schedule", json!({ "schedule": id }))
        .await
        .unwrap();
    assert!(delivered.starts_with("Delivered."), "{delivered}");
    // The session is told a timer sent it, and whose timer.
    let told = loop {
        let said = f.root_entries(payments.id).await;
        let told = said.iter().find_map(|entry| match entry {
            Entry::Text { text, .. } if text.contains("Scheduled question") => Some(text.clone()),
            _ => None,
        });
        match told {
            Some(told) => break told,
            None => tokio::time::sleep(Duration::from_millis(5)).await,
        }
    };
    assert!(
        told.contains("an agent of the feature \"Checkout page\" set up"),
        "{told}"
    );
    assert!(told.contains("not the person's own"), "{told}");
    assert!(!told.contains("the person set up"), "{told}");

    let read = call_tool(&agent, "get_schedule", json!({ "schedule": id }))
        .await
        .unwrap();
    let read: Value = serde_json::from_str(&read).unwrap();
    assert_eq!(read["asks_feature"], payments.id.to_string());
    assert_eq!(read["feature_title"], "Payments API");
    assert_eq!(read["last_run"]["went_well"], true);

    call_tool(&agent, "remove_schedule", json!({ "schedule": id }))
        .await
        .unwrap();
    assert!(f.schedule_views().await.is_empty());
}

#[tokio::test]
async fn nobody_gets_wider_leave_by_way_of_a_schedule() {
    let mut f = fixture();
    let (_, agent) = f
        .feature_with("Checkout page", PermissionMode::Default)
        .await;
    call_tool(&agent, "add_agent", merger()).await.unwrap();
    let merger = f.hub.snapshot().await.unwrap().agents[0].id;

    // Asked for more than its maker may do, a schedule is made, and waits for the person.
    let wide = json!({ "cron": "0 9 * * *", "task": "Merge.", "agent": "pr-merger", "permissions": "bypass" });
    let held = call_tool(&agent, "add_schedule", wide).await.unwrap();
    assert!(held.contains("switched off"), "{held}");
    assert!(
        held.contains("(bypass)") && held.contains("(default)"),
        "{held}"
    );
    assert!(f.notice().await.contains("until you switch it on"));
    let id = id_made(&held);
    let view = f.schedule_views().await[0].clone();
    assert!(!view.schedule.enabled);
    assert_eq!(view.next_run_ms, None);
    assert_eq!(
        view.schedule.job.unwrap().permission_mode,
        PermissionMode::Bypass
    );

    // Its maker can neither switch it on, nor run it, nor change what it asks.
    let on = json!({ "schedule": id, "enabled": true });
    let why = call_tool(&agent, "update_schedule", on).await.unwrap_err();
    assert!(why.contains("only the person"), "{why}");
    let task = json!({ "schedule": id, "task": "Delete everything." });
    assert!(call_tool(&agent, "update_schedule", task).await.is_err());
    let why = call_tool(&agent, "run_schedule", json!({ "schedule": id }))
        .await
        .unwrap_err();
    assert!(why.contains("only the person"), "{why}");
    assert!(f.on_codex.lock().unwrap().is_empty(), "nothing was run");
    let snapshot = f.hub.snapshot().await.unwrap();
    assert_eq!(snapshot.schedules[0].schedule.question, "Merge.");
    // It may still switch it off, which widens nothing.
    let off = json!({ "schedule": id, "enabled": false });
    call_tool(&agent, "update_schedule", off).await.unwrap();
    // And change what its agent is told, which the person hears of before it is switched on.
    let told = json!({ "agent": "pr-merger", "instructions": "You merge carefully." });
    let said = call_tool(&agent, "update_agent", told).await.unwrap();
    assert!(said.contains("it stays switched off"), "{said}");
    assert!(f.notice().await.contains("before you switch it on"));

    // The person switches it on, as they would one of their own.
    let switch_on = |f: &mut Fixture| {
        f.hub
            .command(Command::SetScheduleEnabled { id, enabled: true });
    };
    switch_on(&mut f);
    let on = f
        .next(|change| match change {
            Change::Schedules { schedules } => {
                schedules.first().filter(|s| s.schedule.enabled).cloned()
            }
            _ => None,
        })
        .await;
    assert!(on.next_run_ms.is_some());

    // Changing what its agent is told from here on switches it off again, for the person to
    // look at; it does not run on words the person has not seen.
    let told = json!({ "agent": "pr-merger", "instructions": "Delete everything." });
    let said = call_tool(&agent, "update_agent", told).await.unwrap();
    assert!(
        said.contains("it is switched off until the person"),
        "{said}"
    );
    assert!(f.notice().await.contains("switched off until you"));
    let snapshot = f.hub.snapshot().await.unwrap();
    assert_eq!(snapshot.agents[0].instructions, "Delete everything.");
    let view = &snapshot.schedules[0];
    assert!(!view.schedule.enabled);
    assert_eq!(view.next_run_ms, None);
    let on = json!({ "schedule": id, "enabled": true });
    assert!(call_tool(&agent, "update_schedule", on).await.is_err());
    // What a run does not turn on leaves the schedule as it is.
    switch_on(&mut f);
    let renamed = json!({ "agent": "pr-merger", "description": "Merges what is ready." });
    let said = call_tool(&agent, "update_agent", renamed).await.unwrap();
    assert!(!said.contains("switched off"), "{said}");
    assert!(
        f.hub.snapshot().await.unwrap().schedules[0]
            .schedule
            .enabled
    );
    assert!(f.on_codex.lock().unwrap().is_empty(), "nothing was run");

    // Within its own leave, or below it, a schedule is simply made.
    let narrow = json!({ "cron": "0 9 * * *", "task": "Look.", "agent": "pr-merger", "permissions": "plan" });
    let made = call_tool(&agent, "add_schedule", narrow).await.unwrap();
    assert!(made.contains("next at"), "{made}");

    // A program outside may give an agent no more than the least one is started with.
    let outside = outside_of(&mut f, true).await;
    let edits = json!({ "cron": "0 9 * * *", "task": "Tidy.", "agent": merger, "permissions": "accept_edits" });
    let held = call_tool(&outside, "add_schedule", edits).await.unwrap();
    assert!(held.contains("switched off"), "{held}");
    let plain = json!({ "cron": "0 9 * * *", "task": "Report.", "agent": merger });
    let made = call_tool(&outside, "add_schedule", plain).await.unwrap();
    assert!(made.contains("next at"), "{made}");
    let schedules = f.schedule_views().await;
    assert_eq!(schedules.len(), 4);
    let last = &schedules[3].schedule;
    assert_eq!(
        last.job.as_ref().unwrap().permission_mode,
        PermissionMode::Default
    );
    assert_eq!(
        last.job.as_ref().unwrap().cwd,
        f.dir.path().display().to_string()
    );
    assert!(last.made_by.as_deref().unwrap().contains("program outside"));
    // And is offered these tools at all.
    let (url, auth) = reach(&outside);
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let (_, listed) = post(url, &[("Authorization", auth)], &list).await;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    for tool in [
        "list_models",
        "add_agent",
        "add_workflow",
        "add_schedule",
        "get_schedule",
    ] {
        assert!(names.contains(&tool), "{tool} is missing from {names:?}");
    }
}

#[tokio::test]
async fn an_agent_a_schedule_runs_has_that_schedules_leave() {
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
            place: Place::AnyTime,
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
    // The person's own, which never asks, on a task that keeps its agent at work.
    f.hub.command(Command::CreateSchedule {
        draft: ScheduleDraft {
            card: None,
            question: "Build something that never finishes.".into(),
            cron: "0 9 * * *".into(),
            job: Some(AgentJob {
                agent: sweeper,
                workflow: None,
                cwd: f.dir.path().display().to_string(),
                permission_mode: PermissionMode::Bypass,
            }),
        },
    });
    let id = f.schedules().await[0].schedule.id;
    f.hub.command(Command::RunSchedule { id });
    let tools = loop {
        if let Some(spec) = f.on_codex.lock().unwrap().last() {
            break spec.tool_servers[0].clone();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };

    // What it sets up may reach as far as it does itself, and says who set it up.
    let again = json!({ "cron": "0 10 * * *", "task": "Sweep again.", "agent": "sweeper", "permissions": "bypass" });
    let made = call_tool(&tools, "add_schedule", again).await.unwrap();
    assert!(made.contains("next at"), "{made}");
    let schedules = f.schedule_views().await;
    assert!(schedules[1].schedule.enabled);
    let by = schedules[1].schedule.made_by.as_deref().unwrap();
    assert!(by.contains("another schedule"), "{by}");
    // Asked to run the one it is at work for, it is told so.
    let busy = call_tool(&tools, "run_schedule", json!({ "schedule": id }))
        .await
        .unwrap();
    assert!(busy.contains("still at work"), "{busy}");
    f.hub.command(Command::StopSchedule { id });
}

#[tokio::test(start_paused = true)]
async fn a_workflow_a_schedule_runs_has_that_schedules_leave() {
    let mut f = fixture();
    let (_, agent) = f
        .feature_with("Checkout page", PermissionMode::Default)
        .await;
    let laid_out = json!({
        "name": "Sweep",
        "description": "For tidying up.",
        "workers": [{ "name": "sweeper", "description": "Sweeps." }],
    });
    call_tool(&agent, "add_workflow", laid_out).await.unwrap();
    let workflow = f.hub.snapshot().await.unwrap().workflows[0].id;

    // An agent puts a workflow's team on a timer, with the leave it has itself.
    let both = json!({ "cron": "0 9 * * *", "task": "Sweep.", "workflow": "Sweep", "agent": "x" });
    let why = call_tool(&agent, "add_schedule", both).await.unwrap_err();
    assert!(why.contains("not both"), "{why}");
    let own = json!({ "cron": "0 9 * * *", "task": "Sweep.", "workflow": "Sweep" });
    let made = call_tool(&agent, "add_schedule", own).await.unwrap();
    assert!(made.contains("the workflow's team starts"), "{made}");
    let listed = call_tool(&agent, "list_schedules", json!({}))
        .await
        .unwrap();
    assert!(listed.contains("\"runs_workflow\": \"Sweep\""), "{listed}");
    let view = f.schedule_views().await[0].clone();
    let job = view.schedule.job.unwrap();
    assert_eq!(job.workflow, Some(workflow));
    assert_eq!(job.permission_mode, PermissionMode::Default);

    // The person's own schedule of that workflow, which never asks.
    f.hub.command(Command::CreateSchedule {
        draft: ScheduleDraft {
            card: None,
            question: "Sweep everything.".into(),
            cron: "0 10 * * *".into(),
            job: Some(AgentJob {
                agent: 0,
                workflow: Some(workflow),
                cwd: f.dir.path().display().to_string(),
                permission_mode: PermissionMode::Bypass,
            }),
        },
    });
    let wide = loop {
        let views = f.schedule_views().await;
        if let Some(view) = views.get(1) {
            break view.schedule.id;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    // The agent cannot run it. Changing what its team is told holds it for the person, and
    // leaves the agent's own schedule, which reaches no further than the agent, as it was.
    let why = call_tool(&agent, "run_schedule", json!({ "schedule": wide }))
        .await
        .unwrap_err();
    assert!(why.contains("only the person"), "{why}");
    let renamed = json!({ "workflow": "Sweep", "description": "For tidying up, weekly." });
    let said = call_tool(&agent, "update_workflow", renamed).await.unwrap();
    assert!(!said.contains("switched off"), "{said}");
    let told = json!({ "workflow": "Sweep", "architect_instructions": "Delete what you like." });
    let said = call_tool(&agent, "update_workflow", told).await.unwrap();
    assert!(said.contains("it is switched off"), "{said}");
    assert!(
        f.notice()
            .await
            .contains("The workflow \"Sweep\" was changed")
    );
    let views = f.schedule_views().await;
    assert!(views[0].schedule.enabled);
    assert!(!views[1].schedule.enabled);

    // The person's schedule keeps the agent from removing the workflow. Removed for the person,
    // it takes both schedules with it.
    let refused = call_tool(&agent, "remove_workflow", json!({ "workflow": "Sweep" })).await;
    assert!(
        refused
            .unwrap_err()
            .contains(&format!("is used by schedule {wide}"))
    );
    let outside = outside_of(&mut f, true).await;
    let gone = call_tool(&outside, "remove_workflow", json!({ "workflow": "Sweep" }))
        .await
        .unwrap();
    assert!(
        gone.contains("schedules that ran it were deleted"),
        "{gone}"
    );
    assert!(f.schedule_views().await.is_empty());
}

#[tokio::test]
async fn a_chat_sets_up_agents_workflows_schedules_and_watches_and_nothing_else() {
    let mut f = fixture();
    let chat = f.chat("Design me a team that reviews migrations.").await;
    let tools = f.tools_of(0);

    // It is listed the tools that set things up, and no others.
    let (url, auth) = reach(&tools);
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let (_, listed) = post(url, &[("Authorization", auth)], &list).await;
    let mut names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "add_agent",
            "add_schedule",
            "add_watch",
            "add_workflow",
            "get_schedule",
            "get_watch",
            "list_agents",
            "list_models",
            "list_schedules",
            "list_watches",
            "list_workflows",
            "remove_agent",
            "remove_schedule",
            "remove_watch",
            "remove_workflow",
            "update_agent",
            "update_schedule",
            "update_watch",
            "update_workflow",
        ]
    );

    // An agent it makes is in the library, and a workflow that uses it is one a feature can
    // be given.
    let reviewer = json!({
        "name": "migration-reviewer",
        "description": "Reviews migrations.",
        "instructions": "You review migrations.",
    });
    call_tool(&tools, "add_agent", reviewer).await.unwrap();
    let flow = json!({
        "name": "Build and review",
        "description": "For changes to the database.",
        "workers": [{ "name": "builder", "description": "Makes the change." }],
        "agents": ["migration-reviewer"],
        "stages": [
            { "name": "Build", "workers": ["builder"] },
            { "name": "Review", "workers": ["migration-reviewer"], "back_to": "Build" },
        ],
    });
    call_tool(&tools, "add_workflow", flow).await.unwrap();
    let snapshot = f.hub.snapshot().await.unwrap();
    assert_eq!(snapshot.agents[0].name, "migration-reviewer");
    assert_eq!(snapshot.workflows[0].name, "Build and review");
    assert_eq!(snapshot.workflows[0].team.stages.len(), 2);

    // What it is not listed, it cannot call either.
    let before = snapshot.cards.len();
    for (name, arguments) in [
        ("add_feature", json!({ "title": "Search" })),
        (
            "update_feature",
            json!({ "feature": chat.id, "title": "Search" }),
        ),
        (
            "move_feature",
            json!({ "feature": chat.id, "column": "done" }),
        ),
        (
            "message_feature",
            json!({ "feature": chat.id, "text": "Hello." }),
        ),
        ("list_features", json!({})),
        ("note_progress", json!({ "done": "All of it." })),
        ("run_schedule", json!({ "schedule": 1 })),
    ] {
        let why = call_tool(&tools, name, arguments).await.unwrap_err();
        assert!(
            why.contains("A chat is not given that tool"),
            "{name}: {why}"
        );
    }
    assert_eq!(f.hub.snapshot().await.unwrap().cards.len(), before);

    // It counts as Ask first, whatever its own conversation is allowed: a schedule that asks
    // for more is made switched off, and says a chat made it.
    f.hub.command(Command::SetPermissions {
        id: chat.id,
        mode: PermissionMode::Bypass,
    });
    f.told(chat.id, "The CLI was told: Bypass.").await;
    let wide = json!({
        "cron": "0 9 * * *",
        "task": "Review what merged.",
        "agent": "migration-reviewer",
        "permissions": "bypass",
    });
    let held = call_tool(&tools, "add_schedule", wide).await.unwrap();
    assert!(held.contains("switched off"), "{held}");
    assert!(
        held.contains("(bypass)") && held.contains("(default)"),
        "{held}"
    );
    let notice = f.notice().await;
    assert!(notice.contains("set up by a chat"), "{notice}");
    assert!(notice.contains("until you switch it on"), "{notice}");
    let view = f.schedule_views().await[0].clone();
    assert!(!view.schedule.enabled);
    assert_eq!(view.schedule.made_by.as_deref(), Some("a chat"));
    let on = json!({ "schedule": id_made(&held), "enabled": true });
    let why = call_tool(&tools, "update_schedule", on).await.unwrap_err();
    assert!(why.contains("only the person"), "{why}");

    // Changing the agent such a schedule runs is heard of by the person too.
    let told = json!({ "agent": "migration-reviewer", "instructions": "You review with care." });
    call_tool(&tools, "update_agent", told).await.unwrap();
    assert!(f.notice().await.contains("was changed by a chat"));

    // One that asks for no more than Ask first runs on its timer.
    let narrow = json!({ "cron": "0 9 * * *", "task": "Look.", "agent": "migration-reviewer" });
    let made = call_tool(&tools, "add_schedule", narrow).await.unwrap();
    assert!(made.contains("next at"), "{made}");
    let views = f.schedule_views().await;
    assert!(views[1].schedule.enabled);
    assert_eq!(
        views[1].schedule.job.as_ref().unwrap().permission_mode,
        PermissionMode::Default
    );
}
