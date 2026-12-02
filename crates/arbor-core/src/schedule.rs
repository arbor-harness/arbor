//! Questions put to a session on a timer.
//!
//! When a schedule comes due, its question is delivered to the session as if the person had
//! typed it: it joins the conversation, the agent answers there, and it may act on it.

use chrono::{DateTime, TimeZone};
use croner::Cron;
use croner::parser::{CronParser, Seconds, Year};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: u64,
    /// The card whose session is asked.
    pub card: u64,
    pub question: String,
    /// When to ask: a five-field cron expression (minute hour day-of-month month day-of-week),
    /// read in this machine's local time.
    pub cron: String,
    pub enabled: bool,
    /// How the most recent run went.
    #[serde(default)]
    pub last_run: Option<ScheduleRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRun {
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// Whether the question reached the session.
    pub delivered: bool,
    /// What happened, in a few words.
    pub note: String,
}

/// What a new or edited schedule is made of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDraft {
    pub card: u64,
    pub question: String,
    pub cron: String,
}

/// Read a five-field cron expression. Seconds and years are not accepted: nothing here needs
/// them, and a six-field expression is more often a mistake than a wish.
fn parse(cron: &str) -> Result<Cron, String> {
    CronParser::builder()
        .seconds(Seconds::Disallowed)
        .year(Year::Disallowed)
        .build()
        .parse(cron.trim())
        .map_err(|error| {
            format!(
                "\"{}\" is not a schedule Arbor understands: {error}",
                cron.trim()
            )
        })
}

/// Why `cron` cannot be used, if it cannot.
pub fn problem(cron: &str) -> Option<String> {
    parse(cron).err()
}

/// The first time strictly after `after` that `cron` comes due.
pub fn next_after<Tz: TimeZone>(cron: &str, after: &DateTime<Tz>) -> Result<DateTime<Tz>, String> {
    parse(cron)?
        .find_next_occurrence(after, false)
        .map_err(|error| format!("\"{}\" never comes due: {error}", cron.trim()))
}

/// `cron` in words, such as "At 09:00, Monday through Friday".
pub fn describe(cron: &str) -> Result<String, String> {
    Ok(parse(cron)?.describe())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn at(text: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(text).unwrap()
    }

    #[test]
    fn the_next_run_is_strictly_after_now_in_the_given_time_zone() {
        // A Wednesday, in a zone two hours ahead of UTC.
        let now = at("2026-12-02T08:59:30+02:00");
        assert_eq!(
            next_after("0 9 * * 1-5", &now).unwrap(),
            at("2026-12-02T09:00:00+02:00")
        );
        // Exactly on the minute is not "after".
        let on_it = at("2026-12-02T09:00:00+02:00");
        assert_eq!(
            next_after("0 9 * * 1-5", &on_it).unwrap(),
            at("2026-12-03T09:00:00+02:00")
        );
        // Friday morning's next weekday run is Monday.
        let friday = at("2026-12-04T10:00:00+02:00");
        assert_eq!(
            next_after("0 9 * * 1-5", &friday).unwrap(),
            at("2026-12-07T09:00:00+02:00")
        );
        assert_eq!(
            next_after("*/15 * * * *", &now).unwrap(),
            at("2026-12-02T09:00:00+02:00")
        );
    }

    #[test]
    fn mistakes_in_a_schedule_are_explained() {
        assert_eq!(problem("0 9 * * 1-5"), None);
        assert_eq!(problem("  */5 * * * *  "), None);
        for bad in ["", "every day", "61 * * * *", "* * * *", "0 0 9 * * 1-5"] {
            let why = problem(bad).unwrap_or_else(|| panic!("{bad:?} was accepted"));
            assert!(why.contains("not a schedule"), "{why}");
        }
    }

    #[test]
    fn a_schedule_can_be_put_in_words() {
        let words = describe("0 9 * * 1-5").unwrap();
        assert!(words.contains("09:00"), "{words}");
        assert!(describe("nonsense").is_err());
    }
}
