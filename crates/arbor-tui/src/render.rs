//! Turns a transcript into styled, wrapped terminal lines, and keeps track of where the reader
//! has scrolled to.

use arbor_core::event::{NoticeLevel, TextKind, TurnOutcome, TurnSummary};
use arbor_core::transcript::{Answer, Entry, ToolState, Transcript};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Rows of a tool's output shown inline before the rest is summarised as a count.
const TOOL_OUTPUT_ROWS: usize = 5;
/// Rows a tool call's own description may take.
const TOOL_HEADER_ROWS: usize = 3;

/// One agent's transcript as it appears on screen: scroll position plus rendered lines, which
/// are cached per entry because a long transcript is redrawn on every streamed chunk.
#[derive(Debug, Default)]
pub struct View {
    /// Rows scrolled up from the newest line. Zero follows the output as it arrives.
    scroll_back: usize,
    total_rows: usize,
    page_rows: usize,
    width: u16,
    cache: Vec<Cached>,
}

#[derive(Debug)]
struct Cached {
    revision: u64,
    lines: Vec<Line<'static>>,
}

impl View {
    /// The lines to show in an area of `width` by `height`.
    pub fn visible(
        &mut self,
        transcript: &Transcript,
        width: u16,
        height: u16,
    ) -> Vec<Line<'static>> {
        if width != self.width {
            self.cache.clear();
            self.width = width;
        }
        let items = transcript.items();
        self.cache.truncate(items.len());
        for (at, item) in items.iter().enumerate() {
            if self
                .cache
                .get(at)
                .is_some_and(|c| c.revision == item.revision)
            {
                continue;
            }
            let previous = at.checked_sub(1).map(|p| &items[p].entry);
            let cached = Cached {
                revision: item.revision,
                lines: entry_lines(&item.entry, previous, usize::from(width)),
            };
            match self.cache.get_mut(at) {
                Some(slot) => *slot = cached,
                None => self.cache.push(cached),
            }
        }

        let total: usize = self.cache.iter().map(|c| c.lines.len()).sum();
        let height = usize::from(height);
        // While scrolled back, new output must not move what is being read.
        if self.scroll_back > 0 && total > self.total_rows {
            self.scroll_back += total - self.total_rows;
        }
        self.total_rows = total;
        self.page_rows = height;
        self.scroll_back = self.scroll_back.min(total.saturating_sub(height));

        let end = total - self.scroll_back;
        let start = end.saturating_sub(height);
        self.cache
            .iter()
            .flat_map(|c| c.lines.iter())
            .skip(start)
            .take(end - start)
            .cloned()
            .collect()
    }

    pub fn scroll_up(&mut self, rows: usize) {
        let limit = self.total_rows.saturating_sub(self.page_rows);
        self.scroll_back = (self.scroll_back + rows).min(limit);
    }

    pub fn scroll_down(&mut self, rows: usize) {
        self.scroll_back = self.scroll_back.saturating_sub(rows);
    }

    pub fn follow(&mut self) {
        self.scroll_back = 0;
    }

    /// Rows per page, less one so a line of context carries over.
    pub fn page(&self) -> usize {
        self.page_rows.saturating_sub(1).max(1)
    }

    /// Rows below the visible area.
    pub fn rows_below(&self) -> usize {
        self.scroll_back
    }
}

