// Telling which of the things an agent writes point at a Markdown file Arbor can show, or at a
// feature on the board.

import type { Link, Root } from 'mdast';
import type { View } from './store';
import { findAndReplace } from 'mdast-util-find-and-replace';

const ENDING = /\.(?:md|markdown|mdx|mdown)$/i;
const PICTURE = /\.(?:png|jpe?g|gif|webp|svg)$/i;
/** `https:`, `mailto:` and the like: somewhere else, not a file here. */
const SCHEME = /^[a-z][a-z0-9+.-]+:/i;

/**
 * The file a link's address points at, if that is a Markdown file on this machine. A heading
 * (`#setup`) or a line number (`:12`) after the name is dropped.
 */
export function documentPath(href: string): string | null {
  return filePath(href, ENDING);
}

/** The same for a picture on this machine, which is shown where it is written of. */
export function picturePath(href: string): string | null {
  return filePath(href, PICTURE);
}

function filePath(href: string, ending: RegExp): string | null {
  let path = href.trim();
  path = path.replace(/[#?].*$/, '').replace(/:\d+(?::\d+)?$/, '');
  if (/^file:\/\//i.test(path)) path = path.replace(/^file:\/\/(localhost)?/i, '');
  else if (SCHEME.test(path)) return null;
  try {
    path = decodeURIComponent(path);
  } catch {
    // Not encoded after all: taken as written.
  }
  return ending.test(path) ? path : null;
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

/** The address a mention of a feature is given, so that it opens that feature when clicked. */
const FEATURE = 'arbor-feature:';
/** "feature 44", "Feature #44", "feature No. 44": how agents name a feature on the board. */
const MENTION = /\bfeature\s+(?:#\s?|no\.?\s*|number\s+)?(\d{1,9})\b/gi;

/** The feature an address made by `linkFeatures` points at, by its number. */
export function featureOf(href: string | undefined): number | null {
  return href?.startsWith(FEATURE) ? Number(href.slice(FEATURE.length)) : null;
}

/** The address of a feature, to write a link to it with. */
export function featureAddress(id: number): string {
  return `${FEATURE}${id}`;
}

/** Where an address of Arbor's own leads: a card by its number, or one of its pages. */
export type Place = { card: number } | { view: View };

/** An address of a part of Arbor, as agents are told to write them: `arbor:feature/12`, `arbor:schedules`. */
const PLACE = /^arbor:(?:\/\/)?([a-z]+)(?:\/(\d{1,9}))?\/?$/i;
const PAGES: Record<string, View> = {
  board: { kind: 'board' },
  chats: { kind: 'chat' },
  schedules: { kind: 'schedules' },
  watches: { kind: 'watches' },
  agents: { kind: 'agents' },
  workflows: { kind: 'workflows' },
  spend: { kind: 'spend' },
  archive: { kind: 'archive' },
  settings: { kind: 'settings' },
};

/**
 * A link to a card as agents write them, to paste into what is said to another session: it
 * opens the card when clicked, and tells the agent that reads it which feature is meant.
 */
export function cardLink(id: number, title: string): string {
  const name = title.replace(/[\\[\]]/g, '\\$&').replace(/\s+/g, ' ').trim();
  return `[${name || `Feature ${id}`}](arbor:feature/${id})`;
}

/** Whether an address is one of Arbor's own, whether or not anything is there. */
export function isPlace(href: string | undefined): boolean {
  return /^arbor:/i.test(href?.trim() ?? '');
}

/** Where an address of Arbor's own leads; null if it is not one, or names nothing Arbor has. */
export function placeOf(href: string | undefined): Place | null {
  const found = PLACE.exec(href?.trim() ?? '');
  if (!found) return null;
  const name = found[1].toLowerCase();
  if (found[2] === undefined) return name in PAGES ? { view: PAGES[name] } : null;
  const id = Number(found[2]);
  // A card is found wherever it is kept, so a chat or an archived feature may be called any of these.
  if (name === 'feature' || name === 'chat' || name === 'archive') return { card: id };
  return name === 'workflow' ? { view: { kind: 'workflow', id } } : null;
}

/** The first feature named in what a tool said, as in "Added as feature 44". */
export function mentionedFeature(text: string): number | null {
  const found = new RegExp(MENTION.source, 'i').exec(text);
  return found ? Number(found[1]) : null;
}

/**
 * For Markdown: makes a link of each feature named in passing. Whether there is such a feature
 * is for whoever draws the link to say. What is already a link, and code, is left alone.
 */
export function linkFeatures() {
  return (tree: Root): void => {
    findAndReplace(
      tree,
      [
        MENTION,
        (said: string, id: string): Link => ({
          type: 'link',
          url: featureAddress(Number(id)),
          children: [{ type: 'text', value: said }],
        }),
      ],
      { ignore: ['link', 'linkReference', 'code', 'inlineCode'] },
    );
  };
}
