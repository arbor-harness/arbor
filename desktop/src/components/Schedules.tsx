// What is done on a timer: a task given to a workflow's whole team or to one agent from the
// library, or a question put to a session. For each: what, when, and how the last time went.

import { Bot, CalendarClock, ChevronDown, ChevronRight, ExternalLink, FolderOpen, Pencil, Play, Plus, Square, Trash2, Workflow as WorkflowIcon } from 'lucide-react';
import { type KeyboardEvent, type ReactNode, useEffect, useMemo, useState } from 'react';
import { useStore } from '../store';
import { agentRunsOn, firstProvider, kindOf, permissionChoices, rememberedFolder, rememberedMode } from '../team';
import type { LibraryAgent, PermissionMode, ProviderInfo, Schedule, ScheduleRun, Workflow } from '../types';
import { Modal } from './Dialogs';
import { SpeechArea, useAfterSpeech, useKept } from './Dictation';
import { Prose } from './Prose';
import { Button, Field, Spinner } from './ui';

const PRESETS: { label: string; cron: string }[] = [
  { label: 'Every 15 minutes', cron: '*/15 * * * *' },
  { label: 'Every hour', cron: '0 * * * *' },
  { label: 'Every day at 9:00', cron: '0 9 * * *' },
  { label: 'Weekdays at 9:00', cron: '0 9 * * 1-5' },
  { label: 'Mondays at 9:00', cron: '0 9 * * 1' },
  { label: 'Every night at 1:00', cron: '0 1 * * *' },
];

/** What a schedule does: gives a task to a workflow's team, or to one agent, or asks a session. */
type Does = 'workflow' | 'agent' | 'ask';

function does(schedule: Schedule): Does {
  if (!schedule.job) return 'ask';
  return schedule.job.workflow != null ? 'workflow' : 'agent';
}

/** A workflow's team in a line: who is in it, and the order it works in. */
function teamLine(workflow: Workflow, agents: LibraryAgent[]): string {
  const team = workflow.team;
  const names = [...team.workers.map((w) => w.name), ...team.library.map((id) => agents.find((a) => a.id === id)?.name).filter((name): name is string => !!name)];
  const who = names.length === 0 ? 'An architect alone' : `An architect with ${names.join(', ')}`;
  const order = team.stages.map((stage) => stage.name).join(' → ');
  return order ? `${who}. Stages: ${order}.` : `${who}.`;
}

export function Schedules() {
  // A workflow's test is a schedule in hiding: shown with its workflow, not here.
  const all = useStore((s) => s.schedules);
  const schedules = useMemo(() => all.filter((schedule) => !schedule.trial), [all]);
  const nothingToSchedule = useStore((s) => s.cards.length === 0 && s.agents.length === 0 && s.workflows.length === 0);
  // The form that is open: for a new schedule, or to change the one with this id.
  const [form, setForm] = useState<'new' | number | null>(null);
  const changing = schedules.find((schedule) => schedule.id === form);
  const now = useNow(schedules.some((schedule) => schedule.running !== null));

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Schedules</h1>
          <p className="page-sub">Give a task to a workflow’s whole team on a timer, or to one agent from your library, or put a question to a feature’s session as if you had typed it there.</p>
        </div>
        <Button variant="primary" icon={<Plus size={15} />} disabled={nothingToSchedule} onClick={() => setForm('new')}>
          New schedule
        </Button>
      </header>

      <div className="schedules">
        {schedules.length === 0 && (
          <div className="schedules-empty">
            <CalendarClock size={26} />
            <p>
              {nothingToSchedule
                ? 'Lay out a workflow, add an agent to the library, or create a feature on the board, first. A schedule runs a workflow or an agent, or asks a feature’s session.'
                : 'Nothing is scheduled. For example: run your build-and-review workflow every night on the open tickets, run an agent every hour that merges the pull requests that are approved, or ask a session for a status summary every morning.'}
            </p>
          </div>
        )}
        {schedules.map((schedule) => (
          <ScheduleRow key={schedule.id} schedule={schedule} now={now} onChange={() => setForm(schedule.id)} />
        ))}
      </div>
      {form === 'new' && <ScheduleForm onClose={() => setForm(null)} />}
      {changing && <ScheduleForm key={changing.id} changing={changing} onClose={() => setForm(null)} />}
    </div>
  );
}