fn entry_lines(entry: &Entry, previous: Option<&Entry>, width: usize) -> Vec<Line<'static>> {
    if width < 8 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    match entry {
        Entry::User { text, .. } => {
            let bold = Style::new().add_modifier(Modifier::BOLD);
            for (row, text) in wrap(&sanitize(text), width - 2).into_iter().enumerate() {
                let marker = if row == 0 { "❯ " } else { "  " };
                lines.push(Line::from(vec![
                    Span::styled(marker, bold.fg(Color::Cyan)),
                    Span::styled(text, bold),
                ]));
            }
        }
        Entry::Text {
            kind,
            text,
            streaming,
        } => {
            let text = sanitize(text);
            let text = text.trim_end();
            if text.is_empty() {
                return Vec::new();
            }
            lines = match kind {
                TextKind::Assistant => markdown_lines(text, width),
                TextKind::Reasoning => {
                    let style = Style::new().add_modifier(Modifier::DIM | Modifier::ITALIC);
                    wrap(text, width)
                        .into_iter()
                        .map(|row| Line::from(Span::styled(row, style)))
                        .collect()
                }
            };
            if *streaming && let Some(last) = lines.last_mut() {
                last.push_span(Span::styled("▌", Style::new().add_modifier(Modifier::DIM)));
            }
        }
        Entry::Tool {
            name,
            summary,
            state,
        } => tool_lines(&mut lines, name, summary, state, width),
        Entry::Notice { level, text } => {
            let (marker, style) = match level {
                NoticeLevel::Info => ("· ", Style::new().add_modifier(Modifier::DIM)),
                NoticeLevel::Warn => ("! ", Style::new().fg(Color::Yellow)),
                NoticeLevel::Error => ("✗ ", Style::new().fg(Color::Red)),
            };
            for (row, text) in wrap(&sanitize(text), width - 2).into_iter().enumerate() {
                let marker = if row == 0 { marker } else { "  " };
                lines.push(Line::from(Span::styled(format!("{marker}{text}"), style)));
            }
        }
        Entry::Asked {
            by,
            question,
            answer,
        } => {
            let style = Style::new().fg(Color::Blue);
            let said = match answer {
                Answer::Pending => "(answering…)".to_owned(),
                Answer::Given { text } => text.clone(),
                Answer::Failed { reason } => format!("(no answer: {reason})"),
            };
            let text = format!("Asked by \"{by}\": {question}\n{said}");
            for (row, text) in wrap(&sanitize(&text), width - 2).into_iter().enumerate() {
                let marker = if row == 0 { "? " } else { "  " };
                lines.push(Line::from(Span::styled(format!("{marker}{text}"), style)));
            }
        }
        Entry::TurnEnd(summary) => lines.push(turn_end_line(summary)),
    }

    // Entries are separated by a blank line, except runs of tool calls, which read as one block.
    let tight = matches!(
        (previous, entry),
        (Some(Entry::Tool { .. }), Entry::Tool { .. })
    );
    if previous.is_some() && !tight && !lines.is_empty() {
        lines.insert(0, Line::default());
    }
    lines
}

fn tool_lines(
    lines: &mut Vec<Line<'static>>,
    name: &str,
    summary: &str,
    state: &ToolState,
    width: usize,
) {
    let color = match state {
        ToolState::Running => Color::Yellow,
        ToolState::AwaitingApproval => Color::Magenta,
        ToolState::Done {
            is_error: false, ..
        } => Color::Green,
        ToolState::Done { is_error: true, .. } => Color::Red,
        ToolState::Abandoned => Color::DarkGray,
    };
    let inner = width - 2;

    let header = format!("{name} {}", sanitize(summary).replace('\n', " "));
    let mut rows = wrap(header.trim_end(), inner);
    if rows.len() > TOOL_HEADER_ROWS {
        rows.truncate(TOOL_HEADER_ROWS);
        if let Some(last) = rows.last_mut() {
            *last = truncate(&format!("{last}…"), inner);
        }
    }
    for (row, text) in rows.into_iter().enumerate() {
        if row > 0 {
            lines.push(Line::from(format!("  {text}")));
            continue;
        }
        // The wrap may have split inside a very long tool name; only then is there no rest.
        let rest = text.strip_prefix(name).unwrap_or_default().to_owned();
        let name = if rest.is_empty() && text != name {
            text
        } else {
            name.to_owned()
        };
        lines.push(Line::from(vec![
            Span::styled("● ", Style::new().fg(color)),
            Span::styled(name, Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(rest),
        ]));
    }

    let dim = Style::new().add_modifier(Modifier::DIM);
    let mut detail = |row: usize, text: String, style: Style| {
        let marker = if row == 0 { "  ⎿ " } else { "    " };
        let text = truncate(&text, inner.saturating_sub(2));
        lines.push(Line::from(Span::styled(format!("{marker}{text}"), style)));
    };
    match state {
        ToolState::Running => {}
        ToolState::AwaitingApproval => detail(
            0,
            "waiting for your approval".to_owned(),
            Style::new().fg(Color::Magenta),
        ),
        ToolState::Abandoned => detail(0, "stopped".to_owned(), dim),
        ToolState::Done { output, is_error } => {
            let style = if *is_error {
                Style::new().fg(Color::Red)
            } else {
                dim
            };
            let output = sanitize(output);
            // Blank lines would use up the few rows there are without saying anything.
            let rows: Vec<&str> = output
                .lines()
                .filter(|row| !row.trim().is_empty())
                .collect();
            if rows.is_empty() {
                detail(0, "(no output)".to_owned(), dim);
                return;
            }
            for (row, text) in rows.iter().take(TOOL_OUTPUT_ROWS).enumerate() {
                detail(row, (*text).to_owned(), style);
            }
            if rows.len() > TOOL_OUTPUT_ROWS {
                let more = rows.len() - TOOL_OUTPUT_ROWS;
                detail(TOOL_OUTPUT_ROWS, format!("… +{more} lines"), dim);
            }
        }
    }
}

/// Agent prose. Only the Markdown that matters most in a terminal is styled: fenced code is
/// set apart and kept unwrapped at word level, and headings are bold.
fn markdown_lines(text: &str, width: usize) -> Vec<Line<'static>> {
    let dim = Style::new().add_modifier(Modifier::DIM);
    let code = Style::new().fg(Color::Cyan);
    let heading = Style::new().add_modifier(Modifier::BOLD);

    let mut lines = Vec::new();
    let mut in_code = false;
    for raw in text.lines() {
        let style = if raw.trim_start().starts_with("```") {
            in_code = !in_code;
            dim
        } else if in_code {
            code
        } else if is_heading(raw) {
            heading
        } else {
            Style::new()
        };
        for row in wrap(raw, width) {
            lines.push(Line::from(Span::styled(row, style)));
        }
    }
    lines
}

