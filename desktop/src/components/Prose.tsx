// Markdown, formatted. Agents write it without being asked, so everything they write that a
// person reads goes through here: replies, answers, notes, and the Markdown files they keep.

import { createContext, memo, type ReactNode, useContext, useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import Markdown, { type Components, defaultUrlTransform } from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { openExternal } from '../api';
import { documentPath, featureOf, isPlace, linkFeatures, mentionedDocument, nameOf, picturePath, placeOf } from '../markdown';
import { Modal } from './Dialogs';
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
    // A link written to a part of Arbor, as against a feature named in passing.
    const place = placeOf(href);
    const number = feature ?? (place && 'card' in place ? place.card : null);
    const card = useStore((s) => (number === null ? undefined : s.cardOf(number)));
    // A number that is no feature's was about something else: it stays as it was written.
    if (feature !== null && !card) return <>{children}</>;
    const ours = card !== undefined || isPlace(href);
    const file = href && folder !== null && !ours ? documentPath(href) : null;
    const picture = href && folder !== null && !ours ? picturePath(href) : null;
    // A link to a picture on this machine leads nowhere a window can go: the picture is shown.
    if (picture && folder !== null) return <Picture folder={folder} path={picture} missing={<span title={picture}>{children}</span>} />;
    return (
      <a
        href={href}
        className={ours ? 'feature-link' : undefined}
        title={card ? featureTitle(card) : ours ? 'Open in Arbor' : file ? `Open ${file}` : href}
        onClick={(event) => {
          // A link must never navigate the app's own window away.
          event.preventDefault();
          if (card) openCard(card.id);
          else if (ours) toPlace(href ?? '');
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
    const folder = useContext(Folder);
    if (typeof src === 'string' && /^(https?:|data:image\/)/i.test(src)) return <img src={src} alt={alt ?? ''} />;
    // One on this machine is fetched from where it is; one that cannot be is named instead of
    // shown as a broken frame.
    const missing = <span className="prose-missing">[{alt || 'picture'}]</span>;
    const path = typeof src === 'string' && folder !== null ? picturePath(src) : null;
    return path && folder !== null ? <Picture folder={folder} path={path} alt={alt} missing={missing} /> : missing;
  },
};

/** What pictures on this machine look like, by folder and path: asked for once. */
const pictures = new Map<string, Promise<string>>();

/** A picture an agent made, shown where it wrote of it; `missing` stands in while there is none to show. */
function Picture({ folder, path, alt, missing }: { folder: string; path: string; alt?: string; missing: ReactNode }) {
  const backend = useStore((s) => s.backend);
  const [address, setAddress] = useState<string | null>(null);
  const [looking, setLooking] = useState(false);
  useEffect(() => {
    if (!backend) return;
    let current = true;
    const key = `${folder}\n${path}`;
    let asked = pictures.get(key);
    if (!asked) {
      asked = backend.readPicture(folder, path);
      pictures.set(key, asked);
      // Not kept as a failure: the file may be there when asked for again.
      asked.catch(() => pictures.delete(key));
    }
    asked.then(
      (address) => current && setAddress(address),
      () => current && setAddress(null),
    );
    return () => {
      current = false;
    };
  }, [backend, folder, path]);
  if (address === null) return <>{missing}</>;
  const name = nameOf(path);
  return (
    <>
      <img className="prose-picture" src={address} alt={alt || name} title={`${path}\nClick to look closer`} onClick={() => setLooking(true)} />
      {/* Out of the text it is written in, which is no place for a window. */}
      {looking &&
        createPortal(
        <Modal wide className="image-view" title={name} onClose={() => setLooking(false)} footer={null}>
          <figure className="prose-picture-full">
            <img src={address} alt={alt || name} />
            <figcaption>
              <span className="mono">{path}</span>
              {/* On the desktop the file is already on this machine, at the path above. */}
              {backend?.kind === 'browser' && (
                <a href={address} download={name}>
                  Save
                </a>
              )}
            </figcaption>
          </figure>
        </Modal>,
          document.body,
        )}
    </>
  );
}

/** What hovering over a feature's name says of it: what it is, and whose board it is on. */
export function featureTitle(card: Card): string {
  const where = card.chat ? 'a chat' : card.archived ? 'in the archive' : `on the board of ${nameOf(projectOf(card.cwd))}`;
  return `Open feature ${card.id}: ${card.title}\n${where}`;
}

/** Follow a link to a part of Arbor, or say why it leads nowhere: a click is never met with nothing. */
function toPlace(href: string): void {
  const { open, closeDocuments, toast, workflows } = useStore.getState();
  const place = placeOf(href);
  if (!place) return toast('warn', `Nothing in Arbor is at ${href}.`);
  if ('card' in place) return toast('warn', `There is no feature ${place.card} here. It may have been deleted.`);
  const { view } = place;
  if (view.kind === 'workflow' && !workflows.some((workflow) => workflow.id === view.id)) return toast('warn', `There is no workflow ${view.id} here. It may have been removed.`);
  // What was being read over the top of everything is left for the page.
  closeDocuments();
  open(view);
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
/**
 * The addresses of features and of Arbor's pages are ours, and safe, and a file on this machine is only ever read
 * as a document or a picture: every other one is checked as usual.
 */
const address = (url: string) => (featureOf(url) !== null || isPlace(url) || /^file:\/\//i.test(url) ? url : defaultUrlTransform(url));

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
