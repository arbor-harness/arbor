//! How a watch reads what its source returned: where the items are, which of them count, what
//! tells one from another, and which parts of one do not matter.
//!
//! Nothing here knows any service. A source returns data (JSON, as itself or as text) or
//! plain text, and a [`Reading`] says in paths and patterns how to take it apart. A path is
//! the names to follow, joined by dots: `data.items`, `head.sha`, `labels.*.name`, where `*`
//! is every entry of a list. The empty path is the thing itself.

use std::collections::HashSet;

use chrono::{DateTime, NaiveDate, NaiveDateTime};
use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// The most items one check takes in. At that many the read is cut short, and nothing is taken
/// to have gone.
pub const MOST_ITEMS: usize = 200;
/// The most of one item that is kept and shown to a model, in characters, and the most of any
/// one text in it: a long body does not crowd out the short parts that say what it is.
const MOST_OF_AN_ITEM: usize = 3_000;
const MOST_OF_A_PART: usize = 400;
/// The most of what an item is called, in characters.
const MOST_OF_A_TITLE: usize = 120;
/// The longest pattern that is accepted, in characters.
const MOST_OF_A_PATTERN: usize = 2_000;
/// What a condition tests to go by how the source answered rather than by what it returned:
/// the status of a web address's answer, or what a command exited with.
pub const STATUS: &str = "$status";
/// What an item is called that is the whole of what the source returned.
pub const THE_RESULT: &str = "the result";

/// How items are picked out of what a source returns.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    /// Where the items are in what the source returned. Empty: the whole of it. A list there
    /// is one item for each entry; anything else is one item.
    #[serde(default, deserialize_with = "text")]
    pub items: String,
    /// How text found there is cut into items, when it is text and not data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<Split>,
    /// What an item must meet to count, all of it. With none, every item counts.
    #[serde(default, deserialize_with = "list")]
    pub when: Vec<Test>,
    /// Where in an item what identifies it is. With none, a list's items are told apart by
    /// their own text, and a change to one cannot be told from a new one.
    #[serde(default, deserialize_with = "list")]
    pub id: Vec<String>,
    /// The parts of an item that do not matter: a change to one of them is no change.
    #[serde(default, deserialize_with = "list")]
    pub ignore: Vec<String>,
    /// Where in an item a few words to call it by are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Where in an item the time it is from is, which says how old it is after Arbor was
    /// closed for long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    /// How the source is asked for the rest, when it returns a page at a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<Pages>,
}

/// How text is cut into items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Split {
    /// Every line that is not empty is an item.
    Lines,
    /// Every place the pattern matches is an item. Its named groups are the item's parts, and
    /// the whole match is its part `text`.
    Pattern { pattern: String },
    /// Rows of values with a row of names first, as a spreadsheet saves them. Each row is an
    /// item, and its parts go by the names.
    Table {
        /// What separates the values: a comma unless said, or a tab where the names have one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delimiter: Option<String>,
    },
}

/// One thing an item must meet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Test {
    /// The part of the item that is tested, or [`STATUS`].
    #[serde(default, deserialize_with = "text")]
    pub path: String,
    pub is: Is,
    /// What it is held against. Nothing for [`Is::Present`] and [`Is::Absent`].
    #[serde(default)]
    pub value: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    Equal,
    NotEqual,
    Above,
    Below,
    AtLeast,
    AtMost,
    /// The text has the value in it, or the list has an entry equal to it.
    Contains,
    Lacks,
    /// The text matches the pattern.
    Matches,
    /// It is there, and neither nothing nor empty.
    Present,
    Absent,
}

/// How a source that returns a page at a time is asked for the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pages {
    /// The argument of the tool, or the parameter in the address, that asks for a page.
    pub argument: String,
    /// Where in a result what to put there for the next page is. With none the pages are
    /// numbered, from `first` up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// The number of the first page, for numbered pages.
    #[serde(default = "one")]
    pub first: u64,
}

fn one() -> u64 {
    1
}

/// Nothing where text was meant is no text. A model writes `null` as readily as `""`.
fn text<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::String(text) => text,
        Value::Null => String::new(),
        other => other.to_string(),
    })
}

/// One where several were meant is a list of one, and nothing is none.
fn list<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(
    from: D,
) -> Result<Vec<T>, D::Error> {
    let entries = match Value::deserialize(from)? {
        Value::Null => Vec::new(),
        Value::Array(entries) => entries,
        one => vec![one],
    };
    entries
        .into_iter()
        .map(|entry| serde_json::from_value(entry).map_err(serde::de::Error::custom))
        .collect()
}

/// What a source returned, taken apart as far as it goes without a reading.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fetched {
    /// What is at the reading's `items`, an entry for each, before any condition.
    pub entries: Vec<Value>,
    /// Whether that was a list. Otherwise it is one thing, which is there or is not.
    pub list: bool,
    /// How the source answered, where it says so in a number.
    pub status: Option<u16>,
    /// The read was cut short at [`MOST_ITEMS`]: there may be more.
    pub cut: bool,
    /// The source was asked for every page and said there are no more.
    pub whole: bool,
    /// Nothing was where the items are, which is read as no items but may as well be the
    /// source saying it failed: nothing is taken to have gone on the strength of it.
    pub vague: bool,
}

