// Files put in with a prompt: a screenshot of what is wrong, a drawing of what is wanted, a log
// or a document. An image is made ready here (small enough, and of a kind every provider takes);
// any other file is sent as it is. Each is handed to the Rust side to keep, and from then on is
// known by the name it was kept under.

import { useEffect, useState } from 'react';
import { useStore } from './store';
import type { Image } from './types';

/** The most files, images and others together, that go with one message or one brief. */
export const MOST = 12;

/** The kinds every provider takes as they are. */
const TAKEN = ['image/png', 'image/jpeg', 'image/gif', 'image/webp'];
/** The largest file sent as it is, in bytes. Arbor keeps nothing over 5 MB. */
const LARGEST = 4_500_000;
/** The largest file that is not an image, in bytes. */
const LARGEST_FILE = 10 * 1024 * 1024;
/** The longest side sent, in pixels. A model looks at less than this anyway. */
const LONGEST = 2400;

/** What kept images look like, by the name each is kept under: asked for once. */
const shown = new Map<string, Promise<string>>();

/** The kinds of kept file that are images, by how the name each is kept under ends. */
const PICTURES = ['png', 'jpg', 'gif', 'webp'];

/** Whether the kept file is an image, which can be shown, and not some other kind of file. */
export function isImage(image: Image): boolean {
  return PICTURES.includes(image.id.slice(image.id.lastIndexOf('.') + 1).toLowerCase());
}

/** The files among what was pasted or dropped. */
export function filesIn(data: DataTransfer | null): File[] {
  if (!data) return [];
  const files = [...data.files];
  if (files.length > 0) return files;
  // A screenshot on the clipboard is an item, not always a file.
  return [...data.items].filter((item) => item.kind === 'file').map((item) => item.getAsFile()).filter((file): file is File => file !== null);
}

/** Whether what is being dragged over has files in it. */
export function carriesFiles(data: DataTransfer | null): boolean {
  return !!data && [...data.types].includes('Files');
}

/** The kinds of image file, by how their names end. Other files have no kind that matters. */
const ENDINGS: Record<string, string> = { png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', webp: 'image/webp', bmp: 'image/bmp', avif: 'image/avif' };

function kindOf(path: string): string | undefined {
  return ENDINGS[path.slice(path.lastIndexOf('.') + 1).toLowerCase()];
}

/**
 * The files `text` is the paths of, a line each, which is what a file manager gives as
 * the text of files copied in it. None unless that is all the text is.
 */
export function filePaths(text: string): string[] {
  const paths = text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  return paths.length > 0 && paths.every((path) => path.startsWith('/')) ? paths : [];
}

/** Whether files outside the window can be fetched for it, as the desktop's can. */
export function fetchesFiles(): boolean {
  return !!useStore.getState().backend?.outside;
}

/** Whether what is being dragged over may be files that have to be fetched by their paths. */
export function carriesPaths(data: DataTransfer | null): boolean {
  return !!data && fetchesFiles() && [...data.types].includes('text/uri-list');
}

/** The files at `paths`, fetched. */
export async function filesAt(paths: string[]): Promise<File[]> {
  const outside = useStore.getState().backend?.outside;
  if (!outside) return [];
  const files: File[] = [];
  for (const path of paths) {
    try {
      files.push(new File([await outside.imageFile(path)], path.slice(path.lastIndexOf('/') + 1), { type: kindOf(path) }));
    } catch (error) {
      // What went wrong is said in a sentence for the person.
      throw new Error(typeof error === 'string' ? error : `${path} could not be read.`);
    }
  }
  return files;
}

/**
 * What is on the clipboard, fetched: the files copied in a file manager if there are any,
 * and otherwise the picture that was copied or the screenshot that was taken.
 */
export async function filesPasted(): Promise<File[]> {
  const outside = useStore.getState().backend?.outside;
  if (!outside) return [];
  const paths = await outside.clipboardFiles();
  if (paths.length > 0) return filesAt(paths);
  const picture = await outside.clipboardImage();
  return picture.byteLength > 0 ? [new File([picture], 'Pasted image.png', { type: 'image/png' })] : [];
}

/** What a box that takes files is told when files are dropped on it, with their paths. */
export const DROPPED = 'arbor-files-dropped';

/**
 * Look after files dropped on the window. Dropped anywhere but on a box that takes files,
 * one must not take the window over: left alone, the window goes to the file and Arbor is
 * gone from it. And where the window is told of a drop rather than the page, the box it
 * was dropped on is told in turn.
 */
export function watchDrops(): void {
  for (const kind of ['dragover', 'drop'] as const) {
    window.addEventListener(kind, (event) => {
      const data = event.dataTransfer;
      if (event.defaultPrevented || !data) return;
      if (!carriesFiles(data) && ![...data.types].includes('text/uri-list')) return;
      event.preventDefault();
      if (kind === 'dragover') data.dropEffect = 'none';
    });
  }
  const told = (): boolean => {
    const outside = useStore.getState().backend?.outside;
    outside?.onDrop((paths, x, y) => {
      const box = document.elementFromPoint(x, y)?.closest('.prompt-box');
      if (box && paths.length > 0) box.dispatchEvent(new CustomEvent(DROPPED, { detail: paths }));
    });
    return !!outside;
  };
  // Once Arbor is connected to.
  if (!told()) {
    const stop = useStore.subscribe(() => {
      if (told()) stop();
    });
  }
}

/** An image the browser cannot make anything of, which is then sent as the file it is. */
class Undrawable extends Error {}

function asDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error ?? new Error('unreadable'));
    reader.readAsDataURL(blob);
  });
}

