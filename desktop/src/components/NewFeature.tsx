import { FolderOpen, Play } from 'lucide-react';
import { useState } from 'react';
import { defaultLine, effortOn, findModel, usualModel } from '../models';
import { useStore } from '../store';
import { emptyTeam, firstProvider, inOrder, kindOf, permissionChoices, planLine, rememberFolder, rememberMode, rememberedFolder, rememberedMode, starterTeam } from '../team';
import { titleFrom } from '../title';
import type { PermissionMode, ProviderInfo, TeamDesign } from '../types';
import { ProviderProblem } from './Accounts';
import { SpeechArea } from './Dictation';
import { Modal } from './Dialogs';
import { EffortPicker, ModelPicker } from './Models';
import { Button, Field } from './ui';

export function NewFeatureDialog() {
  const open = useStore((s) => s.newFeatureOpen);
  return open ? <NewFeatureForm /> : null;
}

function NewFeatureForm() {
  const defaultCwd = useStore((s) => s.defaultCwd);
  const providers = useStore((s) => s.providers);
  const backend = useStore((s) => s.backend);
  const send = useStore((s) => s.send);
  const close = () => useStore.getState().setNewFeatureOpen(false);

  const [title, setTitle] = useState('');
  // The title follows the description until it is typed into by hand.
  const [titleFollows, setTitleFollows] = useState(true);
  const [description, setDescription] = useState('');
  const describe = (text: string) => {
    setDescription(text);
    if (titleFollows) setTitle(titleFrom(text));
  };
  // The folder the last feature was given, or the app's default the first time.
  const [cwd, setCwd] = useState(() => rememberedFolder() || defaultCwd);
  const [team, setTeam] = useState<'starter' | 'none'>('starter');
  // Whatever the last feature was given: someone who lets agents work freely means it every time.
  const [mode, setMode] = useState<PermissionMode>(rememberedMode);
  // Until one is picked, whichever provider is ready, which may only become known in a moment.
  const [picked, setPicked] = useState<string | null>(null);
  const provider = picked ?? firstProvider(providers);
  const chosen = providers.find((p) => p.id === provider);
  const models = chosen?.models ?? [];
  const usual = usualModel(models);

  // The model and effort picked for each agent here, by the agent's name, on top of what the
  // team starts with. Kept per provider: one provider's model names mean nothing to another.
  const [picks, setPicks] = useState<Record<string, Record<string, Pick>>>({});
  const mine = picks[provider] ?? {};
  const pick = (agent: string, patch: Pick) => setPicks({ ...picks, [provider]: { ...mine, [agent]: { ...mine[agent], ...patch } } });
  const kind = kindOf(providers, provider);
  const base = team === 'starter' ? starterTeam(provider, kind) : emptyTeam(provider);
  const designed: TeamDesign = {
    ...base,
    architect_model: chose(mine.architect?.model, base.architect_model),
    architect_effort: chose(mine.architect?.effort, base.architect_effort),
    workers: base.workers.map((worker) => ({
      ...worker,
      model: chose(mine[worker.name]?.model, worker.model),
      effort: chose(mine[worker.name]?.effort, worker.effort),
    })),
  };
  // What the architect runs on, which is what a worker left on "same as architect" gets.
  const leading = designed.architect_model ? findModel(models, designed.architect_model) : usual;

  const ready = title.trim() !== '' && cwd.trim() !== '';
  const create = (start: boolean) => {
    if (!ready) return;
    send({
      type: 'create_card',
      draft: {
        title: title.trim(),
        description: description.trim(),
        cwd: cwd.trim(),
        team: designed,
        permission_mode: mode,
      },
      start,
    });
    rememberMode(mode);
    rememberFolder(cwd);
    close();
  };

  return (
    <Modal
      wide
      title="New feature"
      onClose={close}
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button disabled={!ready} onClick={() => create(false)}>
            Add to backlog
          </Button>
          <Button variant="primary" disabled={!ready} icon={<Play size={13} fill="currentColor" />} onClick={() => create(true)}>
            Create and start
          </Button>
        </>
      }
    >
      <Field label="Title" hint="Follows the description below unless you type one of your own.">
        <input
          value={title}
          onChange={(e) => {
            setTitle(e.target.value);
            setTitleFollows(false);
          }}
          // Left empty, it goes back to following the description. Not while it is being typed
          // in: clearing the field to write another title must not fill it straight back up.
          onBlur={() => {
            if (title.trim() !== '') return;
            setTitleFollows(true);
            setTitle(titleFrom(description));
          }}
          placeholder="Clear completed to-dos"
        />
      </Field>
      <Field label="What should be built" hint="This is what the architect is asked to do. Say what done looks like.">
        <SpeechArea
          autoFocus
          rows={5}
          value={description}
          onValue={describe}
          placeholder="Add a clear_completed() method that removes finished items and returns how many it removed, with a test."
        />
      </Field>
      <Field label="Folder" hint="The agents work inside this folder.">
        <div className="row">
          <input value={cwd} onChange={(e) => setCwd(e.target.value)} spellCheck={false} className="mono" />
          {backend?.pickFolder && (
            <Button
              icon={<FolderOpen size={14} />}
              onClick={async () => {
                const picked = await backend.pickFolder!();
                if (picked) setCwd(picked);
              }}
            >
              Browse
            </Button>
          )}
        </div>
      </Field>

      {providers.length > 1 && (
        <div className="field">
          <span className="field-label">Runs on</span>
          <div className="choices">
            {inOrder(providers).map((p) => (
              <Choice key={p.id} selected={p.id === provider} onSelect={() => setPicked(p.id)} title={p.label} body={providerLine(p)} dim={p.status === 'unavailable'} />
            ))}
          </div>
          <ProviderProblem provider={chosen} />
        </div>
      )}

      <div className="field">
        <span className="field-label">Team</span>
        <div className="choices">
          <Choice
            selected={team === 'starter'}
            onSelect={() => setTeam('starter')}
            title="Starter team"
            body="An architect that delegates to an explorer, an implementer and a reviewer. Choose below what each one runs on."
          />
          <Choice
            selected={team === 'none'}
            onSelect={() => setTeam('none')}
            title="Architect decides"
            body="One agent that brings in whatever helpers it thinks the work needs."
          />
        </div>
        <div className="agents" role="group" aria-label="What each agent runs on">
          <div className="agents-head">
            <span>Agent</span>
            <span>Model</span>
            <span>Effort</span>
          </div>
          <div className="agent-row">
            <span className="agent-name">
              <span className="mono">architect</span>
              <span className="agent-job">Plans the work and talks to you</span>
            </span>
            <ModelPicker
              bare
              label="Model for the architect"
              models={models}
              value={designed.architect_model}
              unset={defaultLine(usual)}
              onChange={(model) => pick('architect', { model, effort: effortOn(models, model, designed.architect_effort, usual) })}
            />
            <EffortPicker
              label="Effort for the architect"
              models={models}
              model={designed.architect_model}
              inherited={usual}
              value={designed.architect_effort}
              onChange={(effort) => pick('architect', { effort })}
            />
          </div>
          {designed.workers.map((worker) => (
            <div className="agent-row" key={worker.name}>
              <span className="agent-name">
                <span className="mono">{worker.name}</span>
                <span className="agent-job">{JOBS[worker.name] ?? worker.description}</span>
              </span>
              <ModelPicker
                bare
                label={`Model for the ${worker.name}`}
                models={models}
                value={worker.model}
                unset="Same as architect"
                onChange={(model) => pick(worker.name, { model, effort: effortOn(models, model, worker.effort, leading) })}
              />
              <EffortPicker
                label={`Effort for the ${worker.name}`}
                models={models}
                model={worker.model}
                inherited={leading}
                value={worker.effort}
                onChange={(effort) => pick(worker.name, { effort })}
              />
            </div>
          ))}
        </div>
        {designed.workers.length > 0 && <span className="field-hint">Order of work: {planLine(designed.stages)}</span>}
        <span className="field-hint">
          {models.length > 0
            ? `These are the models ${chosen?.label ?? 'the provider'} offers your account right now. Workers, stages and their instructions can be changed after the feature is created.`
            : 'The models on offer appear here once the provider has been checked.'}
        </span>
      </div>

      <div className="field">
        <span className="field-label">Permissions</span>
        <div className="choices">
          {permissionChoices(kind)
            .filter((choice) => choice.mode !== 'plan')
            .map((choice) => (
              <Choice key={choice.mode} selected={mode === choice.mode} onSelect={() => setMode(choice.mode)} title={choice.title} body={choice.body} />
            ))}
        </div>
      </div>
    </Modal>
  );
}