function ScheduleRow({ schedule, now, onChange }: { schedule: Schedule; now: number; onChange(): void }) {
  const card = useStore((s) => s.cards.find((c) => c.id === schedule.card));
  const agent = useStore((s) => s.agents.find((a) => a.id === schedule.job?.agent));
  const workflow = useStore((s) => s.workflows.find((w) => w.id === schedule.job?.workflow));
  const agents = useStore((s) => s.agents);
  const kind = does(schedule);
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const ask = useStore((s) => s.ask);
  const providers = useStore((s) => s.providers);
  const [showing, setShowing] = useState(false);
  const job = schedule.job;
  // What its agent may do with nobody there to ask, in the words the form that makes one uses.
  const runsOn = (kind === 'workflow' ? workflow?.team.provider : agent?.provider) || firstProvider(providers);
  const leave = job && permissionChoices(kindOf(providers, runsOn)).find((choice) => choice.mode === job.permission_mode);
  const last = schedule.last_run;
  const running = schedule.running;
  const runs = (last ? 1 : 0) + schedule.earlier_runs.length;
  return (
    <article className={`schedule ${schedule.enabled ? '' : 'is-off'}`}>
      <button
        type="button"
        role="switch"
        aria-checked={schedule.enabled}
        aria-label={schedule.enabled ? 'Switch this schedule off' : 'Switch this schedule on'}
        className={`switch ${schedule.enabled ? 'is-on' : ''}`}
        onClick={() => send({ type: 'set_schedule_enabled', id: schedule.id, enabled: !schedule.enabled })}
      />
      <div className="schedule-main">
        <p className="schedule-question">{schedule.question}</p>
        <div className="schedule-meta">
          {job ? (
            <>
              {kind === 'workflow' ? (
                <button type="button" className="schedule-session" title={workflow ? `${teamLine(workflow, agents)} Open the workflows.` : 'Open the workflows'} onClick={() => open({ kind: 'workflows' })}>
                  <WorkflowIcon size={12} /> <span className="mono">{workflow?.name ?? 'a workflow that is gone'}</span>
                </button>
              ) : (
                <button type="button" className="schedule-session" title="Open the library of agents" onClick={() => open({ kind: 'agents' })}>
                  <Bot size={12} /> <span className="mono">{agent?.name ?? 'an agent that is gone'}</span>
                </button>
              )}
              <span className="mono schedule-folder" title={job.cwd}>
                {shortFolder(job.cwd)}
              </span>
              {leave && <span title={leave.line}>{leave.title}</span>}
            </>
          ) : (
            <button type="button" className="schedule-session" onClick={() => card && open({ kind: 'feature', card: card.id })}>
              {card?.title ?? 'A feature that no longer exists'}
            </button>
          )}
          <span>{schedule.description || schedule.cron}</span>
          <span className="mono">{schedule.cron}</span>
          {schedule.made_by && <span title="It was set up with Arbor’s tools, not by you here. Whoever it speaks to is told so.">Set up by {schedule.made_by}</span>}
        </div>
      </div>
      <div className="schedule-times">
        {running ? (
          <span className="schedule-next schedule-running" title={running.doing ?? undefined}>
            <Spinner size={11} /> At work for {lasted(now - running.since_ms)}
            {running.doing ? `: ${running.doing}` : ''}
          </span>
        ) : (
          <span className="schedule-next">{schedule.enabled && schedule.next_run_ms !== null ? `Next ${until(schedule.next_run_ms, now)}` : 'Switched off'}</span>
        )}
        <span className={last && !last.delivered ? 'tone-red' : ''} title={last ? new Date(last.at_ms).toLocaleString() : undefined}>
          {last ? `${ago(last.at_ms, now)}: ${last.note}` : 'Has not run yet'}
        </span>
      </div>
      <div className="schedule-actions">
        {job && runs > 0 && (
          <Button small icon={showing ? <ChevronDown size={12} /> : <ChevronRight size={12} />} aria-expanded={showing} onClick={() => setShowing(!showing)} title="What it reported, each time it ran">
            Reports
          </Button>
        )}
        {running?.card != null && (
          <Button small icon={<ExternalLink size={12} />} onClick={() => open({ kind: 'feature', card: running.card! })} title={kind === 'workflow' ? 'Open the team’s session while it works' : 'Open the agent’s session while it works'}>
            Watch
          </Button>
        )}
        {running ? (
          <Button small icon={<Square size={10} fill="currentColor" />} onClick={() => send({ type: 'stop_schedule', id: schedule.id })} title="Stop this run. The schedule stays.">
            Stop
          </Button>
        ) : (
          <Button small icon={<Play size={11} fill="currentColor" />} onClick={() => send({ type: 'run_schedule', id: schedule.id })} title={job ? 'Run it now' : 'Ask it now'}>
            {job ? 'Run now' : 'Ask now'}
          </Button>
        )}
        <button type="button" className="icon-btn" aria-label="Change this schedule" title="Change what it does, or when" onClick={onChange}>
          <Pencil size={14} />
        </button>
        <button
          type="button"
          className="icon-btn"
          aria-label="Delete this schedule"
          title="Delete this schedule"
          onClick={() =>
            ask({
              title: 'Delete this schedule?',
              body: job
                ? `"${schedule.question}" will no longer be run${running ? ', and the run at work on it now is stopped' : ''}. What it reported goes with it.`
                : `"${schedule.question}" will no longer be asked.`,
              action: 'Delete',
              danger: true,
              run: () => send({ type: 'delete_schedule', id: schedule.id }),
            })
          }
        >
          <Trash2 size={15} />
        </button>
      </div>
      {job && showing && runs > 0 && <Runs schedule={schedule} folder={job.cwd} />}
    </article>
  );
}