function encoded(canvas: HTMLCanvasElement, type: string, quality?: number): Promise<Blob | null> {
  return new Promise((resolve) => canvas.toBlob(resolve, type, quality));
}

/**
 * `file` as something that can be kept: itself if it is small enough and of a kind providers
 * take, and otherwise redrawn smaller, as a PNG, or as a JPEG if that is still too large.
 */
async function ready(file: File): Promise<Blob> {
  const name = file.name || 'The image';
  // A moving GIF redrawn would be its first frame.
  if (file.type === 'image/gif') {
    if (file.size > LARGEST) throw new Error(`${name} is too large: a GIF can be 4.5 MB at most.`);
    return file;
  }
  let picture: ImageBitmap;
  try {
    picture = await createImageBitmap(file);
  } catch {
    throw new Undrawable(`${name} is not an image that can be shown to agents.`);
  }
  try {
    const longest = Math.max(picture.width, picture.height);
    if (TAKEN.includes(file.type) && file.size <= LARGEST && longest <= LONGEST) return file;
    let scale = Math.min(1, LONGEST / longest);
    for (let attempt = 0; attempt < 6; attempt += 1, scale *= 0.75) {
      const canvas = document.createElement('canvas');
      canvas.width = Math.max(1, Math.round(picture.width * scale));
      canvas.height = Math.max(1, Math.round(picture.height * scale));
      canvas.getContext('2d')?.drawImage(picture, 0, 0, canvas.width, canvas.height);
      for (const [type, quality] of [['image/png', undefined], ['image/jpeg', 0.9]] as const) {
        const blob = await encoded(canvas, type, quality);
        if (blob && blob.size <= LARGEST) return blob;
      }
    }
    throw new Error(`${name} is too large to send, even made smaller.`);
  } finally {
    picture.close();
  }
}

/** `file` as it is, if it is not empty and not over the limit. */
function asIs(file: File): Blob {
  const name = file.name || 'The file';
  // A folder dropped from a browser comes as a file with nothing in it.
  if (file.size === 0) throw new Error(`${name} is empty, or is a folder, and cannot be attached.`);
  if (file.size > LARGEST_FILE) throw new Error(`${name} is too large: a file can be 10 MB at most.`);
  return file;
}

/**
 * Keep `files`, to be sent with a prompt. Says which could not be kept, and why, in sentences
 * for the person.
 */
export async function keepImages(files: File[]): Promise<{ kept: Image[]; problems: string[] }> {
  const backend = useStore.getState().backend;
  const kept: Image[] = [];
  const problems: string[] = [];
  for (const file of files) {
    try {
      if (!backend) throw new Error('Arbor is not connected.');
      let blob: Blob | null = null;
      // A picture is made ready; anything else, and a picture that cannot be drawn, goes as it is.
      if (file.type.startsWith('image/') && file.type !== 'image/svg+xml') {
        try {
          blob = await ready(file);
        } catch (error) {
          if (!(error instanceof Undrawable)) throw error;
        }
      }
      const address = await asDataUrl(blob ?? asIs(file));
      const image = await backend.keepImage(file.name, address.slice(address.indexOf(',') + 1));
      // It is already here: no need to ask for it back to show it.
      if (blob && isImage(image) && !shown.has(image.id)) shown.set(image.id, Promise.resolve(address));
      kept.push(image);
    } catch (error) {
      problems.push(error instanceof Error ? error.message : String(error));
    }
  }
  return { kept, problems };
}

/** `images` and `more` together: each once, and no more than go with one prompt. */
export function withImages(images: Image[], more: Image[]): Image[] {
  const all = [...images];
  for (const image of more) if (!all.some((has) => has.id === image.id)) all.push(image);
  return all.slice(0, MOST);
}

/** What the kept image `id` looks like, as an address to show: `null` until it is known, and `'gone'` if it is no longer kept. */
export function useShown(id: string): string | null {
  const backend = useStore((s) => s.backend);
  const [address, setAddress] = useState<string | null>(null);
  useEffect(() => {
    if (!backend) return;
    let current = true;
    let asked = shown.get(id);
    if (!asked) {
      asked = backend.readImage(id);
      shown.set(id, asked);
      // Not kept as a failure: it may be there when asked for again.
      asked.catch(() => shown.delete(id));
    }
    asked.then(
      (address) => current && setAddress(address),
      () => current && setAddress('gone'),
    );
    return () => {
      current = false;
    };
  }, [backend, id]);
  return address;
}
