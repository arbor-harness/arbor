//! Chats: talking with a model without building anything.

use super::*;

impl Fixture {
    pub(super) async fn chat(&mut self, text: &str) -> Card {
        self.hub.command(Command::CreateChat {
            text: text.into(),
            images: Vec::new(),
            cwd: String::new(),
            provider: "claude".into(),
            model: Some("small".into()),
            effort: None,
        });
        // Answered, which is when a card's agents hand it back.
        self.next(|change| match change {
            Change::Board { cards } => cards
                .iter()
                .find(|card| card.chat && card.column == Column::Review)
                .cloned(),
            _ => None,
        })
        .await
    }

    /// Wait until the agents of `card` are, or are no longer, running.
    async fn live(&mut self, card: u64, wanted: bool) {
        loop {
            let snapshot = self.hub.snapshot().await.unwrap();
            if snapshot
                .runs
                .iter()
                .any(|run| run.card == card && run.run.live == wanted)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_chat_is_a_conversation_with_a_model_that_is_given_nothing_to_build_with() {
    let mut f = fixture();
    let chat = f
        .chat("What could make the board easier to read?\nI have a few thoughts.")
        .await;
    assert_eq!(chat.title, "What could make the board easier to read?");
    assert_eq!(chat.cwd, f.dir.path().display().to_string());
    assert_eq!(chat.copy, None);
    assert!(!chat.is_feature());

    // The model heard exactly what was said, and answered.
    let said = f.root_entries(chat.id).await;
    assert!(matches!(
        &said[0],
        Entry::User { text, .. }
            if text == "What could make the board easier to read?\nI have a few thoughts."
    ));
    assert!(
        said.iter()
            .any(|entry| matches!(entry, Entry::Text { text, .. }
            if text == "Done: What could make the board easier to read?")),
        "{said:?}"
    );

    // It runs on what was chosen, is told it is a chat, and reaches Arbor's own tools only.
    let spawned = f.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0].model.as_deref(), Some("small"));
    assert_eq!(spawned[0].tool_servers.len(), 1, "{:?}", spawned[0]);
    assert!(spawned[0].team.is_empty());
    let told = spawned[0].instructions.clone().unwrap_or_default();
    assert!(told.contains("This is a chat with the person"), "{told}");
    assert!(told.contains("do not edit files"), "{told}");
    assert!(told.contains("agents in the person's library"), "{told}");
    assert!(!told.contains("note_progress"), "{told}");
    assert!(!told.contains("hand_to_worker"), "{told}");
    // And how to link to a part of Arbor.
    assert!(told.contains(crate::links::BRIEF), "{told}");
    // It is told to spend few words, and nothing of reading, building or helpers.
    assert!(told.ends_with(crate::terse::REPLIES), "{told}");
}

#[tokio::test(start_paused = true)]
async fn saying_something_in_a_chat_that_has_stopped_picks_it_up_again() {
    let mut f = fixture();
    let chat = f.chat("Where should search go?").await;
    let session = chat.session.clone().expect("a conversation to go on with");
    f.hub.command(Command::StopCard { id: chat.id });
    f.live(chat.id, false).await;

    f.hub.command(Command::SendMessage {
        id: chat.id,
        text: "And filters?".into(),
        images: Vec::new(),
    });
    f.live(chat.id, true).await;
    loop {
        let said = f.root_entries(chat.id).await;
        if said
            .iter()
            .any(|entry| matches!(entry, Entry::Text { text, .. } if text == "Done: And filters?"))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let spawned = f.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].resume.as_deref(), Some(session.as_str()));
    assert_eq!(spawned[1].tool_servers.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_permissions_of_a_chat_can_be_changed_as_it_goes() {
    let mut f = fixture();
    let chat = f.chat("Where should search go?").await;
    assert_eq!(chat.permission_mode, PermissionMode::Default);

    // While its model runs, it is told, and nothing is started again for it.
    f.hub.command(Command::SetPermissions {
        id: chat.id,
        mode: PermissionMode::Bypass,
    });
    f.told(chat.id, "The CLI was told: Bypass.").await;
    assert_eq!(f.spawned.lock().unwrap().len(), 1);

    // Changed while its model has stopped, it is what the model is started with next.
    f.hub.command(Command::StopCard { id: chat.id });
    f.live(chat.id, false).await;
    f.hub.command(Command::SetPermissions {
        id: chat.id,
        mode: PermissionMode::AcceptEdits,
    });
    f.hub.command(Command::SendMessage {
        id: chat.id,
        text: "And filters?".into(),
        images: Vec::new(),
    });
    f.live(chat.id, true).await;
    let spawned = f.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1].permission_mode, PermissionMode::AcceptEdits);
}

#[tokio::test(start_paused = true)]
async fn a_chat_left_alone_stops_its_model_and_a_feature_does_not() {
    let mut f = fixture();
    let chat = f.chat("Where should search go?").await;
    let feature = f.finished("Build the page").await;
    // Something said meanwhile counts: it is idle from the answer to that, not from before.
    tokio::time::sleep(crate::hub::chat::IDLE - Duration::from_secs(60)).await;
    f.hub.command(Command::SendMessage {
        id: chat.id,
        text: "And filters?".into(),
        images: Vec::new(),
    });
    tokio::time::sleep(Duration::from_secs(120)).await;
    f.live(chat.id, true).await;

    tokio::time::sleep(crate::hub::chat::IDLE + Duration::from_secs(60)).await;
    f.live(chat.id, false).await;
    f.live(feature.id, true).await;
    // It was not cut off in the middle of anything, and goes on when spoken to.
    let snapshot = f.hub.snapshot().await.unwrap();
    let run = snapshot
        .runs
        .iter()
        .find(|run| run.card == chat.id)
        .unwrap();
    assert!(!run.run.interrupted);
    f.hub.command(Command::SendMessage {
        id: chat.id,
        text: "Still there?".into(),
        images: Vec::new(),
    });
    f.live(chat.id, true).await;
}

#[tokio::test(start_paused = true)]
async fn a_chat_is_no_feature_to_the_agents_of_one() {
    let mut f = fixture();
    f.chat("Just thinking aloud").await;
    f.finished("Build the page").await;
    let tools = f.tools_of(1);
    let features = call_tool(&tools, "list_features", json!({})).await.unwrap();
    assert!(features.contains("Build the page"), "{features}");
    assert!(!features.contains("Just thinking aloud"), "{features}");
    let sessions = call_tool(&tools, "list_sessions", json!({})).await.unwrap();
    assert!(!sessions.contains("Just thinking aloud"), "{sessions}");
}

#[tokio::test(start_paused = true)]
async fn a_chat_with_nothing_said_is_not_started() {
    let mut f = fixture();
    f.hub.command(Command::CreateChat {
        text: "  ".into(),
        images: Vec::new(),
        cwd: String::new(),
        provider: "claude".into(),
        model: None,
        effort: None,
    });
    assert!(f.notice().await.contains("starts with something to say"));
    assert!(f.spawned.lock().unwrap().is_empty());
}

#[test]
fn a_chat_is_called_by_the_start_of_what_was_said_first() {
    let board = &mut Board::default();
    let id = board.add_chat(CardDraft {
        description: "Hello".into(),
        ..draft("Hello")
    });
    let card = board.card(id).unwrap();
    assert!(card.chat && !card.own_copy);
    assert_eq!(card.brief(), "Hello");
    // And a board saved before there were chats has none.
    let mut saved = serde_json::to_value(card).unwrap();
    saved.as_object_mut().unwrap().remove("chat");
    assert!(!serde_json::from_value::<Card>(saved).unwrap().chat);
}
