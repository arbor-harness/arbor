//! Features that draw on one subscription once it is nearly used up. What is left of it goes
//! to one of them, the first in the person's order on the board. The others are asked to
//! finish the step they are on and stop there, and are told to carry on once the subscription
//! has room for them again: when its limit has reset, or the feature ahead of them is done.
//!
//! Who goes first is worked out again every time the application sends out what changed, so
//! that limits read, a turn over, a run ended and a card moved to another column or provider
//! are all acted on. Once the subscription is out altogether, what a usage limit always
//! brings takes over for the features cut off by it, and one held back from it stays held
//! until the subscription has room again.

use super::setup_tools::at;
use super::{Column, NoticeLevel, RunStatus, State, Switch, now_ms};
use std::time::Duration;
use tokio::time::Instant;

/// How much of a subscription's general limit is used before it counts as nearly spent.
pub(super) const NEARLY_SPENT: f64 = 0.9;

/// How long a feature held back has not had to wait before it is told to carry on. The one
/// ahead of it is idle for a moment whenever it is between turns, or has just been told
/// something and not yet started on it, and keeps its place through that.
pub(super) const SETTLED: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(10)
};

impl State {
    /// How much of `provider`'s general limit is used, and until when in milliseconds if it
    /// says, while that is nearly spent and not yet out. `None` otherwise.
    fn nearly_spent(&self, provider: &str, now: u64) -> Option<(f64, Option<u64>)> {
        if self.full_until(provider, now).is_some() {
            return None;
        }
        let usage = self.usage.iter().find(|known| known.provider == provider)?;
        usage
            .rate_limit
            .windows
            .iter()
            // The windows `full_until` goes by: a limit on one model leaves the rest with room.
            .filter(|window| {
                window.group.is_none()
                    && window.label.is_none()
                    && window.name != "seven_day_overage_included"
            })
            .filter_map(|window| {
                let used = window
                    .utilization
                    .filter(|used| (NEARLY_SPENT..0.999).contains(used))?;
                let until = window
                    .resets_at
                    .map(|at| (at.max(0) as u64).saturating_mul(1000));
                until
                    .is_none_or(|until| until > now)
                    .then_some((used, until))
            })
            .max_by(|one, other| one.0.total_cmp(&other.0))
    }

    /// The features drawing on `provider`, in the person's order on the board: those in
    /// progress whose agents have something under way on it, and those already held back from it.
    fn sharing(&self, provider: &str) -> Vec<u64> {
        self.board
            .cards
            .iter()
            .filter(|card| {
                card.is_feature() && card.archived.is_none() && card.column == Column::InProgress
            })
            .filter(|card| {
                self.runs.get(&card.id).is_some_and(|tracked| {
                    tracked.run.is_live()
                        && tracked.provider == provider
                        // Waiting on a worker, an approval or a goal's check is still at work:
                        // one that only paused between turns keeps its place.
                        && (!tracked.quiet() || tracked.held_back.as_deref() == Some(provider))
                })
            })
            .map(|card| card.id)
            .collect()
    }

