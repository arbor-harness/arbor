import { LANE_STEP } from './layout';
import type { LibraryAgent, LocalModel, PermissionMode, ProviderInfo, Role, Stage, TeamDesign, Workflow } from './types';

/** A team of one: the architect decides for itself what help to bring in. */
export function emptyTeam(provider: string): TeamDesign {
  return { provider, architect_model: null, architect_effort: null, architect_fast: false, architect_instructions: null, workers: [], stages: [], library: [] };
}

/** What the stage of the library agents that wrap a feature up is called. */
export const CLOSING_STAGE = 'Wrap up';

/** The library agents a team uses, in the order it lists them. One no longer in the library is passed over. */
export function usedAgents(team: TeamDesign, library: LibraryAgent[]): LibraryAgent[] {
  const used: LibraryAgent[] = [];
  for (const id of team.library ?? []) {
    const agent = library.find((a) => a.id === id);
    if (agent && !used.includes(agent)) used.push(agent);
  }
  return used;
}

/** The library agents a new feature is given without anybody asking, by id. */
export function forEveryFeature(library: LibraryAgent[]): number[] {
  return library.filter((agent) => agent.every_feature).map((agent) => agent.id);
}

/** The team with a library agent in it, or out of it, and out of any stage that named it. */
export function withAgent(team: TeamDesign, agent: LibraryAgent, used: boolean): TeamDesign {
  const others = (team.library ?? []).filter((id) => id !== agent.id);
  if (used) return { ...team, library: [...others, agent.id] };
  return { ...placeWorker(team, agent.name, null), library: others };
}

/**
 * Whether a library agent wraps the work up in this team: it is one that does, and has not
 * been given a stage by hand. Those get a stage of their own after the team's last.
 */
export function wrapsUp(team: TeamDesign, agent: LibraryAgent): boolean {
  return agent.place === 'at_end' && stageOf(team, agent.name) === null;
}

/**
 * Whether Arbor runs a library agent itself in a feature on `provider`: it is set to another
 * provider than that one. Set to the same, or to none, it is one of the architect's own workers.
 */
export function runByArbor(agent: LibraryAgent, provider: string): boolean {
  return agent.provider !== null && agent.provider !== provider;
}

/**
 * What an agent or a worker is said to run on when it runs on a local model, where a provider
 * is otherwise named. Its model is then that local model's name.
 */
export const LOCAL = 'local';

/** The local models that can be given work or lead a team: switched on, with nothing known to be wrong. */
export function usableLocal(models: LocalModel[]): LocalModel[] {
  return models.filter((model) => model.enabled && !model.problem);
}

/** Whether a local model leads the team, rather than one of the providers' CLIs. */
export function ledLocally(team: TeamDesign): boolean {
  return team.provider === LOCAL;
}

/** A provider's name in full, where a team or agent says what it runs on: a local model is "A local model". */
export function providerLabel(providers: ProviderInfo[], id: string): string {
  return id === LOCAL ? 'A local model' : (providers.find((p) => p.id === id)?.label ?? id);
}

/** What leads a team in as little room as possible: "Claude 2", or "Local · gemma" for a local model. */
export function shortLead(providers: ProviderInfo[], team: TeamDesign): string {
  const provider = shortProvider(providers, team.provider);
  return ledLocally(team) && team.architect_model ? `${provider} · ${team.architect_model}` : provider;
}

/** What a library agent runs on, in a few words: "Codex · gpt-small · low", "the feature's own". */
export function agentRunsOn(agent: LibraryAgent, providers: ProviderInfo[]): string {
  if (agent.provider === null) return 'whatever the feature runs on';
  if (agent.provider === LOCAL) return ['Local model', agent.model, agent.effort].filter(Boolean).join(' · ');
  const label = providers.find((p) => p.id === agent.provider)?.label ?? `${agent.provider} (not available)`;
  return [label, agent.model, agent.effort].filter(Boolean).join(' · ');
}

/**
 * A sensible first team: workers for looking, changing and checking. On Claude Code the looking
 * and checking go to its cheapest model. Other providers' model names are only known once
 * their CLI has been asked, so there the workers start on the architect's model and wait to be
 * given cheaper ones.
 *
 * They work in three stages: look, change, check. The check sends the work back to be changed
 * again for as long as it finds problems, a few times at most.
 */
