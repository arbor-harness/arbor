// Dictation as the interface sees it: which field is being talked into, what the engine is
// doing, and putting the words where the caret was. The recording and the speech model live on
// the Rust side (`arbor-voice`); this only asks and listens.

import { create } from 'zustand';
import { type Backend, onThisMachine } from './api';
import { useStore } from './store';
import type { VoiceCommand, VoiceStatus, VoiceUpdate } from './types';

interface DictationState {
  /** `null` until the engine has answered. */
  status: VoiceStatus | null;
  /** The field being talked into, from pressing its microphone until the words arrive. */
  field: string | null;
  /** While recording: how loud it is, 0 to 1, and for how long it has run. */
  level: number;
  elapsedMs: number;
  /**
   * While recording, and until the words arrive: what has been made out so far. The field
   * shows it where the words will go, and rewrites it as more is said.
   */
  partial: string;
  /** A field whose microphone was pressed before there was a speech model to use. */
  waiting: string | null;
  setupOpen: boolean;
  settingsOpen: boolean;

  boot(backend: Backend): void;
  send(command: VoiceCommand): void;
  /** Start talking into `field`, or finish if it is the one being talked into. */
  toggle(field: string): void;
  cancel(): void;
  closeSetup(): void;
  setSettingsOpen(open: boolean): void;
}

/** How each field on screen takes dictated words, by the field's id. */
const fields = new Map<string, (spoken: string) => void>();
/**
 * Fields that left the screen with their words still on the way. What they left behind in
 * `fields` takes the words when they arrive, and is taken away with them.
 */
const away = new Set<string>();
/** Whether the recording has been asked to finish, so that its words are on their way. */
let finishing = false;
let backend: Backend | null = null;

/** What is waiting for the words being said to be in their field, told whether they got there. */
const awaiting = new Set<(said: boolean) => void>();
function settle(said: boolean): void {
  const waiting = [...awaiting];
  awaiting.clear();
  for (const then of waiting) then(said);
}

/** What is being said is over: its words are in their field (`said`), or never will be. */
function over(said: boolean): void {
  for (const id of away) fields.delete(id);
  away.clear();
  finishing = false;
  useDictation.setState({ field: null, ...QUIET });
  settle(said);
}

/**
 * Finish what is being said, and call `then` once its words are in the field: `then(true)`, or
 * `then(false)` if they never get there, because the recording was thrown away or could not be
 * made out. Returns `false`, without calling `then`, when there is nothing to wait for.
 */
export function whenSaid(then: (said: boolean) => void): boolean {
  const { field, status, send, cancel } = useDictation.getState();
  if (!field) return false;
  if (status?.phase !== 'recording' && status?.phase !== 'transcribing') {
    // The microphone is still starting: nothing has been said yet.
    cancel();
    return false;
  }
  awaiting.add(then);
  if (status.phase === 'recording') {
    finishing = true;
    send({ type: 'finish' });
  }
  return true;
}

/**
 * Make a field able to receive dictation. Returns how to take it away again.
 *
 * A field taken away while its words are being written out is asked, through `leave`, for
 * something to take them in its place, so that going elsewhere does not cost what was said.
 */
export function registerField(id: string, insert: (spoken: string) => void, leave?: () => ((spoken: string) => void) | null): () => void {
  fields.set(id, insert);
  return () => {
    if (fields.get(id) === insert) fields.delete(id);
    if (useDictation.getState().field !== id) return;
    const later = finishing ? leave?.() : null;
    if (later) {
      fields.set(id, later);
      away.add(id);
    }
    // A field that goes away mid-sentence, with nothing to take its words, takes its recording with it.
    else useDictation.getState().cancel();
  };
}

/** The model dictation would use right now, if there is one. */
export function chosenModel(status: VoiceStatus | null) {
  return status?.models?.find((model) => model.id === status.model);
}

/** Why dictation cannot be used at all, or `null` if it can. */
/**
 * Whether dictation is this screen's to offer. It records at the computer Arbor runs on, so a
 * phone that has Arbor open has no use for the button: its keyboard has a microphone of its own.
 */
export const DICTATION_HERE = '__TAURI_INTERNALS__' in window || onThisMachine();

