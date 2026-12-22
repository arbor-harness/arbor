// What is read every so often with no model: a read-only tool of a tool server, a web address,
// or a command that prints. Only what is new in it is put to a model, in one turn, which says
// for each item whether to ignore it, note it, add it to a run already known, or start work.

import { ChevronDown, ChevronRight, ExternalLink, FolderOpen, Pencil, Play, Plus, Radar, Square, Trash2 } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { effortOn, usualModel } from '../models';
import { useDictation } from '../dictation';
import { useStore } from '../store';
import { LOCAL, firstProvider, inOrder, providerLabel, rememberedFolder, rememberedMode } from '../team';
import type { PermissionMode, Server, Watch, WatchCounts, WatchDraft, WatchFolder, WatchHappened, WatchLogged, WatchModel, WatchReading, WatchRun, WatchSetUp, WatchSource, WatchSourceDraft, WatchStart, WatchStored, WatchTry, WatchVerdict, WatchWords } from '../types';
import { Modal } from './Dialogs';
import { SpeechArea, useAfterSpeech } from './Dictation';
import { EffortPicker, ModelPicker } from './Models';
import { Prose } from './Prose';
import { DayList, type DayRow, FolderField, PermissionField, ago, lasted, shortFolder, until, useNow } from './Schedules';
import { type Row, Rows, begun, rowsProblem } from './Servers';
import { Button, Field, Spinner } from './ui';

const VERDICT: Record<WatchVerdict, string> = {
  waiting: 'Waiting for triage',
  missed: 'Missed',
  ignore: 'Ignored',
  note: 'Noted',
  join: 'Part of a run',
  start: 'Started work',
};
/** What triage can say of an item, and so what it can be told it should have said. */
const SAID: WatchVerdict[] = ['ignore', 'note', 'join', 'start'];
const HAPPENED: Record<WatchHappened, string> = { appeared: 'Appeared', changed: 'Changed', went: 'Went away' };
const TROUBLE: Record<NonNullable<Watch['trouble']>['kind'], string> = {
  unreachable: 'Cannot be reached',
  sign_in: 'Sign-in ran out',
  too_often: 'Asked too often',
  no_fit: 'Reading no longer fits',
  refused: 'May not be read',
};
const RUN_STATE: Record<WatchRun['state'], string> = { waiting: 'Waiting to start', at_work: 'At work', ended: 'Ended' };
/** The reading of a source tried before any is worked out: the whole result, as one item. */
const WHOLE: WatchReading = { items: '', when: [], id: [], ignore: [] };
const LEAST_EVERY = 30;

const newRequest = () => 1 + Math.floor(Math.random() * 2 ** 31);
const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
const lower = (text: string) => text.charAt(0).toLowerCase() + text.slice(1);

export function Watches() {
  const watches = useStore((s) => s.watches);
  // The form that is open: for a new watch, or to change the one with this id.
  const [form, setForm] = useState<'new' | number | null>(null);
  // Whether the whole form is open in place of the words.
  const [details, setDetails] = useState(false);
  const changing = watches.find((watch) => watch.id === form);
  // What was said towards it, and the draft that came of it: the form is filled from that draft, and again when one arrives.
  const words = useStore((s) => (form === null ? undefined : s.watchWords[String(form)]));
  const filled = words?.shown?.watch ?? undefined;
  const keepWords = useStore((s) => s.keepWatchWords);
  // What was said stays for the next time the dialog is opened, until a watch is made of it.
  const close = () => {
    setForm(null);
    setDetails(false);
  };
  const made = () => {
    if (form !== null) keepWords(String(form), null);
    close();
  };
  const showDetails = () => setDetails(true);
  const back = () => setDetails(false);
  const drafted = words?.drafted ?? 0;
  const now = useNow(watches.some((watch) => watch.checking || watch.sorting || watch.runs.some((run) => run.state === 'at_work')));

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Watches</h1>
          <p className="page-sub">
            Arbor reads something every so often without a model: a tool server’s read-only tool, a web address, or a command that prints. Only what is new in it is put to a model, which ignores it, notes it, adds it to a
            run already at work, or starts work on it.
          </p>
        </div>
        <Button variant="primary" icon={<Plus size={15} />} onClick={() => setForm('new')}>
          New watch
        </Button>
      </header>

      <div className="schedules">
        {watches.length === 0 && (
          <div className="schedules-empty">
            <Radar size={26} />
            <p>Nothing is watched. For example: watch the issues labelled bug and start work on each new one, or watch a status page and note when anything on it goes down.</p>
          </div>
        )}
        {watches.map((watch) => (
          <WatchRow key={watch.id} watch={watch} now={now} onChange={() => setForm(watch.id)} />
        ))}
      </div>
      {form === 'new' &&
        (details ? (
          <WatchForm key={`new:${drafted}`} filled={filled} onClose={close} onSaved={made} onBack={back} />
        ) : (
          <WatchSetUpForm onClose={close} onSaved={made} onDetails={showDetails} />
        ))}
      {changing &&
        (details ? (
          <WatchForm key={`${changing.id}:${drafted}`} changing={changing} filled={filled} onClose={close} onSaved={made} onBack={back} />
        ) : (
          <WatchSetUpForm key={changing.id} changing={changing} onClose={close} onSaved={made} onDetails={showDetails} />
        ))}
    </div>
  );
}

/**
 * What an architect is said to run on when that is chosen anew each time a run starts:
 * whichever subscription's usage limit starts over soonest, so that what is left of it is used
 * before it is lost.
 */
const SOONEST = 'soonest';

/** What a watch starts, in a few words. */
function startLine(start: WatchStart, names: { agent?: string; workflow?: string; provider: string }): string {
  if (start.runs === 'workflow') return `Starts ${names.workflow ?? 'a workflow that is gone'}`;
  if (start.runs === 'agent') return `Starts ${names.agent ?? 'an agent that is gone'}`;
  if (start.provider === SOONEST) return 'Starts an architect on whichever subscription resets soonest';
  return `Starts an architect on ${names.provider}`;
}

/**
 * What *Answer @arbor in Slack* has set up, in words the person can change before anything is:
 * `server` is what their Slack tool server is called.
 */
function askedInSlack(server: string): string {
  return `Watch ${server} for messages I write myself that say @arbor, such as "@arbor can you do this thread?". Only the newest results need reading, not further pages. Each such message is me asking Arbor for something. Before anything else, react to the message with a robot emoji (robot_face) so that I can see Arbor picked it up, or reply "On it" in its thread if a reaction cannot be added. Then do what it asks, read the thread it is in when it speaks of one, and reply in that thread with what was done. Ignore messages that are not mine. Start an architect on whichever subscription's usage limit resets soonest.`;
}

/** The person's Slack tool server, if one is set up and switched on. */
function slackOf(servers: Server[]): Server | undefined {
  const slack = (server: Server) => /slack/i.test(server.name) || (server.kind === 'url' && /^https:\/\/([^/]+\.)?slack\.com(\/|$)/i.test(server.url));
  return servers.find((server) => server.enabled && slack(server));
}