/** The day a run was on, as the heading its runs are listed under. */
function dayOf(at: number, now: number): string {
  const day = new Date(at);
  const days = Math.round((new Date(now).setHours(0, 0, 0, 0) - new Date(at).setHours(0, 0, 0, 0)) / 86_400_000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  return day.toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' });
}

/** How one row of a [`DayList`] reads: a mark, when, a few words where it has any, and what came of it. */
export interface DayRow {
  tone?: 'failed' | 'busy' | 'quiet';
  name?: string;
  end: string;
  title?: string;
}

/**
 * Things that happened, listed by day down the side, the latest first, with the one chosen open
 * beside them: a schedule's runs, a watch's runs, and what a watch found. The list scrolls,
 * however many there are, and one thing alone is shown without a list.
 */
export function DayList<T>({
  items,
  at,
  id,
  label,
  count,
  filter,
  row,
  wide,
  children,
}: {
  /** The latest first. */
  items: T[];
  /** When it was, and what tells it from the others. */
  at(item: T): number;
  id(item: T): number;
  label: string;
  count: string;
  filter?: ReactNode;
  row(item: T): DayRow;
  /** Its rows have a name, and so need the room. */
  wide?: boolean;
  children(open: T): ReactNode;
}) {
  // The one that is open; the latest until another is chosen.
  const [chosen, setChosen] = useState<number | null>(null);
  const now = useNow(false);
  const open = items.find((item) => id(item) === chosen) ?? items[0];
  if (open === undefined) return null;
  if (items.length === 1 && !filter) return <div className="schedule-runs">{children(open)}</div>;
  const days: { day: string; items: T[] }[] = [];
  for (const item of items) {
    const day = dayOf(at(item), now);
    if (days[days.length - 1]?.day === day) days[days.length - 1].items.push(item);
    else days.push({ day, items: [item] });
  }
  // The arrow keys walk the list, as in any list of things to choose among.
  const step = (event: KeyboardEvent<HTMLDivElement>) => {
    const by = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0;
    if (by === 0) return;
    event.preventDefault();
    const next = items[items.indexOf(open) + by];
    if (next === undefined) return;
    setChosen(id(next));
    event.currentTarget.querySelector<HTMLElement>(`[data-run="${id(next)}"]`)?.focus();
  };
  return (
    <div className={`schedule-runs has-list ${wide ? 'is-wide' : ''}`}>
      <div className="schedule-run-side">
        <p className="schedule-run-count">
          <span>{count}</span>
          {filter}
        </p>
        <div className="schedule-run-list" role="listbox" aria-label={label} onKeyDown={step}>
          {days.map((group) => (
            <div key={group.day} role="group" aria-label={group.day}>
              <p className="schedule-run-day">{group.day}</p>
              {group.items.map((item) => {
                const shown = row(item);
                return (
                  <button
                    type="button"
                    role="option"
                    aria-selected={item === open}
                    tabIndex={item === open ? 0 : -1}
                    data-run={id(item)}
                    key={id(item)}
                    className={`schedule-run-row ${item === open ? 'is-selected' : ''} ${shown.tone ? `is-${shown.tone}` : ''}`}
                    title={shown.title}
                    onClick={() => setChosen(id(item))}
                  >
                    <span className="schedule-run-dot" aria-hidden />
                    <span className="schedule-run-time">{new Date(at(item)).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })}</span>
                    {shown.name !== undefined && <span className="schedule-run-name">{shown.name}</span>}
                    <span className="schedule-run-took">{shown.end}</span>
                  </button>
                );
              })}
            </div>
          ))}
        </div>
      </div>
      {children(open)}
    </div>
  );
}

