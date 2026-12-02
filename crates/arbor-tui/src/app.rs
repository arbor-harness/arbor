//! Application state and how it reacts to input and agent events. Nothing here draws.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arbor_core::event::{AgentEvent, NoticeLevel, PermissionRequest, RateLimit, SessionInfo};
use arbor_core::tree::{NodeId, ROOT};
use arbor_core::{AgentController, AgentSpec, AgentTree, Provider};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui_textarea::{TextArea, WrapMode};
use tokio::sync::mpsc;

use crate::render::View;
use crate::tree_view::{self, Direction};

/// Screen rows each session takes in the sidebar.
pub const SESSION_ROWS: u16 = 2;

const TOAST_TIME: Duration = Duration::from_secs(4);
const CONFIRM_TIME: Duration = Duration::from_secs(4);
/// Keys typed just before an approval prompt appears must not answer it.
const APPROVAL_GUARD: Duration = Duration::from_millis(400);
/// How long quitting waits for agents to stop before leaving anyway.
const QUIT_DEADLINE: Duration = Duration::from_secs(6);
const WHEEL_ROWS: usize = 3;
/// What the agent the person talks to is called in the chart.
const ROOT_TITLE: &str = "architect";

/// An agent event tagged with the session it belongs to.
pub type SessionEvent = (u64, AgentEvent);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Sessions,
    /// The chart of the session's agents.
    Tree,
    Input,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Waiting for a message.
    Idle,
    Working,
    /// The agent process is gone.
    Ended,
}

pub struct Session {
    pub id: u64,
    /// Position in creation order, starting at 1. Names the session until it has a title.
    pub number: u64,
    /// The first line of the first message.
    pub title: Option<String>,
    pub state: State,
    pub info: Option<SessionInfo>,
    /// What the agent says it is doing right now.
    pub activity: Option<String>,
    /// The agent's summary of where its last turn ended.
    pub headline: Option<String>,
    /// A turn finished while another session was on screen.
    pub unseen: bool,
    pub working_since: Option<Instant>,
    /// Every agent in the session: the one the person talks to, and the workers under it.
    pub tree: AgentTree,
    /// The agent whose terminal is on screen.
    pub node: NodeId,
    /// The person turned the chart of agents off for this session.
    pub tree_hidden: bool,
    /// How far the chart is scrolled, in columns and rows.
    pub tree_scroll: (u16, u16),
    /// Permission requests the session is blocked on, oldest first.
    pub approvals: VecDeque<PermissionRequest>,
    /// Scroll position of each agent's terminal, by node.
    views: Vec<View>,
    control: Option<AgentController>,
}

impl Session {
    pub fn label(&self) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| format!("Session {}", self.number))
    }

    /// The chart is worth its space once there is more than one agent to show.
    pub fn shows_tree(&self) -> bool {
        !self.tree_hidden && self.tree.nodes().len() > 1
    }

    /// The part of the on-screen agent's terminal that fits in `width` by `height`.
    pub fn visible_lines(&mut self, width: u16, height: u16) -> Vec<Line<'static>> {
        let transcript = &self.tree.node(self.node).transcript;
        view_of(&mut self.views, self.node).visible(transcript, width, height)
    }

    /// Rows of the on-screen terminal that are scrolled out of sight below.
    pub fn rows_below(&self) -> usize {
        self.views.get(self.node).map_or(0, View::rows_below)
    }

    /// Scrolling of the on-screen agent's terminal.
    fn view(&mut self) -> &mut View {
        view_of(&mut self.views, self.node)
    }

    fn show_node(&mut self, node: NodeId) {
        if node < self.tree.nodes().len() {
            self.node = node;
        }
    }
}

/// The view for `node`. Views are made as agents appear, so there may not be one yet.
fn view_of(views: &mut Vec<View>, node: NodeId) -> &mut View {
    if views.len() <= node {
        views.resize_with(node + 1, View::default);
    }
    &mut views[node]
}