function WatchRow({ watch, now, onChange }: { watch: Watch; now: number; onChange(): void }) {
  const send = useStore((s) => s.send);
  const ask = useStore((s) => s.ask);
  const providers = useStore((s) => s.providers);
  const agent = useStore((s) => (watch.start.runs === 'agent' ? s.agents.find((a) => a.id === (watch.start as { agent: number }).agent)?.name : undefined));
  const workflow = useStore((s) => (watch.start.runs === 'workflow' ? s.workflows.find((w) => w.id === (watch.start as { workflow: number }).workflow)?.name : undefined));
  const [showing, setShowing] = useState<'runs' | 'log' | null>(null);
  const atWork = watch.runs.filter((run) => run.state === 'at_work').length;
  const toStart = watch.runs.filter((run) => run.state === 'waiting').length;
  const trouble = watch.trouble;
  const triage = watch.triage.provider === LOCAL ? `the local model ${watch.triage.model ?? ''}` : `${providerLabel(providers, watch.triage.provider)}${watch.triage.model ? `, ${watch.triage.model}` : ''}`;
  const started = startLine(watch.start, { agent, workflow, provider: watch.start.runs === 'architect' ? providerLabel(providers, watch.start.provider) : '' });
  const status = watch.checking ? 'Checking…' : watch.sorting ? 'Sorting…' : !watch.settled ? 'First check not made yet' : watch.last_ok_ms !== null ? `Checked ${lower(ago(watch.last_ok_ms, now))}` : 'Not checked yet';
  const next = watch.enabled && watch.next_check_ms !== null && !watch.checking ? `, next ${until(watch.next_check_ms, now)}` : '';
  const there = [watch.settled ? `${plural(watch.here, 'item')} there now` : null, atWork > 0 ? `${plural(atWork, 'run')} at work` : null, toStart > 0 ? `${plural(toStart, 'run')} waiting to start` : null].filter(Boolean).join(', ');
  const tokens = watch.spent.tokens_in + watch.spent.tokens_out;

  return (
    <article className={`schedule ${watch.enabled ? '' : 'is-off'}`}>
      <button
        type="button"
        role="switch"
        aria-checked={watch.enabled}
        aria-label={watch.enabled ? 'Switch this watch off' : 'Switch this watch on'}
        className={`switch ${watch.enabled ? 'is-on' : ''}`}
        onClick={() => send({ type: 'set_watch_enabled', id: watch.id, enabled: !watch.enabled })}
      />
      <div className="schedule-main">
        <p className="schedule-question">{watch.name}</p>
        <div className="schedule-meta">
          <span className="mono schedule-folder" title={watch.from}>
            {watch.from}
          </span>
          <span>Sorted by {triage}</span>
          <span>{started}</span>
          <span className="mono schedule-folder" title={watch.start.cwd}>
            {shortFolder(watch.start.cwd)}
            {watch.start.other_folders?.length ? ` and ${watch.start.other_folders.length} more` : ''}
          </span>
          {watch.made_by && <span title="It was set up with Arbor’s tools, not by you here.">Set up by {watch.made_by}</span>}
        </div>
      </div>
      <div className="schedule-times">
        <span className={`schedule-next ${watch.checking || watch.sorting ? 'schedule-running' : ''}`}>
          {(watch.checking || watch.sorting) && <Spinner size={11} />} {watch.enabled || watch.checking || watch.sorting ? `${status}${next}` : 'Switched off'}
        </span>
        {there && <span>{there}</span>}
        {watch.spent.turns > 0 && (
          <span title={`${watch.spent.tokens_in.toLocaleString()} in, ${watch.spent.tokens_out.toLocaleString()} out`}>
            Triage: {plural(watch.spent.turns, 'turn')}, {tokens.toLocaleString()} tokens
          </span>
        )}
      </div>
      <div className="schedule-actions">
        {watch.runs.length > 0 && (
          <Button small icon={showing === 'runs' ? <ChevronDown size={12} /> : <ChevronRight size={12} />} aria-expanded={showing === 'runs'} onClick={() => setShowing(showing === 'runs' ? null : 'runs')} title="The work it started">
            Runs
          </Button>
        )}
        {watch.log.length > 0 && (
          <Button small icon={showing === 'log' ? <ChevronDown size={12} /> : <ChevronRight size={12} />} aria-expanded={showing === 'log'} onClick={() => setShowing(showing === 'log' ? null : 'log')} title="What it found, and what was made of each">
            Log
          </Button>
        )}
        <Button small icon={<Play size={11} fill="currentColor" />} disabled={watch.checking || !watch.enabled} onClick={() => send({ type: 'check_watch', id: watch.id })} title={watch.enabled ? 'Read it now, without waiting' : 'It is switched off, and reads nothing until it is switched on'}>
          Check now
        </Button>
        <button type="button" className="icon-btn" aria-label="Change this watch" title="Change what it reads, or what it does" onClick={onChange}>
          <Pencil size={14} />
        </button>
        <button
          type="button"
          className="icon-btn"
          aria-label="Delete this watch"
          title="Delete this watch"
          onClick={() =>
            ask({
              title: 'Delete this watch?',
              body: `"${watch.name}" will no longer be read${atWork + toStart > 0 ? ', and the runs it started that are at work or waiting are stopped' : ''}. What it found and what it remembers go with it.`,
              action: 'Delete',
              danger: true,
              run: () => send({ type: 'delete_watch', id: watch.id }),
            })
          }
        >
          <Trash2 size={15} />
        </button>
      </div>
      {(watch.held || trouble || watch.waiting > 0 || watch.by_text || watch.missed > 0) && (
        <div className="watch-notes">
          {watch.held && (
            <div className="watch-held">
              <p>{watch.held}</p>
              <Prose text={`It reads ${watch.from}.`} />
              <span>
                <Button small variant="primary" onClick={() => send({ type: 'set_watch_enabled', id: watch.id, enabled: true })}>
                  Switch on
                </Button>
              </span>
            </div>
          )}
          {trouble && (
            <p className="tone-red" title={new Date(trouble.since_ms).toLocaleString()}>
              <strong>{TROUBLE[trouble.kind]}.</strong> {trouble.why} Since {lower(ago(trouble.since_ms, now))}.
              {watch.next_check_ms !== null && ` It will try again ${until(watch.next_check_ms, now)}.`}
            </p>
          )}
          {watch.waiting > 0 && (
            <p>
              {watch.waiting === 1 ? '1 item waits for triage.' : `${watch.waiting} items wait for triage.`}
              {watch.triage_trouble && <span className="tone-red"> {watch.triage_trouble}</span>}
            </p>
          )}
          {watch.by_text && <p>Nothing identifies an item but its own text, so a change cannot be told from a new item.</p>}
          {watch.missed > 0 && <p>{watch.missed === 1 ? '1 was' : `${watch.missed} were`} too old to start anything when Arbor was opened again.</p>}
        </div>
      )}
      {showing === 'runs' && <WatchRuns watch={watch} now={now} />}
      {showing === 'log' && <WatchLog watch={watch} />}
    </article>
  );
}

/** The work a watch started: listed by day, the latest first, and the one chosen open beside them. */
function WatchRuns({ watch, now }: { watch: Watch; now: number }) {
  const runs = useMemo(() => [...watch.runs].reverse(), [watch.runs]);
  const atWork = runs.filter((run) => run.state === 'at_work').length;
  const waiting = runs.filter((run) => run.state === 'waiting').length;
  // A run that ended any other way than finishing was stopped, or failed.
  const failed = (run: WatchRun) => run.state === 'ended' && !run.note.startsWith('Finished');
  return (
    <DayList
      wide
      items={runs}
      at={(run) => run.began_ms}
      id={(run) => run.n}
      label="Runs"
      count={[plural(runs.length, 'run'), atWork > 0 ? `${atWork} at work` : null, waiting > 0 ? `${waiting} waiting` : null].filter(Boolean).join(', ')}
      row={(run) => ({
        tone: run.state === 'at_work' ? 'busy' : run.state === 'waiting' ? 'quiet' : failed(run) ? 'failed' : undefined,
        name: run.title,
        end: run.state === 'at_work' ? 'At work' : run.state === 'waiting' ? 'Waiting' : failed(run) ? (run.note.startsWith('Stopped') ? 'Stopped' : 'Failed') : run.ended_ms !== null ? lasted(run.ended_ms - run.began_ms) : '',
        title: run.note,
      })}
    >
      {(run) => <WatchRunOpen key={run.n} watch={watch} run={run} now={now} />}
    </DayList>
  );
}

