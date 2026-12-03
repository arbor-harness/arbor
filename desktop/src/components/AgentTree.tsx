// A session's agents as a graph: the architect on top, each agent's workers below it. Clicking
// an agent selects it. The same component draws the live tree and the team being designed.
//
// A team being designed is changed in the picture itself: a stage is joined to the one that
// follows it by pulling a line from its side, sent back to an earlier one by pulling a line
// from underneath, and given a worker by dropping the worker on it. A line can be let go
// anywhere on the stage it is meant for, not only on a dot. Everything can be moved to where
// the person wants it, and is kept there. A stage is mostly its workers, so taking hold of a
// worker moves its stage; only let go on another stage does the worker change stages.

import {
  Background,
  BackgroundVariant,
  BaseEdge,
  type Connection,
  Controls,
  type Edge,
  EdgeLabelRenderer,
  type EdgeProps,
  type FinalConnectionState,
  Handle,
  type Node,
  type NodeChangeset,
  type NodeProps,
  Panel,
  Position,
  ReactFlow,
  ReactFlowProvider,
  getSmoothStepPath,
  useConnection,
  useReactFlow,
} from '@xyflow/react';
import { LayoutGrid, Minus, Plus, UserPlus } from 'lucide-react';
import { createContext, memo, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { shortModel } from '../format';
import { type Box, NODE_HEIGHT, NODE_WIDTH, laneSlot, layoutLanes, layoutTree } from '../layout';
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
  /** How many times it may send the work back. Given while designing, where it can be changed on the line. */
  backRounds?: number;
  /** The team is in this stage now. */
  active?: boolean;
  /** Not a step of the plan: agents that are used at any time. Drawn outside the order. */
  loose?: boolean;
}

interface Point {
  x: number;
  y: number;
}

/**
 * What changing the team in the picture does. With this given, the picture is one to work in:
 * its boxes can be moved, its stages joined, and its workers dropped into stages.
 */
export interface TreeDesign {
  /** Where the person put the root and the bands, by id. One not in it is laid out. */
  places: Record<string, Point>;
  /** Something was moved: where the root and every band now are. */
  onPlaces(places: Record<string, Point>): void;
  /** An agent was dropped on a band, or outside them all. */
  onAssign(agent: string, lane: string | null): void;
  /** `to` was joined on after `from`, a stage or the root. */
  onFollow(from: string, to: string): void;
  /** `from` was told to send the work back to `to`, or with null to stop sending it back. */
  onBack(from: string, to: string | null): void;
  /** `from` may send the work back this many times. */
  onRounds(from: string, rounds: number): void;
  /** A stage is wanted: at the end, or after `after` where a line pulled from it was let go. */
  onAddStage(after?: string, at?: Point): void;
  /** A worker is wanted: in a stage, or in none. */
  onAddWorker(lane?: string): void;
  /** Lay everything out afresh. */
  onOrganize(): void;
}

/** What the boxes of a picture being designed need to know. */
const Designing = createContext<{ addWorker(lane: string): void; setRounds(lane: string, rounds: number): void } | null>(null);

type AgentNode = Node<{ item: TreeItem; selected: boolean; joins?: boolean; target?: boolean }, 'agent'>;
type LaneNode = Node<{ lane: TreeLane; selected: boolean; joins?: boolean; target?: boolean }, 'lane'>;

const AgentBox = memo(function AgentBox({ data }: NodeProps<AgentNode>) {
  const { item, selected, joins = false, target = false } = data;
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
    <div className={`agent agent-${item.state} ${selected ? 'is-selected' : ''} ${item.awaiting ? 'is-awaiting' : ''} ${target ? 'is-target' : ''}`}>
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
      <Handle id="side" type="source" position={Position.Right} isConnectable={joins} className={joins ? 'joint' : ''} title={joins ? 'Pull to the stage that comes first' : undefined} />
    </div>
  );
});

