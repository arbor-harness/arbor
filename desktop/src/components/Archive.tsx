// What was put away: the features that are done and off the board, to look back through.
//
// A feature leaves the board by itself once it has been done for a while. Nothing it came to
// is lost with that: its brief, its notes, what it shipped and its conversation (as a story,
// without the working) are all here, by the week it was done in.

import { useEffect, useMemo, useState } from 'react';
import { Archive as ArchiveIcon, ArchiveRestore, ArrowLeft, Folder, GitCommitHorizontal, Search, Trash2 } from 'lucide-react';
import { folderName, latestShipped, span, ticketName } from '../format';
import { useStore } from '../store';
import type { Card, StoryLine } from '../types';
import { ShippedLinks } from './Feature';
import { NotesTab } from './Notes';
import { SpendTab } from './Spend';
import { Prose } from './Prose';
import { Button, Chip, Spinner } from './ui';

const DAY = 24 * 60 * 60_000;

/**
 * When a feature was done, as nearly as can be told: when it arrived in the done column; for one
 * from before arrivals were noted, when its agents last noted or shipped anything; and failing
 * all that, when it was put away.
 */
export function doneAt(card: Card): number {
  const last = card.moves[card.moves.length - 1];
  if (last?.column === 'done') return last.at_ms;
  const active = [...card.earlier_notes, ...(card.progress ? [card.progress] : []), ...card.shipped].map((one) => one.at_ms);
  return active.length ? Math.max(...active) : (card.archived?.at_ms ?? 0);
}

/** The Monday a moment's week began on, at midnight. */
function weekOf(ms: number): number {
  const day = new Date(ms);
  day.setHours(0, 0, 0, 0);
  day.setDate(day.getDate() - ((day.getDay() + 6) % 7));
  return day.getTime();
}

function weekName(start: number): string {
  const weeks = Math.round((weekOf(Date.now()) - start) / (7 * DAY));
  if (weeks === 0) return 'This week';
  if (weeks === 1) return 'Last week';
  const day = new Date(start);
  const year = day.getFullYear() === new Date().getFullYear() ? undefined : 'numeric';
  return `Week of ${day.toLocaleDateString(undefined, { month: 'long', day: 'numeric', year })}`;
}

/** Everything a feature is remembered by, in small letters, to look for words in. */
function remembered(card: Card): string {
  return [
    card.title,
    card.description,
    card.ticket ?? '',
    card.cwd,
    ...[...card.earlier_notes, ...(card.progress ? [card.progress] : [])].flatMap((note) => [note.done, note.left]),
    card.archived?.report ?? '',
    ...(card.archived?.changed ?? []),
    ...card.shipped.flatMap((shipped) => [shipped.label, shipped.url]),
  ]
    .join('\n')
    .toLowerCase();
}

/** How long done features stay on the board: whether they are archived by themselves, and after how many days. */
function Rule() {
  const after = useStore((s) => s.archiveAfterDays);
  const send = useStore((s) => s.send);
  // What is being typed, which is not a number of days at every keystroke.
  const [typed, setTyped] = useState(after === null ? '' : String(after));
  useEffect(() => setTyped(after === null ? '' : String(after)), [after]);
  const set = (text: string) => {
    setTyped(text);
    const days = Number(text);
    if (/^\d+$/.test(text.trim()) && days >= 1 && days <= 3650 && days !== after) send({ type: 'set_archive_after', days });
  };
  return (
    <div className="archive-days" title="Counted from the moment a feature was marked done">
      <label className="check">
        <input type="checkbox" checked={after !== null} onChange={(event) => send({ type: 'set_archive_after', days: event.target.checked ? 7 : null })} />
        <span>Archive what is done after</span>
      </label>
      <input
        type="number"
        min={1}
        max={3650}
        aria-label="Days a done feature stays on the board"
        value={typed}
        disabled={after === null}
        onChange={(event) => set(event.target.value)}
        // Left empty or at nought, it goes back to what is in force.
        onBlur={() => setTyped(after === null ? '' : String(after))}
      />
      <span>{after === 1 ? 'day' : 'days'}</span>
    </div>
  );
}

