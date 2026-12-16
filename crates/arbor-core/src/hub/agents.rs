//! The library of agents as the running application has it: saving and removing them, and
//! staffing a feature's team from the ones it uses.

use super::{Card, State, layout};
use crate::library::{self, AgentDraft, LibraryAgent};

/// What a worker of a feature is told of `brief`, the feature's brief: so that it has the
/// person's own words, and not only the architect's account of them.
pub(super) fn asked_for(brief: &str) -> String {
    format!(
        "What the person asked for, in their own words. The work is judged against this, so \
         keep to it:\n{}",
        brief.trim()
    )
}

impl State {
    /// `card` with the team it is started with: its own workers, and the agents it uses from
    /// the library as they stand there now.
    pub(super) fn staffed(&self, card: &Card) -> Card {
        let mut team = library::staffed(&card.team, &self.board.agents);
        // Laid out by its architect: each worker starts from what the architect knew by then.
        if let Some(found) = card
            .found
            .as_deref()
            .filter(|found| !found.trim().is_empty())
        {
            let found = layout::for_a_worker(found);
            for worker in &mut team.workers {
                worker.instructions = format!("{}\n\n{found}", worker.instructions.trim())
                    .trim()
                    .to_owned();
            }
        }
        let brief = card.brief();
        if card.is_feature() && !brief.is_empty() {
            let asked = asked_for(&brief);
            for worker in &mut team.workers {
                worker.instructions = format!("{}\n\n{asked}", worker.instructions.trim())
                    .trim()
                    .to_owned();
            }
        }
        Card {
            team,
            ..card.clone()
        }
    }

    /// Put an agent in the library, or with `id` change the one there is, and return its id.
    /// Says why not if it cannot be saved as it is.
    pub(super) fn save_agent(&mut self, id: Option<u64>, draft: AgentDraft) -> Result<u64, String> {
        if let Some(id) = id
            && self.board.agent(id).is_none()
        {
            return Err("That agent is no longer in the library.".to_owned());
        }
        let taken: Vec<String> = self
            .board
            .agents
            .iter()
            .filter(|other| Some(other.id) != id)
            .map(|other| other.name.to_lowercase())
            .collect();
        if let Some(problem) = draft.problem(&taken) {
            return Err(problem);
        }
        let wanted = draft.provider.as_deref().map(str::trim).unwrap_or_default();
        if wanted == crate::local::PROVIDER {
            // On a model of the person's own computer, which has to be one that is set up.
            let model = draft
                .model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty());
            let known =
                model.is_some_and(|model| self.board.local.iter().any(|local| local.name == model));
            if !known {
                return Err(match model {
                    Some(model) => format!(
                        "It is set to run on the local model \"{model}\", which is not set up."
                    ),
                    None => "Choose which local model it runs on.".to_owned(),
                });
            }
        } else if !wanted.is_empty() && self.provider(wanted).is_none() {
            return Err(format!(
                "It is set to run on \"{wanted}\", which this copy of Arbor does not have."
            ));
        }
        let id = id.unwrap_or_else(|| self.board.new_agent_id());
        let maker = self.board.agent(id).and_then(|was| was.maker);
        self.board.save_agent(LibraryAgent {
            maker,
            ..draft.settle(id)
        });
        // The library is kept with the board, and a stage that named the agent follows a new
        // name, so the cards may have changed with it.
        self.board_dirty = true;
        self.agents_dirty = true;
        Ok(id)
    }

    pub(super) fn delete_agent(&mut self, id: u64) {
        if self.board.remove_agent(id) {
            // The schedules that ran it went with it, and so do the runs under way.
            self.forget_schedules_gone();
            self.forget_watches_gone();
            self.board_dirty = true;
            self.agents_dirty = true;
        }
    }
}
