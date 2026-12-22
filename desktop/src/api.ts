// How the interface reaches the Rust side. In the desktop app that is Tauri's own channel; in a
// browser tab (the `arbor-server` binary) it is a WebSocket. Both carry the same messages.

import type { ChangeScope, Changes, Command, DocumentFile, FeatureSpend, Image, Snapshot, StoryLine, Update, VoiceCommand, VoiceStatus, VoiceUpdate } from './types';

/** Whether a phone may reach Arbor over the home network, and how it does. */
export interface PhoneStatus {
  on: boolean;
  /** What this computer is called on the phone, where there are several to choose from. */
  name: string;
  /** The address to open on the phone, token included. */
  link: string | null;
  /** That address as a code to scan: an SVG picture. */
  code: string | null;
  /** How many phones are connected right now. */
  connected: number;
  problem: string | null;
}

/** The computer this page is from, and the others on the network a phone can switch to. */
export interface Computers {
  name: string;
  others: { name: string; address: string }[];
}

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
  /** A picture an agent made, as an address to show. A relative `path` is relative to `folder`. */
  readPicture(folder: string, path: string): Promise<string>;
  /** What changed in the git repository `folder` is in. */
  readChanges(folder: string, scope: ChangeScope): Promise<Changes>;
  /** Keep a file, an image or any other, given in base64 with what it was called, to send with a prompt. */
  keepImage(name: string, data: string): Promise<Image>;
  /** A kept image (not any other kind of file), as a `data:` address that can be shown. */
  readImage(image: string): Promise<string>;
  /** A feature's conversation as a story: who said what, the reports, the notes. */
  readStory(card: number): Promise<StoryLine[]>;
  /** What a feature's agents used, by agent and by model; every feature's with no card. */
  readSpend(card: number | null): Promise<FeatureSpend[]>;
  /**
   * Files from outside the window, which the desktop's window is not always handed itself:
   * the file at a path (an image or any other), the image on the clipboard (empty if there is none), the paths
   * of the files copied to the clipboard, and being told of files dropped on the window, with
   * where in it they were dropped.
   */
  outside?: {
    imageFile(path: string): Promise<ArrayBuffer>;
    clipboardImage(): Promise<ArrayBuffer>;
    clipboardFiles(): Promise<string[]>;
    onDrop(dropped: (paths: string[], x: number, y: number) => void): void;
  };
  /** The system's folder picker, where there is one. */
  pickFolder?(): Promise<string | null>;
  /** Dictation: what it is doing, asking something of it, and hearing what it reports. */
  voiceStatus(): Promise<VoiceStatus>;
  voice(command: VoiceCommand): Promise<void>;
  subscribeVoice(onUpdate: (update: VoiceUpdate) => void): () => void;
  /** Letting a phone in, which only the app on the computer itself can do. */
  phone?: { status(): Promise<PhoneStatus>; set(on: boolean): Promise<PhoneStatus>; renew(): Promise<PhoneStatus> };
  /** Which computers there are to switch between, where the page came over the network. */
  computers?(): Promise<Computers>;
  /** Told whenever the connection to Arbor is lost or found again, where it can be lost. */
  subscribeConnection?(onChange: (connected: boolean) => void): () => void;
}

export function connect(): Promise<Backend> {
  return '__TAURI_INTERNALS__' in window ? desktop() : browser();
}

async function desktop(): Promise<Backend> {
  const { invoke } = await import('@tauri-apps/api/core');
  const { listen } = await import('@tauri-apps/api/event');
  const { getCurrentWebview } = await import('@tauri-apps/api/webview');
  const { open } = await import('@tauri-apps/plugin-dialog');
  return {
    kind: 'desktop',
    snapshot: () => invoke<Snapshot>('snapshot'),
    command: (command) => invoke('command', { command }),
    readDocument: (folder, path) => invoke<DocumentFile>('read_document', { folder, path }),
    readPicture: (folder, path) => invoke<string>('read_picture', { folder, path }),
    readChanges: (folder, scope) => invoke<Changes>('read_changes', { folder, scope }),
    keepImage: (name, data) => invoke<Image>('keep_image', { name, data }),
    readImage: (image) => invoke<string>('read_image', { image }),
    readStory: (card) => invoke<StoryLine[]>('read_story', { card }),
    readSpend: (card) => invoke<FeatureSpend[]>('read_spend', { card }),
    outside: {
      imageFile: (path) => invoke<ArrayBuffer>('read_image_file', { path }),
      clipboardImage: () => invoke<ArrayBuffer>('clipboard_image'),
      clipboardFiles: () => invoke<string[]>('clipboard_files'),
      onDrop: (dropped) => {
        // Only where the window takes drops itself, which is on Linux (tauri.linux.conf.json).
        void getCurrentWebview().onDragDropEvent(({ payload }) => {
          if (payload.type === 'drop') dropped(payload.paths, payload.position.x, payload.position.y);
        });
      },
    },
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
    phone: {
      status: () => invoke<PhoneStatus>('phone_status'),
      set: (on) => invoke<PhoneStatus>('phone_set', { on }),
      renew: () => invoke<PhoneStatus>('phone_renew'),
    },
  };
}