export function Archive({ card }: { card?: number }) {
  const archived = useStore((s) => s.archived);
  const open = archived.find((one) => one.id === card);
  return open ? <Archived key={open.id} card={open} /> : <ArchiveList />;
}

function ArchiveList() {
  const archived = useStore((s) => s.archived);
  const done = useStore((s) => s.cards.filter((card) => card.column === 'done').length);
  const after = useStore((s) => s.archiveAfterDays);
  const send = useStore((s) => s.send);
  const ask = useStore((s) => s.ask);
  const view = useStore((s) => s.open);
  const [query, setQuery] = useState('');

  const weeks = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const found = words.length === 0 ? archived : archived.filter((card) => words.every((word) => remembered(card).includes(word)));
    const byWeek = new Map<number, Card[]>();
    for (const card of [...found].sort((a, b) => doneAt(b) - doneAt(a))) {
      const week = weekOf(doneAt(card));
      byWeek.set(week, [...(byWeek.get(week) ?? []), card]);
    }
    return [...byWeek.entries()];
  }, [archived, query]);

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Archive</h1>
          <p className="page-sub">
            Features that are done leave the board after a while and are kept here: what was asked for, the notes, what shipped, and the conversation without its working.
          </p>
        </div>
        <div className="archive-rule">
          <Rule />
          {done > 0 && (
            <Button
              icon={<ArchiveIcon size={14} />}
              title="Put every feature in the done column away now"
              onClick={() =>
                ask({
                  title: `Archive ${done === 1 ? 'the feature' : `all ${done} features`} in Done?`,
                  body: 'They leave the board and are kept here. What each one’s agents ran and read along the way is let go to save room; what they said, reported, noted and shipped is kept. A feature can be brought back to the board.',
                  action: 'Archive',
                  run: () => send({ type: 'archive_done' }),
                })
              }
            >
              Archive {done} done now
            </Button>
          )}
        </div>
      </header>

      <div className="archive">
        {archived.length > 0 && (
          <label className="archive-search">
            <Search size={14} />
            <input type="search" value={query} placeholder="Look for words in titles, briefs, notes, reports and what shipped" onChange={(event) => setQuery(event.target.value)} />
          </label>
        )}
        {archived.length === 0 && (
          <div className="schedules-empty">
            <ArchiveIcon size={26} />
            <p>
              Nothing is archived yet. {after === null ? 'A feature goes here when you archive it from its page; nothing is archived by itself as things are set.' : `A feature goes here by itself ${after === 1 ? 'a day' : `${after} days`} after it was marked done, or when you archive it from its page.`}
            </p>
          </div>
        )}
        {archived.length > 0 && weeks.length === 0 && <p className="archive-none">Nothing archived mentions that.</p>}
        {weeks.map(([week, cards]) => (
          <section key={week} className="archive-week">
            <h2>
              {weekName(week)}
              <span>
                {cards.length} feature{cards.length === 1 ? '' : 's'}
              </span>
            </h2>
            {cards.map((card) => (
              <button type="button" key={card.id} className="archive-row" onClick={() => view({ kind: 'archive', card: card.id })}>
                <span className="archive-row-what">
                  <span className="archive-row-title">{card.title}</span>
                  <span className="archive-row-came">{card.progress?.done || card.archived?.report || card.description}</span>
                </span>
                <span className="archive-row-facts">
                  {card.shipped.length > 0 && (
                    <span title={latestShipped(card.shipped).map((shipped) => shipped.label).join('\n')}>
                      <GitCommitHorizontal size={12} />
                      {card.shipped.length} shipped
                    </span>
                  )}
                  <span title={card.cwd}>
                    <Folder size={12} />
                    {folderName(card.cwd)}
                  </span>
                  <span title={new Date(doneAt(card)).toLocaleString()}>{new Date(doneAt(card)).toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' })}</span>
                </span>
              </button>
            ))}
          </section>
        ))}
      </div>
    </div>
  );
}

