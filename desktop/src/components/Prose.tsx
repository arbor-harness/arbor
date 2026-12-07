// Markdown, formatted. Agents write it without being asked, so everything they write that a
// person reads goes through here: replies, answers, notes, and the Markdown files they keep.

import { createContext, memo, useContext } from 'react';
import Markdown, { type Components, defaultUrlTransform } from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { openExternal } from '../api';
import { documentPath, featureOf, linkFeatures, mentionedDocument, nameOf } from '../markdown';
import { projectOf } from '../projects';
import { useStore } from '../store';
import type { Card } from '../types';

/** The folder that file names in the text are relative to; null where there is none to go by. */
const Folder = createContext<string | null>(null);
/** Whether we are inside a block of code, where a file name is just more code. */
const InBlock = createContext(false);

const components: Components = {
  a({ href, children }) {
    const folder = useContext(Folder);
    const open = useStore((s) => s.openDocument);
    const openCard = useStore((s) => s.openCard);
    const feature = featureOf(href);
    const card = useStore((s) => (feature === null ? undefined : s.cardOf(feature)));
    // A number that is no feature's was about something else: it stays as it was written.
    if (feature !== null && !card) return <>{children}</>;
    const file = href && folder !== null && !card ? documentPath(href) : null;
    return (
      <a
        href={href}
        className={card ? 'feature-link' : undefined}
        title={card ? featureTitle(card) : file ? `Open ${file}` : href}
        onClick={(event) => {
          // A link must never navigate the app's own window away.
          event.preventDefault();
          if (card) openCard(card.id);
          else if (href?.startsWith('#')) toHeading(event.currentTarget, href.slice(1));
          else if (file && folder !== null) open(folder, file);
          else if (href) openExternal(href);
        }}
      >
        {children}
      </a>
    );
  },
  pre({ children }) {
    return (
      <pre>
        <InBlock.Provider value={true}>{children}</InBlock.Provider>
      </pre>
    );
  },
  code({ className, children }) {
    const folder = useContext(Folder);
    const inBlock = useContext(InBlock);
    const open = useStore((s) => s.openDocument);
    const file = !inBlock && folder !== null && typeof children === 'string' ? mentionedDocument(children) : null;
    if (!file || folder === null) return <code className={className}>{children}</code>;
    return (
      <code
        className="doc-link"
        role="link"
        tabIndex={0}
        title={`Open ${file}`}
        onClick={() => open(folder, file)}
        onKeyDown={(event) => event.key === 'Enter' && open(folder, file)}
      >
        {children}
      </code>
    );
  },
  // A wide table scrolls by itself, rather than pushing everything else off the side.
  table({ children }) {
    return (
      <div className="prose-table">
        <table>{children}</table>
      </div>
    );
  },
  img({ src, alt }) {
    // Only pictures from the web can be fetched; one beside the file is named instead of shown
    // as a broken frame.
    return typeof src === 'string' && /^(https?:|data:image\/)/i.test(src) ? <img src={src} alt={alt ?? ''} /> : <span className="prose-missing">[{alt || 'picture'}]</span>;
  },
};

/** What hovering over a feature's name says of it: what it is, and whose board it is on. */
export function featureTitle(card: Card): string {
  const where = card.chat ? 'a chat' : card.archived ? 'in the archive' : `on the board of ${nameOf(projectOf(card.cwd))}`;
  return `Open feature ${card.id}: ${card.title}\n${where}`;
}

/** Follow a link to a heading of the same text, as a table of contents has. */
function toHeading(link: HTMLElement, name: string): void {
  let wanted = name;
  try {
    wanted = decodeURIComponent(name);
  } catch {
    // Not encoded after all: taken as written.
  }
  // The name a heading goes by on GitHub: lower case, punctuation dropped, spaces as hyphens.
  const named = (text: string) =>
    text
      .trim()
      .toLowerCase()
      .replace(/[^\p{L}\p{N}\s_-]/gu, '')
      .replace(/\s/g, '-');
  const headings = link.closest('.prose')?.querySelectorAll('h1, h2, h3, h4, h5, h6') ?? [];
  for (const heading of headings) {
    if (named(heading.textContent ?? '') === wanted.toLowerCase()) {
      heading.scrollIntoView({ block: 'start' });
      return;
    }
  }
}

const plugins = [remarkGfm, linkFeatures];
/** The addresses of features are ours, and safe: every other one is checked as usual. */
const address = (url: string) => (featureOf(url) !== null ? url : defaultUrlTransform(url));

export const Prose = memo(function Prose({ text, folder = null, className = '' }: { text: string; folder?: string | null; className?: string }) {
  return (
    <div className={`prose ${className}`}>
      <Folder.Provider value={folder}>
        <Markdown remarkPlugins={plugins} components={components} urlTransform={address}>
          {text}
        </Markdown>
      </Folder.Provider>
    </div>
  );
});
