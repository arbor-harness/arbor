// Talking instead of typing: the microphone on every prompt field, the dialog that fetches the
// speech model the first time, and the settings.

import { Check, Download, Mic, RefreshCw, Square } from 'lucide-react';
import { type ReactNode, type Ref, type TextareaHTMLAttributes, useCallback, useEffect, useRef, useState } from 'react';
import { DICTATION_HERE, chosenModel, dictationProblem, insertSpoken, megabytes, registerField, useDictation, whenSaid } from '../dictation';
import { DROPPED, carriesFiles, carriesPaths, fetchesImages, imagePaths, imagesAt, imagesIn, imagesPasted } from '../images';
import type { Image, VoiceModel } from '../types';
import { AttachButton, Thumbnails, useAttaching } from './Images';
import { Modal } from './Dialogs';
import { Button, Spinner } from './ui';

const SHORTCUT = /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘⇧D' : 'Ctrl+Shift+D';

interface SpeechAreaProps extends Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, 'value' | 'onChange'> {
  value: string;
  /** Called with the whole new text, whether it was typed or spoken. */
  onValue(value: string): void;
  /**
   * Called instead of `onValue` when the words arrive after the field has left the screen, as
   * when another feature was opened while they were being written out: with the text the field
   * had before it was talked into, the words, and that text with the words in. Without it,
   * `onValue` is called with that text, which keeps the words wherever `onValue` still writes
   * to something once its field is gone. See `useKept`.
   */
  onSaidAway?(said: { before: string; spoken: string; value: string }): void;
  ref?: Ref<HTMLTextAreaElement>;
  /** Shown beside the microphone, such as a send button. */
  children?: ReactNode;
  /** The images that go with the text. Given with `onImages`, the box takes images too. */
  images?: Image[];
  /** Called with the whole new list when an image is added or taken out. */
  onImages?(images: Image[]): void;
  /** Called as images start and finish being added: until they have, they cannot be sent. */
  onAttaching?(busy: boolean): void;
}

/** Numbers the fields. Not `useId`, which gives a field the id of the one it took the place of. */
let made = 0;

/**
 * A text area you can talk into: a microphone sits in its corner, and while it is being talked
 * into, the words made out so far are written into it where the caret was, and rewritten as
 * more is said.
 *
 * Given `onImages`, it takes images as well: from a button beside the microphone, pasted into
 * the text, or dropped onto it. They are shown above the text, small.
 */
