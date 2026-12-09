//! Goals as the running application keeps them: see [`crate::goal`].
//!
//! A feature's goal is looked at each time its architect hands over. While it is open the work
//! does not go to the person: the architect is sent back to it, after the goal's check has
//! been run where it has one.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;

use super::{Message, State, Switch, handed_over};
use crate::board::Column;
use crate::event::NoticeLevel;
use crate::goal::{self, Asked, Checked, Goal, GoalDraft, Standing};
use crate::tools::ToolReply;

/// How long a goal's check may run before it is taken to have failed.
const CHECK_MAY_TAKE: Duration = Duration::from_secs(15 * 60);

/// What a run's architect is waiting on for its goal, in which time the work is not handed
/// over. Over once the architect begins a turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum GoalWait {
    #[default]
    No,
    /// The goal's check is running: the one started as this number.
    Checking(u64),
    /// The architect was sent back, and has not taken it up so far.
    Told,
}

impl State {
    /// Set the goal of the feature `id`, or with `None` take it away, and tell its agents if
    /// they are running: they take it up at once, or as soon as their turn ends.
    pub(super) fn set_goal(&mut self, id: u64, draft: Option<GoalDraft>) -> Result<(), String> {
        let goal = draft.map(GoalDraft::settle).transpose()?;
        let Some(card) = self.board.card_mut(id) else {
            return Err("That feature no longer exists.".to_owned());
        };
        if !card.is_feature() {
            return Err("Only a feature on the board can be given a goal.".to_owned());
        }
        if goal.is_none() && card.goal.is_none() {
            return Err("This feature has no goal.".to_owned());
        }
        // Said to the agents as the person would type it, so the conversation shows it so.
        let (shown, told) = match &goal {
            Some(goal) => (
                goal.typed(),
                format!(
                    "The person has set a goal for this feature, in place of any it had. {}",
                    goal.brief()
                ),
            ),
            None => (
                "/goal clear".to_owned(),
                "The person has taken this feature's goal away. Finish what you are on and \
                 report as you otherwise would."
                    .to_owned(),
            ),
        };
        card.goal = goal;
        self.board_dirty = true;
        let sent = self.runs.get_mut(&id).is_some_and(|tracked| {
            tracked.dirty = true;
            tracked.quiet_since = None;
            // A check still running was of the goal as it was.
            tracked.goal_wait = GoalWait::No;
            if tracked.switch == Switch::Stopping {
                // On its way out to be started again: the one that takes its place has the
                // goal in its instructions, and is given this first thing.
                tracked.held.push((shown.clone(), Vec::new()));
                return true;
            }
            tracked.run.send_as(&shown, &told)
        });
        if sent {
            self.keep_card(id);
            if self.board.card(id).is_some_and(|card| card.goal.is_some()) {
                self.back_in_progress(id);
            }
        }
        Ok(())
    }

    /// The person sent `text` to the feature `id`. Whether it was a `/goal` command, which is
    /// then dealt with here and not sent on as a message.
    pub(super) fn goal_asked(&mut self, id: u64, text: &str) -> bool {
        let Some(asked) = goal::asked(text) else {
            return false;
        };
        let outcome = match asked {
            Asked::Show => Err(
                match self.board.card(id).and_then(|card| card.goal.as_ref()) {
                    Some(goal) => goal.told(),
                    None => "This feature has no goal. Type /goal and what is to be reached to \
                         set one. A line that begins with \"check:\" gives a command that \
                         passes once it is met."
                        .to_owned(),
                },
            ),
            Asked::Clear => self.set_goal(id, None),
            Asked::Set(draft) => self.set_goal(id, Some(draft)),
        };
        match outcome {
            // Set where no agents are running: there is no conversation to show it in.
            Ok(())
                if !self
                    .runs
                    .get(&id)
                    .is_some_and(|tracked| tracked.run.is_live()) =>
            {
                self.notify(
                    NoticeLevel::Info,
                    "Done. This feature's agents are told of it when they are started.",
                );
            }
            Ok(()) => {}
            Err(said) => self.say_in(id, NoticeLevel::Info, &said),
        }
        true
    }

