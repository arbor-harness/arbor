// Changing what one agent of a team at work runs on: its model, how hard it thinks, and for the
// architect, whether in fast mode and, for the whole team, which provider.

import { Check, ChevronDown } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { shortModel } from '../format';
import { defaultLine, effortName, effortOn, effortsFor, findModel, usualModel } from '../models';
import { useStore } from '../store';
import { LOCAL, inOrder, kindOf, moveTeam, usableLocal } from '../team';
import type { Card, ModelChoice, NodeView, RunView, TeamDesign } from '../types';
import { ProviderProblem } from './Accounts';
import { Modal } from './Dialogs';
import { EffortPicker, LocalEffortPicker, LocalPicker, ModelPicker } from './Models';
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
    run.status === 'working' ? 'Choose Change now, beside the model, to have that at once. ' : ''
  }${worker !== null ? `A ${worker} already at work finishes on what it has.` : ''}`;
}

/**
 * What moving the whole team to the provider called `label` takes. A conversation belongs to
 * the CLI that had it, so the architect on the new one is told what was said instead.
 */
function moves(run: RunView, label: string, back: boolean): string {
  const told = back
    ? 'This conversation was had there, so it is picked up as it is.'
    : `A conversation cannot go from one provider to another, so Arbor tells the architect on ${label} what was said in this one and where the work stands, and it carries on from there.`;
  if (!run.live) return `These agents have stopped. Continue the feature to carry on, on ${label}. ${told}`;
  return `Arbor starts the agents again on ${label} as soon as none of them is in the middle of anything. ${
    run.status === 'working' ? 'Choose Change now, beside the model, to have that at once. ' : ''
  }${told} Workers lose the models chosen for them unless ${label} has the same ones.`;
}

/** Whether `id`, or with none chosen the model it falls back to, can run in fast mode. */
function takesFast(models: ModelChoice[], id: string | null, inherited?: ModelChoice): boolean {
  return (id ? findModel(models, id) : inherited)?.fast ?? false;
}

/** What fast mode costs, in the words of the CLI that has it. */
const FAST_COST: Record<string, string> = {
  claude: 'Faster answers. Billed to usage credits, not your plan.',
  codex: 'Faster answers. Uses your limits up sooner.',
};

/**
 * What the agent at `node` runs on, as two buttons that change it: one for the model, and one
 * for how hard it thinks, which is changed on its own far more often. Only the architect and
 * the workers of the team have a model that is theirs to change: a helper one of them started
 * for itself runs on whatever it was given, and shows that and no more.
 */
export function ModelSwitch({ card, run, node, onSwitch }: ModelSwitchProps) {
  const send = useStore((s) => s.send);
  const providers = useStore((s) => s.providers);
  const local = useStore((s) => s.local.models);
  const [open, setOpen] = useState<'model' | 'effort' | null>(null);
  const { team } = card;
  const kind = kindOf(providers, team.provider);
  const worker = node.id === 0 ? undefined : team.workers.find((role) => role.name === node.role);
  const architect = node.id === 0;
  // Antigravity's workers run on the architect's model, whatever is chosen for them.
  // Nor is a worker on a local model moved to one of the CLI's from here, which is also where the
  // workers of a team led by a local model run unless they are set to a provider.
  const mine = architect || (worker !== undefined && kind !== 'gemini' && worker.runs_on !== LOCAL && team.provider !== LOCAL);

  const chosen = architect
    ? { model: team.architect_model, effort: team.architect_effort, fast: team.architect_fast }
    : { model: worker?.model ?? null, effort: worker?.effort ?? null, fast: false };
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
    const to = next.provider;
    // Fast mode is the architect's, and only on a model that has it.
    const onto = providers.find((p) => p.id === (to ?? team.provider))?.models ?? [];
    const fast = architect && next.fast && takesFast(onto, next.model, usualModel(onto));
    // One local model to another is a move too: which model it is, is the whole of what is chosen.
    if (architect && to !== undefined && (to !== team.provider || to === LOCAL)) {
      // The whole team goes with its architect, as it would if the team were edited.
      onSwitch((team) => ({
        ...moveTeam(team, to, kindOf(providers, to) === kindOf(providers, team.provider)),
        architect_model: next.model,
        architect_effort: next.effort,
        architect_fast: fast,
      }));
      send({ type: 'set_provider', id: card.id, provider: to, model: next.model, effort: next.effort, fast });
      return;
    }
    if (next.model === chosen.model && next.effort === chosen.effort && fast === chosen.fast) return;
    onSwitch((team) =>
      architect
        ? { ...team, architect_model: next.model, architect_effort: next.effort, architect_fast: fast }
        : { ...team, workers: team.workers.map((role) => (role.name === worker!.name ? { ...role, model: next.model, effort: next.effort } : role)) },
    );
    send({ type: 'set_agent_model', id: card.id, worker: architect ? null : worker!.name, model: next.model, effort: next.effort, fast });
  };

  return (
    <>
      <button
        type="button"
        className="chip chip-button"
        onClick={() => setOpen('model')}
        title={architect && (providers.length > 1 || usableLocal(local).length > 0 || team.provider === LOCAL) ? 'Change the model the architect runs on, or move the team to another provider' : `Change the model the ${who} runs on`}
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
              onPick={(effort) => change({ ...chosen, effort })}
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
  /** Fast mode, for the architect. */
  fast: boolean;
  /** The provider to move the whole team to, when it is the architect's that is changed. */
  provider?: string;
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
  const local = useStore((s) => s.local.models);
  const here = card.team.provider;
  const [next, setNext] = useState<Chosen>({ ...chosen, provider: here });
  // Only the architect's provider is changed here, and the whole team's with it.
  const on = (worker === null && next.provider) || here;
  const provider = providers.find((p) => p.id === on);
  const models = provider?.models ?? [];
  const usual = usualModel(models);
  // The model the architect runs on, which a worker with none of its own runs on too.
  const leading = card.team.architect_model ? findModel(models, card.team.architect_model) : usual;
  const inherited = worker === null ? usual : leading;
  const moving = on !== here;
  // A local model is chosen by its name in Arbor.
  const onLocal = on === LOCAL;
  // Fast mode is offered only where the model chosen has it, and is off on any other.
  const canFast = worker === null && !onLocal && takesFast(models, next.model, inherited);
  const fast = canFast && next.fast;
  const same = !moving && next.model === chosen.model && next.effort === chosen.effort && fast === chosen.fast;
  const unfit = onLocal ? !usableLocal(local).some((model) => model.name === next.model) : moving && provider?.status !== 'ready';

  const when = moving ? moves(run, onLocal ? 'a local model' : (provider?.label ?? on), card.moved_from?.provider === on) : takes(run, kind, worker);
  const move = (to: string) => {
    if (to === here) return setNext({ ...chosen, provider: here });
    if (to === LOCAL) return setNext({ model: usableLocal(local)[0]?.name ?? null, effort: null, fast: false, provider: to });
    // One CLI's model names mean nothing to another; another account of the same CLI has them.
    const alike = kindOf(providers, to) === kind;
    setNext(alike ? { ...next, provider: to } : { model: null, effort: null, fast: false, provider: to });
  };

  return (
    <Modal
      title={worker === null ? 'What the architect runs on' : `What the ${worker} runs on`}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={same || unfit} onClick={() => onChange({ ...next, fast })}>
            {moving ? 'Move' : 'Change'}
          </Button>
        </>
      }
    >
      <div className="switch-fields">
        {worker === null && (providers.length > 1 || usableLocal(local).length > 0 || here === LOCAL) && (
          <Field label="Runs on" hint="The whole team runs on this account. Choose another to carry on there, for instance when this one’s limits have run out.">
            <select aria-label="Runs on" value={on} onChange={(event) => move(event.target.value)}>
              {inOrder(providers).map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                  {p.needs_sign_in ? ' (not signed in)' : p.status === 'unavailable' ? ' (not set up)' : p.account ? `: ${p.account}` : ''}
                </option>
              ))}
              {(usableLocal(local).length > 0 || here === LOCAL) && <option value={LOCAL}>A local model</option>}
              {here !== LOCAL && !providers.some((p) => p.id === here) && <option value={here}>{here} (not available)</option>}
            </select>
            {moving && <ProviderProblem provider={provider} />}
          </Field>
        )}
        {onLocal ? (
          <>
          <Field label="Model">
            <LocalPicker value={next.model} onChange={(model) => setNext({ ...next, model })} />
          </Field>
          <Field label="Effort" hint="How hard it thinks, for a model that reasons before it answers. Left alone, it is as the model is set under Local models.">
            <LocalEffortPicker model={next.model} value={next.effort} onChange={(effort) => setNext({ ...next, effort })} />
          </Field>
          </>
        ) : (
        <>
        <Field label="Model">
          <ModelPicker
            models={models}
            value={next.model}
            unset={worker === null ? defaultLine(usual) : 'Same as architect'}
            onChange={(model) => setNext({ ...next, model, effort: effortOn(models, model, next.effort, inherited) })}
          />
        </Field>
        <Field label="Effort" hint="How hard it thinks. More is slower and uses more of your limits.">
          <EffortPicker models={models} model={next.model} inherited={inherited} value={next.effort} onChange={(effort) => setNext({ ...next, effort })} />
        </Field>
        {canFast && (
          <Field label="Fast mode" hint={FAST_COST[provider?.kind || kind]}>
            <button
              type="button"
              role="switch"
              aria-checked={fast}
              className={`switch ${fast ? 'is-on' : ''}`}
              onClick={() => setNext({ ...next, fast: !fast })}
            />
          </Field>
        )}
        </>
        )}
      </div>
      <p className="modal-text prompt-note">{when}</p>
    </Modal>
  );
}
