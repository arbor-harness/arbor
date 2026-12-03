// A subscription's usage limits: what each is called, and which of them the sidebar shows.

import type { RateLimit, RateWindow } from './types';

// In the order they are shown. Claude calls its limit on Fable alone "seven_day_overage_included".
const WINDOWS: Record<string, string> = {
  five_hour: '5-hour limit',
  seven_day: '7-day limit',
  seven_day_overage_included: 'Fable limit',
};

// What a window is called. One that is not among those above is named by how long it runs,
// as Codex reports it: a free plan there has a single window of thirty days.
function windowLabel(name: string): string | null {
  if (WINDOWS[name]) return WINDOWS[name];
  const minutes = Number(/^(\d+)_minutes$/.exec(name)?.[1]);
  if (!minutes) return null;
  if (minutes % 1440 === 0) return `${minutes / 1440}-day limit`;
  if (minutes % 60 === 0) return `${minutes / 60}-hour limit`;
  return `${minutes}-minute limit`;
}

export interface Limit extends RateWindow {
  label: string;
  /** Percent of it used. */
  used: number;
}

/**
 * The limits a provider reported that there are words for, in the order they are listed: its
 * own first, then those on other makers' models, group by group.
 */
export function limitsOf(usage: RateLimit | undefined): Limit[] {
  if (!usage) return [];
  const known = Object.keys(WINDOWS);
  // A window of a group is named "<window>_<group>".
  const windowOf = (w: RateWindow) => (w.group && w.name.endsWith(`_${w.group}`) ? w.name.slice(0, -w.group.length - 1) : w.name);
  const place = (w: RateWindow) => (known.includes(windowOf(w)) ? known.indexOf(windowOf(w)) : known.length);
  const groups = [...new Set(usage.windows.map((w) => w.group ?? ''))];
  return usage.windows
    .flatMap((w) => {
      const label = w.label ?? windowLabel(windowOf(w));
      return label && w.utilization !== null ? [{ ...w, label, used: Math.round(w.utilization * 100) }] : [];
    })
    .sort((a, b) => groups.indexOf(a.group ?? '') - groups.indexOf(b.group ?? '') || place(a) - place(b));
}

/** Where the choice for one limit of one provider is kept. */
export const limitKey = (provider: string, name: string) => `${provider}/${name}`;

/**
 * Whether a limit is shown in the sidebar. Until the person says otherwise a provider's own
 * limits are, and those on other makers' models it can run are not.
 */
export function isShown(choices: Record<string, boolean>, provider: string, limit: RateWindow): boolean {
  return choices[limitKey(provider, limit.name)] ?? !limit.group;
}

const CHOICES = 'arbor-limits-shown';

export function rememberedLimits(): Record<string, boolean> {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(CHOICES) ?? '{}');
    if (!kept || typeof kept !== 'object' || Array.isArray(kept)) return {};
    return Object.fromEntries(Object.entries(kept).filter((entry): entry is [string, boolean] => typeof entry[1] === 'boolean'));
  } catch {
    return {};
  }
}

export function rememberLimits(choices: Record<string, boolean>): void {
  try {
    localStorage.setItem(CHOICES, JSON.stringify(choices));
  } catch {
    // Nowhere to keep them: the usual limits are shown the next time Arbor opens.
  }
}
