//! A goal: what a feature's agents work towards until it is met.
//!
//! Without one, a feature goes to the person each time its architect ends a turn. With one,
//! the application looks at the goal first, and sends the architect back to work while it is
//! not met. A goal is met when the command the person gave to check it passes, or, where
//! there is no command, when the architect says so with the `goal_status` tool and what shows
//! it. The architect can also say it cannot go on without the person, which lets the work
//! through to them, and it is sent back no more often than the goal's limit.

use serde::{Deserialize, Serialize};

/// The tool an architect reports on its goal with.
pub const TOOL: &str = "goal_status";
/// How often an architect is sent back when the person set no limit.
pub const USUAL_ROUNDS: u32 = 10;
/// The most a limit can be set to.
pub const MOST_ROUNDS: u32 = 100;
/// The most of a check's output an architect is shown, in characters: its end, where a
/// command says what failed.
const MOST_SHOWN: usize = 4_000;

const AUTOMATIC: &str = "[Sent automatically by Arbor, not typed by the person.]";

/// Where a goal stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// Not met so far: the architect is sent back to it.
    #[default]
    Open,
    Met,
    /// The architect cannot go on without the person. Open again once they say something.
    Blocked,
    /// The architect was sent back as often as allowed. Open again once the person says
    /// something.
    GaveUp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    /// The goal, in the person's words.
    pub text: String,
    /// A command that passes (exits with 0) once the goal is met, run in the feature's
    /// folder. Only the person gives one: it is run without asking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    /// How often the architect may be sent back.
    pub limit: u32,
    /// How often it has been.
    #[serde(default)]
    pub rounds: u32,
    #[serde(default)]
    pub standing: Standing,
    /// What was last found: what shows it is met, why it is blocked, or how the check went.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
}

/// What a goal is made from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalDraft {
    pub text: String,
    #[serde(default)]
    pub check: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

impl GoalDraft {
    /// The goal this makes, or why it makes none.
    pub fn settle(self) -> Result<Goal, String> {
        let text = self.text.trim().to_owned();
        if text.is_empty() {
            return Err("A goal needs to say what is to be reached.".to_owned());
        }
        Ok(Goal {
            text,
            check: self
                .check
                .map(|check| check.trim().to_owned())
                .filter(|check| !check.is_empty()),
            limit: self.limit.unwrap_or(USUAL_ROUNDS).clamp(1, MOST_ROUNDS),
            rounds: 0,
            standing: Standing::Open,
            last: None,
        })
    }
}

/// What the person asked for with a message that begins with `/goal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// `/goal` alone: where the goal stands.
    Show,
    /// `/goal clear`: take it away.
    Clear,
    Set(GoalDraft),
}

/// Read a message as a `/goal` command, if it is one. Everything after the word is the goal,
/// but for a line that begins with `check:`, which is the command that checks it, and one
/// that begins with `rounds:`, which is the limit.
pub fn asked(message: &str) -> Option<Asked> {
    let rest = message.trim().strip_prefix("/goal")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return Some(Asked::Show);
    }
    if ["clear", "off", "none", "stop"].contains(&rest.to_lowercase().as_str()) {
        return Some(Asked::Clear);
    }
    let mut draft = GoalDraft::default();
    let mut text = Vec::new();
    for line in rest.lines() {
        let after = |word: &str| {
            let line = line.trim_start();
            line.get(..word.len())
                .filter(|start| start.eq_ignore_ascii_case(word))
                .map(|_| line[word.len()..].trim())
        };
        if let Some(check) = after("check:") {
            draft.check = Some(check.to_owned());
        } else if let Some(limit) = after("rounds:").and_then(|limit| limit.parse().ok()) {
            draft.limit = Some(limit);
        } else {
            text.push(line);
        }
    }
    draft.text = text.join("\n").trim().to_owned();
    Some(Asked::Set(draft))
}

/// How a goal's check went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub passed: bool,
    /// How it ended, in words: "exit code 1", "it ran for more than 15 minutes".
    pub ended: String,
    /// What it printed.
    pub output: String,
}

impl Goal {
    pub fn is_open(&self) -> bool {
        self.standing == Standing::Open
    }