const LaneBox = memo(function LaneBox({ data }: NodeProps<LaneNode>) {
  const { lane, selected, joins = false, target = false } = data;
  const designing = useContext(Designing);
  return (
    <div className={`lane ${lane.active ? 'is-active' : ''} ${selected ? 'is-selected' : ''} ${lane.loose ? 'is-loose' : ''} ${target ? 'is-target' : ''}`}>
      {/* Where lines arrive is not a dot of its own: a line is let go anywhere on the stage. */}
      <Handle id="in" type="target" position={Position.Left} isConnectable={joins} />
      <div className="lane-head">
        <span className="lane-title">{lane.title}</span>
        {lane.note && <span className="lane-note">{lane.note}</span>}
        {joins && designing && (
          <button
            type="button"
            className="lane-add nodrag"
            title="Add a worker to this stage"
            aria-label={`Add a worker to ${lane.title}`}
            onClick={(e) => {
              // Not also a click on the stage itself.
              e.stopPropagation();
              designing.addWorker(lane.id);
            }}
          >
            <Plus size={13} />
          </button>
        )}
      </div>
      {lane.members.length === 0 && lane.empty && <div className="lane-empty">{lane.empty}</div>}
      <Handle id="out" type="source" position={Position.Right} isConnectable={joins} className={joins ? 'joint' : ''} title={joins ? 'Pull onto the stage that comes next, or let go on empty ground for a new one' : undefined} />
      {/* Going back leaves from underneath and arrives underneath an earlier band. */}
      <Handle id="back-out" type="source" position={Position.Bottom} style={{ left: '35%' }} isConnectable={joins} className={joins ? 'joint joint-back' : ''} title={joins ? 'Pull onto another stage: the later of the two sends the work back to the earlier when it finds problems' : undefined} />
      <Handle id="back-in" type="target" position={Position.Bottom} style={{ left: '65%' }} isConnectable={joins} />
    </div>
  );
});

const nodeTypes = { agent: AgentBox, lane: LaneBox };

/** The most times a stage may be let send the work back. */
export const MOST_ROUNDS = 20;

type BackLink = Edge<{ rounds: number }, 'back'>;

/**
 * The way back out of a stage while its team is being designed: the same line as in the live
 * picture, with how many times it may be taken set on the line itself.
 */
const BackEdge = memo(function BackEdge({ source, sourceX, sourceY, sourcePosition, targetX, targetY, targetPosition, data }: EdgeProps<BackLink>) {
  const designing = useContext(Designing);
  const [path, x, y] = getSmoothStepPath({ sourceX, sourceY, sourcePosition, targetX, targetY, targetPosition, offset: 30, borderRadius: 14 });
  const rounds = data?.rounds ?? 1;
  const set = (to: number) => designing?.setRounds(source, to);
  return (
    <>
      <BaseEdge path={path} />
      <EdgeLabelRenderer>
        <div className="back-rounds nodrag nopan" style={{ transform: `translate(-50%, -50%) translate(${x}px, ${y}px)` }}>
          <span>back if problems · up to</span>
          <button type="button" aria-label="Fewer times" title="Fewer times" disabled={rounds <= 1} onClick={() => set(rounds - 1)}>
            <Minus size={11} />
          </button>
          <span className="back-rounds-n">{rounds}</span>
          <button type="button" aria-label="More times" title="More times" disabled={rounds >= MOST_ROUNDS} onClick={() => set(rounds + 1)}>
            <Plus size={11} />
          </button>
          <span>{rounds === 1 ? 'time' : 'times'}</span>
        </div>
      </EdgeLabelRenderer>
    </>
  );
});

const edgeTypes = { back: BackEdge };

interface Props {
  items: TreeItem[];
  root: string;
  selected: string | null;
  onSelect(id: string): void;
  /** The stages the team works in. With any, agents are drawn in their stages, in order. */
  lanes?: TreeLane[];
  /** The team is being designed, and the picture is where it is changed. */
  design?: TreeDesign;
}

/** Where a mouse or a finger was when something was let go, on the screen. */
function pointOf(event: MouseEvent | TouchEvent): Point {
  const at = 'changedTouches' in event ? event.changedTouches[0] : event;
  return { x: at.clientX, y: at.clientY };
}

