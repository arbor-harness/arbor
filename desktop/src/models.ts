// Which model and how much effort each agent gets: what a provider's CLI says it offers, turned
// into choices. Nothing here is a fixed list; it all comes from `ProviderInfo.models`.

import type { ModelChoice } from './types';

/** The model a CLI uses when none is asked for, if it says. */
export function usualModel(models: ModelChoice[]): ModelChoice | undefined {
  return models.find((model) => model.default);
}

/** The entry for `id`: by the name to pass, or by the exact version an alias stands for. */
export function findModel(models: ModelChoice[], id: string | null): ModelChoice | undefined {
  if (!id) return undefined;
  return models.find((model) => model.id === id) ?? models.find((model) => model.resolved === id);
}

/**
 * The models to choose between by name. A CLI's own "default" entry is left out: leaving the
 * choice to the CLI is offered separately, as choosing nothing.
 */
export function namedModels(models: ModelChoice[]): ModelChoice[] {
  return models.filter((model) => model.id !== 'default');
}

/**
 * Exact versions, for holding an agent to one. A name like "opus" moves to the next version
 * when there is one; these do not.
 */
export function pinnedVersions(models: ModelChoice[]): string[] {
  const names = new Set(models.map((model) => model.id));
  const versions = new Set<string>();
  for (const model of models) if (model.resolved && !names.has(model.resolved)) versions.add(model.resolved);
  return [...versions];
}

/** "claude-opus-5-5" as "Opus 5.5"; anything else as it is. */
export function versionName(version: string): string {
  const claude = /^claude-([a-z]+)-(\d+)(?:-(\d{1,2}))?(?:-\d{6,})?$/.exec(version);
  if (!claude) return version;
  const [, family, major, minor] = claude;
  return `${family[0].toUpperCase()}${family.slice(1)} ${major}${minor ? `.${minor}` : ''}`;
}

/** A model as one line in a list: its name, and the version behind it if that says more. */
export function modelLine(model: ModelChoice): string {
  const version = model.resolved ? versionName(model.resolved) : null;
  if (!version || model.label.includes(version)) return model.label;
  // "Opus" that stands for "Opus 5.5" today is "Opus (now 5.5)": the name follows the newest.
  const now = version.startsWith(`${model.label} `) ? version.slice(model.label.length + 1) : version;
  return `${model.label} (now ${now})`;
}

/** What choosing no model means, with the model that stands for: "Default (Opus 5.5)". */
export function defaultLine(usual: ModelChoice | undefined): string {
  if (!usual) return 'Default';
  // The CLI's own "default" entry is named for what it is, not for the model behind it.
  const behind = usual.resolved ? versionName(usual.resolved) : usual.id === 'default' ? null : usual.label;
  return behind ? `Default (${behind})` : 'Default';
}

/**
 * The effort levels that can be asked of the model `id`, where `inherited` is the model used
 * when `id` is null. For a model typed by hand, which nothing is known about, every level any
 * of the provider's models takes.
 */
export function effortsFor(models: ModelChoice[], id: string | null, inherited?: ModelChoice): string[] {
  const model = id ? findModel(models, id) : inherited;
  if (model) return model.efforts;
  const all: string[] = [];
  for (const known of models) for (const level of known.efforts) if (!all.includes(level)) all.push(level);
  return all;
}

const EFFORTS: Record<string, string> = {
  none: 'None',
  minimal: 'Minimal',
  low: 'Low',
  medium: 'Medium',
  high: 'High',
  xhigh: 'Extra high',
  max: 'Max',
};

/** "xhigh" as "Extra high". */
export function effortName(level: string): string {
  return EFFORTS[level] ?? `${level[0]?.toUpperCase() ?? ''}${level.slice(1)}`;
}

/** What an agent runs on, in a few words: "opus · high". */
export function runsOn(model: string | null, effort: string | null, otherwise: string): string {
  return `${model || otherwise}${effort ? ` · ${effortName(effort).toLowerCase()}` : ''}`;
}

/** `effort` if `model` can be asked for it, else nothing: a level means nothing on a model without it. */
export function effortOn(models: ModelChoice[], model: string | null, effort: string | null, inherited?: ModelChoice): string | null {
  if (!effort) return null;
  const known = model ? findModel(models, model) : inherited;
  // Nothing is known about a model typed by hand, so its level is left alone.
  return !known || known.efforts.includes(effort) ? effort : null;
}
