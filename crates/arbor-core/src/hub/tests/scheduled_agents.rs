//! Schedules that run an agent from the library, driven the way an interface drives them.

use super::*;
use crate::library::{AgentDraft, Place};
use crate::schedule::AgentJob;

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

    // Run now: an agent of its own, as the library has it, in the schedule's folder.
    f.hub.command(Command::RunSchedule { id });
    let at_work = f.schedule_when(|s| s.running.is_some()).await;
    assert_eq!(at_work.schedule.last_run, None);
    let spec = f.on_codex.lock().unwrap().last().cloned().unwrap();
    assert_eq!(spec.cwd, f.dir.path());
    assert_eq!(spec.model.as_deref(), Some("gpt-small"));
    assert_eq!(spec.effort.as_deref(), Some("low"));
    assert_eq!(spec.permission_mode, PermissionMode::Bypass);
    assert_eq!(spec.instructions.as_deref(), Some("You merge."));
    assert!(spec.ephemeral);
    assert!(spec.team.is_empty());
    // It is given the application's own tools, as no feature's agent.
    assert_eq!(spec.tool_servers.len(), 1);
    let refused = call_tool(
        &spec.tool_servers[0],
        "note_progress",
        json!({ "done": "x", "left": "y" }),
    )
    .await
    .unwrap_err();
    assert!(
        refused.contains("Only the agents of a feature"),
        "{refused}"
    );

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
    assert_eq!(f.on_codex.lock().unwrap().len(), 1);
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
