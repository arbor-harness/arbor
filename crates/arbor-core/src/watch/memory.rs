//! What a watch remembers between checks, and what a check makes of it: which items appeared,
//! which changed, and which went away.
//!
//! The first check of a watch only remembers: everything present then counts as seen. After
//! that an item not seen before has appeared, one whose parts that matter differ has changed,
//! and one that is no longer there has gone, unless the read cannot say so: a read cut short
//! at its limit, or a list that shows only its newest entries and has pushed its oldest out
//! to make room for new ones. Such an item is out of sight, not gone, and coming back into
//! sight unchanged is nothing either. An entry of a list that did go and is back just as it
//! was is marked as returned, for a watch that does not count going to make nothing of.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::reading::{Item, Picked};

/// How many items that are no longer there a watch goes on remembering, so that one coming
/// back is known for what it is.
const MOST_OUT_OF_SIGHT: usize = 1_000;
/// How many items a watch remembers in all.
const MOST_REMEMBERED: usize = 5_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    /// The first check has been made: from here on, what is new is news.
    #[serde(default)]
    pub settled: bool,
    /// How many entries the source returned at the last check.
    #[serde(default)]
    pub entries: usize,
    /// Whether what the source returned at the last check was a list, once that is known.
    #[serde(default)]
    pub list: Option<bool>,
    #[serde(default)]
    pub seen: Vec<Seen>,
}

/// One item a watch has seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub id: String,
    pub hash: String,
    pub title: String,
    /// The item as it last was.
    pub text: String,
    pub first_ms: u64,
    /// When it was last found there.
    pub last_ms: u64,
    /// It was there at the last check that could say.
    pub here: bool,
    /// It went away, rather than out of sight.
    #[serde(default)]
    pub gone: bool,
    /// Where in the list it was when last found.
    #[serde(default)]
    pub place: usize,
    /// The run of its watch that it belongs to, by that run's number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Happened {
    Appeared,
    Changed,
    Went,
}

impl Happened {
    /// As a sentence says it of an item.
    pub fn in_words(self) -> &'static str {
        match self {
            Self::Appeared => "appeared",
            Self::Changed => "changed",
            Self::Went => "went away",
        }
    }
}

/// Something that happened to an item between two checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub what: Happened,
    /// The item as it is now, or as it last was for one that went.
    pub text: String,
    /// What it was before, for one that changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// When the item is from, where its source says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    /// When the check found it.
    pub found_ms: u64,
    /// An entry of a list that went away and is back just as it was: the same one, not a
    /// new one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub returned: bool,
}

