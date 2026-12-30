//! A feature moved from one provider to another in the middle of its work.

use super::*;

/// What the architect said, as its terminal shows it.
fn answered(said: &[Entry], part: &str) -> bool {
    said.iter().any(|entry| {
        matches!(entry, Entry::Text { kind: TextKind::Assistant, text, .. } if text.contains(part))
    })
}

fn to_codex(id: u64) -> Command {
    Command::SetProvider {
        id,
        provider: "codex".into(),
        model: Some(" gpt-big ".into()),
        effort: Some("high".into()),
        fast: false,
    }
}

#[tokio::test(start_paused = true)]
async fn agents_at_work_are_moved_to_another_provider_and_told_what_was_said() {
    let mut f = fixture();
    f.hub.command(Command::CreateCard {
        draft: with_builder("claude", "Add search"),
        start: true,
    });
    let card = f.card_in(Column::Review).await;
    assert_eq!(card.session.as_deref(), Some("conversation-1"));

    // Asked for in the middle of a turn, it waits for the turn to end.
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id: card.id,
        text: "Also add filters".into(),
    });
    f.run_where(|run| run.status == RunStatus::Working).await;
    f.hub.command(to_codex(card.id));
    let run = f.run_where(|run| run.switching).await;
    assert_eq!(run.status, RunStatus::Working);
    assert!(f.on_codex.lock().unwrap().is_empty());
    // The feature says where it runs from here on, and where its conversation was had. Its
    // workers ran on models the new provider does not know.
    let saved = f.hub.snapshot().await.unwrap().cards[0].clone();
    assert_eq!(saved.team.provider, "codex");
    assert_eq!(saved.team.architect_model.as_deref(), Some("gpt-big"));
    assert_eq!(saved.team.architect_effort.as_deref(), Some("high"));
    assert_eq!(saved.team.workers[0].model, None);
    assert_eq!(saved.session, None);
    let moved = saved.moved_from.unwrap();
    assert_eq!(
        (moved.provider.as_str(), moved.session.as_deref()),
        ("claude", Some("conversation-1"))
    );

    // Then they are started on the new provider, in a conversation of its own, and its
    // architect is told what was said in the old one without being asked.
    f.run_where(|run| !run.switching && run.status == RunStatus::Working)
        .await;
    f.run_where(|run| run.status == RunStatus::Idle).await;
    assert_eq!(f.spawned.lock().unwrap().len(), 1);
    {
        let on_codex = f.on_codex.lock().unwrap();
        assert_eq!(on_codex.len(), 1);
        assert_eq!(
            on_codex[0].resume, None,
            "not a conversation codex ever had"
        );
        assert_eq!(on_codex[0].model.as_deref(), Some("gpt-big"));
        assert_eq!(on_codex[0].effort.as_deref(), Some("high"));
    }
    // One terminal throughout: what was said before is still there.
    let said = f.root_entries(card.id).await;
    assert!(matches!(&said[0], Entry::User { text, .. } if text.starts_with("Add search")));
    assert!(noticed(
        &said,
        "This feature moves to Fake, on gpt-big at high effort."
    ));
    assert!(noticed(
        &said,
        "Arbor told the architect here what was said"
    ));
    assert!(
        answered(
            &said,
            "Done: [Sent automatically by Arbor, not typed by the person.] You are taking over"
        ),
        "{said:#?}"
    );

    // The conversation is the new provider's from here on, and is picked up as any other.
    let saved = f.hub.snapshot().await.unwrap().cards[0].clone();
    assert_eq!(saved.session.as_deref(), Some("conversation-1"));
    assert_eq!(saved.moved_from, None);
    f.hub.command(Command::StopCard { id: card.id });
    f.run_where(|run| !run.live).await;
    f.hub.command(Command::ContinueCard { id: card.id });
    f.run_where(|run| run.live).await;
    let on_codex = f.on_codex.lock().unwrap();
    assert_eq!(on_codex.len(), 2);
    assert_eq!(on_codex[1].resume.as_deref(), Some("conversation-1"));
}

