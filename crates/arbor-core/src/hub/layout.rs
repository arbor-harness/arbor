//! An architect that was left to decide what help its feature needs laying the rest of the
//! work out for itself, in the middle of its conversation: a team and the stages it works in,
//! as one of the person's workflows has them or of its own design.
//!
//! Nothing here starts anything or keeps a team to its stages. The team is saved on the
//! feature's card, as one the person chose would be, and the agents are started again for it
//! the way they are for a change of model: once none of them is in the middle of anything,
//! in the conversation they had. The tree, the stages and what holds a team to them are what
//! any team has. The layout is that feature's alone, and no workflow is kept of it.

use serde_json::Value;

use super::setup_tools::stages_in;
use super::{Caller, NodeState, NoticeLevel, State, Switch};
use crate::board::TeamDesign;
use crate::tools::ToolReply;

/// The tool an architect with no team lays the work out with.
pub(super) const TOOL: &str = crate::outside::LAY_OUT;

/// What an architect whose layout was refused is told after the reason.
const CARRY_ON: &str = "Nothing was changed. Carry on with the work as you were: put the \
    layout right and call again only if the work still needs one.";

/// What an architect is told once its agents are back as the team it laid out. `of_the_team`
/// is what its instructions would say of that team, for a CLI that does not brief a
/// conversation again when it is picked up: there it has to be said here.
pub(super) fn handover(of_the_team: Option<&str>) -> String {
    let brief = match of_the_team.map(str::trim).filter(|brief| !brief.is_empty()) {
        Some(brief) => format!(
            "This is what your instructions say of it. It takes the place of what you were \
             told at the start of this conversation about bringing in help on your own:\n\n\
             {brief}\n\n"
        ),
        None => "Your instructions now describe that team and its stages, in place of what \
                 they said about bringing in help on your own. "
            .to_owned(),
    };
    format!(
        "[Sent automatically by Arbor, not typed by the person.] The work is laid out as you \
         asked: your agents were started again as the team you set, and this is still the \
         same conversation. {brief}Carry on with the work under it now, from its first stage. \
         Do not do again what you have already done or found out."
    )
}

/// What `found` adds to the standing instructions of a worker of a team its architect laid
/// out: what the architect knew by then, so that the worker does not find it out again.
pub(super) fn for_a_worker(found: &str) -> String {
    format!(
        "What the architect had found out before it brought you in. Work from it, and do not \
         look it up again:\n{}",
        found.trim()
    )
}

/// A team in a few words, for the person: its stages in order, or failing those its workers.
fn in_a_line(team: &TeamDesign) -> String {
    let names = |names: Vec<&str>, between: &str| {
        names
            .into_iter()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(between)
    };
    match team.stages.is_empty() {
        false => format!(
            "in the stages {}",
            names(
                team.stages
                    .iter()
                    .map(|stage| stage.name.as_str())
                    .collect(),
                " → "
            )
        ),
        true => format!(
            "for the workers {}",
            names(
                team.workers
                    .iter()
                    .map(|worker| worker.name.as_str())
                    .collect(),
                ", "
            )
        ),
    }
}

impl State {
    /// Answer an architect that asks to lay its own feature's work out.
    pub(super) fn lay_out(&mut self, caller: Caller, arguments: &Value) -> ToolReply {
        match self.laid_out(caller, arguments) {
            Ok(said) => ToolReply::ok(said),
            Err(why) => ToolReply::error(format!("{why} {CARRY_ON}")),
        }
    }

