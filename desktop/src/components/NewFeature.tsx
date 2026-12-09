import { FolderOpen, Play, RefreshCw, Sparkles, Workflow } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { defaultLine, effortOn, findModel, usualModel } from '../models';
import { projectOf } from '../projects';
import { useStore } from '../store';
import { LOCAL, agentRunsOn, emptyTeam, firstProvider, inOrder, kindOf, moveTeam, permissionChoices, planLine, rememberFolder, rememberMode, rememberedFolder, rememberedMode, runByArbor, starterTeam, teamFromWorkflow, usableLocal, workersLine } from '../team';
import { titleFrom } from '../title';
import type { Image, PermissionMode, ProviderInfo, TeamDesign } from '../types';
import { ProviderProblem } from './Accounts';
import { SpeechArea, useAfterSpeech, useKept } from './Dictation';
import { Modal } from './Dialogs';
import { EffortPicker, LocalEffortPicker, LocalPicker, ModelPicker } from './Models';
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

  // Both kept, so that words arriving after the form has gone still reach what it creates.
  // Made out of something said in a chat, it starts from those words and in the chat's folder.
  const seed = useStore((s) => s.featureSeed);
  const [title, setTitle, titleNow] = useKept(seed ? titleFrom(seed.description) : '');
  // The title follows the description until it is typed into by hand.
  const [titleFollows, setTitleFollows] = useState(true);
  const [description, setDescription, descriptionNow] = useKept(seed?.description ?? '');
  // The images that go with it, and whether one is still on its way in.
  const [images, setImages] = useState<Image[]>([]);
  const [attaching, setAttaching] = useState(false);
  const describe = (text: string) => {
    setDescription(text);
    if (titleFollows) setTitle(titleFrom(text));
  };
  // The folder the last feature was given, or the app's default the first time.
  // On a project's board, that project's folder.
  const project = useStore((s) => s.project);
  const [cwd, setCwd] = useState(() => seed?.cwd || project || rememberedFolder() || defaultCwd);
  const [team, setTeam] = useState<'starter' | 'suggested' | 'none' | 'workflow'>('none');
  // The workflows kept to follow in any feature, and which this one follows: one picked here,
  // or whichever its architect chooses when it starts.
  const workflows = useStore((s) => s.workflows);
  const [flow, setFlow] = useState<number | 'choose'>('choose');
  const followed = flow === 'choose' ? undefined : workflows.find((workflow) => workflow.id === flow);
  // Whatever the last feature was given: someone who lets agents work freely means it every time.
  const [mode, setMode] = useState<PermissionMode>(rememberedMode);
  // Until one is picked, whichever provider is ready, which may only become known in a moment.
  const [picked, setPicked] = useState<string | null>(null);
  const provider = picked ?? firstProvider(providers);
  // Or a model on this computer, among those that can lead.
  const localModels = useStore((s) => s.local.models);
  const usable = usableLocal(localModels);
  const onLocal = provider === LOCAL;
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

  const base: TeamDesign =
    team === 'starter'
      ? starterTeam(provider, kind)
      : team === 'suggested' && proposed
        ? proposed
        : team === 'workflow' && followed
          ? teamFromWorkflow(followed, provider, kindOf(providers, followed.team.provider) === kind)
          : team === 'workflow' && workflows.length > 0
            ? { ...emptyTeam(provider), choose_workflow: true }
            : emptyTeam(provider);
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
    architect_model: chose(mine.architect?.model, base.architect_model) ?? (onLocal ? (usable[0]?.name ?? null) : null),
    architect_effort: chose(mine.architect?.effort, base.architect_effort),
    workers: base.workers.map((worker) => ({
      ...worker,
      model: chose(mine[worker.name]?.model, worker.model),
      effort: chose(mine[worker.name]?.effort, worker.effort),
    })),
  };
  // What the architect runs on, which is what a worker left on "same as architect" gets.
  const leading = designed.architect_model ? findModel(models, designed.architect_model) : usual;
  // A local model leads only while it is switched on and nothing is known to be wrong with it.
  const localReady = usable.some((model) => model.name === designed.architect_model);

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
        : onLocal
          ? localReady
            ? null
            : 'Choose a local model that is switched on first: the architect runs on it.'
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

  const fits = !attaching && cwd.trim() !== '' && (team !== 'suggested' || proposed !== null) && (team !== 'workflow' || workflows.length > 0) && (!onLocal || localReady);
  const ready = fits && title.trim() !== '';
  // Pressed while still talking, it goes ahead once the last words are in: also when the form
  // was closed meanwhile, unless by Cancel.
  const [create, waiting, speech] = useAfterSpeech((start: boolean) => {
    if (!fits || titleNow.current.trim() === '') return;
    send({
      type: 'create_card',
      draft: {
        title: titleNow.current.trim(),
        description: descriptionNow.current.trim(),
        images,
        cwd: cwd.trim(),
        team: designed,
        permission_mode: mode,
        ticket: null,
      },
      start,
    });
    rememberMode(mode);
    rememberFolder(cwd);
    // The form is gone, and whatever is on screen now is left as it is.
    if (speech.left()) return;
    // Created from one project's board for another folder: go where it went.
    if (project !== null && projectOf(cwd) !== project) useStore.getState().openProject(projectOf(cwd));
    close();
  });
  const cancel = () => {
    speech.drop();
    close();
  };

  return (
    <Modal
      wide
      title="New feature"
      onClose={close}
      footer={
        <>
          <Button onClick={cancel}>Cancel</Button>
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
          images={images}
          onImages={setImages}
          onAttaching={setAttaching}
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

      {(providers.length > 1 || usable.length > 0 || onLocal) && (
        <div className="field">
          <span className="field-label">Runs on</span>
          <div className="choices">
            {inOrder(providers).map((p) => (
              <Choice key={p.id} selected={p.id === provider} onSelect={() => setPicked(p.id)} title={p.label} body={providerLine(p)} dim={p.status === 'unavailable'} />
            ))}
            {(usable.length > 0 || onLocal) && (
              <Choice
                selected={onLocal}
                onSelect={() => setPicked(LOCAL)}
                title="A local model"
                body="A model on your own computer leads the team. It costs none of your subscription, and is far less capable than a provider’s model."
              />
            )}
          </div>
          <ProviderProblem provider={chosen} />
        </div>
      )}

      <div className="field">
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
            {onLocal ? (
              <>
                <LocalPicker label="Model for the architect" value={designed.architect_model} onChange={(model) => pick('architect', { model })} />
                <LocalEffortPicker label="Effort for the architect" model={designed.architect_model} value={designed.architect_effort} onChange={(effort) => pick('architect', { effort })} />
              </>
            ) : (
              <>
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
              </>
            )}
          </div>
          {designed.workers.map((worker) => (
            <div className="agent-row" key={worker.name}>
              <span className="agent-name">
                <span className="mono">{worker.name}</span>
                <span className="agent-job" title={worker.description}>
                  {(team === 'starter' && JOBS[worker.name]) || worker.description}
                </span>
              </span>
              {onLocal ? (
                <>
                  <LocalPicker label={`Model for the ${worker.name}`} value={worker.model} unset="Same as architect" onChange={(model) => pick(worker.name, { model })} />
                  <LocalEffortPicker label={`Effort for the ${worker.name}`} model={worker.model ?? designed.architect_model} value={worker.effort} onChange={(effort) => pick(worker.name, { effort })} />
                </>
              ) : (
                <>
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
                </>
              )}
            </div>
          ))}
        </div>
        <span className="field-hint">
          {onLocal
            ? 'These are the local models that are switched on. Left alone, each thinks as hard as it is set to under Local models. Workers, stages and their instructions can be changed after the feature is created.'
            : models.length > 0
            ? `These are the models ${chosen?.label ?? 'the provider'} offers your account right now. Workers, stages and their instructions can be changed after the feature is created.`
            : 'The models on offer appear here once the provider has been checked.'}
        </span>
      </div>

      <div className="field">
        <span className="field-label">Team</span>
        <div className="choices">
          <Choice
            selected={team === 'starter'}
            onSelect={() => setTeam('starter')}
            title="Starter team"
            body="An architect that delegates to an explorer, an implementer and a reviewer. Choose above what each one runs on."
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
          <Choice
            selected={team === 'workflow'}
            onSelect={() => setTeam('workflow')}
            title="A workflow"
            body="One of the ways of laying work out you keep under Workflows: pick it yourself, or let the architect choose the one that fits."
          />
        </div>
        {team === 'workflow' && (
          <div className="suggestion">
            {workflows.length === 0 ? (
              <>
                <p className="field-hint">You keep no workflows yet. A workflow is a team and the order it works in, set up once to follow in any feature.</p>
                <Button
                  small
                  icon={<Workflow size={12} />}
                  onClick={() => {
                    close();
                    useStore.getState().open({ kind: 'workflow', id: null });
                  }}
                >
                  Make a workflow
                </Button>
              </>
            ) : (
              <>
                <select aria-label="Which workflow" value={flow === 'choose' || !followed ? 'choose' : flow} onChange={(e) => {
                    const next = e.target.value === 'choose' ? 'choose' : Number(e.target.value);
                    setFlow(next);
                    // A workflow led by a local model is followed on one, unless another is already chosen to lead.
                    const wants = workflows.find((workflow) => workflow.id === next)?.team;
                    if (wants?.provider === LOCAL && usable.some((model) => model.name === wants.architect_model)) setPicked(LOCAL);
                  }}
                >
                  <option value="choose">Let the architect choose</option>
                  {workflows.map((workflow) => (
                    <option key={workflow.id} value={workflow.id}>
                      {workflow.name}
                    </option>
                  ))}
                </select>
                {followed ? (
                  <>
                    <p className="suggestion-why">{followed.description}</p>
                    <p className="field-hint">
                      {workersLine(followed.team, library)}. Order of work: {planLine(followed.team.stages)}
                    </p>
                  </>
                ) : (
                  <p className="field-hint">
                    When the feature starts, the architect reads what you wrote and chooses which of your {workflows.length === 1 ? 'workflow' : `${workflows.length} workflows`} it follows:{' '}
                    {workflows.map((workflow) => workflow.name).join(', ')}. It says which and why in the feature’s terminal. If none fits, it decides for itself what help to bring in.
                  </p>
                )}
              </>
            )}
          </div>
        )}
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
        {designed.workers.length > 0 && <span className="field-hint">Order of work: {planLine(designed.stages)}</span>}
        {closers.length > 0 && (
          <span className="field-hint">
            At the end: {closers.map((agent) => agent.name).join(', ')} {closers.length === 1 ? 'wraps' : 'wrap'} the work up, before the feature is handed to you.
          </span>
        )}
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
