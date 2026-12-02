//! A session's agents drawn as an org chart: the root on top, every agent's workers below it.
//!
//! The chart is drawn at its natural size on a canvas of its own and the visible part is then
//! copied to the screen, so a chart larger than its panel scrolls instead of being squeezed.

use arbor_core::tree::{AgentTree, Node, NodeId, NodeState, ROOT};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph, Widget};

use crate::render::{count, one_line, truncate};

/// Border, three lines of text, border.
const BOX_HEIGHT: u16 = 5;
const MIN_BOX_WIDTH: u16 = 20;
const MAX_BOX_WIDTH: u16 = 30;
const GAP_X: u16 = 2;
/// One row between levels, where the connecting lines run.
const GAP_Y: u16 = 1;
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

const DIM: Style = Style::new().add_modifier(Modifier::DIM);

/// Where every node's box goes on the canvas.
#[derive(Debug, PartialEq, Eq)]
pub struct Layout {
    pub box_width: u16,
    pub width: u16,
    pub height: u16,
    /// Top-left corner of each node's box, indexed by node id.
    pub origins: Vec<(u16, u16)>,
}

impl Layout {
    fn rect(&self, node: NodeId) -> Rect {
        let (x, y) = self.origins[node];
        Rect::new(x, y, self.box_width, BOX_HEIGHT)
    }
}

/// Lay the tree out with the widest boxes that fit in `available` columns. When even the
/// narrowest do not fit, the chart is wider than the panel and scrolls.
pub fn layout(tree: &AgentTree, available: u16) -> Layout {
    (MIN_BOX_WIDTH..=MAX_BOX_WIDTH)
        .rev()
        .map(|width| layout_with(tree, width))
        .find(|layout| layout.width <= available)
        .unwrap_or_else(|| layout_with(tree, MIN_BOX_WIDTH))
}

fn layout_with(tree: &AgentTree, box_width: u16) -> Layout {
    let nodes = tree.nodes();
    // The columns each subtree needs. Children always have higher ids than their parent, so
    // walking the ids backwards sees every child before its parent.
    let mut spans = vec![0u16; nodes.len()];
    for id in (0..nodes.len()).rev() {
        spans[id] = children_span(&nodes[id], &spans).max(box_width);
    }
    let mut layout = Layout {
        box_width,
        width: spans[ROOT],
        height: 0,
        origins: vec![(0, 0); nodes.len()],
    };
    place(tree, ROOT, 0, 0, &spans, &mut layout);
    layout
}

fn children_span(node: &Node, spans: &[u16]) -> u16 {
    let gaps = GAP_X * node.children.len().saturating_sub(1) as u16;
    node.children.iter().map(|&child| spans[child]).sum::<u16>() + gaps
}

/// Put `id`'s subtree in the columns starting at `left`: children side by side, and the node
/// itself centered over its first and last child.
fn place(tree: &AgentTree, id: NodeId, left: u16, depth: u16, spans: &[u16], layout: &mut Layout) {
    let node = tree.node(id);
    let mut x = left + (spans[id] - children_span(node, spans)) / 2;
    for &child in &node.children {
        place(tree, child, x, depth + 1, spans, layout);
        x += spans[child] + GAP_X;
    }
    let x = match (node.children.first(), node.children.last()) {
        (Some(&first), Some(&last)) => (layout.origins[first].0 + layout.origins[last].0) / 2,
        _ => left + (spans[id] - layout.box_width) / 2,
    };
    let y = depth * (BOX_HEIGHT + GAP_Y);
    layout.origins[id] = (x, y);
    layout.height = layout.height.max(y + BOX_HEIGHT);
}

