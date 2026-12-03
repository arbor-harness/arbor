// Images put in with a prompt: a screenshot of what is wrong, a drawing of what is wanted.
// Each is made ready here (small enough, and of a kind every provider takes), handed to the
// Rust side to keep, and from then on is known by the name it was kept under.

import { useEffect, useState } from 'react';
import { useStore } from './store';
import type { Image } from './types';

/** The most images that go with one message or one brief. */
export const MOST = 12;

/** The kinds every provider takes as they are. */
const TAKEN = ['image/png', 'image/jpeg', 'image/gif', 'image/webp'];
/** The largest file sent as it is, in bytes. Arbor keeps nothing over 5 MB. */
const LARGEST = 4_500_000;
/** The longest side sent, in pixels. A model looks at less than this anyway. */
const LONGEST = 2400;

/** What kept images look like, by the name each is kept under: asked for once. */
const shown = new Map<string, Promise<string>>();

/** The image files among what was pasted or dropped. */
export function imagesIn(data: DataTransfer | null): File[] {
  if (!data) return [];
  const files = [...data.files].filter((file) => file.type.startsWith('image/'));
  if (files.length > 0) return files;
  // A screenshot on the clipboard is an item, not always a file.
  return [...data.items]
    .filter((item) => item.kind === 'file' && item.type.startsWith('image/'))
    .map((item) => item.getAsFile())
    .filter((file): file is File => file !== null);
}

/** Whether what is being dragged over has files in it. */
export function carriesFiles(data: DataTransfer | null): boolean {
  return !!data && [...data.types].includes('Files');
}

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
    throw new Error(`${name} is not an image that can be shown to agents.`);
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
      const address = await asDataUrl(await ready(file));
      const image = await backend.keepImage(file.name, address.slice(address.indexOf(',') + 1));
      // It is already here: no need to ask for it back to show it.
      if (!shown.has(image.id)) shown.set(image.id, Promise.resolve(address));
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