export function SpeechArea({ value, onValue, onSaidAway, ref, children, className = '', onKeyDown, onPaste, placeholder, readOnly, images, onImages, onAttaching, ...rest }: SpeechAreaProps) {
  const attached = images ?? [];
  const attaching = useAttaching(attached, onImages);
  const tellAttaching = useRef(onAttaching);
  tellAttaching.current = onAttaching;
  useEffect(() => tellAttaching.current?.(attaching.busy), [attaching.busy]);
  // Something with files in it is being held over the box.
  const [dropping, setDropping] = useState(false);
  const [id] = useState(() => `speech-${++made}`);
  const box = useRef<HTMLTextAreaElement | null>(null);
  const latest = useRef({ value, onValue, onSaidAway });
  latest.current = { value, onValue, onSaidAway };
  const active = useDictation((s) => s.field === id);
  const partial = useDictation((s) => (s.field === id ? s.partial : ''));
  /**
   * While being talked into: the text as it was before, where in it the words go, and the text
   * as it was last written with the words in.
   */
  const talk = useRef<{ before: string; start: number; end: number; shown: string } | null>(null);

  /** Write `words` in as what has been said, in place of whatever was written as said before. */
  const say = useRef((words: string): number => {
    const element = box.current;
    const text = latest.current.value;
    let now = talk.current;
    // Text changed by something else, such as being sent, is no longer the text it began in.
    if (now && now.shown !== text) now = talk.current = { before: text, start: text.length, end: text.length, shown: text };
    if (!now) {
      // Where the caret was; at the end if the field was never clicked into.
      const focused = element && document.activeElement === element;
      now = talk.current = { before: text, start: focused ? element.selectionStart : text.length, end: focused ? element.selectionEnd : text.length, shown: text };
    }
    const next = insertSpoken(now.before, words, now.start, now.end);
    now.shown = next.value;
    if (next.value !== text) latest.current.onValue(next.value);
    // After React has put the new text in, keep the newest words in view.
    requestAnimationFrame(() => {
      if (!element) return;
      if (document.activeElement === element) element.setSelectionRange(next.caret, next.caret);
      if (next.caret === next.value.length) element.scrollTop = element.scrollHeight;
    });
    return next.caret;
  }).current;

  useEffect(
    () =>
      registerField(
        id,
        (spoken) => {
          const caret = say(spoken);
          talk.current = null;
          // Leave the caret after what was said.
          requestAnimationFrame(() => {
            box.current?.focus();
            box.current?.setSelectionRange(caret, caret);
          });
        },
        () => {
          // Leaving the screen with the words still to come: they go where they would have.
          const left = talk.current;
          if (!left) return null;
          const { before, start, end } = left;
          return (spoken) => {
            const { onSaidAway, onValue } = latest.current;
            const value = insertSpoken(before, spoken, start, end).value;
            if (onSaidAway) onSaidAway({ before, spoken, value });
            else onValue(value);
          };
        },
      ),
    [id, say],
  );

  useEffect(() => {
    if (!active) return;
    say('');
    return () => {
      // Over without the finished words arriving: it was thrown away, so the text goes back to
      // what it was.
      const left = talk.current;
      talk.current = null;
      if (left && left.shown !== left.before && latest.current.value === left.shown) latest.current.onValue(left.before);
    };
  }, [active, say]);

  useEffect(() => {
    if (active && talk.current) say(partial);
  }, [active, partial, say]);

  // Held over and dropped on the whole of the box, the images already in it included.
  const drops = {
    onDragOver: (event) => {
      if (!onImages || !(carriesFiles(event.dataTransfer) || carriesPaths(event.dataTransfer))) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = 'copy';
      setDropping(true);
    },
    onDragLeave: (event) => {
      if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDropping(false);
    },
    onDrop: (event) => {
      setDropping(false);
      if (!onImages || !carriesFiles(event.dataTransfer)) return;
      // Never let a dropped file take the window over, image or not.
      event.preventDefault();
      void attaching.add(imagesIn(event.dataTransfer));
    },
  } satisfies React.HTMLAttributes<HTMLDivElement>;

  // On Linux the page is not handed dropped files: the window is told where they are, and
  // tells the box they were dropped on.
  const whole = useRef<HTMLDivElement | null>(null);
  const add = useRef(attaching.add);
  add.current = attaching.add;
  useEffect(() => {
    const element = whole.current;
    if (!element) return;
    const dropped = (event: Event) => {
      setDropping(false);
      void add.current(imagesAt((event as CustomEvent<string[]>).detail));
    };
    element.addEventListener(DROPPED, dropped);
    return () => element.removeEventListener(DROPPED, dropped);
  }, []);

  const area = (
    <div
      className={`speech ${className} ${onImages ? 'has-attach' : ''} ${dropping ? 'is-dropping' : ''}`}
      {...(onImages ? {} : drops)}
    >
      <textarea
        {...rest}
        ref={(element) => {
          box.current = element;
          if (typeof ref === 'function') ref(element);
          else if (ref) ref.current = element;
        }}
        value={value}
        // Typing would be lost to the next rewrite of what is being said.
        readOnly={readOnly || active}
        placeholder={active ? 'Listening…' : placeholder}
        onChange={(event) => onValue(event.target.value)}
        onPaste={(event) => {
          // An image on its own is taken as one. Copied along with text, as from a document,
          // the text is what was meant.
          const files = onImages && !event.clipboardData.types.includes('text/plain') ? imagesIn(event.clipboardData) : [];
          if (files.length > 0) {
            event.preventDefault();
            void attaching.add(files);
            return;
          }
          // The window on Linux is not handed a pasted image: a screenshot comes as nothing
          // at all, and files copied in a file manager as their paths. Either is looked for
          // on the clipboard itself, and paths that were only ever text are put in as text.
          const text = event.clipboardData.getData('text/plain');
          if (onImages && fetchesImages() && (!text || imagePaths(text).length > 0)) {
            event.preventDefault();
            const into = event.currentTarget;
            void attaching.add(imagesPasted()).then((any) => {
              if (any || !text || document.activeElement !== into) return;
              // As a paste would have: over what is selected, and undone the same way.
              document.execCommand('insertText', false, text);
            });
            return;
          }
          onPaste?.(event);
        }}
        onKeyDown={(event) => {
          if ((event.ctrlKey || event.metaKey) && event.shiftKey && event.key.toLowerCase() === 'd') {
            event.preventDefault();
            useDictation.getState().toggle(id);
            return;
          }
          onKeyDown?.(event);
        }}
      />
      <div className="speech-tools">
        {onImages && <AttachButton onFiles={(files) => void attaching.add(files)} />}
        {DICTATION_HERE && <MicButton field={id} />}
        {children}
      </div>
    </div>
  );
  if (!onImages) return area;
  return (
    <div className="prompt-box" ref={whole} {...drops}>
      <Thumbnails images={attached} busy={attaching.busy} onRemove={(image) => onImages(attached.filter((other) => other.id !== image.id))} />
      {area}
      {attaching.problem && (
        <p className="attach-problem" role="alert">
          {attaching.problem}
        </p>
      )}
    </div>
  );
}