function WatchRunOpen({ watch, run, now }: { watch: Watch; run: WatchRun; now: number }) {
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const session = useStore((s) => run.card != null && s.runCards.some((card) => card.id === run.card));
  return (
    <div className="schedule-run">
      <p className="schedule-run-head">
        <span>
          {run.n}. {run.title}
        </span>
        <span>
          {RUN_STATE[run.state]}, began {new Date(run.began_ms).toLocaleString()}
          {run.ended_ms !== null ? `, took ${lasted(run.ended_ms - run.began_ms)}` : run.state === 'at_work' ? `, at work for ${lasted(now - run.began_ms)}` : ''}
        </span>
      </p>
      {run.note && <p className="schedule-run-none watch-run-note">{run.note}</p>}
      {run.cwd && (
        <p className="schedule-run-none watch-run-note mono" title={run.cwd}>
          In {shortFolder(run.cwd)}
        </p>
      )}
      {(session || run.state !== 'ended') && (
        <div className="schedule-run-open row">
          {session && (
            <Button small icon={<ExternalLink size={12} />} onClick={() => open({ kind: 'feature', card: run.card! })} title="Open this run as a session, with its agents and changes">
              Open session
            </Button>
          )}
          {run.state !== 'ended' && (
            <Button small icon={<Square size={10} fill="currentColor" />} onClick={() => send({ type: 'stop_watch_run', id: watch.id, run: run.n })} title="Stop this run. The watch goes on.">
              Stop
            </Button>
          )}
        </div>
      )}
      {run.report ? <Prose text={run.report} folder={run.cwd ?? watch.start.cwd} /> : run.state === 'ended' && <p className="schedule-run-none">It left no report.</p>}
    </div>
  );
}

/** A verdict in a word, for a row of the log. */
const VERDICT_SHORT: Record<WatchVerdict, string> = { waiting: 'Waiting', missed: 'Missed', ignore: 'Ignored', note: 'Noted', join: 'Joined', start: 'Started' };
const VERDICT_TONE: Record<WatchVerdict, DayRow['tone']> = { waiting: 'quiet', missed: 'failed', ignore: 'quiet', note: 'busy', join: undefined, start: undefined };

/**
 * What a watch found and what triage made of each: listed by day, the latest first, with the
 * one chosen open beside them, to be told where it was wrong.
 */
function WatchLog({ watch }: { watch: Watch }) {
  const lines = useMemo(() => [...watch.log].reverse(), [watch.log]);
  const [noIgnored, setNoIgnored] = useState(false);
  const ignored = lines.filter((line) => line.verdict === 'ignore').length;
  const started = lines.filter((line) => line.verdict === 'start').length;
  const some = ignored > 0 && ignored < lines.length;
  const listed = noIgnored && some ? lines.filter((line) => line.verdict !== 'ignore') : lines;
  return (
    <DayList
      wide
      items={listed}
      at={(line) => line.at_ms}
      id={(line) => line.n}
      label="What it found"
      count={[`${lines.length} found`, started > 0 ? `${started} started work` : null, ignored > 0 ? `${ignored} ignored` : null].filter(Boolean).join(', ')}
      filter={
        some ? (
          <button type="button" className={`schedule-run-filter is-plain ${noIgnored ? 'is-on' : ''}`} aria-pressed={noIgnored} onClick={() => setNoIgnored(!noIgnored)}>
            Hide ignored
          </button>
        ) : undefined
      }
      row={(line) => ({ tone: VERDICT_TONE[line.verdict], name: line.title || line.id, end: VERDICT_SHORT[line.verdict], title: line.why })}
    >
      {(line) => <LogLine key={line.n} watch={watch.id} line={line} />}
    </DayList>
  );
}

/** An item as it was kept, set out to be read where it is data. */
function itemText(text: string): string {
  try {
    const data: unknown = JSON.parse(text);
    return typeof data === 'object' && data !== null ? JSON.stringify(data, null, 2) : text;
  } catch {
    return text;
  }
}

function LogLine({ watch, line }: { watch: number; line: WatchLogged }) {
  const send = useStore((s) => s.send);
  const [choosing, setChoosing] = useState(false);
  const said = SAID.includes(line.verdict);
  const mark = (should: WatchVerdict | null) => {
    setChoosing(false);
    send({ type: 'mark_watch_verdict', id: watch, line: line.n, should });
  };
  return (
    <div className="schedule-run watch-line">
      <p className="schedule-run-head">
        <span title={line.id}>{line.title || line.id}</span>
        <span>{new Date(line.at_ms).toLocaleString()}</span>
      </p>
      <p className="watch-line-what">
        {HAPPENED[line.what]}. <strong>{VERDICT[line.verdict]}</strong>
        {line.run != null && `, run ${line.run}`}
        {line.why && `: ${line.why}`}
      </p>
      {said && line.should && (
        <p className="watch-line-what tone-purple">
          Marked wrong: should have been {lower(VERDICT[line.should])}.{' '}
          <button type="button" className="schedule-session" onClick={() => mark(null)}>
            Take it back
          </button>
        </p>
      )}
      {said && !line.should && !choosing && (
        <button type="button" className="schedule-session" title="Say what it should have been, for triage to learn from" onClick={() => setChoosing(true)}>
          Wrong
        </button>
      )}
      {said && !line.should && choosing && (
        <div className="row watch-wrong">
          <select aria-label="What it should have been" defaultValue="" onChange={(e) => e.target.value && mark(e.target.value as WatchVerdict)}>
            <option value="" disabled>
              It should have been…
            </option>
            {SAID.filter((verdict) => verdict !== line.verdict).map((verdict) => (
              <option key={verdict} value={verdict}>
                {VERDICT[verdict]}
              </option>
            ))}
          </select>
          <Button small variant="ghost" onClick={() => setChoosing(false)}>
            Cancel
          </Button>
        </div>
      )}
      {line.text.trim() !== '' && <pre className="watch-line-text mono">{itemText(line.text)}</pre>}
    </div>
  );
}

/** Text as JSON, or why it is not. Empty text is nothing, and no problem. */
function parsed(text: string): { value: unknown; problem: string | null } {
  if (text.trim() === '') return { value: undefined, problem: null };
  try {
    return { value: JSON.parse(text), problem: null };
  } catch (error) {
    return { value: undefined, problem: `This is not JSON as it stands: ${(error as Error).message}` };
  }
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value);
const savedRows = (names: string[]): Row[] => names.map((name) => ({ name, value: '', savedAs: name }));
/** Every name, with a value only where one was typed: one left empty keeps the saved value. */
const secrets = (rows: Row[]) => begun(rows).map((row) => (row.value !== '' ? { name: row.name.trim(), value: row.value } : { name: row.name.trim() }));

const NOTHING_SAID: WatchWords = { text: '', held: [], asked: null, taken: null, drafted: null, shown: null, last: null };

