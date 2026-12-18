// The chats: conversations with a model that build nothing. One is for talking something over,
// and anything the model says in it can be made into a feature on the board.

import { Folder, FolderOpen, MessagesSquare, Plus, Search, SendHorizontal, Square, SquarePlus, Trash2 } from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import { folderName } from '../format';
import { defaultLine, usualModel } from '../models';
import { useStore } from '../store';
import { LOCAL, firstProvider, inOrder, rememberedFolder, usableLocal } from '../team';
import type { Card, Image } from '../types';
import { ProviderProblem } from './Accounts';
import { SpeechArea, useAfterSpeech, useKept } from './Dictation';
import { Approval, Composer } from './Feature';
import { EffortPicker, LocalPicker, ModelPicker } from './Models';
import { ModelSwitch } from './ModelSwitch';
import { Terminal } from './Terminal';
import { Button, Chip, Rename, Spinner, ToneDot, renameCard, runTone } from './ui';

const EMPTY: never[] = [];

/** `card` is the chat being had; without one, a new chat is about to be started. */
export function Chat({ card }: { card?: number }) {
  const chats = useStore((s) => s.chats);
  const open = useStore((s) => s.open);
  const chat = chats.find((c) => c.id === card);

  return (
    <div className="chat">
      <aside className="chat-list" aria-label="Chats">
        <Button variant={chat ? 'default' : 'primary'} icon={<Plus size={14} />} onClick={() => open({ kind: 'chat' })}>
          New chat
        </Button>
        <History chats={chats} current={chat?.id} />
      </aside>
      {chat ? <Conversation key={chat.id} chat={chat} /> : <NewChat />}
    </div>
  );
}

/** When something was last said in a chat: it changes column as it is spoken to and answers. */
function lastSaid(chat: Card): number {
  return chat.moves.at(-1)?.at_ms ?? 0;
}

const DAY = 24 * 60 * 60_000;

/** Which stretch of time a chat last said something in, counted in days back from today. */
function stretch(at: number, now: number): string {
  const today = new Date(now).setHours(0, 0, 0, 0);
  if (at >= today) return 'Today';
  if (at >= today - DAY) return 'Yesterday';
  if (at >= today - 7 * DAY) return 'The last 7 days';
  if (at >= today - 30 * DAY) return 'The last 30 days';
  return 'Older';
}

/**
 * The chats there have been, the one spoken in last first, under when that was. They can be
 * looked through by what they are called and how they began.
 */
function History({ chats, current }: { chats: Card[]; current: number | undefined }) {
  const runs = useStore((s) => s.runs);
  const unread = useStore((s) => s.unreadChats);
  const open = useStore((s) => s.open);
  const [query, setQuery] = useState('');

  const groups = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const found = words.length === 0 ? chats : chats.filter((chat) => words.every((word) => `${chat.title}\n${chat.description}`.toLowerCase().includes(word)));
    const now = Date.now();
    const byStretch = new Map<string, Card[]>();
    for (const chat of [...found].sort((a, b) => lastSaid(b) - lastSaid(a) || b.id - a.id)) {
      const name = stretch(lastSaid(chat), now);
      byStretch.set(name, [...(byStretch.get(name) ?? []), chat]);
    }
    return [...byStretch.entries()];
  }, [chats, query]);

  return (
    <>
      {chats.length > 3 && (
        <label className="chat-search">
          <Search size={13} />
          <input type="search" value={query} placeholder="Look for a chat" onChange={(event) => setQuery(event.target.value)} />
        </label>
      )}
      <div className="chat-rows">
        {chats.length > 0 && groups.length === 0 && <p className="chat-none">No chat mentions that.</p>}
        {groups.map(([name, among]) => (
          <section key={name} className="chat-group">
            <h2>{name}</h2>
            {among.map((c) => {
              const run = runs[c.id];
              const busy = run?.live && (run.status === 'working' || run.approvals.length > 0 || run.background.length > 0 || run.wakes_ms !== null);
              return (
                <button type="button" key={c.id} className={`chat-row ${c.id === current ? 'is-active' : ''}`} title={`${c.title}\n${new Date(lastSaid(c)).toLocaleString()}`} onClick={() => open({ kind: 'chat', card: c.id })}>
                  {busy ? <ToneDot tone={runTone(run)} /> : unread.includes(c.id) ? <span className="nav-unread" title="Answered since you last looked" /> : null}
                  <span className="chat-row-title">{c.title}</span>
                </button>
              );
            })}
          </section>
        ))}
      </div>
    </>
  );
}

