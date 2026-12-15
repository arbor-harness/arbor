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
