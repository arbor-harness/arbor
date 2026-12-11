//! The archive as agents reach it: finding features that were put away, and reading what one
//! came to. This is how a session answers "what did we do about that last month?" without the
//! board having to go on carrying everything that was ever done.

use serde_json::{Value, json};

use super::{Card, State, ToolReply, id_in};
use crate::history;
use crate::shipped;

/// How much of a feature's story an agent is handed at once, in characters: the newest of it.
const STORY_KEPT: usize = 24_000;

/// A moment as a date and time a model reads without working anything out.
fn when(at_ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms as i64)
        .map(|at| at.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_default()
}

/// Whether everything in `words` is somewhere in what the card is remembered by.
fn mentions(card: &Card, words: &[String]) -> bool {
    let mut text = format!("{}\n{}", card.title, card.description);
    for note in card.notes() {
        text.push_str(&format!("\n{}\n{}", note.done, note.left));
    }
    if let Some(archived) = &card.archived {
        text.push_str(&format!(
            "\n{}\n{}",
            archived.report.as_deref().unwrap_or_default(),
            archived.changed.join("\n")
        ));
    }
    for shipped in &card.shipped {
        text.push_str(&format!("\n{}\n{}", shipped.label, shipped.url));
    }
    let text = text.to_lowercase();
    words.iter().all(|word| text.contains(word))
}

impl State {
    /// The features that were put away, newest first: all of them, or those that mention every
    /// word of `query`, or those done within the last `days`.
    pub(super) fn search_archive(&self, arguments: &Value) -> ToolReply {
        let words: Vec<String> = arguments["query"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let since = arguments["days"]
            .as_u64()
            .map(|days| super::now_ms().saturating_sub(days * 24 * 60 * 60 * 1000));
        let mut found: Vec<&Card> = self
            .board
            .cards
            .iter()
            .filter(|card| {
                card.archived.is_some() && card.schedule.is_none() && card.watch.is_none()
            })
            .filter(|card| since.is_none_or(|since| card.done_at().unwrap_or(0) >= since))
            .filter(|card| mentions(card, &words))
            .collect();
        found.sort_by_key(|card| std::cmp::Reverse(card.done_at().unwrap_or(0)));
        if found.is_empty() {
            return ToolReply::ok("Nothing in the archive matches.");
        }
        let total = found.len();
        let listed: Vec<Value> = found
            .into_iter()
            .take(50)
            .map(|card| {
                let links: Vec<&str> = shipped::latest_first(&card.shipped)
                    .into_iter()
                    .map(|s| s.url.as_str())
                    .collect();
                json!({
                    "feature": card.id.to_string(),
                    "title": card.title,
                    "done": card.done_at().map(when),
                    "folder": card.cwd,
                    "ticket": card.ticket,
                    "came_to": card.progress.as_ref().map(|note| note.done.as_str()),
                    "shipped": links,
                })
            })
            .collect();
        let mut reply = serde_json::to_string_pretty(&listed).unwrap_or_default();
        if total > listed.len() {
            reply.push_str(&format!(
                "\n\n{} more match. Narrow it with a query or fewer days.",
                total - listed.len()
            ));
        }
        ToolReply::ok(reply)
    }

    /// Everything kept of one feature that was put away: what was asked for, every note of
    /// where the work stood, what its architect said at the end, the files changed, what it
    /// shipped, and its conversation as a story.
    pub(super) fn read_archived(&self, arguments: &Value) -> ToolReply {
        let card = id_in(&arguments["feature"])
            .and_then(|id| self.board.card(id))
            .filter(|card| card.archived.is_some());
        let Some(card) = card else {
            return ToolReply::error(
                "No archived feature has that id. Call search_archive for the ones there are.",
            );
        };
        let archived = card.archived.clone().unwrap_or_default();
        let notes: Vec<Value> = card
            .notes()
            .map(|note| json!({ "when": when(note.at_ms), "done": note.done, "left": note.left }))
            .collect();
        let shipped: Vec<Value> = shipped::latest_first(&card.shipped)
            .into_iter()
            .map(|shipped| json!({ "url": shipped.url, "what": shipped.label }))
            .collect();
        let records = self.history.as_ref().map(|kept| kept.of(card.id));
        let mut story = String::new();
        for line in history::story(&records.unwrap_or_default()) {
            let teller = match (line.teller, &line.name) {
                (history::Teller::Person, Some(by)) => format!("another session ({by})"),
                (history::Teller::Person, None) => "person".to_owned(),
                (history::Teller::Architect, _) => "architect".to_owned(),
                (history::Teller::Worker, name) => name.clone().unwrap_or("worker".to_owned()),
                (history::Teller::Note, _) => "note".to_owned(),
                (history::Teller::Changed, _) => "changed".to_owned(),
                (history::Teller::Arbor, _) => "arbor".to_owned(),
            };
            story.push_str(&format!("[{teller}] {}\n\n", line.text));
        }
        // The end of a story says more of what it came to than its beginning.
        if story.len() > STORY_KEPT {
            let mut from = story.len() - STORY_KEPT;
            while !story.is_char_boundary(from) {
                from += 1;
            }
            story = format!("… the earlier part is left out …\n\n{}", &story[from..]);
        }
        let feature = json!({
            "feature": card.id.to_string(),
            "title": card.title,
            "description": card.description,
            "folder": card.cwd,
            "ticket": card.ticket,
            "done": card.done_at().map(when),
            "archived": when(archived.at_ms),
            "notes": notes,
            "final_report": archived.report,
            "files_changed": archived.changed,
            "shipped": shipped,
            "conversation": story,
        });
        ToolReply::ok(serde_json::to_string_pretty(&feature).unwrap_or_default())
    }
}
