// Small pieces used all over.

import { Check, CircleDashed, Square, X } from 'lucide-react';
import { useSyncExternalStore, type ButtonHTMLAttributes, type ReactNode } from 'react';
import type { NodeState, RunView } from '../types';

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
export type Tone = 'approval' | 'working' | 'waiting' | 'failed' | 'interrupted' | 'ended' | 'none';

/**
 * How many of a session's agents are at work. A worker started in the background outlasts the
 * architect's turn, so this can be more than none while the architect itself has stopped.
 */
export function busyAgents(run: RunView): number {
  return run.live ? run.nodes.filter((node) => node.state === 'working').length : 0;
}

export function runTone(run: RunView | undefined): Tone {
  if (!run) return 'none';
  if (run.approvals.length > 0) return 'approval';
  // Nothing is waiting for the person while any agent is still going.
  if (run.status === 'working' || busyAgents(run) > 0) return 'working';
  // Cut off in the middle of work: worth telling apart from agents that were stopped.
  if (run.interrupted) return 'interrupted';
  // Stopped by the person. Agents that are gone for another reason, such as Arbor having been
  // closed after they finished, left what they handed over waiting just the same.
  if (run.status === 'ended' && run.stopped) return 'ended';
  if (run.last_turn?.outcome.status === 'failed') return 'failed';
  if (run.last_turn) return 'waiting';
  return run.status === 'ended' ? 'ended' : 'none';
}

export function toneLabel(tone: Tone): string {
  switch (tone) {
    case 'approval':
      return 'Needs your approval';
    case 'working':
      return 'Working';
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
