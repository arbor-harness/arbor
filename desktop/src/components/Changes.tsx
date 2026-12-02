// What a feature has changed in its folder, read the way a pull request is: file by file, the
// lines taken out and the lines put in.

import { ChevronDown, ChevronRight, RefreshCw } from 'lucide-react';
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react';
import { useStore } from '../store';
import type { Card, ChangeScope, Changes as ChangesRead, FileChange, RunView } from '../types';
import { Button, Spinner } from './ui';

/** A file that changed by more lines than this starts folded away. */
const FOLD_OVER = 600;

interface Choice {
  key: string;
  label: string;
  scope: ChangeScope;
  /** What to say when there is nothing in it. */
  nothing: string;
}

/** What can be looked at: all of the feature's work, what is not committed, and each commit it shipped. */
function choicesFor(card: Card): Choice[] {
  const choices: Choice[] = [];
  if (card.started_from) {
    choices.push({
      key: 'since',
      label: 'Everything since this feature started',
      scope: { kind: 'since', commit: card.started_from },
      nothing: 'Nothing in this folder has changed since the feature was started.',
    });
  }
  choices.push({ key: 'uncommitted', label: 'Not committed yet', scope: { kind: 'uncommitted' }, nothing: 'Nothing here is waiting to be committed.' });
  for (const link of [...card.shipped].reverse()) {
    const id = /\/commits?\/([0-9a-f]{7,64})$/i.exec(link.url)?.[1];
    if (id) choices.push({ key: `commit:${id}`, label: `Shipped: ${link.label}`, scope: { kind: 'commit', id }, nothing: 'This commit changed no files.' });
  }
  return choices;
}

type Loaded = { status: 'loading' } | { status: 'shown'; changes: ChangesRead } | { status: 'failed'; reason: string };

export function Changes({ card, run, footer }: { card: Card; run: RunView | undefined; footer?: ReactNode }) {
  const backend = useStore((s) => s.backend);
  const choices = useMemo(() => choicesFor(card), [card]);
  const [picked, setPicked] = useState<string | null>(null);
  const choice = choices.find((c) => c.key === picked) ?? choices[0];
  const [loaded, setLoaded] = useState<Loaded>({ status: 'loading' });
  const [reading, setReading] = useState(false);
  const [reloads, setReloads] = useState(0);
  /** Files folded or unfolded by hand, by path. */
  const [folded, setFolded] = useState<Record<string, boolean>>({});
  /** What is on screen, as it arrived, to tell when a later reading says anything new. */
  const shown = useRef('');
  const diffs = useRef<HTMLDivElement>(null);

  // Other changes start from nothing; reading the same ones again keeps them on screen meanwhile.
  useEffect(() => {
    setLoaded({ status: 'loading' });
    setFolded({});
    shown.current = '';
  }, [card.cwd, choice.key]);

  const scope = JSON.stringify(choice.scope);
  useEffect(() => {
    if (!backend) return;
    let current = true;
    setReading(true);
    backend
      .readChanges(card.cwd, JSON.parse(scope) as ChangeScope)
      .then((changes) => {
        if (!current) return;
        // The same again must not redraw a long page under whoever is reading it.
        const arrived = JSON.stringify(changes);
        if (arrived !== shown.current) {
          shown.current = arrived;
          setLoaded({ status: 'shown', changes });
        }
      })
      .catch((error: unknown) => {
        if (!current) return;
        shown.current = '';
        setLoaded({ status: 'failed', reason: typeof error === 'string' ? error : error instanceof Error ? error.message : String(error) });
      })
      .finally(() => current && setReading(false));
    return () => {
      current = false;
    };
  }, [backend, card.cwd, scope, reloads]);

  // While agents work the folder keeps changing, and what a commit changed never does.
  const working = run?.live === true && (run.status === 'working' || run.nodes.some((node) => node.state === 'working'));
  const moving = choice.scope.kind !== 'commit';
  useEffect(() => {
    if (!moving) return;
    // Once more as the work stops, for what the last moments of it changed.
    if (!working) return setReloads((n) => n + 1);
    const timer = setInterval(() => setReloads((n) => n + 1), 5000);
    return () => clearInterval(timer);
  }, [working, moving]);

  const files = loaded.status === 'shown' ? loaded.changes.files : [];
  const added = files.reduce((sum, file) => sum + file.added, 0);
  const removed = files.reduce((sum, file) => sum + file.removed, 0);
  const isFolded = (file: FileChange) => folded[file.path] ?? file.added + file.removed > FOLD_OVER;
  const show = (at: number) => {
    setFolded((now) => ({ ...now, [files[at].path]: false }));
    // After it has unfolded.
    requestAnimationFrame(() => diffs.current?.querySelector(`[data-file="${at}"]`)?.scrollIntoView({ block: 'start' }));
  };

  return (
    <div className="changes">
      <header className="changes-head">
        <select value={choice.key} onChange={(event) => setPicked(event.target.value)} aria-label="Which changes to show">
          {choices.map((c) => (
            <option key={c.key} value={c.key}>
              {c.label}
            </option>
          ))}
        </select>
        {loaded.status === 'shown' && (
          <span className="changes-sum">
            {files.length === 1 ? '1 file' : `${files.length} files`}
            <span className="diff-added">+{added}</span>
            <span className="diff-removed">−{removed}</span>
          </span>
        )}
        {loaded.status === 'shown' && (
          <span className="changes-root mono" title={`The repository these are in: ${loaded.changes.root}`}>
            {loaded.changes.root}
          </span>
        )}
        <span className="changes-tools">
          {reading && <Spinner size={12} />}
          <Button small icon={<RefreshCw size={13} />} onClick={() => setReloads(reloads + 1)} title="Read the changes again">
            Refresh
          </Button>
        </span>
      </header>

      {loaded.status === 'loading' && (
        <p className="changes-wait">
          <Spinner size={12} /> Reading the changes…
        </p>
      )}
      {loaded.status === 'failed' && <p className="changes-wait">{loaded.reason}</p>}
      {loaded.status === 'shown' && files.length === 0 && <p className="changes-wait">{choice.nothing}</p>}
      {loaded.status === 'shown' && files.length > 0 && (
        <div className="changes-body">
          <nav className="changes-files" aria-label="Changed files">
            {files.map((file, at) => (
              <button type="button" key={file.path} onClick={() => show(at)} title={file.path}>
                <StatusMark status={file.status} />
                <span className="changes-file-name">
                  <span className="changes-file-dir">{dirOf(file.path)}</span>
                  {nameOf(file.path)}
                </span>
                <Counts file={file} />
              </button>
            ))}
            {loaded.changes.truncated && <p className="changes-more">There are more changed files than are shown here.</p>}
          </nav>
          <div className="changes-diffs" ref={diffs}>
            {files.map((file, at) => (
              <FileDiff key={file.path} at={at} file={file} folded={isFolded(file)} onFold={(fold) => setFolded((now) => ({ ...now, [file.path]: fold }))} />
            ))}
          </div>
        </div>
      )}
      {footer}
    </div>
  );
}

