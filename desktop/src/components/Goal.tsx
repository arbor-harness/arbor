// A feature's goal: what its agents work until it is met, set and followed in a tab.

import { useEffect, useState } from 'react';
import { useStore } from '../store';
import type { Card, Goal } from '../types';
import { SpeechArea, useAfterSpeech, useKept } from './Dictation';
import { Button, Field, Spinner } from './ui';

const USUAL_ROUNDS = 10;

/** Where a goal stands, in a few words. */
export function goalLine(goal: Goal): string {
  switch (goal.standing) {
    case 'met':
      return 'Goal met';
    case 'blocked':
      return 'Goal: waiting for you';
    case 'gave_up':
      return `Goal not met after ${goal.limit} rounds`;
    default:
      return goal.rounds > 0 ? `Goal: round ${goal.rounds} of ${goal.limit}` : 'Goal set';
  }
}

export function GoalTab({ card }: { card: Card }) {
  const send = useStore((s) => s.send);
  const goal = card.goal ?? null;
  const [text, setText, kept] = useKept(goal?.text ?? '');
  const [check, setCheck] = useState(goal?.check ?? '');
  const [limit, setLimit] = useState(String(goal?.limit ?? USUAL_ROUNDS));
  // A goal typed into the message box with /goal, or taken away there, shows here too.
  useEffect(() => {
    setText(goal?.text ?? '');
    setCheck(goal?.check ?? '');
    setLimit(String(goal?.limit ?? USUAL_ROUNDS));
  }, [goal?.text, goal?.check, goal?.limit]);

  const rounds = Math.min(100, Math.max(1, Math.round(Number(limit)) || USUAL_ROUNDS));
  const same = goal !== null && goal.text === text.trim() && (goal.check ?? '') === check.trim() && goal.limit === rounds;
  // Pressed mid-sentence, the goal is set once the last words are in, through `kept`.
  const [set, waiting] = useAfterSpeech(() => {
    const said = kept.current.trim();
    if (said) send({ type: 'set_goal', id: card.id, goal: { text: said, check: check.trim() || null, limit: rounds } });
  });

  return (
    <div className="notes-tab">
      <div className="notes-column">
        <article className="notes-entry">
          {goal && (
            <header className="notes-entry-head">
              <span className="notes-title">{goalLine(goal)}</span>
              <span className="notes-time">sent back {goal.rounds} of {goal.limit} times</span>
            </header>
          )}
          {goal?.last && <p className="notes-empty goal-last">{goal.last}</p>}
          <Field label="Goal" hint="The agents keep working until this is met, instead of stopping at their first report. Say something that can be seen to be true. Typing /goal and the goal in the message box does the same.">
            <SpeechArea rows={4} value={text} onValue={setText} placeholder="Every test passes and the new page works on a phone" />
          </Field>
          <Field label="Check, if a command can tell" hint="Arbor runs this in the feature's folder each time the agents stop. The goal is met when it passes; until then they are sent back with what it printed. Left empty, the architect says when the goal is met, and with what.">
            <input className="mono" spellCheck={false} value={check} placeholder="cargo test" onChange={(e) => setCheck(e.target.value)} />
          </Field>
          <Field label="Rounds" hint="How often the agents are sent back before they are left to stop.">
            <input className="goal-rounds" type="number" min={1} max={100} value={limit} onChange={(e) => setLimit(e.target.value)} />
          </Field>
          <div className="row">
            <Button variant="primary" disabled={!text.trim() || same || waiting !== null} icon={waiting !== null ? <Spinner size={13} /> : undefined} aria-busy={waiting !== null} onClick={() => set()}>
              {goal ? 'Change the goal' : 'Set the goal'}
            </Button>
            {goal && <Button onClick={() => send({ type: 'set_goal', id: card.id, goal: null })}>Take the goal away</Button>}
          </div>
        </article>
      </div>
    </div>
  );
}
