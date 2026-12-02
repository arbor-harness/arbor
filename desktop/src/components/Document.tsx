// A Markdown file an agent wrote or pointed at, shown formatted over whatever was being read.

import { ArrowLeft, RefreshCw } from 'lucide-react';
import { useEffect, useState } from 'react';
import { folderOf, nameOf } from '../markdown';
import { useStore } from '../store';
import type { DocumentFile } from '../types';
import { Modal } from './Dialogs';
import { Prose } from './Prose';
import { Button, Spinner } from './ui';

type Loaded = { status: 'loading' } | { status: 'shown'; file: DocumentFile } | { status: 'failed'; reason: string };

export function DocumentViewer() {
  const documents = useStore((s) => s.documents);
  const close = useStore((s) => s.closeDocuments);
  const back = useStore((s) => s.backDocument);
  const backend = useStore((s) => s.backend);
  const wanted = documents[documents.length - 1];
  const [loaded, setLoaded] = useState<Loaded>({ status: 'loading' });
  const [source, setSource] = useState(false);
  const folder = wanted?.folder;
  const path = wanted?.path;

  // Counted up to read the same file again.
  const [reloads, setReloads] = useState(0);

  // Another file starts from nothing; reading the same one again keeps it on screen meanwhile.
  useEffect(() => {
    setLoaded({ status: 'loading' });
    setSource(false);
  }, [folder, path]);
  useEffect(() => {
    if (!backend || folder === undefined || path === undefined) return;
    let current = true;
    backend
      .readDocument(folder, path)
      .then((file) => current && setLoaded({ status: 'shown', file }))
      .catch((error: unknown) => current && setLoaded({ status: 'failed', reason: typeof error === 'string' ? error : error instanceof Error ? error.message : String(error) }));
    return () => {
      current = false;
    };
  }, [backend, folder, path, reloads]);

  if (!wanted) return null;
  const shownPath = loaded.status === 'shown' ? loaded.file.path : wanted.path;
  return (
    <Modal
      title={nameOf(wanted.path)}
      onClose={close}
      className="modal-document"
      footer={
        <>
          <span className="document-path mono" title={shownPath}>
            {shownPath}
          </span>
          {documents.length > 1 && (
            <Button icon={<ArrowLeft size={13} />} onClick={back}>
              Back
            </Button>
          )}
          <Button onClick={() => setSource(!source)}>{source ? 'Show formatted' : 'Show as written'}</Button>
          <Button icon={<RefreshCw size={13} />} onClick={() => setReloads(reloads + 1)} title="Read the file again">
            Reload
          </Button>
          <Button variant="primary" onClick={close}>
            Close
          </Button>
        </>
      }
    >
      {loaded.status === 'loading' && (
        <p className="document-wait">
          <Spinner size={12} /> Reading…
        </p>
      )}
      {loaded.status === 'failed' && <p className="document-wait">{loaded.reason}</p>}
      {loaded.status === 'shown' &&
        (loaded.file.text.trim() === '' ? (
          <p className="document-wait">This file is empty.</p>
        ) : source ? (
          <pre className="document-source">{loaded.file.text}</pre>
        ) : (
          <Prose className="prose-document" text={withoutFrontMatter(loaded.file.text)} folder={folderOf(loaded.file.path)} />
        ))}
    </Modal>
  );
}

/** The `---` block of settings some Markdown files open with is for programs, not for reading. */
function withoutFrontMatter(text: string): string {
  const match = /^---\r?\n[\s\S]*?\r?\n---\r?\n/.exec(text);
  return match ? text.slice(match[0].length) : text;
}
