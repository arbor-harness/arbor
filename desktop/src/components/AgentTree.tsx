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
import { memo, useEffect, useMemo, useRef } from 'react';
import { shortModel } from '../format';
import { NODE_HEIGHT, NODE_WIDTH, layoutLanes, layoutTree } from '../layout';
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

/** A stage of the team's plan, drawn as a band around the agents that share it. */
export interface TreeLane {
  id: string;
  title: string;
  /** Beside the title: "round 2". */
  note?: string;
  /** The agents in it, by id, left to right. */
  members: string[];
  /** What to say in a band with nobody in it. */
  empty?: string;
  /** The band the work goes back to when this stage finds problems, and what to say of it. */
  backTo?: string;
  backNote?: string;
  /** The team is in this stage now. */
  active?: boolean;
  /** Not a step of the plan: agents that are used at any time. Drawn outside the order. */
  loose?: boolean;
}

type AgentNode = Node<{ item: TreeItem; selected: boolean }, 'agent'>;
type LaneNode = Node<{ lane: TreeLane; selected: boolean }, 'lane'>;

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
      {/* Where the line to the first stage leaves from, when the team works in stages. */}
      <Handle id="side" type="source" position={Position.Right} isConnectable={false} />
    </div>
  );
});

const LaneBox = memo(function LaneBox({ data }: NodeProps<LaneNode>) {
  const { lane, selected } = data;
  return (
    <div className={`lane ${lane.active ? 'is-active' : ''} ${selected ? 'is-selected' : ''} ${lane.loose ? 'is-loose' : ''}`}>
      <Handle id="in" type="target" position={Position.Left} isConnectable={false} />
      <div className="lane-head">
        <span className="lane-title">{lane.title}</span>
        {lane.note && <span className="lane-note">{lane.note}</span>}
      </div>
      {lane.members.length === 0 && lane.empty && <div className="lane-empty">{lane.empty}</div>}
      <Handle id="out" type="source" position={Position.Right} isConnectable={false} />
      {/* Going back leaves from underneath and arrives underneath an earlier band. */}
      <Handle id="back-out" type="source" position={Position.Bottom} style={{ left: '35%' }} isConnectable={false} />
      <Handle id="back-in" type="target" position={Position.Bottom} style={{ left: '65%' }} isConnectable={false} />
    </div>
  );
});

const nodeTypes = { agent: AgentBox, lane: LaneBox };

interface Props {
  items: TreeItem[];
  root: string;
  selected: string | null;
  onSelect(id: string): void;
  /** The stages the team works in. With any, agents are drawn in their stages, in order. */
  lanes?: TreeLane[];
}

export function AgentTree(props: Props) {
  return (
    <ReactFlowProvider>
      <Flow {...props} />
    </ReactFlowProvider>
  );
}

function Flow({ items, root, selected, onSelect, lanes = [] }: Props) {
  const staged = lanes.length > 0;
  // The picture only needs laying out again when agents come or go, not when one changes state.
  const shape = staged
    ? lanes.map((lane) => `${lane.id}:${lane.members.join(',')}>${lane.backTo ?? ''}`).join('|')
    : items.map((item) => `${item.id}>${item.children.join(',')}`).join('|');
  const placed = useMemo(
    () => (staged ? layoutLanes(root, lanes) : { nodes: layoutTree(items, root), lanes: {} }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [shape, root, staged],
  );

  const bands: LaneNode[] = lanes.map((lane) => {
    const box = placed.lanes[lane.id] ?? { x: 0, y: 0, width: NODE_WIDTH, height: NODE_HEIGHT };
    return {
      id: lane.id,
      type: 'lane',
      position: { x: box.x, y: box.y },
      data: { lane, selected: lane.id === selected },
      width: box.width,
      height: box.height,
      style: { width: box.width, height: box.height },
      // Behind the agents it holds.
      zIndex: 0,
      draggable: false,
      selectable: false,
    };
  });
  const agents: AgentNode[] = items
    // In stages, only what has a place is drawn: every agent is in a band, or is the root.
    .filter((item) => !staged || placed.nodes[item.id])
    .map((item) => ({
      id: item.id,
      type: 'agent',
      position: placed.nodes[item.id] ?? { x: 0, y: 0 },
      data: { item, selected: item.id === selected },
      width: NODE_WIDTH,
      height: NODE_HEIGHT,
      zIndex: 1,
      draggable: false,
      selectable: false,
    }));

  const steps = lanes.filter((lane) => !lane.loose);
  const edges: Edge[] = staged
    ? [
        // Along the stages in order…
        ...steps.map((lane, at) => ({
          id: `to>${lane.id}`,
          source: at === 0 ? root : steps[at - 1].id,
          sourceHandle: at === 0 ? 'side' : 'out',
          target: lane.id,
          targetHandle: 'in',
          type: 'smoothstep',
          animated: lane.active === true,
          className: `link ${lane.active ? 'link-working' : 'link-step'}`,
          focusable: false,
        })),
        // …and back from a stage that sends the work back, underneath the others.
        ...steps
          .filter((lane) => lane.backTo && steps.some((other) => other.id === lane.backTo))
          .map((lane) => ({
            id: `back>${lane.id}`,
            source: lane.id,
            sourceHandle: 'back-out',
            target: lane.backTo!,
            targetHandle: 'back-in',
            type: 'smoothstep',
            pathOptions: { offset: 30, borderRadius: 14 },
            label: lane.backNote,
            labelStyle: { fill: '#c9b072', fontSize: 11.5 },
            labelBgStyle: { fill: '#0f1115' },
            labelBgPadding: [6, 3] as [number, number],
            labelBgBorderRadius: 6,
            className: 'link link-back',
            focusable: false,
          })),
      ]
    : items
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
    // Stages need more room around them: the line that leads back runs underneath.
    const frame = requestAnimationFrame(() => void flow.fitView({ padding: staged ? 0.22 : 0.14, maxZoom: 1, duration: 250 }));
    return () => cancelAnimationFrame(frame);
  }, [shape, flow, staged]);

  // The pane the tree is drawn in changes size when something appears above it, such as a
  // notice across the top of the feature: bring the tree back into view when it does.
  const pane = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const element = pane.current;
    if (!element || typeof ResizeObserver === 'undefined') return;
    let frame = 0;
    const watching = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => void flow.fitView({ padding: staged ? 0.22 : 0.14, maxZoom: 1 }));
    });
    watching.observe(element);
    return () => {
      cancelAnimationFrame(frame);
      watching.disconnect();
    };
  }, [flow, staged]);

  return (
    <div ref={pane} className="tree-fit">
    <ReactFlow
      nodes={[...bands, ...agents]}
      edges={edges}
      nodeTypes={nodeTypes}
      onNodeClick={(_, node) => onSelect(node.id)}
      fitView
      fitViewOptions={{ padding: staged ? 0.22 : 0.14, maxZoom: 1 }}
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
    </div>
  );
}
