//! Images and other files put in with a brief or a message: kept, shown or handed to the
//! architect, and still in its terminal after the application has been closed.

use super::*;
use crate::images::tests::PIXEL;

fn images_of(entries: &[Entry], said: &str) -> Vec<Image> {
    entries
        .iter()
        .find_map(|entry| match entry {
            Entry::User { text, images, .. } if text.starts_with(said) => Some(images.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{said:?} was never said: {entries:#?}"))
}

#[tokio::test(start_paused = true)]
async fn images_go_to_the_architect_with_the_brief_and_with_a_message() {
    let mut f = fixture();
    let sketch = f.hub.keep_image("sketch.png", PIXEL).await.unwrap();
    assert!(f.dir.path().join("images").join(&sketch.id).is_file());
    assert!(
        f.hub
            .read_image(&sketch.id)
            .await
            .unwrap()
            .starts_with("data:image/png;base64,")
    );

    f.hub.command(Command::CreateCard {
        draft: CardDraft {
            images: vec![
                sketch.clone(),
                // Not something that was ever kept: an interface is not taken at its word.
                Image {
                    id: "../board.json".into(),
                    name: "board".into(),
                },
            ],
            ..draft("Build the page")
        },
        start: true,
    });
    let card = f.card_in(Column::Review).await;
    assert_eq!(card.images, vec![sketch.clone()]);
    // The architect knows where the files the person attaches are, to read them unasked.
    assert_eq!(
        f.spawned.lock().unwrap()[0].attachments.as_deref(),
        Some(f.dir.path().join("images").as_path())
    );

    // The brief is in the terminal with its image, and the architect was shown it: the
    // pretend one says what it was shown, and repeats the first line of what it was told.
    let said = f.root_entries(card.id).await;
    assert_eq!(images_of(&said, "Build the page"), vec![sketch.clone()]);
    assert!(
        said.iter().any(|entry| matches!(
            entry,
            Entry::Text { text, .. } if text == "Done: Build the page Shown: image/png."
        )),
        "{said:#?}"
    );

    // A message of nothing but an image is still a message.
    f.hub.command(Command::SendMessage {
        id: card.id,
        text: "  ".into(),
        images: vec![sketch.clone()],
    });
    f.run_where(|run| run.status == RunStatus::Working).await;
    f.run_where(|run| run.status == RunStatus::Idle).await;
    let said = f.root_entries(card.id).await;
    assert_eq!(images_of(&said[2..], ""), vec![sketch.clone()]);
    // It was told where the file is, for a sub-agent to look at.
    assert!(
        said.iter().any(|entry| matches!(
            entry,
            Entry::Text { text, .. } if text == "Done: [An image is attached to this message. It is also kept as a file, for when a sub-agent needs to look, since a sub-agent sees only what you hand it, and in case you were not shown one yourself: Shown: image/png."
        )),
        "{said:#?}"
    );

    // Closed and opened again: the terminal still has them, and the file is still kept.
    f.hub.shutdown().await;
    let f = reopened(f);
    let said = f.root_entries(card.id).await;
    assert_eq!(images_of(&said, "Build the page"), vec![sketch.clone()]);
    assert!(f.dir.path().join("images").join(&sketch.id).is_file());
}

#[tokio::test(start_paused = true)]
async fn a_file_goes_to_the_architect_as_where_it_is_kept_and_what_it_was_called() {
    let mut f = fixture();
    let data = crate::oauth::base64(b"when,what\nmonday,it broke\n", crate::oauth::STANDARD);
    let log = f.hub.keep_image("what broke.csv", &data).await.unwrap();
    let kept = f.dir.path().join("images").join(&log.id);
    assert!(kept.is_file() && log.id.ends_with(".csv"), "{}", log.id);
    // It is no image, so there is nothing to show of it.
    assert!(f.hub.read_image(&log.id).await.is_err());

    f.hub.command(Command::CreateCard {
        draft: draft("Build the page"),
        start: true,
    });
    let card = f.card_in(Column::Review).await;
    f.hub.command(Command::SendMessage {
        id: card.id,
        text: "Look at this, and say it all back.".into(),
        images: vec![log.clone()],
    });
    f.run_where(|run| run.status == RunStatus::Working).await;
    f.run_where(|run| run.status == RunStatus::Idle).await;
    let said = f.root_entries(card.id).await;
    assert_eq!(images_of(&said, "Look at this"), vec![log.clone()]);
    // Told what it was called and where it is, and not shown it as an image: the pretend
    // architect would have said what it was shown.
    let told = format!(
        "Done: Look at this, and say it all back.\n\n[A file is attached to this message. It is \
         not shown to you: read it where it is kept, given after the name it was sent with:\n\
         what broke.csv: {}]",
        kept.display()
    );
    assert!(
        said.iter().any(|entry| matches!(
            entry,
            Entry::Text { text, .. } if *text == told
        )),
        "{said:#?}"
    );
}

#[tokio::test(start_paused = true)]
async fn the_pages_of_a_pdf_are_shown_to_the_architect_as_images() {
    let mut f = fixture();
    let data = crate::oauth::base64(&crate::pictures::tests::pdf(2), crate::oauth::STANDARD);
    let design = f.hub.keep_image("design.pdf", &data).await.unwrap();
    assert!(design.id.ends_with(".pdf"), "{}", design.id);

    f.hub.command(Command::CreateCard {
        draft: draft("Build the page"),
        start: true,
    });
    let card = f.card_in(Column::Review).await;
    f.hub.command(Command::SendMessage {
        id: card.id,
        text: "Build what is drawn here.".into(),
        images: vec![design.clone()],
    });
    f.run_where(|run| run.status == RunStatus::Working).await;
    f.run_where(|run| run.status == RunStatus::Idle).await;
    let said = f.root_entries(card.id).await;
    // What the person sent is the one file, and the architect was shown both its pages.
    assert_eq!(images_of(&said, "Build what is drawn"), vec![design]);
    assert!(
        said.iter().any(|entry| matches!(
            entry,
            Entry::Text { text, .. }
                if text == "Done: Build what is drawn here. Shown: image/png, image/png."
        )),
        "{said:#?}"
    );
}