/// One item, as a check found it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// What tells it from the others.
    pub id: String,
    /// A few words to call it by.
    pub title: String,
    /// The item itself, as much of it as is kept: all its parts, those that do not matter
    /// too, since whoever judges it or works on it wants to know what it is.
    pub text: String,
    /// What changes when a part that matters does, and at no other time.
    pub hash: String,
    /// When it is from, in milliseconds since the Unix epoch, where the reading says.
    pub at_ms: Option<u64>,
    /// Nothing identifies it but its own text.
    pub by_text: bool,
}

/// The items of one check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picked {
    pub items: Vec<Item>,
    pub list: bool,
    /// How many entries the source returned, before any condition.
    pub entries: usize,
    pub cut: bool,
    pub whole: bool,
    pub vague: bool,
}

impl Picked {
    /// Whether its items are told apart by their own text only.
    pub fn by_text(&self) -> bool {
        self.list && self.items.iter().any(|item| item.by_text)
    }
}

impl Reading {
    /// Why it cannot be used, if it cannot.
    pub fn problem(&self) -> Option<String> {
        let pattern = |pattern: &str| -> Option<String> {
            if pattern.chars().count() > MOST_OF_A_PATTERN {
                return Some("A pattern is too long.".to_owned());
            }
            Regex::new(pattern)
                .err()
                .map(|error| format!("The pattern \"{pattern}\" cannot be read: {error}"))
        };
        match &self.split {
            Some(Split::Pattern { pattern: written }) => {
                if let Some(problem) = pattern(written) {
                    return Some(problem);
                }
            }
            Some(Split::Table {
                delimiter: Some(delimiter),
            }) if delimiter.chars().count() != 1 => {
                return Some("What separates a table's values is one character.".to_owned());
            }
            _ => {}
        }
        for test in &self.when {
            if test.is == Is::Matches
                && let Some(problem) = pattern(&plain(&test.value))
            {
                return Some(problem);
            }
        }
        if let Some(pages) = &self.pages
            && pages.argument.trim().is_empty()
        {
            return Some("Pages need the argument that asks for one.".to_owned());
        }
        None
    }

    /// Whether a condition goes by how the source answered: then an answer that says it
    /// failed is still something to read.
    pub fn tests_status(&self) -> bool {
        self.when.iter().any(|test| test.path.trim() == STATUS)
    }

    /// The entries at `items` in `result`, and whether they are a list's. `Err` when nothing
    /// is there: the reading does not fit what the source returned.
    pub fn entries(&self, result: &Value) -> Result<(Vec<Value>, bool), String> {
        let steps = steps(&self.items);
        let mut found = Vec::new();
        at(result, &steps, &mut found);
        if found.is_empty() {
            return Err(format!(
                "Nothing is at \"{}\" in what the source returned.",
                self.items.trim()
            ));
        }
        if found.len() > 1 {
            // A path through every entry of a list: what is at the end of each, together.
            let mut entries = Vec::new();
            for value in found {
                match value {
                    Value::Array(list) => entries.extend(list.iter().cloned()),
                    Value::Null => {}
                    other => entries.push(other.clone()),
                }
            }
            return Ok((entries, true));
        }
        Ok(match found[0] {
            Value::Array(list) => match &self.split {
                // Texts that each hold several items.
                Some(split) if list.iter().all(Value::is_string) && !list.is_empty() => {
                    let mut entries = Vec::new();
                    for text in list.iter().filter_map(Value::as_str) {
                        entries.extend(split.cut(text)?);
                    }
                    (entries, true)
                }
                _ => (list.clone(), true),
            },
            Value::String(text) => match &self.split {
                Some(split) => (split.cut(text)?, true),
                // Data handed over as text is still data.
                None => match serde_json::from_str::<Value>(text) {
                    Ok(Value::Array(list)) => (list, true),
                    Ok(value @ Value::Object(_)) => (vec![value], false),
                    _ => (vec![Value::String(text.clone())], false),
                },
            },
            // Nothing where a list is meant is an empty list.
            Value::Null => (Vec::new(), true),
            // One line of an item a line, which was read as the data it is: a list of one.
            other if self.split == Some(Split::Lines) => (vec![other.clone()], true),
            other => (vec![other.clone()], false),
        })
    }