/**
 * State that outlives its form. Like `useState`, with the value as it stands now in `now`:
 * set after the form has left the screen, as by words that arrive late, `now` still takes it,
 * where state would not. What is done after speech reads `now`, so that it has those words.
 */
export function useKept<T>(initial: T | (() => T)): [value: T, set: (next: T | ((was: T) => T)) => void, now: { readonly current: T }] {
  const [value, setValue] = useState(initial);
  const now = useRef(value);
  const set = useCallback((next: T | ((was: T) => T)) => {
    now.current = typeof next === 'function' ? (next as (was: T) => T)(now.current) : next;
    setValue(now.current);
  }, []);
  return [value, set, now];
}

/** What a form can ask and say about the action it made wait for speech. */
interface Speech {
  /** Whether the form has left the screen, so that the action is going ahead without it. */
  left(): boolean;
  /** Give up what is waiting, as when the form is cancelled: it will not go ahead. */
  drop(): void;
}

/**
 * `action`, made to wait for words still being said. Used mid-sentence, it finishes the
 * recording and goes ahead once what was said is in its field, so that sending or creating
 * takes the words along without the microphone being pressed first. If the words are lost
 * instead, it does not go ahead: what was said is not sent without its last words. It also
 * says what is waiting, the arguments of the press, so that the button can show it.
 *
 * It goes ahead even if its form has left the screen by then, as when another page was opened
 * meanwhile: what was asked for is not lost by looking elsewhere. Nothing is drawn again for a
 * form that is gone, so the action then sees the text only through what outlives the form
 * (`useKept`), not through state.
 */
export function useAfterSpeech<A extends unknown[]>(action: (...args: A) => void): [run: (...args: A) => void, waiting: A | null, speech: Speech] {
  // The action as of the latest render, which sees the text with the words in.
  const latest = useRef(action);
  latest.current = action;
  // The press being waited on, if any.
  const pressed = useRef<object | null>(null);
  const gone = useRef(false);
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
    };
  }, []);
  const [waiting, setWaiting] = useState<A | null>(null);
  const [due, setDue] = useState<{ args: A } | null>(null);
  useEffect(() => {
    if (!due) return;
    setDue(null);
    try {
      latest.current(...due.args);
    } finally {
      pressed.current = null;
      setWaiting(null);
    }
  }, [due]);
  const run = useCallback((...args: A) => {
    // Pressed twice while the words are being written out, or just after they arrive: go
    // ahead once. The press counts as waiting until the action has run, not only until the
    // words are in, so a second press in between does not run it twice.
    if (pressed.current) return;
    const press = {};
    const waits = whenSaid((said) => {
      // Dropped since.
      if (pressed.current !== press) return;
      if (said && !gone.current) return setDue({ args });
      pressed.current = null;
      setWaiting(null);
      if (said) latest.current(...args);
    });
    if (waits) {
      pressed.current = press;
      setWaiting(args);
    } else latest.current(...args);
  }, []);
  const speech = useRef<Speech>({
    left: () => gone.current,
    drop() {
      pressed.current = null;
      setWaiting(null);
    },
  }).current;
  return [run, waiting, speech];
}