export function starterTeam(provider: string, kind: string = provider): TeamDesign {
  const [cheap, mid] = kind === 'claude' ? ['haiku', 'sonnet'] : [null, null];
  return {
    ...emptyTeam(provider),
    workers: [
      {
        name: 'explorer',
        model: cheap,
        effort: null,
        runs_on: null,
        description:
          'Read-only research: finds where things live and how they work, and reports paths and facts. Use it before changing code you have not read.',
        instructions:
          'You investigate the codebase and report what you find as a map the next worker can work from without looking again: file paths, line numbers, how the parts connect, and the facts asked for. Be brief and exact. You never create, edit or delete files.',
      },
      {
        name: 'implementer',
        model: mid,
        effort: null,
        runs_on: null,
        description: 'Makes one well-specified change to the code, exactly as briefed, and reports what it changed.',
        instructions:
          'You implement exactly what the brief asks, no more. Keep the change small, match the style of the code around it, and finish by listing the files you changed and anything you could not do.',
      },
      {
        name: 'reviewer',
        model: cheap,
        effort: null,
        runs_on: null,
        description: 'Reviews a finished change for bugs and missed cases. Use it after an implementer reports back.',
        instructions:
          'You review the change you are pointed at. Report concrete problems with file and line, most serious first, or say plainly that you found none. You never edit files.',
      },
    ],
    stages: [
      { name: 'Explore', workers: ['explorer'], back_to: null, max_rounds: USUAL_ROUNDS },
      { name: 'Build', workers: ['implementer'], back_to: null, max_rounds: USUAL_ROUNDS },
      { name: 'Review', workers: ['reviewer'], back_to: 1, max_rounds: USUAL_ROUNDS },
    ],
  };
}

/** How many times a stage may send the work back unless told otherwise. */
export const USUAL_ROUNDS = 3;

/**
 * A fresh stage at the end, with a name no other stage has. `at` is where it was put in the
 * picture; without it, in a picture the person has arranged, it goes beside the stage furthest
 * to the right, so that it never lands on top of another.
 */
export function addStage(team: TeamDesign, at?: [number, number]): TeamDesign {
  let n = team.stages.length + 1;
  while (team.stages.some((stage) => stage.name === `Stage ${n}`)) n++;
  const placed = team.stages.flatMap((stage) => (stage.at ? [stage.at] : []));
  const last = placed.reduce<[number, number] | null>((far, here) => (far === null || here[0] > far[0] ? here : far), null);
  const where = at ?? (last ? ([last[0] + LANE_STEP, last[1]] as [number, number]) : null);
  return { ...team, stages: [...team.stages, { name: `Stage ${n}`, workers: [], back_to: null, max_rounds: USUAL_ROUNDS, at: where }] };
}

/**
 * The stage at `at` moved to come straight after the stage at `after`, or first of all when
 * `after` is null: what joining one stage to another in the picture means. Says where the
 * stage is now.
 */
export function stageAfter(team: TeamDesign, at: number, after: number | null): { team: TeamDesign; at: number } {
  if (at === after || !team.stages[at]) return { team, at };
  const order = team.stages.map((_, i) => i).filter((i) => i !== at);
  const to = after === null ? 0 : order.indexOf(after) + 1;
  order.splice(to, 0, at);
  return { team: reordered(team, order), at: to };
}

/** Where everything in the picture was put, by what it is: "architect", "stage:0", "loose", "closing". */
export function placesOf(team: TeamDesign): Record<string, { x: number; y: number }> {
  const places: Record<string, { x: number; y: number }> = {};
  for (const [id, [x, y]] of Object.entries(team.places ?? {})) places[id] = { x, y };
  team.stages.forEach((stage, i) => {
    if (stage.at) places[`stage:${i}`] = { x: stage.at[0], y: stage.at[1] };
  });
  return places;
}

/** The team with everything in its picture put where `places` says, and anything not in it left to be laid out. */
export function withPlaces(team: TeamDesign, places: Record<string, { x: number; y: number }>): TeamDesign {
  const whole = (id: string): [number, number] | null => (places[id] ? [Math.round(places[id].x), Math.round(places[id].y)] : null);
  const others: Record<string, [number, number]> = {};
  for (const id of Object.keys(places)) {
    const at = whole(id);
    if (at && !id.startsWith('stage:')) others[id] = at;
  }
  return { ...team, places: others, stages: team.stages.map((stage, i) => ({ ...stage, at: whole(`stage:${i}`) })) };
}

/**
 * The stages in a new order, where `order[i]` is the old position of the stage now at `i`.
 * Where a stage goes back to is kept pointing at the same stage, and forgotten if that stage
 * is gone or no longer comes before it.
 */