/// Where things were last drawn, for mapping mouse clicks back to them.
#[derive(Debug, Default, Clone)]
pub struct HitAreas {
    pub sessions: Rect,
    /// Index of the session drawn at the top of the sidebar.
    pub first_session: usize,
    pub input: Rect,
    /// The agents drawn in the chart.
    pub nodes: Vec<(NodeId, Rect)>,
}

#[derive(Debug, PartialEq, Eq)]
enum Confirm {
    Quit,
    Close(u64),
}

pub struct App {
    pub sessions: Vec<Session>,
    pub selected: usize,
    pub focus: Focus,
    pub input: TextArea<'static>,
    /// Latest subscription usage reported by any agent.
    pub rate_limit: Option<RateLimit>,
    pub hits: HitAreas,
    /// Counts ticks, to animate spinners.
    pub frame: usize,
    /// Settings every new session starts with.
    pub spec: AgentSpec,
    toast: Option<(String, Instant)>,
    confirm: Option<(Confirm, Instant)>,
    /// The approval prompt on screen and when it appeared.
    approval_shown: Option<(String, Instant)>,
    quitting_since: Option<Instant>,
    provider: Arc<dyn Provider>,
    events: mpsc::UnboundedSender<SessionEvent>,
    next_id: u64,
}

impl App {
    pub fn new(
        provider: Arc<dyn Provider>,
        spec: AgentSpec,
        events: mpsc::UnboundedSender<SessionEvent>,
    ) -> Self {
        Self {
            sessions: Vec::new(),
            selected: 0,
            focus: Focus::Input,
            input: new_input(),
            rate_limit: None,
            hits: HitAreas::default(),
            frame: 0,
            spec,
            toast: None,
            confirm: None,
            approval_shown: None,
            quitting_since: None,
            provider,
            events,
            next_id: 1,
        }
    }

    pub fn provider_name(&self) -> &str {
        self.provider.name()
    }

    pub fn selected(&self) -> Option<&Session> {
        self.sessions.get(self.selected)
    }

    fn selected_mut(&mut self) -> Option<&mut Session> {
        self.sessions.get_mut(self.selected)
    }

    pub fn toast(&self) -> Option<&str> {
        self.toast.as_ref().map(|(text, _)| text.as_str())
    }

    fn show_toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    /// The permission request to answer now. While a draft is being written the prompt stays
    /// out of the way, so that typing can never answer it by accident.
    pub fn active_approval(&self) -> Option<&PermissionRequest> {
        if !self.input.is_empty() {
            return None;
        }
        self.selected()?.approvals.front()
    }

    /// Start an agent in a new session and select it. Needs a Tokio runtime.
    pub fn new_session(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        let mut session = Session {
            id,
            number: id,
            title: None,
            state: State::Idle,
            info: None,
            activity: None,
            headline: None,
            unseen: false,
            working_since: None,
            tree: AgentTree::new(ROOT_TITLE, &self.spec.team),
            node: ROOT,
            tree_hidden: false,
            tree_scroll: (0, 0),
            approvals: VecDeque::new(),
            views: Vec::new(),
            control: None,
        };
        match self.provider.spawn(&self.spec) {
            Ok(agent) => {
                let (control, mut events) = agent.split();
                session.control = Some(control);
                let app = self.events.clone();
                tokio::spawn(async move {
                    while let Some(event) = events.recv().await {
                        if app.send((id, event)).is_err() {
                            break;
                        }
                    }
                });
            }
            Err(error) => {
                session.state = State::Ended;
                session.tree.stop();
                session
                    .tree
                    .push_notice(NoticeLevel::Error, error.to_string());
            }
        }
        self.sessions.push(session);
        self.selected = self.sessions.len() - 1;
        self.focus = Focus::Input;
    }

