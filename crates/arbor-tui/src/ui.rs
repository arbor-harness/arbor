//! Draws the application: session list on the left, the selected agent's transcript and the
//! message box on the right, and a status line along the bottom.

use arbor_core::event::{Auth, PermissionRequest, RateLimit};
use arbor_core::tree::{NodeState, ROOT};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Focus, SESSION_ROWS, Session, State};
use crate::render::{count, duration, one_line, sanitize, truncate, wrap};
use crate::tree_view;

const SIDEBAR_WIDTH: u16 = 30;
/// Below this width the session list is hidden to leave room for the transcript.
const SIDEBAR_MIN_SCREEN: u16 = 72;
const MAX_INPUT_ROWS: u16 = 8;
const MAX_APPROVAL_ROWS: usize = 8;
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

const DIM: Style = Style::new().add_modifier(Modifier::DIM);
const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);

pub fn draw(frame: &mut Frame, app: &mut App) {
    let [body, status] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(frame.area());
    let sidebar_width = if body.width >= SIDEBAR_MIN_SCREEN {
        SIDEBAR_WIDTH
    } else {
        0
    };
    let [sidebar, main] =
        Layout::horizontal([Constraint::Length(sidebar_width), Constraint::Min(0)]).areas(body);

    app.hits = Default::default();
    if sidebar_width > 0 {
        draw_sessions(frame, app, sidebar);
    }
    draw_main(frame, app, main);
    draw_status(frame, app, status);
}

fn panel(title: impl Into<Line<'static>>, focused: bool) -> Block<'static> {
    let border = if focused {
        Style::new().fg(Color::Cyan)
    } else {
        DIM
    };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border)
        .title(title)
        .padding(Padding::horizontal(1))
}