    /// Say something in the conversation of `id`, or as a notice if it has none.
    fn say_in(&mut self, id: u64, level: NoticeLevel, text: &str) {
        match self.runs.get_mut(&id) {
            Some(tracked) => {
                tracked.run.notice(level, text);
                tracked.dirty = true;
            }
            None => self.notify(level, text),
        }
    }

    /// The person said something to the feature `id`: a goal waiting for them is open again.
    pub(super) fn goal_person_spoke(&mut self, id: u64) {
        if let Some(goal) = self.board.card_mut(id).and_then(|card| card.goal.as_mut()) {
            let was = goal.standing;
            goal.person_spoke();
            self.board_dirty |= was != goal.standing;
        }
        // What they said is taken up next, whatever a check still running comes to.
        if let Some(tracked) = self.runs.get_mut(&id) {
            tracked.goal_wait = GoalWait::No;
        }
    }

    /// The person interrupted the agents of `id`. A check of its goal that is running no
    /// longer sends them back to work: what they handed over goes to the person.
    pub(super) fn goal_interrupted(&mut self, id: u64) {
        let Some(tracked) = self.runs.get_mut(&id) else {
            return;
        };
        if !matches!(tracked.goal_wait, GoalWait::Checking(_)) {
            return;
        }
        tracked.goal_wait = GoalWait::No;
        tracked.dirty = true;
        tracked.run.notice(
            NoticeLevel::Info,
            "The goal's check was called off. Say something to have the agents go on.",
        );
        if handed_over(&tracked.run)
            && self
                .board
                .card(id)
                .is_some_and(|card| card.column == Column::InProgress)
        {
            self.board.move_card(id, Column::Review, None);
            self.board_dirty = true;
        }
    }

