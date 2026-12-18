import {
  DndContext,
  type DragEndEvent,
  DragOverlay,
  type DragStartEvent,
  PointerSensor,
  TouchSensor,
  closestCorners,
  useDraggable,
  useDroppable,
  useSensor,
  useSensors,
} from '@dnd-kit/core';
import { Clock, ExternalLink, Folder, Play, Plus, Ticket, Timer, Users, Workflow, X } from 'lucide-react';
import { useRef, useState } from 'react';
import { ago, count, folderName, latestShipped, shortModel, ticketName } from '../format';
import { moveVerb, movesTitle, newestFirst, takenLabel, takenTitle, timeTaken, useNow } from '../moves';
import { projectOf, projectsOf } from '../projects';
import { LOCAL, planLine, shortLead } from '../team';
import { useStore } from '../store';
import { COLUMNS, type Card, type Column, type RunView } from '../types';
import { Button, ToneDot, backgroundLine, runTone, toneLabel, workingLine } from './ui';

export function Board() {
  const cards = useStore((s) => s.cards);
  const runs = useStore((s) => s.runs);
  const project = useStore((s) => s.project);
  const removeProject = useStore((s) => s.removeProject);
  const added = useStore((s) => s.addedProjects);
  const shown = project === null ? cards : cards.filter((c) => projectOf(c.cwd) === project);
  const moveCard = useStore((s) => s.moveCard);
  const ask = useStore((s) => s.ask);
  const toast = useStore((s) => s.toast);
  const send = useStore((s) => s.send);
  const setNewFeatureOpen = useStore((s) => s.setNewFeatureOpen);
  const [dragging, setDragging] = useState<Card | null>(null);
  // Re-render now and then so that each card's "5 min ago" and "45m so far" keep up.
  const now = useNow();
  // A small movement must pass before a press becomes a drag, so that a click opens the card.
  const pointer = useSensor(PointerSensor, { activationConstraint: { distance: 6 } });
  // Under a finger a card is picked up by holding it, so that a swipe still scrolls the board.
  const touch = useSensor(TouchSensor, { activationConstraint: { delay: 350, tolerance: 8 } });
  const sensors = useSensors(FINGER ? touch : pointer);

  const onDragStart = (event: DragStartEvent) => setDragging(cards.find((c) => `card:${c.id}` === event.active.id) ?? null);

  const onDragEnd = ({ active, over }: DragEndEvent) => {
    setDragging(null);
    const card = cards.find((c) => `card:${c.id}` === active.id);
    if (!card || !over) return;

    // A card has no place of its own to be dropped at: a column keeps its cards in the order they
    // arrived, so a card dropped on another column goes to the top of it.
    const column = String(over.id).slice('column:'.length) as Column;
    if (column === card.column) return;

    const run = runs[card.id];
    // Back to the backlog stops its agents without asking: nothing is lost, and it can be
    // continued from where they were.
    if (column === 'backlog' && run?.live) toast('info', `Stopped the agents working on "${card.title}".`);
    if (column === 'done' && run?.live) {
      ask({
        title: 'Mark as done?',
        body: `"${card.title}" still has agents running. Marking it done stops them.`,
        action: 'Stop agents and mark done',
        run: () => moveCard(card.id, column, null),
      });
      return;
    }
    moveCard(card.id, column, null);
  };

  // Removing a project takes its features with it, so ask first when it has any. The folder on
  // disk is left alone.
  const remove = (folder: string) => {
    if (shown.length === 0) return removeProject(folder);
    const live = shown.filter((c) => runs[c.id]?.live).length;
    const features = shown.length === 1 ? 'its feature' : `its ${shown.length} features`;
    const stops = live === 0 ? '' : `, and stops the agents still running on ${live === 1 ? 'one of them' : `${live} of them`}`;
    ask({
      title: 'Remove this project?',
      body: `This deletes ${features} and what their agents said${stops}. The folder and its files stay as they are.`,
      action: 'Remove project',
      danger: true,
      run: () => {
        for (const card of shown) send({ type: 'delete_card', id: card.id });
        removeProject(folder);
      },
    });
  };

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>{project === null ? 'Board' : (projectsOf(cards, added, project).find((p) => p.folder === project)?.name ?? project)}</h1>
          <p className={`page-sub ${project === null ? '' : 'mono'}`}>{project ?? 'Describe a feature, give it a team, and drag it into progress.'}</p>
        </div>
        <span className="page-space" />
        {project !== null && (
          <Button icon={<X size={15} />} onClick={() => remove(project)}>
            Remove project
          </Button>
        )}
        <Button variant="primary" icon={<Plus size={15} />} onClick={() => setNewFeatureOpen(true)}>
          New feature
        </Button>
      </header>

      <DndContext sensors={sensors} collisionDetection={closestCorners} onDragStart={onDragStart} onDragEnd={onDragEnd} onDragCancel={() => setDragging(null)}>
        <div className="board">
          {COLUMNS.map((column) => (
            <ColumnView key={column.id} column={column} cards={newestFirst(shown.filter((c) => c.column === column.id))} runs={runs} now={now} />
          ))}
        </div>
        <DragOverlay dropAnimation={null}>{dragging && <CardFace card={dragging} run={runs[dragging.id]} now={now} lifted />}</DragOverlay>
      </DndContext>
    </div>
  );
}