/**
 * What was said towards the new watch, or towards changing the one `changing`, and what is
 * being made of it. It is kept outside the dialog, so that closing it or opening the details
 * loses nothing that was said, and an answer that comes meanwhile is taken in all the same.
 */
function useWatchWords(changing?: Watch) {
  const key = String(changing?.id ?? 'new');
  const words = useStore((s) => s.watchWords[key]) ?? NOTHING_SAID;
  const keepWords = useStore((s) => s.keepWatchWords);
  const keep = (change: Partial<WatchWords>) => keepWords(key, { ...(useStore.getState().watchWords[key] ?? NOTHING_SAID), ...change });
  const { asked } = words;
  const answer = useStore((s) => (asked ? s.watchSetUp[asked.request] : undefined));
  const doing = useStore((s) => (asked ? s.watchSettingUp[asked.request] : undefined));
  useEffect(() => {
    // Once for each answer: one already taken in must not clear what was typed since.
    if (!answer || !asked || words.taken === asked.request) return;
    const taken = { taken: asked.request, last: answer };
    if (answer.watch) keep({ ...taken, drafted: asked.request, shown: answer, held: [], text: '' });
    else if (answer.missing) keep({ ...taken, held: asked.said, ...(asked.typed ? { text: '' } : {}) });
    else keep(taken);
  }, [answer]);
  const pending = asked !== null && !answer;
  // Everything said that no draft holds yet.
  const said = [...(pending && asked ? asked.said : words.held), ...(pending && asked?.typed ? [] : [words.text.trim()])].filter((line) => line !== '').join('\n');
  return { words, keep, forget: () => keepWords(key, null), pending, doing, said };
}

const SET_UP_WITH = 'arbor.watch.setUpWith';

/** The model the person last chose to set watches up with. `null` leaves it to Arbor. */
function setUpWith(): WatchModel | null {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(SET_UP_WITH) ?? 'null');
    return isObject(kept) && typeof kept.provider === 'string' ? { provider: kept.provider, model: typeof kept.model === 'string' ? kept.model : null } : null;
  } catch {
    return null;
  }
}

/** A kept watch as a form sends it: its secrets by name only, which keeps their values. */
function draftOf(watch: WatchStored): WatchDraft {
  const was = watch.source;
  const source: WatchSourceDraft =
    was.kind === 'tool' ? was : was.kind === 'address' ? { ...was, headers: was.headers.map((name) => ({ name })) } : { ...was, env: was.env.map((name) => ({ name })) };
  return { name: watch.name, source, words: watch.words, reading: watch.reading, counts: watch.counts, every_secs: watch.every_secs, brief: watch.brief, triage: watch.triage, start: watch.start };
}

/**
 * A watch set up from what the person says, or with `changing` a saved one changed so: each
 * answer a draft told in sentences, saved only when the person says so.
 */
function WatchSetUpForm({ changing, onClose, onSaved, onDetails }: { changing?: Watch; onClose(): void; onSaved(): void; onDetails(): void }) {
  const send = useStore((s) => s.send);
  const providers = useStore((s) => s.providers);
  const local = useStore((s) => s.local.models);
  const { words, keep, forget, pending, doing } = useWatchWords(changing);
  const { text, held, shown, last } = words;
  const setText = (text: string) => keep({ text });
  const slack = useStore((s) => slackOf(s.servers));
  // The model that sets it up: the person's choice, kept for next time, or Arbor's.
  const [model, setModel] = useState(setUpWith);
  const choose = (chosen: string) => {
    const at = chosen.indexOf('|');
    const model = chosen === '' ? null : { provider: chosen.slice(0, at), model: chosen.slice(at + 1) || null };
    setModel(model);
    if (model) localStorage.setItem(SET_UP_WITH, JSON.stringify(model));
    else localStorage.removeItem(SET_UP_WITH);
  };
  const ready = inOrder(providers).filter((p) => p.status === 'ready');
  const usable = local.filter((m) => m.enabled && !m.problem);
  const chosen = model ? `${model.provider}|${model.model ?? ''}` : '';
  const offered = chosen === '' || (model?.provider === LOCAL ? usable.some((m) => m.name === model.model) : ready.some((p) => p.id === model?.provider && (model.model === null || p.models.some((m) => m.id === model.model))));

  // Where its work is done is the person's to say: what is set up from words knows no folder.
  const [cwd, setCwd] = useState(() => changing?.start.cwd ?? rememberedFolder());
  // And so is what its runs may do without asking: as the person last chose for a feature,
  // until they say otherwise here. What the model wrote of it is never taken.
  const mode = words.mode ?? changing?.start.permission_mode ?? rememberedMode();
  const inFolder = (draft: WatchDraft): WatchDraft => ({ ...draft, start: { ...draft.start, cwd: cwd.trim(), permission_mode: mode } });
  const draft = shown?.watch ?? changing;
  // The CLI its permissions are those of: the workflow's, the agent's, or the architect's.
  const starts = draft?.start;
  const runsOn = useStore((s) => (starts?.runs === 'workflow' ? s.workflows.find((w) => w.id === starts.workflow)?.team.provider : starts?.runs === 'agent' ? s.agents.find((a) => a.id === starts.agent)?.provider : starts?.provider === SOONEST ? null : starts?.provider)) || firstProvider(providers);
  const ask = (said: string[], typed: boolean, confirmed?: true) => {
    const request = newRequest();
    keep({ asked: { request, said, typed } });
    send({ type: 'set_up_watch', request, ...(model ? { model } : {}), said, ...(draft ? { draft: inFolder(draftOf(draft)) } : {}), ...(changing ? { watch: changing.id } : {}), ...(confirmed ? { confirmed } : {}) });
  };
  // Pressed while still talking, it stops the microphone and goes ahead once the last words
  // are written in, so that what is set up is everything that was said. The words are read
  // from where they are kept, which has them even if the dialog was closed meanwhile.
  const talking = useDictation((s) => s.field !== null && (s.status?.phase === 'recording' || s.status?.phase === 'transcribing'));
  const [say, saying, speech] = useAfterSpeech(() => {
    const kept = useStore.getState();
    const now = kept.watchWords[String(changing?.id ?? 'new')] ?? NOTHING_SAID;
    const busy = now.asked !== null && kept.watchSetUp[now.asked.request] === undefined;
    if (now.text.trim() !== '' && !busy) ask([...now.held, now.text.trim()], true);
  });
  const cancel = () => {
    speech.drop();
    onClose();
  };
  const save = () => {
    if (!shown?.watch || cwd.trim() === '') return;
    const draft = inFolder(draftOf(shown.watch));
    send(changing ? { type: 'update_watch', id: changing.id, draft } : { type: 'create_watch', draft });
    onSaved();
  };
  const command = shown?.watch?.source.kind === 'command';

  return (
    <Modal
      wide
      title={changing ? 'Change watch' : 'New watch'}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" title="The whole form. What you said stays, and what is being set up fills it in." onClick={onDetails}>
            Show details
          </Button>
          {words !== NOTHING_SAID && !pending && (
            <Button variant="ghost" title="Forget what was said here and begin again" onClick={forget}>
              Start over
            </Button>
          )}
          <span className="modal-foot-gap" />
          <Button onClick={cancel}>Cancel</Button>
          {shown && (
            <Button variant="primary" disabled={pending || shown.confirm !== null || cwd.trim() === ''} onClick={save}>
              {changing ? 'Save' : 'Create'}
            </Button>
          )}
        </>
      }
    >
      {shown && <SetUp set_up={shown} />}
      {shown && <FolderField cwd={cwd} setCwd={setCwd} hint="The work it starts is done inside this folder, as it is: not in a copy. Choose the project the work belongs to." />}
      {shown && <PermissionField mode={mode} setMode={(mode) => keep({ mode })} runsOn={runsOn} hint="Nobody is there to ask when it runs. Whatever it would have asked about is refused, and the run’s steps say so." />}
      {shown?.confirm && (
        <div className="field">
          <pre className="prompt-told watch-confirm">{shown.confirm}</pre>
          <p className="field-hint">{command ? 'Arbor has not run this yet, and runs it only once you say so.' : 'Arbor has not read this yet, and reads it only once you say so.'}</p>
          <span>
            <Button small variant="primary" disabled={pending} onClick={() => ask([], false, true)}>
              {command ? 'Run it once' : 'Read it once'}
            </Button>
          </span>
        </div>
      )}
      {!pending && last?.missing && (
        <div className="field">
          <p>{last.missing}</p>
          {last.nearest.length > 0 && (
            <div className="row">
              {last.nearest.map((nearest) => (
                <Button small key={nearest} onClick={() => ask([...held, `Use ${nearest}.`], false)}>
                  {nearest}
                </Button>
              ))}
            </div>
          )}
        </div>
      )}
      {!pending && last?.problem && <p className="field-problem">{last.problem}</p>}
      {slack && !changing && !shown && !pending && text.trim() === '' && (
        <div className="field">
          <span>
            <Button small title="Writes it out below, for you to change before it is set up" onClick={() => setText(askedInSlack(slack.name))}>
              Answer @arbor in Slack
            </Button>
          </span>
          <p className="field-hint">
            Write “@arbor can you do this thread?” in Slack and Arbor starts on it, reading {slack.name} as you, and reacts to your message with a robot emoji when it does. Nobody is there to ask when it runs: once it is drafted, say under <em>Permissions</em> what its runs may do without asking.
            {slack.trusted ? '' : ` To react and reply in Slack they also need ${slack.name} set to need no asking, under MCP servers.`}
          </p>
        </div>
      )}
      <div className="field">
        {!shown && <span className="field-label">{changing ? 'What should change?' : 'What should Arbor watch, and what should it do about it?'}</span>}
        <SpeechArea
          autoFocus
          rows={shown ? 2 : 3}
          value={text}
          onValue={setText}
          aria-label={shown ? 'Correct it in words' : undefined}
          placeholder={shown ? 'Correct it in words, such as "only grades below B"' : changing ? 'Read it every five minutes, and only the ones labelled urgent' : 'Tell me when a message in #releases asks for a fix, and start Release fixer on it'}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) say();
          }}
        />
        <div className="row">
          <Button
            small
            variant={shown ? 'default' : 'primary'}
            disabled={pending || saying !== null || (text.trim() === '' && !talking)}
            icon={saying !== null ? <Spinner size={11} /> : undefined}
            aria-busy={saying !== null}
            title={saying !== null ? 'Waiting for your last words to be written in' : talking ? 'Stops the microphone, and goes ahead once your last words are in' : undefined}
            onClick={() => say()}
          >
            {shown ? 'Correct it' : changing ? 'Change it' : 'Set it up'}
          </Button>
          <select className="watch-set-up-with" aria-label="The model that sets it up" title="The model that sets it up. It is asked once, so a strong one is worth it." value={chosen} disabled={pending} onChange={(e) => choose(e.target.value)}>
            <option value="">With the strongest model ready</option>
            {!offered && model && <option value={chosen}>With {model.model ?? model.provider} (not ready)</option>}
            {ready.map((p) => (
              <optgroup key={p.id} label={p.label}>
                <option value={`${p.id}|`}>With {p.label}, its usual model</option>
                {p.models.map((m) => (
                  <option key={m.id} value={`${p.id}|${m.id}`}>
                    With {m.label}
                  </option>
                ))}
              </optgroup>
            ))}
            {usable.length > 0 && (
              <optgroup label="Local models">
                {usable.map((m) => (
                  <option key={m.id} value={`${LOCAL}|${m.name}`}>
                    With {m.name}
                  </option>
                ))}
              </optgroup>
            )}
          </select>
          {pending && (
            <span className="field-hint schedule-running">
              <Spinner size={11} /> {doing ?? 'Setting it up…'}
            </span>
          )}
        </div>
      </div>
    </Modal>
  );
}