    /// Send `text` to the selected session's agent.
    pub fn send_message(&mut self, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        let problem = match self.selected_mut() {
            None => "No session. Ctrl+T starts one.",
            Some(session) => match &session.control {
                None => "This session has ended. Ctrl+T starts a new one.",
                Some(control) => {
                    control.prompt(text);
                    session.tree.push_user(text);
                    if session.title.is_none() {
                        session.title = text.lines().next().map(str::to_owned);
                    }
                    // Messages go to the root agent, so that is where to look for the reply.
                    session.node = ROOT;
                    session.view().follow();
                    return true;
                }
            },
        };
        self.show_toast(problem);
        false
    }

    pub fn on_agent_event(&mut self, id: u64, event: AgentEvent) {
        if let AgentEvent::RateLimit(limit) = &event {
            let mut limit = limit.clone();
            if let Some(known) = &self.rate_limit {
                let now_s = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs() as i64);
                limit.carry_over(known, now_s);
            }
            self.rate_limit = Some(limit);
        }
        let on_screen = self.selected().is_some_and(|s| s.id == id);
        let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) else {
            // Events from a session that was closed while its agent was still stopping.
            return;
        };
        session.tree.apply(&event);
        match event {
            AgentEvent::SessionStarted(info) => session.info = Some(info),
            AgentEvent::TurnStarted => {
                session.state = State::Working;
                session.working_since = Some(Instant::now());
                session.headline = None;
            }
            AgentEvent::Activity(activity) => session.activity = activity,
            AgentEvent::Headline { text, .. } => session.headline = Some(text),
            AgentEvent::PermissionRequest(request) => session.approvals.push_back(request),
            AgentEvent::PermissionCancelled { id } => session.approvals.retain(|r| r.id != id),
            AgentEvent::TurnFinished(_) => {
                session.state = State::Idle;
                session.working_since = None;
                session.activity = None;
                session.unseen = !on_screen;
            }
            AgentEvent::Exited { .. } => {
                session.state = State::Ended;
                session.working_since = None;
                session.activity = None;
                session.approvals.clear();
                session.control = None;
            }
            _ => {}
        }
        self.sync_approval_guard();
    }

    pub fn on_terminal_event(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.on_key(key),
            Event::Mouse(mouse) => self.on_mouse(mouse),
            Event::Paste(text)
                if self.focus == Focus::Input && self.active_approval().is_none() =>
            {
                // Terminals send pasted line breaks as carriage returns.
                self.input
                    .insert_str(text.replace("\r\n", "\n").replace('\r', "\n"));
            }
            _ => {}
        }
        self.sync_approval_guard();
    }

    /// Advance animations and expire messages. Returns whether the screen needs redrawing.
    pub fn on_tick(&mut self) -> bool {
        self.frame = self.frame.wrapping_add(1);
        let mut redraw = self.sessions.iter().any(|s| s.state == State::Working);
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, shown)| shown.elapsed() > TOAST_TIME)
        {
            self.toast = None;
            redraw = true;
        }
        redraw
    }

    /// Ask every agent to stop. [`App::finished`] turns true once they have.
    pub fn begin_quit(&mut self) {
        if self.quitting_since.is_some() {
            return;
        }
        for session in &self.sessions {
            if let Some(control) = &session.control {
                control.shutdown();
            }
        }
        self.quitting_since = Some(Instant::now());
        self.show_toast("Stopping agents…");
    }

    pub fn finished(&self) -> bool {
        self.quitting_since.is_some_and(|since| {
            since.elapsed() > QUIT_DEADLINE || self.sessions.iter().all(|s| s.state == State::Ended)
        })
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('q') => return self.request_quit(),
                KeyCode::Char('t') => return self.new_session(),
                KeyCode::Char('n') => return self.select_relative(1),
                KeyCode::Char('p') => return self.select_relative(-1),
                KeyCode::Char('x') => return self.request_close(),
                KeyCode::Char('g') => return self.toggle_tree(),
                KeyCode::Char('c') => {
                    if !self.interrupt() {
                        self.show_toast("Nothing is running here. Ctrl+Q quits.");
                    }
                    return;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::PageUp => {
                if let Some(session) = self.selected_mut() {
                    let page = session.view().page();
                    session.view().scroll_up(page);
                }
                return;
            }
            KeyCode::PageDown => {
                if let Some(session) = self.selected_mut() {
                    let page = session.view().page();
                    session.view().scroll_down(page);
                }
                return;
            }
            KeyCode::Tab | KeyCode::BackTab => {
                // Message box, then the chart when there is one, then the session list.
                let tree = self.selected().is_some_and(Session::shows_tree);
                let forward = key.code == KeyCode::Tab;
                self.focus = match (self.focus, forward) {
                    (Focus::Input, true) | (Focus::Sessions, false) if tree => Focus::Tree,
                    (Focus::Input, _) | (Focus::Tree, true) => Focus::Sessions,
                    (Focus::Sessions, _) | (Focus::Tree, false) => Focus::Input,
                };
                return;
            }
            _ => {}
        }

        if self.active_approval().is_some() {
            let guarded = self
                .approval_shown
                .as_ref()
                .is_some_and(|(_, shown)| shown.elapsed() < APPROVAL_GUARD);
            match key.code {
                _ if guarded => return,
                KeyCode::Char('y' | 'Y') => return self.answer_approval(true),
                KeyCode::Char('n' | 'N') => return self.answer_approval(false),
                KeyCode::Esc => {
                    self.answer_approval(false);
                    self.interrupt();
                    return;
                }
                // The prompt owns the keyboard, except for moving around the lists.
                _ if self.focus == Focus::Input => return,
                _ => {}
            }
        }

        match self.focus {
            Focus::Sessions => match key.code {
                KeyCode::Up | KeyCode::Char('k') => self.select_relative(-1),
                KeyCode::Down | KeyCode::Char('j') => self.select_relative(1),
                KeyCode::Enter | KeyCode::Right | KeyCode::Char('i') => self.focus = Focus::Input,
                _ => {}
            },
            Focus::Tree => {
                let direction = match key.code {
                    KeyCode::Up | KeyCode::Char('k') => Direction::Up,
                    KeyCode::Down | KeyCode::Char('j') => Direction::Down,
                    KeyCode::Left | KeyCode::Char('h') => Direction::Left,
                    KeyCode::Right | KeyCode::Char('l') => Direction::Right,
                    KeyCode::Enter | KeyCode::Esc | KeyCode::Char('i') => {
                        self.focus = Focus::Input;
                        return;
                    }
                    _ => return,
                };
                if let Some(session) = self.selected_mut()
                    && let Some(node) = tree_view::neighbor(&session.tree, session.node, direction)
                {
                    session.show_node(node);
                }
            }
            Focus::Input => match key.code {
                // Most terminals cannot tell Shift+Enter from Enter, so Ctrl+J always works.
                KeyCode::Enter
                    if key
                        .modifiers
                        .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
                {
                    self.input.insert_newline();
                }
                KeyCode::Char('j') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.input.insert_newline();
                }
                KeyCode::Enter => {
                    let text = self.input.lines().join("\n");
                    if self.send_message(&text) {
                        self.input = new_input();
                    }
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.input = new_input();
                }
                KeyCode::Esc => {
                    self.interrupt();
                }
                _ => {
                    self.input.input(key);
                }
            },
        }
    }

    fn on_mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                if let Some(session) = self.selected_mut() {
                    session.view().scroll_up(WHEEL_ROWS);
                }
            }
            MouseEventKind::ScrollDown => {
                if let Some(session) = self.selected_mut() {
                    session.view().scroll_down(WHEEL_ROWS);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let at = Position::new(mouse.column, mouse.row);
                let node = self
                    .hits
                    .nodes
                    .iter()
                    .find(|(_, area)| area.contains(at))
                    .map(|(node, _)| *node);
                if let Some(node) = node {
                    if let Some(session) = self.selected_mut() {
                        session.show_node(node);
                    }
                    self.focus = Focus::Tree;
                } else if self.hits.sessions.contains(at) {
                    let row = usize::from((mouse.row - self.hits.sessions.y) / SESSION_ROWS);
                    self.select(self.hits.first_session + row);
                    self.focus = Focus::Input;
                } else if self.hits.input.contains(at) {
                    self.focus = Focus::Input;
                }
            }
            _ => {}
        }
    }

    fn select(&mut self, index: usize) {
        if let Some(session) = self.sessions.get_mut(index) {
            session.unseen = false;
            self.selected = index;
            if self.focus == Focus::Tree && !session.shows_tree() {
                self.focus = Focus::Input;
            }
        }
    }

    fn select_relative(&mut self, step: isize) {
        let count = self.sessions.len();
        if count > 0 {
            self.select((self.selected as isize + step).rem_euclid(count as isize) as usize);
        }
    }

    /// Stop the selected agent's current turn. Returns whether there was one to stop.
    fn interrupt(&mut self) -> bool {
        let Some(session) = self.selected_mut() else {
            return false;
        };
        match (&session.control, session.state) {
            (Some(control), State::Working) => {
                control.interrupt();
                session.activity = Some("Interrupting…".to_owned());
                true
            }
            _ => false,
        }
    }

    fn answer_approval(&mut self, allow: bool) {
        let Some(session) = self.selected_mut() else {
            return;
        };
        let Some(request) = session.approvals.pop_front() else {
            return;
        };
        if let Some(control) = &session.control {
            control.permission(&request.id, allow);
        }
        session.tree.permission_answered(&request.id);
    }

    /// Show or hide the chart of the selected session's agents.
    fn toggle_tree(&mut self) {
        let Some(session) = self.selected_mut() else {
            return;
        };
        if session.tree.nodes().len() < 2 {
            self.show_toast("One agent so far. The chart appears when it starts delegating.");
            return;
        }
        session.tree_hidden = !session.tree_hidden;
        if session.tree_hidden && self.focus == Focus::Tree {
            self.focus = Focus::Input;
        }
    }

    /// Restart the guard whenever a different approval prompt comes on screen.
    fn sync_approval_guard(&mut self) {
        let current = self.active_approval().map(|request| request.id.as_str());
        let shown = self.approval_shown.as_ref().map(|(id, _)| id.as_str());
        if current != shown {
            self.approval_shown = current.map(|id| (id.to_owned(), Instant::now()));
        }
    }

    /// Whether this is the second press of a key that asks before acting.
    fn confirmed(&mut self, what: &Confirm) -> bool {
        matches!(self.confirm.take(), Some((pending, asked))
            if pending == *what && asked.elapsed() < CONFIRM_TIME)
    }

    fn request_quit(&mut self) {
        let working = self
            .sessions
            .iter()
            .filter(|s| s.state == State::Working)
            .count();
        if working > 0 && !self.confirmed(&Confirm::Quit) {
            self.confirm = Some((Confirm::Quit, Instant::now()));
            let agents = if working == 1 {
                "agent is"
            } else {
                "agents are"
            };
            self.show_toast(format!(
                "{working} {agents} still working. Ctrl+Q again stops everything and quits."
            ));
            return;
        }
        self.begin_quit();
    }

    fn request_close(&mut self) {
        let Some(session) = self.selected() else {
            return;
        };
        let id = session.id;
        if session.state == State::Working && !self.confirmed(&Confirm::Close(id)) {
            self.confirm = Some((Confirm::Close(id), Instant::now()));
            self.show_toast(
                "This agent is still working. Ctrl+X again stops it and closes the session.",
            );
            return;
        }
        let session = self.sessions.remove(self.selected);
        if let Some(control) = session.control {
            control.shutdown();
        }
        self.selected = self.selected.min(self.sessions.len().saturating_sub(1));
        self.select(self.selected);
    }
}

fn new_input() -> TextArea<'static> {
    let mut input = TextArea::default();
    input.set_cursor_line_style(Style::default());
    input.set_wrap_mode(WrapMode::WordOrGlyph);
    input
}
