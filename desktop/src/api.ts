// How the interface reaches the Rust side. In the desktop app that is Tauri's own channel; in a
// browser tab (the `arbor-server` binary) it is a WebSocket. Both carry the same messages.

import type { ChangeScope, Changes, Command, DocumentFile, Image, Snapshot, Update, VoiceCommand, VoiceStatus, VoiceUpdate } from './types';

export interface Backend {
  kind: 'desktop' | 'browser';
  snapshot(): Promise<Snapshot>;
  command(command: Command): Promise<void>;
  /**
   * Calls `onUpdate` for every change, and `onResync` when changes were missed and a fresh
   * snapshot is needed. Returns a function that stops listening.
   */
  subscribe(onUpdate: (update: Update) => void, onResync: () => void): () => void;
  /** A Markdown file, to show formatted. A relative `path` is relative to `folder`. */
  readDocument(folder: string, path: string): Promise<DocumentFile>;
  /** What changed in the git repository `folder` is in. */
  readChanges(folder: string, scope: ChangeScope): Promise<Changes>;
  /** Keep an image, given in base64 with what its file was called, to send with a prompt. */
  keepImage(name: string, data: string): Promise<Image>;
  /** A kept image, as a `data:` address that can be shown. */
  readImage(image: string): Promise<string>;
  /** The system's folder picker, where there is one. */
  pickFolder?(): Promise<string | null>;
  /** Dictation: what it is doing, asking something of it, and hearing what it reports. */
  voiceStatus(): Promise<VoiceStatus>;
  voice(command: VoiceCommand): Promise<void>;
  subscribeVoice(onUpdate: (update: VoiceUpdate) => void): () => void;
}

export function connect(): Promise<Backend> {
  return '__TAURI_INTERNALS__' in window ? desktop() : browser();
}

async function desktop(): Promise<Backend> {
  const { invoke } = await import('@tauri-apps/api/core');
  const { listen } = await import('@tauri-apps/api/event');
  const { open } = await import('@tauri-apps/plugin-dialog');
  return {
    kind: 'desktop',
    snapshot: () => invoke<Snapshot>('snapshot'),
    command: (command) => invoke('command', { command }),
    readDocument: (folder, path) => invoke<DocumentFile>('read_document', { folder, path }),
    readChanges: (folder, scope) => invoke<Changes>('read_changes', { folder, scope }),
    keepImage: (name, data) => invoke<Image>('keep_image', { name, data }),
    readImage: (image) => invoke<string>('read_image', { image }),
    subscribe(onUpdate, onResync) {
      const stops = [
        listen<Update>('arbor://update', (event) => onUpdate(event.payload)),
        listen('arbor://resync', () => onResync()),
      ];
      return () => stops.forEach((stop) => void stop.then((unlisten) => unlisten()));
    },
    async pickFolder() {
      const picked = await open({ directory: true, multiple: false, title: 'Choose a folder' });
      return typeof picked === 'string' ? picked : null;
    },
    voiceStatus: () => invoke<VoiceStatus>('voice_status'),
    voice: (command) => invoke('voice', { command }),
    subscribeVoice(onUpdate) {
      const stop = listen<VoiceUpdate>('arbor://voice', (event) => onUpdate(event.payload));
      return () => void stop.then((unlisten) => unlisten());
    },
  };
}

/** The access token from the link `arbor-server` prints, kept for reloads of this tab. */
function accessToken(): string {
  const fromLink = new URLSearchParams(location.hash.slice(1)).get('token');
  if (fromLink) {
    sessionStorage.setItem('arbor-token', fromLink);
    history.replaceState(null, '', location.pathname);
    return fromLink;
  }
  return sessionStorage.getItem('arbor-token') ?? '';
}

function browser(): Promise<Backend> {
  const host = (import.meta.env.VITE_ARBOR_SERVER as string | undefined) ?? location.host;
  const url = `ws://${host}/ws?token=${encodeURIComponent(accessToken())}`;

  type Pending = { resolve: (value: unknown) => void; reject: (reason: Error) => void };
  const pending = new Map<number, Pending>();
  const listeners = new Set<{ onUpdate: (u: Update) => void; onResync: () => void }>();
  const voiceListeners = new Set<(update: VoiceUpdate) => void>();
  let socket: WebSocket;
  let nextId = 1;
  let opened: Promise<void>;
  let everOpened = false;

  const open = () => {
    opened = new Promise((resolve, reject) => {
      socket = new WebSocket(url);
      socket.onopen = () => {
        // Whatever happened while disconnected was missed.
        if (everOpened) listeners.forEach((l) => l.onResync());
        everOpened = true;
        resolve();
      };
      socket.onmessage = (message) => {
        const data = JSON.parse(message.data as string);
        if (data.update) listeners.forEach((l) => l.onUpdate(data.update as Update));
        else if (data.voice) voiceListeners.forEach((heard) => heard(data.voice as VoiceUpdate));
        else if (data.resync) listeners.forEach((l) => l.onResync());
        else if (pending.has(data.id)) {
          const { resolve, reject } = pending.get(data.id)!;
          pending.delete(data.id);
          if (data.error) reject(new Error(data.error));
          else resolve(data.result);
        }
      };
      socket.onclose = () => {
        pending.forEach(({ reject }) => reject(new Error('The connection to Arbor was lost.')));
        pending.clear();
        if (everOpened) setTimeout(open, 1000);
        else reject(new Error('Could not connect to Arbor. Open the link it printed, with its token.'));
      };
    });
    // A failed reconnect is retried by `onclose`; nothing awaits this copy of the promise.
    opened.catch(() => {});
  };
  open();

  const call = async <T>(method: string, params: object = {}): Promise<T> => {
    await opened;
    const id = nextId++;
    return new Promise<T>((resolve, reject) => {
      pending.set(id, { resolve: resolve as (value: unknown) => void, reject });
      socket.send(JSON.stringify({ id, method, ...params }));
    });
  };

  const backend: Backend = {
    kind: 'browser',
    snapshot: () => call<Snapshot>('snapshot'),
    command: (command) => call<void>('command', { command }),
    readDocument: (folder, path) => call<DocumentFile>('read_document', { folder, path }),
    readChanges: (folder, scope) => call<Changes>('read_changes', { folder, scope }),
    keepImage: (name, data) => call<Image>('keep_image', { name, data }),
    readImage: (image) => call<string>('read_image', { image }),
    subscribe(onUpdate, onResync) {
      const listener = { onUpdate, onResync };
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    voiceStatus: () => call<VoiceStatus>('voice_status'),
    voice: (command) => call<void>('voice', { command }),
    subscribeVoice(onUpdate) {
      voiceListeners.add(onUpdate);
      return () => voiceListeners.delete(onUpdate);
    },
  };
  return opened!.then(() => backend);
}

/** Open a web link in the person's browser, never inside the app's own window. */
export function openExternal(url: string): void {
  if (!/^https?:\/\//i.test(url)) return;
  if ('__TAURI_INTERNALS__' in window) {
    void import('@tauri-apps/plugin-opener').then(({ openUrl }) => openUrl(url)).catch(() => {});
  } else {
    window.open(url, '_blank', 'noopener,noreferrer');
  }
}