/** What a schedule's agent reported each time it ran. */
export function Runs({ schedule, folder }: { schedule: Schedule; folder: string }) {
  const runs = useMemo(() => [...schedule.earlier_runs, ...(schedule.last_run ? [schedule.last_run] : [])].reverse(), [schedule.earlier_runs, schedule.last_run]);
  const [failedOnly, setFailedOnly] = useState(false);
  const failed = runs.filter((run) => !run.delivered).length;
  const listed = failedOnly && failed > 0 ? runs.filter((run) => !run.delivered) : runs;
  return (
    <DayList
      items={listed}
      at={(run) => run.at_ms}
      id={(run) => run.at_ms}
      label="Runs"
      count={`${runs.length} runs${failed > 0 ? `, ${failed} failed` : ''}`}
      filter={
        failed > 0 && failed < runs.length ? (
          <button type="button" className={`schedule-run-filter ${failedOnly ? 'is-on' : ''}`} aria-pressed={failedOnly} onClick={() => setFailedOnly(!failedOnly)}>
            Failed only
          </button>
        ) : undefined
      }
      row={(run) => ({ tone: run.delivered ? undefined : 'failed', end: run.delivered ? (run.took_ms !== null ? lasted(run.took_ms) : '') : 'Failed', title: run.note })}
    >
      {(run) => <Run run={run} folder={folder} />}
    </DayList>
  );
}

export function Run({ run, folder }: { run: ScheduleRun; folder: string }) {
  const open = useStore((s) => s.open);
  const session = useStore((s) => (run.card != null ? s.runCards.some((c) => c.id === run.card) : false));
  return (
    <div className="schedule-run">
      <p className="schedule-run-head">
        <span className={run.delivered ? '' : 'tone-red'}>{run.note}</span>
        <span>
          {new Date(run.at_ms).toLocaleString()}
          {run.took_ms !== null ? `, took ${lasted(run.took_ms)}` : ''}
        </span>
      </p>
      {session && run.card != null && (
        <div className="schedule-run-open">
          <Button small icon={<ExternalLink size={12} />} onClick={() => open({ kind: 'feature', card: run.card! })} title="Open this run as a session, with its agents and changes">
            Open session
          </Button>
        </div>
      )}
      {run.report ? <Prose text={run.report} folder={folder} /> : <p className="schedule-run-none">It left no report.</p>}
      {run.steps.length > 0 && (
        <details className="schedule-steps">
          <summary>
            What it did ({run.steps.length} {run.steps.length === 1 ? 'step' : 'steps'})
          </summary>
          <ol>
            {run.steps.map((step, at) => (
              <li key={at} className={`mono ${step.startsWith('Refused') ? 'tone-red' : ''}`}>
                {step}
              </li>
            ))}
          </ol>
        </details>
      )}
    </div>
  );
}