    fn laid_out(&mut self, caller: Caller, arguments: &Value) -> Result<String, String> {
        let text = |name: &str| arguments[name].as_str().map(str::trim).unwrap_or_default();
        let card = self
            .board
            .card(caller.card)
            .filter(|card| caller.may_ask && !card.chat);
        let Some(card) = card else {
            return Err("Only the architect of a feature lays its work out.".to_owned());
        };
        // One whose team the person set, or that has laid the work out once already.
        let has = self.staffed(card).team;
        if !caller.lays_out || !has.workers.is_empty() || !has.stages.is_empty() {
            return Err(
                "This feature has a team already, so its work is laid out: lead that team."
                    .to_owned(),
            );
        }
        let running = self
            .runs
            .get(&caller.card)
            .filter(|tracked| tracked.generation == caller.generation && tracked.run.is_live());
        let Some(tracked) = running else {
            return Err("These agents are no longer the feature's.".to_owned());
        };
        if card.session.is_none() {
            return Err(
                "This conversation cannot be picked up again yet, which laying the work out \
                 needs."
                    .to_owned(),
            );
        }
        // Starting the agents again would take a helper down in the middle of its task.
        let helping = !tracked.outside.is_empty()
            || tracked
                .run
                .tree
                .nodes()
                .iter()
                .any(|node| node.parent.is_some() && node.state == NodeState::Working);
        if helping {
            return Err(
                "A helper of yours is still at work, and starting your agents again as a team \
                 would stop it. Wait for its report first."
                    .to_owned(),
            );
        }
        let why = text("why");
        if why.is_empty() {
            return Err(
                "Say in \"why\", in a sentence, why this work needs laying out.".to_owned(),
            );
        }

        let own = !arguments["workers"].is_null() || !arguments["stages"].is_null();
        let (team, by) = match text("workflow") {
            "" => {
                let mut team = TeamDesign {
                    workers: self.workers_in(&arguments["workers"])?.unwrap_or_default(),
                    stages: stages_in(&arguments["stages"], &[])?.unwrap_or_default(),
                    // It has chosen, and is not asked to choose a workflow after this.
                    choose_workflow: false,
                    ..card.team.clone()
                };
                self.settle_stage_names(&mut team);
                if team.workers.is_empty() {
                    return Err(
                        "A layout needs workers: give \"workers\", and \"stages\" for the \
                         order they work in, or name one of the person's workflows in \
                         \"workflow\"."
                            .to_owned(),
                    );
                }
                (team, "itself".to_owned())
            }
            _ if own => {
                return Err(
                    "Give either \"workflow\" or workers and stages of your own, not both."
                        .to_owned(),
                );
            }
            _ => {
                let workflow = self.workflow_named(&arguments["workflow"])?;
                let same = self.same_kind(&workflow.team.provider, &card.team.provider);
                (
                    workflow.team_for(&card.team, same),
                    format!("by your workflow \"{}\"", workflow.name),
                )
            }
        };
        if let Some(problem) = team.problem(&self.board.agents) {
            return Err(format!("That layout cannot be used. {problem}"));
        }
        // What starting it would refuse, found out before anything is stopped.
        let staffed = crate::library::staffed(&team, &self.board.agents);
        if staffed.workers.is_empty() {
            return Err("That layout has no workers, so there is nothing to lay out.".to_owned());
        }
        for worker in staffed
            .workers
            .iter()
            .filter(|worker| staffed.outside(worker))
        {
            let on = worker.runs_on.as_deref().unwrap_or_default().trim();
            let there = match on == crate::local::PROVIDER {
                true => self.local_named(worker.model.as_deref()).is_some(),
                false => self.provider(on).is_some(),
            };
            if !there {
                return Err(format!(
                    "That layout cannot be used. Its worker \"{}\" is set to run on \"{on}\", \
                     which is not there to run it.",
                    worker.name
                ));
            }
        }
        let notes = self.team_notes(&team);
        let found = Some(text("learned").to_owned()).filter(|found| !found.is_empty());
        let line = in_a_line(&staffed);

        let id = caller.card;
        if let Some(saved) = self.board.card_mut(id) {
            saved.team = team;
            saved.found = found;
            self.board_dirty = true;
        }
        let Some(tracked) = self.runs.get_mut(&id) else {
            return Err("These agents are no longer the feature's.".to_owned());
        };
        tracked.dirty = true;
        tracked.laid_out = true;
        tracked.run.notice(
            NoticeLevel::Info,
            &format!(
                "The architect laid the rest of the work out {by}, {line}. Its reason: {why} \
                 The agents are started again as that team as soon as none of them is in the \
                 middle of anything. The conversation is kept."
            ),
        );
        if tracked.switch == Switch::No {
            tracked.switch = Switch::Pending;
            tracked.quiet_since = None;
        }
        self.keep_card(id);

        let mut said = format!(
            "The work is laid out {line}. Arbor starts your agents again as that team once \
             nothing is under way, in this same conversation, so end your turn now: say in a \
             line that the work is laid out, and call no more tools. You are told when the \
             team is there, and carry on from that."
        );
        for note in notes {
            said.push_str(&format!("\n\nNote: {note}"));
        }
        if staffed.workers.len() > 5 {
            said.push_str(
                "\n\nNote: larger teams leave more of their workers idle and lose more between \
                 handoffs. Give every worker a named piece of the work, or lay out fewer.",
            );
        }
        Ok(said)
    }
}