    /// Work out again who goes first on every nearly spent subscription: let go of the
    /// features that no longer have to wait, and hold back those that now do.
    pub(super) fn share_limits(&mut self) {
        let now = now_ms();
        let held: Vec<(u64, String)> = self
            .runs
            .iter()
            .filter_map(|(id, tracked)| tracked.held_back.clone().map(|from| (*id, from)))
            .collect();
        for (id, provider) in held {
            // Still out altogether, it is held until the limit has reset.
            let waits = self.full_until(&provider, now).is_some()
                || (self.nearly_spent(&provider, now).is_some() && {
                    let sharing = self.sharing(&provider);
                    sharing.contains(&id) && sharing[0] != id
                });
            let stays = self.board.card(id).is_some_and(|card| {
                card.column == Column::InProgress && card.team.provider == provider
            });
            let label = self.label_of(&provider);
            let Some(tracked) = self.runs.get_mut(&id) else {
                continue;
            };
            // Moved elsewhere by the person, or to another provider: it is no longer waiting
            // on this one, and is not told anything of it.
            if !stays || tracked.switch != Switch::No || !tracked.run.is_live() {
                tracked.held_back = None;
                tracked.free_since = None;
                tracked.dirty = true;
                continue;
            }
            if waits {
                tracked.free_since = None;
                continue;
            }
            if tracked
                .free_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                < SETTLED
            {
                continue;
            }
            tracked.held_back = None;
            tracked.free_since = None;
            tracked.dirty = true;
            tracked.run.remind(
                &carry_on(&label),
                &format!("Arbor told the architect to carry on, now that {label} has room for it."),
            );
        }

        let providers: Vec<String> = self.usage.iter().map(|u| u.provider.clone()).collect();
        for provider in providers {
            let Some((used, until)) = self.nearly_spent(&provider, now) else {
                continue;
            };
            let sharing = self.sharing(&provider);
            let Some((&first, rest)) = sharing.split_first() else {
                continue;
            };
            let newly: Vec<u64> = rest
                .iter()
                .copied()
                .filter(|id| {
                    self.runs.get(id).is_some_and(|tracked| {
                        tracked.held_back.is_none() && tracked.run.status == RunStatus::Working
                    })
                })
                .collect();
            if newly.is_empty() {
                continue;
            }
            let title = |id: u64| {
                self.board
                    .card(id)
                    .map(|card| format!("\"{}\"", card.title))
                    .unwrap_or_default()
            };
            let label = self.label_of(&provider);
            let percent = (used * 100.0).floor();
            let when = until.map_or_else(|| "it resets".to_owned(), at);
            let ahead = title(first);
            let told = format!(
                "[Sent automatically by Arbor, not typed by the person.] The {label} \
                 subscription you run on is {percent}% used until {when}, and {} features are \
                 drawing on it. The person's order on the board puts {ahead} first, so what is \
                 left of it goes to that feature. Finish the step you are on, commit it, and \
                 note where the work stands with note_progress. Then stop there, without \
                 starting new helpers. Arbor will tell you to carry on when the limit has reset \
                 or that feature has finished.",
                sharing.len()
            );
            let paused: Vec<String> = newly.iter().map(|&id| title(id)).collect();
            for id in newly {
                if let Some(tracked) = self.runs.get_mut(&id) {
                    tracked.held_back = Some(provider.clone());
                    tracked.dirty = true;
                    tracked.run.remind(
                        &told,
                        &format!(
                            "Arbor asked the architect to stop after the step it is on while \
                             {label} is nearly spent, so that {ahead} goes first."
                        ),
                    );
                }
            }
            let them = in_a_list(&paused);
            let are = if paused.len() == 1 {
                "it is"
            } else {
                "they are"
            };
            self.notify(
                NoticeLevel::Info,
                &format!(
                    "{label} is {percent}% used until {when}, and {} features are drawing on \
                     it. Arbor asked {them} to stop after the step {are} on, so that what is \
                     left goes to {ahead}, which is first of them on the board. Moving a card \
                     up the In progress column changes which goes first. Arbor will tell the \
                     others when to carry on.",
                    sharing.len()
                ),
            );
        }
    }

    /// Why a feature held back from its nearly spent subscription is not to start a helper
    /// now. `None` if it is not held back.
    pub(super) fn held_back(&self, card: u64) -> Option<String> {
        let provider = self.runs.get(&card)?.held_back.as_deref()?;
        Some(format!(
            "{} is nearly spent, and what is left of it goes to a feature ahead of this one on \
             the board, so start no new helpers now. Arbor will tell you when to carry on.",
            self.label_of(provider)
        ))
    }
}

/// What an architect held back from `label` is told once it has room for it again.
fn carry_on(label: &str) -> String {
    format!(
        "[Sent automatically by Arbor, not typed by the person.] {label} has room for you \
         again. Carry on from where you stopped: look at the state of the files and your \
         progress note first, and do not start the work over."
    )
}

/// Names as said in a sentence: "a", "a and b", "a, b and c".
fn in_a_list(names: &[String]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    }
}