    /// The items among what was fetched: those that meet the condition, each with what
    /// identifies it. `Err` when the reading no longer fits.
    pub fn pick(&self, fetched: Fetched) -> Result<Picked, String> {
        let entries = fetched.entries.len();
        let mut items: Vec<Item> = Vec::new();
        let mut ids = HashSet::new();
        let mut unidentified = 0;
        for entry in &fetched.entries {
            if !self
                .when
                .iter()
                .all(|test| test.holds(entry, fetched.status))
            {
                continue;
            }
            let mut matters = entry.clone();
            for path in &self.ignore {
                without(&mut matters, &steps(path));
            }
            let hash = hash_of(&text_of(&matters));
            let shown = match entry {
                // Text is its own whole; only the parts of data are cut one by one.
                Value::String(_) => text_of(entry),
                data => text_of(&abridged(data)),
            };
            let text = shortened(&shown, MOST_OF_AN_ITEM);
            let named: Vec<String> = self
                .id
                .iter()
                .filter_map(|path| first(entry, path))
                .map(plain)
                .filter(|part| !part.trim().is_empty())
                .collect();
            let by_text = named.is_empty() && fetched.list;
            let mut id = match (named.is_empty(), fetched.list) {
                (false, _) => named.join(" / "),
                (true, true) => {
                    unidentified += 1;
                    hash[..16].to_owned()
                }
                (true, false) => THE_RESULT.to_owned(),
            };
            // Two that claim to be the same one are still two.
            let mut again = 2;
            while !ids.insert(id.clone()) {
                id = format!(
                    "{} ({again})",
                    id.trim_end_matches(&format!(" ({})", again - 1))
                );
                again += 1;
            }
            let title = self.title_of(entry, &id, &text);
            let at_ms = self
                .time
                .as_deref()
                .and_then(|path| first(entry, path))
                .and_then(time_of);
            items.push(Item {
                id,
                title,
                text,
                hash,
                at_ms,
                by_text,
            });
        }
        if !self.id.is_empty() && !items.is_empty() && unidentified == items.len() {
            return Err(format!(
                "None of the {} items has \"{}\", which is what identifies one.",
                items.len(),
                self.id.join("\", \"")
            ));
        }
        Ok(Picked {
            items,
            list: fetched.list,
            entries,
            cut: fetched.cut,
            whole: fetched.whole,
            vague: fetched.vague,
        })
    }

    /// Whether nothing at all is where the items are in `result`: the place is there, and
    /// empty of anything.
    pub fn nothing_there(&self, result: &Value) -> bool {
        let mut found = Vec::new();
        at(result, &steps(&self.items), &mut found);
        found.len() == 1 && found[0].is_null()
    }

    /// A few words to call an item by: what the reading says, or failing that a part of it
    /// that reads like a name, or how it begins.
    fn title_of(&self, entry: &Value, id: &str, text: &str) -> String {
        const NAMES: [&str; 7] = [
            "title",
            "name",
            "subject",
            "summary",
            "text",
            "message",
            "description",
        ];
        let said = self
            .title
            .as_deref()
            .and_then(|path| first(entry, path))
            .map(plain);
        let guessed = || {
            let parts = entry.as_object()?;
            NAMES
                .iter()
                .find_map(|name| parts.get(*name)?.as_str())
                .map(str::to_owned)
        };
        let title = said
            .filter(|title| !title.trim().is_empty())
            .or_else(guessed)
            .unwrap_or_else(|| match entry {
                Value::Object(_) | Value::Array(_) if id != THE_RESULT => id.to_owned(),
                _ => text.to_owned(),
            });
        let line = title.split_whitespace().collect::<Vec<_>>().join(" ");
        match line.chars().count() > MOST_OF_A_TITLE {
            true => format!(
                "{}…",
                line.chars().take(MOST_OF_A_TITLE).collect::<String>()
            ),
            false => line,
        }
    }
}

impl Split {
    /// The items in `text`.
    fn cut(&self, text: &str) -> Result<Vec<Value>, String> {
        match self {
            // A line that is data is read as data, which is how a program prints an item a
            // line.
            Self::Lines => Ok(text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(|line| match serde_json::from_str::<Value>(line) {
                    Ok(data) if data.is_object() || data.is_array() => data,
                    _ => Value::String(line.to_owned()),
                })
                .collect()),
            Self::Pattern { pattern } => {
                let pattern = Regex::new(pattern).map_err(|error| {
                    format!("The pattern \"{pattern}\" cannot be read: {error}")
                })?;
                let names: Vec<&str> = pattern.capture_names().flatten().collect();
                Ok(pattern
                    .captures_iter(text)
                    .take(MOST_ITEMS * 5)
                    .map(|found| {
                        let whole = found.get(0).map_or("", |all| all.as_str()).trim();
                        if names.is_empty() {
                            return Value::String(whole.to_owned());
                        }
                        let mut parts = Map::new();
                        for name in &names {
                            if let Some(part) = found.name(name) {
                                parts.insert(
                                    (*name).to_owned(),
                                    Value::String(part.as_str().trim().to_owned()),
                                );
                            }
                        }
                        parts
                            .entry("text")
                            .or_insert_with(|| Value::String(whole.to_owned()));
                        Value::Object(parts)
                    })
                    .collect())
            }
            Self::Table { delimiter } => {
                let first_line = text.lines().next().unwrap_or_default();
                let delimiter = delimiter
                    .as_deref()
                    .and_then(|said| said.chars().next())
                    .unwrap_or(if first_line.contains('\t') { '\t' } else { ',' });
                let mut rows = rows(text, delimiter).into_iter();
                let Some(names) = rows.next() else {
                    return Ok(Vec::new());
                };
                Ok(rows
                    .map(|row| {
                        let parts = names
                            .iter()
                            .enumerate()
                            .filter(|(_, name)| !name.trim().is_empty())
                            .map(|(at, name)| {
                                let value = row.get(at).cloned().unwrap_or_default();
                                (name.trim().to_owned(), Value::String(value))
                            });
                        Value::Object(parts.collect())
                    })
                    .collect())
            }
        }
    }
}

