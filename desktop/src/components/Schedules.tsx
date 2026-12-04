// What is done on a timer: a question put to a session, or an agent from the library run on a
// task of its own. For each: what, when, and how the last time went.

import { Bot, CalendarClock, ChevronDown, ChevronRight, ExternalLink, FolderOpen, Play, Plus, Square, Trash2 } from 'lucide-react';
import { useEffect, useState } from 'react';
import { useStore } from '../store';
import { agentRunsOn, firstProvider, kindOf, permissionChoices, rememberedFolder, rememberedMode } from '../team';
import type { LibraryAgent, PermissionMode, ProviderInfo, Schedule, ScheduleRun } from '../types';
import { Modal } from './Dialogs';
import { SpeechArea, useAfterSpeech, useKept } from './Dictation';
import { Prose } from './Prose';
import { Button, Field, Spinner } from './ui';

const PRESETS: { label: string; cron: string }[] = [
  { label: 'Every 15 minutes', cron: '*/15 * * * *' },
  { label: 'Every hour', cron: '0 * * * *' },
  { label: 'Every day at 9:00', cron: '0 9 * * *' },
  { label: 'Weekdays at 9:00', cron: '0 9 * * 1-5' },
];

export function Schedules() {
  const schedules = useStore((s) => s.schedules);
  const nothingToSchedule = useStore((s) => s.cards.length === 0 && s.agents.length === 0);
  const [creating, setCreating] = useState(false);
  const now = useNow(schedules.some((schedule) => schedule.running !== null));

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Schedules</h1>
          <p className="page-sub">Run an agent from your library on a timer, or put a question to a feature’s session as if you had typed it there.</p>
        </div>
        <Button variant="primary" icon={<Plus size={15} />} disabled={nothingToSchedule} onClick={() => setCreating(true)}>
          New schedule
        </Button>
      </header>

      <div className="schedules">
        {schedules.length === 0 && (
          <div className="schedules-empty">
            <CalendarClock size={26} />
            <p>
              {nothingToSchedule
                ? 'Add an agent to the library, or create a feature on the board, first. A schedule runs an agent or asks a feature’s session.'
                : 'Nothing is scheduled. For example: run an agent every hour that merges the pull requests that are approved, or ask a session for a status summary every morning.'}
            </p>
          </div>
        )}
        {schedules.map((schedule) => (
          <ScheduleRow key={schedule.id} schedule={schedule} now={now} />
        ))}
      </div>
      {creating && <NewSchedule onClose={() => setCreating(false)} />}
    </div>
  );
}

