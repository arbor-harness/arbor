//! Chats: conversations with a model that build nothing. A chat is a card kept off the board,
//! with one agent and no team, so that everything a feature's conversation has (its terminal,
//! being stopped and picked up again, changing the model) a chat has too.

use super::*;

/// What the model of a chat is told from its start, in place of what a feature's architect is.
pub(super) const BRIEF: &str = "This is a chat with the person, not work on a feature. Talk \
    things through with them: answer what they ask, weigh ideas, and look around the project \
    in your folder when that helps. Change nothing here: do not edit files, commit, or start \
    building, even if asked to. Building is done by a feature on Arbor's board, and the person \
    can make one out of anything you say. So when an idea is worth building, set it out so \
    that it could stand alone as a feature's brief: what to build, why, and how to tell that \
    it is done. What you may set up, when asked to, is who does the building: with Arbor's \
    tools you can add, change and remove the agents in the person's library, their workflows \
    and their schedules (list_models says what they can run on). Say what you made and where \
    it is found: an agent under Agents, a workflow under Workflows, where a new feature can \
    pick it, a schedule under Schedules. A schedule you make that lets its agent do more \
    without asking than Ask first is made switched off, for the person to switch on. You \
    cannot add or move features, nor run a schedule. A picture is shown in the chat itself when you write it as a Markdown image, \
    `![what it is](/full/path/to/it.png)`: a PNG, JPEG, GIF, WebP or SVG file of up to 5 MB. \
    One you make for the person is the one file you may write, in the \
    temporary folder and not in the project.";

/// How long a chat's model is kept running with nothing said. After that it is stopped, which
/// costs the person nothing: the next thing said starts it again with the conversation.
pub(super) const IDLE: Duration = Duration::from_secs(10 * 60);

/// How long a chat's title may be: it is the start of what the person said first.
const TITLE_CHARS: usize = 60;

/// What a chat that opens with `text` is called: its first line, cut short at a word.
fn title_of(text: &str) -> String {
    let line = text.lines().find(|line| !line.trim().is_empty());
    let line = line.unwrap_or_default().trim();
    if line.chars().count() <= TITLE_CHARS {
        return line.to_owned();
    }
    let cut: String = line.chars().take(TITLE_CHARS).collect();
    let cut = match cut.rfind(' ') {
        Some(space) if space > TITLE_CHARS / 2 => &cut[..space],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end())
}

impl State {
    /// Start a chat with what the person said first, on the provider and model they chose.
    pub(super) fn create_chat(
        &mut self,
        text: String,
        images: Vec<Image>,
        cwd: String,
        provider: String,
        model: Option<String>,
        effort: Option<String>,
    ) {
        let text = text.trim();
        let images = images::checked(images);
        if text.is_empty() && images.is_empty() {
            return self.notify(NoticeLevel::Error, "A chat starts with something to say.");
        }
        let title = match title_of(text) {
            title if title.is_empty() => {
                if images
                    .iter()
                    .all(|image| images::media_type(&image.id).is_some())
                {
                    "A chat about a picture".to_owned()
                } else {
                    "A chat about a file".to_owned()
                }
            }
            title => title,
        };
        let cwd = match cwd.trim() {
            "" => self.config.default_cwd.clone(),
            cwd => cwd.to_owned(),
        };
        let id = self.board.add_chat(CardDraft {
            title,
            description: text.to_owned(),
            images,
            cwd,
            team: TeamDesign {
                provider,
                architect_model: model,
                architect_effort: effort,
                ..TeamDesign::default()
            },
            permission_mode: PermissionMode::Default,
            ticket: None,
        });
        self.board_dirty = true;
        if let Err(why) = self.launch(id, false) {
            self.notify(NoticeLevel::Error, &why);
        }
    }

    /// Now and then: the model of a chat in which nothing has been said for long enough is
    /// stopped, so that chats left open do not each keep a process running. The chat itself
    /// stays, and is picked up by saying something in it.
    pub(super) fn rest_idle_chats(&mut self) {
        let board = &self.board;
        for (id, tracked) in &mut self.runs {
            if !board.card(*id).is_some_and(|card| card.chat) {
                continue;
            }
            if !tracked.quiet() || tracked.switch != Switch::No {
                tracked.chat_idle_since = None;
                continue;
            }
            let since = *tracked.chat_idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= IDLE {
                tracked.chat_idle_since = None;
                tracked.dirty = true;
                // With nothing under way, nothing is cut off.
                tracked.run.stop();
            }
        }
    }

    /// Before something is said in a chat whose model has stopped: start it again, with the
    /// conversation it had. Nothing to do for a feature, or for a chat that is running.
    pub(super) fn wake_chat(&mut self, id: u64) -> Result<(), String> {
        let Some(card) = self.board.card(id).filter(|card| card.chat) else {
            return Ok(());
        };
        if let Some(tracked) = self.runs.get_mut(&id).filter(|t| t.run.is_live()) {
            // Something is being said in it: it is not idle from before that.
            tracked.chat_idle_since = None;
            return Ok(());
        }
        let resume = card.has_conversation();
        self.launch(id, resume)
    }
}
