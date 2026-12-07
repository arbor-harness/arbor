// Files that go with a prompt: the row of small images and file names beside what is typed or
// was said, the button that adds them, and the look at one image in full.

import { FileText, ImageOff, Paperclip, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { MOST, isImage, keepImages, useShown, withImages } from '../images';
import type { Image } from '../types';
import { Modal } from './Dialogs';
import { Spinner } from './ui';

/** A row of small images and file names. Pressing an image shows it in full; with `onRemove`, each can be taken out. */
export function Thumbnails({ images, onRemove, busy = false, className = '' }: { images: Image[]; onRemove?(image: Image): void; busy?: boolean; className?: string }) {
  const [looking, setLooking] = useState<Image | null>(null);
  if (images.length === 0 && !busy) return null;
  return (
    <div className={`thumbs ${className}`}>
      {images.map((image) =>
        !isImage(image) ? (
          <span className="thumb thumb-file" key={image.id}>
            <FileText size={15} className="thumb-file-icon" />
            <span className="thumb-file-name" title={image.name || 'File'}>
              {image.name || 'File'}
            </span>
            {onRemove && (
              <button type="button" className="thumb-remove" aria-label={`Remove ${image.name || 'the file'}`} title="Remove" onClick={() => onRemove(image)}>
                <X size={11} strokeWidth={2.6} />
              </button>
            )}
          </span>
        ) : (
        <span className="thumb" key={image.id}>
          <button type="button" className="thumb-look" title={image.name || 'Image'} aria-label={`Look at ${image.name || 'the image'}`} onClick={() => setLooking(image)}>
            <Picture image={image} />
          </button>
          {onRemove && (
            <button type="button" className="thumb-remove" aria-label={`Remove ${image.name || 'the image'}`} title="Remove" onClick={() => onRemove(image)}>
              <X size={11} strokeWidth={2.6} />
            </button>
          )}
        </span>
        ),
      )}
      {busy && (
        <span className="thumb thumb-busy" aria-label="Adding a file">
          <Spinner size={14} />
        </span>
      )}
      {looking && (
        <Modal wide className="image-view" title={looking.name || 'Image'} onClose={() => setLooking(null)} footer={null}>
          <Picture image={looking} />
        </Modal>
      )}
    </div>
  );
}

function Picture({ image }: { image: Image }) {
  const address = useShown(image.id);
  if (address === null) return <Spinner size={13} />;
  if (address === 'gone') {
    return (
      <span className="thumb-gone" title="This image is no longer kept">
        <ImageOff size={15} />
      </span>
    );
  }
  return <img src={address} alt={image.name || 'Attached image'} draggable={false} />;
}

/** The button that adds files. */
export function AttachButton({ onFiles, disabled }: { onFiles(files: File[]): void; disabled?: boolean }) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <>
      <input
        ref={input}
        type="file"
        multiple
        hidden
        onChange={(event) => {
          const files = [...(event.target.files ?? [])];
          // So that choosing the same file again is still a change.
          event.target.value = '';
          if (files.length > 0) onFiles(files);
        }}
      />
      <button
        type="button"
        className="mic attach"
        title="Attach files (or paste them, or drop them here)"
        aria-label="Attach files"
        disabled={disabled}
        // Keep the caret where it is.
        onMouseDown={(event) => event.preventDefault()}
        onClick={() => input.current?.click()}
      >
        <Paperclip size={15} />
      </button>
    </>
  );
}

/**
 * Adding files to the ones that go with a prompt. `add` keeps the files and hands back the
 * longer list through `onImages`; `busy` is true while any are on their way, and `problem`
 * says what could not be added.
 */
export function useAttaching(images: Image[], onImages: ((images: Image[]) => void) | undefined) {
  const latest = useRef({ images, onImages });
  latest.current = { images, onImages };
  const [under, setUnder] = useState(0);
  const [problem, setProblem] = useState<string | null>(null);
  const here = useRef(true);
  useEffect(() => {
    here.current = true;
    return () => {
      here.current = false;
    };
  }, []);
  /** Add `from`: files, or files still being fetched. Says whether there were any. */
  const add = async (from: File[] | Promise<File[]>): Promise<boolean> => {
    if (!latest.current.onImages) return false;
    setUnder((count) => count + 1);
    try {
      const files = await from;
      if (files.length === 0) return false;
      const room = MOST - latest.current.images.length;
      const over = `No more than ${MOST} files go with one prompt.`;
      if (room <= 0) {
        if (here.current) setProblem(over);
        return true;
      }
      if (here.current) setProblem(null);
      const { kept, problems } = await keepImages(files.slice(0, room));
      if (!here.current) return true;
      if (kept.length > 0) latest.current.onImages?.(withImages(latest.current.images, kept));
      if (files.length > room) problems.push(`${over} The rest were left out.`);
      setProblem(problems.join(' ') || null);
      return true;
    } catch (error) {
      if (here.current) setProblem(error instanceof Error ? error.message : String(error));
      return true;
    } finally {
      if (here.current) setUnder((count) => count - 1);
    }
  };
  return { add, busy: under > 0, problem, forget: () => setProblem(null) };
}
