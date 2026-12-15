//! Workflows as the running application has them: saving and removing them, and having a
//! feature's architect choose one before the feature starts. See [`crate::workflow`].

use std::time::Duration;

use tokio::sync::oneshot;

use super::{Change, Message, NoticeLevel, State, answer_once};
use crate::agent::{AgentSpec, PermissionMode};
use crate::workflow::{self, Choice, Workflow, WorkflowDraft};

/// How long an architect may take to choose. It has only to read a few lines and answer.
const CHOICE_DEADLINE: Duration = Duration::from_secs(180);

/// An architect at choosing the workflow of a feature that is about to start.
pub(super) struct Choosing {
    /// Tells its answer from that of an earlier asking for the same feature.
    token: u64,
    /// Dropping it calls the architect off.
    _call_off: oneshot::Sender<()>,
}

impl State {
    /// Keep a workflow, or with `id` change the one there is, and return its id. Says why not
    /// if it cannot be saved as it is.
    pub(super) fn save_workflow(
        &mut self,
        id: Option<u64>,
        draft: WorkflowDraft,
    ) -> Result<u64, String> {
        if let Some(id) = id
            && self.board.workflow(id).is_none()
        {
            return Err("That workflow is no longer there.".to_owned());
        }
        let taken: Vec<String> = self
            .board
            .workflows
            .iter()
            .filter(|other| Some(other.id) != id)
            .map(|other| other.name.to_lowercase())
            .collect();
        if let Some(problem) = draft.problem(&taken, &self.board.agents) {
            return Err(problem);
        }
        let id = id.unwrap_or_else(|| self.board.new_workflow_id());
        let maker = self.board.workflow(id).and_then(|was| was.maker);
        self.board.save_workflow(Workflow {
            maker,
            ..draft.settle(id)
        });
        self.board_dirty = true;
        self.workflows_dirty = true;
        Ok(id)
    }

    pub(super) fn delete_workflow(&mut self, id: u64) {
        if self.board.remove_workflow(id) {
            // The features laid out by it no longer say so, and the schedules that ran it
            // went with it: a team of theirs at work is stopped.
            self.forget_schedules_gone();
            self.forget_watches_gone();
            self.board_dirty = true;
            self.workflows_dirty = true;
        }
    }

    /// Whether two providers are accounts of the same CLI, so that a model's name means the
    /// same to both.
    pub(super) fn same_kind(&self, one: &str, other: &str) -> bool {
        match (self.provider(one), self.provider(other)) {
            (Some(one), Some(other)) => one.kind() == other.kind(),
            _ => one == other,
        }
    }

