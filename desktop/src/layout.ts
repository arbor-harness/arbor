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