/** The form a schedule is made with, or with `changing` the one it is changed with. */
function ScheduleForm({ changing, onClose }: { changing?: Schedule; onClose(): void }) {
  const cards = useStore((s) => s.cards);
  const agents = useStore((s) => s.agents);
  const workflows = useStore((s) => s.workflows);
  const providers = useStore((s) => s.providers);
  const defaultCwd = useStore((s) => s.defaultCwd);
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const view = useStore((s) => s.view);
  // A workflow is what is offered first, wherever there is one to run: then an agent alone.
  const [kind, setKind] = useState<Does>(() => (changing ? does(changing) : workflows.length > 0 ? 'workflow' : agents.length > 0 ? 'agent' : 'ask'));
  const [card, setCard] = useState<number>(changing?.card ?? (view.kind === 'feature' ? view.card : (cards[0]?.id ?? 0)));
  const [agent, setAgent] = useState<number>(changing?.job?.agent || (agents[0]?.id ?? 0));
  const [workflow, setWorkflow] = useState<number>(changing?.job?.workflow ?? workflows[0]?.id ?? 0);
  const [cwd, setCwd] = useState(() => changing?.job?.cwd ?? (rememberedFolder() || defaultCwd));
  const [mode, setMode] = useState<PermissionMode>(() => changing?.job?.permission_mode ?? rememberedMode());
  // Kept, so that words arriving after the form has gone still reach what it creates.
  const [question, setQuestion, asked] = useKept(changing?.question ?? '');
  const [cron, setCron] = useState(changing?.cron ?? PRESETS[2].cron);
  const fields = cron.trim().split(/\s+/).filter(Boolean).length;
  const chosen = cards.find((c) => c.id === card);
  const picked = agents.find((a) => a.id === agent);
  const laidOut = workflows.find((w) => w.id === workflow);
  const runs = kind !== 'ask';
  // What there is to pick from, for what it does.
  const some = kind === 'workflow' ? workflows.length > 0 : kind === 'agent' ? agents.length > 0 : cards.length > 0;
  const target = kind === 'workflow' ? laidOut !== undefined && cwd.trim() !== '' : kind === 'agent' ? picked !== undefined && cwd.trim() !== '' : chosen !== undefined;
  const fits = fields === 5 && target;
  const ready = question.trim() !== '' && fits;
  // The CLI its permissions are those of: the workflow's, or the agent's.
  const runsOn = (kind === 'workflow' ? laidOut?.team.provider : picked?.provider) || firstProvider(providers);
  // Pressed while still talking, it goes ahead once the last words are in: also when the form
  // was closed meanwhile, unless by Cancel.
  const [save, waiting, speech] = useAfterSpeech(() => {
    if (!fits || asked.current.trim() === '') return;
    const what = { question: asked.current.trim(), cron: cron.trim() };
    const job = { cwd: cwd.trim(), permission_mode: mode };
    const draft =
      kind === 'workflow'
        ? { ...what, card: null, job: { ...job, agent: 0, workflow } }
        : kind === 'agent'
          ? { ...what, card: null, job: { ...job, agent, workflow: null } }
          : { ...what, card, job: null };
    send(changing ? { type: 'update_schedule', id: changing.id, draft } : { type: 'create_schedule', draft });
    if (!speech.left()) onClose();
  });
  const cancel = () => {
    speech.drop();
    onClose();
  };
  const goTo = (page: 'workflows' | 'agents') => {
    onClose();
    open({ kind: page });
  };

  return (
    <Modal
      wide
      title={changing ? 'Change schedule' : 'New schedule'}
      onClose={onClose}
      footer={
        <>
          <Button onClick={cancel}>Cancel</Button>
          <Button
            variant="primary"
            disabled={!ready || waiting !== null}
            icon={waiting !== null ? <Spinner size={13} /> : undefined}
            aria-busy={waiting !== null}
            onClick={save}
          >
            {changing ? 'Save changes' : 'Create schedule'}
          </Button>
        </>
      }
    >
      <div className="field">
        <span className="field-label">What it does</span>
        <div className="choices choices-three">
          <button type="button" className={`choice ${kind === 'workflow' ? 'is-selected' : ''}`} aria-pressed={kind === 'workflow'} onClick={() => setKind('workflow')}>
            <span className="choice-title">Run a workflow</span>
            <span className="choice-body">A whole team is started afresh each time: an architect with the workflow’s agents, working through its stages. It leaves a report here.</span>
          </button>
          <button type="button" className={`choice ${kind === 'agent' ? 'is-selected' : ''}`} aria-pressed={kind === 'agent'} onClick={() => setKind('agent')}>
            <span className="choice-title">Run one agent</span>
            <span className="choice-body">One agent from your library, alone, for a small chore. It does its task in a folder and leaves a report here.</span>
          </button>
          <button type="button" className={`choice ${kind === 'ask' ? 'is-selected' : ''}`} aria-pressed={kind === 'ask'} onClick={() => setKind('ask')}>
            <span className="choice-title">Ask a session</span>
            <span className="choice-body">A question is delivered to a feature’s session as if you had typed it there, and answered in that conversation.</span>
          </button>
        </div>
      </div>

      {kind === 'workflow' && workflows.length === 0 && (
        <p className="field-problem">
          There are no workflows yet.{' '}
          <button type="button" className="schedule-session" onClick={() => goTo('workflows')}>
            Lay one out in Workflows
          </button>
          , then schedule it here.
        </p>
      )}
      {kind === 'agent' && agents.length === 0 && (
        <p className="field-problem">
          The library has no agents yet.{' '}
          <button type="button" className="schedule-session" onClick={() => goTo('agents')}>
            Add one in Agents
          </button>
          , then schedule it here.
        </p>
      )}
      {kind === 'ask' && cards.length === 0 && <p className="field-problem">There is no feature to ask yet. Create one on the board first.</p>}

      {kind === 'workflow' && some && (
        <Field label="Workflow" hint={laidOut ? `${teamLine(laidOut, agents)} Each run uses the workflow and its agents as they are then, so what you put right there is right here.` : undefined}>
          <select value={workflow} onChange={(e) => setWorkflow(Number(e.target.value))}>
            {workflows.map((w) => (
              <option key={w.id} value={w.id}>
                {w.name}: {w.description}
              </option>
            ))}
          </select>
        </Field>
      )}
      {kind === 'agent' && some && (
        <Field label="Agent" hint={picked ? ranOn(picked, providers) : undefined}>
          <select value={agent} onChange={(e) => setAgent(Number(e.target.value))}>
            {agents.map((a) => (
              <option key={a.id} value={a.id}>
                {a.name}: {a.description}
              </option>
            ))}
          </select>
        </Field>
      )}
      {runs && some && (
        <FolderField cwd={cwd} setCwd={setCwd} hint={`${kind === 'workflow' ? 'The team works' : 'The agent works'} inside this folder, as it is: not in a copy. What it changes is changed there.`} />
      )}
      {kind === 'ask' && some && (
        <Field label="Session to ask" hint={chosen && !chosen.session ? 'This feature has not been started yet. The question can only be delivered once it has.' : undefined}>
          <select value={card} onChange={(e) => setCard(Number(e.target.value))}>
            {cards.map((c) => (
              <option key={c.id} value={c.id}>
                {c.title}
              </option>
            ))}
          </select>
        </Field>
      )}

      {kind === 'workflow' && (
        <Field label="Task" hint="What the team is given each time, as a feature’s brief would be, with what it reported the time before. It sees nothing else.">
          <SpeechArea autoFocus rows={3} value={question} onValue={setQuestion} placeholder="Take the oldest open ticket labelled ready, build it, and open a pull request. If none is ready, say so and stop." />
        </Field>
      )}
      {kind === 'agent' && (
        <Field label="Task" hint="What it is given each time, with its own standing instructions and what it reported the time before. It sees nothing else.">
          <SpeechArea autoFocus rows={3} value={question} onValue={setQuestion} placeholder="Merge the open pull requests that are approved and mergeable. Leave the others alone." />
        </Field>
      )}
      {kind === 'ask' && (
        <Field label="Question" hint="Delivered to the session's architect as a message. If its agents are stopped, the session is reopened first.">
          <SpeechArea autoFocus rows={3} value={question} onValue={setQuestion} placeholder="Summarise what changed since yesterday and anything that is blocked." />
        </Field>
      )}

      {runs && some && (
        <PermissionField
          mode={mode}
          setMode={setMode}
          runsOn={runsOn}
          hint={`Nobody is there to ask when it runs. Whatever ${kind === 'workflow' ? 'the team' : 'it'} would have asked about is refused, and the run’s steps say so.${kind === 'workflow' ? ' A run has three hours.' : ' A run has 45 minutes.'}`}
        />
      )}

      <div className="field">
        <span className="field-label">When</span>
        <div className="presets">
          {PRESETS.map((preset) => (
            <button type="button" key={preset.cron} className={`preset ${cron.trim() === preset.cron ? 'is-selected' : ''}`} onClick={() => setCron(preset.cron)}>
              {preset.label}
            </button>
          ))}
        </div>
        <input className="mono" spellCheck={false} value={cron} onChange={(e) => setCron(e.target.value)} aria-label="Cron expression" />
        <span className={`field-hint ${fields === 5 ? '' : 'tone-red'}`}>
          Pick one above, or write your own in cron format, in this computer’s local time: minute, hour, day of month, month, day of week. Schedules only run while Arbor is open.
        </span>
      </div>
    </Modal>
  );
}

