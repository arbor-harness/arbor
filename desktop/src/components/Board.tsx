import {
  DndContext,
  type DragEndEvent,
  DragOverlay,
  type DragStartEvent,
  PointerSensor,
  closestCorners,
  useDroppable,
  useSensor,
  useSensors,
} from '@dnd-kit/core';
import { SortableContext, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable';
import { CSS } from '@dnd-kit/utilities';
import { Clock, ExternalLink, Folder, Play, Plus, Ticket, Users, X } from 'lucide-react';
import { useRef, useState } from 'react';
import { ago, count, folderName, shortModel, ticketName } from '../format';
import { moveVerb, movesTitle, useNow } from '../moves';
import { projectOf, projectsOf } from '../projects';
import { shortProvider } from '../team';
import { useStore } from '../store';
import { COLUMNS, type Card, type Column, type RunView } from '../types';
import { Button, ToneDot, runTone, toneLabel, workingLine } from './ui';

export function Board() {
  const cards = useStore((s) => s.cards);
  const runs = useStore((s) => s.runs);
  const project = useStore((s) => s.project);
  const removeProject = useStore((s) => s.removeProject);
  const added = useStore((s) => s.addedProjects);
  // What this board shows. A drop is still worked out among every card, since a card's place in
  // its column is counted there.
  const shown = project === null ? cards : cards.filter((c) => projectOf(c.cwd) === project);
  const moveCard = useStore((s) => s.moveCard);
  const ask = useStore((s) => s.ask);
  const toast = useStore((s) => s.toast);
  const send = useStore((s) => s.send);
  const setNewFeatureOpen = useStore((s) => s.setNewFeatureOpen);
  const [dragging, setDragging] = useState<Card | null>(null);
  // Re-render now and then so that each card's "5 min ago" keeps up.
  useNow();
  // A small movement must pass before a press becomes a drag, so that a click opens the card.
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 6 } }));

  const onDragStart = (event: DragStartEvent) => setDragging(cards.find((c) => `card:${c.id}` === event.active.id) ?? null);

  const onDragEnd = ({ active, over }: DragEndEvent) => {
    setDragging(null);
    const card = cards.find((c) => `card:${c.id}` === active.id);
    if (!card || !over) return;

    // Dropped on a column: last in it. Dropped on a card: take that card's place.
    let column: Column;
    let position: number | null = null;
    const target = String(over.id);
    if (target.startsWith('column:')) {
      column = target.slice(7) as Column;
      if (column === card.column) return;
    } else {
      const onto = cards.find((c) => `card:${c.id}` === target);
      if (!onto || onto.id === card.id) return;
      column = onto.column;
      const column_cards = cards.filter((c) => c.column === column);
      const others = column_cards.filter((c) => c.id !== card.id);
      const movingDown = card.column === column && column_cards.indexOf(card) < column_cards.indexOf(onto);
      position = others.indexOf(onto) + (movingDown ? 1 : 0);
    }

    const run = runs[card.id];
    if (column === 'backlog' && run?.live) {
      toast('warn', 'Its agents are still running. Stop them before putting it back in the backlog.');
      return;
    }
    if (column === 'done' && run?.live) {
      ask({
        title: 'Mark as done?',
        body: `"${card.title}" still has agents running. Marking it done stops them.`,
        action: 'Stop agents and mark done',
        run: () => moveCard(card.id, column, position),
      });
      return;
    }
    moveCard(card.id, column, position);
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
            <ColumnView key={column.id} column={column} cards={shown.filter((c) => c.column === column.id)} runs={runs} />
          ))}
        </div>
        <DragOverlay dropAnimation={null}>{dragging && <CardFace card={dragging} run={runs[dragging.id]} lifted />}</DragOverlay>
      </DndContext>
    </div>
  );
}

function ColumnView({ column, cards, runs }: { column: (typeof COLUMNS)[number]; cards: Card[]; runs: Record<number, RunView> }) {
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
        <SortableContext items={cards.map((c) => `card:${c.id}`)} strategy={verticalListSortingStrategy}>
          {cards.map((card) => (
            <SortableCard key={card.id} card={card} run={runs[card.id]} />
          ))}
        </SortableContext>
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

function SortableCard({ card, run }: { card: Card; run: RunView | undefined }) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: `card:${card.id}` });
  const open = useStore((s) => s.open);
  // A drag ends with a click on the card under the pointer. That click must not open it.
  const wasDragged = useRef(false);
  if (isDragging) wasDragged.current = true;
  return (
    <div
      ref={setNodeRef}
      style={{ transform: CSS.Translate.toString(transform), transition }}
      className={isDragging ? 'card-slot is-dragging' : 'card-slot'}
      {...attributes}
      {...listeners}
      onClick={() => {
        if (wasDragged.current) wasDragged.current = false;
        else open({ kind: 'feature', card: card.id });
      }}
    >
      <CardFace card={card} run={run} />
    </div>
  );
}

function CardFace({ card, run, lifted }: { card: Card; run: RunView | undefined; lifted?: boolean }) {
  const send = useStore((s) => s.send);
  const providers = useStore((s) => s.providers);
  const tone = runTone(run);
  const workers = card.team.workers;
  const tokens = run?.nodes.reduce((sum, node) => sum + (node.tokens ?? 0), 0) ?? 0;
  const agents = run ? run.nodes.filter((n) => n.state !== 'planned').length : 0;
  const moves = card.moves ?? [];
  const last = moves[moves.length - 1];
  return (
    <article className={`card ${lifted ? 'is-lifted' : ''} ${tone === 'approval' ? 'needs-approval' : ''}`}>
      <h3 className="card-title">{card.title}</h3>
      {card.description && <p className="card-desc">{card.description}</p>}

      {run && tone !== 'none' && (
        <div className={`card-status status-${tone}`}>
          <ToneDot tone={tone} />
          <span className="card-status-text">
            {tone === 'approval'
              ? `Approve ${run.approvals[0].tool}?`
              : tone === 'working'
                ? workingLine(run)
                : tone === 'interrupted'
                  ? 'Cut off when Arbor closed'
                  : (run.headline ?? toneLabel(tone))}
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
        <span className="card-meta" title={card.cwd}>
          <Folder size={12} />
          {folderName(card.cwd)}
        </span>
        <span className="card-meta" title={workers.length ? workers.map((w) => `${w.name} (${w.model ?? 'default model'})`).join(', ') : 'The architect decides what help it needs'}>
          <Users size={12} />
          {workers.length ? `Architect + ${workers.length}` : 'Architect decides'}
        </span>
        {card.ticket && (
          <span className="card-meta" title={`For the ticket ${card.ticket}`}>
            <Ticket size={12} />
            {ticketName(card.ticket)}
          </span>
        )}
        {card.shipped.length > 0 && (
          <span className="card-meta card-shipped" title={`Shipped:\n${card.shipped.map((link) => link.label).join('\n')}`}>
            <ExternalLink size={12} />
            {card.shipped.length} shipped
          </span>
        )}
        {agents > 1 && <span className="card-meta">{agents} agents</span>}
        {tokens > 0 && <span className="card-meta">{count(tokens)} tok</span>}
        {providers.length > 1 && <span className="card-meta card-provider">{shortProvider(providers, card.team.provider)}</span>}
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
