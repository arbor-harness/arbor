//! Goals: a feature's agents are sent back to work until its goal is met.

use super::*;
use crate::goal::{GoalDraft, Standing};

fn goal(text: &str, check: Option<&str>, limit: u32) -> Option<GoalDraft> {
    Some(GoalDraft {
        text: text.into(),
        check: check.map(str::to_owned),
        limit: Some(limit),
    })
}

impl Fixture {
    /// Wait until the only card's goal stands as `wanted` with its agents handed over.
    async fn goal_stands(&mut self, wanted: Standing) -> Card {
        self.next(|change| match change {
            Change::Board { cards } => cards
                .first()
                .filter(|card| {
                    card.column == Column::Review
                        && card
                            .goal
                            .as_ref()
                            .is_some_and(|goal| goal.standing == wanted)
                })
                .cloned(),
            _ => None,
        })
        .await
    }
}

#[tokio::test(start_paused = true)]
async fn agents_are_sent_back_to_a_goal_until_its_limit_and_again_once_the_person_speaks() {
    let mut f = fixture();
    let id = f.create("Dark mode", false).await;
    f.hub.command(Command::SetGoal {
        id,
        goal: goal("Every page is dark", None, 2),
    });
    f.hub.command(Command::StartCard { id });

    let card = f.goal_stands(Standing::GaveUp).await;
    assert_eq!(card.goal.as_ref().unwrap().rounds, 2);
    // The architect was told of the goal from its start, and how to say it is met.
    let told = f.spawned.lock().unwrap()[0].instructions.clone().unwrap();
    assert!(
        told.contains("Every page is dark") && told.contains("goal_status"),
        "{told}"
    );
    let said = f.root_entries(id).await;
    assert!(noticed(&said, "round 1 of 2") && noticed(&said, "round 2 of 2"));
    assert!(noticed(&said, "not met after 2 rounds"));
    // Three turns: the brief, and the two it was sent back for.
    let turns = said
        .iter()
        .filter(|e| matches!(e, Entry::TurnEnd(_)))
        .count();
    assert_eq!(turns, 3);

    // What the person says next is a fresh start on it.
    f.hub.command(Command::SendMessage {
        id,
        text: "Try the settings page too.".into(),
        images: Vec::new(),
    });
    f.card_in(Column::InProgress).await;
    let card = f.goal_stands(Standing::GaveUp).await;
    assert_eq!(card.goal.unwrap().rounds, 2);
    let said = f.root_entries(id).await;
    assert_eq!(
        said.iter()
            .filter(|e| matches!(e, Entry::TurnEnd(_)))
            .count(),
        6
    );
}