/** The folder a run works in: typed, or picked where the app can. */
export function FolderField({ cwd, setCwd, hint }: { cwd: string; setCwd(folder: string): void; hint: string }) {
  const backend = useStore((s) => s.backend);
  return (
    <Field label="Folder" hint={hint}>
      <div className="row">
        <input value={cwd} onChange={(e) => setCwd(e.target.value)} spellCheck={false} className="mono" />
        {backend?.pickFolder && (
          <Button
            icon={<FolderOpen size={14} />}
            onClick={async () => {
              const folder = await backend.pickFolder!();
              if (folder) setCwd(folder);
            }}
          >
            Browse
          </Button>
        )}
      </div>
    </Field>
  );
}

/** What a run may do with nobody there to ask, among the choices of the CLI it runs on. */
export function PermissionField({ mode, setMode, runsOn, hint }: { mode: PermissionMode; setMode(mode: PermissionMode): void; runsOn: string; hint: string }) {
  const providers = useStore((s) => s.providers);
  return (
    <Field label="Permissions" hint={hint}>
      <select value={mode} onChange={(e) => setMode(e.target.value as PermissionMode)}>
        {permissionChoices(kindOf(providers, runsOn)).map((choice) => (
          <option key={choice.mode} value={choice.mode}>
            {choice.mode === 'default' ? 'Only what your CLI settings already allow' : choice.line}
          </option>
        ))}
      </select>
    </Field>
  );
}