/// The rows of a table written as text: values separated by `delimiter`, a value in double
/// quotes may hold the delimiter, a line end, and a quote written twice.
fn rows(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut value = String::new();
    let mut quoted = false;
    let mut letters = text.chars().peekable();
    while let Some(c) = letters.next() {
        match c {
            '"' if quoted && letters.peek() == Some(&'"') => {
                value.push('"');
                letters.next();
            }
            '"' if quoted => quoted = false,
            '"' if value.is_empty() => quoted = true,
            c if c == delimiter && !quoted => row.push(std::mem::take(&mut value)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut value));
                if row.iter().any(|value| !value.trim().is_empty()) {
                    rows.push(std::mem::take(&mut row));
                }
                row.clear();
            }
            c => value.push(c),
        }
    }
    row.push(value);
    if row.iter().any(|value| !value.trim().is_empty()) {
        rows.push(row);
    }
    rows
}

impl Test {
    /// Whether `item` meets it, the source having answered with `status`.
    pub fn holds(&self, item: &Value, status: Option<u16>) -> bool {
        let answered = status.map(Value::from);
        let found = match self.path.trim() {
            STATUS => answered.as_ref(),
            path => first(item, path),
        };
        let there = found.is_some_and(|value| match value {
            Value::Null => false,
            Value::String(text) => !text.trim().is_empty(),
            Value::Array(list) => !list.is_empty(),
            _ => true,
        });
        let against = number(&self.value);
        let amount = found.and_then(number);
        // Amounts are held against each other in thousandths, which is as fine as a rate or
        // a share is ever written, and keeps everything here whole numbers.
        let compared = amount.zip(against);
        match self.is {
            Is::Present => there,
            Is::Absent => !there,
            Is::Equal => found.is_some_and(|value| alike(value, &self.value)),
            Is::NotEqual => !found.is_some_and(|value| alike(value, &self.value)),
            Is::Above => compared.is_some_and(|(amount, against)| amount > against),
            Is::Below => compared.is_some_and(|(amount, against)| amount < against),
            Is::AtLeast => compared.is_some_and(|(amount, against)| amount >= against),
            Is::AtMost => compared.is_some_and(|(amount, against)| amount <= against),
            Is::Contains => found.is_some_and(|value| holds_in(value, &self.value)),
            Is::Lacks => !found.is_some_and(|value| holds_in(value, &self.value)),
            Is::Matches => Regex::new(&plain(&self.value))
                .is_ok_and(|pattern| found.is_some_and(|value| pattern.is_match(&plain(value)))),
        }
    }
}

/// Whether two values say the same: as amounts where both are, and otherwise as text, whatever
/// its case.
fn alike(one: &Value, other: &Value) -> bool {
    match (number(one), number(other)) {
        (Some(one), Some(other)) => one == other,
        _ => plain(one).trim().to_lowercase() == plain(other).trim().to_lowercase(),
    }
}

/// Whether `value` has `wanted` in it: a text as part of it, a list as one of its entries.
fn holds_in(value: &Value, wanted: &Value) -> bool {
    match value {
        Value::Array(list) => list.iter().any(|entry| alike(entry, wanted)),
        other => plain(other)
            .to_lowercase()
            .contains(plain(wanted).trim().to_lowercase().as_str()),
    }
}

/// A value as an amount, in thousandths: a number, or text that is one, with or without a
/// percent sign after it.
fn number(value: &Value) -> Option<i128> {
    let amount = match value {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text
            .trim()
            .trim_end_matches('%')
            .trim()
            .parse::<f64>()
            .ok()?,
        _ => return None,
    };
    amount
        .is_finite()
        .then(|| (amount * 1000.0).round() as i128)
}

/// A value as text: a text as it is, anything else as it is written.
fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => stable(other),
    }
}

/// The steps of a path. Written as some write them, with `$.` in front or `[0]` and `[*]` for
/// entries, it means the same.
fn steps(path: &str) -> Vec<String> {
    let path = path.trim();
    let path = match path {
        STATUS => path,
        _ => path
            .strip_prefix("$.")
            .or(path.strip_prefix('$'))
            .unwrap_or(path),
    };
    path.replace("['", ".")
        .replace("[\"", ".")
        .replace("']", "")
        .replace("\"]", "")
        .replace('[', ".")
        .replace(']', "")
        .split('.')
        .map(str::trim)
        .filter(|step| !step.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Everything in `value` that `steps` lead to.
fn at<'a>(value: &'a Value, steps: &[String], found: &mut Vec<&'a Value>) {
    let Some((step, rest)) = steps.split_first() else {
        return found.push(value);
    };
    match value {
        Value::Object(parts) if step == "*" => {
            parts.values().for_each(|part| at(part, rest, found));
        }
        Value::Object(parts) => {
            if let Some(part) = parts.get(step) {
                at(part, rest, found);
            }
        }
        Value::Array(list) if step == "*" => list.iter().for_each(|entry| at(entry, rest, found)),
        Value::Array(list) => {
            if let Some(entry) = step.parse::<usize>().ok().and_then(|n| list.get(n)) {
                at(entry, rest, found);
            }
        }
        _ => {}
    }
}

/// The first thing in `value` at `path`.
fn first<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let mut found = Vec::new();
    at(value, &steps(path), &mut found);
    found.into_iter().next()
}