/** One chat: what was said, and where to say more. */
function Conversation({ chat }: { chat: Card }) {
  const run = useStore((s) => s.runs[chat.id]);
  const entries = useStore((s) => s.transcripts[chat.id]?.[0]);
  const send = useStore((s) => s.send);
  const ask = useStore((s) => s.ask);
  const makeFeature = useStore((s) => s.makeFeature);
  const node = run?.nodes[0];
  const approval = run?.approvals[0];
  const cwd = chat.cwd;
  const use = useCallback((text: string) => makeFeature({ description: text.trim(), cwd }), [makeFeature, cwd]);
  const said = useRef<HTMLDivElement>(null);
  const picked = usePicked(said);
  const [renaming, setRenaming] = useState(false);

  const remove = () =>
    ask({
      title: 'Delete this chat?',
      body: `"${chat.title}" and everything said in it will be removed. Features made from it stay on the board.`,
      action: 'Delete',
      danger: true,
      run: () => send({ type: 'delete_card', id: chat.id }),
    });

  return (
    <section className="chat-talk terminal-pane" aria-label={`Chat: ${chat.title}`}>
      <header className="terminal-head chat-head">
        {renaming ? (
          <Rename
            value={chat.title}
            className="terminal-title"
            done={(title) => {
              setRenaming(false);
              if (title !== null) send(renameCard(chat, title));
            }}
          />
        ) : (
          <span className="terminal-title" title={`${chat.title}\nDouble-click to rename`} onDoubleClick={() => setRenaming(true)}>
            {chat.title}
          </span>
        )}
        {run && node && <ModelSwitch card={chat} run={run} node={node} onSwitch={() => {}} />}
        <Chip title={`It can look around in ${chat.cwd}. It is told to change nothing there.`}>
          <Folder size={11} />
          <span className="mono">{folderName(chat.cwd)}</span>
        </Chip>
        <span className="terminal-meta">
          {run?.live && (
            <button type="button" className="icon-btn" onClick={() => send({ type: 'stop_card', id: chat.id })} aria-label="Stop the model" title="Stop the model. Saying something more starts it again, with the conversation kept.">
              <Square size={13} />
            </button>
          )}
          <button type="button" className="icon-btn" onClick={remove} aria-label="Delete this chat" title="Delete this chat">
            <Trash2 size={15} />
          </button>
        </span>
      </header>
      <div className="chat-said" ref={said}>
        <Terminal entries={entries ?? EMPTY} empty="Nothing has been said yet." folder={chat.cwd} onUse={use} />
      </div>
      {picked && (
        <button
          type="button"
          className="chat-pick"
          style={{ left: picked.x, top: picked.y }}
          // Pressing it must not let go of what is selected before it is read.
          onMouseDown={(event) => event.preventDefault()}
          onClick={() => {
            use(picked.text);
            document.getSelection()?.removeAllRanges();
          }}
        >
          <SquarePlus size={13} />
          Make a feature of the selection
        </button>
      )}
      {approval && run && <Approval card={chat.id} approval={approval} asker={run.nodes[approval.node]} waiting={run.approvals.length - 1} />}
      <Composer card={chat.id} run={run} viewingWorker={false} chat />
    </section>
  );
}

/**
 * What is selected of what was said within `within`, and where on the screen: over the middle
 * of its first line. Null while nothing is.
 */
function usePicked(within: RefObject<HTMLElement | null>): { text: string; x: number; y: number } | null {
  const [picked, setPicked] = useState<{ text: string; x: number; y: number } | null>(null);
  useEffect(() => {
    const look = () => {
      const selection = document.getSelection();
      const element = within.current;
      if (!selection || selection.isCollapsed || selection.rangeCount === 0 || !element || !element.contains(selection.anchorNode) || !element.contains(selection.focusNode)) return setPicked(null);
      const text = selection.toString().trim();
      if (!text) return setPicked(null);
      const box = selection.getRangeAt(0).getBoundingClientRect();
      const bounds = element.getBoundingClientRect();
      // Kept within what was said, however far the selection has been scrolled.
      const x = Math.min(Math.max(box.left + box.width / 2, bounds.left + 130), bounds.right - 130);
      const y = Math.min(Math.max(box.top - 38, bounds.top + 6), bounds.bottom - 40);
      setPicked({ text, x, y });
    };
    const element = within.current;
    document.addEventListener('selectionchange', look);
    element?.addEventListener('scroll', look, true);
    return () => {
      document.removeEventListener('selectionchange', look);
      element?.removeEventListener('scroll', look, true);
    };
  }, [within]);
  return picked;
}

const REMEMBERED = 'arbor-chat-on';

/** What the last chat was started on: the provider, and the model and effort there. */
function rememberedChoice(): { provider?: string; model?: string | null; effort?: string | null } {
  try {
    return JSON.parse(localStorage.getItem(REMEMBERED) ?? '{}') ?? {};
  } catch {
    return {};
  }
}