    /// The goal as the person would type it, which is how it is shown where it was set.
    pub fn typed(&self) -> String {
        let mut typed = format!("/goal {}", self.text);
        if let Some(check) = &self.check {
            typed.push_str(&format!("\ncheck: {check}"));
        }
        if self.limit != USUAL_ROUNDS {
            typed.push_str(&format!("\nrounds: {}", self.limit));
        }
        typed
    }

    /// How the architect is to say where the goal stands.
    fn how(&self) -> String {
        match &self.check {
            Some(check) => format!(
                "Arbor checks it each time you end your turn, by running `{check}` in the \
                 feature's folder: it is met when that passes, and until then you are sent \
                 back with what it printed. Run it yourself before you stop. If you cannot go \
                 on without the person, call the {TOOL} tool with state \"blocked\" and what \
                 you need from them, and then end your turn."
            ),
            None => format!(
                "Each time you end your turn without having said it is met, Arbor sends you \
                 back to it. When it is met, and you have checked that it is, call the {TOOL} \
                 tool with state \"met\" and what shows it. If you cannot go on without the \
                 person, call it with state \"blocked\" and what you need from them. Then end \
                 your turn."
            ),
        }
    }

    /// What an architect is told of its goal: in its instructions when it is started, and as
    /// a message when the goal is set while it is at work.
    pub fn brief(&self) -> String {
        format!(
            "This feature has a goal, set by the person. Keep working until it is met, \
             without stopping to report or to ask whether to go on:\n\n{}\n\n{} You are sent \
             back at most {} times.",
            self.text,
            self.how(),
            self.limit
        )
    }

    /// The architect handed over with the goal not met, `found` being how the check went
    /// where there is one. What to send it back with, or `None` once it has been sent back
    /// as often as allowed, and the goal is given up on.
    pub fn sent_back(&mut self, found: Option<&Checked>) -> Option<String> {
        if let Some(found) = found {
            self.last = Some(format!("The check did not pass: {}.", found.ended));
        }
        if self.rounds >= self.limit {
            self.standing = Standing::GaveUp;
            return None;
        }
        self.rounds += 1;
        let round = format!("This is round {} of {}.", self.rounds, self.limit);
        let blocked = format!(
            "If you cannot go on without the person, call the {TOOL} tool with state \
             \"blocked\" and what you need from them, and end your turn."
        );
        Some(match (found, &self.check) {
            (Some(found), Some(check)) => {
                let output = ending(found.output.trim(), MOST_SHOWN);
                let printed = match output.is_empty() {
                    true => "It printed nothing.".to_owned(),
                    false => format!("What it printed ended:\n\n{output}"),
                };
                format!(
                    "{AUTOMATIC} This feature's goal is not met: its check, `{check}`, did not \
                     pass ({}). {printed}\n\nThe goal: {}\n\nGo on working until the check \
                     passes. {round} {blocked}",
                    found.ended, self.text
                )
            }
            _ => format!(
                "{AUTOMATIC} This feature's goal has not been marked as met:\n\n{}\n\nGo on \
                 working towards it. When it is met, and you have checked that it is, call \
                 the {TOOL} tool with state \"met\" and what shows it. {round} {blocked}",
                self.text
            ),
        })
    }

    /// The person said something: a goal that was waiting for them is open again.
    pub fn person_spoke(&mut self) {
        match self.standing {
            Standing::Blocked => self.standing = Standing::Open,
            Standing::GaveUp => {
                self.standing = Standing::Open;
                self.rounds = 0;
            }
            Standing::Open | Standing::Met => {}
        }
    }

    /// The feature is started afresh: so is its goal.
    pub fn started_again(&mut self) {
        self.standing = Standing::Open;
        self.rounds = 0;
        self.last = None;
    }

    /// Where it stands, in a line or two for the person.
    pub fn told(&self) -> String {
        let standing = match self.standing {
            Standing::Open => format!(
                "Not met yet, after {} of {} rounds.",
                self.rounds, self.limit
            ),
            Standing::Met => "Met.".to_owned(),
            Standing::Blocked => {
                "Waiting for you: the architect cannot go on without you.".to_owned()
            }
            Standing::GaveUp => format!(
                "Not met after {} rounds. Say something to have the agents go on.",
                self.limit
            ),
        };
        let check = match &self.check {
            Some(check) => format!(" Checked with `{check}`."),
            None => String::new(),
        };
        let last = match &self.last {
            Some(last) => format!(" {last}"),
            None => String::new(),
        };
        format!("Goal: {}\n{standing}{check}{last}", self.text)
    }
}

