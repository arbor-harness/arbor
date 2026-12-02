// A session's agents as a graph: the architect on top, each agent's workers below it. Clicking
// an agent selects it. The same component draws the live tree and the team being designed.

import {
  Background,
  BackgroundVariant,
  type Edge,
  Handle,
  type Node,
  type NodeProps,
  Position,
  ReactFlow,
  ReactFlowProvider,
  useReactFlow,
} from '@xyflow/react';
import { Plus } from 'lucide-react';
import { memo, useEffect, useMemo } from 'react';
import { shortModel } from '../format';
import { NODE_HEIGHT, NODE_WIDTH, layoutTree } from '../layout';
import type { NodeState } from '../types';
import { NodeMark } from './ui';

export interface TreeItem {
  id: string;
  parent: string | null;
  children: string[];
  title: string;
  role: string | null;
  model: string | null;
  /** `add` is the tile that adds a worker while designing a team. */
  state: NodeState | 'add';
  status: string;
  awaiting?: boolean;
}

type AgentNode = Node<{ item: TreeItem; selected: boolean }, 'agent'>;

const AgentBox = memo(function AgentBox({ data }: NodeProps<AgentNode>) {
  const { item, selected } = data;
  if (item.state === 'add') {
    return (
      <div className="agent agent-add">
        <Handle type="target" position={Position.Top} isConnectable={false} />
        <Plus size={15} />
        <span>{item.title}</span>
      </div>
    );
  }
  const identity = [item.role !== item.title ? item.role : null, shortModel(item.model)].filter(Boolean).join(' · ');
  return (
    <div className={`agent agent-${item.state} ${selected ? 'is-selected' : ''} ${item.awaiting ? 'is-awaiting' : ''}`}>
      <Handle type="target" position={Position.Top} isConnectable={false} />
      <div className="agent-head">
        <span className="agent-mark">
          <NodeMark state={item.state} awaiting={item.awaiting} />
        </span>
        <span className="agent-title" title={item.title}>
          {item.title}
        </span>
      </div>
      <div className="agent-identity">{identity || ' '}</div>
      <div className="agent-status" title={item.status}>
        {item.awaiting ? 'Needs your approval' : item.status}
      </div>
      <Handle type="source" position={Position.Bottom} isConnectable={false} />
    </div>
  );
});

const nodeTypes = { agent: AgentBox };

interface Props {
  items: TreeItem[];
  root: string;
  selected: string | null;
  onSelect(id: string): void;
}

export function AgentTree(props: Props) {
  return (
    <ReactFlowProvider>
      <Flow {...props} />
    </ReactFlowProvider>
  );
}

function Flow({ items, root, selected, onSelect }: Props) {
  // The picture only needs laying out again when agents come or go, not when one changes state.
  const shape = items.map((item) => `${item.id}>${item.children.join(',')}`).join('|');
  const positions = useMemo(
    () => layoutTree(items, root),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [shape, root],
  );

  const nodes: AgentNode[] = items.map((item) => ({
    id: item.id,
    type: 'agent',
    position: positions[item.id] ?? { x: 0, y: 0 },
    data: { item, selected: item.id === selected },
    width: NODE_WIDTH,
    height: NODE_HEIGHT,
    draggable: false,
    selectable: false,
  }));
  const edges: Edge[] = items
    .filter((item) => item.parent !== null)
    .map((item) => ({
      id: `${item.parent}>${item.id}`,
      source: item.parent!,
      target: item.id,
      type: 'smoothstep',
      // A moving line into every agent that is busy.
      animated: item.state === 'working',
      className: `link link-${item.state}`,
      focusable: false,
    }));

  const flow = useReactFlow();
  useEffect(() => {
    // After the new boxes are on screen, bring the whole tree back into view.
    const frame = requestAnimationFrame(() => void flow.fitView({ padding: 0.14, maxZoom: 1, duration: 250 }));
    return () => cancelAnimationFrame(frame);
  }, [shape, flow]);

  return (
    <ReactFlow
      nodes={nodes}
      edges={edges}
      nodeTypes={nodeTypes}
      onNodeClick={(_, node) => onSelect(node.id)}
      fitView
      fitViewOptions={{ padding: 0.14, maxZoom: 1 }}
      minZoom={0.3}
      maxZoom={1.25}
      nodesDraggable={false}
      nodesConnectable={false}
      elementsSelectable={false}
      zoomOnDoubleClick={false}
      forceColorMode="dark"
    >
      <Background variant={BackgroundVariant.Dots} gap={22} size={1} />
    </ReactFlow>
  );
}