/// Take what `steps` lead to out of `value`.
fn without(value: &mut Value, steps: &[String]) {
    let Some((step, rest)) = steps.split_first() else {
        return;
    };
    match value {
        Value::Object(parts) if step == "*" => {
            match rest.is_empty() {
                true => parts.clear(),
                false => parts.values_mut().for_each(|part| without(part, rest)),
            };
        }
        Value::Object(parts) if rest.is_empty() => {
            parts.remove(step);
        }
        Value::Object(parts) => {
            if let Some(part) = parts.get_mut(step) {
                without(part, rest);
            }
        }
        Value::Array(list) if step == "*" => match rest.is_empty() {
            true => list.clear(),
            false => list.iter_mut().for_each(|entry| without(entry, rest)),
        },
        Value::Array(list) => {
            let Some(n) = step.parse::<usize>().ok().filter(|n| *n < list.len()) else {
                return;
            };
            match rest.is_empty() {
                true => {
                    list.remove(n);
                }
                false => without(&mut list[n], rest),
            }
        }
        _ => {}
    }
}

/// An item with every long text in it cut short, for showing.
fn abridged(value: &Value) -> Value {
    match value {
        Value::Object(parts) => Value::Object(
            parts
                .iter()
                .map(|(name, part)| (name.clone(), abridged(part)))
                .collect(),
        ),
        Value::Array(list) => Value::Array(list.iter().map(abridged).collect()),
        Value::String(text) => Value::String(shortened(text, MOST_OF_A_PART)),
        other => other.clone(),
    }
}

/// An item as text: a text as it is, data written out the same way every time.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_owned(),
        other => stable(other),
    }
}