/** Whether a band is a stage of the person's own, which is what can be joined to others. */
const isStage = (id: string) => id.startsWith('stage:');
const stageNumber = (id: string) => Number(id.slice(6));
/** How far outside a box a line may be let go and still be meant for it. */
const NEAR = 14;
const within = (at: Point, box: Box) => at.x >= box.x - NEAR && at.x <= box.x + box.width + NEAR && at.y >= box.y - NEAR && at.y <= box.y + box.height + NEAR;

/** What a line pulled between two things does: `to` comes after `from`, or `from` sends the work back to `to`. */
interface Join {
  back: boolean;
  from: string;
  to: string;
}

export function AgentTree(props: Props) {
  return (
    <ReactFlowProvider>
      <Flow {...props} />
    </ReactFlowProvider>
  );
}

function Flow({ items, root, selected, onSelect, lanes = [], design }: Props) {
  const staged = lanes.length > 0;
  // The picture only needs laying out again when agents come or go, not when one changes state.
  const shape = staged
    ? lanes.map((lane) => `${lane.id}:${lane.members.join(',')}>${lane.backTo ?? ''}`).join('|')
    : items.map((item) => `${item.id}>${item.children.join(',')}`).join('|');
  const placed = useMemo(
    () => (staged ? layoutLanes(root, lanes) : { nodes: layoutTree(items, root), lanes: {} as Record<string, Box> }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [shape, root, staged],
  );
  const flow = useReactFlow();

  // Only a team in stages has anything to arrange: without them the tree arranges itself.
  const arranging = design !== undefined && staged;
  const places = arranging ? design.places : {};
  /** What is being dragged just now, and where it has got to. */
  const [moving, setMoving] = useState<Record<string, Point>>({});
  /** The band a dragged agent would land in if let go, when that is another than its own. */
  const [over, setOver] = useState<string | null>(null);
  /** The agent that has been taken hold of in its band, and how far it has been carried. */
  const [carried, setCarried] = useState<{ id: string; dx: number; dy: number } | null>(null);
  /** Where in the picture it was taken hold of. */
  const heldAt = useRef<Point | null>(null);

  /** Where the root and each band is: where it was put, or else where it was laid out. */
  const rootAt = places[root] ?? placed.nodes[root] ?? { x: 0, y: 0 };
  const boxOf = (id: string): Box => {
    const box = placed.lanes[id] ?? { x: 0, y: 0, width: NODE_WIDTH, height: NODE_HEIGHT };
    return { ...box, ...(places[id] ?? {}) };
  };
  /** The band under a point of the screen. */
  const laneUnder = (screen: Point): string | null => {
    const at = flow.screenToFlowPosition(screen);
    // The last drawn is on top.
    for (const lane of [...lanes].reverse()) {
      const box = boxOf(lane.id);
      if (at.x >= box.x && at.x <= box.x + box.width && at.y >= box.y && at.y <= box.y + box.height) return lane.id;
    }
    return null;
  };
  const laneOf = (agent: string) => lanes.find((lane) => lane.members.includes(agent))?.id ?? null;
  // Until a carried agent is over another band, it is its own band that is being moved, with
  // everything in it. Over another, the band stays and the agent alone goes.
  const shifted = carried && over === null ? laneOf(carried.id) : null;

  /**
   * What a line pulled out of `handle` on `from` and let go on `onto` means, if anything.
   * It is the line that says, not the way it was drawn: from underneath, the later of two
   * stages sends the work back to the earlier whichever it was pulled from; from a side, the
   * stage comes after the other, or after the architect.
   */
  const joinOf = (from: string, handle: string | null | undefined, onto: string): Join | null => {
    if (from === onto) return null;
    if (handle === 'back-out' || handle === 'back-in') {
      if (!isStage(from) || !isStage(onto)) return null;
      return stageNumber(from) > stageNumber(onto) ? { back: true, from, to: onto } : { back: true, from: onto, to: from };
    }
    if (handle === 'in') return isStage(from) && (onto === root || isStage(onto)) ? { back: false, from: onto, to: from } : null;
    return (from === root || isStage(from)) && isStage(onto) ? { back: false, from, to: onto } : null;
  };
  /** The root or the band at a point of the picture, for a line let go there. */
  const thingAt = (at: Point): string | null => {
    for (const lane of [...lanes].reverse()) if (within(at, boxOf(lane.id))) return lane.id;
    return within(at, { ...rootAt, width: NODE_WIDTH, height: NODE_HEIGHT }) ? root : null;
  };
  /** What a line being pulled would join to if let go now. */
  const aim = useConnection((line) => {
    if (!arranging || !line.inProgress) return null;
    const onto = thingAt(line.to);
    return onto && joinOf(line.fromNode.id, line.fromHandle.id, onto) ? onto : null;
  });

  /** The way back that has been picked, by the id of its line. */
  const [picked, setPicked] = useState<string | null>(null);

  const bands: LaneNode[] = lanes.map((lane) => {
    const box = boxOf(lane.id);
    return {
      id: lane.id,
      type: 'lane',
      position: moving[lane.id] ?? (shifted === lane.id && carried ? { x: box.x + carried.dx, y: box.y + carried.dy } : { x: box.x, y: box.y }),
      data: { lane, selected: lane.id === selected, joins: arranging && isStage(lane.id), target: over === lane.id || aim === lane.id },
      width: box.width,
      height: box.height,
      // Its size is known, and saying so is what lets the picture keep where its lines join
      // from one drawing to the next. Without it every drawing forgets them and measures them
      // again, and when drawings come quickly it never does: the lines are gone for good.
      measured: { width: box.width, height: box.height },
      style: { width: box.width, height: box.height },
      // Behind the agents it holds.
      zIndex: 0,
      draggable: arranging,
      selectable: false,
      deletable: false,
    };
  });
  const agents: AgentNode[] = items
    // In stages, only what has a place is drawn: every agent is in a band, or is the root.
    .filter((item) => !staged || placed.nodes[item.id])
    .map((item) => {
      // An agent in a band is placed from the band's corner, and so goes where the band goes.
      const lane = staged ? lanes.find((l) => l.members.includes(item.id)) : undefined;
      const at = lane ? laneSlot(lane.members.indexOf(item.id)) : item.id === root && staged ? rootAt : (placed.nodes[item.id] ?? { x: 0, y: 0 });
      return {
        id: item.id,
        type: 'agent',
        parentId: lane?.id,
        position: moving[item.id] ?? (carried?.id === item.id && shifted === null ? { x: at.x + carried.dx, y: at.y + carried.dy } : at),
        data: { item, selected: item.id === selected, joins: arranging && item.id === root, target: aim === item.id },
        width: NODE_WIDTH,
        height: NODE_HEIGHT,
        // As for the bands: so that where its lines join is kept.
        measured: { width: NODE_WIDTH, height: NODE_HEIGHT },
        // The one being carried goes over everything it passes.
        zIndex: moving[item.id] || (carried?.id === item.id && shifted === null) ? 1000 : 1,
        draggable: arranging && item.state !== 'add',
        selectable: false,
        deletable: false,
      };
    });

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
          // Out of a stage that can send the work back there are two ways, and this is the
          // other one. Said while designing, where the choice is being drawn.
          ...(arranging && at > 0 && steps[at - 1].backTo
            ? { label: 'passes', labelStyle: { fill: '#7fb99a', fontSize: 11.5 }, labelBgStyle: { fill: '#0f1115' }, labelBgPadding: [6, 3] as [number, number], labelBgBorderRadius: 6 }
            : {}),
          focusable: false,
          selectable: false,
          deletable: false,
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
            // While designing, how many times is set on the line; otherwise it is only said.
            ...(arranging && lane.backRounds !== undefined
              ? { type: 'back', data: { rounds: lane.backRounds } }
              : {
                  type: 'smoothstep',
                  pathOptions: { offset: 30, borderRadius: 14 },
                  label: lane.backNote,
                  labelStyle: { fill: '#c9b072', fontSize: 11.5 },
                  labelBgStyle: { fill: '#0f1115' },
                  labelBgPadding: [6, 3] as [number, number],
                  labelBgBorderRadius: 6,
                }),
            className: 'link link-back',
            // While designing, the way back is taken away by picking it and pressing Delete.
            focusable: arranging,
            selectable: arranging,
            deletable: arranging,
            selected: arranging && picked === `back>${lane.id}`,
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
          selectable: false,
          deletable: false,
        }));

  // Where a drag has got to is shown at once, and only becomes the team's when it is let go.
  const onNodesChange = (changes: NodeChangeset<AgentNode | LaneNode>) => {
    // An agent in a band is followed by where the pointer is instead: see `onNodeDrag`.
    const moved = changes
      .getByType('position')
      .flatMap((change) => (change.dragging && change.position && (change.id === root || lanes.some((lane) => lane.id === change.id)) ? [[change.id, change.position] as const] : []));
    if (moved.length > 0) setMoving((was) => ({ ...was, ...Object.fromEntries(moved) }));
  };
  const inBand = (node: Node) => node.type === 'agent' && node.id !== root;
  /** How far the pointer has gone since something was taken hold of, in the picture's own measure. */
  const carriedBy = (event: MouseEvent | TouchEvent) => {
    const at = flow.screenToFlowPosition(pointOf(event));
    const from = heldAt.current ?? at;
    return { dx: at.x - from.x, dy: at.y - from.y };
  };
  /** The band a carried agent is over, if it is another than its own. */
  const otherBand = (event: MouseEvent | TouchEvent, agent: string) => {
    const lane = laneUnder(pointOf(event));
    return lane !== null && lane !== laneOf(agent) ? lane : null;
  };
  const onNodeDragStart = (event: MouseEvent | TouchEvent, node: Node) => {
    if (inBand(node)) heldAt.current = flow.screenToFlowPosition(pointOf(event));
  };
  const onNodeDrag = (event: MouseEvent | TouchEvent, node: Node) => {
    if (!inBand(node)) return;
    setCarried({ id: node.id, ...carriedBy(event) });
    setOver(otherBand(event, node.id));
  };
  const onNodeDragStop = (event: MouseEvent | TouchEvent, node: Node) => {
    setMoving({});
    setOver(null);
    setCarried(null);
    if (!design) return;
    // Moving one thing fixes everything where it is: the rest must not jump when it is next laid out.
    const all: Record<string, Point> = { [root]: rootAt };
    for (const lane of lanes) all[lane.id] = { x: boxOf(lane.id).x, y: boxOf(lane.id).y };
    if (inBand(node)) {
      const by = carriedBy(event);
      heldAt.current = null;
      const other = otherBand(event, node.id);
      if (other) return design.onAssign(node.id, other);
      // Let go anywhere else, it was its band that was moved, and the agent stays in it.
      const own = laneOf(node.id);
      if (!own || Math.hypot(by.dx, by.dy) < 2) return;
      all[own] = { x: all[own].x + by.dx, y: all[own].y + by.dy };
    } else {
      all[node.id] = node.position;
    }
    design.onPlaces(all);
  };

  const join = (how: Join) => {
    if (how.back) design?.onBack(how.from, how.to);
    else design?.onFollow(how.from, how.to);
  };
  /** A line that ends on a dot is given as from where lines leave to where they arrive, whichever end was pulled. */
  const joining = (line: Connection | Edge) => joinOf(line.source, line.sourceHandle, line.target);
  const onConnect = (line: Connection) => {
    const how = joining(line);
    if (how) join(how);
  };
  // A line let go anywhere on a stage joins to it. One pulled from a stage's side and let go
  // on empty ground makes the stage that follows it.
  const onConnectEnd = (event: MouseEvent | TouchEvent, state: FinalConnectionState) => {
    // One that ended on a dot has been joined already.
    if (!design || state.isValid || !state.fromNode) return;
    const from = state.fromHandle?.id;
    const at = flow.screenToFlowPosition(pointOf(event));
    const onto = thingAt(at) ?? state.toNode?.id;
    if (onto) {
      const how = joinOf(state.fromNode.id, from, onto);
      if (how) join(how);
      return;
    }
    if (from !== 'out' && from !== 'side') return;
    // Only a picture the person has arranged has places to keep: otherwise it is laid out.
    design.onAddStage(state.fromNode.id, Object.keys(places).length > 0 ? { x: at.x, y: at.y - 40 } : undefined);
  };
  const designing = useMemo(
    () => (design ? { addWorker: (lane: string) => design.onAddWorker(lane), setRounds: (lane: string, rounds: number) => design.onRounds(lane, rounds) } : null),
    [design],
  );
  const fit = { padding: staged ? 0.22 : 0.14, maxZoom: 1 };
  const arranged = useRef(false);
  arranged.current = Object.keys(places).length > 0;

  useEffect(() => {
    // After the new boxes are on screen, bring the whole tree back into view.
    // Stages need more room around them: the line that leads back runs underneath.
    // Not in a picture the person has arranged: there it stays where they are looking.
    if (arranged.current) return;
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
    <Designing.Provider value={designing}>
    <div ref={pane} className={`tree-fit ${arranging ? 'is-designing' : ''}`}>
    <ReactFlow
      nodes={[...bands, ...agents]}
      edges={edges}
      nodeTypes={nodeTypes}
      edgeTypes={edgeTypes}
      onNodeClick={(_, node) => onSelect(node.id)}
      // The way back belongs to the stage it leaves from.
      onEdgeClick={(_, edge) => arranging && edge.id.startsWith('back>') && onSelect(edge.source)}
      fitView
      fitViewOptions={fit}
      minZoom={0.3}
      maxZoom={1.25}
      nodesDraggable={arranging}
      nodesConnectable={arranging}
      elementsSelectable={arranging}
      onNodesChange={arranging ? onNodesChange : undefined}
      onEdgesChange={(changes) => {
        for (const change of changes.getByType('select')) setPicked((was) => (change.selected ? change.id : was === change.id ? null : was));
      }}
      onNodeDragStart={arranging ? onNodeDragStart : undefined}
      onNodeDrag={arranging ? onNodeDrag : undefined}
      onNodeDragStop={arranging ? onNodeDragStop : undefined}
      onConnect={arranging ? onConnect : undefined}
      onConnectEnd={arranging ? onConnectEnd : undefined}
      isValidConnection={(line) => joining(line) !== null}
      onEdgesDelete={(gone) => gone.forEach((edge) => edge.id.startsWith('back>') && design?.onBack(edge.source, null))}
      deleteKeyCode={['Backspace', 'Delete']}
      connectionRadius={36}
      zoomOnDoubleClick={false}
      forceColorMode="dark"
    >
      <Background variant={BackgroundVariant.Dots} gap={22} size={1} />
      {arranging && <Controls showInteractive={false} position="bottom-left" />}
      {design && (
        <Panel position="top-left" className="tree-tools">
          <button type="button" className="tree-tool" title="Add a stage after the last" onClick={() => design.onAddStage()}>
            <Plus size={13} />
            Stage
          </button>
          <button type="button" className="tree-tool" title="Add a worker, in no stage until it is dropped on one" onClick={() => design.onAddWorker()}>
            <UserPlus size={13} />
            Worker
          </button>
          {arranging && (
            <button
              type="button"
              className="tree-tool"
              title="Lay everything out afresh, in the order the stages run"
              onClick={() => {
                design.onOrganize();
                // Once it has been laid out, bring it all back into view.
                setTimeout(() => void flow.fitView({ ...fit, duration: 250 }), 60);
              }}
            >
              <LayoutGrid size={13} />
              Tidy up
            </button>
          )}
        </Panel>
      )}
    </ReactFlow>
    </div>
    </Designing.Provider>
  );
}