/** One feature that was put away, with everything kept of it. */
function Archived({ card }: { card: Card }) {
  const send = useStore((s) => s.send);
  const ask = useStore((s) => s.ask);
  const view = useStore((s) => s.open);
  const backend = useStore((s) => s.backend);
  const [story, setStory] = useState<StoryLine[] | null>(null);
  useEffect(() => {
    let live = true;
    void backend
      ?.readStory(card.id)
      .then((lines) => live && setStory(lines))
      .catch(() => live && setStory([]));
    return () => {
      live = false;
    };
  }, [backend, card.id]);

  const made = card.moves[0]?.at_ms;
  const done = doneAt(card);
  const changed = card.archived?.changed ?? [];
  return (
    <div className="feature">
      <header className="feature-head">
        <button type="button" className="icon-btn" onClick={() => view({ kind: 'archive' })} aria-label="Back to the archive">
          <ArrowLeft size={17} />
        </button>
        <div className="feature-title">
          <h1>{card.title || 'Untitled feature'}</h1>
          <div className="feature-chips">
            <Chip title={new Date(done).toLocaleString()}>Done {new Date(done).toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric', year: 'numeric' })}</Chip>
            {made !== undefined && done > made && <Chip title="From when it was made to when it was done">Took {span(done - made)}</Chip>}
            <Chip title={card.cwd}>
              <Folder size={11} />
              <span className="mono">{card.cwd}</span>
            </Chip>
            {card.ticket && <Chip title={card.ticket}>{ticketName(card.ticket)}</Chip>}
          </div>
        </div>
        <div className="feature-actions">
          <Button icon={<ArchiveRestore size={14} />} title="Put it back in the board’s done column, to read in full or work on again" onClick={() => send({ type: 'restore_card', id: card.id })}>
            Bring back to the board
          </Button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Delete this feature"
            title="Delete this feature and everything kept of it"
            onClick={() =>
              ask({
                title: `Delete "${card.title}"?`,
                body: 'Its brief, notes and conversation go for good. What it shipped stays where it was shipped.',
                action: 'Delete',
                danger: true,
                run: () => {
                  send({ type: 'delete_card', id: card.id });
                  view({ kind: 'archive' });
                },
              })
            }
          >
            <Trash2 size={16} />
          </button>
        </div>
      </header>
      {card.shipped.length > 0 && <ShippedLinks shipped={card.shipped} />}

      <div className="archived">
        <section>
          <h2>What was asked for</h2>
          <Prose text={card.description || 'Nothing was written.'} folder={card.cwd} className="note-text" />
        </section>
        {card.archived?.report && (
          <section>
            <h2>What its architect said at the end</h2>
            <Prose text={card.archived.report} folder={card.cwd} className="note-text" />
          </section>
        )}
        <section>
          <h2>Notes</h2>
          <NotesTab card={card} />
        </section>
        {changed.length > 0 && (
          <section>
            <h2>Files changed</h2>
            <ul className="archived-changed mono">
              {changed.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
          </section>
        )}
        <section>
          <h2>Spend</h2>
          <SpendTab card={card} />
        </section>
        <section>
          <h2>The conversation</h2>
          {story === null ? (
            <Spinner size={14} />
          ) : story.length === 0 ? (
            <p className="archive-none">Nothing was kept of it.</p>
          ) : (
            <div className="story">
              {story.map((line, at) => (
                <div key={at} className={`story-line is-${line.teller}`}>
                  <span className="story-who">{TELLER[line.teller](line.name)}</span>
                  {line.teller === 'changed' ? <span className="mono">{line.text}</span> : <Prose text={line.text} folder={card.cwd} className="note-text" />}
                </div>
              ))}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}

const TELLER: Record<StoryLine['teller'], (name?: string) => string> = {
  person: (name) => (name ? `Session ${name}` : 'You'),
  architect: () => 'Architect',
  worker: (name) => name ?? 'Worker',
  note: () => 'Note',
  changed: () => 'Changed',
  arbor: () => 'Arbor',
};