function ColumnView({ column, cards, runs, now }: { column: (typeof COLUMNS)[number]; cards: Card[]; runs: Record<number, RunView>; now: number }) {
  const { setNodeRef, isOver } = useDroppable({ id: `column:${column.id}` });
  const setNewFeatureOpen = useStore((s) => s.setNewFeatureOpen);
  return (
    <section className={`column ${isOver ? 'is-over' : ''}`}>
      <header className="column-head">
        <span className={`column-pip pip-${column.id}`} />
        <h2>{column.label}</h2>
        <span className="column-count">{cards.length}</span>
      </header>
      <div className="column-body" ref={setNodeRef}>
        {cards.map((card) => (
          <DraggableCard key={card.id} card={card} run={runs[card.id]} now={now} />
        ))}
        {cards.length === 0 &&
          (column.id === 'backlog' ? (
            <button type="button" className="column-empty is-action" onClick={() => setNewFeatureOpen(true)}>
              <Plus size={15} />
              Describe a feature
            </button>
          ) : (
            <div className="column-empty">{column.hint}</div>
          ))}
      </div>
    </section>
  );
}

/** Whether this screen is worked with a finger rather than a pointer. */
const FINGER = typeof matchMedia === 'function' && matchMedia('(pointer: coarse)').matches;

function DraggableCard({ card, run, now }: { card: Card; run: RunView | undefined; now: number }) {
  // The card itself stays where it is while its likeness is dragged; only columns take a drop.
  const { attributes, listeners, setNodeRef, isDragging } = useDraggable({ id: `card:${card.id}` });
  const open = useStore((s) => s.open);
  // A drag ends with a click on the card under the pointer. That click must not open it.
  const wasDragged = useRef(false);
  if (isDragging) wasDragged.current = true;
  return (
    <div
      ref={setNodeRef}
      className={isDragging ? 'card-slot is-dragging' : 'card-slot'}
      {...attributes}
      {...listeners}
      onClick={() => {
        if (wasDragged.current) wasDragged.current = false;
        else open({ kind: 'feature', card: card.id });
      }}
    >
      <CardFace card={card} run={run} now={now} />
    </div>
  );
}