/// Rows the whole chart needs.
pub fn height(tree: &AgentTree) -> u16 {
    layout_with(tree, MIN_BOX_WIDTH).height
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// The node reached from `from` by an arrow key: up to its parent, down to its first worker,
/// or sideways to whatever is drawn next to it on its level.
pub fn neighbor(tree: &AgentTree, from: NodeId, direction: Direction) -> Option<NodeId> {
    match direction {
        Direction::Up => tree.node(from).parent,
        Direction::Down => tree.node(from).children.first().copied(),
        Direction::Left | Direction::Right => {
            let level = level_of(tree, depth(tree, from));
            let at = level.iter().position(|&node| node == from)?;
            let next = match direction {
                Direction::Left => at.checked_sub(1)?,
                _ => at + 1,
            };
            level.get(next).copied()
        }
    }
}

fn depth(tree: &AgentTree, mut node: NodeId) -> usize {
    let mut depth = 0;
    while let Some(parent) = tree.node(node).parent {
        node = parent;
        depth += 1;
    }
    depth
}

/// The nodes at `depth`, left to right as drawn.
fn level_of(tree: &AgentTree, depth: usize) -> Vec<NodeId> {
    fn walk(tree: &AgentTree, node: NodeId, remaining: usize, found: &mut Vec<NodeId>) {
        if remaining == 0 {
            found.push(node);
            return;
        }
        for &child in &tree.node(node).children {
            walk(tree, child, remaining - 1, found);
        }
    }
    let mut found = Vec::new();
    walk(tree, ROOT, depth, &mut found);
    found
}

/// Draw the chart into `area`, scrolled as little as needed to keep `selected` in view.
/// Returns where each visible node ended up on screen, for mouse clicks.
pub fn draw(
    frame: &mut Frame,
    area: Rect,
    tree: &AgentTree,
    selected: NodeId,
    tick: usize,
    scroll: &mut (u16, u16),
) -> Vec<(NodeId, Rect)> {
    if area.is_empty() {
        return Vec::new();
    }
    let layout = layout(tree, area.width);
    let mut canvas = Buffer::empty(Rect::new(0, 0, layout.width, layout.height));
    for id in 0..tree.nodes().len() {
        draw_node(&mut canvas, layout.rect(id), tree, id, id == selected, tick);
    }
    for (id, node) in tree.nodes().iter().enumerate() {
        draw_links(&mut canvas, &layout, id, node);
    }

    // A chart smaller than the panel is centered; a larger one scrolls to the selection.
    let focus = layout.rect(selected);
    let (pad_x, scroll_x) = fit(layout.width, area.width, focus.x, focus.width, scroll.0);
    let (_, scroll_y) = fit(layout.height, area.height, focus.y, focus.height, scroll.1);
    *scroll = (scroll_x, scroll_y);

    let screen = frame.buffer_mut();
    for y in 0..area.height.min(layout.height - scroll_y) {
        for x in 0..(area.width - pad_x).min(layout.width - scroll_x) {
            let target = Position::new(area.x + pad_x + x, area.y + y);
            screen[target] = canvas[(scroll_x + x, scroll_y + y)].clone();
        }
    }

    let visible = Rect::new(scroll_x, scroll_y, area.width - pad_x, area.height);
    (0..tree.nodes().len())
        .filter_map(|id| {
            let shown = layout.rect(id).intersection(visible);
            (!shown.is_empty()).then(|| {
                let on_screen = Rect::new(
                    area.x + pad_x + shown.x - scroll_x,
                    area.y + shown.y - scroll_y,
                    shown.width,
                    shown.height,
                );
                (id, on_screen)
            })
        })
        .collect()
}

/// How to show `content` cells in `room` cells along one axis: the padding that centers it when
/// it is smaller, and otherwise the scroll offset nearest `scroll` that keeps `focus` visible.
fn fit(content: u16, room: u16, focus: u16, focus_size: u16, scroll: u16) -> (u16, u16) {
    if content <= room {
        return ((room - content) / 2, 0);
    }
    let mut scroll = scroll.min(content - room);
    if focus < scroll {
        scroll = focus;
    } else if focus + focus_size > scroll + room {
        scroll = (focus + focus_size).saturating_sub(room).min(focus);
    }
    (0, scroll)
}

fn draw_node(
    canvas: &mut Buffer,
    area: Rect,
    tree: &AgentTree,
    id: NodeId,
    selected: bool,
    tick: usize,
) {
    let node = tree.node(id);
    let awaiting = tree.awaiting_approval(id);
    let planned = node.state == NodeState::Planned;

    let border = if selected {
        Style::new().fg(Color::Cyan)
    } else {
        DIM
    };
    let block = Block::bordered()
        // A role nobody is working in yet is only an outline.
        .border_type(if planned {
            BorderType::LightDoubleDashed
        } else {
            BorderType::Rounded
        })
        .border_style(border)
        .padding(Padding::horizontal(1));
    let width = usize::from(area.width.saturating_sub(4));

    let (glyph, glyph_style) = if awaiting {
        (
            "!",
            Style::new().fg(Color::Magenta).add_modifier(Modifier::BOLD),
        )
    } else {
        match node.state {
            NodeState::Planned => ("◌", DIM),
            NodeState::Idle => ("○", DIM),
            NodeState::Working => (SPINNER[tick % SPINNER.len()], Style::new().fg(Color::Cyan)),
            NodeState::Done => ("✓", Style::new().fg(Color::Green)),
            NodeState::Failed => ("✗", Style::new().fg(Color::Red)),
            NodeState::Stopped => ("■", DIM),
        }
    };
    let title_style = match (selected, planned) {
        (true, _) => Style::new().add_modifier(Modifier::BOLD),
        (false, true) => DIM,
        (false, false) => Style::new(),
    };
    let title = truncate(&one_line(&node.title), width.saturating_sub(2));

    // Who it is: its role, unless the title already says so, and the model behind it.
    let role = node.role.as_deref().filter(|role| *role != node.title);
    let model = node.model.as_deref().map(short_model);
    let identity = match (role, model) {
        (Some(role), Some(model)) => format!("{role} · {model}"),
        (Some(one), None) | (None, Some(one)) => one.to_owned(),
        (None, None) => String::new(),
    };

    let (status, status_style) = if awaiting {
        (
            "needs your approval".to_owned(),
            Style::new().fg(Color::Magenta),
        )
    } else {
        match node.state {
            NodeState::Planned => (
                node.description
                    .clone()
                    .unwrap_or_else(|| "not started".into()),
                DIM,
            ),
            NodeState::Idle => ("waiting for you".to_owned(), DIM),
            NodeState::Working => (
                node.activity.clone().unwrap_or_else(|| "working…".into()),
                Style::new(),
            ),
            NodeState::Done => (with_usage("done", node), DIM),
            NodeState::Failed => (with_usage("failed", node), Style::new().fg(Color::Red)),
            NodeState::Stopped => (with_usage("stopped", node), DIM),
        }
    };

    let lines = vec![
        Line::from(vec![
            Span::styled(format!("{glyph} "), glyph_style),
            Span::styled(title, title_style),
        ]),
        Line::styled(truncate(&one_line(&identity), width), DIM),
        Line::styled(truncate(&one_line(&status), width), status_style),
    ];
    Paragraph::new(lines).block(block).render(area, canvas);
}

fn with_usage(word: &str, node: &Node) -> String {
    match node.tokens {
        Some(tokens) => format!("{word} · {} tokens", count(tokens)),
        None => word.to_owned(),
    }
}

/// "claude-small-1" says "claude" once too often next to a column of them.
fn short_model(model: &str) -> &str {
    model.strip_prefix("claude-").unwrap_or(model)
}

/// Connect a node to its workers: a stem from the bottom of its box to a bar in the gap row,
/// and a drop from the bar onto the top of each worker's box.
fn draw_links(canvas: &mut Buffer, layout: &Layout, id: NodeId, node: &Node) {
    if node.children.is_empty() {
        return;
    }
    let center = |node: NodeId| layout.origins[node].0 + layout.box_width / 2;
    let stem = center(id);
    let bar_y = layout.origins[id].1 + BOX_HEIGHT;
    let drops: Vec<u16> = node.children.iter().map(|&child| center(child)).collect();
    let left = stem.min(drops[0]);
    let right = stem.max(drops[drops.len() - 1]);

    let mut put = |x: u16, y: u16, symbol: &str| {
        if let Some(cell) = canvas.cell_mut((x, y)) {
            cell.set_symbol(symbol).set_style(DIM);
        }
    };
    put(stem, bar_y - 1, "┬");
    for x in left..=right {
        let up = x == stem;
        let down = drops.contains(&x);
        let symbol = match (up, down, x > left, x < right) {
            (true, true, true, true) => "┼",
            (true, true, false, true) => "├",
            (true, true, true, false) => "┤",
            (true, true, false, false) => "│",
            (true, false, true, true) => "┴",
            (true, false, false, true) => "╰",
            (true, false, true, false) => "╯",
            (false, true, true, true) => "┬",
            (false, true, false, true) => "╭",
            (false, true, true, false) => "╮",
            _ => "─",
        };
        put(x, bar_y, symbol);
    }
    for x in drops {
        put(x, bar_y + GAP_Y, "┴");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arbor_core::{AgentEvent, Role};

    fn role(name: &str) -> Role {
        Role {
            name: name.into(),
            description: format!("{name} things"),
            instructions: String::new(),
            model: Some("haiku".into()),
            effort: None,
            runs_on: None,
        }
    }

    fn start(tree: &mut AgentTree, id: &str, parent: Option<&str>, title: &str) {
        tree.apply(&AgentEvent::SubagentStarted {
            id: id.into(),
            parent: parent.map(str::to_owned),
            role: None,
            title: title.into(),
            task: None,
            model: None,
        });
    }

    /// The chart as text, the way it appears in a panel of this size.
    fn chart(tree: &AgentTree, width: u16, height: u16, selected: NodeId) -> Vec<String> {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let mut scroll = (0, 0);
        terminal
            .draw(|frame| {
                draw(frame, frame.area(), tree, selected, 0, &mut scroll);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn a_team_is_drawn_as_a_chart() {
        let mut tree = AgentTree::new("architect", &[role("explorer"), role("builder")]);
        tree.apply(&AgentEvent::TurnStarted);
        tree.apply(&AgentEvent::SubagentStarted {
            id: "a1".into(),
            parent: None,
            role: Some("explorer".into()),
            title: "Map the parser".into(),
            task: None,
            model: None,
        });
        // Two boxes of 22 columns and a gap fill the 46 available. The root sits over the middle
        // of its workers, and the role nobody has been given yet is only an outline.
        assert_eq!(
            chart(&tree, 46, 11, ROOT),
            [
                "            ╭────────────────────╮",
                "            │ ⠋ architect        │",
                "            │                    │",
                "            │ working…           │",
                "            ╰──────────┬─────────╯",
                "           ╭───────────┴───────────╮",
                "╭──────────┴─────────╮  ┌╌╌╌╌╌╌╌╌╌╌┴╌╌╌╌╌╌╌╌╌┐",
                "│ ⠋ Map the parser   │  ╎ ◌ builder          ╎",
                "│ explorer · haiku   │  ╎ haiku              ╎",
                "│ working…           │  ╎ builder things     ╎",
                "╰────────────────────╯  └╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌┘",
            ]
        );
    }

    #[test]
    fn boxes_never_overlap_and_parents_sit_over_their_workers() {
        let mut tree = AgentTree::new("architect", &[]);
        for (id, parent) in [
            ("a", None),
            ("b", None),
            ("c", None),
            ("a1", Some("a")),
            ("a2", Some("a")),
            ("c1", Some("c")),
            ("c1x", Some("c1")),
        ] {
            start(&mut tree, id, parent, id);
        }
        for available in [40, 80, 200] {
            let layout = layout(&tree, available);
            let rects: Vec<Rect> = (0..tree.nodes().len()).map(|id| layout.rect(id)).collect();
            for (i, a) in rects.iter().enumerate() {
                assert!(a.right() <= layout.width && a.bottom() <= layout.height);
                for b in &rects[i + 1..] {
                    assert!(a.intersection(*b).is_empty(), "{a:?} overlaps {b:?}");
                }
            }
            for (id, node) in tree.nodes().iter().enumerate() {
                if let (Some(&first), Some(&last)) = (node.children.first(), node.children.last()) {
                    assert!(rects[first].x <= rects[id].x && rects[id].x <= rects[last].x);
                    assert_eq!(rects[first].y, rects[id].y + BOX_HEIGHT + GAP_Y);
                }
            }
        }
    }

    #[test]
    fn boxes_grow_to_use_the_room_there_is() {
        let tree = AgentTree::new("architect", &[role("explorer"), role("builder")]);
        assert_eq!(layout(&tree, 42).box_width, MIN_BOX_WIDTH);
        assert_eq!(layout(&tree, 52).box_width, 25);
        assert_eq!(layout(&tree, 200).box_width, MAX_BOX_WIDTH);
        // Too narrow even for the smallest boxes: the chart keeps its size and scrolls.
        assert_eq!(layout(&tree, 30).width, 42);
    }

    #[test]
    fn a_chart_wider_than_its_panel_scrolls_to_the_selection() {
        let mut tree = AgentTree::new("architect", &[]);
        for id in ["first", "second", "third", "fourth"] {
            start(&mut tree, id, None, id);
        }
        let last = *tree.root().children.last().unwrap();
        let shown = chart(&tree, 44, 11, last);
        assert!(shown[7].contains("fourth"), "{shown:#?}");
        assert!(!shown[7].contains("first"), "{shown:#?}");

        let first = tree.root().children[0];
        let shown = chart(&tree, 44, 11, first);
        assert!(shown[7].contains("first"), "{shown:#?}");
    }

    #[test]
    fn arrow_keys_follow_the_picture() {
        let mut tree = AgentTree::new("architect", &[]);
        for (id, parent) in [
            ("a", None),
            ("b", None),
            ("a1", Some("a")),
            ("b1", Some("b")),
        ] {
            start(&mut tree, id, parent, id);
        }
        let [a, b] = tree.root().children[..] else {
            panic!("two workers expected");
        };
        let (a1, b1) = (tree.node(a).children[0], tree.node(b).children[0]);

        assert_eq!(neighbor(&tree, ROOT, Direction::Down), Some(a));
        assert_eq!(neighbor(&tree, ROOT, Direction::Up), None);
        assert_eq!(neighbor(&tree, a, Direction::Right), Some(b));
        assert_eq!(neighbor(&tree, b, Direction::Right), None);
        assert_eq!(neighbor(&tree, b, Direction::Up), Some(ROOT));
        // Sideways crosses between different parents' workers.
        assert_eq!(neighbor(&tree, a1, Direction::Right), Some(b1));
        assert_eq!(neighbor(&tree, b1, Direction::Left), Some(a1));
    }
}
