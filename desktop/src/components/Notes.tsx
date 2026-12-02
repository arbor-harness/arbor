// The architect's progress notes: all of them, in a tab.

import { ago, when } from '../format';
import { useNow } from '../moves';
import type { Card, ProgressNote } from '../types';
import { Prose } from './Prose';

const NO_NOTE_SINCE_RESTART = 'No note yet since this was started again. The earlier ones are below.';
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

/** Every note of the feature, the current one first and then the earlier ones, newest first. */
export function NotesTab({ card }: { card: Card }) {
  useNow();
  const earlier = (card.earlier_notes ?? []).map((entry, index) => ({ entry, index })).reverse();
  const note = card.progress;
  return (
    <div className="notes-tab">
      <div className="notes-column">
        {!note && (
          <article className="notes-entry">
            <p className="notes-empty">{earlier.length ? NO_NOTE_SINCE_RESTART : NO_NOTES}</p>
          </article>
        )}
        {note && (
          <article className="notes-entry" aria-label="Current note">
            <header className="notes-entry-head">
              <span className="notes-title">Where it stands now</span>
              <span className="notes-time" title={new Date(note.at_ms).toLocaleString()}>
                {ago(note.at_ms)}
              </span>
            </header>
            <NoteBody note={note} folder={card.copy?.place ?? card.cwd} />
          </article>
        )}
        {earlier.map(({ entry, index }) => (
          <article key={`${entry.at_ms}-${index}`} className="notes-entry" aria-label="Earlier note">
            <header className="notes-entry-head">
              <span className="notes-time" title={`${ago(entry.at_ms)} · ${new Date(entry.at_ms).toLocaleString()}`}>
                {when(entry.at_ms)}
              </span>
            </header>
            <NoteBody note={entry} folder={card.copy?.place ?? card.cwd} />
          </article>
        ))}
      </div>
    </div>
  );
}