/** The microphone for one field: press to talk, press again when done. */
function MicButton({ field }: { field: string }) {
  const status = useDictation((s) => s.status);
  const active = useDictation((s) => s.field === field);
  const busyElsewhere = useDictation((s) => s.field !== null && s.field !== field);
  const level = useDictation((s) => (s.field === field ? s.level : 0));
  const elapsedMs = useDictation((s) => (s.field === field ? s.elapsedMs : 0));
  const toggle = useDictation((s) => s.toggle);

  const problem = dictationProblem(status);
  const phase = active ? (status?.phase ?? 'starting') : 'idle';
  const recording = active && phase === 'recording';
  // Pressed, and the engine has not said it is recording yet; or it is working out the words.
  const waiting = active && !recording;

  const seconds = Math.floor(elapsedMs / 1000);
  const title = problem
    ? problem
    : recording
      ? 'Finish (Esc to throw it away)'
      : waiting
        ? phase === 'transcribing'
          ? 'Turning what you said into text…'
          : 'Starting the microphone…'
        : `Dictate (${SHORTCUT})`;

  return (
    <span className="mic-wrap">
      {recording && (
        <span className="mic-time" aria-live="off">
          {Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, '0')}
        </span>
      )}
      {waiting && phase === 'transcribing' && <span className="mic-time">Writing it out…</span>}
      <button
        type="button"
        className={`mic ${recording ? 'is-recording' : ''} ${problem ? 'is-off' : ''}`}
        // How loud it is, as a ring around the button: proof that it can hear you.
        style={recording ? { boxShadow: `0 0 0 ${2 + Math.round(level * 7)}px rgba(239, 107, 115, 0.28)` } : undefined}
        title={title}
        aria-label={recording ? 'Finish dictating' : 'Dictate'}
        aria-pressed={recording}
        disabled={busyElsewhere || waiting}
        // Keep the caret where it is: the words go there.
        onMouseDown={(event) => event.preventDefault()}
        onClick={() => toggle(field)}
      >
        {waiting ? <Spinner size={13} /> : recording ? <Square size={11} fill="currentColor" /> : <Mic size={15} />}
      </button>
    </span>
  );
}

/** Esc throws away a recording, before anything else on screen gets to act on the key. */
export function DictationKeys() {
  const dictating = useDictation((s) => s.field !== null);
  useEffect(() => {
    if (!dictating) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopImmediatePropagation();
      useDictation.getState().cancel();
    };
    window.addEventListener('keydown', onKey, { capture: true });
    return () => window.removeEventListener('keydown', onKey, { capture: true });
  }, [dictating]);
  return null;
}

const PRIVATE = 'Your speech is turned into text on this computer. Nothing you say is sent anywhere, and there is nothing to sign up or pay for.';

/** Shown the first time a microphone is pressed: dictation needs its speech model fetched. */
export function DictationSetup() {
  const open = useDictation((s) => s.setupOpen);
  const status = useDictation((s) => s.status);
  const send = useDictation((s) => s.send);
  const close = useDictation((s) => s.closeSetup);
  if (!open || !status) return null;

  const model = chosenModel(status);
  const fetching = status.download;
  return (
    <Modal
      title="Set up dictation"
      onClose={close}
      footer={
        <>
          <Button onClick={close}>{fetching ? 'Hide' : 'Not now'}</Button>
          <Button
            variant="primary"
            icon={fetching ? <Spinner size={13} /> : <Download size={14} />}
            disabled={!model || fetching !== null}
            onClick={() => send({ type: 'download', model: model?.id ?? null })}
          >
            {fetching ? 'Downloading…' : model ? `Download (${megabytes(model.bytes)}) and start` : 'Download'}
          </Button>
        </>
      }
    >
      <p className="modal-text">{PRIVATE} It needs a speech model first, which is downloaded once and kept.</p>
      <ModelChoices disabled={fetching !== null} />
      {fetching && (
        <>
          <Progress received={fetching.received} total={fetching.total} />
          <p className="progress-note">Recording starts by itself as soon as it has arrived.</p>
        </>
      )}
    </Modal>
  );
}

