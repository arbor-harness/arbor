//! Putting features away once they are done, and looking them up again.

use super::*;

impl Fixture {
    /// Wait until the feature `id` is, or is no longer, put away.
    async fn archived(&mut self, id: u64, wanted: bool) -> Card {
        self.next(|change| match change {
            Change::Board { cards } => cards
                .iter()
                .find(|card| card.id == id && card.archived.is_some() == wanted)
                .cloned(),
            _ => None,
        })
        .await
    }
}

#[tokio::test]
async fn a_done_feature_is_put_away_with_what_it_came_to_and_can_be_brought_back() {
    let mut f = fixture();
    let card = f.finished("Build the page").await;
    let other = f.finished("Another thing").await;
    f.hub.command(Command::MoveCard {
        id: card.id,
        column: Column::Done,
        position: None,
    });
    // While its agents are still on their way out it is not put away.
    f.hub.command(Command::ArchiveCard { id: card.id });
    assert!(f.notice().await.contains("still has agents at work"));
    loop {
        let snapshot = f.hub.snapshot().await.unwrap();
        if snapshot
            .runs
            .iter()
            .all(|run| run.card != card.id || !run.run.live)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    f.hub.command(Command::ArchiveCard { id: card.id });
    let put_away = f.archived(card.id, true).await;

    // The card says what it came to, and is still everything it was.
    let noted = put_away.archived.unwrap();
    assert_eq!(noted.report.as_deref(), Some("Done: Build the page"));
    assert_eq!(put_away.column, Column::Done);
    assert_eq!(put_away.description, card.description);

    // Its session is no longer one of those kept at hand, and its story can still be read.
    let snapshot = f.hub.snapshot().await.unwrap();
    assert!(snapshot.runs.iter().all(|run| run.card != card.id));
    let story = f.hub.read_story(card.id).await;
    assert!(
        story
            .iter()
            .any(|line| line.teller == history::Teller::Architect
                && line.text == "Done: Build the page"),
        "{story:#?}"
    );
    assert!(
        story
            .iter()
            .any(|line| line.teller == history::Teller::Person)
    );

    // Agents no longer see it on the board, and find it in the archive instead.
    let tools = f.tools_of(1);
    let listed = call_tool(&tools, "list_features", json!({})).await.unwrap();
    assert!(!listed.contains("Build the page"), "{listed}");
    assert!(listed.contains("Another thing"));
    let found = call_tool(&tools, "search_archive", json!({ "query": "build PAGE" }))
        .await
        .unwrap();
    assert!(found.contains("Build the page"), "{found}");
    let none = call_tool(&tools, "search_archive", json!({ "query": "payments" }))
        .await
        .unwrap();
    assert_eq!(none, "Nothing in the archive matches.");
    let read = call_tool(
        &tools,
        "read_archived",
        json!({ "feature": card.id.to_string() }),
    )
    .await
    .unwrap();
    assert!(read.contains("[architect] Done: Build the page"), "{read}");
    assert!(
        call_tool(
            &tools,
            "read_archived",
            json!({ "feature": other.id.to_string() })
        )
        .await
        .is_err(),
        "one still on the board is not in the archive"
    );
    // Nor can an agent move it about: it is not on the board.
    assert!(
        call_tool(
            &tools,
            "move_feature",
            json!({ "feature": card.id.to_string(), "column": "backlog" })
        )
        .await
        .unwrap_err()
        .contains("archived")
    );

    // Brought back, it is on the board with its conversation on screen again.
    f.hub.command(Command::RestoreCard { id: card.id });
    let back = f.archived(card.id, false).await;
    assert_eq!(back.column, Column::Done);
    let said = f.root_entries(card.id).await;
    assert!(
        said.iter().any(
            |entry| matches!(entry, Entry::Text { text, .. } if text == "Done: Build the page")
        ),
        "{said:#?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_feature_that_is_not_done_stays_on_the_board() {
    let mut f = fixture();
    let card = f.finished("Still being looked at").await;
    f.hub.command(Command::ArchiveCard { id: card.id });
    assert!(f.notice().await.contains("is not done yet"));
    let snapshot = f.hub.snapshot().await.unwrap();
    assert!(snapshot.cards[0].archived.is_none());
    assert!(snapshot.runs.iter().any(|run| run.card == card.id));
}

#[tokio::test(start_paused = true)]
async fn what_has_been_done_long_enough_is_put_away_by_itself() {
    let mut f = fixture();
    let old = f.finished("Done a fortnight ago").await;
    let new = f.finished("Done just now").await;
    for id in [old.id, new.id] {
        f.hub.command(Command::MoveCard {
            id,
            column: Column::Done,
            position: None,
        });
    }
    f.hub.snapshot().await.unwrap();
    f.hub.shutdown().await;

    // As if the first had been done two weeks ago.
    let file = f.dir.path().join("board.json");
    let mut board: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let fortnight = 14 * 24 * 60 * 60 * 1000;
    for card in board["cards"].as_array_mut().unwrap() {
        if card["id"] == json!(old.id) {
            for moved in card["moves"].as_array_mut().unwrap() {
                moved["at_ms"] = json!(moved["at_ms"].as_u64().unwrap() - fortnight);
            }
        }
    }
    std::fs::write(&file, board.to_string()).unwrap();

    let hub = start(&f.dir);
    let mut updates = hub.subscribe();
    let cards = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            if let Change::Board { cards } = updates.recv().await.unwrap().change
                && cards.iter().any(|card| card.archived.is_some())
            {
                return cards;
            }
        }
    })
    .await
    .expect("nothing was put away");
    let archived = |id| {
        cards
            .iter()
            .find(|c: &&Card| c.id == id)
            .unwrap()
            .archived
            .is_some()
    };
    assert!(archived(old.id));
    assert!(!archived(new.id), "a week has not gone by for this one");

    // Told to keep them for good, Arbor puts nothing more away; told a day, it still waits.
    hub.command(Command::SetArchiveAfter { days: None });
    assert_eq!(hub.snapshot().await.unwrap().archive_after_days, None);
    hub.command(Command::SetArchiveAfter { days: Some(1) });
    let snapshot = hub.snapshot().await.unwrap();
    assert_eq!(snapshot.archive_after_days, Some(1));
    assert!(
        snapshot
            .cards
            .iter()
            .any(|c| c.id == new.id && c.archived.is_none())
    );

    // Until the person puts everything that is done away themselves.
    hub.command(Command::ArchiveDone);
    let snapshot = hub.snapshot().await.unwrap();
    assert!(snapshot.cards.iter().all(|card| card.archived.is_some()));
    assert!(snapshot.runs.is_empty());
}