impl Memory {
    /// Take in what a check found at `now`, and return what happened since the last one, in
    /// the order the source has the items, with those that went last.
    pub fn take(&mut self, picked: &Picked, now: u64) -> Vec<Event> {
        let remember = |item: &Item, place: usize| Seen {
            id: item.id.clone(),
            hash: item.hash.clone(),
            title: item.title.clone(),
            text: item.text.clone(),
            first_ms: now,
            last_ms: now,
            here: true,
            gone: false,
            place,
            run: None,
        };
        self.list = Some(picked.list);
        if !self.settled {
            self.settled = true;
            self.entries = picked.entries;
            self.seen = picked
                .items
                .iter()
                .enumerate()
                .map(|(place, item)| remember(item, place))
                .collect();
            return Vec::new();
        }
        // Who was there, in the order the source had them, before this check moves anyone.
        let mut before: Vec<(usize, &str)> = self
            .seen
            .iter()
            .filter(|seen| seen.here)
            .map(|seen| (seen.place, seen.id.as_str()))
            .collect();
        before.sort_unstable();
        let before: Vec<String> = before.into_iter().map(|(_, id)| id.to_owned()).collect();

        let mut events = Vec::new();
        let event = |item: &Item, what: Happened, before: Option<String>| Event {
            id: item.id.clone(),
            title: item.title.clone(),
            what,
            text: item.text.clone(),
            before,
            at_ms: item.at_ms,
            found_ms: now,
            returned: false,
        };
        let present: HashSet<&str> = picked.items.iter().map(|item| item.id.as_str()).collect();
        for (place, item) in picked.items.iter().enumerate() {
            match self.seen.iter_mut().find(|seen| seen.id == item.id) {
                Some(seen) => {
                    if seen.gone {
                        let mut back = event(item, Happened::Appeared, None);
                        back.returned = picked.list && seen.hash == item.hash;
                        events.push(back);
                    } else if seen.hash != item.hash {
                        events.push(event(item, Happened::Changed, Some(seen.text.clone())));
                    }
                    seen.hash.clone_from(&item.hash);
                    seen.title.clone_from(&item.title);
                    seen.text.clone_from(&item.text);
                    seen.last_ms = now;
                    seen.here = true;
                    seen.gone = false;
                    seen.place = place;
                }
                None => {
                    events.push(event(item, Happened::Appeared, None));
                    self.seen.push(remember(item, place));
                }
            }
        }
        let appeared = events
            .iter()
            .filter(|event| event.what == Happened::Appeared)
            .count();
        let missing: Vec<usize> = (0..before.len())
            .filter(|at| !present.contains(before[*at].as_str()))
            .collect();
        // A read that cannot say what is missing, cut short at its limit or with nothing
        // where the items are, leaves what it did not see as it was: still there for all it
        // knows, and gone only when a read that can say finds it so.
        if !missing.is_empty() && !picked.cut && !picked.vague {
            let out_of_sight = picked.list
                && !picked.whole
                && pushed_out(
                    &missing,
                    before.len(),
                    appeared,
                    picked.entries,
                    self.entries,
                );
            for at in &missing {
                let Some(seen) = self.seen.iter_mut().find(|seen| seen.id == before[*at]) else {
                    continue;
                };
                seen.here = false;
                if !out_of_sight {
                    seen.gone = true;
                    events.push(Event {
                        id: seen.id.clone(),
                        title: seen.title.clone(),
                        what: Happened::Went,
                        text: seen.text.clone(),
                        before: None,
                        at_ms: None,
                        found_ms: now,
                        returned: false,
                    });
                }
            }
        }
        self.entries = picked.entries;
        self.forget_the_oldest();
        events
    }

    /// Let go of the items longest out of sight, beyond those there is room to remember.
    fn forget_the_oldest(&mut self) {
        let away = self.seen.iter().filter(|seen| !seen.here).count();
        if away > MOST_OUT_OF_SIGHT {
            let mut last: Vec<u64> = self
                .seen
                .iter()
                .filter(|seen| !seen.here)
                .map(|seen| seen.last_ms)
                .collect();
            last.sort_unstable();
            let oldest_kept = last[away - MOST_OUT_OF_SIGHT];
            self.seen
                .retain(|seen| seen.here || seen.last_ms >= oldest_kept);
        }
        // And of the items longest unseen whatever they are taken to be: a source that is
        // always cut short at its limit never says that one has gone.
        if self.seen.len() > MOST_REMEMBERED {
            let mut last: Vec<u64> = self.seen.iter().map(|seen| seen.last_ms).collect();
            last.sort_unstable();
            let oldest_kept = last[self.seen.len() - MOST_REMEMBERED];
            self.seen.retain(|seen| seen.last_ms >= oldest_kept);
        }
    }

    /// Whether a check found one thing where there was a list before, or a list where there
    /// was one thing: what the source returned is not what the reading was made for, and
    /// nothing is to be made of it.
    pub fn shape_changed(&self, picked: &Picked) -> bool {
        self.settled && self.list.is_some_and(|was| was != picked.list)
    }

    /// How many items are there now.
    pub fn here(&self) -> usize {
        self.seen.iter().filter(|seen| seen.here).count()
    }

    pub fn seen_mut(&mut self, id: &str) -> Option<&mut Seen> {
        self.seen.iter_mut().find(|seen| seen.id == id)
    }
}