/** What a scheduled agent runs on. One set to follow its feature has none here, and runs on the first CLI. */
function ranOn(agent: LibraryAgent, providers: ProviderInfo[]): string {
  if (agent.provider !== null) return `Runs on ${agentRunsOn(agent, providers)}.`;
  const first = firstProvider(providers);
  const label = providers.find((p) => p.id === first)?.label ?? first;
  return `Runs on ${label}, on its usual model: this agent is set to run on whatever its feature runs on, and here it has no feature.`;
}

/** A folder in little room: its last two parts. */
export function shortFolder(folder: string): string {
  const parts = folder.split(/[\\/]/).filter(Boolean);
  return parts.length <= 2 ? folder : `…/${parts.slice(-2).join('/')}`;
}

/** The current time, refreshed often enough for "in 4 min" to stay true, and for a run under way to be seen going on. */
export function useNow(busy: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), busy ? 1_000 : 15_000);
    return () => clearInterval(timer);
  }, [busy]);
  return now;
}

export function until(at: number, now: number): string {
  const minutes = Math.round((at - now) / 60_000);
  if (minutes < 1) return 'in under a minute';
  if (minutes < 60) return `in ${minutes} min`;
  if (minutes < 24 * 60) return `in ${Math.floor(minutes / 60)}h ${minutes % 60}m`;
  return new Date(at).toLocaleString(undefined, { weekday: 'short', hour: '2-digit', minute: '2-digit' });
}

export function ago(at: number, now: number): string {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return 'Just now';
  if (minutes < 60) return `${minutes} min ago`;
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)}h ago`;
  return new Date(at).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
}

/** How long something took or has been going. */
export function lasted(ms: number): string {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${seconds % 60}s`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}
