// Changing what one agent of a team at work runs on: its model, and how hard it thinks.

import { Check, ChevronDown } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { shortModel } from '../format';
import { defaultLine, effortName, effortOn, effortsFor, findModel, usualModel } from '../models';
import { useStore } from '../store';
import { kindOf } from '../team';
import type { Card, NodeView, RunView, TeamDesign } from '../types';
import { Modal } from './Dialogs';
import { EffortPicker, ModelPicker } from './Models';
import { Button, Chip, Field } from './ui';

/**
 * The model to show for the agent at `node`. The architect says what it runs on, and that is
 * the truth of it. So does a worker while it works; before and after, what counts is what the
 * team gives that worker, which is what its next task runs on.
 */
export function modelOf(team: TeamDesign, node: NodeView): string | null {
  if (node.id === 0) return node.model ?? team.architect_model;
  const worker = team.workers.find((role) => role.name === node.role);
  if (!worker || node.state === 'working') return node.model ?? worker?.model ?? null;
  return worker.model ?? node.model;
}

interface ModelSwitchProps {
  card: Card;
  run: RunView;
  node: NodeView;
  /** Called just before the change is sent, with what it does to a team. */
  onSwitch(change: (team: TeamDesign) => TeamDesign): void;
}

/**
 * What it takes for agents already at work to use a change, which the person should know before
 * they choose: nothing, a word to the architect, or the agents started again.
 */
function takes(run: RunView, kind: string, worker: string | null): string {
  if (!run.live) return 'These agents have stopped. It is used when they are continued.';
  if (worker === null && kind === 'claude') return 'The architect uses it from its very next step, in the middle of a turn too. Nothing is restarted.';
  if (worker !== null && kind === 'codex') return `Arbor tells the architect, which uses it the next time it gives the ${worker} a task.`;
  return `Arbor starts the agents again to use it, with the conversation kept, as soon as none of them is in the middle of anything. ${
    run.status === 'working' ? 'Stop the turn to have that sooner. ' : ''
  }${worker !== null ? `A ${worker} already at work finishes on what it has.` : ''}`;
}

/**
 * What the agent at `node` runs on, as two buttons that change it: one for the model, and one
 * for how hard it thinks, which is changed on its own far more often. Only the architect and
 * the workers of the team have a model that is theirs to change: a helper one of them started
 * for itself runs on whatever it was given, and shows that and no more.
 */
export function ModelSwitch({ card, run, node, onSwitch }: ModelSwitchProps) {
  const send = useStore((s) => s.send);
  const providers = useStore((s) => s.providers);
  const [open, setOpen] = useState<'model' | 'effort' | null>(null);
  const { team } = card;
  const kind = kindOf(providers, team.provider);
  const worker = node.id === 0 ? undefined : team.workers.find((role) => role.name === node.role);
  const architect = node.id === 0;
  // Antigravity's workers run on the architect's model, whatever is chosen for them.
  const mine = architect || (worker !== undefined && kind !== 'gemini');

  const chosen = architect ? { model: team.architect_model, effort: team.architect_effort } : { model: worker?.model ?? null, effort: worker?.effort ?? null };
  const model = shortModel(modelOf(team, node));

  if (!mine) return model ? <Chip>{model}</Chip> : null;

  const who = architect ? 'architect' : node.role;
  const models = providers.find((p) => p.id === team.provider)?.models ?? [];
  const usual = usualModel(models);
  // The model the architect runs on, which a worker with none of its own runs on too.
  const inherited = architect ? usual : team.architect_model ? findModel(models, team.architect_model) : usual;
  const levels = effortsFor(models, chosen.model, inherited);
  // A level kept from another model still shows, so that it can be seen and changed.
  const shown = chosen.effort && !levels.includes(chosen.effort) ? [...levels, chosen.effort] : levels;
  const usualEffort = (chosen.model ? findModel(models, chosen.model) : inherited)?.default_effort ?? null;

  const change = (next: Chosen) => {
    setOpen(null);
    if (next.model === chosen.model && next.effort === chosen.effort) return;
    onSwitch((team) =>
      architect
        ? { ...team, architect_model: next.model, architect_effort: next.effort }
        : { ...team, workers: team.workers.map((role) => (role.name === worker!.name ? { ...role, ...next } : role)) },
    );
    send({ type: 'set_agent_model', id: card.id, worker: architect ? null : worker!.name, ...next });
  };

  return (
    <>
      <button
        type="button"
        className="chip chip-button"
        onClick={() => setOpen('model')}
        title={`Change the model the ${who} runs on`}
        aria-haspopup="dialog"
      >
        <span>{model || 'Default model'}</span>
        <ChevronDown size={12} />
      </button>
      {/* A model that takes no effort level has nothing to choose here. */}
      {shown.length > 0 && (
        <span className="chip-menu-anchor">
          <button
            type="button"
            className="chip chip-button"
            onClick={() => setOpen(open === 'effort' ? null : 'effort')}
            title={`Change how hard the ${who} thinks`}
            aria-haspopup="menu"
            aria-expanded={open === 'effort'}
          >
            <span>
              {chosen.effort
                ? `${effortName(chosen.effort)} effort`
                : usualEffort
                  ? `Default effort (${effortName(usualEffort).toLowerCase()})`
                  : 'Default effort'}
            </span>
            <ChevronDown size={12} />
          </button>
          {open === 'effort' && (
            <EffortMenu
              levels={shown}
              usual={usualEffort}
              value={chosen.effort}
              note={takes(run, kind, architect ? null : worker!.name)}
              onPick={(effort) => change({ model: chosen.model, effort })}
              onClose={() => setOpen(null)}
            />
          )}
        </span>
      )}
      {open === 'model' && (
        <SwitchDialog
          card={card}
          run={run}
          kind={kind}
          worker={architect ? null : worker!.name}
          chosen={chosen}
          onClose={() => setOpen(null)}
          onChange={change}
        />
      )}
    </>
  );
}