/// Whether the items missing from a list were pushed out of it by new ones rather than taken
/// away: the list is as long as it was, at least as many came as are missing, and the missing
/// ones were all at one end of it. A list that shows only its newest entries loses its oldest
/// that way, at whichever end it keeps them. `missing` are places among the `were` items that
/// were there, in the list's own order.
fn pushed_out(
    missing: &[usize],
    were: usize,
    appeared: usize,
    entries: usize,
    entries_before: usize,
) -> bool {
    if entries < entries_before || appeared < missing.len() {
        return false;
    }
    let at_the_start = missing.iter().enumerate().all(|(n, at)| *at == n);
    let at_the_end = missing
        .iter()
        .rev()
        .enumerate()
        .all(|(n, at)| *at + 1 + n == were);
    at_the_start || at_the_end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, hash: &str) -> Item {
        Item {
            id: id.into(),
            title: format!("item {id}"),
            text: format!("{id} is {hash}"),
            hash: hash.into(),
            at_ms: None,
            by_text: false,
        }
    }

    fn list(items: &[(&str, &str)]) -> Picked {
        Picked {
            items: items.iter().map(|(id, hash)| item(id, hash)).collect(),
            list: true,
            entries: items.len(),
            cut: false,
            whole: false,
            vague: false,
        }
    }

    fn told(events: &[Event]) -> Vec<(String, Happened)> {
        events.iter().map(|e| (e.id.clone(), e.what)).collect()
    }

    #[test]
    fn the_first_check_only_remembers_and_later_ones_say_what_happened() {
        let mut memory = Memory::default();
        assert!(memory.take(&list(&[("1", "a"), ("2", "a")]), 10).is_empty());
        assert_eq!(memory.here(), 2);
        // Nothing new is nothing.
        assert!(memory.take(&list(&[("1", "a"), ("2", "a")]), 20).is_empty());

        let events = memory.take(&list(&[("3", "a"), ("1", "b"), ("2", "a")]), 30);
        assert_eq!(
            told(&events),
            [
                ("3".to_owned(), Happened::Appeared),
                ("1".to_owned(), Happened::Changed)
            ]
        );
        assert_eq!(events[1].before.as_deref(), Some("1 is a"));
        assert_eq!(events[1].text, "1 is b");

        // One taken from the middle of a list has gone, and is news again if it comes back.
        let events = memory.take(&list(&[("3", "a"), ("2", "a")]), 40);
        assert_eq!(told(&events), [("1".to_owned(), Happened::Went)]);
        assert_eq!(events[0].text, "1 is b");
        assert!(memory.take(&list(&[("3", "a"), ("2", "a")]), 50).is_empty());
        let events = memory.take(&list(&[("3", "a"), ("1", "b"), ("2", "a")]), 60);
        assert_eq!(told(&events), [("1".to_owned(), Happened::Appeared)]);
        // It is back just as it was, and is marked so; one back otherwise is not.
        assert!(events[0].returned);
        memory.take(&list(&[("3", "a"), ("2", "a")]), 70);
        let events = memory.take(&list(&[("3", "a"), ("1", "c"), ("2", "a")]), 80);
        assert_eq!(told(&events), [("1".to_owned(), Happened::Appeared)]);
        assert!(!events[0].returned);
    }

    #[test]
    fn an_item_pushed_out_of_a_full_list_by_newer_ones_has_not_gone() {
        // Newest first, three shown.
        let mut memory = Memory::default();
        memory.take(&list(&[("3", "a"), ("2", "a"), ("1", "a")]), 10);
        let events = memory.take(&list(&[("5", "a"), ("4", "a"), ("3", "a")]), 20);
        assert_eq!(
            told(&events),
            [
                ("5".to_owned(), Happened::Appeared),
                ("4".to_owned(), Happened::Appeared)
            ]
        );
        assert_eq!(memory.here(), 3);
        // Back in sight as it was, it is nothing; nor is it news that it is still away.
        assert!(
            memory
                .take(&list(&[("5", "a"), ("4", "a"), ("3", "a")]), 30)
                .is_empty()
        );
        assert!(
            memory
                .take(&list(&[("4", "a"), ("3", "a"), ("2", "a")]), 40)
                .len()
                == 1
        );

        // Oldest first works the same from the other end.
        let mut memory = Memory::default();
        memory.take(&list(&[("1", "a"), ("2", "a"), ("3", "a")]), 10);
        let events = memory.take(&list(&[("2", "a"), ("3", "a"), ("4", "a")]), 20);
        assert_eq!(told(&events), [("4".to_owned(), Happened::Appeared)]);

        // A list that got shorter lost what is missing from it, wherever that was.
        let mut memory = Memory::default();
        memory.take(&list(&[("3", "a"), ("2", "a"), ("1", "a")]), 10);
        let events = memory.take(&list(&[("3", "a"), ("2", "a")]), 20);
        assert_eq!(told(&events), [("1".to_owned(), Happened::Went)]);

        // And a source that was read to its end has said so itself.
        let mut memory = Memory::default();
        memory.take(&list(&[("3", "a"), ("2", "a"), ("1", "a")]), 10);
        let whole = Picked {
            whole: true,
            ..list(&[("5", "a"), ("4", "a"), ("3", "a")])
        };
        let events = memory.take(&whole, 20);
        assert_eq!(
            events.iter().filter(|e| e.what == Happened::Went).count(),
            2
        );
    }

    #[test]
    fn a_read_cut_short_says_nothing_has_gone() {
        let mut memory = Memory::default();
        memory.take(&list(&[("1", "a"), ("2", "a"), ("3", "a")]), 10);
        let cut = Picked {
            cut: true,
            ..list(&[("1", "a")])
        };
        assert!(memory.take(&cut, 20).is_empty());
        // What it did not see is there still, for all it knows.
        assert_eq!(memory.here(), 3);
        assert!(
            memory
                .take(&list(&[("1", "a"), ("2", "a"), ("3", "a")]), 30)
                .is_empty()
        );
        // And is gone once a read that can say finds it so.
        assert!(memory.take(&cut, 40).is_empty());
        let events = memory.take(&list(&[("1", "a"), ("3", "a")]), 50);
        assert_eq!(told(&events), [("2".to_owned(), Happened::Went)]);
    }

    #[test]
    fn nothing_where_the_items_are_says_nothing_has_gone() {
        let mut memory = Memory::default();
        memory.take(&list(&[("1", "a"), ("2", "a")]), 10);
        let vague = Picked {
            vague: true,
            ..list(&[])
        };
        assert!(memory.take(&vague, 20).is_empty());
        // Seen again, they were there all along.
        assert!(memory.take(&list(&[("1", "a"), ("2", "a")]), 30).is_empty());
        // An empty list says so itself.
        assert_eq!(memory.take(&list(&[]), 40).len(), 2);
        // One thing where a list was is not what the reading was made for.
        let one = Picked {
            list: false,
            ..list(&[("the result", "x")])
        };
        assert!(memory.shape_changed(&one) && !memory.shape_changed(&list(&[])));
        assert!(!Memory::default().shape_changed(&one));
    }

    #[test]
    fn one_thing_is_there_or_gone() {
        let one = |items: &[(&str, &str)]| Picked {
            list: false,
            entries: 1,
            ..list(items)
        };
        let mut memory = Memory::default();
        // Well when the watch was made.
        assert!(memory.take(&one(&[]), 10).is_empty());
        assert!(memory.take(&one(&[]), 20).is_empty());
        let ill = memory.take(&one(&[("the result", "down")]), 30);
        assert_eq!(told(&ill), [("the result".to_owned(), Happened::Appeared)]);
        // While it stays so, nothing; a part that matters changing is a change to the same one.
        assert!(memory.take(&one(&[("the result", "down")]), 40).is_empty());
        let worse = memory.take(&one(&[("the result", "worse")]), 50);
        assert_eq!(told(&worse), [("the result".to_owned(), Happened::Changed)]);
        let well = memory.take(&one(&[]), 60);
        assert_eq!(told(&well), [("the result".to_owned(), Happened::Went)]);
        // And ill again is news again.
        let again = memory.take(&one(&[("the result", "down")]), 70);
        assert_eq!(
            told(&again),
            [("the result".to_owned(), Happened::Appeared)]
        );
        assert!(!again[0].returned, "a condition holding again is news");
    }

    #[test]
    fn only_so_many_items_out_of_sight_are_remembered() {
        let mut memory = Memory {
            settled: true,
            ..Memory::default()
        };
        for n in 0..(MOST_OUT_OF_SIGHT as u64 + 50) {
            let id = n.to_string();
            memory.take(&list(&[(id.as_str(), "a")]), n);
        }
        assert_eq!(memory.here(), 1);
        assert_eq!(memory.seen.len(), MOST_OUT_OF_SIGHT + 1);
        assert!(memory.seen.iter().all(|seen| seen.last_ms >= 49));
    }
}
