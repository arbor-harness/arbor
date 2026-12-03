//! Small things every adapter needs when turning a CLI's JSON into events: lenient field
//! access, and cutting text down to what a transcript should hold.

use serde_json::Value;

use crate::event::{AgentEvent, NoticeLevel};

/// Tool output beyond this is cut: transcripts keep every result in memory.
pub(crate) const MAX_OUTPUT_BYTES: usize = 16 * 1024;
pub(crate) const MAX_SUMMARY_CHARS: usize = 200;

/// What a tool is called on screen. Tools from a tool server arrive as `mcp__server__tool`:
/// the application's own read better as plain words, and another server's as the server and
/// then the tool, each by the name it was given.
pub(crate) fn display_name(tool: &str) -> String {
    let Some(rest) = tool.strip_prefix("mcp__") else {
        return tool.to_owned();
    };
    match rest.split_once("__") {
        Some(("arbor", own)) => {
            let words = own.replace('_', " ");
            let mut letters = words.chars();
            match letters.next() {
                Some(first) => first.to_uppercase().chain(letters).collect(),
                None => tool.to_owned(),
            }
        }
        Some((server, name)) if !server.is_empty() && !name.is_empty() => {
            format!("{server}: {name}")
        }
        _ => tool.to_owned(),
    }
}

/// The first `max` lines of `text`, each with `prefix`, noting how many were left out.
pub(crate) fn prefixed(text: &str, prefix: &str, max: usize) -> String {
    let total = text.lines().count();
    let mut lines: Vec<String> = text
        .lines()
        .take(max)
        .map(|line| format!("{prefix}{line}"))
        .collect();
    if total > max {
        lines.push(format!("… {} more lines", total - max));
    }
    lines.join("\n")
}

/// `path` as seen from `cwd`, when it is inside it.
pub(crate) fn relative<'a>(path: &'a str, cwd: Option<&str>) -> &'a str {
    cwd.and_then(|cwd| path.strip_prefix(cwd))
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path)
}

pub(crate) fn clip(mut text: String) -> String {
    if text.len() > MAX_OUTPUT_BYTES {
        let mut end = MAX_OUTPUT_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let dropped = text.len() - end;
        text.truncate(end);
        text.push_str(&format!("\n… ({dropped} more bytes)"));
    }
    text
}

pub(crate) fn truncate_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

pub(crate) fn notice(level: NoticeLevel, text: &str) -> AgentEvent {
    AgentEvent::Notice {
        level,
        text: text.to_owned(),
    }
}

pub(crate) fn str_of(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// A non-empty string field, owned.
pub(crate) fn owned(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

/// Each of `images` as its kind and its base64, for a CLI that is handed an image that way.
/// One that cannot be read is left out, and said.
pub(crate) fn encoded(
    images: &[crate::images::Attached],
    events: &mut Vec<AgentEvent>,
) -> Vec<(&'static str, String)> {
    images
        .iter()
        .filter_map(|image| match image.encoded() {
            Ok(data) => Some((image.media_type, data)),
            Err(error) => {
                events.push(notice(
                    NoticeLevel::Warn,
                    &format!(
                        "An image was not shown to the agent: {} could not be read ({error}).",
                        image.path.display()
                    ),
                ));
                None
            }
        })
        .collect()
}
