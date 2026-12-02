import type { PermissionMode, ProviderInfo, Role, TeamDesign } from './types';

/** A team of one: the architect decides for itself what help to bring in. */
export function emptyTeam(provider: string): TeamDesign {
  return { provider, architect_model: null, architect_instructions: null, workers: [] };
}

/**
 * A sensible first team: workers for looking, changing and checking. On Claude Code the looking
 * and checking go to its cheapest model. Other providers' model names are only known once
 * their CLI has been asked, so there the workers start on the architect's model and wait to be
 * given cheaper ones.
 */
export function starterTeam(provider: string): TeamDesign {
  const [cheap, mid] = provider === 'claude' ? ['haiku', 'sonnet'] : [null, null];
  return {
    ...emptyTeam(provider),
    workers: [
      {
        name: 'explorer',
        model: cheap,
        description:
          'Read-only research: finds where things live and how they work, and reports paths and facts. Use it before changing code you have not read.',
        instructions:
          'You investigate the codebase and report what you find: file paths, line numbers, and the facts asked for. Be brief and exact. You never create, edit or delete files.',
      },
      {
        name: 'implementer',
        model: mid,
        description: 'Makes one well-specified change to the code, exactly as briefed, and reports what it changed.',
        instructions:
          'You implement exactly what the brief asks, no more. Keep the change small, match the style of the code around it, and finish by listing the files you changed and anything you could not do.',
      },
      {
        name: 'reviewer',
        model: cheap,
        description: 'Reviews a finished change for bugs and missed cases. Use it after an implementer reports back.',
        instructions:
          'You review the change you are pointed at. Report concrete problems with file and line, most serious first, or say plainly that you found none. You never edit files.',
      },
    ],
  };
}

/** A fresh worker with a name no other worker has. */
export function newWorker(existing: Role[], provider: string): Role {
  let n = existing.length + 1;
  while (existing.some((role) => role.name === `worker-${n}`)) n++;
  return { name: `worker-${n}`, model: provider === 'claude' ? 'haiku' : null, description: '', instructions: '' };
}

/** The same team on another provider. Model names mean nothing across providers, so they go. */
export function moveTeam(team: TeamDesign, provider: string): TeamDesign {
  if (team.provider === provider) return team;
  return { ...team, provider, architect_model: null, workers: team.workers.map((worker) => ({ ...worker, model: null })) };
}

/** Why a team cannot be used as it is, or `null` if it can. */
export function teamProblem(team: TeamDesign): string | null {
  const seen = new Set<string>();
  for (const role of team.workers) {
    if (!/^[A-Za-z0-9_-]+$/.test(role.name)) return `"${role.name || 'unnamed'}": a worker's name may only use letters, digits, - and _.`;
    if (seen.has(role.name)) return `Two workers are named "${role.name}".`;
    if (!role.description.trim()) return `"${role.name}" needs a description: the architect decides by it when to delegate.`;
    seen.add(role.name);
  }
  return null;
}

/** The provider to offer first: the first that is ready, else the first there is. */
export function firstProvider(providers: ProviderInfo[]): string {
  return (providers.find((p) => p.status === 'ready') ?? providers[0])?.id ?? 'claude';
}

/** A provider's name in as little room as possible: "Claude Code" is "Claude" on a card. */
export function shortProvider(providers: ProviderInfo[], id: string): string {
  const label = providers.find((p) => p.id === id)?.label ?? id;
  return label.split(' ')[0];
}

/**
 * What each permission setting means, which differs by provider: Claude Code asks about each
 * action, while Codex confines its agents to a sandbox and asks before they step outside it.
 */
export function permissionChoices(provider: string): { mode: PermissionMode; title: string; line: string; body: string }[] {
  if (provider === 'codex') {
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
    { mode: 'plan', title: 'Plan only', line: 'Plan only: read, never change anything', body: 'Agents read and plan. Nothing can be changed.' },
  ];
}
