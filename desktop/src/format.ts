/** 950, 12.3k, 4.1M: short enough to read at a glance. */
export function count(n: number): string {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${(n / 1e3).toFixed(1)}k`;
  return `${(n / 1e6).toFixed(1)}M`;
}

export function duration(ms: number): string {
  const seconds = Math.floor(ms / 1000);
  if (seconds >= 3600) return `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m`;
  if (seconds >= 60) return `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
  return `${(ms / 1000).toFixed(1)}s`;
}

/** A length of time in its two largest units, with nothing smaller than a minute: "45m", "2h",
 * "2h 15m", "3d 4h". */
export function span(ms: number): string {
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 1) return '<1m';
  const parts =
    minutes < 60
      ? [`${minutes}m`]
      : minutes < 24 * 60
        ? [`${Math.floor(minutes / 60)}h`, `${minutes % 60}m`]
        : [`${Math.floor(minutes / (24 * 60))}d`, `${Math.floor((minutes % (24 * 60)) / 60)}h`];
  return parts.filter((part) => !/^0\D/.test(part)).join(' ');
}

/** "claude-small-1" says "claude" once too often next to a column of them. */
export function shortModel(model: string | null | undefined): string | null {
  if (!model) return null;
  return model.replace(/^claude-/, '');
}

/** The last part of a path, for showing a folder in little room. */
export function folderName(path: string): string {
  const parts = path.split('/').filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/** What a ticket is called, from its web address: "ENG-12" for a Linear issue's page. */
export function ticketName(ticket: string): string {
  const parts = ticket.split(/[?#]/)[0].split('/').filter(Boolean);
  // Trackers put the ticket's own id in the address, often followed by its title in words.
  const id = [...parts].reverse().find((part) => /^[A-Za-z][A-Za-z0-9]*-\d+$/.test(part));
  return id ?? parts[parts.length - 1] ?? ticket;
}

/** A moment as a clock reads it: "14:05" today, "Tue 14:05" this week, "Nov 3, 14:05" before. */
export function when(ms: number): string {
  const at = new Date(ms);
  const now = new Date();
  const time = at.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
  if (at.toDateString() === now.toDateString()) return time;
  if (now.getTime() - ms < 6 * 24 * 60 * 60_000) return `${at.toLocaleDateString(undefined, { weekday: 'short' })} ${time}`;
  return `${at.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}, ${time}`;
}

/** How long ago a moment was, roughly: "just now", "5 min ago", "3 h ago", "2 days ago". */
export function ago(ms: number): string {
  const minutes = Math.floor((Date.now() - ms) / 60_000);
  if (minutes < 1) return 'just now';
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.floor(hours / 24);
  return `${days} day${days === 1 ? '' : 's'} ago`;
}

/** What was shipped in the order to read it: pull requests first, then the commits and anything
 * else, each with the latest at the top. It is kept oldest first. */
export function latestShipped<T extends { url: string }>(shipped: T[]): T[] {
  const request = (link: T) => /\/(?:pulls?|merge_requests)\/\d+(?:[/?#]|$)/.test(link.url);
  const latest = [...shipped].reverse();
  return [...latest.filter(request), ...latest.filter((link) => !request(link))];
}
