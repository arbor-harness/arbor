// Where each agent's box goes in the tree: children side by side under their parent, and every
// parent centered over its first and last child.

export const NODE_WIDTH = 232;
export const NODE_HEIGHT = 88;
const GAP_X = 28;
const GAP_Y = 64;

export interface TreeNode {
  id: string;
  children: string[];
}

export function layoutTree(nodes: TreeNode[], root: string): Record<string, { x: number; y: number }> {
  const byId = new Map(nodes.map((node) => [node.id, node]));
  const spans = new Map<string, number>();

  const childrenSpan = (node: TreeNode) =>
    node.children.reduce((sum, child) => sum + span(child), 0) + GAP_X * Math.max(node.children.length - 1, 0);

  /** The width a node's whole subtree needs. */
  const span = (id: string): number => {
    const known = spans.get(id);
    if (known !== undefined) return known;
    const node = byId.get(id);
    const width = node ? Math.max(NODE_WIDTH, childrenSpan(node)) : NODE_WIDTH;
    spans.set(id, width);
    return width;
  };

  const positions: Record<string, { x: number; y: number }> = {};
  const place = (id: string, left: number, depth: number) => {
    const node = byId.get(id);
    if (!node) return;
    let x = left + (span(id) - childrenSpan(node)) / 2;
    for (const child of node.children) {
      place(child, x, depth + 1);
      x += span(child) + GAP_X;
    }
    const first = positions[node.children[0]];
    const last = positions[node.children[node.children.length - 1]];
    positions[id] = {
      x: first && last ? (first.x + last.x) / 2 : left + (span(id) - NODE_WIDTH) / 2,
      y: depth * (NODE_HEIGHT + GAP_Y),
    };
  };
  place(root, 0, 0);
  return positions;
}

/** A stage of the plan, drawn as a band with its agents side by side inside it. */
export interface Lane {
  id: string;
  members: string[];
}

export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

const LANE_PAD_X = 16;
/** Room at the top of a band for its name. */
const LANE_PAD_TOP = 36;
const LANE_PAD_BOTTOM = 16;
/** How tall a band with nobody in it is. */
const LANE_EMPTY = 34;
/** Between the agents stacked in one band. */
const LANE_GAP_Y = 12;
/** Between one band and the next, with room for the line that joins them. */
const LANE_GAP_X = 56;

/**
 * Where everything goes when a team works in stages: the root on the left, then one band per
 * stage from left to right in the order they run, each as tall as the agents stacked in it
 * need. The pane the tree is drawn in is wide and low, which is the shape this makes.
 */
export function layoutLanes(root: string, lanes: Lane[]): { nodes: Record<string, { x: number; y: number }>; lanes: Record<string, Box> } {
  const nodes: Record<string, { x: number; y: number }> = { [root]: { x: 0, y: -NODE_HEIGHT / 2 } };
  const boxes: Record<string, Box> = {};
  let x = NODE_WIDTH + LANE_GAP_X;
  for (const lane of lanes) {
    const height = laneHeight(lane.members.length);
    // Every band is centred on the same line as the root, so the joining lines run straight.
    const y = -height / 2;
    boxes[lane.id] = { x, y, width: LANE_WIDTH, height };
    lane.members.forEach((member, i) => {
      const slot = laneSlot(i);
      nodes[member] = { x: x + slot.x, y: y + slot.y };
    });
    x += LANE_WIDTH + LANE_GAP_X;
  }
  return { nodes, lanes: boxes };
}

/** How wide every band is. */
export const LANE_WIDTH = NODE_WIDTH + 2 * LANE_PAD_X;
/** How far a band put down beside another is put from it. */
export const LANE_STEP = LANE_WIDTH + LANE_GAP_X;

/** How tall a band with this many agents stacked in it is. */
export function laneHeight(count: number): number {
  const inner = count ? count * NODE_HEIGHT + (count - 1) * LANE_GAP_Y : LANE_EMPTY;
  return LANE_PAD_TOP + inner + LANE_PAD_BOTTOM;
}

/** Where the agent at `i` in a band goes, from the band's top left corner. */
export function laneSlot(i: number): { x: number; y: number } {
  return { x: LANE_PAD_X, y: LANE_PAD_TOP + i * (NODE_HEIGHT + LANE_GAP_Y) };
}