function reordered(team: TeamDesign, order: number[]): TeamDesign {
  const stages = order.map((was, now) => {
    const stage = team.stages[was];
    const back = stage.back_to === null ? -1 : order.indexOf(stage.back_to);
    return { ...stage, back_to: back >= 0 && back < now ? back : null };
  });
  return { ...team, stages };
}

export function removeStage(team: TeamDesign, at: number): TeamDesign {
  return reordered(
    team,
    team.stages.map((_, i) => i).filter((i) => i !== at),
  );
}

/** Swap a stage with the one before it (`by` -1) or after it (`by` 1). */
export function moveStage(team: TeamDesign, at: number, by: -1 | 1): TeamDesign {
  const to = at + by;
  if (to < 0 || to >= team.stages.length) return team;
  const order = team.stages.map((_, i) => i);
  [order[at], order[to]] = [order[to], order[at]];
  return reordered(team, order);
}

export function editStage(team: TeamDesign, at: number, patch: Partial<Stage>): TeamDesign {
  return { ...team, stages: team.stages.map((stage, i) => (i === at ? { ...stage, ...patch } : stage)) };
}

/** The stage a worker is in, or null if it is in none. */
export function stageOf(team: TeamDesign, worker: string): number | null {
  const at = team.stages.findIndex((stage) => stage.workers.includes(worker));
  return at < 0 ? null : at;
}

/** Put a worker in a stage, taking it out of whichever it was in; null takes it out of all. */
export function placeWorker(team: TeamDesign, worker: string, stage: number | null): TeamDesign {
  return {
    ...team,
    stages: team.stages.map((s, i) => {
      const others = s.workers.filter((name) => name !== worker);
      return { ...s, workers: i === stage ? [...others, worker] : others };
    }),
  };
}

/** A worker changed its name: the stages go on meaning the same worker. */
export function renameInStages(team: TeamDesign, was: string, now: string): TeamDesign {
  return { ...team, stages: team.stages.map((stage) => ({ ...stage, workers: stage.workers.map((name) => (name === was ? now : name)) })) };
}

/** The plan in a line: "Explore → Build → Review, back to Build while it finds problems (up to 3 times)". */
export function planLine(stages: Stage[]): string {
  if (stages.length === 0) return 'The architect decides the order.';
  const order = stages.map((stage) => stage.name).join(' → ');
  const loops = stages
    .filter((stage) => stage.back_to !== null && stages[stage.back_to])
    .map((stage) => `${stage.name} sends the work back to ${stages[stage.back_to!].name} while it finds problems (up to ${times(stage.max_rounds)})`);
  return loops.length ? `${order}. ${loops.join('; ')}.` : `${order}.`;
}

/** 1 as "once", 3 as "3 times". */
export function times(n: number): string {
  return n === 1 ? 'once' : `${n} times`;
}

/** A fresh worker with a name no other worker has. */
export function newWorker(existing: Role[], kind: string): Role {
  let n = existing.length + 1;
  while (existing.some((role) => role.name === `worker-${n}`)) n++;
  return { name: `worker-${n}`, model: kind === 'claude' ? 'haiku' : null, effort: null, runs_on: null, description: '', instructions: '' };
}

/** Which CLI a provider is an account of: "claude" for "claude" and "claude-2" alike. */
export function kindOf(providers: ProviderInfo[], id: string): string {
  return providers.find((p) => p.id === id)?.kind || id.replace(/-\d+$/, '');
}

/**
 * The same team on another provider. Model names and effort levels mean nothing across
 * providers, so they go; unless it is only another account of the same CLI (`sameKind`), where
 * they mean exactly what they did.
 */
export function moveTeam(team: TeamDesign, provider: string, sameKind = false): TeamDesign {
  if (team.provider === provider) return team;
  if (sameKind) return { ...team, provider };
  return {
    ...team,
    provider,
    architect_model: null,
    architect_effort: null,
    architect_fast: false,
    // A worker that runs on another provider keeps its own model: it is not the team's.
    workers: team.workers.map((worker) => (worker.runs_on && worker.runs_on !== provider ? worker : { ...worker, model: null, effort: null, runs_on: null })),
    // The order of work has nothing to do with whose models do it.
    stages: team.stages,
  };
}

/**
 * The team moved to lead from `to`. A local model has no default to fall back on, so a team
 * moved to one starts on the first local model that can lead.
 */
