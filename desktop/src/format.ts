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