#[tokio::test(start_paused = true)]
async fn a_goal_typed_into_a_running_session_takes_over_and_ends_when_the_architect_says_so() {
    let mut f = fixture();
    let card = f.finished("Dark mode").await;
    assert_eq!(card.goal, None);

    f.hub.command(Command::SendMessage {
        id: card.id,
        text: "/goal Every page is dark\nrounds: 50".into(),
        images: Vec::new(),
    });
    f.card_in(Column::InProgress).await;
    // Shown as it was typed, and not handed over while it is open.
    let said = f.root_entries(card.id).await;
    assert!(said.iter().any(|entry| matches!(
        entry,
        Entry::User { text, .. } if text == "/goal Every page is dark\nrounds: 50"
    )));

    let tools = f.tools_of(0);
    assert!(
        call_tool(&tools, "goal_status", json!({ "state": "met", "why": " " }))
            .await
            .is_err()
    );
    call_tool(
        &tools,
        "goal_status",
        json!({ "state": "met", "why": "Every page was opened and is dark." }),
    )
    .await
    .unwrap();
    let card = f.goal_stands(Standing::Met).await;
    let goal = card.goal.unwrap();
    assert!(goal.rounds < 50, "{}", goal.rounds);
    assert_eq!(
        goal.last.as_deref(),
        Some("Every page was opened and is dark.")
    );
    assert!(noticed(
        &f.root_entries(card.id).await,
        "says the goal is met"
    ));

    // Asked for alone, it says where the goal stands; cleared, the goal is gone.
    let send = |text: &str| Command::SendMessage {
        id: card.id,
        text: text.into(),
        images: Vec::new(),
    };
    f.hub.command(send("/goal"));
    f.told(card.id, "Goal: Every page is dark\nMet.").await;
    f.hub.command(send("/goal clear"));
    f.next(|change| match change {
        Change::Board { cards } => cards.first().filter(|card| card.goal.is_none()).map(|_| ()),
        _ => None,
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn an_architect_that_cannot_go_on_without_the_person_is_let_through_to_them() {
    let mut f = fixture();
    let card = f.finished("Dark mode").await;
    f.hub.command(Command::SetGoal {
        id: card.id,
        goal: goal("Every page is dark", None, 50),
    });
    f.card_in(Column::InProgress).await;
    call_tool(
        &f.tools_of(0),
        "goal_status",
        json!({ "state": "blocked", "why": "Which dark?" }),
    )
    .await
    .unwrap();
    let card = f.goal_stands(Standing::Blocked).await;
    assert!(card.goal.unwrap().rounds < 50);
}

#[tokio::test]
async fn a_goal_with_a_check_is_met_when_the_check_passes_whatever_the_architect_says() {
    let mut f = fixture();
    let id = f.create("Dark mode", false).await;
    f.hub.command(Command::SetGoal {
        id,
        goal: goal(
            "The mark is there",
            Some("echo no mark yet; test -f mark"),
            2,
        ),
    });
    f.hub.command(Command::StartCard { id });
    let card = f.goal_stands(Standing::GaveUp).await;
    let goal = card.goal.clone().unwrap();
    assert_eq!(goal.rounds, 2);
    assert_eq!(
        goal.last.as_deref(),
        Some("The check did not pass: exit code 1.")
    );
    assert!(noticed(&f.root_entries(id).await, "checking the goal with"));

    // Saying it is met does not make it so.
    let said = call_tool(
        &f.tools_of(0),
        "goal_status",
        json!({ "state": "met", "why": "It is." }),
    )
    .await
    .unwrap();
    assert!(said.contains("Arbor checks this goal itself"), "{said}");

    std::fs::write(Path::new(card.place()).join("mark"), "").unwrap();
    f.hub.command(Command::SendMessage {
        id,
        text: "Look again.".into(),
        images: Vec::new(),
    });
    let card = f.goal_stands(Standing::Met).await;
    assert_eq!(card.goal.unwrap().rounds, 0);
}

#[tokio::test(start_paused = true)]
async fn only_a_feature_is_given_a_goal_and_a_goal_needs_words() {
    let mut f = fixture();
    let id = f.create("Dark mode", false).await;
    f.hub.command(Command::SetGoal {
        id,
        goal: goal(" ", None, 2),
    });
    assert!(f.notice().await.contains("A goal needs to say"));
    f.hub.command(Command::SetGoal { id, goal: None });
    assert!(f.notice().await.contains("has no goal"));

    // A feature an agent adds can be given one, without a command to check it.
    let card = f.finished("Another").await;
    call_tool(
        &f.tools_of(0),
        "add_feature",
        json!({ "title": "Third", "description": "More.", "goal": "It is done" }),
    )
    .await
    .unwrap();
    let goal = f
        .next(|change| match change {
            Change::Board { cards } => cards
                .iter()
                .find(|card| card.title == "Third")
                .map(|card| card.goal.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!((goal.text.as_str(), goal.check), ("It is done", None));
    let read = call_tool(
        &f.tools_of(0),
        "get_feature",
        json!({ "feature": card.id.to_string() }),
    )
    .await
    .unwrap();
    assert!(read.contains("\"goal\": null"), "{read}");
}

#[tokio::test]
async fn interrupting_calls_a_running_check_off_and_a_copy_cannot_speak_for_the_goal() {
    let mut f = fixture();
    let id = f.create("Dark mode", false).await;
    f.hub.command(Command::SetGoal {
        id,
        goal: goal("It is dark", Some("sleep 30"), 3),
    });
    f.hub.command(Command::StartCard { id });
    f.told(id, "checking the goal with").await;
    f.hub.command(Command::Interrupt { id });
    // Handed to the person with the goal still open, and nobody sent back.
    let card = f
        .next(|change| match change {
            Change::Board { cards } => cards
                .first()
                .filter(|card| card.column == Column::Review)
                .cloned(),
            _ => None,
        })
        .await;
    let goal = card.goal.unwrap();
    assert_eq!((goal.standing, goal.rounds), (Standing::Open, 0));
    assert!(noticed(&f.root_entries(id).await, "check was called off"));
}
