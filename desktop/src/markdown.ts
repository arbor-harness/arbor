// Telling which of the things an agent writes point at a Markdown file Arbor can show.

const ENDING = /\.(?:md|markdown|mdx|mdown)$/i;
/** `https:`, `mailto:` and the like: somewhere else, not a file here. */
const SCHEME = /^[a-z][a-z0-9+.-]+:/i;

/**
 * The file a link's address points at, if that is a Markdown file on this machine. A heading
 * (`#setup`) or a line number (`:12`) after the name is dropped.
 */
export function documentPath(href: string): string | null {
  let path = href.trim();
  path = path.replace(/[#?].*$/, '').replace(/:\d+(?::\d+)?$/, '');
  if (/^file:\/\//i.test(path)) path = path.replace(/^file:\/\/(localhost)?/i, '');
  else if (SCHEME.test(path)) return null;
  try {
    path = decodeURIComponent(path);
  } catch {
    // Not encoded after all: taken as written.
  }
  return ENDING.test(path) ? path : null;
}

/**
 * The same for a name written out in passing, as in `docs/plan.md`. Stricter than a link, since
 * nobody said this was an address: one word, made of what file names are made of.
 */
export function mentionedDocument(text: string): string | null {
  if (!/^[\w@~.+\-/\\]+(?::\d+(?::\d+)?)?$/.test(text)) return null;
  return documentPath(text);
}

/** The folder a file is in, for following the links inside it. */
export function folderOf(path: string): string {
  const cut = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  return cut > 0 ? path.slice(0, cut) : cut === 0 ? '/' : '';
}

export function nameOf(path: string): string {
  return path.slice(Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')) + 1);
}
