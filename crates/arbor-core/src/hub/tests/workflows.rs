//! Workflows, driven the way an interface and an architect drive them.

use super::*;
use crate::agent::{Role, Stage};
use crate::workflow::WorkflowDraft;

fn worker(name: &str) -> Role {
    Role {
        name: name.into(),
        description: format!("What {name} does."),
        instructions: String::new(),
        model: None,
        effort: None,
        runs_on: None,
    }
}

/// Build, then a review that sends the work back.
fn build_and_review() -> WorkflowDraft {
    let stage = |name: &str, worker: &str, back_to| Stage {
        name: name.into(),
        workers: vec![worker.into()],
        back_to,
        max_rounds: 2,
        closing: false,
        at: None,
    };
    WorkflowDraft {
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
    }
}

/// A team left for its architect to lay out by one of the person's workflows.
fn to_choose() -> TeamDesign {
    TeamDesign {
        architect_model: Some("big".into()),
        choose_workflow: true,
        ..TeamDesign::default()
    }
}

impl Fixture {
    /// Keep a workflow and return them all as they then are.
    async fn save_workflow(&mut self, id: Option<u64>, draft: WorkflowDraft) -> Vec<Workflow> {
        self.hub.command(Command::SaveWorkflow {
            id,
            draft,
            request: None,
        });
        self.next(|change| match change {
            Change::Workflows { workflows } => Some(workflows.clone()),
            _ => None,
        })
        .await
    }

    /// Why `draft` was not kept.
    async fn workflow_refused(&mut self, id: Option<u64>, draft: WorkflowDraft) -> String {
        self.hub.command(Command::SaveWorkflow {
            id,
            draft,
            request: Some(7),
        });
        self.next(|change| match change {
            Change::WorkflowSaved {
                request: 7,
                problem,
            } => problem.clone(),
            _ => None,
        })
        .await
    }

    /// The cards whose architects are choosing a workflow, as next told.
    async fn choosing(&mut self) -> Vec<u64> {
        self.next(|change| match change {
            Change::Choosing { cards } => Some(cards.clone()),
            _ => None,
        })
        .await
    }

    /// Wait until the agents of `card` have been started.
    async fn running(&mut self, card: u64) {
        self.next(|change| match change {
            Change::Run { card: of, .. } if *of == card => Some(()),
            _ => None,
        })
        .await;
    }
}

/// Whether a card's terminal has a notice with `part` in it.
fn told(entries: &[Entry], part: &str) -> bool {
    entries
        .iter()
        .any(|entry| matches!(entry, Entry::Notice { text, .. } if text.contains(part)))
}

