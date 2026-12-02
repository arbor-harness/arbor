import { FolderOpen, Play, RefreshCw, Sparkles } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { defaultLine, effortOn, findModel, usualModel } from '../models';
import { projectOf } from '../projects';
import { useStore } from '../store';
import { agentRunsOn, emptyTeam, firstProvider, inOrder, kindOf, moveTeam, permissionChoices, planLine, rememberCopy, rememberFolder, rememberMode, rememberedCopy, rememberedFolder, rememberedMode, runByArbor, starterTeam } from '../team';
import { titleFrom } from '../title';
import type { PermissionMode, ProviderInfo, TeamDesign } from '../types';
import { ProviderProblem } from './Accounts';
import { SpeechArea, useAfterSpeech } from './Dictation';
import { Modal } from './Dialogs';
import { EffortPicker, ModelPicker } from './Models';
import { Button, Field, Spinner } from './ui';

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
  // On a project's board, that project's folder.
  const project = useStore((s) => s.project);
  const [cwd, setCwd] = useState(() => project ?? (rememberedFolder() || defaultCwd));
  const [ownCopy, setOwnCopy] = useState(rememberedCopy);
  const [team, setTeam] = useState<'starter' | 'suggested' | 'none'>('none');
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

  // The team the architect was last asked to propose, and what it was told the feature is.
  const [asked, setAsked] = useState<{ request: number; description: string } | null>(null);
  const answer = useStore((s) => (asked ? s.suggested[asked.request] : undefined));
  const suggesting = asked !== null && !answer;
  // The team it proposed, on whichever provider is chosen now.
  const proposed = answer?.team ? moveTeam(answer.team, provider, kindOf(providers, answer.team.provider) === kind) : null;

  const base = team === 'starter' ? starterTeam(provider, kind) : team === 'suggested' && proposed ? proposed : emptyTeam(provider);
  // The agents from the library this feature uses: the ones every feature is given and the
  // ones the architect asked for, unless ticked or unticked here by hand.
  const library = useStore((s) => s.agents);
  const [ticked, setTicked] = useState<Record<number, boolean>>({});
  const uses = (id: number) => ticked[id] ?? (library.find((agent) => agent.id === id)?.every_feature || (base.library ?? []).includes(id));
  const used = library.filter((agent) => uses(agent.id));
  const closers = used.filter((agent) => agent.place === 'at_end' && !base.stages.some((stage) => stage.workers.includes(agent.name)));
  const designed: TeamDesign = {
    ...base,
    library: used.map((agent) => agent.id),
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

  // An architect still choosing its team when the form goes is not left at it.
  const waitingOn = useRef<number | null>(null);
  waitingOn.current = suggesting ? asked.request : null;
  useEffect(
    () => () => {
      if (waitingOn.current !== null) send({ type: 'cancel_suggestion', request: waitingOn.current });
    },
    [send],
  );

  /** What stands in the way of asking the architect for a team, if anything does. */
  const cannotAsk =
    description.trim() === ''
      ? 'Say what should be built first: the architect picks its team by it.'
      : cwd.trim() === ''
        ? 'Choose the folder first: the architect looks at it to pick its team.'
        : chosen?.status !== 'ready'
          ? `${chosen?.label ?? 'The provider'} is not ready to run agents yet.`
          : null;
  const callOff = () => {
    if (suggesting) send({ type: 'cancel_suggestion', request: asked.request });
    setAsked(null);
  };
  const suggest = () => {
    if (cannotAsk) return;
    if (suggesting) send({ type: 'cancel_suggestion', request: asked.request });
    // A number no other window of Arbor will have picked for a request of its own.
    const request = Math.floor(Math.random() * 2 ** 48);
    send({
      type: 'suggest_team',
      request,
      description: description.trim(),
      cwd: cwd.trim(),
      provider,
      model: designed.architect_model,
      effort: designed.architect_effort,
    });
    setAsked({ request, description: description.trim() });
    // Models picked for the workers of the last suggestion say nothing about those of the next.
    setPicks({ ...picks, [provider]: mine.architect ? { architect: mine.architect } : {} });
  };

  const ready = title.trim() !== '' && cwd.trim() !== '' && (team !== 'suggested' || proposed !== null);
  // Pressed while still talking, it goes ahead once the last words are in.
  const [create, waiting] = useAfterSpeech((start: boolean) => {
    if (!ready) return;
    send({
      type: 'create_card',
      draft: {
        title: title.trim(),
        description: description.trim(),
        cwd: cwd.trim(),
        team: designed,
        permission_mode: mode,
        ticket: null,
        own_copy: ownCopy,
      },
      start,
    });
    rememberMode(mode);
    rememberCopy(ownCopy);
    rememberFolder(cwd);
    // Created from one project's board for another folder: go where it went.
    if (project !== null && projectOf(cwd) !== project) useStore.getState().openProject(projectOf(cwd));
    close();
  });

  return (
    <Modal
      wide
      title="New feature"
      onClose={close}
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button
            disabled={!ready || waiting !== null}
            icon={waiting?.[0] === false ? <Spinner size={13} /> : undefined}
            aria-busy={waiting?.[0] === false}
            onClick={() => create(false)}
          >
            Add to backlog
          </Button>
          <Button
            variant="primary"
            disabled={!ready || waiting !== null}
            icon={waiting?.[0] === true ? <Spinner size={13} /> : <Play size={13} fill="currentColor" />}
            aria-busy={waiting?.[0] === true}
            onClick={() => create(true)}
          >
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
        <label className="check" title="Arbor makes a git worktree beside the project, on a branch made for this feature, and removes it once the feature is done and its work is merged.">
          <input type="checkbox" checked={ownCopy} onChange={(e) => setOwnCopy(e.target.checked)} />
          <span>Work in a copy of its own</span>
          <span className="check-note">so features in one project stay out of each other's way. Needs git.</span>
        </label>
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
        <div className="choices choices-three">
          <Choice
            selected={team === 'starter'}
            onSelect={() => setTeam('starter')}
            title="Starter team"
            body="An architect that delegates to an explorer, an implementer and a reviewer. Choose below what each one runs on."
          />
          <Choice
            selected={team === 'suggested'}
            onSelect={() => {
              setTeam('suggested');
              // Choosing it is the asking, the first time.
              if (!asked) suggest();
            }}
            title="Architect suggests"
            body="The architect reads what you wrote, looks at the folder, and proposes its own workers for you to look over."
          />
          <Choice
            selected={team === 'none'}
            onSelect={() => setTeam('none')}
            title="Architect decides"
            body="One agent that brings in whatever helpers it thinks the work needs."
          />
        </div>
        {team === 'suggested' && (
          <div className="suggestion" aria-live="polite">
            {suggesting ? (
              <>
                <p className="suggestion-line">
                  <Spinner size={13} />
                  <span>The architect is looking at the folder and choosing its team. This can take a minute or two.</span>
                </p>
                <Button small onClick={callOff}>
                  Cancel
                </Button>
              </>
            ) : answer?.problem ? (
              <>
                <p className="field-problem">{answer.problem}</p>
                <Button small icon={<RefreshCw size={12} />} disabled={cannotAsk !== null} onClick={suggest}>
                  Try again
                </Button>
              </>
            ) : proposed ? (
              <>
                {answer?.reasoning && (
                  <p className="suggestion-why">
                    <span className="mono">architect</span> {answer.reasoning}
                  </p>
                )}
                {proposed.workers.length === 0 && (
                  <p className="field-hint">It proposes no workers: it would do this alone, bringing in help of its own choosing only if it turns out to need it.</p>
                )}
                {asked && asked.description !== description.trim() && (
                  <p className="field-hint">What should be built has changed since this was suggested.</p>
                )}
                <Button small icon={<RefreshCw size={12} />} disabled={cannotAsk !== null} onClick={suggest}>
                  Suggest again
                </Button>
              </>
            ) : (
              <>
                <p className="field-hint">{cannotAsk ?? 'The architect proposes its workers and the order they work in. Nothing is started, and you can change what it proposes.'}</p>
                <Button small icon={<Sparkles size={12} />} disabled={cannotAsk !== null} onClick={suggest}>
                  Suggest a team
                </Button>
              </>
            )}
          </div>
        )}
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
                <span className="agent-job" title={worker.description}>
                  {(team === 'starter' && JOBS[worker.name]) || worker.description}
                </span>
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
        {closers.length > 0 && (
          <span className="field-hint">
            At the end: {closers.map((agent) => agent.name).join(', ')} {closers.length === 1 ? 'wraps' : 'wrap'} the work up, before the feature is handed to you.
          </span>
        )}
        <span className="field-hint">
          {models.length > 0
            ? `These are the models ${chosen?.label ?? 'the provider'} offers your account right now. Workers, stages and their instructions can be changed after the feature is created.`
            : 'The models on offer appear here once the provider has been checked.'}
        </span>
      </div>

      {library.length > 0 && (
        <div className="field">
          <span className="field-label">From your library</span>
          <div className="library-picks">
            {library.map((agent) => (
              <label key={agent.id} className="library-pick" title={agent.description}>
                <input type="checkbox" checked={uses(agent.id)} onChange={(e) => setTicked({ ...ticked, [agent.id]: e.target.checked })} />
                <span className="library-pick-what">
                  <span className="mono">{agent.name}</span>
                  {agent.description}
                </span>
                <span className="library-pick-runs">
                  {agent.place === 'at_end' ? 'at the end · ' : ''}
                  {runByArbor(agent, provider) ? `run by Arbor on ${agentRunsOn(agent, providers)}` : agent.provider === null ? 'a worker of the architect’s' : `a worker of the architect’s · ${[agent.model, agent.effort].filter(Boolean).join(' · ') || 'its usual model'}`}
                </span>
              </label>
            ))}
          </div>
          <span className="field-hint">The agents you keep under Agents. The ticked ones join this feature’s team as they stand in the library when it starts.</span>
        </div>
      )}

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
