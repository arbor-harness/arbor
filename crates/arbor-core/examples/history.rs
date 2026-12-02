//! Looks at a history file: how much is kept for each feature, and what folding its older
//! records would save. With `--compact` it folds them, as the application does by itself.
//!
//! ```sh
//! cargo run -p arbor-core --example history -- path/to/arbor.db [--compact]
//! ```
//!
//! Try `--compact` on a copy first if the file is one you care about.

use std::path::PathBuf;

use arbor_core::history::{History, Record, folded};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next().map(PathBuf::from) else {
        eprintln!("usage: history <arbor.db> [--compact]");
        std::process::exit(2);
    };
    let compact = args.next().as_deref() == Some("--compact");
    let mut history = History::open(&path).unwrap_or_else(|why| {
        eprintln!("{} could not be opened: {why}", path.display());
        std::process::exit(1);
    });
    let bytes = |records: &[Record]| -> usize {
        records
            .iter()
            .map(|record| serde_json::to_string(record).map_or(0, |text| text.len()))
            .sum()
    };
    for card in history.cards() {
        let records = history.of(card);
        let (count, size) = (records.len(), bytes(&records));
        let notes = records
            .iter()
            .filter(|record| matches!(record, Record::Note { .. }))
            .count();
        let all_folded = folded(records);
        println!(
            "feature {card}: {count} records, {size} bytes, {notes} notes; folded whole it would be {} records, {} bytes",
            all_folded.len(),
            bytes(&all_folded)
        );
        if compact {
            let saved = history.compact(card);
            println!(
                "  compacted as the application would: {saved} bytes saved, {} left",
                history.size(card)
            );
        }
    }
}