interface EffortMenuProps {
  /** The levels to choose between, least first. */
  levels: string[];
  /** The level the model uses when none is asked for, when the CLI says. */
  usual: string | null;
  value: string | null;
  /** What it takes for the agents at work to use the choice. */
  note: string;
  onPick(effort: string | null): void;
  onClose(): void;
}

/** The effort levels, under the button that opened them. Choosing one is the whole change. */
function EffortMenu({ levels, usual, value, note, onPick, onClose }: EffortMenuProps) {
  const menu = useRef<HTMLDivElement>(null);
  const closing = useRef(onClose);
  closing.current = onClose;

  useEffect(() => {
    const anchor = menu.current?.parentElement;
    const items = () => [...(menu.current?.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]') ?? [])];
    (items().find((item) => item.getAttribute('aria-checked') === 'true') ?? items()[0])?.focus();
    // The button that opened it is inside the anchor, and closes it itself.
    const outside = (event: MouseEvent) => {
      if (!anchor?.contains(event.target as Node)) closing.current();
    };
    const keys = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        closing.current();
        anchor?.querySelector('button')?.focus();
      } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        const all = items();
        const at = all.indexOf(document.activeElement as HTMLButtonElement);
        all[(at + (event.key === 'ArrowDown' ? 1 : all.length - 1)) % all.length]?.focus();
      } else if (event.key === 'Tab') {
        closing.current();
      }
    };
    document.addEventListener('mousedown', outside);
    document.addEventListener('keydown', keys, true);
    return () => {
      document.removeEventListener('mousedown', outside);
      document.removeEventListener('keydown', keys, true);
    };
  }, []);

  const choices: { level: string | null; name: string }[] = [
    { level: null, name: usual ? `Default (${effortName(usual).toLowerCase()})` : 'Default' },
    ...levels.map((level) => ({ level, name: effortName(level) })),
  ];
  return (
    <div className="chip-menu" role="menu" aria-label="Effort" ref={menu}>
      {choices.map(({ level, name }) => (
        <button key={level ?? ''} type="button" role="menuitemradio" aria-checked={level === value} className="chip-menu-item" onClick={() => onPick(level)}>
          <span>{name}</span>
          {level === value && <Check size={13} />}
        </button>
      ))}
      <p className="chip-menu-note">{note}</p>
    </div>
  );
}

interface Chosen {
  model: string | null;
  effort: string | null;
}

interface SwitchDialogProps {
  card: Card;
  run: RunView;
  /** Which CLI runs the team: what a change takes differs from one to the next. */
  kind: string;
  /** The worker by name, or null for the architect. */
  worker: string | null;
  chosen: Chosen;
  onClose(): void;
  onChange(next: Chosen): void;
}

function SwitchDialog({ card, run, kind, worker, chosen, onClose, onChange }: SwitchDialogProps) {
  const providers = useStore((s) => s.providers);
  const models = providers.find((p) => p.id === card.team.provider)?.models ?? [];
  const usual = usualModel(models);
  // The model the architect runs on, which a worker with none of its own runs on too.
  const leading = card.team.architect_model ? findModel(models, card.team.architect_model) : usual;
  const inherited = worker === null ? usual : leading;
  const [next, setNext] = useState<Chosen>(chosen);
  const same = next.model === chosen.model && next.effort === chosen.effort;

  const when = takes(run, kind, worker);

  return (
    <Modal
      title={worker === null ? 'What the architect runs on' : `What the ${worker} runs on`}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={same} onClick={() => onChange(next)}>
            Change
          </Button>
        </>
      }
    >
      <div className="switch-fields">
        <Field label="Model">
          <ModelPicker
            models={models}
            value={next.model}
            unset={worker === null ? defaultLine(usual) : 'Same as architect'}
            onChange={(model) => setNext({ model, effort: effortOn(models, model, next.effort, inherited) })}
          />
        </Field>
        <Field label="Effort" hint="How hard it thinks. More is slower and uses more of your limits.">
          <EffortPicker models={models} model={next.model} inherited={inherited} value={next.effort} onChange={(effort) => setNext({ ...next, effort })} />
        </Field>
      </div>
      <p className="modal-text prompt-note">{when}</p>
    </Modal>
  );
}
