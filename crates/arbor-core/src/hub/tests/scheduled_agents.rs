//! Schedules that run an agent from the library, driven the way an interface drives them.

use super::*;
use crate::library::{AgentDraft, Place};
use crate::schedule::{AgentJob, EARLIER_RUNS_KEPT};

fn merger() -> AgentDraft {
    AgentDraft {
        name: "pr-merger".into(),
        description: "Merges what is approved.".into(),
        instructions: " You merge. ".into(),
        provider: Some("codex".into()),
        model: Some("gpt-small".into()),
        effort: Some("low".into()),
        place: Place::AnyTime,
        every_feature: false,
    }
}

impl Fixture {
    /// Put an agent in the library and return its id.
    async fn library_agent(&mut self, draft: AgentDraft) -> u64 {
        let name = draft.name.clone();
        self.hub.command(Command::SaveAgent {
            id: None,
            draft,
            request: None,
        });
        self.next(|change| match change {
            Change::Agents { agents } => agents.iter().find(|a| a.name == name).map(|a| a.id),
            _ => None,
        })
        .await
    }

    /// A schedule that runs `agent` on `task` in this test's folder, never asking.
    fn job(&self, agent: u64, task: &str) -> Command {
        Command::CreateSchedule {
            draft: ScheduleDraft {
                card: None,
                question: task.into(),
                cron: "0 9 * * *".into(),
                job: Some(AgentJob {
                    agent,
                    cwd: self.dir.path().display().to_string(),
                    permission_mode: PermissionMode::Bypass,
                }),
            },
        }
    }

    /// A schedule that runs `agent` on `task` in `folder`, never asking.
    fn job_in(&self, agent: u64, task: &str, folder: &Path) -> Command {
        Command::CreateSchedule {
            draft: ScheduleDraft {
                card: None,
                question: task.into(),
                cron: "0 9 * * *".into(),
                job: Some(AgentJob {
                    agent,
                    cwd: folder.display().to_string(),
                    permission_mode: PermissionMode::Bypass,
                }),
            },
        }
    }

    /// Run schedule `id` now and wait for the run to be kept, as a run other than `before`.
    async fn run_through(&mut self, id: u64, before: Option<u64>) -> ScheduleRun {
        self.hub.command(Command::RunSchedule { id });
        self.schedule_when(|s| {
            s.running.is_none()
                && s.schedule
                    .last_run
                    .as_ref()
                    .is_some_and(|run| run.card != before)
        })
        .await
        .schedule
        .last_run
        .unwrap()
    }

    /// The cards there are, run cards among them.
    async fn all_cards(&self) -> Vec<Card> {
        self.hub.snapshot().await.unwrap().cards
    }