/// `value` written out with the parts of everything in the order of their names, so that the
/// same data is always the same text however its source ordered it.
fn stable(value: &Value) -> String {
    fn write(value: &Value, out: &mut String) {
        match value {
            Value::Object(parts) => {
                let mut names: Vec<&String> = parts.keys().collect();
                names.sort();
                out.push('{');
                for (n, name) in names.into_iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    out.push_str(&Value::String(name.clone()).to_string());
                    out.push(':');
                    write(&parts[name], out);
                }
                out.push('}');
            }
            Value::Array(list) => {
                out.push('[');
                for (n, entry) in list.iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    write(entry, out);
                }
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(value, &mut out);
    out
}

fn hash_of(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `text`, cut to `most` characters with a mark where it was cut.
pub(crate) fn shortened(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    format!("{}…", text.chars().take(most).collect::<String>())
}

/// A time as a source writes one, in milliseconds since the Unix epoch: a count of seconds or
/// of milliseconds, as a number or as text, or a date with or without a time of day.
fn time_of(value: &Value) -> Option<u64> {
    let counted = |amount: f64| -> Option<u64> {
        // Counts of seconds stay below this for thousands of years; counts of milliseconds
        // passed it in 1973.
        let ms = if amount < 1e11 {
            amount * 1000.0
        } else {
            amount
        };
        (ms.is_finite() && ms >= 0.0).then_some(ms as u64)
    };
    match value {
        Value::Number(number) => counted(number.as_f64()?),
        Value::String(text) => {
            let text = text.trim();
            if let Ok(amount) = text.parse::<f64>() {
                return counted(amount);
            }
            let ms = DateTime::parse_from_rfc3339(text)
                .map(|at| at.timestamp_millis())
                .or_else(|_| {
                    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S")
                        .map(|at| at.and_utc().timestamp_millis())
                })
                .or_else(|_| {
                    NaiveDate::parse_from_str(text, "%Y-%m-%d").map(|day| {
                        day.and_hms_opt(0, 0, 0)
                            .unwrap_or_default()
                            .and_utc()
                            .timestamp_millis()
                    })
                })
                .ok()?;
            u64::try_from(ms).ok()
        }
        _ => None,
    }
}

/// What a source handed over as text, as data where it is data, and otherwise the text
/// itself. Text that holds an item a line stays text, for the reading to cut by lines: read
/// as a list when there are several lines and as one thing when there is one, it would be
/// two different things from one check to the next.
pub fn parsed(text: &str) -> Value {
    let text = text.trim();
    serde_json::from_str::<Value>(text).unwrap_or_else(|_| Value::String(text.to_owned()))
}

/// What to ask a source for its next page with, given what it just returned: nothing when it
/// has said there is no more.
pub fn next_page(pages: &Pages, result: &Value, number: u64) -> Option<Value> {
    match pages.cursor.as_deref() {
        Some(path) => first(result, path)
            .filter(|cursor| match cursor {
                Value::Null => false,
                Value::String(text) => !text.trim().is_empty(),
                Value::Bool(more) => *more,
                _ => true,
            })
            .cloned(),
        None => Some(Value::from(number.saturating_add(1))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reading(written: Value) -> Reading {
        serde_json::from_value(written).unwrap()
    }

    fn picked(reading: &Reading, result: &Value) -> Picked {
        let (entries, list) = reading.entries(result).unwrap();
        reading
            .pick(Fetched {
                entries,
                list,
                ..Fetched::default()
            })
            .unwrap()
    }

    /// What GitHub's tool server returned for `list_pull_requests` when it was asked, cut down
    /// to the parts that matter here: one text holding a list.
    const PULLS: &str = r#"[{"number":19,"title":"Carry on with another model","state":"open","draft":false,"updated_at":"2026-12-09T18:02:11Z","comments":2,"user":{"login":"someone","id":1},"head":{"ref":"limits","sha":"f42474d3"},"base":{"ref":"main","sha":"834d1903"}},{"number":18,"title":"Let workers bring in helpers","state":"open","draft":false,"updated_at":"2026-12-08T09:00:00Z","comments":0,"user":{"login":"someone","id":1},"head":{"ref":"helpers","sha":"c49cd0b1"},"base":{"ref":"main","sha":"f3a1a350"}}]"#;

    #[test]
    fn a_list_handed_over_as_text_is_its_items() {
        let reading = reading(json!({
            "id": "number", "title": "title", "time": "updated_at",
            "ignore": ["updated_at", "comments", "base.sha"],
        }));
        let found = picked(&reading, &parsed(PULLS));
        assert!(found.list && !found.by_text());
        let ids: Vec<&str> = found.items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, ["19", "18"]);
        assert_eq!(found.items[0].title, "Carry on with another model");
        assert_eq!(found.items[0].at_ms, Some(1_796_839_331_000));
        // Whoever judges it sees all of it, the parts that do not matter too.
        assert!(
            found.items[0].text.contains("updated_at")
                && found.items[0].text.contains("\"comments\":2")
        );

        // A part that does not matter changes nothing; a commit pushed to it does.
        let touched = PULLS
            .replace("18:02:11Z", "19:30:00Z")
            .replace("\"comments\":2", "\"comments\":5");
        assert_eq!(
            picked(&reading, &parsed(&touched)).items[0].hash,
            found.items[0].hash
        );
        let pushed = PULLS.replace("f42474d3", "0a1b2c3d");
        let after = picked(&reading, &parsed(&pushed));
        assert_ne!(after.items[0].hash, found.items[0].hash);
        assert_eq!(after.items[1].hash, found.items[1].hash);
    }

    /// Slack's own API, which a tool server may hand on as it is: the items are under a name,
    /// newest first, with what asks for the next page beside them.
    const HISTORY: &str = r#"{"ok":true,"messages":[{"type":"message","user":"U2","text":"Deploy failed on main","ts":"1796839331.000200","reactions":[{"name":"eyes","count":1}]},{"type":"message","user":"U1","text":"Morning","ts":"1796830000.000100"}],"has_more":true,"response_metadata":{"next_cursor":"bmV4dA=="}}"#;

    #[test]
    fn items_under_a_name_are_found_with_what_asks_for_the_next_page() {
        let reading = reading(json!({
            "items": "messages", "id": ["ts"], "title": "text", "time": "ts",
            "ignore": ["reactions"],
            "pages": { "argument": "cursor", "cursor": "response_metadata.next_cursor" },
        }));
        let result = parsed(HISTORY);
        let found = picked(&reading, &result);
        assert_eq!(found.items.len(), 2);
        assert_eq!(found.items[0].id, "1796839331.000200");
        assert_eq!(found.items[0].title, "Deploy failed on main");
        assert_eq!(found.items[0].at_ms, Some(1_796_839_331_000));
        // A reaction to a message is not a change to it.
        let reacted = HISTORY.replace("\"count\":1", "\"count\":4");
        assert_eq!(
            picked(&reading, &parsed(&reacted)).items[0].hash,
            found.items[0].hash
        );

        let pages = reading.pages.as_ref().unwrap();
        assert_eq!(next_page(pages, &result, 1), Some(json!("bmV4dA==")));
        let last = parsed(&HISTORY.replace("bmV4dA==", ""));
        assert_eq!(next_page(pages, &last, 2), None);
        // Numbered pages go on until one comes back empty, which is for the reader to see.
        let numbered = Pages {
            argument: "page".into(),
            cursor: None,
            first: 1,
        };
        assert_eq!(next_page(&numbered, &result, 1), Some(json!(2)));
    }

    #[test]
    fn text_is_cut_into_items_by_a_pattern_by_lines_or_as_a_table() {
        // Messages written out for reading, inside data: the items are in a text.
        let written = json!({ "messages": "Channel: #ops\n\n=== Message from Ada (U1) at 2026-12-09 18:02:11 ===\nMessage TS: 1796839331.000200\nDeploy failed on main\nsecond line\n\n=== Message from Bo (U2) at 2026-12-09 15:26:40 ===\nMessage TS: 1796830000.000100\nMorning\n" });
        let blocks = reading(json!({
            "items": "messages",
            "split": { "by": "pattern", "pattern": "(?s)=== Message from (?P<who>[^(]+) \\((?P<user>\\w+)\\) at [^=]+===\\nMessage TS: (?P<ts>[\\d.]+)\\n(?P<said>.*?)(?:\\n\\n|\\z)" },
            "id": "ts", "title": "said", "time": "ts",
        }));
        let found = picked(&blocks, &written);
        assert_eq!(found.items.len(), 2, "{found:?}");
        assert_eq!(found.items[0].id, "1796839331.000200");
        assert_eq!(found.items[0].title, "Deploy failed on main second line");
        assert_eq!(found.items[1].title, "Morning");
        assert!(found.items[0].text.contains("\"who\":\"Ada\""));

        // A table, as a spreadsheet saves one, with a value that holds the separator.
        let table = "MsgID,UserName,Text,Time\n1796839331.000200,ada,\"Deploy failed, again\",2026-12-09T18:02:11Z\n1796830000.000100,bo,Morning,2026-12-09T15:26:40Z\n";
        let rows = reading(
            json!({ "split": { "by": "table" }, "id": "MsgID", "title": "Text", "time": "Time" }),
        );
        let found = picked(&rows, &parsed(table));
        assert_eq!(found.items.len(), 2);
        assert_eq!(found.items[0].title, "Deploy failed, again");
        assert_eq!(found.items[1].id, "1796830000.000100");

        // Lines with nothing to identify them: their own text does.
        let lines = reading(json!({ "split": { "by": "lines" } }));
        let found = picked(
            &lines,
            &parsed("disk /var is 91% full\n\ndisk /home is 40% full\n"),
        );
        assert_eq!(found.items.len(), 2);
        assert!(found.by_text());
        assert_eq!(found.items[0].title, "disk /var is 91% full");
    }

    #[test]
    fn one_thing_is_one_item_which_a_condition_lets_through_or_not() {
        let unhealthy =
            reading(json!({ "when": { "path": "status", "is": "not_equal", "value": "ok" } }));
        let well = picked(&unhealthy, &parsed(r#"{"status":"OK","error_rate":0.4}"#));
        assert!(well.items.is_empty() && !well.list);
        let ill = picked(
            &unhealthy,
            &parsed(r#"{"status":"degraded","error_rate":7.5}"#),
        );
        assert_eq!(ill.items.len(), 1);
        assert_eq!(ill.items[0].id, THE_RESULT);
        assert!(!ill.items[0].by_text);
        // A status that is missing is not "ok" either.
        assert_eq!(
            picked(&unhealthy, &parsed(r#"{"error_rate":1}"#))
                .items
                .len(),
            1
        );

        let failing =
            reading(json!({ "when": [{ "path": "error_rate", "is": "above", "value": 5 }] }));
        assert!(
            picked(&failing, &parsed(r#"{"error_rate":"4.9%"}"#))
                .items
                .is_empty()
        );
        assert_eq!(
            picked(&failing, &parsed(r#"{"error_rate":5.01}"#))
                .items
                .len(),
            1
        );
        assert!(
            picked(&failing, &parsed(r#"{"error_rate":"unknown"}"#))
                .items
                .is_empty()
        );

        // Plain text is one item too, and so is a line of it tested by a pattern.
        let said =
            reading(json!({ "when": [{ "path": "", "is": "matches", "value": "(?i)fail|down" }] }));
        assert!(picked(&said, &parsed("all systems up")).items.is_empty());
        assert_eq!(picked(&said, &parsed("database DOWN")).items.len(), 1);

        // How the source answered, when the condition goes by that.
        let answered =
            reading(json!({ "when": [{ "path": "$status", "is": "at_least", "value": 500 }] }));
        assert!(answered.tests_status() && !unhealthy.tests_status());
        let (entries, list) = answered.entries(&parsed("Service Unavailable")).unwrap();
        let down = answered.pick(Fetched {
            entries: entries.clone(),
            list,
            status: Some(503),
            ..Fetched::default()
        });
        assert_eq!(down.unwrap().items.len(), 1);
        let up = answered.pick(Fetched {
            entries,
            list,
            status: Some(200),
            ..Fetched::default()
        });
        assert!(up.unwrap().items.is_empty());
    }

    #[test]
    fn conditions_on_a_list_keep_the_items_that_meet_them() {
        let alerts = json!({ "alerts": [
            { "id": "a1", "severity": "critical", "labels": ["db", "prod"], "acked": false },
            { "id": "a2", "severity": "info", "labels": ["web"], "acked": false },
            { "id": "a3", "severity": "Critical", "labels": ["prod"], "acked": true, "note": "" },
        ]});
        let which = |when: Value| -> Vec<String> {
            let reading = reading(json!({ "items": "$.alerts[*]", "id": "id", "when": when }));
            let found = picked(&reading, &alerts);
            found.items.into_iter().map(|item| item.id).collect()
        };
        assert_eq!(
            which(json!([{ "path": "severity", "is": "equal", "value": "critical" }])),
            ["a1", "a3"]
        );
        assert_eq!(
            which(json!([
                { "path": "severity", "is": "equal", "value": "critical" },
                { "path": "acked", "is": "equal", "value": false },
            ])),
            ["a1"]
        );
        assert_eq!(
            which(json!([{ "path": "labels", "is": "contains", "value": "prod" }])),
            ["a1", "a3"]
        );
        assert_eq!(
            which(json!([{ "path": "labels", "is": "lacks", "value": "prod" }])),
            ["a2"]
        );
        assert_eq!(
            which(json!([{ "path": "note", "is": "present" }])),
            Vec::<String>::new()
        );
        assert_eq!(which(json!([{ "path": "note", "is": "absent" }])).len(), 3);
        assert_eq!(
            which(json!([{ "path": "labels.0", "is": "equal", "value": "web" }])),
            ["a2"]
        );
    }

    #[test]
    fn a_reading_that_no_longer_fits_says_so() {
        let reading = reading(json!({ "items": "data.pulls", "id": "number" }));
        let why = reading
            .entries(&parsed(r#"{"message":"Bad credentials"}"#))
            .unwrap_err();
        assert!(why.contains("Nothing is at \"data.pulls\""), "{why}");
        // The items are there, and none has what identifies one.
        let (entries, list) = reading
            .entries(&json!({ "data": { "pulls": [{ "iid": 1 }, { "iid": 2 }] } }))
            .unwrap();
        let why = reading
            .pick(Fetched {
                entries,
                list,
                ..Fetched::default()
            })
            .unwrap_err();
        assert!(why.contains("None of the 2 items has \"number\""), "{why}");
        // An empty list fits: there is nothing there now.
        let none = picked(&reading, &json!({ "data": { "pulls": [] } }));
        assert!(none.items.is_empty() && none.list);
        assert!(picked(&reading, &json!({ "data": { "pulls": null } })).list);

        let bad = super::Reading {
            split: Some(Split::Pattern {
                pattern: "(unclosed".into(),
            }),
            ..Reading::default()
        };
        assert!(bad.problem().unwrap().contains("cannot be read"));
        assert_eq!(reading.problem(), None);
    }

    #[test]
    fn data_is_read_however_it_is_handed_over() {
        // A line of data for each item, as a command prints them: a list of them however
        // many lines there are.
        let by_lines = reading(json!({ "id": "id", "split": { "by": "lines" } }));
        let lines = parsed("{\"id\":1,\"name\":\"a\"}\n{\"id\":2,\"name\":\"b\"}\n");
        assert_eq!(picked(&by_lines, &lines).items.len(), 2);
        let one = picked(&by_lines, &parsed("{\"id\":1,\"name\":\"a\"}\n"));
        assert!(one.list && one.items[0].id == "1");
        assert!(picked(&by_lines, &parsed("")).list);
        // Nothing where the items are is no items, and is known for what it is.
        let nothing = json!({ "data": null, "errors": ["boom"] });
        let under = reading(json!({ "items": "data", "id": "id" }));
        assert!(under.nothing_there(&nothing) && !under.nothing_there(&json!({ "data": [] })));
        // A page number as large as can be written does no harm.
        let last = Pages {
            argument: "page".into(),
            cursor: None,
            first: u64::MAX,
        };
        assert_eq!(next_page(&last, &nothing, u64::MAX), Some(json!(u64::MAX)));
        // A long part is cut short where the item is shown, and the short ones beside it stay.
        let long = json!([{ "number": 1, "body": "b".repeat(9_000), "title": "Add watches" }]);
        let shown = &picked(&reading(json!({ "id": "number" })), &long).items[0].text;
        assert!(shown.contains("\"title\":\"Add watches\"") && shown.chars().count() < 600);
        let longer = json!([{ "number": 1, "body": format!("{}c", "b".repeat(9_000)), "title": "Add watches" }]);
        let other = picked(&reading(json!({ "id": "number" })), &longer);
        let first = picked(&reading(json!({ "id": "number" })), &long);
        assert_ne!(
            other.items[0].hash, first.items[0].hash,
            "what is cut still counts"
        );
        // The same data whatever order its source wrote the parts in.
        let one = picked(&Reading::default(), &parsed(r#"{"a":1,"b":{"c":2,"d":3}}"#));
        let other = picked(&Reading::default(), &parsed(r#"{"b":{"d":3,"c":2},"a":1}"#));
        assert_eq!(one.items[0].hash, other.items[0].hash);
        // Two items that claim to be the same one are kept apart.
        let twice = picked(
            &reading(json!({ "id": "id" })),
            &json!([{ "id": 7 }, { "id": 7 }, { "id": 7 }]),
        );
        let ids: Vec<&str> = twice.items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, ["7", "7 (2)", "7 (3)"]);
        // Times, as sources write them.
        for (written, ms) in [
            (json!(1_796_839_331u64), 1_796_839_331_000u64),
            (json!(1_796_839_331_000u64), 1_796_839_331_000),
            (json!("1796839331.5"), 1_796_839_331_500),
            (json!("2026-12-09 18:02:11"), 1_796_839_331_000),
            (json!("2026-12-09T19:02:11+01:00"), 1_796_839_331_000),
        ] {
            assert_eq!(time_of(&written), Some(ms), "{written}");
        }
        assert_eq!(time_of(&json!("yesterday")), None);
    }
}