/// The end of `text`, at most `most` characters of it.
fn ending(text: &str, most: usize) -> &str {
    let count = text.chars().count();
    match text.char_indices().nth(count.saturating_sub(most)) {
        Some((at, _)) if count > most => &text[at..],
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal(check: Option<&str>, limit: u32) -> Goal {
        GoalDraft {
            text: "Every test passes".into(),
            check: check.map(str::to_owned),
            limit: Some(limit),
        }
        .settle()
        .unwrap()
    }

    #[test]
    fn a_message_that_begins_with_the_word_is_read_as_a_goal() {
        assert_eq!(asked("fix the /goal box"), None);
        assert_eq!(asked("/goals are nice"), None);
        assert_eq!(asked(" /goal "), Some(Asked::Show));
        assert_eq!(asked("/goal Clear"), Some(Asked::Clear));
        assert_eq!(
            asked("/goal every test passes\nand clippy is quiet\nCheck: cargo test\nrounds: 4"),
            Some(Asked::Set(GoalDraft {
                text: "every test passes\nand clippy is quiet".into(),
                check: Some("cargo test".into()),
                limit: Some(4),
            }))
        );
    }

    #[test]
    fn a_goal_reads_back_as_it_would_be_typed() {
        let goal = goal(Some("cargo test"), 4);
        assert_eq!(
            asked(&goal.typed()),
            Some(Asked::Set(GoalDraft {
                text: goal.text.clone(),
                check: goal.check.clone(),
                limit: Some(4),
            }))
        );
    }

    #[test]
    fn a_goal_needs_words_and_keeps_its_limit_within_reason() {
        assert!(GoalDraft::default().settle().is_err());
        let draft = |limit| GoalDraft {
            text: "x".into(),
            check: Some("  ".into()),
            limit,
        };
        let usual = draft(None).settle().unwrap();
        assert_eq!((usual.limit, usual.check), (USUAL_ROUNDS, None));
        assert_eq!(draft(Some(0)).settle().unwrap().limit, 1);
        assert_eq!(draft(Some(5_000)).settle().unwrap().limit, MOST_ROUNDS);
    }

    #[test]
    fn an_architect_is_sent_back_until_the_limit_and_then_left_be() {
        let mut goal = goal(None, 2);
        let first = goal.sent_back(None).unwrap();
        assert!(first.contains("round 1 of 2") && first.contains("Every test passes"));
        assert!(goal.sent_back(None).is_some());
        assert_eq!(goal.sent_back(None), None);
        assert_eq!(goal.standing, Standing::GaveUp);
        // The person saying something is a fresh start.
        goal.person_spoke();
        assert_eq!((goal.standing, goal.rounds), (Standing::Open, 0));
    }

    #[test]
    fn a_check_that_failed_is_shown_by_its_end() {
        let mut goal = goal(Some("cargo test"), 3);
        let found = Checked {
            passed: false,
            ended: "exit code 101".into(),
            output: format!("{}the end", "x".repeat(MOST_SHOWN * 2)),
        };
        let told = goal.sent_back(Some(&found)).unwrap();
        assert!(told.contains("`cargo test`") && told.contains("exit code 101"));
        assert!(told.contains("the end") && told.len() < MOST_SHOWN + 1_000);
        assert_eq!(
            goal.last.as_deref(),
            Some("The check did not pass: exit code 101.")
        );
    }

    #[test]
    fn a_blocked_goal_opens_again_when_the_person_speaks_and_keeps_its_rounds() {
        let mut goal = goal(None, 5);
        goal.sent_back(None);
        goal.standing = Standing::Blocked;
        goal.person_spoke();
        assert_eq!((goal.standing, goal.rounds), (Standing::Open, 1));
        goal.standing = Standing::Met;
        goal.person_spoke();
        assert_eq!(goal.standing, Standing::Met);
    }
}
