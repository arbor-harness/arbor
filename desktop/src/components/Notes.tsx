// The architect's progress notes: the current one beside the agent tree, and all of them in a tab.

import { ago, when } from '../format';
import { useNow } from '../moves';
import type { Card, ProgressNote } from '../types';
import { Prose } from './Prose';

const NO_NOTES = 'No notes yet. The architect notes where the work stands as it goes: what is done and what is left.';

/** One note in full: what is left, then what is done. */
export function NoteBody({ note, folder }: { note: ProgressNote; folder: string }) {
  return (
    <div className="note-body">
      <div>
        <h3 className="note-label">Left</h3>
        <Prose text={note.left || 'Nothing.'} folder={folder} className="note-text" />
      </div>
      <div>
        <h3 className="note-label">Done</h3>
        <Prose text={note.done || 'Nothing yet.'} folder={folder} className="note-text" />
      </div>
    </div>
  );
}

/** The current note, always in view beside the agent tree. */
export function NotesPane({ card, onOpenAll }: { card: Card; onOpenAll: () => void }) {
  useNow();
  const earlier = (card.earlier_notes ?? []).length;
  const note = card.progress;
  return (
    <aside className="notes-pane" aria-label="Notes">
      <header className="notes-head">
        <span className="notes-title">Notes</span>
        {note && (
          <span className="notes-time" title={new Date(note.at_ms).toLocaleString()}>
            noted {ago(note.at_ms)}
          </span>
        )}
      </header>
      <div className="notes-scroll">
        {note ? <NoteBody note={note} folder={card.cwd} /> : <p className="notes-empty">{NO_NOTES}</p>}
      </div>
      {earlier > 0 && (
        <footer className="notes-foot">
          <button type="button" className="notes-more" onClick={onOpenAll}>
            {earlier} earlier {earlier === 1 ? 'note' : 'notes'}
          </button>
        </footer>
      )}
    </aside>
  );
}

/** Every note of the feature, the current one first and then the earlier ones, newest first. */
export function NotesTab({ card }: { card: Card }) {
  useNow();
  const earlier = (card.earlier_notes ?? []).map((entry, index) => ({ entry, index })).reverse();
  const note = card.progress;
  return (
    <div className="notes-tab">
      <div className="notes-column">
        {!note && <p className="notes-empty">{NO_NOTES}</p>}
        {note && (
          <article className="notes-entry" aria-label="Current note">
            <header className="notes-entry-head">
              <span className="notes-title">Where it stands now</span>
              <span className="notes-time" title={new Date(note.at_ms).toLocaleString()}>
                {ago(note.at_ms)}
              </span>
            </header>
            <NoteBody note={note} folder={card.cwd} />
          </article>
        )}
        {earlier.map(({ entry, index }) => (
          <article key={`${entry.at_ms}-${index}`} className="notes-entry" aria-label="Earlier note">
            <header className="notes-entry-head">
              <span className="notes-time" title={`${ago(entry.at_ms)} · ${new Date(entry.at_ms).toLocaleString()}`}>
                {when(entry.at_ms)}
              </span>
            </header>
            <NoteBody note={entry} folder={card.cwd} />
          </article>
        ))}
      </div>
    </div>
  );
}