fn draw_sessions(frame: &mut Frame, app: &mut App, area: Rect) {
    let block = panel(" Sessions ", app.focus == Focus::Sessions).padding(Padding::ZERO);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Scroll the list just far enough to keep the selection in view.
    let capacity = usize::from(inner.height / SESSION_ROWS);
    let first = (app.selected + 1).saturating_sub(capacity);
    let width = usize::from(inner.width).saturating_sub(4);

    let mut lines = Vec::new();
    for (index, session) in app.sessions.iter().enumerate().skip(first).take(capacity) {
        let selected = index == app.selected;
        let bar = if selected {
            Span::styled("▌", Style::new().fg(Color::Cyan))
        } else {
            Span::raw(" ")
        };
        let (glyph, glyph_style) = session_glyph(session, app.frame);
        let (subtitle, subtitle_style) = session_subtitle(session);
        lines.push(Line::from(vec![
            bar.clone(),
            Span::styled(format!("{glyph} "), glyph_style),
            Span::styled(
                truncate(&one_line(&session.label()), width),
                if selected { BOLD } else { Style::new() },
            ),
        ]));
        lines.push(Line::from(vec![
            bar,
            Span::styled(
                format!("  {}", truncate(&one_line(&subtitle), width)),
                subtitle_style,
            ),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), inner);
    app.hits.sessions = inner;
    app.hits.first_session = first;
}

fn session_glyph(session: &Session, frame: usize) -> (&'static str, Style) {
    if !session.approvals.is_empty() {
        return ("!", BOLD.fg(Color::Magenta));
    }
    match session.state {
        State::Working => (SPINNER[frame % SPINNER.len()], Style::new().fg(Color::Cyan)),
        State::Ended => ("✗", DIM),
        State::Idle if session.unseen => ("●", Style::new().fg(Color::Green)),
        State::Idle => ("○", DIM),
    }
}

fn session_subtitle(session: &Session) -> (String, Style) {
    if let Some(request) = session.approvals.front() {
        return (
            format!("approve {}?", request.tool),
            Style::new().fg(Color::Magenta),
        );
    }
    let text = match session.state {
        State::Working => session
            .activity
            .clone()
            .unwrap_or_else(|| "working…".into()),
        State::Ended => "ended".into(),
        State::Idle => session.headline.clone().unwrap_or_else(|| "ready".into()),
    };
    (text, DIM)
}

fn draw_main(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.selected().is_none() {
        let block = panel(" Arbor ", false);
        let text = Paragraph::new("No sessions. Press Ctrl+T to start one.")
            .style(DIM)
            .alignment(Alignment::Center);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let [_, middle, _] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(inner);
        frame.render_widget(text, middle);
        return;
    }

    // Borders and padding take four columns of every panel.
    let text_width = usize::from(area.width.saturating_sub(4)).max(1);
    let approval = app.active_approval().cloned();
    let bottom_height = match &approval {
        Some(request) => approval_lines(request, text_width, 0).len() as u16 + 2,
        None => {
            let rows: usize = app
                .input
                .lines()
                .iter()
                .map(|line| line.width().div_ceil(text_width).max(1))
                .sum();
            (rows as u16).clamp(1, MAX_INPUT_ROWS) + 2
        }
    };
    // The chart gets the rows it needs, up to a little over half of the pane.
    let tree_height = match app.selected() {
        Some(session) if session.shows_tree() => {
            (tree_view::height(&session.tree) + 2).min(area.height * 11 / 20)
        }
        _ => 0,
    };
    let [tree, transcript, bottom] = Layout::vertical([
        Constraint::Length(tree_height),
        Constraint::Min(3),
        Constraint::Length(bottom_height),
    ])
    .areas(area);

    if tree_height > 0 {
        draw_tree(frame, app, tree);
    }
    draw_transcript(frame, app, transcript);
    match approval {
        Some(request) => draw_approval(frame, app, &request, bottom),
        None => draw_input(frame, app, bottom),
    }
}

fn draw_tree(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Tree;
    let tick = app.frame;
    let Some(session) = app.sessions.get_mut(app.selected) else {
        return;
    };
    let hint = if focused {
        " arrows choose an agent · Enter returns to the message "
    } else {
        " Tab or click to choose an agent "
    };
    let block = panel(" Agents ", focused)
        .padding(Padding::ZERO)
        .title(Line::styled(hint, DIM).right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.hits.nodes = tree_view::draw(
        frame,
        inner,
        &session.tree,
        session.node,
        tick,
        &mut session.tree_scroll,
    );
}

/// The terminal of the agent chosen in the chart: the root agent unless a worker is picked.
fn draw_transcript(frame: &mut Frame, app: &mut App, area: Rect) {
    let provider = app.provider_name().to_owned();
    let spec_cwd = app.spec.cwd.display().to_string();
    let spec_model = app.spec.model.clone();
    let spinner = SPINNER[app.frame % SPINNER.len()];
    let Some(session) = app.sessions.get_mut(app.selected) else {
        return;
    };

    let info = session.info.as_ref();
    let model = info
        .and_then(|i| i.model.clone())
        .or(spec_model)
        .unwrap_or_else(|| "default model".into());
    let cwd = info.and_then(|i| i.cwd.clone()).unwrap_or(spec_cwd);
    let node = session.tree.node(session.node);
    let on_root = session.node == ROOT;
    let title = if on_root {
        format!(" {provider} · {model} · {} ", home_relative(&cwd))
    } else {
        // A worker: say whose it is, what it is doing, and what it runs on.
        let mut title = format!(" {} › {}", session.tree.root().title, one_line(&node.title));
        for part in [&node.role, &node.model].into_iter().flatten() {
            if *part != node.title {
                title.push_str(&format!(" · {part}"));
            }
        }
        title + " "
    };
    let auth = match info.map(|i| &i.auth) {
        Some(Auth::Login) => Span::styled(" auth: login ", DIM),
        // Worth standing out: this is billed per token rather than covered by a subscription.
        Some(Auth::ApiKey(source)) => Span::styled(
            format!(" auth: API key ({source}) "),
            Style::new().fg(Color::Yellow),
        ),
        Some(Auth::Unknown) | None => Span::raw(""),
    };
    let block = panel(
        truncate(&title, usize::from(area.width).saturating_sub(4)),
        false,
    )
    .title(Line::from(auth).right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [text, footer] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(inner);

    if node.transcript.items().is_empty() {
        let hint = match (on_root, node.state) {
            (true, _) => format!("Describe what you want this agent to do.\nIt works in {cwd}."),
            (false, NodeState::Planned) => format!(
                "{}\nNothing has been delegated to this role yet.",
                node.description.as_deref().unwrap_or_default()
            ),
            (false, _) => "This agent has not reported anything yet.".to_owned(),
        };
        let hint = Paragraph::new(hint.trim_start().to_owned())
            .style(DIM)
            .wrap(Wrap { trim: false });
        frame.render_widget(hint, text);
    } else {
        let lines = session.visible_lines(text.width, text.height);
        frame.render_widget(Paragraph::new(lines), text);
    }

    let node = session.tree.node(session.node);
    let mut status = Vec::new();
    if !on_root {
        let (text, style) = match node.state {
            NodeState::Working => (
                one_line(node.activity.as_deref().unwrap_or("Working")),
                Style::new().fg(Color::Cyan),
            ),
            NodeState::Planned => ("Not started".to_owned(), DIM),
            NodeState::Done => ("Finished".to_owned(), Style::new().fg(Color::Green)),
            NodeState::Failed => ("Failed".to_owned(), Style::new().fg(Color::Red)),
            NodeState::Idle | NodeState::Stopped => ("Stopped".to_owned(), DIM),
        };
        if node.state == NodeState::Working {
            status.push(Span::styled(format!("{spinner} "), style));
        }
        status.push(Span::styled(text, style));
        let mut usage = String::new();
        if let Some(tokens) = node.tokens {
            usage.push_str(&format!(" · {} tokens", count(tokens)));
        }
        if let Some(tools) = node.tool_uses {
            usage.push_str(&format!(" · {tools} tool calls"));
        }
        status.push(Span::styled(usage, DIM));
    } else if session.state == State::Working {
        let elapsed = session
            .working_since
            .map(|since| duration(since.elapsed().as_millis() as u64))
            .unwrap_or_default();
        let activity = one_line(session.activity.as_deref().unwrap_or("Working"));
        status.push(Span::styled(
            format!("{spinner} "),
            Style::new().fg(Color::Cyan),
        ));
        status.push(Span::styled(
            format!("{activity} · {elapsed} · Esc to interrupt"),
            DIM,
        ));
    }
    let below = session.rows_below();
    if below > 0 {
        let gap = if status.is_empty() { "" } else { "   " };
        status.push(Span::styled(
            format!("{gap}↓ {below} more lines · PgDn"),
            Style::new().fg(Color::Yellow),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(status)), footer);
}

fn draw_input(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Input;
    let session = app.selected();
    let waiting = session.is_some_and(|s| !s.approvals.is_empty());
    let placeholder = match session.map(|s| s.state) {
        Some(State::Ended) => "This session has ended. Ctrl+T starts a new one.",
        Some(State::Working) => "Queue a message for when this turn ends…",
        _ => "Message the agent… (Enter sends, Ctrl+J adds a line)",
    };
    let title: Line = if waiting {
        Line::styled(
            " Approval waiting: send this draft or clear it (Ctrl+U) to answer ",
            Style::new().fg(Color::Magenta),
        )
    } else if session.is_some_and(|s| s.node != ROOT) {
        // Workers only hear from the agent that briefed them.
        " Message to the architect ".into()
    } else {
        " Message ".into()
    };

    app.input.set_block(panel(title, focused));
    app.input.set_placeholder_text(placeholder);
    app.input.set_placeholder_style(DIM);
    app.input.set_cursor_style(if focused {
        Style::new().add_modifier(Modifier::REVERSED)
    } else {
        Style::new()
    });
    frame.render_widget(&app.input, area);
    app.hits.input = area;
}

fn draw_approval(frame: &mut Frame, app: &App, request: &PermissionRequest, area: Rect) {
    let more = app
        .selected()
        .map_or(0, |s| s.approvals.len().saturating_sub(1));
    let asker = app.selected().and_then(|session| {
        let owner = session.tree.request_owner(&request.id);
        (owner != ROOT).then(|| one_line(&session.tree.node(owner).title))
    });
    let width = usize::from(area.width.saturating_sub(4)).max(1);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(Color::Magenta))
        .title(" Approval needed ")
        .padding(Padding::horizontal(1));
    let mut lines = approval_lines(request, width, more);
    if let Some(asker) = asker {
        lines[0].push_span(Span::styled(format!("  asked by: {asker}"), DIM));
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

/// What the agent wants to do, in full, then the keys that answer.
fn approval_lines(request: &PermissionRequest, width: usize, more: usize) -> Vec<Line<'static>> {
    let mut lines = vec![Line::styled(format!("Allow {}?", request.tool), BOLD)];
    let detail = wrap(sanitize(&request.detail).trim_end(), width);
    let hidden = detail.len().saturating_sub(MAX_APPROVAL_ROWS);
    for row in detail.into_iter().take(MAX_APPROVAL_ROWS) {
        lines.push(Line::styled(row, Style::new().fg(Color::Cyan)));
    }
    if hidden > 0 {
        lines.push(Line::styled(format!("… {hidden} more lines"), DIM));
    }

    let key = |name: &'static str| Span::styled(name, BOLD.fg(Color::Magenta));
    let mut answer = vec![
        key("y"),
        Span::raw(" allow   "),
        key("n"),
        Span::raw(" deny   "),
        key("Esc"),
        Span::raw(" deny and stop the turn"),
    ];
    if more > 0 {
        answer.push(Span::styled(format!("   ({more} more waiting)"), DIM));
    }
    lines.push(Line::from(answer));
    lines
}

fn draw_status(frame: &mut Frame, app: &App, area: Rect) {
    let usage = app.rate_limit.as_ref().map(usage_line).unwrap_or_default();
    let [left, right] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(usage.width() as u16)])
            .areas(area);
    let message = match app.toast() {
        Some(text) => Line::styled(format!(" {text}"), Style::new().fg(Color::Yellow)),
        None => Line::styled(
            match app.focus {
                Focus::Input => {
                    " Enter send · ^T new · ^N/^P switch · ^G agents · ^Q quit · ^X close · PgUp/PgDn scroll · Tab focus"
                }
                Focus::Tree => {
                    " ←↑↓→ choose agent · Enter message · PgUp/PgDn scroll · ^G hide · Tab sessions · ^Q quit"
                }
                Focus::Sessions => {
                    " ↑↓ choose session · Enter open · ^T new · ^X close · Tab message · ^Q quit"
                }
            },
            DIM,
        ),
    };
    frame.render_widget(Paragraph::new(message), left);
    frame.render_widget(Paragraph::new(usage), right);
}

/// Subscription usage, e.g. "5h 25% · 7d 50% · Fable 12%", turning yellow then red as a
/// window fills.
fn usage_line(limit: &RateLimit) -> Line<'static> {
    const WINDOWS: [(&str, &str); 3] = [
        ("five_hour", "5h"),
        ("seven_day", "7d"),
        ("seven_day_overage_included", "Fable"),
    ];
    let mut spans = Vec::new();
    for (name, label) in WINDOWS {
        let Some(window) = limit.windows.iter().find(|w| w.name == name) else {
            continue;
        };
        let Some(used) = window.utilization else {
            continue;
        };
        let style = match used {
            u if u >= 0.9 => Style::new().fg(Color::Red),
            u if u >= 0.7 => Style::new().fg(Color::Yellow),
            _ => DIM,
        };
        spans.push(Span::styled(
            if spans.is_empty() { "  usage " } else { " · " },
            DIM,
        ));
        spans.push(Span::styled(format!("{label} {:.0}%", used * 100.0), style));
    }
    if !spans.is_empty() {
        spans.push(Span::raw(" "));
    }
    Line::from(spans)
}

fn home_relative(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path == home => "~".to_owned(),
        Ok(home) if !home.is_empty() => match path.strip_prefix(&format!("{home}/")) {
            Some(rest) => format!("~/{rest}"),
            None => path.to_owned(),
        },
        _ => path.to_owned(),
    }
}