    /// Wait until the session of `card` has no agent process left.
    async fn gone_quiet(&self, card: u64) -> RunView {
        loop {
            let snapshot = self.hub.snapshot().await.unwrap();
            let run = snapshot.runs.iter().find(|run| run.card == card).unwrap();
            if !run.run.live {
                return run.run.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The only schedule there is, once `ready` says it is as wanted.
    async fn schedule_when(&mut self, ready: impl Fn(&ScheduleView) -> bool) -> ScheduleView {
        self.next(|change| match change {
            Change::Schedules { schedules } => schedules.first().filter(|s| ready(s)).cloned(),
            _ => None,
        })
        .await
    }
}

#[tokio::test(start_paused = true)]
async fn a_schedule_runs_an_agent_from_the_library_and_keeps_its_report() {
    let mut f = fixture();
    let agent = f.library_agent(merger()).await;
    f.hub.command(f.job(agent, "  Merge what is approved.  "));
    let made = f.schedule_when(|_| true).await;
    assert_eq!(made.schedule.card, None);
    assert_eq!(made.schedule.question, "Merge what is approved.");
    assert!(made.next_run_ms.is_some());
    assert_eq!(made.running, None);
    let id = made.schedule.id;

    // Run now: an agent of its own, as the library has it, in the schedule's folder, as the
    // lead of a card of its own.
    f.hub.command(Command::RunSchedule { id });
    let at_work = f.schedule_when(|s| s.running.is_some()).await;
    assert_eq!(at_work.schedule.last_run, None);
    let card = at_work.running.unwrap().card.expect("a card of its own");
    let spec = f.on_codex.lock().unwrap().last().cloned().unwrap();
    assert_eq!(spec.cwd, f.dir.path());
    assert_eq!(spec.model.as_deref(), Some("gpt-small"));
    assert_eq!(spec.effort.as_deref(), Some("low"));
    assert_eq!(spec.permission_mode, PermissionMode::Bypass);
    let told = spec.instructions.clone().unwrap();
    assert!(told.ends_with("You merge."), "{told}");
    // Its conversation is kept, to be read and continued.
    assert!(!spec.ephemeral);
    assert!(spec.team.is_empty());
    // It is given the application's own tools, as its card's lead, and keeps its notes there.
    assert_eq!(spec.tool_servers.len(), 1);
    call_tool(
        &spec.tool_servers[0],
        "note_progress",
        json!({ "done": "x", "left": "y" }),
    )
    .await
    .unwrap();

    // Asked again while it is at work, it is not started twice.
    f.hub.command(Command::RunSchedule { id });
    assert!(f.notice().await.contains("still at work"));

    let done = f.schedule_when(|s| s.schedule.last_run.is_some()).await;
    assert_eq!(done.running, None);
    let run = done.schedule.last_run.unwrap();
    assert!(run.delivered);
    assert_eq!(run.note, "Finished.");
    assert_eq!(run.report.as_deref(), Some("Done: Merge what is approved."));
    assert!(run.took_ms.is_some());
    assert_eq!(run.card, Some(card));
    assert_eq!(f.on_codex.lock().unwrap().len(), 1);
    let kept = f
        .all_cards()
        .await
        .into_iter()
        .find(|c| c.id == card)
        .unwrap();
    assert_eq!(kept.progress.unwrap().done, "x");
    // Its token went with it.
    let (url, auth) = reach(&spec.tool_servers[0]);
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    assert_eq!(post(url, &[("Authorization", auth)], &request).await.0, 401);

    // The next run is a new agent, and the one before is remembered.
    f.hub.command(Command::RunSchedule { id });
    let again = f
        .schedule_when(|s| !s.schedule.earlier_runs.is_empty())
        .await;
    assert_eq!(again.schedule.earlier_runs.len(), 1);
    assert_eq!(f.on_codex.lock().unwrap().len(), 2);

    // It is saved with the board.
    f.hub.shutdown().await;
    let reopened = start(&f.dir);
    let saved = reopened.snapshot().await.unwrap().schedules;
    assert_eq!(saved[0].schedule.job.as_ref().unwrap().agent, agent);
    assert_eq!(saved[0].schedule.earlier_runs.len(), 1);
    assert_eq!(saved[0].running, None);
}

#[tokio::test(start_paused = true)]
async fn what_a_scheduled_agent_asks_leave_for_is_refused() {
    let mut f = fixture();
    let agent = f.library_agent(merger()).await;
    f.hub.command(f.job(agent, "Deploy, which needs approval."));
    let id = f.schedule_when(|_| true).await.schedule.id;
    f.hub.command(Command::RunSchedule { id });
    let run = f
        .schedule_when(|s| s.schedule.last_run.is_some())
        .await
        .schedule
        .last_run
        .unwrap();
    assert!(run.delivered);
    assert_eq!(run.note, "Finished, with one thing refused.");
    assert_eq!(
        run.steps,
        [
            "Bash: make deploy",
            "Refused, with nobody there to ask: make deploy"
        ]
    );
    assert_eq!(run.report, None);
    // Nothing is left waiting on an answer in its session.
    let card = run.card.unwrap();
    assert!(f.gone_quiet(card).await.approvals.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_scheduled_agent_can_be_stopped_and_goes_with_its_schedule_or_its_agent() {
    let mut f = fixture();
    // One set to run on whatever its feature runs on has no feature here: the first CLI.
    let agent = f
        .library_agent(AgentDraft {
            provider: None,
            ..merger()
        })
        .await;
    f.hub
        .command(f.job(agent, "Build something that never finishes."));
    let id = f.schedule_when(|_| true).await.schedule.id;
    f.hub.command(Command::RunSchedule { id });
    f.schedule_when(|s| s.running.is_some()).await;
    assert_eq!(f.spawned.lock().unwrap().len(), 1);
    assert_eq!(f.spawned.lock().unwrap()[0].model, None);

    f.hub.command(Command::StopSchedule { id });
    let stopped = f.schedule_when(|s| s.schedule.last_run.is_some()).await;
    assert_eq!(stopped.running, None);
    let run = stopped.schedule.last_run.unwrap();
    assert!(!run.delivered);
    assert_eq!(run.note, "Stopped before it finished.");
    // Its session goes with it, and its conversation stays.
    let first = run.card.unwrap();
    assert!(!f.gone_quiet(first).await.live);

    // Taken out of the library while at work, its schedule goes, and the run with it.
    f.hub.command(Command::RunSchedule { id });
    f.schedule_when(|s| s.running.is_some()).await;
    f.hub.command(Command::DeleteAgent { id: agent });
    let left = f
        .next(|change| match change {
            Change::Schedules { schedules } => Some(schedules.clone()),
            _ => None,
        })
        .await;
    assert!(left.is_empty());
    // And the cards of its runs.
    assert!(f.all_cards().await.is_empty());
    f.hub.shutdown().await;
    let reopened = start(&f.dir);
    assert!(reopened.snapshot().await.unwrap().schedules.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_schedule_that_cannot_run_its_agent_says_why() {
    let mut f = fixture();
    let agent = f.library_agent(merger()).await;
    let with = |agent: u64, cwd: String, task: &str| Command::CreateSchedule {
        draft: ScheduleDraft {
            card: None,
            question: task.into(),
            cron: "0 9 * * *".into(),
            job: Some(AgentJob {
                agent,
                cwd,
                permission_mode: PermissionMode::Default,
            }),
        },
    };
    let here = f.dir.path().display().to_string();
    f.hub.command(with(99, here.clone(), "Merge."));
    assert!(f.notice().await.contains("no longer in the library"));
    f.hub.command(with(agent, "  ".into(), "Merge."));
    assert!(f.notice().await.contains("needs a folder"));
    f.hub
        .command(with(agent, format!("{here}/nowhere"), "Merge."));
    assert!(f.notice().await.contains("does not exist"));
    f.hub.command(with(agent, here.clone(), " "));
    assert!(f.notice().await.contains("needs a task"));

    // Its folder gone by the time it comes due: nothing is started, and the schedule says so.
    let folder = f.dir.path().join("project");
    std::fs::create_dir(&folder).unwrap();
    f.hub
        .command(with(agent, folder.display().to_string(), "Merge."));
    let id = f.schedule_when(|_| true).await.schedule.id;
    std::fs::remove_dir(&folder).unwrap();
    f.hub.command(Command::RunSchedule { id });
    let run = f
        .schedule_when(|s| s.schedule.last_run.is_some())
        .await
        .schedule
        .last_run
        .unwrap();
    assert!(!run.delivered);
    assert!(
        run.note.starts_with("Not started: The folder"),
        "{}",
        run.note
    );
    assert!(f.on_codex.lock().unwrap().is_empty());
}

/// A folder in a git repository with one commit, where a feature would get a copy of its own.
fn repository(f: &Fixture) -> PathBuf {
    let project = f.dir.path().join("shop");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("a.txt"), "one\n").unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "t"],
        &["config", "user.email", "t@t"],
        &["add", "."],
        &["commit", "-q", "-m", "first"],
    ] {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(args)
            .output()
            .unwrap();
        assert!(done.status.success(), "git {args:?}");
    }
    project
}

#[tokio::test(start_paused = true)]
async fn a_run_is_kept_as_a_card_off_the_board_that_worked_in_the_folder_itself() {
    let mut f = fixture();
    let project = repository(&f);
    let agent = f.library_agent(merger()).await;
    f.hub
        .command(f.job_in(agent, "Merge what is approved.", &project));
    let id = f.schedule_when(|_| true).await.schedule.id;
    let run = f.run_through(id, None).await;
    assert_eq!(run.note, "Finished.");
    let card = run.card.expect("the run has a card");

    let kept = f
        .all_cards()
        .await
        .into_iter()
        .find(|c| c.id == card)
        .unwrap();
    assert_eq!(kept.schedule, Some(id));
    assert_eq!(kept.title, "pr-merger");
    assert_eq!(kept.cwd, project.display().to_string());
    assert_eq!(kept.permission_mode, PermissionMode::Bypass);
    assert_eq!(kept.team.provider, "codex");
    assert!(kept.session.is_some(), "its conversation can be continued");
    // In the folder itself: no copy of the project, though the folder could have one.
    assert!(!kept.own_copy);
    assert_eq!(kept.copy, None);
    let spec = f.on_codex.lock().unwrap().last().cloned().unwrap();
    assert_eq!(spec.cwd, project);
    // Nothing is left running between runs.
    assert!(!f.gone_quiet(card).await.live);
    // Its first message is the task alone.
    let said = f.root_entries(card).await;
    let first = said
        .iter()
        .find_map(|entry| match entry {
            Entry::User { text, .. } => Some(text.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        first.starts_with("Merge what is approved.\n\n[This task was given"),
        "{first}"
    );

    // Its card is saved with the board, and still says whose run it is.
    f.hub.shutdown().await;
    let reopened = start(&f.dir);
    let snapshot = reopened.snapshot().await.unwrap();
    let saved = snapshot.cards.iter().find(|c| c.id == card).unwrap();
    assert_eq!(saved.schedule, Some(id));
    assert_eq!(
        snapshot.schedules[0]
            .schedule
            .last_run
            .as_ref()
            .unwrap()
            .card,
        Some(card)
    );
    assert!(
        snapshot.runs.iter().any(|run| run.card == card),
        "what it did is kept"
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_is_no_feature_on_the_board_an_agent_reads() {
    let mut f = fixture();
    // A feature of the person's, on the first provider, whose architect reads the board.
    f.finished("Checkout page").await;
    let agent = f.library_agent(merger()).await;
    f.hub.command(f.job(agent, "Merge what is approved."));
    let id = f.schedule_when(|_| true).await.schedule.id;
    let card = f.run_through(id, None).await.card.unwrap();

    let tools = f.tools_of(0);
    let listed = call_tool(&tools, "list_features", json!({})).await.unwrap();
    assert!(listed.contains("Checkout page"), "{listed}");
    assert!(!listed.contains("pr-merger"), "{listed}");
    // Nor a session to ask, once its agent has gone.
    f.gone_quiet(card).await;
    let sessions = call_tool(&tools, "list_sessions", json!({})).await.unwrap();
    assert!(!sessions.contains("pr-merger"), "{sessions}");
    // Asked for by its id, as the schedule names it, it is read like any other.
    let read = call_tool(
        &tools,
        "get_feature",
        json!({ "feature": card.to_string() }),
    )
    .await
    .unwrap();
    assert!(read.contains("Merge what is approved."), "{read}");
    let schedule = call_tool(
        &tools,
        "get_schedule",
        json!({ "schedule": id.to_string() }),
    )
    .await
    .unwrap();
    let schedule: Value = serde_json::from_str(&schedule).unwrap();
    assert_eq!(schedule["last_run"]["feature"], card.to_string());
}

#[tokio::test(start_paused = true)]
async fn the_cards_of_runs_a_schedule_no_longer_remembers_go() {
    let mut f = fixture();
    let agent = f.library_agent(merger()).await;
    f.hub.command(f.job(agent, "Merge what is approved."));
    let id = f.schedule_when(|_| true).await.schedule.id;
    let mut cards = Vec::new();
    for _ in 0..EARLIER_RUNS_KEPT + 2 {
        let run = f.run_through(id, cards.last().copied()).await;
        cards.push(run.card.unwrap());
    }
    let schedule = f.hub.snapshot().await.unwrap().schedules[0]
        .schedule
        .clone();
    assert_eq!(schedule.earlier_runs.len(), EARLIER_RUNS_KEPT);
    assert!(schedule.earlier_runs.iter().all(|run| run.card.is_some()));
    let there: Vec<u64> = f.all_cards().await.iter().map(|c| c.id).collect();
    assert!(!there.contains(&cards[0]), "the oldest run's card is gone");
    assert_eq!(there, cards[1..], "the others are kept");
    let snapshot = f.hub.snapshot().await.unwrap();
    assert!(!snapshot.runs.iter().any(|run| run.card == cards[0]));
}

#[tokio::test(start_paused = true)]
async fn the_cards_of_runs_go_with_their_schedule_and_one_can_be_deleted_by_hand() {
    let mut f = fixture();
    let agent = f.library_agent(merger()).await;
    f.hub.command(f.job(agent, "Merge what is approved."));
    let id = f.schedule_when(|_| true).await.schedule.id;
    let first = f.run_through(id, None).await.card.unwrap();
    let second = f.run_through(id, Some(first)).await.card.unwrap();

    // Deleted by hand, a run's card is no longer pointed at.
    f.hub.command(Command::DeleteCard { id: second });
    let view = f
        .schedule_when(|s| {
            s.schedule
                .last_run
                .as_ref()
                .is_some_and(|run| run.card.is_none())
        })
        .await;
    assert_eq!(view.schedule.earlier_runs[0].card, Some(first));
    let there: Vec<u64> = f.all_cards().await.iter().map(|c| c.id).collect();
    assert_eq!(there, [first]);

    // Deleting the schedule takes the cards of its runs with it.
    f.hub.command(Command::DeleteSchedule { id });
    f.next(|change| match change {
        Change::Board { cards } => cards.is_empty().then_some(()),
        _ => None,
    })
    .await;
    assert!(f.hub.snapshot().await.unwrap().runs.is_empty());
}