function dirOf(path: string): string {
  return path.slice(0, path.lastIndexOf('/') + 1);
}

function nameOf(path: string): string {
  return path.slice(path.lastIndexOf('/') + 1);
}

const STATUS = {
  added: { letter: 'A', label: 'Added' },
  deleted: { letter: 'D', label: 'Deleted' },
  modified: { letter: 'M', label: 'Changed' },
  renamed: { letter: 'R', label: 'Renamed' },
} as const;

function StatusMark({ status }: { status: FileChange['status'] }) {
  return (
    <span className={`diff-status diff-status-${status}`} title={STATUS[status].label} aria-label={STATUS[status].label}>
      {STATUS[status].letter}
    </span>
  );
}

function Counts({ file }: { file: FileChange }) {
  if (file.binary) return <span className="diff-counts">binary</span>;
  return (
    <span className="diff-counts">
      {file.added > 0 && <span className="diff-added">+{file.added}</span>}
      {file.removed > 0 && <span className="diff-removed">−{file.removed}</span>}
    </span>
  );
}

function FileDiff({ at, file, folded, onFold }: { at: number; file: FileChange; folded: boolean; onFold(fold: boolean): void }) {
  return (
    <section className="diff-file" data-file={at}>
      <button type="button" className="diff-file-head" aria-expanded={!folded} onClick={() => onFold(!folded)}>
        {folded ? <ChevronRight size={14} /> : <ChevronDown size={14} />}
        <StatusMark status={file.status} />
        <span className="diff-file-path mono">
          {file.old_path && <span className="diff-file-was">{file.old_path} → </span>}
          {file.path}
        </span>
        <Counts file={file} />
      </button>
      {!folded && <FileLines file={file} />}
    </section>
  );
}

function FileLines({ file }: { file: FileChange }) {
  if (file.binary) return <p className="diff-note">Not text, so there are no lines to show.</p>;
  if (file.hunks.length === 0) {
    const why = file.truncated
      ? 'Too large to show here.'
      : file.status === 'renamed'
        ? 'Renamed, with nothing in it changed.'
        : file.status === 'added'
          ? 'An empty file.'
          : 'Nothing in it changed, only what the file may do.';
    return <p className="diff-note">{why}</p>;
  }
  return (
    <div className="diff-lines mono">
      {file.hunks.map((hunk, h) => {
        let old = hunk.old_start;
        let now = hunk.new_start;
        return (
          <div className="diff-hunk" key={h}>
            {(h > 0 || hunk.old_start > 1 || hunk.section) && (
              <div className="diff-line diff-gap">
                <span className="diff-no" />
                <span className="diff-no" />
                <span className="diff-text">{hunk.section || '⋯'}</span>
              </div>
            )}
            {hunk.lines.map((line, l) => {
              const mark = line[0];
              if (mark === '\\') {
                return (
                  <div className="diff-line diff-remark" key={l}>
                    <span className="diff-no" />
                    <span className="diff-no" />
                    <span className="diff-text">{line.slice(2)}</span>
                  </div>
                );
              }
              const kind = mark === '+' ? 'add' : mark === '-' ? 'remove' : 'same';
              return (
                <div className={`diff-line diff-${kind}`} key={l}>
                  <span className="diff-no">{kind === 'add' ? '' : old++}</span>
                  <span className="diff-no">{kind === 'remove' ? '' : now++}</span>
                  <span className="diff-text" data-mark={kind === 'add' ? '+' : kind === 'remove' ? '−' : ' '}>
                    {line.slice(1)}
                  </span>
                </div>
              );
            })}
          </div>
        );
      })}
      {file.truncated && <p className="diff-note">This file changed more than is shown here.</p>}
    </div>
  );
}