/** A model and an effort level picked for one agent. Absent: not picked; null: picked as "default". */
interface Pick {
  model?: string | null;
  effort?: string | null;
}

/** What was picked, when something was; otherwise what the team started with. */
function chose(picked: string | null | undefined, otherwise: string | null): string | null {
  return picked === undefined ? otherwise : picked;
}

/** What each of the starter team's workers is for, in a few words. */
const JOBS: Record<string, string> = {
  explorer: 'Finds things out, changes nothing',
  implementer: 'Makes the changes',
  reviewer: 'Checks the changes',
};

/** How a provider is set up on this machine, in a line. */
function providerLine(provider: ProviderInfo): string {
  if (provider.sign_in) return 'Signing in…';
  if (provider.status === 'checking') return 'Checking…';
  if (provider.needs_sign_in) return 'Not signed in.';
  if (provider.status === 'unavailable') return 'Not set up on this computer.';
  return provider.account ?? 'Ready. Uses the login its CLI already has.';
}

function Choice({ selected, onSelect, title, body, dim }: { selected: boolean; onSelect(): void; title: string; body: string; dim?: boolean }) {
  return (
    <button type="button" className={`choice ${selected ? 'is-selected' : ''} ${dim ? 'is-dim' : ''}`} onClick={onSelect} aria-pressed={selected}>
      <span className="choice-title">{title}</span>
      <span className="choice-body">{body}</span>
    </button>
  );
}
