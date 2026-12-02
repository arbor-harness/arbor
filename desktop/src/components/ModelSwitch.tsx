// Changing what one agent of a team at work runs on: its model, and how hard it thinks.

import { ChevronDown } from 'lucide-react';
import { useState } from 'react';
import { shortModel } from '../format';
import { defaultLine, effortName, effortOn, findModel, usualModel } from '../models';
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
 * What the agent at `node` runs on, as a button that changes it. Only the architect and the
 * workers of the team have a model that is theirs to change: a helper one of them started for
 * itself runs on whatever it was given, and shows that and no more.
 */
export function ModelSwitch({ card, run, node, onSwitch }: ModelSwitchProps) {
  const send = useStore((s) => s.send);
  const providers = useStore((s) => s.providers);
  const [open, setOpen] = useState(false);
  const { team } = card;
  const kind = kindOf(providers, team.provider);
  const worker = node.id === 0 ? undefined : team.workers.find((role) => role.name === node.role);
  const architect = node.id === 0;
  // Antigravity's workers run on the architect's model, whatever is chosen for them.
  const mine = architect || (worker !== undefined && kind !== 'gemini');

  const chosen = architect ? { model: team.architect_model, effort: team.architect_effort } : { model: worker?.model ?? null, effort: worker?.effort ?? null };
  const model = shortModel(modelOf(team, node));
  const effort = mine && chosen.effort ? effortName(chosen.effort).toLowerCase() : null;
  const label = [model, effort].filter(Boolean).join(' · ');

  if (!mine) return model ? <Chip>{model}</Chip> : null;
  return (
    <>
      <button
        type="button"
        className="chip chip-button"
        onClick={() => setOpen(true)}
        title={`Change the model and effort the ${architect ? 'architect' : node.role} runs on`}
        aria-haspopup="dialog"
      >
        <span>{label || 'Default model'}</span>
        <ChevronDown size={12} />
      </button>
      {open && (
        <SwitchDialog
          card={card}
          run={run}
          kind={kind}
          worker={architect ? null : worker!.name}
          chosen={chosen}
          onClose={() => setOpen(false)}
          onChange={(next) => {
            onSwitch((team) =>
              architect
                ? { ...team, architect_model: next.model, architect_effort: next.effort }
                : { ...team, workers: team.workers.map((role) => (role.name === worker!.name ? { ...role, ...next } : role)) },
            );
            send({ type: 'set_agent_model', id: card.id, worker: architect ? null : worker!.name, ...next });
            setOpen(false);
          }}
        />
      )}
    </>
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

  // What it takes for agents already at work to use it, which the person should know before
  // they choose: nothing, a word to the architect, or the agents started again.
  const when = !run.live
    ? 'These agents have stopped. It is used when they are continued.'
    : worker === null && kind === 'claude'
      ? 'The architect uses it from its very next step, in the middle of a turn too. Nothing is restarted.'
      : worker !== null && kind === 'codex'
        ? `Arbor tells the architect, which uses it the next time it gives the ${worker} a task.`
        : `Arbor starts the agents again to use it, with the conversation kept, as soon as none of them is in the middle of anything. ${
            run.status === 'working' ? 'Stop the turn to have that sooner. ' : ''
          }${worker !== null ? `A ${worker} already at work finishes on what it has.` : ''}`;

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