/** A draft in sentences, as Arbor wrote them. */
function SetUp({ set_up }: { set_up: WatchSetUp }) {
  return (
    <div className="watch-set-up">
      {[set_up.reads, set_up.found, set_up.starts]
        .filter((line) => line !== '')
        .map((line, at) => (
          <p key={at}>{line}</p>
        ))}
      {set_up.note && <p className="field-hint">{set_up.note}</p>}
      {set_up.looked_up.length > 0 && (
        <div className="field-hint">
          Looked up
          <ul className="watch-looked-up">
            {set_up.looked_up.map((what, at) => (
              <li key={at}>{what}</li>
            ))}
          </ul>
        </div>
      )}
      {set_up.by && <p className="field-hint">Set up by {set_up.by}</p>}
      {set_up.tried?.problem && <p className="field-problem">{set_up.tried.problem}</p>}
    </div>
  );
}

/**
 * The form a watch is made with, or with `changing` the one it is changed with; with `filled`,
 * filled from that draft. Until there is a draft, what to watch for is what the person has
 * said so far, and what is being set up from it is shown at work.
 */
function WatchForm({ changing, filled, onClose, onSaved, onBack }: { changing?: Watch; filled?: WatchStored; onClose(): void; onSaved(): void; onBack(): void }) {
  const settingUp = useWatchWords(changing);
  const { said } = settingUp;
  const unsettled = settingUp.words.last && !settingUp.words.last.watch ? (settingUp.words.last.problem ?? settingUp.words.last.missing) : null;
  const send = useStore((s) => s.send);
  const servers = useStore((s) => s.servers);
  const agents = useStore((s) => s.agents);
  const workflows = useStore((s) => s.workflows);
  const providers = useStore((s) => s.providers);
  const local = useStore((s) => s.local.models);
  const defaultCwd = useStore((s) => s.defaultCwd);
  const kept = filled ?? changing;
  const src: WatchSource | undefined = kept?.source;
  const was = kept?.start;

  const [name, setName] = useState(kept?.name ?? '');
  const [kind, setKind] = useState<WatchSource['kind']>(src?.kind ?? (servers.length > 0 ? 'tool' : 'address'));
  const [server, setServer] = useState<number>(src?.kind === 'tool' ? src.server : (servers[0]?.id ?? 0));
  const [tool, setTool] = useState(src?.kind === 'tool' ? src.tool : '');
  const [args, setArgs] = useState(src?.kind === 'tool' ? JSON.stringify(src.arguments ?? {}, null, 2) : '{}');
  const [url, setUrl] = useState(src?.kind === 'address' ? src.url : '');
  const [headers, setHeaders] = useState<Row[]>(src?.kind === 'address' ? savedRows(src.headers) : []);
  const [command, setCommand] = useState(src?.kind === 'command' ? src.command : '');
  const [env, setEnv] = useState<Row[]>(src?.kind === 'command' ? savedRows(src.env) : []);
  const [words, setWords] = useState(filled?.words ?? (said || changing?.words) ?? '');
  const [reading, setReading] = useState(kept ? JSON.stringify(kept.reading, null, 2) : '');
  // The reading is the precise form: kept out of the way once there is one, open while there is none.
  const [readingOpen, setReadingOpen] = useState(!kept);
  const [counts, setCounts] = useState<WatchCounts>(kept?.counts ?? { appear: true, change: false, go: false });
  const [every, setEvery] = useState(String(kept?.every_secs ?? 60));
  const [brief, setBrief] = useState(kept?.brief ?? '');
  const usable = local.filter((model) => model.enabled && !model.problem);
  const [triage, setTriage] = useState<WatchModel>(() => kept?.triage ?? (usable[0] ? { provider: LOCAL, model: usable[0].name } : { provider: firstProvider(providers), model: null }));
  const [runs, setRuns] = useState<WatchStart['runs']>(was?.runs ?? (workflows.length > 0 ? 'workflow' : agents.length > 0 ? 'agent' : 'architect'));
  const [workflow, setWorkflow] = useState<number>(was?.runs === 'workflow' ? was.workflow : (workflows[0]?.id ?? 0));
  const [agent, setAgent] = useState<number>(was?.runs === 'agent' ? was.agent : (agents[0]?.id ?? 0));
  const [lead, setLead] = useState(was?.runs === 'architect' ? was.provider : firstProvider(providers));
  const [leadModel, setLeadModel] = useState<string | null>(was?.runs === 'architect' ? was.model : null);
  const [leadEffort, setLeadEffort] = useState<string | null>(was?.runs === 'architect' ? was.effort : null);
  const [cwd, setCwd] = useState(() => was?.cwd ?? (rememberedFolder() || defaultCwd));
  const [others, setOthers] = useState<WatchFolder[]>(() => was?.other_folders ?? []);
  const setOther = (at: number, change: Partial<WatchFolder>) => setOthers(others.map((other, n) => (n === at ? { ...other, ...change } : other)));
  const pickFolder = useStore((s) => s.backend?.pickFolder);
  // A draft made from words says nothing of it: what the person chose there, or last chose for a feature.
  const [mode, setMode] = useState<PermissionMode>(() => settingUp.words.mode ?? (changing ? was?.permission_mode : undefined) ?? rememberedMode());

  // The read-only tools of the server chosen, asked for each time another is chosen.
  const [toolsAsked, setToolsAsked] = useState<number | null>(null);
  const listed = useStore((s) => (toolsAsked === null ? undefined : s.watchTools[toolsAsked]));
  const chosenServer = servers.find((x) => x.id === server);
  useEffect(() => {
    if (kind !== 'tool' || !chosenServer) return;
    const request = newRequest();
    setToolsAsked(request);
    send({ type: 'list_watch_tools', request, server: chosenServer.id });
  }, [kind, chosenServer?.id]);
  useEffect(() => {
    if (listed && tool === '' && listed.tools[0]) setTool(listed.tools[0].name);
  }, [listed]);
  const chosenTool = listed?.tools.find((t) => t.name === tool);

  // What was asked of the source last: tried with the reading, or a reading worked out.
  const [asked, setAsked] = useState<{ request: number; work: boolean } | null>(null);
  const tried: WatchTry | undefined = useStore((s) => (asked ? s.watchTried[asked.request] : undefined));
  const pending = asked !== null && !tried;
  useEffect(() => {
    const proposed = asked?.work ? tried?.proposed : null;
    if (!proposed) return;
    setReading(JSON.stringify(proposed.reading, null, 2));
    setCounts(proposed.counts);
    setName((name) => (name.trim() === '' ? proposed.name : name));
  }, [tried]);

  const argsRead = parsed(args);
  const argsProblem = argsRead.problem ?? (args.trim() !== '' && !isObject(argsRead.value) ? 'The arguments have to be an object, in braces.' : null);
  const readingRead = parsed(reading);
  const readingProblem = readingRead.problem ?? (reading.trim() !== '' && !isObject(readingRead.value) ? 'A reading has to be an object, in braces.' : null);
  const readingValue = readingProblem === null && reading.trim() !== '' ? (readingRead.value as WatchReading) : null;

  const source: WatchSourceDraft =
    kind === 'tool'
      ? { kind, server, tool, arguments: args.trim() === '' ? {} : argsRead.value }
      : kind === 'address'
        ? { kind, url: url.trim(), headers: secrets(headers) }
        : { kind, command: command.trim(), env: secrets(env) };
  const sourceProblem =
    kind === 'tool'
      ? !chosenServer
        ? 'Choose a tool server.'
        : tool === ''
          ? 'Choose a tool.'
          : argsProblem
      : kind === 'address'
        ? url.trim() === ''
          ? 'Give the address.'
          : !/^https?:\/\//i.test(url.trim())
            ? 'The address has to begin with http:// or https://.'
            : rowsProblem(headers, 'header')
        : command.trim() === ''
          ? 'Give the command.'
          : rowsProblem(env, 'variable');

  const seconds = Number(every);
  const everyProblem = !Number.isInteger(seconds) || seconds < LEAST_EVERY ? `A whole number of seconds, ${LEAST_EVERY} at least.` : null;
  const triageReady = triage.provider !== LOCAL || triage.model !== null;
  const picked = agents.find((a) => a.id === agent);
  const laidOut = workflows.find((w) => w.id === workflow);
  const startReady = (runs === 'workflow' ? laidOut !== undefined : runs === 'agent' ? picked !== undefined : lead !== '') && cwd.trim() !== '' && others.every((other) => other.cwd.trim() !== '' && other.about.trim() !== '');
  const ready = name.trim() !== '' && sourceProblem === null && readingValue !== null && everyProblem === null && triageReady && startReady;
  // The CLI its permissions are those of: the workflow's, the agent's, or the architect's.
  const runsOn = (runs === 'workflow' ? laidOut?.team.provider : runs === 'agent' ? picked?.provider : lead === SOONEST ? null : lead) || firstProvider(providers);
  const leadModels = providers.find((p) => p.id === lead)?.models ?? [];
  const triageModels = providers.find((p) => p.id === triage.provider)?.models ?? [];
  const onLocal = triage.provider === LOCAL;
  const where = { ...(changing ? { watch: changing.id } : {}), cwd: cwd.trim() };

  const tryIt = () => {
    const request = newRequest();
    setAsked({ request, work: false });
    send({ type: 'try_watch', request, source, reading: readingValue ?? WHOLE, ...where });
  };
  const workOut = () => {
    const request = newRequest();
    setAsked({ request, work: true });
    send({ type: 'work_out_watch', request, source, words: words.trim(), model: triage, ...where });
  };
  const save = () => {
    if (!ready || readingValue === null) return;
    const base = { cwd: cwd.trim(), other_folders: others.map((other) => ({ cwd: other.cwd.trim(), about: other.about.trim() })), permission_mode: mode };
    const start: WatchStart =
      runs === 'workflow' ? { runs, workflow, ...base } : runs === 'agent' ? { runs, agent, ...base } : { runs, provider: lead, model: leadModel, effort: leadEffort, ...base };
    const draft = { name: name.trim(), source, words: words.trim(), reading: readingValue, counts, every_secs: seconds, brief: brief.trim(), triage, start };
    send(changing ? { type: 'update_watch', id: changing.id, draft } : { type: 'create_watch', draft });
    onSaved();
  };

  return (
    <Modal
      wide
      title={changing ? 'Change watch' : 'New watch'}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" title="Back to saying it in words. What you said is still there." onClick={onBack}>
            Back to words
          </Button>
          <span className="modal-foot-gap" />
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!ready} onClick={save}>
            {changing ? 'Save changes' : 'Create watch'}
          </Button>
        </>
      }
    >
      {settingUp.pending && (
        <p className="field-hint schedule-running">
          <Spinner size={11} /> {settingUp.doing ?? 'Setting it up…'} This form is filled in from it once it is done.
        </p>
      )}
      {!settingUp.pending && unsettled && <p className="field-problem">{unsettled} Go back to the words to say it another way, or fill this in yourself.</p>}
      <Field label="Name">
        <input autoFocus={!changing} value={name} placeholder="New bugs" onChange={(e) => setName(e.target.value)} />
      </Field>

      <div className="field">
        <span className="field-label">What it reads</span>
        <div className="choices choices-three">
          <button type="button" className={`choice ${kind === 'tool' ? 'is-selected' : ''}`} aria-pressed={kind === 'tool'} onClick={() => setKind('tool')}>
            <span className="choice-title">Tool server</span>
            <span className="choice-body">A tool of one of your tool servers that the server marks as only reading.</span>
          </button>
          <button type="button" className={`choice ${kind === 'address' ? 'is-selected' : ''}`} aria-pressed={kind === 'address'} onClick={() => setKind('address')}>
            <span className="choice-title">Web address</span>
            <span className="choice-body">A page or an API, read with GET.</span>
          </button>
          <button type="button" className={`choice ${kind === 'command' ? 'is-selected' : ''}`} aria-pressed={kind === 'command'} onClick={() => setKind('command')}>
            <span className="choice-title">Command</span>
            <span className="choice-body">A command on this computer, and what it prints.</span>
          </button>
        </div>
      </div>

      {kind === 'tool' &&
        (servers.length === 0 ? (
          <p className="field-problem">There are no tool servers yet. Add one under Settings first.</p>
        ) : (
          <>
            <div className="row row-top">
              <Field label="Server">
                <select
                  value={server}
                  onChange={(e) => {
                    setServer(Number(e.target.value));
                    setTool('');
                  }}
                >
                  {!chosenServer && <option value={server}>A server that is no longer there</option>}
                  {servers.map((x) => (
                    <option key={x.id} value={x.id}>
                      {x.name}
                    </option>
                  ))}
                </select>
              </Field>
              <Field label="Tool" hint={chosenTool?.description || undefined}>
                <select value={tool} disabled={!listed} onChange={(e) => setTool(e.target.value)}>
                  {!listed && <option value={tool}>{tool || 'Asking the server…'}</option>}
                  {listed?.tools.map((t) => (
                    <option key={t.name} value={t.name} title={t.description}>
                      {t.name}
                    </option>
                  ))}
                  {listed && tool !== '' && !chosenTool && <option value={tool}>{tool} (not offered as read-only)</option>}
                </select>
              </Field>
            </div>
            {listed?.problem && <p className="field-problem">{listed.problem}</p>}
            {listed && !listed.problem && listed.tools.length === 0 && <p className="field-problem">This server marks no tool as read-only.</p>}
            <Field label="Arguments" hint="What the tool is given, as JSON.">
              <textarea className="mono" rows={3} spellCheck={false} value={args} onChange={(e) => setArgs(e.target.value)} />
            </Field>
            {argsProblem && <p className="field-problem">{argsProblem}</p>}
            {chosenTool?.schema != null && (
              <details className="schedule-steps">
                <summary>What the tool takes</summary>
                <pre className="prompt-told">{JSON.stringify(chosenTool.schema, null, 2)}</pre>
              </details>
            )}
          </>
        ))}
      {kind === 'address' && (
        <>
          <Field label="Address" hint="Read with GET and nothing else.">
            <input className="mono" spellCheck={false} value={url} placeholder="https://api.github.com/repos/owner/repo/issues?labels=bug" onChange={(e) => setUrl(e.target.value)} />
          </Field>
          <div className="field">
            <span className="field-label">Headers</span>
            <Rows rows={headers} onRows={setHeaders} what="header" namePlaceholder="Authorization" />
            <span className="field-hint">Values are kept on this computer and never shown again. Left empty, a saved one is kept.</span>
          </div>
        </>
      )}
      {kind === 'command' && (
        <>
          <Field label="Command" hint="Run on this computer with no shell, in the folder below. It must only read: Arbor cannot check that.">
            <input className="mono" spellCheck={false} value={command} placeholder="gh issue list --label bug --json number,title,updatedAt" onChange={(e) => setCommand(e.target.value)} />
          </Field>
          <div className="field">
            <span className="field-label">Variables</span>
            <Rows rows={env} onRows={setEnv} what="variable" namePlaceholder="GH_TOKEN" />
            <span className="field-hint">Values are kept on this computer and never shown again. Left empty, a saved one is kept.</span>
          </div>
        </>
      )}
      {sourceProblem && kind !== 'tool' && ((kind === 'address' ? url : command).trim() !== '' || begun(kind === 'address' ? headers : env).length > 0) && <p className="field-problem">{sourceProblem}</p>}

      <div className="field">
        <span className="field-label">What to watch for</span>
        <SpeechArea rows={3} value={words} onValue={setWords} placeholder="Each open issue labelled bug. A new one counts, and so does one whose title or body changes." />
        <div className="row">
          <Button small disabled={sourceProblem !== null || words.trim() === '' || !triageReady || pending} icon={pending && asked?.work ? <Spinner size={12} /> : undefined} onClick={workOut}>
            Work out
          </Button>
          <span className="field-hint">The triage model below reads what the source returns and works out how to read it, from these words.</span>
        </div>
        {asked?.work && tried?.proposed?.note && <p className="field-hint">{tried.proposed.note}</p>}
      </div>

      <details className="schedule-steps" open={readingOpen || readingProblem !== null} onToggle={(e) => setReadingOpen(e.currentTarget.open)}>
        <summary>How it is read</summary>
        <textarea className="mono" rows={10} spellCheck={false} value={reading} placeholder={JSON.stringify(WHOLE, null, 2)} onChange={(e) => setReading(e.target.value)} />
      </details>
      {readingProblem && <p className="field-problem">{readingProblem}</p>}

      <div className="field">
        <div className="row">
          <Button small disabled={sourceProblem !== null || readingProblem !== null || pending} icon={pending && !asked?.work ? <Spinner size={12} /> : undefined} onClick={tryIt}>
            Try
          </Button>
          <span className="field-hint">Everything present when the watch is saved counts as seen.</span>
        </div>
        {tried && <Tried tried={tried} />}
      </div>

      <div className="field">
        <span className="field-label">What counts</span>
        <div className="checks">
          <label className="check">
            <input type="checkbox" checked={counts.appear} onChange={(e) => setCounts({ ...counts, appear: e.target.checked })} /> An item appears
          </label>
          <label className="check">
            <input type="checkbox" checked={counts.change} onChange={(e) => setCounts({ ...counts, change: e.target.checked })} /> An item changes
          </label>
          <label className="check">
            <input type="checkbox" checked={counts.go} onChange={(e) => setCounts({ ...counts, go: e.target.checked })} /> An item goes away
          </label>
        </div>
      </div>

      <Field label="How often, in seconds" hint={`Read only while Arbor is open, ${LEAST_EVERY} seconds apart at least.`}>
        <input className="mono" inputMode="numeric" value={every} onChange={(e) => setEvery(e.target.value)} />
      </Field>
      {everyProblem && <p className="field-problem">{everyProblem}</p>}

      <Field label="Brief" hint="What matters here, what does not, and what to do about it, in your words. Triage goes by it, and what is started is shown it.">
        <SpeechArea rows={3} value={brief} onValue={setBrief} placeholder="What matters here, what does not, and what to do about it" />
      </Field>

      <div className="field">
        <div className="row row-top">
          <Field label="Triage">
            <select
              value={triage.provider}
              onChange={(e) => setTriage({ provider: e.target.value, model: e.target.value === LOCAL ? (usable[0]?.name ?? local[0]?.name ?? null) : null })}
            >
              {(local.length > 0 || onLocal) && <option value={LOCAL}>A local model (suggested: it costs nothing)</option>}
              {inOrder(providers).map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                  {p.needs_sign_in ? ' (not signed in)' : p.status === 'unavailable' ? ' (not set up)' : ''}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Model">
            {onLocal ? (
              <select value={triage.model ?? ''} onChange={(e) => setTriage({ provider: LOCAL, model: e.target.value || null })}>
                {triage.model === null && <option value="">Choose one</option>}
                {local.map((model) => (
                  <option key={model.id} value={model.name}>
                    {model.name} ({model.model}){model.enabled ? '' : ' (switched off)'}
                  </option>
                ))}
                {triage.model !== null && !local.some((model) => model.name === triage.model) && <option value={triage.model}>{triage.model} (no longer set up)</option>}
              </select>
            ) : (
              <ModelPicker bare models={triageModels} value={triage.model} unset="Default" onChange={(model) => setTriage({ provider: triage.provider, model })} />
            )}
          </Field>
        </div>
        <span className="field-hint">One turn each time something new is found, to say of each item whether to ignore it, note it, add it to a run, or start work. A small model does: a local one costs nothing.</span>
      </div>

      <div className="field">
        <span className="field-label">What it starts</span>
        <div className="choices choices-three">
          <button type="button" className={`choice ${runs === 'workflow' ? 'is-selected' : ''}`} aria-pressed={runs === 'workflow'} onClick={() => setRuns('workflow')}>
            <span className="choice-title">A workflow</span>
            <span className="choice-body">A workflow’s whole team, started afresh for each piece of work.</span>
          </button>
          <button type="button" className={`choice ${runs === 'agent' ? 'is-selected' : ''}`} aria-pressed={runs === 'agent'} onClick={() => setRuns('agent')}>
            <span className="choice-title">One agent</span>
            <span className="choice-body">One agent from your library, alone.</span>
          </button>
          <button type="button" className={`choice ${runs === 'architect' ? 'is-selected' : ''}`} aria-pressed={runs === 'architect'} onClick={() => setRuns('architect')}>
            <span className="choice-title">An architect</span>
            <span className="choice-body">An architect with no team, which may lay out its own.</span>
          </button>
        </div>
      </div>
      {runs === 'workflow' &&
        (workflows.length === 0 ? (
          <p className="field-problem">There are no workflows yet. Lay one out in Workflows first.</p>
        ) : (
          <Field label="Workflow">
            <select value={workflow} onChange={(e) => setWorkflow(Number(e.target.value))}>
              {workflows.map((w) => (
                <option key={w.id} value={w.id}>
                  {w.name}: {w.description}
                </option>
              ))}
            </select>
          </Field>
        ))}
      {runs === 'agent' &&
        (agents.length === 0 ? (
          <p className="field-problem">The library has no agents yet. Add one in Agents first.</p>
        ) : (
          <Field label="Agent">
            <select value={agent} onChange={(e) => setAgent(Number(e.target.value))}>
              {agents.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}: {a.description}
                </option>
              ))}
            </select>
          </Field>
        ))}
      {runs === 'architect' && (
        <div className="row row-top">
          <Field label="Runs on">
            <select
              value={lead}
              onChange={(e) => {
                setLead(e.target.value);
                setLeadModel(null);
                setLeadEffort(null);
              }}
            >
              {inOrder(providers).map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                  {p.needs_sign_in ? ' (not signed in)' : p.status === 'unavailable' ? ' (not set up)' : ''}
                </option>
              ))}
              <option value={SOONEST}>Whichever limit resets soonest</option>
              {lead !== SOONEST && !providers.some((p) => p.id === lead) && <option value={lead}>{lead} (not available)</option>}
            </select>
          </Field>
          {lead !== SOONEST && (
          <Field label="Model">
            <ModelPicker
              bare
              models={leadModels}
              value={leadModel}
              unset="Default"
              onChange={(model) => {
                setLeadModel(model);
                setLeadEffort(effortOn(leadModels, model, leadEffort, usualModel(leadModels)));
              }}
            />
          </Field>
          )}
          {lead !== SOONEST && (
          <Field label="Effort">
            <EffortPicker models={leadModels} model={leadModel} inherited={usualModel(leadModels)} value={leadEffort} onChange={setLeadEffort} />
          </Field>
          )}
        </div>
      )}
      {runs === 'architect' && lead === SOONEST && (
        <p className="field-hint">Chosen each time a run starts: the subscription you are signed in to whose usage limit starts over soonest and still has room, on its usual model, so that what is left of it is used before it is lost. When that runs out under a run, the run goes on with the next.</p>
      )}
      <FolderField cwd={cwd} setCwd={setCwd} hint="The work it starts is done inside this folder, as it is: not in a copy. A command is run here too." />
      <Field
        label="Other folders"
        hint="For a source whose items belong to more than one project. Say what each folder holds, as the items name it: the model that sorts an item chooses the folder its work is done in, and the folder above is for whatever belongs in none of these."
      >
        {others.map((other, at) => (
          <div className="row" key={at}>
            <input className="mono" spellCheck={false} value={other.cwd} placeholder="/home/me/dev/api" onChange={(e) => setOther(at, { cwd: e.target.value })} />
            {pickFolder && (
              <Button
                icon={<FolderOpen size={14} />}
                onClick={async () => {
                  const folder = await pickFolder();
                  if (folder) setOther(at, { cwd: folder });
                }}
              >
                Browse
              </Button>
            )}
            <input value={other.about} placeholder="What it holds: the repository acme/api" onChange={(e) => setOther(at, { about: e.target.value })} />
            <Button icon={<Trash2 size={14} />} title="Take this folder away" onClick={() => setOthers(others.filter((_, n) => n !== at))} />
          </div>
        ))}
        <div className="row">
          <Button small icon={<Plus size={12} />} onClick={() => setOthers([...others, { cwd: '', about: '' }])}>
            Add a folder
          </Button>
        </div>
      </Field>
      <PermissionField mode={mode} setMode={setMode} runsOn={runsOn} hint="Nobody is there to ask when it runs. Whatever it would have asked about is refused, and the run’s steps say so." />
    </Modal>
  );
}

/** What a source returned when tried, read as the watch would read it. */
function Tried({ tried }: { tried: WatchTry }) {
  if (tried.problem) return <p className="field-problem">{tried.problem}</p>;
  return (
    <div className="watch-tried">
      <p className="field-hint">
        {tried.entries} returned, {tried.items.length} count{tried.cut ? ', cut short at 200' : ''}.
      </p>
      {tried.by_text && <p className="field-hint">Nothing identifies an item but its own text, so a change cannot be told from a new item.</p>}
      {tried.items.length > 0 && (
        <ol className="watch-items">
          {tried.items.map((item, at) => (
            <li key={at}>
              <span className="mono">{item.id}</span> {item.title}
            </li>
          ))}
        </ol>
      )}
      <details className="schedule-steps">
        <summary>What the source returned</summary>
        <pre className="prompt-told">{tried.sample}</pre>
      </details>
    </div>
  );
}