export function dictationProblem(status: VoiceStatus | null): string | null {
  if (!status) return 'Dictation is still starting.';
  if (status.unavailable) return status.unavailable;
  return null;
}

/** Words likely to be said, so that the project's own names come out spelled right. */
function hints(): string[] {
  const names = new Set<string>();
  for (const card of useStore.getState().cards) {
    names.add(card.title);
    for (const worker of card.team.workers) names.add(worker.name);
  }
  return [...names].filter((name) => name.trim() !== '').slice(0, 40);
}

/** Nothing heard: how a recording begins, and what is left of one when it is over. */
const QUIET = { level: 0, elapsedMs: 0, partial: '' };

export const useDictation = create<DictationState>()((set, get) => ({
  status: null,
  field: null,
  level: 0,
  elapsedMs: 0,
  partial: '',
  waiting: null,
  setupOpen: false,
  settingsOpen: false,

  boot(connected) {
    backend = connected;
    connected.subscribeVoice((update) => heard(update));
    connected
      .voiceStatus()
      .then((status) => set({ status }))
      .catch(() => set({ status: { phase: 'idle', models: [], model: '', download: null, microphones: [], microphone: null, unavailable: 'Dictation could not be reached.' } }));
  },

  send(command) {
    backend?.voice(command).catch((error: unknown) => useStore.getState().toast('error', error instanceof Error ? error.message : String(error)));
  },

  toggle(field) {
    if (!DICTATION_HERE) return;
    const { status, field: current } = get();
    const problem = dictationProblem(status);
    if (problem || !status) return useStore.getState().toast('warn', problem ?? 'Dictation is not ready.');
    if (status.phase === 'recording' && current === field) {
      finishing = true;
      return get().send({ type: 'finish' });
    }
    if (status.phase !== 'idle') return;
    if (!chosenModel(status)?.installed) return set({ waiting: field, setupOpen: true });
    set({ field, ...QUIET });
    get().send({ type: 'start', hints: hints() });
  },

  cancel() {
    if (get().field) get().send({ type: 'cancel' });
    over(false);
  },

  closeSetup: () => set({ setupOpen: false, waiting: null }),
  setSettingsOpen: (open) => set({ settingsOpen: open }),
}));

function heard(update: VoiceUpdate): void {
  const state = useDictation.getState();
  switch (update.type) {
    case 'status': {
      const status = update.status;
      useDictation.setState({ status });
      // The model that was being waited for has arrived: start what was asked for.
      if (state.waiting && state.setupOpen && status.phase === 'idle' && !status.download && chosenModel(status)?.installed) {
        const field = state.waiting;
        useDictation.setState({ waiting: null, setupOpen: false });
        if (fields.has(field)) useDictation.getState().toggle(field);
      }
      break;
    }
    case 'level':
      useDictation.setState({ level: update.level, elapsedMs: update.elapsed_ms });
      break;
    case 'partial':
      // One that arrives after the recording was thrown away belongs to nothing.
      if (state.field) useDictation.setState({ partial: update.text });
      break;
    case 'heard':
      if (state.field) fields.get(state.field)?.(update.text);
      over(state.field !== null);
      break;
    case 'problem':
      useStore.getState().toast('warn', update.text);
      over(false);
      break;
  }
}

/**
 * `spoken` put into `value` where the selection `start`..`end` was, with a space either side
 * where one is needed. Returns the new text and where the caret belongs after it.
 */
export function insertSpoken(value: string, spoken: string, start: number, end: number): { value: string; caret: number } {
  const before = value.slice(0, start);
  const after = value.slice(end);
  const words = spoken.trim();
  if (!words) return { value, caret: start };
  const lead = before !== '' && !/\s$/.test(before) && !/^[.,;:!?)]/.test(words) ? ' ' : '';
  const trail = after !== '' && !/^[\s.,;:!?)]/.test(after) ? ' ' : '';
  const inserted = lead + words + trail;
  return { value: before + inserted + after, caret: before.length + inserted.length };
}

/** 12_400_000 as "12 MB". */
export function megabytes(bytes: number): string {
  return `${Math.round(bytes / 1e6)} MB`;
}