export function moveLead(team: TeamDesign, providers: ProviderInfo[], to: string, local: LocalModel[]): TeamDesign {
  const moved = moveTeam(team, to, kindOf(providers, to) === kindOf(providers, team.provider));
  return to === LOCAL && moved !== team ? { ...moved, architect_model: usableLocal(local)[0]?.name ?? null } : moved;
}

/**
 * The team a feature gets by following a workflow, on the provider chosen for the feature. The
 * library agents every feature is given (`given`) join the workflow's own. Mirrors `team_for`
 * in `arbor-core`'s `workflow`.
 */
export function teamFromWorkflow(workflow: Workflow, provider: string, sameKind: boolean, given: number[] = []): TeamDesign {
  const moved = moveTeam(workflow.team, provider, sameKind);
  const library = [...(moved.library ?? [])];
  for (const id of given) if (!library.includes(id)) library.push(id);
  return { ...moved, library, workflow: workflow.id, choose_workflow: false };
}

/** A team as a workflow keeps it: without where it came from itself, or anything left to choose. */
export function teamForWorkflow(team: TeamDesign): TeamDesign {
  const { workflow: _from, choose_workflow: _choose, ...kept } = team;
  return kept;
}

/** Who a workflow puts to work, in a line: "architect + explorer, implementer, reviewer". */
export function workersLine(team: TeamDesign, library: LibraryAgent[]): string {
  const names = [...team.workers.map((worker) => worker.name), ...usedAgents(team, library).map((agent) => agent.name)];
  return names.length ? `architect + ${names.join(', ')}` : 'the architect alone';
}

/** Why a team cannot be used as it is, or `null` if it can. `library` is what it uses agents from. */
export function teamProblem(team: TeamDesign, library: LibraryAgent[] = []): string | null {
  const seen = new Set<string>();
  for (const role of team.workers) {
    if (!/^[A-Za-z0-9_-]+$/.test(role.name)) return `"${role.name || 'unnamed'}": a worker's name may only use letters, digits, - and _.`;
    if (seen.has(role.name)) return `Two workers are named "${role.name}".`;
    if (!role.description.trim()) return `"${role.name}" needs a description: the architect decides by it when to delegate.`;
    seen.add(role.name);
  }
  for (const agent of usedAgents(team, library)) {
    if (seen.has(agent.name)) return `The team has a worker named "${agent.name}" and also uses the library agent of that name. Rename the worker, or take one of the two out.`;
    seen.add(agent.name);
  }
  for (const [at, stage] of team.stages.entries()) {
    if (!stage.name.trim()) return `Stage ${at + 1} needs a name.`;
    const stranger = stage.workers.find((name) => !seen.has(name));
    if (stranger) return `The stage "${stage.name}" lists a worker, "${stranger}", that is not in the team.`;
  }
  return null;
}

/** How many workers make a team large enough to be worth a word of advice. */
const LARGE_TEAM = 5;

/** Advice, not a problem: it does not stop a team being saved. `null` unless the team is large. */
export function teamAdvice(team: TeamDesign): string | null {
  const workers = team.workers.length + (team.library?.length ?? 0);
  return workers > LARGE_TEAM
    ? 'A team this large tends to leave some of its workers idle and loses more between handoffs. Give each worker a piece of its own, or use fewer.'
    : null;
}

/** Every account, each CLI's usual one followed by the ones added to it. */
export function inOrder(providers: ProviderInfo[]): ProviderInfo[] {
  const usual = providers.filter((p) => !p.added);
  const placed = usual.flatMap((p) => [p, ...providers.filter((other) => other.added && other.kind === p.id)]);
  // One whose CLI is not on the list at all still has to show somewhere.
  return [...placed, ...providers.filter((p) => !placed.includes(p))];
}

/** The provider to offer first: the first that is ready, else the first there is. */
export function firstProvider(providers: ProviderInfo[]): string {
  return (providers.find((p) => p.status === 'ready') ?? providers[0])?.id ?? 'claude';
}

/** A provider's name in as little room as possible: "Claude Code 2" is "Claude 2" on a card. */
export function shortProvider(providers: ProviderInfo[], id: string): string {
  if (id === LOCAL) return 'Local';
  const label = providers.find((p) => p.id === id)?.label ?? id;
  const words = label.split(' ');
  const which = words.length > 1 && /^\d+$/.test(words[words.length - 1]) ? ` ${words[words.length - 1]}` : '';
  return words[0] + which;
}

