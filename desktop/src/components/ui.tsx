// Small pieces used all over.

import { Check, CircleDashed, Square, X } from 'lucide-react';
import { useRef, useState, useSyncExternalStore, type ButtonHTMLAttributes, type ReactNode } from 'react';
import type { Card, Command, NodeState, RunView } from '../types';

export function Spinner({ size = 14 }: { size?: number }) {
  return <span className="spinner" style={{ width: size, height: size }} aria-label="Working" />;
}

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: 'primary' | 'default' | 'ghost' | 'danger';
  icon?: ReactNode;
  small?: boolean;
}

export function Button({ variant = 'default', icon, small, children, className = '', ...rest }: ButtonProps) {
  return (
    <button type="button" className={`btn btn-${variant} ${small ? 'btn-small' : ''} ${className}`} {...rest}>
      {icon}
      {children && <span>{children}</span>}
    </button>
  );
}

/** The width under which the interface is laid out for a phone. The same as in the styles. */
const NARROW = typeof matchMedia === 'function' ? matchMedia('(max-width: 760px)') : null;
const watchNarrow = (changed: () => void) => {
  NARROW?.addEventListener('change', changed);
  return () => NARROW?.removeEventListener('change', changed);
};

/** Whether this is a phone, or a window as narrow as one, where there is room for less. */
export function useNarrow(): boolean {
  return useSyncExternalStore(watchNarrow, () => NARROW?.matches ?? false);
}

export function Chip({ children, tone, title }: { children: ReactNode; tone?: string; title?: string }) {
  return (
    <span className={`chip ${tone ? `chip-${tone}` : ''}`} title={title}>
      {children}
    </span>
  );
}

/** What a session as a whole is doing, as one of a few states worth telling apart at a glance. */
export type Tone = 'approval' | 'working' | 'background' | 'waiting' | 'failed' | 'interrupted' | 'ended' | 'none';

/**
 * How many of a session's agents are at work. A worker started in the background outlasts the
 * architect's turn, so this can be more than none while the architect itself has stopped.
 */
export function busyAgents(run: RunView): number {
  return run.live ? run.nodes.filter((node) => node.state === 'working').length : 0;
}

export function runTone(run: RunView | undefined, done = false): Tone {
  if (!run) return 'none';
  // Marked done, and its agents gone with that: nothing there is waiting for the person, however
  // the agents came to stop. Continued since, it is told apart like any other.
  if (done && !run.live) return 'ended';
  if (run.approvals.length > 0) return 'approval';
  // Nothing is waiting for the person while any agent is still going.
  if (run.status === 'working' || busyAgents(run) > 0) return 'working';
  // Cut off in the middle of work: worth telling apart from agents that were stopped.
  if (run.interrupted) return 'interrupted';
  // Stopped by the person. Agents that are gone for another reason, such as Arbor having been
  // closed after they finished, left what they handed over waiting just the same.
  if (run.status === 'ended' && run.stopped) return 'ended';
  if (run.last_turn?.outcome.status === 'failed') return 'failed';
  // Its turn is over, but it left something running or will look again by itself: the next
  // move is not the person's.
  if (run.live && (run.background.length > 0 || run.wakes_ms !== null)) return 'background';
  // Agents that are there and have yet to take a turn are waiting to be told something.
  if (run.last_turn || run.live) return 'waiting';
  return run.status === 'ended' ? 'ended' : 'none';
}

export function toneLabel(tone: Tone): string {
  switch (tone) {
    case 'approval':
      return 'Needs your approval';
    case 'working':
      return 'Working';
    case 'background':
      return 'Running in the background';
    case 'waiting':
      return 'Waiting for you';
    case 'failed':
      return 'Failed';
    case 'interrupted':
      return 'Interrupted';
    case 'ended':
      return 'Stopped';
    case 'none':
      return 'Not started';
  }
}

/** What a session at work is doing, in a line. */
export function workingLine(run: RunView): string {
  const busy = run.nodes.filter((node) => node.state === 'working');
  // The architect has ended its turn and is waiting for workers it left running.
  if (run.status !== 'working') return busy.length === 1 ? `${busy[0].title} still working` : `${busy.length} agents still working`;
  return run.nodes[0]?.activity ?? (busy.length > 1 ? `${busy.length} agents working` : 'Working');
}

/** What a session whose turn is over is still waiting on by itself, in a line. */
export function backgroundLine(run: RunView): string {
  if (run.background.length === 1) return `Watching: ${run.background[0]}`;
  if (run.background.length > 1) return `${run.background.length} things running in the background`;
  if (run.wakes_ms === null) return toneLabel('background');
  return `Checks again at ${new Date(run.wakes_ms).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}`;
}

export function ToneDot({ tone }: { tone: Tone }) {
  if (tone === 'working') return <Spinner size={12} />;
  if (tone === 'approval') return <span className="dot dot-approval">!</span>;
  return <span className={`dot dot-${tone}`} />;
}

/** The mark in front of one agent: spinning while it works, a tick when it is done. */
export function NodeMark({ state, awaiting }: { state: NodeState | 'add'; awaiting?: boolean }) {
  if (awaiting) return <span className="dot dot-approval">!</span>;
  switch (state) {
    case 'working':
      return <Spinner size={13} />;
    case 'done':
      return <Check size={14} className="tone-green" strokeWidth={2.6} />;
    case 'failed':
      return <X size={14} className="tone-red" strokeWidth={2.6} />;
    case 'stopped':
      return <Square size={11} className="tone-dim" fill="currentColor" />;
    case 'idle':
      return <span className="dot dot-waiting" />;
    default:
      return <CircleDashed size={14} className="tone-dim" />;
  }
}

export function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label className="field">
      <span className="field-label">{label}</span>
      {children}
      {hint && <span className="field-hint">{hint}</span>}
    </label>
  );
}

/** A name being typed over in place. Enter or leaving it keeps the new name, Escape keeps the old one. */
export function Rename({ value, className, done }: { value: string; className?: string; done(name: string | null): void }) {
  const [name, setName] = useState(value);
  // Escape ends it before the input goes, and its blur must not then keep the name after all.
  const over = useRef(false);
  const finish = (keep: boolean) => {
    if (over.current) return;
    over.current = true;
    done(keep && name.trim() && name.trim() !== value ? name.trim() : null);
  };
  return (
    <input
      className={`rename ${className ?? ''}`}
      aria-label="New name"
      value={name}
      autoFocus
      onFocus={(e) => e.target.select()}
      onChange={(e) => setName(e.target.value)}
      onBlur={() => finish(true)}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === 'Enter') e.currentTarget.blur();
        if (e.key === 'Escape') finish(false);
      }}
    />
  );
}

/** What gives a feature or a chat a new name, and leaves the rest of it as it is. */
export function renameCard(card: Card, title: string): Command {
  const { description, images, cwd, team, permission_mode, ticket } = card;
  return { type: 'edit_card', id: card.id, draft: { title, description, images, cwd, team, permission_mode, ticket } };
}

/** Puts text on the clipboard. */
export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Where a window may not write to the clipboard directly, copying a selection still works.
    const area = document.createElement('textarea');
    area.value = text;
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    document.execCommand('copy');
    area.remove();
  }
}
