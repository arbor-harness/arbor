//! Features sharing a subscription that is nearly used up: what is left goes to the one first
//! on the board, and the others wait until they are told to carry on.

use super::*;

impl Fixture {
    /// Create a feature described as `description`, and return it once its architect is at
    /// work, with the tools that architect was given.
    async fn working(&mut self, title: &str, description: &str) -> (u64, ToolServer) {
        self.hub.command(Command::CreateCard {
            draft: CardDraft {
                description: description.into(),
                ..draft(title)
            },
            start: true,
        });
        let id = self
            .next(|change| match change {
                Change::Board { cards } => cards.iter().find(|c| c.title == title).map(|c| c.id),
                _ => None,
            })
            .await;
        self.next(|change| match change {
            Change::Run { card, run } if *card == id && run.status == RunStatus::Working => {
                Some(())
            }
            _ => None,
        })
        .await;
        let tools = self.spawned.lock().unwrap().last().unwrap().tool_servers[0].clone();
        (id, tools)
    }

    /// Have the first provider report its general limit `used`, resetting in an hour, and
    /// return what the person was told until it was shown.
    async fn used(&mut self, used: f64) -> Vec<String> {
        let resets_at = Some((now_ms() / 1000) as i64 + 60 * 60);
        let _ = self.hub.messages.send(Message::Limits {
            provider: "claude".into(),
            rate_limit: RateLimit {
                status: None,
                windows: vec![crate::event::RateWindow {
                    name: "five_hour".into(),
                    utilization: Some(used),
                    resets_at,
                    label: None,
                    group: None,
                }],
            },
        });
        let mut told = Vec::new();
        self.next(|change| match change {
            Change::Notice { text, .. } => {
                told.push(text.clone());
                None
            }
            Change::Usage { .. } => Some(()),
            _ => None,
        })
        .await;
        told
    }

    /// Wait, for five seconds at most, until the architect of `card` has a notice with
    /// `part` in it.
    async fn told_soon(&self, card: u64, part: &str) {
        tokio::time::timeout(Duration::from_secs(5), self.told(card, part))
            .await
            .unwrap_or_else(|_| panic!("the architect of {card} was never told {part:?}"));
    }

    /// What the architect of `card` said, all of it.
    async fn said(&self, card: u64) -> String {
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

const PAUSED: &str = "asked the architect to stop after the step it is on";
const CARRIED_ON: &str = "told the architect to carry on";

#[tokio::test]
async fn what_is_left_of_a_nearly_spent_subscription_goes_to_the_feature_first_on_the_board() {
    let mut f = fixture();
    let (checkout, checkout_tools) = f.working("Checkout", "This never finishes.").await;
    let (search, search_tools) = f.working("Search", "This takes a while.").await;

    let told = f.used(0.92).await;
    assert!(
        told.iter()
            .any(|text| text.contains("Fake is 92% used until")
                && text.contains("2 features are drawing on it")
                && text.contains("Arbor asked \"Search\" to stop after the step it is on")
                && text.contains("goes to \"Checkout\", which is first of them on the board")
                && text.contains("Moving a card up the In progress column")),
        "{told:?}"
    );
    f.told_soon(search, PAUSED).await;
    // The architect had it in full, and stops where it is.
    while !f.said(search).await.contains("note_progress") {
        tokio::time::sleep(THINKING).await;
    }
    let said = f.said(search).await;
    assert!(
        said.contains("The Fake subscription you run on is 92% used until")
            && said.contains("puts \"Checkout\" first")
            && said.contains("Arbor will tell you to carry on"),
        "{said}"
    );
    assert!(!noticed(&f.root_entries(checkout).await, PAUSED));

    // It brings in no helper meanwhile, and is not taken to have handed its work over.
    let refused = call_tool(
        &search_tools,
        "hand_to_worker",
        json!({ "provider": "codex", "task": "Read the docs." }),
    )
    .await
    .unwrap_err();
    assert!(
        refused.contains("Fake is nearly spent")
            && refused.contains("Arbor will tell you when to carry on"),
        "{refused}"
    );
    let listed = loop {
        let listed = call_tool(&checkout_tools, "list_features", json!({}))
            .await
            .unwrap();
        if listed.contains("held back while Fake is nearly spent") {
            break listed;
        }
        tokio::time::sleep(THINKING).await;
    };
    assert!(!listed.contains("\"review\""), "{listed}");

    // A second report of the same is no news to anyone.
    let told = f.used(0.93).await;
    assert!(told.is_empty(), "{told:?}");
}

#[tokio::test]
async fn a_feature_held_back_carries_on_once_its_subscription_has_room_again() {
    let mut f = fixture();
    f.working("Checkout", "This never finishes.").await;
    let (search, _) = f.working("Search", "This never finishes.").await;
    f.used(0.92).await;
    f.told_soon(search, PAUSED).await;

    f.used(0.5).await;
    f.told_soon(search, CARRIED_ON).await;
    while !f.said(search).await.contains("Fake has room for you again") {
        tokio::time::sleep(THINKING).await;
    }
}

#[tokio::test]
async fn a_feature_held_back_carries_on_once_the_one_ahead_of_it_has_finished() {
    let mut f = fixture();
    let (checkout, _) = f.working("Checkout", "This never finishes.").await;
    let (search, _) = f.working("Search", "This never finishes.").await;
    f.used(0.92).await;
    f.told_soon(search, PAUSED).await;

    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id: checkout,
        text: "That will do.".into(),
    });
    f.told_soon(search, CARRIED_ON).await;
}

#[tokio::test]
async fn nobody_is_held_back_while_one_feature_alone_is_at_work() {
    let mut f = fixture();
    f.finished("Checkout").await;
    let (search, _) = f.working("Search", "This never finishes.").await;

    let told = f.used(0.95).await;
    assert!(told.is_empty(), "{told:?}");
    assert!(!noticed(&f.root_entries(search).await, PAUSED));
}

#[tokio::test]
async fn a_chat_is_never_held_back() {
    let mut f = fixture();
    f.hub.command(Command::CreateChat {
        text: "This never finishes.".into(),
        images: Vec::new(),
        cwd: String::new(),
        provider: "claude".into(),
        model: None,
        effort: None,
    });
    let chat = f
        .next(|change| match change {
            Change::Run { card, run } if run.status == RunStatus::Working => Some(*card),
            _ => None,
        })
        .await;
    let (search, _) = f.working("Search", "This never finishes.").await;

    let told = f.used(0.95).await;
    assert!(told.is_empty(), "{told:?}");
    for card in [chat, search] {
        assert!(!noticed(&f.root_entries(card).await, PAUSED));
    }
}