const REMEMBERED_MODE = 'arbor-permission-mode';

/** The permission setting the last feature was created with, to offer first for the next. */
export function rememberedMode(): PermissionMode {
  try {
    const mode = localStorage.getItem(REMEMBERED_MODE);
    // Planning only is never where a new feature starts from.
    return mode === 'accept_edits' || mode === 'bypass' ? mode : 'default';
  } catch {
    return 'default';
  }
}

export function rememberMode(mode: PermissionMode): void {
  try {
    localStorage.setItem(REMEMBERED_MODE, mode);
  } catch {
    // Nowhere to keep it: the next feature starts from asking first.
  }
}

const REMEMBERED_FOLDER = 'arbor-folder';

/** The folder the last feature was created in, to start the next one on; blank if none. */
export function rememberedFolder(): string {
  try {
    return (localStorage.getItem(REMEMBERED_FOLDER) ?? '').trim();
  } catch {
    return '';
  }
}

export function rememberFolder(folder: string): void {
  const kept = folder.trim();
  if (!kept) return;
  try {
    localStorage.setItem(REMEMBERED_FOLDER, kept);
  } catch {
    // Nowhere to keep it: the next feature starts from the default folder.
  }
}

/**
 * What each permission setting means, which differs by provider: Claude Code asks about each
 * action, as does Gemini, while Codex confines its agents to a sandbox and asks before they step
 * outside it.
 */
export function permissionChoices(kind: string): { mode: PermissionMode; title: string; line: string; body: string }[] {
  if (kind === LOCAL) {
    return permissionChoices('claude').map((choice) =>
      choice.mode === 'default' ? { ...choice, body: 'Agents ask before editing files or running commands.' } : choice,
    );
  }
  if (kind === 'codex') {
    return [
      {
        mode: 'default',
        title: 'Ask first',
        line: 'Read freely, ask before changing anything',
        body: 'Agents can read anything, and ask before they change a file or run a command that changes one. Codex’s sandbox holds them to it.',
      },
      {
        mode: 'accept_edits',
        title: 'Work freely in the folder',
        line: 'Work freely inside the folder, ask before reaching outside it',
        body: 'Agents edit files and run commands inside the folder without asking, held there by Codex’s sandbox. They ask before reaching outside it or onto the network.',
      },
      {
        mode: 'bypass',
        title: 'Never ask',
        line: 'Never ask: change and run anything, with no sandbox',
        body: 'Agents and their workers edit files and run any command without asking, with Codex’s sandbox off. Nothing stands between them and this computer, so keep it to folders you can afford to have changed.',
      },
      { mode: 'plan', title: 'Plan only', line: 'Plan only: read, never change anything', body: 'Agents read and plan. Nothing can be changed.' },
    ];
  }
  if (kind === 'gemini') {
    return [
      {
        mode: 'default',
        title: 'Ask first',
        line: 'Ask before editing files or running commands',
        body: 'Agents ask before editing files or running commands, as your Antigravity settings say.',
      },
      {
        mode: 'accept_edits',
        title: 'Edit freely',
        line: 'Edit files freely, ask before running commands',
        body: 'Agents edit files in the folder without asking. They still ask before running commands.',
      },
      {
        mode: 'bypass',
        title: 'Never ask',
        line: 'Never ask: edit files and run commands freely',
        body: 'Agents and their sub-agents edit files and run any command without asking. Nothing stands between them and this computer, so keep it to folders you can afford to have changed.',
      },
      { mode: 'plan', title: 'Plan only', line: 'Plan only: read, never change anything', body: 'Agents read and plan. Nothing can be changed.' },
    ];
  }
  return [
    {
      mode: 'default',
      title: 'Ask first',
      line: 'Ask before editing files or running commands',
      body: 'Agents ask before editing files or running commands, as your Claude Code settings say.',
    },
    {
      mode: 'accept_edits',
      title: 'Edit freely',
      line: 'Edit files freely, ask before running commands',
      body: 'Agents edit files in the folder without asking. They still ask before running commands.',
    },
    {
      mode: 'bypass',
      title: 'Never ask',
      line: 'Never ask: edit files and run commands freely',
      body: 'Agents and their workers edit files and run any command without asking. Nothing stands between them and this computer, so keep it to folders you can afford to have changed.',
    },
    { mode: 'plan', title: 'Plan only', line: 'Plan only: read, never change anything', body: 'Agents read and plan. Nothing can be changed.' },
  ];
}