#[tokio::test(start_paused = true)]
async fn a_stopped_feature_moved_to_another_provider_is_told_when_it_is_continued() {
    let mut f = fixture();
    let card = f.finished("Add search").await;
    f.hub.command(Command::StopCard { id: card.id });
    f.run_where(|run| !run.live).await;

    f.hub.command(to_codex(card.id));
    let said = loop {
        let said = f.root_entries(card.id).await;
        if noticed(&said, "This feature now runs on Fake") {
            break said;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert!(noticed(&said, "Continue it to carry on there"));
    // Nothing is started until it is asked for.
    assert!(f.on_codex.lock().unwrap().is_empty());

    f.hub.command(Command::ContinueCard { id: card.id });
    f.run_where(|run| run.live && run.status == RunStatus::Working)
        .await;
    f.run_where(|run| run.status == RunStatus::Idle).await;
    assert_eq!(f.on_codex.lock().unwrap()[0].resume, None);
    let said = f.root_entries(card.id).await;
    assert!(matches!(&said[0], Entry::User { text, .. } if text.starts_with("Add search")));
    assert!(answered(&said, "You are taking over"), "{said:#?}");
}

#[tokio::test(start_paused = true)]
async fn a_feature_moved_back_before_anything_was_said_elsewhere_keeps_its_conversation() {
    let mut f = fixture();
    let card = f.finished("Add search").await;
    f.hub.command(Command::StopCard { id: card.id });
    f.run_where(|run| !run.live).await;

    f.hub.command(to_codex(card.id));
    f.hub.command(Command::SetProvider {
        id: card.id,
        provider: "claude".into(),
        model: None,
        effort: None,
        fast: false,
    });
    f.hub.command(Command::ContinueCard { id: card.id });
    f.run_where(|run| run.live).await;
    assert!(f.on_codex.lock().unwrap().is_empty());
    let spawned = f.spawned.lock().unwrap();
    assert_eq!(spawned[1].resume.as_deref(), Some("conversation-1"));
}

#[tokio::test(start_paused = true)]
async fn a_feature_never_started_is_moved_with_nothing_to_hand_over() {
    let mut f = fixture();
    let id = f.create("Add search", false).await;
    f.hub.command(to_codex(id));
    let card = f
        .next(|change| match change {
            Change::Board { cards } => cards
                .first()
                .filter(|c| c.team.provider == "codex")
                .cloned(),
            _ => None,
        })
        .await;
    assert_eq!(card.moved_from, None);
    assert_eq!(card.team.architect_model.as_deref(), Some("gpt-big"));

    // And to somewhere this copy of Arbor has not got, not at all.
    f.hub.command(Command::SetProvider {
        id,
        provider: "nowhere".into(),
        model: None,
        effort: None,
        fast: false,
    });
    assert!(f.notice().await.contains("does not have \"nowhere\""));
}

#[tokio::test(start_paused = true)]
async fn agents_that_never_pause_are_moved_at_once_when_asked() {
    let mut f = fixture();
    f.hub.command(Command::CreateCard {
        draft: with_builder("claude", "Add search"),
        start: true,
    });
    let card = f.card_in(Column::Review).await;

    // A turn that waits on an approval has something under way for as long as it is left.
    f.hub.command(Command::SendMessage {
        images: Vec::new(),
        id: card.id,
        text: "Deploy, with approval".into(),
    });
    f.run_where(|run| !run.approvals.is_empty()).await;
    f.hub.command(to_codex(card.id));
    f.run_where(|run| run.switching).await;
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert!(f.on_codex.lock().unwrap().is_empty());
    assert!(f.hub.snapshot().await.unwrap().runs[0].run.switching);

    f.hub.command(Command::SwitchNow { id: card.id });
    // The architect there is told what was said, and takes the work up without being asked.
    f.run_where(|run| !run.switching && run.status == RunStatus::Working)
        .await;
    assert_eq!(f.on_codex.lock().unwrap().len(), 1);
    let said = f.root_entries(card.id).await;
    assert!(noticed(&said, "The agents are being started again now."));
    assert!(noticed(
        &said,
        "Arbor told the architect here what was said"
    ));
}