function CardFace({ card, run, now, lifted }: { card: Card; run: RunView | undefined; now: number; lifted?: boolean }) {
  const send = useStore((s) => s.send);
  const providers = useStore((s) => s.providers);
  // About to start: its architect is choosing which workflow it follows.
  const choosing = useStore((s) => s.choosing.includes(card.id));
  // The workflow its team was laid out by, if it was and that one is still kept.
  const workflow = useStore((s) => s.workflows.find((w) => w.id === card.team.workflow));
  const tone = runTone(run, card.column === 'done');
  const workers = card.team.workers;
  const tokens = run?.nodes.reduce((sum, node) => sum + (node.tokens ?? 0), 0) ?? 0;
  const agents = run ? run.nodes.filter((n) => n.state !== 'planned').length : 0;
  const moves = card.moves ?? [];
  const last = moves[moves.length - 1];
  const taken = timeTaken(card, now);
  return (
    <article className={`card ${lifted ? 'is-lifted' : ''} ${tone === 'approval' ? 'needs-approval' : ''}`}>
      <h3 className="card-title">{card.title}</h3>
      {card.description && <p className="card-desc">{card.description}</p>}

      {choosing && (
        <div className="card-status status-working">
          <ToneDot tone="working" />
          <span className="card-status-text">Architect is choosing a workflow</span>
        </div>
      )}
      {!choosing && run && tone !== 'none' && (
        <div className={`card-status status-${tone}`}>
          <ToneDot tone={tone} />
          <span className="card-status-text">
            {tone === 'approval'
              ? `Approve ${run.approvals[0].tool}?`
              : tone === 'working'
                ? workingLine(run)
                : tone === 'background'
                  ? backgroundLine(run)
                  : tone === 'interrupted'
                    ? 'Cut off when Arbor closed'
                    : (run.headline ?? (card.column === 'done' && tone === 'ended' ? 'Done' : toneLabel(tone)))}
          </span>
        </div>
      )}
      {card.progress?.left && (
        <p className="card-left" title={`Done: ${card.progress.done}\nLeft: ${card.progress.left}`}>
          Left: {card.progress.left}
        </p>
      )}

      <footer className="card-foot">
        {last && (
          <span className="card-meta card-moved" title={movesTitle(moves)}>
            <Clock size={12} />
            {moveVerb(last, moves.length === 1)} {ago(last.at_ms)}
          </span>
        )}
        {taken !== null && (
          <span className="card-meta card-taken" title={takenTitle(card, taken)}>
            <Timer size={12} />
            {takenLabel(card, taken)}
          </span>
        )}
        <span className="card-meta" title={card.cwd}>
          <Folder size={12} />
          {folderName(card.cwd)}
        </span>
        <span className="card-meta" title={workers.length ? workers.map((w) => `${w.name} (${w.model ?? 'default model'})`).join(', ') : 'The architect decides what help it needs'}>
          <Users size={12} />
          {workers.length ? `Architect + ${workers.length}` : card.team.choose_workflow ? 'Architect picks a workflow' : 'Architect decides'}
        </span>
        {workflow && (
          <span className="card-meta" title={`Laid out by your workflow “${workflow.name}”: ${planLine(workflow.team.stages)}`}>
            <Workflow size={12} />
            {workflow.name}
          </span>
        )}
        {card.ticket && (
          <span className="card-meta" title={`For the ticket ${card.ticket}`}>
            <Ticket size={12} />
            {ticketName(card.ticket)}
          </span>
        )}
        {card.shipped.length > 0 && (
          <span className="card-meta card-shipped" title={`Shipped:\n${latestShipped(card.shipped).map((link) => link.label).join('\n')}`}>
            <ExternalLink size={12} />
            {card.shipped.length} shipped
          </span>
        )}
        {agents > 1 && <span className="card-meta">{agents} agents</span>}
        {tokens > 0 && <span className="card-meta">{count(tokens)} tok</span>}
        {(providers.length > 1 || card.team.provider === LOCAL) && <span className="card-meta card-provider">{shortLead(providers, card.team)}</span>}
        {card.team.architect_model && <span className="card-meta">{shortModel(card.team.architect_model)}</span>}
        {card.column === 'backlog' && !run?.live && (
          <button
            type="button"
            className="card-start"
            title="Start this feature"
            // Pressing the button must neither open the card nor start a drag.
            onPointerDown={(event) => event.stopPropagation()}
            onClick={(event) => {
              event.stopPropagation();
              send({ type: 'start_card', id: card.id });
            }}
          >
            <Play size={11} fill="currentColor" />
            Start
          </button>
        )}
      </footer>
    </article>
  );
}