/** The start of a chat: which model to talk with, and the first thing to say to it. */
function NewChat() {
  const providers = useStore((s) => s.providers);
  const local = useStore((s) => s.local.models);
  const project = useStore((s) => s.project);
  const defaultCwd = useStore((s) => s.defaultCwd);
  const backend = useStore((s) => s.backend);
  const send = useStore((s) => s.send);
  const usable = usableLocal(local);

  const [last] = useState(rememberedChoice);
  const [picked, setPicked] = useState<string | null>(() => last.provider ?? null);
  // Whichever was used last, if it is still there; otherwise the first that is ready.
  const known = picked !== null && (picked === LOCAL ? usable.length > 0 : providers.some((p) => p.id === picked));
  const provider = known ? picked! : firstProvider(providers);
  const onLocal = provider === LOCAL;
  const chosen = providers.find((p) => p.id === provider);
  const models = chosen?.models ?? [];
  // One provider's model names mean nothing to another.
  const [models_, setModels] = useState<Record<string, { model: string | null; effort: string | null }>>(() => (last.provider ? { [last.provider]: { model: last.model ?? null, effort: last.effort ?? null } } : {}));
  const mine = models_[provider] ?? { model: null, effort: null };
  const model = onLocal ? (usable.some((m) => m.name === mine.model) ? mine.model : (usable[0]?.name ?? null)) : mine.model;
  const pick = (patch: Partial<{ model: string | null; effort: string | null }>) => setModels({ ...models_, [provider]: { ...mine, ...patch } });

  const [cwd, setCwd] = useState(() => project ?? (rememberedFolder() || defaultCwd));
  const [text, setText, textNow] = useKept('');
  const [images, setImages] = useState<Image[]>([]);
  const [attaching, setAttaching] = useState(false);
  const imagesNow = useRef(images);
  imagesNow.current = images;

  // Sent while still talking, it goes once the last words are in.
  const [submit, sending] = useAfterSpeech(() => {
    const said = textNow.current.trim();
    if ((!said && imagesNow.current.length === 0) || attaching) return;
    try {
      localStorage.setItem(REMEMBERED, JSON.stringify({ provider, model, effort: mine.effort }));
    } catch {
      // Nowhere to keep it: the next chat starts on the usual model.
    }
    send({ type: 'create_chat', text: said, images: imagesNow.current, cwd, provider, model, effort: onLocal ? null : mine.effort });
    setText('');
    setImages([]);
  });
  const empty = !text.trim() && images.length === 0;

  return (
    <section className="chat-new" aria-label="New chat">
      <div className="chat-new-inner">
        <MessagesSquare size={26} />
        <h1>Talk something over</h1>
        <p className="page-sub">A chat is for thinking, not building: ask about the project, try an idea out, see what the model makes of it. When something is worth building, make a feature of it and it goes on the board.</p>
        <div className="chat-box">
          <SpeechArea
            autoFocus
            rows={3}
            value={text}
            onValue={setText}
            images={images}
            onImages={setImages}
            onAttaching={setAttaching}
            placeholder="What is on your mind?"
            onKeyDown={(event) => {
              if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
                event.preventDefault();
                submit();
              }
            }}
          />
          <div className="chat-with">
            {(providers.length > 1 || usable.length > 0) && (
              <select aria-label="Who to chat with" value={provider} onChange={(event) => setPicked(event.target.value)}>
                {inOrder(providers).map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}
                  </option>
                ))}
                {usable.length > 0 && <option value={LOCAL}>A local model</option>}
              </select>
            )}
            {onLocal ? (
              <LocalPicker value={model} onChange={(name) => pick({ model: name })} label="Which local model" />
            ) : (
              <>
                <ModelPicker bare models={models} value={model} unset={defaultLine(usualModel(models))} onChange={(next) => pick({ model: next, effort: null })} label="Model" />
                <EffortPicker models={models} model={model} inherited={usualModel(models)} value={mine.effort} onChange={(effort) => pick({ effort })} label="Effort" />
              </>
            )}
            <button
              type="button"
              className="chat-folder"
              title={`The model can look around in ${cwd}, and is told to change nothing there.${backend?.pickFolder ? ' Press to choose another folder.' : ''}`}
              disabled={!backend?.pickFolder}
              onClick={async () => {
                const folder = await backend?.pickFolder?.();
                if (folder) setCwd(folder);
              }}
            >
              <FolderOpen size={13} />
              <span className="mono">{folderName(cwd) || cwd}</span>
            </button>
            <Button
              variant="primary"
              icon={sending !== null ? <Spinner size={14} /> : <SendHorizontal size={14} />}
              disabled={empty || attaching || sending !== null}
              aria-busy={sending !== null}
              onClick={() => submit()}
            >
              Start chat
            </Button>
          </div>
        </div>
        <ProviderProblem provider={chosen} />
      </div>
    </section>
  );
}
