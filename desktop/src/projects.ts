// A project is a folder. Every feature whose agents work in that folder is on its board.

import type { Card } from './types';

export interface Project {
  /** The folder, which is also what the project is known by. */
  folder: string;
  /** The folder's name, with as much of what is above it as tells it from the others. */
  name: string;
  /** How many features it has. */
  cards: number;
}

/** The project a folder belongs to: the folder itself, however its path was typed. */
export function projectOf(folder: string): string {
  const trimmed = folder.trim();
  return trimmed.replace(/[\\/]+$/, '') || trimmed;
}

/**
 * Every project there is: the folders features work in, oldest feature first, then the ones
 * added by hand that have no feature yet. `chosen` is listed even with nothing in it, so the
 * board being looked at does not vanish from the list when its last feature goes.
 */
export function projectsOf(cards: Card[], added: string[], chosen: string | null): Project[] {
  const counts = new Map<string, number>();
  for (const card of [...cards].sort((a, b) => a.id - b.id)) {
    const folder = projectOf(card.cwd);
    counts.set(folder, (counts.get(folder) ?? 0) + 1);
  }
  for (const folder of [...added, ...(chosen === null ? [] : [chosen])]) {
    if (!counts.has(folder)) counts.set(folder, 0);
  }
  const folders = [...counts.keys()];
  return folders.map((folder) => ({ folder, name: nameAmong(folder, folders), cards: counts.get(folder)! }));
}

/** The end of a folder's path, taking in more of it until no other folder ends the same way. */
function nameAmong(folder: string, all: string[]): string {
  const parts = folder.split(/[\\/]/).filter(Boolean);
  if (parts.length === 0) return folder;
  const others = all.filter((other) => other !== folder).map((other) => other.split(/[\\/]/).filter(Boolean));
  for (let take = 1; take <= parts.length; take++) {
    const tail = parts.slice(-take).join('/');
    if (!others.some((other) => other.slice(-take).join('/') === tail)) return tail;
  }
  return folder;
}

const CHOSEN = 'arbor-project';
const ADDED = 'arbor-projects';

/** The project whose board was last being looked at; null for the board of everything. */
export function rememberedProject(): string | null {
  try {
    return localStorage.getItem(CHOSEN) || null;
  } catch {
    return null;
  }
}

export function rememberProject(project: string | null): void {
  try {
    if (project === null) localStorage.removeItem(CHOSEN);
    else localStorage.setItem(CHOSEN, project);
  } catch {
    // Nowhere to keep it: Arbor opens on the board of everything next time.
  }
}

/** The projects added by hand, which are there before they have a feature. */
export function rememberedProjects(): string[] {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(ADDED) ?? '[]');
    return Array.isArray(kept) ? kept.filter((folder): folder is string => typeof folder === 'string' && folder !== '') : [];
  } catch {
    return [];
  }
}

export function rememberProjects(projects: string[]): void {
  try {
    localStorage.setItem(ADDED, JSON.stringify(projects));
  } catch {
    // Nowhere to keep them: a project with no feature is gone the next time Arbor opens.
  }
}