fn is_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    (1..=6).contains(&hashes) && line[hashes..].starts_with(' ')
}

fn turn_end_line(summary: &TurnSummary) -> Line<'static> {
    let dim = Style::new().add_modifier(Modifier::DIM);
    let (marker, style) = match summary.outcome {
        TurnOutcome::Completed => ("✓ done", dim),
        TurnOutcome::Interrupted => ("■ interrupted", Style::new().fg(Color::Yellow)),
        TurnOutcome::Failed(_) => ("✗ failed", Style::new().fg(Color::Red)),
    };
    let mut details = String::new();
    if let Some(ms) = summary.duration_ms {
        details.push_str(&format!(" · {}", duration(ms)));
    }
    if summary.input_tokens + summary.output_tokens > 0 {
        details.push_str(&format!(
            " · {} tokens in, {} out",
            count(summary.input_tokens),
            count(summary.output_tokens)
        ));
    }
    Line::from(vec![
        Span::styled(marker, style),
        Span::styled(details, dim),
    ])
}

pub fn duration(ms: u64) -> String {
    match ms / 1000 {
        secs if secs >= 3600 => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
        secs if secs >= 60 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{:.1}s", ms as f64 / 1000.0),
    }
}

/// A token count short enough to read at a glance: 950, 12.3k, 4.1M.
pub fn count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// Word-wrap to `width` columns, breaking words longer than a line.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let options = textwrap::Options::new(width.max(1))
        .break_words(true)
        .word_splitter(textwrap::WordSplitter::NoHyphenation);
    textwrap::wrap(text, options)
        .into_iter()
        .map(|row| row.into_owned())
        .collect()
}