    /// Start a card's agents on its brief. Where its architect is to choose a workflow first,
    /// that is what begins, and the agents start once it has: `Ok(true)` then.
    pub(super) fn begin(&mut self, id: u64) -> Result<bool, String> {
        let Some(card) = self.board.card(id).cloned() else {
            return Err("That feature no longer exists.".to_owned());
        };
        if self.choosing.contains_key(&id) {
            return Err(format!(
                "\"{}\" is about to start: its architect is choosing a workflow.",
                card.title
            ));
        }
        let live = self.runs.get(&id).is_some_and(|t| t.run.is_live());
        let folder = std::path::Path::new(card.place()).is_dir();
        let provider = match self.provider(&card.team.provider) {
            Some(provider)
                if card.team.choose_workflow
                    && !self.board.workflows.is_empty()
                    && !live
                    && folder =>
            {
                provider
            }
            // Nothing to choose, or nothing that could start: starting says which.
            _ => return self.launch(id, false).map(|()| false),
        };

        // The architect as the feature will start it, except that it can change nothing and
        // its conversation is not kept: the feature's own begins once it has chosen.
        let mut spec = AgentSpec::new(card.place());
        let wanted = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
        spec.model = wanted(&card.team.architect_model);
        spec.effort = wanted(&card.team.architect_effort);
        spec.permission_mode = PermissionMode::Plan;
        spec.ephemeral = true;

        let workflows = self.board.workflows.clone();
        let prompt = workflow::prompt(&card.brief(), &workflows, &self.board.agents);
        self.next_choice += 1;
        let token = self.next_choice;
        let (call_off, called_off) = oneshot::channel();
        self.choosing.insert(
            id,
            Choosing {
                token,
                _call_off: call_off,
            },
        );
        self.choosing_dirty = true;
        // It is under way from here, as far as the board is concerned.
        self.back_in_progress(id);
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let called_off = async {
                let _ = called_off.await;
            };
            let said = answer_once(provider, spec, prompt, CHOICE_DEADLINE, called_off).await;
            // Called off: nobody is waiting for it.
            let Some(said) = said else { return };
            let outcome = said.and_then(|said| workflow::read(&said, &workflows));
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::WorkflowChosen {
                    card: id,
                    token,
                    outcome,
                });
            }
        });
        Ok(true)
    }

    /// The architect of `card` has chosen its workflow, or failed to. Either way the feature
    /// starts: laid out by the one it chose, or left to it as it would have been without any.
    pub(super) fn workflow_chosen(
        &mut self,
        card: u64,
        token: u64,
        outcome: Result<Choice, String>,
    ) {
        // Unless it was called off, or asked again, while this was on its way.
        if self.choosing.get(&card).is_none_or(|at| at.token != token) {
            return;
        }
        self.choosing.remove(&card);
        self.choosing_dirty = true;
        let Some(team) = self.board.card(card).map(|card| card.team.clone()) else {
            return;
        };
        let why = |reasoning: &str| match reasoning.trim() {
            "" => String::new(),
            reasoning => format!(" {reasoning}"),
        };
        // The team it starts with, where that is another than it had, and what to say of it.
        let (laid_out, level, said) = match outcome {
            Ok(Choice {
                workflow: Some(chosen),
                reasoning,
            }) => match self.board.workflow(chosen).cloned() {
                Some(workflow) => {
                    let same = self.same_kind(&workflow.team.provider, &team.provider);
                    let given = workflow.team_for(&team, same);
                    match given.problem(&self.board.agents) {
                        None => (
                            Some(given),
                            NoticeLevel::Info,
                            format!(
                                "The architect chose your workflow \"{}\" for this feature.{}",
                                workflow.name,
                                why(&reasoning)
                            ),
                        ),
                        Some(problem) => (
                            None,
                            NoticeLevel::Warn,
                            format!(
                                "The architect chose your workflow \"{}\", which cannot be \
                                 used for this feature. {problem} It decides for itself what \
                                 help to bring in instead.",
                                workflow.name
                            ),
                        ),
                    }
                }
                None => (
                    None,
                    NoticeLevel::Warn,
                    "The workflow the architect chose was deleted while it was choosing. It \
                     decides for itself what help to bring in instead."
                        .to_owned(),
                ),
            },
            Ok(Choice {
                workflow: None,
                reasoning,
            }) => (
                // It was asked and has answered: starting again does not ask again.
                Some(crate::board::TeamDesign {
                    choose_workflow: false,
                    ..team
                }),
                NoticeLevel::Info,
                format!(
                    "The architect chose none of your workflows for this feature, and decides \
                     for itself what help to bring in.{}",
                    why(&reasoning)
                ),
            ),
            Err(problem) => (
                None,
                NoticeLevel::Warn,
                format!(
                    "The architect could not choose a workflow: {problem}. This time it decides \
                     for itself what help to bring in."
                ),
            ),
        };
        if let (Some(team), Some(saved)) = (laid_out, self.board.card_mut(card)) {
            saved.team = team;
            self.board_dirty = true;
        }
        // Said in the feature's own terminal, where it stays to be read.
        self.launch_notes.insert(card, vec![(level, said)]);
        if let Err(problem) = self.launch(card, false) {
            self.launch_notes.remove(&card);
            self.notify(NoticeLevel::Error, &problem);
        }
    }

    /// Stop waiting for the architect of `card` to choose a workflow, if it is at that.
    pub(super) fn call_off_choice(&mut self, card: u64) {
        if self.choosing.remove(&card).is_some() {
            self.choosing_dirty = true;
        }
    }

    /// The cards whose architects are choosing a workflow, in order.
    pub(super) fn choosing_cards(&self) -> Vec<u64> {
        let mut cards: Vec<u64> = self.choosing.keys().copied().collect();
        cards.sort_unstable();
        cards
    }

    /// Tell the interface which architects are choosing, if that changed.
    pub(super) fn choosing_changed(&mut self) -> Option<Change> {
        std::mem::take(&mut self.choosing_dirty).then(|| Change::Choosing {
            cards: self.choosing_cards(),
        })
    }
}
