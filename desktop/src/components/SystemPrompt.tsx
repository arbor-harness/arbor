// The system prompt: what Arbor tells every session's architect from its start, which the person
// can read and rewrite, and what one session in particular was given.

import { Pencil, RotateCcw } from 'lucide-react';
import { useStore } from '../store';
import type { Card, RunView } from '../types';
import { SpeechArea, useAfterSpeech, useKept } from './Dictation';
import { Modal } from './Dialogs';
import { Button, Field, Spinner } from './ui';

/** Reading and rewriting what every session is told from its start. */
export function SessionPromptDialog() {
  const open = useStore((s) => s.sessionPromptOpen);
  // Mounted only while open, so that each opening begins from the words in force.
  return open ? <SessionPromptEditor /> : null;
}

function SessionPromptEditor() {
  const prompt = useStore((s) => s.sessionPrompt);
  const send = useStore((s) => s.send);
  // Kept, so that words arriving after the dialog has gone still reach what it saves.
  const [text, setText, kept] = useKept(prompt.text);
  const close = () => useStore.getState().setSessionPromptOpen(false);
  const unsaved = text.trim() !== prompt.text;
  const isUsual = text.trim() === prompt.usual;
  // Pressed while still talking, it goes ahead once the last words are in: also when the
  // dialog was closed meanwhile, unless by Cancel.
  const [save, waiting, speech] = useAfterSpeech(() => {
    send({ type: 'set_session_prompt', text: kept.current.trim() === prompt.usual ? null : kept.current });
    if (!speech.left()) close();
  });
  const cancel = () => {
    speech.drop();
    close();
  };
  return (
    <Modal
      title="System prompt"
      wide
      onClose={close}
      footer={
        <>
          <Button variant="ghost" icon={<RotateCcw size={13} />} disabled={isUsual} onClick={() => setText(prompt.usual)} title="Put back the words Arbor wrote">
            Reset to Arbor’s own
          </Button>
          <span className="modal-foot-gap" />
          <Button onClick={cancel}>Cancel</Button>
          <Button variant="primary" disabled={!unsaved || waiting !== null} icon={waiting !== null ? <Spinner size={13} /> : undefined} aria-busy={waiting !== null} onClick={save}>
            Save
          </Button>
        </>
      }
    >
      <p className="modal-text">
        Every session’s architect is told this the moment it starts, before your first message. Change it as you see fit: it applies to every session started or continued from now on.
      </p>
      <Field
        label={isUsual ? 'Told to every session · Arbor’s own words' : 'Told to every session · your words'}
        hint={
          text.trim()
            ? undefined
            : 'Empty: sessions are told nothing here. Arbor’s own words ask the architect to keep the “Where it stands” note, which is what lets work be picked up after Arbor is closed.'
        }
      >
        <SpeechArea rows={12} value={text} onValue={setText} placeholder="Nothing is told to every session." />
      </Field>
      <p className="modal-text prompt-note">
        This is added to the system prompt of the provider’s own app (Claude Code, Codex, Gemini), which Arbor does not replace. Each feature puts what its architect
        is told about its team and stages before it, and its own extra instructions after it; those are changed under the feature’s “Brief and team”. To read exactly what one session was given, open it
        and press the scroll button at its top right.
      </p>
    </Modal>
  );
}

/** What one session's architect was given at its start, word for word. */
export function SessionToldDialog({ card, run, onClose }: { card: Card; run: RunView; onClose: () => void }) {
  const edit = () => {
    onClose();
    useStore.getState().setSessionPromptOpen(true);
  };
  return (
    <Modal
      title="This session’s system prompt"
      wide
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" icon={<Pencil size={13} />} onClick={edit}>
            Change what every session is told
          </Button>
          <span className="modal-foot-gap" />
          <Button variant="primary" onClick={onClose}>
            Done
          </Button>
        </>
      }
    >
      <p className="modal-text">
        What Arbor told the architect of “{card.title}” when its agents were last started, word for word, on top of the system prompt of the provider’s own app. It is made of what
        this feature’s team and stages call for, then what every session is told, then this feature’s extra instructions.
      </p>
      {run.prompt ? (
        <pre className="prompt-told">{run.prompt}</pre>
      ) : (
        <p className="modal-text prompt-note">
          Nothing is on record for this session: either Arbor added nothing, or it was started before Arbor kept what it told its sessions. It shows here the next time this feature
          is started or continued.
        </p>
      )}
      <p className="modal-text prompt-note">A change to any of these reaches this session the next time it is started or continued.</p>
    </Modal>
  );
}
