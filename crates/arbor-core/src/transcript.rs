//! The conversation with one agent, built by folding [`AgentEvent`]s.
//!
//! This is the model behind the "terminal view" of an agent. It holds no provider-specific
//! state, so the same transcript works for every adapter and can be rebuilt from stored events.
//! Which agent an event belongs to is decided a level up, by [`crate::tree::AgentTree`].

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::event::{AgentEvent, NoticeLevel, TextKind, TurnOutcome, TurnSummary};
use crate::images::Image;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Entry {
    User {
        text: String,
        from: Sender,
        /// The images and other files sent along with it.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        images: Vec<Image>,
    },
    /// Another session's agent asked this one a question. It was answered from a copy of this
    /// conversation, so this agent was not interrupted and does not know it was asked.
    Asked {
        /// The feature whose architect asked.
        by: String,
        question: String,
        answer: Answer,
    },
    /// Agent output, either its answer or its reasoning.
    Text {
        kind: TextKind,
        text: String,
        streaming: bool,
    },
    Tool {
        name: String,
        summary: String,
        state: ToolState,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    TurnEnd(TurnSummary),
}

/// Who a message to the agent came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sender {
    Person,
    /// A question the person scheduled, delivered by the timer.
    Schedule,
    /// Something sent with the application's own tools: by another feature's agents, or by a
    /// program outside that the person let in.
    Tools,
    /// What a watch found, told to the run that works on it.
    Watch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Answer {
    Pending,
    Given { text: String },
    Failed { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ToolState {
    Running,
    AwaitingApproval,
    Done {
        output: String,
        is_error: bool,
    },
    /// The turn ended without a result for this call.
    Abandoned,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub entry: Entry,
    /// Changes whenever the entry does, so renderers can cache per item.
    pub revision: u64,
}

#[derive(Debug, Default)]
pub struct Transcript {
    items: Vec<Item>,
    revision: u64,
    /// Where each block of text of the turn under way is. A block is over with its turn, and
    /// with its agent: a name that comes again after either is a new block, at the end, even
    /// from an agent that counts its blocks from one each time it is started.
    text_items: HashMap<String, usize>,
    tools: HashMap<String, usize>,
    /// Permission request id -> the tool entry it is about.
    approvals: HashMap<String, usize>,
}

impl Transcript {
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn push_user(&mut self, text: impl Into<String>) {
        self.push_message(text, Sender::Person);
    }

    pub fn push_message(&mut self, text: impl Into<String>, from: Sender) {
        self.push_shown(text, from, Vec::new());
    }

    /// A message, with the images and other files that went along with it.
    pub fn push_shown(&mut self, text: impl Into<String>, from: Sender, images: Vec<Image>) {
        self.push(Entry::User {
            text: text.into(),
            from,
            images,
        });
    }

    /// Record a question from another session. Returns where, for [`Transcript::answer`].
    pub fn push_asked(&mut self, by: impl Into<String>, question: impl Into<String>) -> usize {
        self.push(Entry::Asked {
            by: by.into(),
            question: question.into(),
            answer: Answer::Pending,
        })
    }

    /// Fill in how the question recorded at `at` turned out.
    pub fn answer(&mut self, at: usize, outcome: Answer) {
        if at < self.items.len() {
            self.update(at, |entry| {
                if let Entry::Asked { answer, .. } = entry {
                    *answer = outcome;
                }
            });
        }
    }

    pub fn push_notice(&mut self, level: NoticeLevel, text: impl Into<String>) {
        self.push(Entry::Notice {
            level,
            text: text.into(),
        });
    }

    pub fn apply(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::TextDelta {
                item, kind, text, ..
            } => match self.text_items.get(item) {
                Some(&at) => self.update(at, |entry| {
                    if let Entry::Text { text: existing, .. } = entry {
                        existing.push_str(text);
                    }
                }),
                None => {
                    let at = self.push(Entry::Text {
                        kind: *kind,
                        text: text.clone(),
                        streaming: true,
                    });
                    self.text_items.insert(item.clone(), at);
                }
            },
            AgentEvent::Text {
                item, kind, text, ..
            } => {
                let entry = Entry::Text {
                    kind: *kind,
                    text: text.clone(),
                    streaming: false,
                };
                match self.text_items.get(item) {
                    Some(&at) => self.update(at, |existing| *existing = entry),
                    None => {
                        let at = self.push(entry);
                        self.text_items.insert(item.clone(), at);
                    }
                }
            }
            AgentEvent::ToolCall {
                id, name, summary, ..
            } => {
                let at = self.push(Entry::Tool {
                    name: name.clone(),
                    summary: summary.clone(),
                    state: ToolState::Running,
                });
                self.tools.insert(id.clone(), at);
            }
            AgentEvent::ToolResult {
                id,
                output,
                is_error,
            } => {
                if let Some(&at) = self.tools.get(id) {
                    self.set_tool_state(
                        at,
                        ToolState::Done {
                            output: output.clone(),
                            is_error: *is_error,
                        },
                    );
                }
            }
            AgentEvent::PermissionRequest(request) => {
                let tool = request
                    .tool_call_id
                    .as_ref()
                    .and_then(|id| self.tools.get(id).copied());
                if let Some(at) = tool {
                    self.approvals.insert(request.id.clone(), at);
                    self.set_tool_state(at, ToolState::AwaitingApproval);
                }
            }
            AgentEvent::PermissionCancelled { id } => self.permission_answered(id),
            AgentEvent::Notice { level, text } => self.push_notice(*level, text.clone()),
            AgentEvent::TurnFinished(summary) => {
                self.settle();
                self.text_items.clear();
                if let TurnOutcome::Failed(reason) = &summary.outcome {
                    self.push_notice(NoticeLevel::Error, reason.clone());
                }
                self.push(Entry::TurnEnd(summary.clone()));
            }
            AgentEvent::Exited { code } => {
                self.text_items.clear();
                let (level, text) = match code {
                    Some(0) => (NoticeLevel::Info, "Agent exited.".to_owned()),
                    Some(code) => (
                        NoticeLevel::Error,
                        format!("Agent exited with status {code}."),
                    ),
                    None => (NoticeLevel::Info, "Agent stopped.".to_owned()),
                };
                self.push_notice(level, text);
            }
            AgentEvent::SessionStarted(_)
            | AgentEvent::TurnStarted
            | AgentEvent::Activity(_)
            | AgentEvent::Background(_)
            | AgentEvent::Wakeup(_)
            | AgentEvent::Headline { .. }
            | AgentEvent::SubagentStarted { .. }
            | AgentEvent::SubagentProgress { .. }
            | AgentEvent::SubagentFinished { .. }
            | AgentEvent::SubagentSession { .. }
            | AgentEvent::SubagentUsed { .. }
            | AgentEvent::RateLimit(_) => {}
        }
    }

    /// The agent has stopped working: nothing is streaming any more, and tool calls that never
    /// got a result never will.
    pub fn settle(&mut self) {
        for at in 0..self.items.len() {
            self.update(at, |entry| match entry {
                Entry::Text { streaming, .. } => *streaming = false,
                Entry::Tool { state, .. }
                    if matches!(state, ToolState::Running | ToolState::AwaitingApproval) =>
                {
                    *state = ToolState::Abandoned;
                }
                _ => {}
            });
        }
        self.approvals.clear();
    }

    /// The person answered a permission request, so its tool call is running again. Its result
    /// (or the denial, which providers report as a failed result) follows as a `ToolResult`.
    pub fn permission_answered(&mut self, request_id: &str) {
        if let Some(at) = self.approvals.remove(request_id) {
            let awaiting = matches!(
                self.items[at].entry,
                Entry::Tool {
                    state: ToolState::AwaitingApproval,
                    ..
                }
            );
            if awaiting {
                self.set_tool_state(at, ToolState::Running);
            }
        }
    }

    fn set_tool_state(&mut self, at: usize, new: ToolState) {
        self.update(at, |entry| {
            if let Entry::Tool { state, .. } = entry {
                *state = new;
            }
        });
    }

    fn push(&mut self, entry: Entry) -> usize {
        self.revision += 1;
        self.items.push(Item {
            entry,
            revision: self.revision,
        });
        self.items.len() - 1
    }

    /// Apply `change` to an entry, bumping its revision only if it actually changed.
    fn update(&mut self, at: usize, change: impl FnOnce(&mut Entry)) {
        let item = &mut self.items[at];
        let before = item.entry.clone();
        change(&mut item.entry);
        if item.entry != before {
            self.revision += 1;
            item.revision = self.revision;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::PermissionRequest;
    use serde_json::json;

    fn tool_call(id: &str) -> AgentEvent {
        AgentEvent::ToolCall {
            id: id.into(),
            name: "Bash".into(),
            summary: "ls".into(),
            input: json!({ "command": "ls" }),
            parent: None,
        }
    }

    fn finished(outcome: TurnOutcome) -> AgentEvent {
        AgentEvent::TurnFinished(TurnSummary {
            outcome,
            duration_ms: Some(10),
            session_cost_usd: None,
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 0,
        })
    }

    fn tool_state(transcript: &Transcript, at: usize) -> &ToolState {
        match &transcript.items()[at].entry {
            Entry::Tool { state, .. } => state,
            other => panic!("expected a tool entry, got {other:?}"),
        }
    }

    #[test]
    fn the_complete_block_replaces_what_streamed() {
        let mut transcript = Transcript::default();
        for chunk in ["Hel", "lo"] {
            transcript.apply(&AgentEvent::TextDelta {
                item: "m/0".into(),
                kind: TextKind::Assistant,
                text: chunk.into(),
                parent: None,
            });
        }
        assert_eq!(
            transcript.items()[0].entry,
            Entry::Text {
                kind: TextKind::Assistant,
                text: "Hello".into(),
                streaming: true,
            }
        );
        let streamed_revision = transcript.items()[0].revision;

        transcript.apply(&AgentEvent::Text {
            item: "m/0".into(),
            kind: TextKind::Assistant,
            text: "Hello.".into(),
            parent: None,
        });
        assert_eq!(transcript.items().len(), 1);
        assert_eq!(
            transcript.items()[0].entry,
            Entry::Text {
                kind: TextKind::Assistant,
                text: "Hello.".into(),
                streaming: false,
            }
        );
        assert!(transcript.items()[0].revision > streamed_revision);
    }

    #[test]
    fn a_tool_call_tracks_approval_then_result() {
        let mut transcript = Transcript::default();
        transcript.apply(&tool_call("t1"));
        assert_eq!(tool_state(&transcript, 0), &ToolState::Running);

        transcript.apply(&AgentEvent::PermissionRequest(PermissionRequest {
            id: "req-1".into(),
            tool: "Bash".into(),
            tool_call_id: Some("t1".into()),
            summary: "ls".into(),
            detail: "ls".into(),
        }));
        assert_eq!(tool_state(&transcript, 0), &ToolState::AwaitingApproval);

        transcript.permission_answered("req-1");
        assert_eq!(tool_state(&transcript, 0), &ToolState::Running);

        transcript.apply(&AgentEvent::ToolResult {
            id: "t1".into(),
            output: "a.txt".into(),
            is_error: false,
        });
        assert_eq!(
            tool_state(&transcript, 0),
            &ToolState::Done {
                output: "a.txt".into(),
                is_error: false,
            }
        );
    }

    #[test]
    fn ending_a_turn_settles_everything_still_in_flight() {
        let mut transcript = Transcript::default();
        transcript.apply(&AgentEvent::TextDelta {
            item: "m/0".into(),
            kind: TextKind::Assistant,
            text: "partial".into(),
            parent: None,
        });
        transcript.apply(&tool_call("t1"));
        transcript.apply(&finished(TurnOutcome::Interrupted));

        assert!(matches!(
            transcript.items()[0].entry,
            Entry::Text {
                streaming: false,
                ..
            }
        ));
        assert_eq!(tool_state(&transcript, 1), &ToolState::Abandoned);
        assert!(matches!(transcript.items()[2].entry, Entry::TurnEnd(_)));
    }

    #[test]
    fn a_name_used_again_after_its_turn_is_a_new_block_at_the_end() {
        // An agent that counts its blocks counts from one each time it is started. What it
        // says then must not take the place of what it said first.
        let said = |text: &str| AgentEvent::Text {
            item: "block-1".into(),
            kind: TextKind::Assistant,
            text: text.into(),
            parent: None,
        };
        let text_at = |transcript: &Transcript, at: usize| match &transcript.items()[at].entry {
            Entry::Text { text, .. } => text.clone(),
            other => panic!("not text: {other:?}"),
        };
        let mut transcript = Transcript::default();
        transcript.apply(&said("The first answer."));
        transcript.apply(&finished(TurnOutcome::Completed));
        transcript.push_user("And then?");
        transcript.apply(&tool_call("t1"));
        transcript.apply(&said("The second answer."));
        transcript.apply(&AgentEvent::Exited { code: Some(0) });
        transcript.apply(&said("The third answer."));

        assert_eq!(text_at(&transcript, 0), "The first answer.");
        assert_eq!(text_at(&transcript, 4), "The second answer.");
        assert_eq!(text_at(&transcript, 6), "The third answer.");
    }

    #[test]
    fn a_failed_turn_shows_its_reason() {
        let mut transcript = Transcript::default();
        transcript.apply(&finished(TurnOutcome::Failed("Please run /login".into())));
        assert_eq!(
            transcript.items()[0].entry,
            Entry::Notice {
                level: NoticeLevel::Error,
                text: "Please run /login".into(),
            }
        );
    }

    #[test]
    fn unchanged_entries_keep_their_revision() {
        let mut transcript = Transcript::default();
        transcript.push_user("hi");
        let before = transcript.items()[0].revision;
        transcript.apply(&finished(TurnOutcome::Completed));
        assert_eq!(transcript.items()[0].revision, before);
    }
}