function Progress({ received, total }: { received: number; total: number }) {
  const part = total > 0 ? Math.min(received / total, 1) : 0;
  return (
    <div className="progress" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(part * 100)}>
      <span className="progress-bar">
        <span className="progress-fill" style={{ width: `${part * 100}%` }} />
      </span>
      <span className="progress-text">
        {megabytes(received)} of {megabytes(total)}
      </span>
    </div>
  );
}

/** The speech models there are, to pick between. */
function ModelChoices({ disabled, withDownload }: { disabled?: boolean; withDownload?: boolean }) {
  const status = useDictation((s) => s.status);
  const send = useDictation((s) => s.send);
  if (!status) return null;
  return (
    <div className="models">
      {status.models.map((model: VoiceModel) => {
        const chosen = model.id === status.model;
        const fetching = status.download?.model === model.id;
        return (
          <div key={model.id} className={`model ${chosen ? 'is-selected' : ''}`}>
            <button type="button" className="model-pick" disabled={disabled} aria-pressed={chosen} onClick={() => send({ type: 'choose_model', model: model.id })}>
              <span className="model-title">
                {model.label}
                <span className="model-size">{megabytes(model.bytes)}</span>
                {model.installed && (
                  <span className="model-here">
                    <Check size={12} strokeWidth={3} /> downloaded
                  </span>
                )}
              </span>
              <span className="model-note">{model.note}</span>
            </button>
            {withDownload && !model.installed && (
              <Button small disabled={status.download !== null} icon={fetching ? <Spinner size={12} /> : <Download size={13} />} onClick={() => send({ type: 'download', model: model.id })}>
                {fetching ? 'Downloading' : 'Download'}
              </Button>
            )}
          </div>
        );
      })}
    </div>
  );
}

/** Which model and which microphone dictation uses. Opened from the sidebar. */
export function DictationSettings() {
  const open = useDictation((s) => s.settingsOpen);
  const status = useDictation((s) => s.status);
  const send = useDictation((s) => s.send);
  const close = () => useDictation.getState().setSettingsOpen(false);
  if (!open) return null;

  const problem = dictationProblem(status);
  return (
    <Modal title="Dictation" onClose={close} footer={<Button onClick={close}>Done</Button>}>
      {problem || !status ? (
        <p className="modal-text">{problem}</p>
      ) : (
        <>
          <p className="modal-text">
            Press the microphone in any text field and talk, then press it again. {SHORTCUT} does the same from the keyboard, and Esc throws a recording away. {PRIVATE}
          </p>
          <div className="field">
            <span className="field-label">Microphone</span>
            <div className="row">
              <select value={status.microphone ?? ''} onChange={(event) => send({ type: 'choose_microphone', name: event.target.value || null })}>
                <option value="">The system’s default</option>
                {status.microphones.map((name) => (
                  <option key={name} value={name}>
                    {name}
                  </option>
                ))}
                {status.microphone && !status.microphones.includes(status.microphone) && <option value={status.microphone}>{status.microphone} (not connected)</option>}
              </select>
              <Button icon={<RefreshCw size={13} />} onClick={() => send({ type: 'refresh' })}>
                Look again
              </Button>
            </div>
            {status.microphones.length === 0 && <span className="field-problem">No microphone was found. Connect one, or check that this app is allowed to use it.</span>}
          </div>
          <div className="field">
            <span className="field-label">Speech model</span>
            <ModelChoices withDownload />
            {status.download && <Progress received={status.download.received} total={status.download.total} />}
          </div>
        </>
      )}
    </Modal>
  );
}