/** Whether this page was opened on the machine Arbor runs on, rather than on a phone. */
export function onThisMachine(): boolean {
  return ['127.0.0.1', 'localhost', '[::1]'].includes(location.hostname);
}

/**
 * The access token from the link Arbor gave. On the machine itself it is kept for reloads of
 * this tab and taken out of the address. On a phone it is kept for good and stays in the
 * address, so that a bookmark or a home screen icon made from the page still opens it.
 */
function accessToken(): string {
  const fromLink = new URLSearchParams(location.hash.slice(1)).get('token');
  const kept = onThisMachine() ? sessionStorage : localStorage;
  try {
    if (fromLink) {
      kept.setItem('arbor-token', fromLink);
      if (onThisMachine()) history.replaceState(null, '', location.pathname);
      return fromLink;
    }
    return kept.getItem('arbor-token') ?? '';
  } catch {
    // A browser that keeps nothing (private browsing) still has the link it was opened with.
    return fromLink ?? '';
  }
}

/** The WebSocket address for `host`, matching the page's scheme so HTTPS pages use `wss:`. */
export function socketUrl(host: string, protocol: string, token: string): string {
  const scheme = protocol === 'https:' ? 'wss' : 'ws';
  return `${scheme}://${host}/ws?token=${encodeURIComponent(token)}`;
}

function browser(): Promise<Backend> {
  // A code scanned while this page is already open only changes the end of its address, which
  // loads nothing by itself: start over with the token it brought.
  window.addEventListener('hashchange', () => {
    if (new URLSearchParams(location.hash.slice(1)).get('token')) location.reload();
  });

  const host = (import.meta.env.VITE_ARBOR_SERVER as string | undefined) ?? location.host;
  const url = socketUrl(host, location.protocol, accessToken());

  type Pending = { resolve: (value: unknown) => void; reject: (reason: Error) => void };
  const pending = new Map<number, Pending>();
  const listeners = new Set<{ onUpdate: (u: Update) => void; onResync: () => void }>();
  const voiceListeners = new Set<(update: VoiceUpdate) => void>();
  const connectionListeners = new Set<(connected: boolean) => void>();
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
        connectionListeners.forEach((changed) => changed(true));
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
        if (everOpened) {
          connectionListeners.forEach((changed) => changed(false));
          setTimeout(open, 1000);
        } else if (onThisMachine()) reject(new Error('Could not connect to Arbor. Open the link it printed, with its token.'));
        else reject(new Error('This phone has not been let in to Arbor on this computer, or the code it scanned was replaced. On that computer, open Phone at the foot of Arbor’s sidebar and scan the code. The computer has to be on, with Arbor open, on the same Wi-Fi as this phone.'));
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
    readPicture: (folder, path) => call<string>('read_picture', { folder, path }),
    readChanges: (folder, scope) => call<Changes>('read_changes', { folder, scope }),
    keepImage: (name, data) => call<Image>('keep_image', { name, data }),
    readImage: (image) => call<string>('read_image', { image }),
    readStory: (card) => call<StoryLine[]>('read_story', { card }),
    readSpend: (card) => call<FeatureSpend[]>('read_spend', card === null ? {} : { card }),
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
    computers: () => call<Computers>('computers'),
    subscribeConnection(onChange) {
      connectionListeners.add(onChange);
      return () => connectionListeners.delete(onChange);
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

/**
 * Keep every link from taking the window over. A middle click is no `click`, so it passes
 * the links' own handlers, and the window would go to the page and leave Arbor behind.
 */
export function watchLinks(): void {
  for (const kind of ['click', 'auxclick'] as const) {
    window.addEventListener(kind, (event) => {
      if (event.defaultPrevented || !(event.target instanceof Element)) return;
      const link = event.target.closest('a[href]');
      if (!link || link.hasAttribute('download')) return;
      event.preventDefault();
      openExternal(link.getAttribute('href') ?? '');
    });
  }
}