function ScheduleRow({ schedule, now }: { schedule: Schedule; now: number }) {
  const card = useStore((s) => s.cards.find((c) => c.id === schedule.card));
  const agent = useStore((s) => s.agents.find((a) => a.id === schedule.job?.agent));
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const ask = useStore((s) => s.ask);
  const providers = useStore((s) => s.providers);
  const [showing, setShowing] = useState(false);
  const job = schedule.job;
  // What its agent may do with nobody there to ask, in the words the form that makes one uses.
  const leave = job && permissionChoices(kindOf(providers, agent?.provider ?? firstProvider(providers))).find((choice) => choice.mode === job.permission_mode);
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
              <button type="button" className="schedule-session" title="Open the library of agents" onClick={() => open({ kind: 'agents' })}>
                <Bot size={12} /> <span className="mono">{agent?.name ?? 'an agent that is gone'}</span>
              </button>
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
          <Button small icon={<ExternalLink size={12} />} onClick={() => open({ kind: 'feature', card: running.card! })} title="Open the agent's session while it works">
            Watch
          </Button>
        )}
        {running ? (
          <Button small icon={<Square size={10} fill="currentColor" />} onClick={() => send({ type: 'stop_schedule', id: schedule.id })} title="Stop the agent. The schedule stays.">
            Stop
          </Button>
        ) : (
          <Button small icon={<Play size={11} fill="currentColor" />} onClick={() => send({ type: 'run_schedule', id: schedule.id })} title={job ? 'Run it now' : 'Ask it now'}>
            {job ? 'Run now' : 'Ask now'}
          </Button>
        )}
        <button
          type="button"
          className="icon-btn"
          aria-label="Delete this schedule"
          title="Delete this schedule"
          onClick={() =>
            ask({
              title: 'Delete this schedule?',
              body: job
                ? `"${schedule.question}" will no longer be run${running ? ', and the agent at work on it now is stopped' : ''}. What it reported goes with it.`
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

/** What a schedule's agent reported each time it ran, the latest first and open. */
function Runs({ schedule, folder }: { schedule: Schedule; folder: string }) {
  const runs = [...schedule.earlier_runs, ...(schedule.last_run ? [schedule.last_run] : [])].reverse();
  // The run that is open, by when it started; the latest until another is chosen.
  const [chosen, setChosen] = useState<number | null>(null);
  const open = runs.find((run) => run.at_ms === chosen) ?? runs[0];
  return (
    <div className="schedule-runs">
      {runs.length > 1 && (
        <div className="schedule-run-list" role="tablist" aria-label="Runs">
          {runs.map((run) => (
            <button
              type="button"
              role="tab"
              aria-selected={run === open}
              key={run.at_ms}
              className={`preset ${run === open ? 'is-selected' : ''} ${run.delivered ? '' : 'tone-red'}`}
              onClick={() => setChosen(run.at_ms)}
            >
              {new Date(run.at_ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit' })}
            </button>
          ))}
        </div>
      )}
      <Run run={open} folder={folder} />
    </div>
  );
}

function Run({ run, folder }: { run: ScheduleRun; folder: string }) {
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
        <div>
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

function NewSchedule({ onClose }: { onClose(): void }) {
  const cards = useStore((s) => s.cards);
  const agents = useStore((s) => s.agents);
  const providers = useStore((s) => s.providers);
  const defaultCwd = useStore((s) => s.defaultCwd);
  const backend = useStore((s) => s.backend);
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const view = useStore((s) => s.view);
  // Running an agent is what is offered first, wherever there is one to run.
  const [runs, setRuns] = useState(agents.length > 0);
  const [card, setCard] = useState<number>(view.kind === 'feature' ? view.card : (cards[0]?.id ?? 0));
  const [agent, setAgent] = useState<number>(agents[0]?.id ?? 0);
  const [cwd, setCwd] = useState(() => rememberedFolder() || defaultCwd);
  const [mode, setMode] = useState<PermissionMode>(rememberedMode);
  // Kept, so that words arriving after the form has gone still reach what it creates.
  const [question, setQuestion, asked] = useKept('');
  const [cron, setCron] = useState(PRESETS[2].cron);
  const fields = cron.trim().split(/\s+/).filter(Boolean).length;
  const chosen = cards.find((c) => c.id === card);
  const picked = agents.find((a) => a.id === agent);
  const target = runs ? picked !== undefined && cwd.trim() !== '' : chosen !== undefined;
  const fits = fields === 5 && target;
  const ready = question.trim() !== '' && fits;
  // Pressed while still talking, it goes ahead once the last words are in: also when the form
  // was closed meanwhile, unless by Cancel.
  const [create, waiting, speech] = useAfterSpeech(() => {
    if (!fits || asked.current.trim() === '') return;
    const what = { question: asked.current.trim(), cron: cron.trim() };
    send({
      type: 'create_schedule',
      draft: runs ? { ...what, card: null, job: { agent, cwd: cwd.trim(), permission_mode: mode } } : { ...what, card, job: null },
    });
    if (!speech.left()) onClose();
  });
  const cancel = () => {
    speech.drop();
    onClose();
  };

  return (
    <Modal
      wide
      title="New schedule"
      onClose={onClose}
      footer={
        <>
          <Button onClick={cancel}>Cancel</Button>
          <Button
            variant="primary"
            disabled={!ready || waiting !== null}
            icon={waiting !== null ? <Spinner size={13} /> : undefined}
            aria-busy={waiting !== null}
            onClick={create}
          >
            Create schedule
          </Button>
        </>
      }
    >
      <div className="field">
        <span className="field-label">What it does</span>
        <div className="choices">
          <button type="button" className={`choice ${runs ? 'is-selected' : ''}`} aria-pressed={runs} onClick={() => setRuns(true)}>
            <span className="choice-title">Run an agent</span>
            <span className="choice-body">An agent from your library is started afresh each time, does its task in a folder, and leaves a report here.</span>
          </button>
          <button type="button" className={`choice ${runs ? '' : 'is-selected'}`} aria-pressed={!runs} onClick={() => setRuns(false)}>
            <span className="choice-title">Ask a session</span>
            <span className="choice-body">A question is delivered to a feature’s session as if you had typed it there, and answered in that conversation.</span>
          </button>
        </div>
      </div>

      {runs && agents.length === 0 && (
        <p className="field-problem">
          The library has no agents yet.{' '}
          <button
            type="button"
            className="schedule-session"
            onClick={() => {
              onClose();
              open({ kind: 'agents' });
            }}
          >
            Add one in Agents
          </button>
          , then schedule it here.
        </p>
      )}
      {!runs && cards.length === 0 && <p className="field-problem">There is no feature to ask yet. Create one on the board first.</p>}

      {runs && agents.length > 0 && (
        <>
          <Field label="Agent" hint={picked ? ranOn(picked, providers) : undefined}>
            <select value={agent} onChange={(e) => setAgent(Number(e.target.value))}>
              {agents.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}: {a.description}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Folder" hint="The agent works inside this folder, as it is: not in a copy.">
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
        </>
      )}
      {!runs && cards.length > 0 && (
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

      {runs ? (
        <Field label="Task" hint="What it is given each time, with its own standing instructions and what it reported the time before. It sees nothing else.">
          <SpeechArea autoFocus rows={3} value={question} onValue={setQuestion} placeholder="Merge the open pull requests that are approved and mergeable. Leave the others alone." />
        </Field>
      ) : (
        <Field label="Question" hint="Delivered to the session's architect as a message. If its agents are stopped, the session is reopened first.">
          <SpeechArea autoFocus rows={3} value={question} onValue={setQuestion} placeholder="Summarise what changed since yesterday and anything that is blocked." />
        </Field>
      )}

      {runs && agents.length > 0 && (
        <Field label="Permissions" hint="Nobody is there to ask when it runs. Whatever it would have asked about is refused, and its report says so.">
          <select value={mode} onChange={(e) => setMode(e.target.value as PermissionMode)}>
            {permissionChoices(kindOf(providers, picked?.provider ?? firstProvider(providers))).map((choice) => (
              <option key={choice.mode} value={choice.mode}>
                {choice.mode === 'default' ? 'Only what your CLI settings already allow' : choice.line}
              </option>
            ))}
          </select>
        </Field>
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
          Cron format, in this computer's local time: minute, hour, day of month, month, day of week. Schedules only run while Arbor is open.
        </span>
      </div>
    </Modal>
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
function shortFolder(folder: string): string {
  const parts = folder.split(/[\\/]/).filter(Boolean);
  return parts.length <= 2 ? folder : `…/${parts.slice(-2).join('/')}`;
}

/** The current time, refreshed often enough for "in 4 min" to stay true, and for a run under way to be seen going on. */
function useNow(busy: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), busy ? 1_000 : 15_000);
    return () => clearInterval(timer);
  }, [busy]);
  return now;
}

function until(at: number, now: number): string {
  const minutes = Math.round((at - now) / 60_000);
  if (minutes < 1) return 'in under a minute';
  if (minutes < 60) return `in ${minutes} min`;
  if (minutes < 24 * 60) return `in ${Math.floor(minutes / 60)}h ${minutes % 60}m`;
  return new Date(at).toLocaleString(undefined, { weekday: 'short', hour: '2-digit', minute: '2-digit' });
}

function ago(at: number, now: number): string {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return 'Just now';
  if (minutes < 60) return `${minutes} min ago`;
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)}h ago`;
  return new Date(at).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
}

/** How long something took or has been going. */
function lasted(ms: number): string {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${seconds % 60}s`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}