#[tokio::test(start_paused = true)]
async fn workflows_are_kept_and_a_feature_remembers_which_it_came_from() {
    let mut f = fixture();
    let kept = f.save_workflow(None, build_and_review()).await;
    assert_eq!(kept.len(), 1);
    let id = kept[0].id;
    assert_eq!(kept[0].team.stages[1].back_to, Some(0));

    // What cannot be kept is refused with the reason, and nothing changes.
    let twice = WorkflowDraft {
        name: "build and REVIEW".into(),
        ..build_and_review()
    };
    let why = f.workflow_refused(None, twice).await;
    assert!(why.contains("already a workflow"), "{why}");
    let why = f.workflow_refused(Some(99), build_and_review()).await;
    assert!(why.contains("no longer there"), "{why}");
    let mut broken = build_and_review();
    broken.name = "Broken".into();
    broken.team.workers.pop();
    let why = f.workflow_refused(None, broken).await;
    assert!(why.contains("not in the team"), "{why}");

    // Changed under the same id, under its own name.
    let mut renamed = build_and_review();
    renamed.description = "For anything risky.".into();
    let kept = f.save_workflow(Some(id), renamed).await;
    assert_eq!(
        (kept.len(), kept[0].description.as_str()),
        (1, "For anything risky.")
    );

    // A feature the person laid out by it.
    let team = kept[0].team_for(&TeamDesign::default(), true);
    let card = f.create_with("Add search", team, false).await;

    // They are there when the application is next opened.
    f.hub.shutdown().await;
    let hub = start(&f.dir);
    let snapshot = hub.snapshot().await.unwrap();
    assert_eq!(snapshot.workflows, kept);
    assert_eq!(snapshot.cards[0].team.workflow, Some(id));
    assert!(snapshot.choosing.is_empty());

    // Forgotten, the feature keeps its team and no longer says where it came from.
    let mut updates = hub.subscribe();
    hub.command(Command::DeleteWorkflow { id });
    let team = loop {
        if let Change::Board { cards } = updates.recv().await.unwrap().change {
            break cards.iter().find(|c| c.id == card).unwrap().team.clone();
        }
    };
    assert_eq!(team.workflow, None);
    assert_eq!(team.workers.len(), 2);
    assert!(hub.snapshot().await.unwrap().workflows.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_architect_chooses_the_workflow_its_feature_follows() {
    let mut f = fixture();
    let workflow = f.save_workflow(None, build_and_review()).await[0].id;
    let card = f.create_with("Add search", to_choose(), true).await;
    assert_eq!(f.choosing().await, [card]);
    // Pressing start again while it chooses does not start a second team.
    f.hub.command(Command::StartCard { id: card });
    assert!(f.notice().await.contains("choosing a workflow"));
    assert_eq!(f.choosing().await, Vec::<u64>::new());
    f.running(card).await;

    // It was asked as the architect the feature has, where it could change nothing.
    let spawned = f.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    let asked = &spawned[0];
    assert_eq!(asked.model.as_deref(), Some("big"));
    assert_eq!(asked.permission_mode, PermissionMode::Plan);
    assert!(asked.ephemeral && asked.team.is_empty());
    // And the feature's own agents were started with the team of the one it chose.
    let started = &spawned[1];
    assert!(!started.ephemeral);
    assert_eq!(started.model.as_deref(), Some("big"));
    let names: Vec<&str> = started.team.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["builder", "reviewer"]);
    assert_eq!(started.stages.len(), 2);

    // The feature has that team from now on, and says where it came from.
    let snapshot = f.hub.snapshot().await.unwrap();
    let team = &snapshot.cards[0].team;
    assert_eq!(
        (team.workflow, team.choose_workflow),
        (Some(workflow), false)
    );
    assert_eq!(team.workers.len(), 2);
    let entries = f.root_entries(card).await;
    assert!(
        told(
            &entries,
            "chose your workflow \"Build and review\" for this feature. It wants a second pair of eyes."
        ),
        "{entries:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_feature_no_workflow_fits_starts_without_one() {
    let mut f = fixture();
    f.save_workflow(None, build_and_review()).await;

    // None fits: the architect decides for itself, and is not asked again.
    let card = f.create_with("A typo", to_choose(), true).await;
    f.running(card).await;
    let entries = f.root_entries(card).await;
    assert!(
        told(&entries, "chose none of your workflows"),
        "{entries:?}"
    );
    assert!(told(&entries, "It is one word."), "{entries:?}");
    let snapshot = f.hub.snapshot().await.unwrap();
    let team = &snapshot.cards[0].team;
    assert_eq!((team.workflow, team.choose_workflow), (None, false));
    assert!(f.spawned.lock().unwrap()[1].team.is_empty());

    // An answer that is no choice: it starts all the same, and says why it has no workflow.
    let card = f.create_with("Unsure", to_choose(), true).await;
    f.running(card).await;
    let entries = f.root_entries(card).await;
    assert!(
        told(
            &entries,
            "could not choose a workflow: it did not answer with a workflow"
        ),
        "{entries:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_choice_that_is_called_off_starts_nothing() {
    let mut f = fixture();
    f.save_workflow(None, build_and_review()).await;
    let card = f
        .create_with("A feature never chosen for", to_choose(), true)
        .await;
    assert_eq!(f.choosing().await, [card]);
    f.hub.command(Command::StopCard { id: card });
    assert_eq!(f.choosing().await, Vec::<u64>::new());
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(
        f.spawned.lock().unwrap().len(),
        1,
        "only the one that was asked"
    );
    assert!(f.hub.snapshot().await.unwrap().runs.is_empty());
}

#[tokio::test(start_paused = true)]
async fn with_no_workflows_kept_there_is_nothing_to_choose() {
    let mut f = fixture();
    let card = f.create_with("Add search", to_choose(), true).await;
    f.running(card).await;
    let spawned = f.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 1);
    assert!(!spawned[0].ephemeral);
}

#[tokio::test(start_paused = true)]
async fn an_agent_adds_a_feature_that_follows_a_workflow() {
    let mut f = fixture();
    let workflow = f.save_workflow(None, build_and_review()).await[0].id;
    f.finished("Checkout page").await;
    let tools = f.tools_of(0);

    let add =
        json!({ "title": "Add search", "description": "A box.", "workflow": "build and review" });
    let said = call_tool(&tools, "add_feature", add).await.unwrap();
    assert!(said.contains("in the backlog"), "{said}");
    let snapshot = f.hub.snapshot().await.unwrap();
    let added = snapshot
        .cards
        .iter()
        .find(|c| c.title == "Add search")
        .unwrap();
    assert_eq!(added.team.workflow, Some(workflow));
    assert_eq!(added.team.stages.len(), 2);

    // Left to the new feature's own architect.
    let add = json!({ "title": "Add sorting", "description": "By date.", "workflow": "choose" });
    call_tool(&tools, "add_feature", add).await.unwrap();
    let snapshot = f.hub.snapshot().await.unwrap();
    let added = snapshot
        .cards
        .iter()
        .find(|c| c.title == "Add sorting")
        .unwrap();
    assert!(added.team.choose_workflow && added.team.workers.is_empty());

    // One there is not: it is told which there are.
    let add =
        json!({ "title": "Add paging", "description": "Ten a page.", "workflow": "waterfall" });
    let why = call_tool(&tools, "add_feature", add).await.unwrap_err();
    assert!(
        why.contains("\"Build and review\" (For changes that want a second pair of eyes.)"),
        "{why}"
    );
}