    /// The architect of `id` has handed over. Whether the work may go to the person, which it
    /// may not while the feature has a goal that is open.
    pub(super) fn goal_gate(&mut self, id: u64) -> bool {
        let Some(goal) = self.board.card(id).and_then(|card| card.goal.as_ref()) else {
            return true;
        };
        if !goal.is_open() {
            return true;
        }
        let check = goal.check.clone();
        let Some(tracked) = self.runs.get_mut(&id) else {
            return true;
        };
        if tracked.goal_wait != GoalWait::No {
            return false;
        }
        let Some(check) = check else {
            return self.send_back(id, None);
        };
        self.goal_checks += 1;
        let (serial, generation) = (self.goal_checks, tracked.generation);
        tracked.goal_wait = GoalWait::Checking(serial);
        tracked.run.notice(
            NoticeLevel::Info,
            &format!("Arbor is checking the goal with `{check}`."),
        );
        let place = PathBuf::from(
            self.board
                .card(id)
                .map(|card| card.place())
                .unwrap_or_default(),
        );
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let found = run_check(&check, &place).await;
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::GoalChecked {
                    card: id,
                    generation,
                    serial,
                    found,
                });
            }
        });
        false
    }

    /// Send the architect of `id` back to its goal. Returns whether the work goes to the
    /// person instead: it has been sent back as often as allowed, or is not there to be told.
    fn send_back(&mut self, id: u64, found: Option<&Checked>) -> bool {
        let Some(goal) = self.board.card_mut(id).and_then(|card| card.goal.as_mut()) else {
            return true;
        };
        self.board_dirty = true;
        let told = goal.sent_back(found);
        let (rounds, limit) = (goal.rounds, goal.limit);
        let Some(tracked) = self.runs.get_mut(&id) else {
            return true;
        };
        tracked.dirty = true;
        let Some(told) = told else {
            tracked.run.notice(
                NoticeLevel::Warn,
                &format!(
                    "The goal was not met after {limit} rounds, so the agents were left to \
                     stop. Say something to have them go on."
                ),
            );
            return true;
        };
        let shown = format!(
            "The goal is not met: Arbor sent the architect back to it (round {rounds} of {limit})."
        );
        if !tracked.run.remind(&told, &shown) {
            return true;
        }
        tracked.goal_wait = GoalWait::Told;
        false
    }

    /// The check of a goal has run.
    pub(super) fn goal_checked(&mut self, id: u64, generation: u64, serial: u64, found: Checked) {
        let Some(tracked) = self.runs.get_mut(&id) else {
            return;
        };
        // The agents were started again, set to work again or given another goal meanwhile.
        if tracked.generation != generation || tracked.goal_wait != GoalWait::Checking(serial) {
            return;
        }
        tracked.goal_wait = GoalWait::No;
        tracked.dirty = true;
        let Some(goal) = self.board.card_mut(id).and_then(|card| card.goal.as_mut()) else {
            return;
        };
        let to_the_person = if found.passed {
            goal.standing = Standing::Met;
            goal.last = Some("Its check passed.".to_owned());
            self.board_dirty = true;
            tracked
                .run
                .notice(NoticeLevel::Info, "The goal is met: its check passed.");
            true
        } else {
            self.send_back(id, Some(&found))
        };
        self.keep_card(id);
        let idle = self
            .runs
            .get(&id)
            .is_some_and(|tracked| handed_over(&tracked.run));
        if to_the_person
            && idle
            && self
                .board
                .card(id)
                .is_some_and(|card| card.column == Column::InProgress)
        {
            self.board.move_card(id, Column::Review, None);
            self.board_dirty = true;
        }
    }

    /// An architect says where its feature's goal stands.
    pub(super) fn goal_status(&mut self, id: u64, arguments: &Value) -> ToolReply {
        let text = |name: &str| arguments[name].as_str().map(str::trim).unwrap_or_default();
        let (state, why) = (text("state"), text("why"));
        let Some(goal) = self.board.card_mut(id).and_then(|card| card.goal.as_mut()) else {
            return ToolReply::error("This feature has no goal.");
        };
        if why.is_empty() {
            return ToolReply::error(
                "Say why: what shows the goal is met, or what you need from the person.",
            );
        }
        let (standing, shown, reply) = match (state, &goal.check) {
            ("met", Some(check)) => {
                return ToolReply::ok(format!(
                    "Arbor checks this goal itself, by running `{check}` when you end your \
                     turn. End your turn once that passes."
                ));
            }
            ("met", None) => (
                Standing::Met,
                format!("The architect says the goal is met: {why}"),
                "Noted. Report to the person and end your turn.",
            ),
            ("blocked", _) => (
                Standing::Blocked,
                format!("The architect cannot go on with the goal without you: {why}"),
                "Noted. Say what you need from the person in your report and end your turn. \
                 The goal is taken up again when they answer.",
            ),
            _ => return ToolReply::error("The state is either \"met\" or \"blocked\"."),
        };
        goal.standing = standing;
        goal.last = Some(why.to_owned());
        self.board_dirty = true;
        self.say_in(id, NoticeLevel::Info, &shown);
        ToolReply::ok(reply)
    }
}

/// What a goal says of itself to a tool that reads a feature.
pub(super) fn listed(goal: &Goal) -> Value {
    serde_json::json!({
        "goal": goal.text,
        "standing": goal.standing,
        "rounds": goal.rounds,
        "limit": goal.limit,
        "last": goal.last,
    })
}

/// Run a goal's check in `place`, as a shell would.
async fn run_check(check: &str, place: &std::path::Path) -> Checked {
    let failed = |ended: String| Checked {
        passed: false,
        ended,
        output: String::new(),
    };
    let child = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(check)
        .current_dir(place)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        // At the head of a group of its own, so that what it started can be stopped with it.
        .process_group(0)
        .spawn();
    let child = match child {
        Ok(child) => child,
        Err(why) => return failed(format!("it could not be run: {why}")),
    };
    let pid = child.id();
    match tokio::time::timeout(CHECK_MAY_TAKE, child.wait_with_output()).await {
        Err(_) => {
            if let Some(pid) = pid {
                crate::process::kill_group(pid);
            }
            failed("it ran for more than 15 minutes and was stopped".to_owned())
        }
        Ok(Err(why)) => failed(format!("it could not be run: {why}")),
        Ok(Ok(output)) => Checked {
            passed: output.status.success(),
            ended: match output.status.code() {
                Some(code) => format!("exit code {code}"),
                None => "it was stopped by a signal".to_owned(),
            },
            output: format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout).trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .trim()
            .to_owned(),
        },
    }
}