/// Cut to `width` columns, marking the cut.
pub fn truncate(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Text from an agent, cleaned up for a place that has room for a single line.
pub fn one_line(text: &str) -> String {
    sanitize(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Make agent and tool output safe to put on screen: escape sequences and control characters
/// would otherwise move the cursor or recolor the UI.
pub fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\x1b' => match chars.next() {
                // CSI: parameters, then a final byte in @..~
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: runs to BEL or ESC \
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            chars.next_if_eq(&'\\');
                            break;
                        }
                    }
                }
                // Two-character sequence, or a trailing escape.
                _ => {}
            },
            '\n' => out.push('\n'),
            '\t' => out.push_str("    "),
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use arbor_core::AgentEvent;
    use arbor_core::transcript::Sender;

    fn text(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    fn tool(state: ToolState) -> Entry {
        Entry::Tool {
            name: "Bash".into(),
            summary: "cargo test".into(),
            state,
        }
    }

    fn say(transcript: &mut Transcript, item: &str, text: &str) {
        transcript.apply(&AgentEvent::Text {
            item: item.into(),
            kind: TextKind::Assistant,
            text: text.into(),
            parent: None,
        });
    }

    #[test]
    fn escape_sequences_and_control_characters_are_removed() {
        assert_eq!(sanitize("\x1b[1;31mred\x1b[0m"), "red");
        assert_eq!(sanitize("\x1b]0;title\x07after"), "after");
        assert_eq!(sanitize("\x1b]8;;http://x\x1b\\link"), "link");
        assert_eq!(sanitize("a\tb\x08\x00c"), "a    bc");
        assert_eq!(sanitize("one\r\ntwo\rthree"), "one\ntwo\nthree");
        assert_eq!(sanitize("trailing\x1b"), "trailing");
    }

    #[test]
    fn long_tool_output_is_summarised() {
        let output = (1..=8)
            .map(|n| format!("line {n}\n"))
            .collect::<Vec<_>>()
            .join("\n");
        let lines = entry_lines(
            &tool(ToolState::Done {
                output,
                is_error: false,
            }),
            None,
            40,
        );
        assert_eq!(
            text(&lines),
            [
                "● Bash cargo test",
                "  ⎿ line 1",
                "    line 2",
                "    line 3",
                "    line 4",
                "    line 5",
                "    … +3 lines",
            ]
        );
    }

    #[test]
    fn a_tool_waiting_for_approval_says_so() {
        let lines = entry_lines(&tool(ToolState::AwaitingApproval), None, 40);
        assert_eq!(
            text(&lines),
            ["● Bash cargo test", "  ⎿ waiting for your approval"]
        );
    }

    #[test]
    fn nothing_rendered_is_wider_than_the_pane() {
        let long = "word ".repeat(40) + &"x".repeat(100);
        let entries = [
            Entry::User {
                images: Vec::new(),
                text: long.clone(),
                from: Sender::Person,
            },
            Entry::Text {
                kind: TextKind::Assistant,
                text: format!("# Heading\n{long}\n```\n{long}\n```"),
                streaming: false,
            },
            Entry::Tool {
                name: "Bash".into(),
                summary: long.clone(),
                state: ToolState::Done {
                    output: long.clone(),
                    is_error: true,
                },
            },
            Entry::Notice {
                level: NoticeLevel::Warn,
                text: long.clone(),
            },
        ];
        for width in [8, 9, 20, 33, 80] {
            for entry in &entries {
                for line in entry_lines(entry, None, width) {
                    assert!(
                        line.width() <= width,
                        "{:?} is wider than {width}",
                        line.to_string()
                    );
                }
            }
        }
    }

    #[test]
    fn consecutive_tool_calls_form_one_block() {
        let first = tool(ToolState::Running);
        let user = Entry::User {
            images: Vec::new(),
            text: "hi".into(),
            from: Sender::Person,
        };
        assert_eq!(text(&entry_lines(&first, None, 40)), ["● Bash cargo test"]);
        assert_eq!(
            text(&entry_lines(&first, Some(&first), 40)),
            ["● Bash cargo test"]
        );
        assert_eq!(
            text(&entry_lines(&first, Some(&user), 40)),
            ["", "● Bash cargo test"]
        );
    }

    #[test]
    fn the_view_follows_new_output_until_scrolled_back() {
        let mut transcript = Transcript::default();
        for n in 0..10 {
            say(&mut transcript, &format!("m{n}"), &format!("message {n}"));
        }
        let mut view = View::default();
        let shown =
            |view: &mut View, transcript: &Transcript| text(&view.visible(transcript, 40, 4));
        assert_eq!(
            shown(&mut view, &transcript),
            ["", "message 8", "", "message 9"]
        );

        say(&mut transcript, "m10", "message 10");
        assert_eq!(
            shown(&mut view, &transcript),
            ["", "message 9", "", "message 10"]
        );

        view.scroll_up(2);
        let reading = shown(&mut view, &transcript);
        assert_eq!(reading, ["", "message 8", "", "message 9"]);
        say(&mut transcript, "m11", "message 11");
        assert_eq!(shown(&mut view, &transcript), reading);
        assert_eq!(view.rows_below(), 4);

        view.scroll_up(1000);
        assert_eq!(shown(&mut view, &transcript)[0], "message 0");

        view.follow();
        assert_eq!(shown(&mut view, &transcript)[3], "message 11");
    }

    #[test]
    fn a_streaming_entry_is_redrawn_as_it_grows() {
        let mut transcript = Transcript::default();
        let mut view = View::default();
        let delta = |text: &str| AgentEvent::TextDelta {
            item: "m".into(),
            kind: TextKind::Assistant,
            text: text.into(),
            parent: None,
        };
        transcript.apply(&delta("Hel"));
        assert_eq!(text(&view.visible(&transcript, 40, 4)), ["Hel▌"]);
        transcript.apply(&delta("lo"));
        assert_eq!(text(&view.visible(&transcript, 40, 4)), ["Hello▌"]);
        say(&mut transcript, "m", "Hello.");
        assert_eq!(text(&view.visible(&transcript, 40, 4)), ["Hello."]);
    }

    #[test]
    fn counts_and_durations_are_short() {
        assert_eq!(count(950), "950");
        assert_eq!(count(77_922), "77.9k");
        assert_eq!(count(4_100_000), "4.1M");
        assert_eq!(duration(3_704), "3.7s");
        assert_eq!(duration(125_000), "2m 5s");
        assert_eq!(duration(3_720_000), "1h 2m");
    }
}
