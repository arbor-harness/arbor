// Questions put to a session on a timer: what is asked, of which session, when, and how the
// last time went.

import { CalendarClock, Play, Plus, Trash2 } from 'lucide-react';
import { useEffect, useState } from 'react';
import { useStore } from '../store';
import type { Schedule } from '../types';
import { Modal } from './Dialogs';
import { SpeechArea, useAfterSpeech } from './Dictation';
import { Button, Field, Spinner } from './ui';

const PRESETS: { label: string; cron: string }[] = [
  { label: 'Every 15 minutes', cron: '*/15 * * * *' },
  { label: 'Every hour', cron: '0 * * * *' },
  { label: 'Every day at 9:00', cron: '0 9 * * *' },
  { label: 'Weekdays at 9:00', cron: '0 9 * * 1-5' },
];

export function Schedules() {
  const schedules = useStore((s) => s.schedules);
  const cards = useStore((s) => s.cards);
  const [creating, setCreating] = useState(false);
  const now = useNow();

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Schedules</h1>
          <p className="page-sub">Put a question to a session on a timer. It is delivered as if you had typed it there.</p>
        </div>
        <Button variant="primary" icon={<Plus size={15} />} disabled={cards.length === 0} onClick={() => setCreating(true)}>
          New schedule
        </Button>
      </header>

      <div className="schedules">
        {schedules.length === 0 && (
          <div className="schedules-empty">
            <CalendarClock size={26} />
            <p>
              {cards.length === 0
                ? 'Create a feature on the board first. Schedules ask questions of a feature’s session.'
                : 'Nothing is scheduled. For example: ask a session for a status summary every morning.'}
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
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const ask = useStore((s) => s.ask);
  const last = schedule.last_run;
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
          <button type="button" className="schedule-session" onClick={() => card && open({ kind: 'feature', card: card.id })}>
            {card?.title ?? 'A feature that no longer exists'}
          </button>
          <span>{schedule.description || schedule.cron}</span>
          <span className="mono">{schedule.cron}</span>
        </div>
      </div>
      <div className="schedule-times">
        <span className="schedule-next">
          {schedule.enabled && schedule.next_run_ms !== null ? `Next ${until(schedule.next_run_ms, now)}` : 'Switched off'}
        </span>
        <span className={last && !last.delivered ? 'tone-red' : ''} title={last ? new Date(last.at_ms).toLocaleString() : undefined}>
          {last ? `${ago(last.at_ms, now)}: ${last.note}` : 'Has not run yet'}
        </span>
      </div>
      <div className="schedule-actions">
        <Button small icon={<Play size={11} fill="currentColor" />} onClick={() => send({ type: 'run_schedule', id: schedule.id })} title="Ask it now">
          Ask now
        </Button>
        <button
          type="button"
          className="icon-btn"
          aria-label="Delete this schedule"
          title="Delete this schedule"
          onClick={() =>
            ask({
              title: 'Delete this schedule?',
              body: `"${schedule.question}" will no longer be asked.`,
              action: 'Delete',
              danger: true,
              run: () => send({ type: 'delete_schedule', id: schedule.id }),
            })
          }
        >
          <Trash2 size={15} />
        </button>
      </div>
    </article>
  );
}

function NewSchedule({ onClose }: { onClose(): void }) {
  const cards = useStore((s) => s.cards);
  const send = useStore((s) => s.send);
  const view = useStore((s) => s.view);
  const [card, setCard] = useState<number>(view.kind === 'feature' ? view.card : (cards[0]?.id ?? 0));
  const [question, setQuestion] = useState('');
  const [cron, setCron] = useState(PRESETS[2].cron);
  const fields = cron.trim().split(/\s+/).filter(Boolean).length;
  const ready = question.trim() !== '' && fields === 5 && cards.some((c) => c.id === card);
  const chosen = cards.find((c) => c.id === card);
  // Pressed while still talking, it goes ahead once the last words are in.
  const [create, waiting] = useAfterSpeech(() => {
    if (!ready) return;
    send({ type: 'create_schedule', draft: { card, question: question.trim(), cron: cron.trim() } });
    onClose();
  });

  return (
    <Modal
      wide
      title="New schedule"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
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
      <Field label="Session to ask" hint={chosen && !chosen.session ? 'This feature has not been started yet. The question can only be delivered once it has.' : undefined}>
        <select value={card} onChange={(e) => setCard(Number(e.target.value))}>
          {cards.map((c) => (
            <option key={c.id} value={c.id}>
              {c.title}
            </option>
          ))}
        </select>
      </Field>
      <Field label="Question" hint="Delivered to the session's architect as a message. If its agents are stopped, the session is reopened first.">
        <SpeechArea autoFocus rows={3} value={question} onValue={setQuestion} placeholder="Summarise what changed since yesterday and anything that is blocked." />
      </Field>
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
          Cron format, in this computer's local time: minute, hour, day of month, month, day of week.
        </span>
      </div>
    </Modal>
  );
}

/** The current time, refreshed often enough for "in 4 min" to stay true. */
function useNow(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 15_000);
    return () => clearInterval(timer);
  }, []);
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
