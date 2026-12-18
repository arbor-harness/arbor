// One feature: its agents as a tree with the selected agent's terminal under it, what it has
// changed in its folder, or its brief and team design.

import { ArrowDown, ArrowLeft, ArrowUp, Bot, CalendarClock, Check, ChevronDown, CircleCheck, Link, Ellipsis, ExternalLink, Folder, FolderOpen, GitBranch, Play, Plus, Radar, RotateCcw, ScrollText, SendHorizontal, Square, Ticket, Trash2, UserMinus, Workflow, Archive as ArchiveIcon } from 'lucide-react';
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from 'react';
import { ago, count, duration, latestShipped, ticketName, when } from '../format';
import { defaultLine, effortOn, findModel, runsOn, usualModel } from '../models';
import { projectOf } from '../projects';
import { insertSpoken } from '../dictation';
import { useStore } from '../store';
import { CLOSING_STAGE, LOCAL, USUAL_ROUNDS, addStage, agentRunsOn, editStage, inOrder, kindOf, moveLead, moveStage, newWorker, permissionChoices, placeWorker, placesOf, removeStage, renameInStages, providerLabel, runByArbor, shortProvider, stageAfter, stageOf, teamAdvice, teamProblem, times, usableLocal, usedAgents, withAgent, withPlaces, wrapsUp } from '../team';
import { COLUMNS, type ApprovalView, type Card, type CardDraft, type Image, type NodeView, type PermissionMode, type Role, type RunView, type TeamDesign } from '../types';
import { openExternal } from '../api';
import { cardLink } from '../markdown';
import { ProviderProblem } from './Accounts';
import { Changes } from './Changes';
import { AgentTree, MOST_ROUNDS, type TreeDesign, type TreeItem, type TreeLane } from './AgentTree';
import { SpeechArea, useAfterSpeech } from './Dictation';
import { EffortPicker, LocalEffortPicker, LocalPicker, ModelPicker } from './Models';
import { ModelSwitch, modelOf } from './ModelSwitch';
import { GoalTab, goalLine } from './Goal';
import { NotesTab } from './Notes';
import { SpendTab } from './Spend';
import { SessionToldDialog } from './SystemPrompt';
import { Terminal } from './Terminal';
import { TreeSplitter, useTreeSplit } from './TreeSplit';
import { Button, Chip, Field, NodeMark, Rename, Spinner, ToneDot, backgroundLine, busyAgents, copyText, runTone, toneLabel, useNarrow } from './ui';

type Tab = 'activity' | 'changes' | 'notes' | 'spend' | 'goal' | 'design';

/**
 * The part of a team being edited: the architect, a worker by position, a stage by position,
 * or an agent it uses from the library, by that agent's id.
 */
export type Part = 'architect' | number | { stage: number } | { agent: number };

export function Feature({ card }: { card: Card }) {
  const run = useStore((s) => s.runs[card.id]);
  /** About to start: its architect is choosing which workflow it follows. */
  const choosing = useStore((s) => s.choosing.includes(card.id));
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const project = useStore((s) => s.project);
  const openProject = useStore((s) => s.openProject);
  const ask = useStore((s) => s.ask);
  const toast = useStore((s) => s.toast);
  const moveCard = useStore((s) => s.moveCard);
  const { draft, change, flush, adopt } = useDraft(card);
  const [renaming, setRenaming] = useState(false);
  /** A run of a schedule's agent or of a watch: kept off the board, with no brief or team to design. */
  const ofWatch = card.watch != null;
  const isRun = card.schedule != null || ofWatch;
  /** The workflow whose test this run is, if it is one. */
  const testOf = useStore((s) => {
    const schedule = s.schedules.find((x) => x.id === card.schedule);
    return schedule?.trial && schedule.job?.workflow != null ? schedule.job.workflow : null;
  });
  const startedAt = useStore((s) => {
    const schedule = s.schedules.find((x) => x.id === card.schedule);
    const watched = s.watches.find((x) => x.id === card.watch)?.runs.find((r) => r.card === card.id)?.began_ms;
    return watched ?? [schedule?.last_run, ...(schedule?.earlier_runs ?? [])].find((r) => r?.card === card.id)?.at_ms ?? (schedule?.running?.card === card.id ? schedule.running.since_ms : null);
  });
  const [tab, setTab] = useState<Tab>(run ? 'activity' : isRun ? 'changes' : 'design');
  /** Which part of the team is being edited: the architect or a worker by position. */
  const [designing, setDesigning] = useState<Part>('architect');
  /** Reading what this session's architect was told from its start. */
  const [toldOpen, setToldOpen] = useState(false);
  const [linked, setLinked] = useState(false);
  const copyLink = async () => {
    await copyText(cardLink(card.id, card.title));
    setLinked(true);
    window.setTimeout(() => setLinked(false), 1500);
  };

  const lastMove = (card.moves ?? []).at(-1);
  /** When the feature was completed, if it sits in Done because of its latest move. */
  const doneAt = card.column === 'done' && lastMove?.column === 'done' ? lastMove.at_ms : null;
  const noteCount = (card.progress ? 1 : 0) + (card.earlier_notes ?? []).length;

  // The moment agents start, show what they are doing; someone reading the notes stays on them.
  const hasRun = run !== undefined;
  useEffect(() => setTab((t) => (t === 'notes' || t === 'spend' || t === 'goal' ? t : hasRun ? 'activity' : isRun ? 'changes' : 'design')), [hasRun, isRun]);

  // Pressed while the brief is still being talked into, it starts once the last words are in.
  const [start, starting] = useAfterSpeech(() => {
    const problem = teamProblem(draft.team, useStore.getState().agents);
    if (problem) return toast('error', problem);
    flush();
    send({ type: 'start_card', id: card.id });
  });
  const restart = () =>
    ask({
      title: 'Start again?',
      body: 'This starts the team from the brief again, in a new conversation. What the agents said so far is cleared, and they will not remember it.',
      action: 'Start again',
      run: start,
    });
  const remove = () =>
    ask({
      title: 'Delete this feature?',
      body: run?.live ? `"${card.title}" has agents running. Deleting it stops them.` : `"${card.title}" and what its agents said will be removed.`,
      action: 'Delete',
      danger: true,
      run: () => send({ type: 'delete_card', id: card.id }),
    });

  // Done from here, without going back to the board. Moving a card to Done stops its agents,
  // so ask first while they are running.
  const markDone = () => {
    const done = () => {
      flush();
      moveCard(card.id, 'done', null);
    };
    if (!run?.live) return done();
    ask({
      title: 'Mark as done?',
      body: `"${card.title}" has agents running. Marking it done stops them.`,
      action: 'Mark done',
      skippable: 'mark-done',
      run: done,
    });
  };

  const narrow = useNarrow();
  const stopAgents = () => send({ type: 'stop_card', id: card.id });
  const archive = () => send({ type: 'archive_card', id: card.id });
  const canMarkDone = !isRun && card.column !== 'done';
  const canArchive = !isRun && card.column === 'done' && !run?.live;

  const tone = runTone(run, card.column === 'done');
  const column = COLUMNS.find((c) => c.id === card.column)!;

  return (
    <div className="feature">
      <header className="feature-head">
        <button type="button" className="icon-btn" onClick={() => (isRun ? open(testOf !== null ? { kind: 'workflow', id: testOf } : { kind: ofWatch ? 'watches' : 'schedules' }) : project === null ? open({ kind: 'board' }) : openProject(projectOf(card.cwd)))} aria-label={isRun ? (testOf !== null ? 'Back to the workflow' : ofWatch ? 'Back to the watches' : 'Back to the schedules') : 'Back to the board'}>
          <ArrowLeft size={17} />
        </button>
        <div className="feature-title">
          {renaming ? (
            <Rename
              value={draft.title}
              className="feature-rename"
              done={(title) => {
                setRenaming(false);
                if (title !== null) change({ title });
              }}
            />
          ) : (
            <h1 title="Double-click to rename" onDoubleClick={() => setRenaming(true)}>
              {draft.title || 'Untitled feature'}
            </h1>
          )}
          <div className="feature-chips">
            {isRun ? (
              <Chip title={startedAt != null ? new Date(startedAt).toLocaleString() : undefined}>
                {ofWatch ? <Radar size={11} /> : <CalendarClock size={11} />}{testOf !== null ? 'A run of a workflow' : ofWatch ? 'A run of a watch' : 'A run of a schedule'}{startedAt != null && `, started ${when(startedAt)}`}
              </Chip>
            ) : (
              <Chip tone={card.column} title={doneAt !== null ? new Date(doneAt).toLocaleString() : undefined}>
                {column.label}
                {doneAt !== null && ` · ${when(doneAt)}`}
              </Chip>
            )}
            {run && (
              <Chip tone={tone} title={tone === 'background' ? run.background.join('\n') || undefined : undefined}>
                <ToneDot tone={tone} />
                {tone === 'background' ? backgroundLine(run) : toneLabel(tone)}
              </Chip>
            )}
            <Chip title={card.cwd}>
              <Folder size={11} />
              <span className="mono">{card.cwd}</span>
            </Chip>
            {card.copy && (
              <Chip title={`Its agents work in a copy of the project of their own, at ${card.copy.root}. Merge or remove it from the Changes tab.`}>
                <GitBranch size={11} />
                <span className="mono">{card.copy.branch}</span>
              </Chip>
            )}
            {card.ticket &&
              (/^https?:\/\//.test(card.ticket) ? (
                <button type="button" className="chip-link" title={`Open the ticket: ${card.ticket}`} onClick={() => openExternal(card.ticket!)}>
                  <Chip>
                    <Ticket size={11} />
                    <span className="mono">{ticketName(card.ticket)}</span>
                  </Chip>
                </button>
              ) : (
                <Chip title="The ticket this feature is for">
                  <Ticket size={11} />
                  <span className="mono">{card.ticket}</span>
                </Chip>
              ))}
            {run?.info?.auth.kind === 'api_key' && (
              <Chip tone="failed" title="Billed per token to an API account, not covered by a subscription">
                API key: {run.info.auth.source}
              </Chip>
            )}
          </div>
        </div>
        <div className="feature-actions">
          {/* On a phone the tree and the terminal get the room: only what starts the agents stays
              out, and the rest, stopping them among it, is behind one button. */}
          {run?.live ? (
            !narrow && (
              <Button icon={<Square size={12} fill="currentColor" />} onClick={stopAgents}>
                Stop agents
              </Button>
            )
          ) : choosing ? (
            <Button icon={<Square size={12} fill="currentColor" />} onClick={stopAgents} title="Stop the architect choosing. Nothing is started.">
              Cancel
            </Button>
          ) : card.session || card.moved_from ? (
            <>
              {/* It has a conversation: pick that up, or throw it away and begin from the brief. */}
              {!isRun && !narrow && <Button onClick={restart}>Start again</Button>}
              <Button variant="primary" icon={<Play size={13} fill="currentColor" />} onClick={() => send({ type: 'continue_card', id: card.id })}>
                Continue
              </Button>
            </>
          ) : (
            <Button
              variant="primary"
              icon={starting !== null ? <Spinner size={13} /> : <Play size={13} fill="currentColor" />}
              disabled={starting !== null}
              aria-busy={starting !== null}
              onClick={start}
            >
              Start
            </Button>
          )}
          {narrow ? (
            <MoreMenu
              items={[
                run?.live && { label: 'Stop agents', icon: <Square size={13} fill="currentColor" />, run: stopAgents },
                !run?.live && !choosing && !isRun && (card.session || card.moved_from) && { label: 'Start again', icon: <RotateCcw size={14} />, run: restart },
                canMarkDone && { label: 'Mark done', icon: <CircleCheck size={14} />, run: markDone },
                canArchive && { label: 'Archive', icon: <ArchiveIcon size={14} />, run: archive },
                { label: 'Copy link', icon: <Link size={14} />, run: copyLink },
                run && { label: 'System prompt', icon: <ScrollText size={14} />, run: () => setToldOpen(true) },
                { label: isRun ? 'Delete this run' : 'Delete this feature', icon: <Trash2 size={14} />, run: remove, danger: true },
              ]}
            />
          ) : (
            <>
              {canMarkDone && (
                <Button icon={<CircleCheck size={13} />} onClick={markDone} title="Move this feature to Done">
                  Mark done
                </Button>
              )}
              {canArchive && (
                <Button
                  icon={<ArchiveIcon size={13} />}
                  onClick={archive}
                  title="Take it off the board and keep it in the archive: its brief, notes, what shipped, and the conversation without its working"
                >
                  Archive
                </Button>
              )}
              <button
                type="button"
                className="icon-btn"
                onClick={copyLink}
                aria-label="Copy a link to this"
                title={linked ? 'Copied' : 'Copy a link to this, to paste into what you say to another session'}
              >
                {linked ? <Check size={16} /> : <Link size={16} />}
              </button>
              {run && (
                <button
                  type="button"
                  className="icon-btn"
                  onClick={() => setToldOpen(true)}
                  aria-label="See this session's system prompt"
                  title="See the system prompt this session started with"
                >
                  <ScrollText size={16} />
                </button>
              )}
              <button type="button" className="icon-btn" onClick={remove} aria-label={isRun ? 'Delete this run' : 'Delete this feature'} title={isRun ? 'Delete this run' : 'Delete this feature'}>
                <Trash2 size={16} />
              </button>
            </>
          )}
        </div>
      </header>

      {choosing && (
        <div className="notice-strip" role="status">
          <span className="notice-strip-busy">
            <Spinner size={13} />
            The architect is choosing which of your workflows this feature follows. Its team starts as soon as it has.
          </span>
        </div>
      )}
      {run?.interrupted && (
        <div className="notice-strip" role="status">
          <span>
            Arbor was closed while these agents were working. What they had done is all here, and continuing picks the work up where it stopped
            {card.session || card.moved_from ? '.' : ', from the brief.'}
          </span>
          <Button
            small
            variant="primary"
            icon={starting !== null ? <Spinner size={12} /> : <Play size={12} fill="currentColor" />}
            disabled={starting !== null}
            aria-busy={starting !== null}
            onClick={() => (card.session || card.moved_from ? send({ type: 'continue_card', id: card.id }) : start())}
          >
            Continue
          </Button>
        </div>
      )}
      {card.shipped.length > 0 && <ShippedLinks shipped={card.shipped} />}

      <div className="tabs" role="tablist">
        <button type="button" role="tab" aria-selected={tab === 'activity'} className={tab === 'activity' ? 'is-active' : ''} disabled={!run} onClick={() => setTab('activity')}>
          Agents at work
        </button>
        <button type="button" role="tab" aria-selected={tab === 'changes'} className={tab === 'changes' ? 'is-active' : ''} onClick={() => setTab('changes')}>
          Changes
        </button>
        <button type="button" role="tab" aria-selected={tab === 'notes'} className={tab === 'notes' ? 'is-active' : ''} onClick={() => setTab('notes')}>
          Notes
          {noteCount > 0 && <span className="tabs-count">{noteCount}</span>}
        </button>
        <button type="button" role="tab" aria-selected={tab === 'spend'} className={tab === 'spend' ? 'is-active' : ''} onClick={() => setTab('spend')}>
          Spend
        </button>
        {!isRun && <button type="button" role="tab" aria-selected={tab === 'goal'} className={tab === 'goal' ? 'is-active' : ''} title={card.goal?.text} onClick={() => setTab('goal')}>
          {card.goal ? goalLine(card.goal) : 'Goal'}
        </button>}
        {/* Set once and seldom gone back to: kept to one side, out of the way of the work. */}
        {!isRun && <button type="button" role="tab" aria-selected={tab === 'design'} className={`tab-quiet ${tab === 'design' ? 'is-active' : ''}`} onClick={() => setTab('design')}>
          Brief and team
        </button>}
        {tab === 'design' && run && <span className="tabs-note">Changes here apply the next time this feature is started.</span>}
      </div>

      {tab === 'changes' ? (
        // The architect can be told what to put right from here, with the changes in view.
        <Changes card={card} run={run} footer={run && <Composer card={card.id} run={run} viewingWorker={false} />} />
      ) : tab === 'activity' && run ? (
        <Activity
          card={card}
          run={run}
          onSwitch={(change) => {
            // What was being changed in the brief and team is saved first, then joined by
            // this, so that neither undoes the other.
            flush();
            adopt((draft) => ({ team: change(draft.team) }));
          }}
        />
      ) : tab === 'spend' ? (
        <SpendTab card={card} />
      ) : tab === 'goal' && !isRun ? (
        <GoalTab card={card} />
      ) : tab === 'notes' || isRun ? (
        <NotesTab card={card} />
      ) : (
        <TeamDesigner
          team={draft.team}
          setTeam={(team) => change({ team })}
          selected={designing}
          select={setDesigning}
          providerNote={
            card.session &&
            draft.team.provider !== card.team.provider && (
              <span className="field-problem">This feature’s conversation so far belongs to the provider it was on. Continued on its new one, the architect there is told what was said in it.</span>
            )
          }
        >
          <Brief card={card} draft={draft} change={change} />
        </TeamDesigner>
      )}
      {toldOpen && run && <SessionToldDialog card={card} run={run} onClose={() => setToldOpen(false)} />}
    </div>
  );
}

/**
 * What the agents may do without asking, beside the message box. A list drawn here rather than
 * the platform's own: that one shuts as the page changes under it, which it does all the while
 * agents work, so it could only be used by holding the mouse down.
 */
function PermissionMenu({ choices, mode, chat, onPick }: { choices: ReturnType<typeof permissionChoices>; mode: PermissionMode; chat: boolean; onPick(mode: PermissionMode): void }) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (!open) return;
    anchor.current?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
    const outside = (event: PointerEvent) => {
      if (!anchor.current?.contains(event.target as Node)) setOpen(false);
    };
    const keys = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setOpen(false);
        anchor.current?.querySelector('button')?.focus();
      } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        const all = [...(anchor.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]') ?? [])];
        const at = all.indexOf(document.activeElement as HTMLElement);
        all[(at + (event.key === 'ArrowDown' ? 1 : all.length - 1)) % all.length]?.focus();
      }
    };
    document.addEventListener('pointerdown', outside);
    document.addEventListener('keydown', keys);
    return () => {
      document.removeEventListener('pointerdown', outside);
      document.removeEventListener('keydown', keys);
    };
  }, [open]);
  const chosen = choices.find((choice) => choice.mode === mode);
  return (
    <span className="chip-menu-anchor composer-mode-anchor" ref={anchor}>
      <button
        type="button"
        className="composer-mode"
        onClick={() => setOpen(!open)}
        aria-label={`Permissions: ${chosen?.title ?? ''}`}
        aria-haspopup="menu"
        aria-expanded={open}
        title={`Permissions: ${chosen?.body ?? ''} Change them here at any time, ${chat ? 'while the model answers too' : 'while the agents work too'}.`}
      >
        <span>{chosen?.title}</span>
        <ChevronDown size={13} />
      </button>
      {open && (
        <div className="chip-menu composer-mode-menu" role="menu" aria-label="Permissions">
          {choices.map((choice) => (
            <button
              key={choice.mode}
              type="button"
              role="menuitemradio"
              aria-checked={choice.mode === mode}
              className="chip-menu-item"
              title={choice.body}
              onClick={() => {
                setOpen(false);
                if (choice.mode !== mode) onPick(choice.mode);
              }}
            >
              <span>{choice.title}</span>
              {choice.mode === mode && <Check size={13} />}
            </button>
          ))}
        </div>
      )}
    </span>
  );
}

type MoreItem = { label: string; icon: ReactNode; run(): void; danger?: boolean };

/** What can be done with a feature besides starting it, behind one button: a phone's header has no room to lay it out. */
function MoreMenu({ items }: { items: (MoreItem | false | null | undefined | 0 | '')[] }) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      if (!anchor.current?.contains(event.target as Node)) setOpen(false);
    };
    const keys = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false);
    };
    document.addEventListener('pointerdown', outside);
    document.addEventListener('keydown', keys);
    return () => {
      document.removeEventListener('pointerdown', outside);
      document.removeEventListener('keydown', keys);
    };
  }, [open]);
  return (
    <span className="chip-menu-anchor" ref={anchor}>
      <button type="button" className="icon-btn" onClick={() => setOpen(!open)} aria-label="More" aria-haspopup="menu" aria-expanded={open}>
        <Ellipsis size={18} />
      </button>
      {open && (
        <div className="chip-menu more-menu" role="menu">
          {items.map(
            (item) =>
              item && (
                <button
                  key={item.label}
                  type="button"
                  role="menuitem"
                  className={`chip-menu-item ${item.danger ? 'is-danger' : ''}`}
                  onClick={() => {
                    setOpen(false);
                    item.run();
                  }}
                >
                  {item.icon}
                  <span>{item.label}</span>
                </button>
              ),
          )}
        </div>
      )}
    </span>
  );
}

/**
 * What the feature shipped: the pull requests, then the pushed commits, the latest of each first. A feature
 * can ship dozens of commits, so the list keeps to one row, as many links as the width holds, and
 * says how many more there are. Opened, it shows them all, and scrolls rather than push the page below off screen.
 */
export function ShippedLinks({ shipped }: { shipped: Card['shipped'] }) {
  const list = useRef<HTMLUListElement>(null);
  const [open, setOpen] = useState(false);
  const [hidden, setHidden] = useState(0);

  useEffect(() => {
    const el = list.current;
    if (!el || open) return;
    // The links that wrapped below the first row are the ones that do not show.
    const measure = () => {
      const items = Array.from(el.children) as HTMLElement[];
      const top = items[0]?.offsetTop ?? 0;
      setHidden(items.filter((item) => item.offsetTop > top).length);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [open, shipped.length]);

  return (
    <section className={`shipped${open ? ' is-open' : ''}`} aria-label="Shipped">
      <span className="shipped-title">Shipped</span>
      <ul ref={list}>
        {latestShipped(shipped).map((link) => (
          <li key={link.url}>
            <a
              href={link.url}
              title={`${link.label}\n${link.url}\nnoted ${ago(link.at_ms)}`}
              onClick={(event) => {
                event.preventDefault();
                openExternal(link.url);
              }}
            >
              <span className="shipped-label">{link.label}</span>
              <ExternalLink size={11} />
            </a>
          </li>
        ))}
      </ul>
      {(open || hidden > 0) && (
        <button type="button" className="shipped-more" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? 'Show fewer' : `+${hidden} more`}
        </button>
      )}
    </section>
  );
}

/** The card's editable fields, saved shortly after the last keystroke. */
function useDraft(card: Card) {
  const send = useStore((s) => s.send);
  const [draft, setDraft] = useState<CardDraft>(() => ({
    title: card.title,
    description: card.description,
    images: card.images ?? [],
    cwd: card.cwd,
    team: card.team,
    permission_mode: card.permission_mode,
    ticket: card.ticket ?? null,
  }));
  const latest = useRef(draft);
  const timer = useRef<number | undefined>(undefined);

  const flush = () => {
    if (timer.current === undefined) return;
    clearTimeout(timer.current);
    timer.current = undefined;
    if (latest.current.title.trim()) send({ type: 'edit_card', id: card.id, draft: latest.current });
  };
  const change = (patch: Partial<CardDraft>) => {
    latest.current = { ...latest.current, ...patch };
    setDraft(latest.current);
    clearTimeout(timer.current);
    timer.current = window.setTimeout(flush, 400);
  };
  // Leaving the page must not lose the last edit.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => flush, []);
  /** Take in a change that was saved some other way, so that the next edit does not undo it. */
  const adopt = (patch: (draft: CardDraft) => Partial<CardDraft>) => {
    latest.current = { ...latest.current, ...patch(latest.current) };
    setDraft(latest.current);
  };
  // An agent can change these with Arbor's tools while the page is open. Unless something
  // typed here is still on its way, what it wrote is what shows.
  const { title, description } = card;
  const ticket = card.ticket ?? null;
  useEffect(() => {
    if (timer.current !== undefined) return;
    latest.current = { ...latest.current, title, description, ticket };
    setDraft(latest.current);
  }, [title, description, ticket]);
  // The permissions can be changed beside the message box too. That is taken in whatever is
  // on its way from here, or the next thing saved here would put them back.
  const { permission_mode } = card;
  useEffect(() => {
    latest.current = { ...latest.current, permission_mode };
    setDraft(latest.current);
  }, [permission_mode]);
  return { draft, change, flush, adopt };
}

// ---------------------------------------------------------------------------------------------
// Agents at work

function Activity({ card, run, onSwitch }: { card: Card; run: RunView; onSwitch(change: (team: TeamDesign) => TeamDesign): void }) {
  const split = useTreeSplit('arbor.treeShare', 0.38);
  const selected = useStore((s) => s.selectedNode[card.id] ?? 0);
  const selectNode = useStore((s) => s.selectNode);
  const send = useStore((s) => s.send);
  const entries = useStore((s) => s.transcripts[card.id]?.[selected]);
  const node = run.nodes[selected] ?? run.nodes[0];

  const items: TreeItem[] = run.nodes.map((n) => ({
    id: String(n.id),
    parent: n.parent === null ? null : String(n.parent),
    children: n.children.map(String),
    title: n.title,
    role: n.role,
    model: modelOf(card.team, n),
    state: n.state,
    status: nodeStatus(n, n.id === 0 && busyAgents(run) > 0),
    awaiting: n.awaiting_approval,
  }));
  const approval = run.approvals[0];

  // A team that works in stages is drawn in them, with where it is now and how often it has
  // been round. The stages are the ones it was started with, as far as the card still has them.
  const plan = run.plan;
  const library = useStore((s) => s.agents);
  // After the team's own stages comes the one of the library agents that wrap the work up.
  const closers = usedAgents(card.team, library).filter((agent) => wrapsUp(card.team, agent));
  const planned = closers.length > 0 ? [...card.team.stages, { name: CLOSING_STAGE, workers: closers.map((agent) => agent.name), back_to: null, max_rounds: USUAL_ROUNDS, closing: true }] : card.team.stages;
  const stages = plan ? planned.slice(0, plan.begun.length) : [];
  const lanes: TreeLane[] = stages.map((stage, at) => {
    const went = plan?.went_back[at] ?? 0;
    return {
      id: `stage:${at}`,
      title: `${at + 1} · ${stage.name}`,
      note: (plan?.begun[at] ?? 0) > 1 ? `round ${plan!.begun[at]}` : undefined,
      members: run.nodes.filter((n) => n.id !== 0 && n.stage === at).map((n) => String(n.id)),
      empty: 'The architect does this stage itself',
      backTo: stage.back_to !== null ? `stage:${stage.back_to}` : undefined,
      backNote: went > 0 ? `sent back ${times(went)} of ${stage.max_rounds}` : `back if problems · up to ${times(stage.max_rounds)}`,
      // An agent Arbor runs can still be at it after the architect's turn has ended.
      active: plan?.current === at && (run.status === 'working' || busyAgents(run) > 0),
    };
  });
  const loose = run.nodes.filter((n) => n.id !== 0 && (n.stage === null || n.stage >= stages.length)).map((n) => String(n.id));
  if (lanes.length > 0 && loose.length > 0) lanes.push({ id: 'loose', title: 'Any time', note: 'not in a stage', members: loose, loose: true });

  return (
    <div className="feature-body" ref={split.body} style={split.style}>
      <section className="tree-pane" aria-label="Agents">
        <AgentTree
          items={items}
          root="0"
          lanes={lanes}
          selected={String(node.id)}
          // A stage is not an agent: only agents have a terminal to show.
          onSelect={(id) => /^\d+$/.test(id) && selectNode(card.id, Number(id))}
        />
      </section>
      <TreeSplitter split={split} />

      <section className="terminal-pane" aria-label={`Terminal of ${node.title}`}>
        <header className="terminal-head">
          <NodeMark state={node.state} awaiting={node.awaiting_approval} />
          <span className="terminal-title">{node.title}</span>
          {node.role && node.role !== node.title && <Chip>{node.role}</Chip>}
          <ModelSwitch card={card} run={run} node={node} onSwitch={onSwitch} />
          {run.switching && (
            <Chip tone="waiting" title="The agents are started again as soon as none of them is in the middle of anything: with the conversation kept, or on another provider with what was said handed over.">
              Changes once idle
            </Chip>
          )}
          {run.switching && run.status === 'working' && (
            <button
              type="button"
              className="chip chip-button"
              onClick={() => send({ type: 'switch_now', id: card.id })}
              title="Do not wait: stop the agents now and start them again on what you chose. What they were in the middle of is picked up from there."
            >
              Change now
            </button>
          )}
          <span className="terminal-meta">
            {node.tokens !== null && <span>{count(node.tokens)} tokens</span>}
            {node.tool_uses !== null && <span>{node.tool_uses} tool calls</span>}
            {node.id === 0 && run.status === 'working' && run.working_since_ms !== null && <Elapsed since={run.working_since_ms} />}
          </span>
        </header>
        {/* A fresh terminal per agent, so each remembers its own scroll position rules. */}
        <Terminal key={`${card.id}:${node.id}`} entries={entries ?? EMPTY} empty={emptyTerminal(node)} folder={card.copy?.place ?? card.cwd} />
        {approval && <Approval card={card.id} approval={approval} asker={run.nodes[approval.node]} waiting={run.approvals.length - 1} />}
        <Composer card={card.id} run={run} viewingWorker={node.id !== 0} />
      </section>
    </div>
  );
}

const EMPTY: never[] = [];

/** `awaitingWorkers`: this is the architect, and workers it left running have yet to report. */
function nodeStatus(node: NodeView, awaitingWorkers: boolean): string {
  const used = node.tokens !== null ? ` · ${count(node.tokens)} tokens` : '';
  switch (node.state) {
    case 'working':
      return node.activity ?? 'Working…';
    case 'planned':
      return node.description ?? 'Not started';
    case 'idle':
      return awaitingWorkers ? 'Waiting for its workers' : 'Waiting for you';
    case 'done':
      return `Done${used}`;
    case 'failed':
      return `Failed${used}`;
    case 'stopped':
      return `Stopped${used}`;
  }
}

function emptyTerminal(node: NodeView): string {
  if (node.state === 'planned') return `Nothing has been delegated to the ${node.title} yet.`;
  return 'Nothing to show yet.';
}

/** Time since a turn began, ticking. */
function Elapsed({ since }: { since: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  return <span>{duration(Math.max(now - since, 0))}</span>;
}

export function Approval({ card, approval, asker, waiting }: { card: number; approval: ApprovalView; asker: NodeView | undefined; waiting: number }) {
  const send = useStore((s) => s.send);
  const answer = (allow: boolean) => send({ type: 'answer_approval', id: card, request: approval.id, allow });
  return (
    <div className="approval" role="alertdialog" aria-label="Approval needed">
      <div className="approval-head">
        <span className="dot dot-approval">!</span>
        <strong>Allow {approval.tool}?</strong>
        {asker && asker.id !== 0 && <span className="approval-asker">asked by {asker.title}</span>}
        {waiting > 0 && <span className="approval-asker">{waiting} more waiting</span>}
      </div>
      <pre className="approval-detail">{approval.detail}</pre>
      <div className="approval-actions">
        <Button variant="primary" onClick={() => answer(true)}>
          Allow
        </Button>
        <Button onClick={() => answer(false)}>Deny</Button>
        <Button
          variant="ghost"
          onClick={() => {
            answer(false);
            send({ type: 'interrupt', id: card });
          }}
        >
          Deny and stop the turn
        </Button>
      </div>
    </div>
  );
}

/**
 * What has been typed to each feature's architect and not sent. Looking at another feature and
 * coming back must not cost a half-written message.
 */
const unsent = new Map<number, Unsent>();
type Unsent = { text: string; images: Image[] };
/** How to put a message in the message box of each feature that has one on screen. */
const boxes = new Map<number, (message: Unsent) => void>();

/**
 * Where the person writes to a feature's architect. In a chat (`chat`) it is always there: a
 * chat whose model has stopped is picked up again by saying something in it.
 */
export function Composer({ card, run, viewingWorker, chat = false }: { card: number; run: RunView | undefined; viewingWorker: boolean; chat?: boolean }) {
  const send = useStore((s) => s.send);
  // Codex and Gemini take a message into the turn under way; Claude Code holds it until the turn ends.
  const kind = useStore((s) => kindOf(s.providers, [...s.cards, ...s.runCards, ...s.chats].find((c) => c.id === card)?.team.provider ?? ''));
  const joinsTurn = ['codex', 'gemini'].includes(kind);
  // What the agents may do without asking, which can be changed while they work.
  const mode = useStore((s) => [...s.cards, ...s.runCards, ...s.chats].find((c) => c.id === card)?.permission_mode);
  const leave = permissionChoices(kind);
  const [{ text, images }, setTyped] = useState(() => unsent.get(card) ?? { text: '', images: [] });
  // Into whichever box this feature has on screen, which is not this one once it has left and
  // the feature has been opened again.
  const write = (next: Unsent) => {
    if (next.text || next.images.length > 0) unsent.set(card, next);
    else unsent.delete(card);
    (boxes.get(card) ?? setTyped)(next);
  };
  // Both read what is there now, not what was when they were made: an image can arrive after
  // more was typed.
  const now = useRef({ text, images });
  now.current = { text, images };
  const setText = (next: string) => write({ ...now.current, text: next });
  const setImages = (next: Image[]) => write({ ...now.current, images: next });
  // An image still on its way in cannot be sent yet.
  const [attaching, setAttaching] = useState(false);
  const narrow = useNarrow();
  const empty = !text.trim() && images.length === 0;
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    boxes.set(card, setTyped);
    return () => {
      if (boxes.get(card) === setTyped) boxes.delete(card);
    };
  }, [card]);

  // Grow with what is typed, up to a few lines.
  useLayoutEffect(() => {
    const element = box.current;
    if (!element) return;
    element.style.height = 'auto';
    // What the text needs leaves the border out. Without it the box is two pixels short of its
    // text, which some windows answer with a scroll bar on a one-line box.
    const wanted = element.scrollHeight + (element.offsetHeight - element.clientHeight);
    element.style.height = `${Math.min(wanted, 160)}px`;
    element.style.overflowY = wanted > 160 ? 'auto' : 'hidden';
  }, [text]);

  // Sent while still talking, it goes once the last words are in: even if another feature was
  // opened meanwhile, so it sends what the feature holds unsent, not what this box last showed.
  const [submit, sending] = useAfterSpeech(() => {
    const held = unsent.get(card);
    // Agents that stopped meanwhile cannot be told it: it stays unsent.
    if (!chat && !useStore.getState().runs[card]?.live) return;
    if (!held || (!held.text.trim() && held.images.length === 0) || attaching) return;
    send({ type: 'send_message', id: card, text: held.text, images: held.images });
    write({ text: '', images: [] });
  });
  /**
   * The words arrived after this box left the screen, because another feature or tab was
   * opened while they were being written out. They are kept as the feature's unsent message,
   * after anything typed there since; and sent from there, if Send was pressed.
   */
  const saidAway = ({ before, spoken, value }: { before: string; spoken: string; value: string }) => {
    const held = unsent.get(card) ?? { text: '', images: [] };
    write({ ...held, text: held.text === before ? value : insertSpoken(held.text, spoken, held.text.length, held.text.length).value });
  };

  // Up and down go through what the person sent here before, as a shell does, so that it can be
  // sent again. Only from an empty box or a message just called back: arrows in a message being
  // written move within it, and nothing typed is lost. Down past the newest gives back what was there.
  const recalled = useRef<{ at: number; text: string; before: Unsent } | null>(null);
  const recall = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    if (event.shiftKey || event.altKey || event.ctrlKey || event.metaKey || event.nativeEvent.isComposing) return false;
    const up = event.key === 'ArrowUp';
    if (!up && event.key !== 'ArrowDown') return false;
    const browsing = recalled.current !== null && recalled.current.text === text ? recalled.current : null;
    if (!browsing && (!up || text !== '')) return false;
    const sent = (useStore.getState().transcripts[card]?.[0] ?? []).flatMap((entry) => (entry.type === 'user' && entry.from === 'person' && entry.text.trim() ? [entry] : []));
    const at = browsing ? browsing.at + (up ? -1 : 1) : sent.length - 1;
    if (at < 0) return browsing !== null;
    const before = browsing?.before ?? now.current;
    if (at >= sent.length) {
      recalled.current = null;
      write(before);
    } else {
      recalled.current = { at, text: sent[at].text, before };
      write({ text: sent[at].text, images: sent[at].images ?? [] });
    }
    return true;
  };

  if (!chat && !run?.live) {
    return <div className="composer composer-off">These agents have stopped. Continue to pick the conversation back up.</div>;
  }
  const working = run?.live === true && run.status === 'working';
  return (
    <div className="composer">
      <SpeechArea
        ref={box}
        rows={1}
        value={text}
        placeholder={
          // A phone's box is too narrow for more than a few words on its one line.
          viewingWorker
            ? narrow
              ? 'Message the architect…'
              : 'Message the architect (workers only hear from the architect)…'
            : working
              ? joinsTurn
                ? narrow
                  ? 'Add to this turn…'
                  : 'Add a message to the turn under way…'
                : narrow
                  ? 'Queue a message…'
                  : 'Queue a message for when this turn ends…'
              : chat
                ? 'Say something…'
                : 'Message the architect…'
        }
        onValue={setText}
        images={images}
        onImages={setImages}
        onAttaching={setAttaching}
        onSaidAway={saidAway}
        onKeyDown={(event) => {
          if (recall(event)) {
            event.preventDefault();
            return;
          }
          if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
            event.preventDefault();
            submit();
          }
        }}
      />
      {mode && <PermissionMenu choices={leave} mode={mode} chat={chat} onPick={(next) => send({ type: 'set_permissions', id: card, mode: next })} />}
      {working && (
        <Button className="composer-stop" icon={<Square size={11} fill="currentColor" />} onClick={() => send({ type: 'interrupt', id: card })} title="Stop the current turn" aria-label="Stop turn">
          {!narrow && 'Stop turn'}
        </Button>
      )}
      <Button
        variant="primary"
        icon={sending !== null ? <Spinner size={14} /> : <SendHorizontal size={14} />}
        disabled={empty || attaching || sending !== null}
        aria-busy={sending !== null}
        onClick={submit}
        aria-label="Send"
      />
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Brief and team

/** A feature's brief, beside its team: what to build, where, and what its agents may do. */
function Brief({ card, draft, change }: { card: Card; draft: CardDraft; change(patch: Partial<CardDraft>): void }) {
  const backend = useStore((s) => s.backend);
  const run = useStore((s) => s.runs[card.id]);
  const providers = useStore((s) => s.providers);
  const workflows = useStore((s) => s.workflows);
  const open = useStore((s) => s.open);
  const { team } = draft;
  const from = workflows.find((workflow) => workflow.id === team.workflow);
  const laidOut = team.workers.length + team.stages.length + (team.library ?? []).length > 0;
  return (
    <>
          <h2>Brief</h2>
          <Field label="Title">
            <input value={draft.title} onChange={(e) => change({ title: e.target.value })} />
          </Field>
          <Field label="What should be built" hint="Sent to the architect when the feature starts.">
            <SpeechArea rows={6} value={draft.description} onValue={(description) => change({ description })} images={draft.images ?? []} onImages={(images) => change({ images })} />
          </Field>
          <Field label="Folder">
            <div className="row">
              <input className="mono" spellCheck={false} value={draft.cwd} onChange={(e) => change({ cwd: e.target.value })} />
              {backend?.pickFolder && (
                <Button
                  icon={<FolderOpen size={14} />}
                  onClick={async () => {
                    const picked = await backend.pickFolder!();
                    if (picked) change({ cwd: picked });
                  }}
                >
                  Browse
                </Button>
              )}
            </div>
            {card.copy && (
              <span className="check-note">
                Its agents work in a copy of their own at <span className="mono">{card.copy.root}</span>, on the branch <span className="mono">{card.copy.branch}</span>.
              </span>
            )}
          </Field>
          <Field label="Ticket" hint="The ticket this is for in a tracker such as Linear, by its web address. Agents with that tracker’s tools use it to keep the two in step.">
            <input className="mono" spellCheck={false} placeholder="https://linear.app/…" value={draft.ticket ?? ''} onChange={(e) => change({ ticket: e.target.value.trim() || null })} />
          </Field>
          <Field label="Permissions" hint={run?.live ? 'A change here reaches the agents at work as they run. It can be made beside the message box too.' : undefined}>
            <select value={draft.permission_mode} onChange={(e) => change({ permission_mode: e.target.value as CardDraft['permission_mode'] })}>
              {permissionChoices(kindOf(providers, team.provider)).map((choice) => (
                <option key={choice.mode} value={choice.mode}>
                  {choice.line}
                </option>
              ))}
            </select>
          </Field>
          <div className="field">
            <span className="field-label">Workflow</span>
            <span className="field-hint">
              {team.choose_workflow
                ? 'When this feature is started, its architect chooses which of your workflows it follows, and says which and why. The team here is then replaced by that workflow’s.'
                : from
                  ? `This team was laid out by your workflow “${from.name}”. It is this feature’s own now: changing it here does not change the workflow.`
                  : 'A team that works well can be kept as a workflow, to follow in other features.'}
            </span>
            <span>
              <Button small icon={<Workflow size={13} />} disabled={!laidOut} title={laidOut ? undefined : 'There is nothing to keep yet: add workers or stages first.'} onClick={() => open({ kind: 'workflow', id: null, from: team })}>
                Save this team as a workflow
              </Button>
            </span>
          </div>
    </>
  );
}

interface TeamDesignerProps {
  team: TeamDesign;
  setTeam(team: TeamDesign): void;
  selected: Part;
  select(part: Part): void;
  /** What stands beside the team: a feature's brief, or what a workflow is called and is for. */
  children: ReactNode;
  /** Said under the choice of provider, such as what changing it would leave behind. */
  providerNote?: ReactNode;
  /** What the architect's extra instructions are added to. */
  instructionsHint?: string;
}

/**
 * A team drawn as a tree and edited part by part: the architect, its workers, the stages they
 * work in, and the agents it uses from the library. A feature's team and a workflow's are both
 * designed here.
 */
export function TeamDesigner({ team, setTeam, selected, select, children, providerNote, instructionsHint }: TeamDesignerProps) {
  const split = useTreeSplit('arbor.treeShare.design', 0.5);
  const providers = useStore((s) => s.providers);
  const library = useStore((s) => s.agents);
  const open = useStore((s) => s.open);
  const workers = team.workers;
  // The agents this team uses from the library, and the ones of them that wrap the work up.
  const used = usedAgents(team, library);
  const closers = used.filter((agent) => wrapsUp(team, agent));
  const editing = typeof selected === 'number' ? workers[selected] : undefined;
  const stageAt = typeof selected === 'object' && 'stage' in selected ? selected.stage : -1;
  const staging = team.stages[stageAt];
  const borrowed = typeof selected === 'object' && 'agent' in selected ? used.find((agent) => agent.id === selected.agent) : undefined;
  /** How a library agent runs in this feature, in a few words. */
  const runsHere = (agent: (typeof used)[number]) =>
    runByArbor(agent, team.provider) ? agentRunsOn(agent, providers) : runsOn(agent.provider === null ? null : agent.model, agent.provider === null ? null : agent.effort, 'same as architect');
  const provider = providers.find((p) => p.id === team.provider);
  const models = provider?.models ?? [];
  const usual = usualModel(models);
  // The model the architect would run on, when it is one the provider has told us about.
  const leading = team.architect_model ? findModel(models, team.architect_model) : usual;
  // A worker that runs on another provider chooses among that provider's models, and with
  // none chosen gets that provider's usual one rather than the architect's.
  const elsewhere = editing?.runs_on && editing.runs_on !== team.provider ? providers.find((p) => p.id === editing.runs_on) : undefined;
  // Or on a model of the person's own computer, which is chosen among those set up.
  const local = useStore((s) => s.local.models);
  // Or the whole team is led by one, and its workers run on local models too unless set elsewhere.
  const leadLocal = team.provider === LOCAL;
  const onLocal = editing?.runs_on === LOCAL;
  const localWorker = onLocal || (leadLocal && !elsewhere);
  const workerModels = elsewhere ? elsewhere.models : models;
  const workerLeading = elsewhere ? usualModel(workerModels) : leading;

  const items: TreeItem[] = [
    {
      id: 'architect',
      parent: null,
      children: [...workers.map((_, i) => `w${i}`), ...used.map((agent) => `l${agent.id}`), 'add'],
      title: 'architect',
      role: null,
      model: runsOn(team.architect_model, team.architect_effort, leadLocal ? 'no local model chosen' : defaultLine(usual).toLowerCase()),
      state: 'idle',
      status: workers.length + used.length ? 'Plans the work and delegates it' : 'Decides what help it needs',
    },
    ...workers.map((worker, i) => ({
      id: `w${i}`,
      parent: 'architect',
      children: [],
      title: worker.name || 'unnamed',
      role: null,
      // One that runs elsewhere says where: that is the first thing to know about it.
      model:
        worker.runs_on && worker.runs_on !== team.provider
          ? `${shortProvider(providers, worker.runs_on)} · ${runsOn(worker.model, worker.effort, 'default model')}`
          : runsOn(worker.model, worker.effort, 'same as architect'),
      state: 'planned' as const,
      status: worker.description || 'Needs a description',
    })),
    ...used.map((agent) => ({
      id: `l${agent.id}`,
      parent: 'architect',
      children: [],
      title: agent.name,
      role: null,
      model: runsHere(agent),
      state: 'planned' as const,
      status: agent.description,
    })),
    { id: 'add', parent: 'architect', children: [], title: 'Add a worker', role: null, model: null, state: 'add', status: '' },
  ];

  // With stages, each worker is drawn in its stage, and those in none are kept together. The
  // library agents that wrap the work up have a stage of their own, after the team's last.
  const inStage = (stage: number | null) => [
    ...workers.flatMap((worker, i) => (stageOf(team, worker.name) === stage ? [`w${i}`] : [])),
    ...used.flatMap((agent) => (!closers.includes(agent) && stageOf(team, agent.name) === stage ? [`l${agent.id}`] : [])),
  ];
  const lanes: TreeLane[] =
    team.stages.length === 0 && closers.length === 0
      ? []
      : [
          ...team.stages.map((stage, at) => ({
            id: `stage:${at}`,
            title: `${at + 1} · ${stage.name || 'unnamed'}`,
            members: inStage(at),
            empty: 'The architect does this stage itself',
            backTo: stage.back_to !== null ? `stage:${stage.back_to}` : undefined,
            backNote: `back if problems · up to ${times(stage.max_rounds)}`,
            backRounds: stage.max_rounds,
          })),
          ...(closers.length > 0
            ? [{ id: 'closing', title: `${team.stages.length + 1} · ${CLOSING_STAGE}`, note: 'from your library', members: closers.map((agent) => `l${agent.id}`) }]
            : []),
          { id: 'loose', title: 'Any time', note: 'not in a stage', members: [...inStage(null), 'add'], loose: true },
        ];

  const onSelect = (id: string) => {
    if (id === 'add') {
      addWorker();
    } else if (id.startsWith('stage:')) {
      select({ stage: Number(id.slice(6)) });
    } else if (/^l\d+$/.test(id)) {
      select({ agent: Number(id.slice(1)) });
    } else if (id !== 'loose' && id !== 'closing') {
      select(id === 'architect' ? 'architect' : Number(id.slice(1)));
    }
  };
  const editWorker = (patch: Partial<Role>) => {
    if (typeof selected !== 'number' || !editing) return;
    const next = { ...team, workers: workers.map((worker, i) => (i === selected ? { ...worker, ...patch } : worker)) };
    // Its stage knows it by name, so the name there changes with it.
    setTeam(patch.name !== undefined && patch.name !== editing.name ? renameInStages(next, editing.name, patch.name) : next);
  };
  const problem = teamProblem(team, library);
  const advice = problem ? null : teamAdvice(team);

  /** The stage a band of the picture is, or null for one that is not a stage of the team's own. */
  const stageIn = (lane: string | null | undefined) => (lane?.startsWith('stage:') ? Number(lane.slice(6)) : null);
  const addWorker = (lane?: string) => {
    const worker = newWorker(workers, kindOf(providers, team.provider));
    setTeam(placeWorker({ ...team, workers: [...workers, worker] }, worker.name, stageIn(lane)));
    select(workers.length);
  };
  // What changing the team in the picture itself does.
  const design: TreeDesign = {
    places: placesOf(team),
    onPlaces: (places) => setTeam(withPlaces(team, places)),
    onAssign: (id, lane) => {
      const name = id.startsWith('w') ? workers[Number(id.slice(1))]?.name : used.find((agent) => `l${agent.id}` === id)?.name;
      if (name !== undefined && stageOf(team, name) !== stageIn(lane)) setTeam(placeWorker(team, name, stageIn(lane)));
    },
    onFollow: (from, to) => {
      const moved = stageAfter(team, stageIn(to)!, stageIn(from));
      setTeam(moved.team);
      select({ stage: moved.at });
    },
    onBack: (from, to) => {
      setTeam(editStage(team, stageIn(from)!, { back_to: stageIn(to) }));
      select({ stage: stageIn(from)! });
    },
    onRounds: (from, rounds) => {
      setTeam(editStage(team, stageIn(from)!, { max_rounds: Math.min(MOST_ROUNDS, Math.max(1, rounds)) }));
      select({ stage: stageIn(from)! });
    },
    onAddStage: (after, at) => {
      const added = addStage(team, at ? [Math.round(at.x), Math.round(at.y)] : undefined);
      // One pulled out of a stage comes straight after it.
      const moved = after === undefined ? { team: added, at: team.stages.length } : stageAfter(added, team.stages.length, stageIn(after));
      setTeam(moved.team);
      select({ stage: moved.at });
    },
    onAddWorker: addWorker,
    onOrganize: () => setTeam(withPlaces(team, {})),
  };

  return (
    <div className="feature-body is-designing" ref={split.body} style={split.style}>
      <section className="tree-pane" aria-label="Team">
        <AgentTree
          items={items}
          root="architect"
          lanes={lanes}
          selected={editing ? `w${selected}` : borrowed ? `l${borrowed.id}` : staging ? `stage:${stageAt}` : 'architect'}
          onSelect={onSelect}
          design={design}
        />
      </section>
      <TreeSplitter split={split} />

      <section className="design-pane">
        <div className="design-col">{children}</div>

        <div className="design-col">
          {editing ? (
            <>
              <div className="design-col-head">
                <h2>Worker</h2>
                <Button
                  small
                  variant="ghost"
                  icon={<UserMinus size={13} />}
                  onClick={() => {
                    setTeam({ ...placeWorker(team, editing.name, null), workers: workers.filter((_, i) => i !== selected) });
                    select('architect');
                  }}
                >
                  Remove
                </Button>
              </div>
              <div className="row row-top">
                <Field label="Name">
                  <input className="mono" spellCheck={false} value={editing.name} onChange={(e) => editWorker({ name: e.target.value })} />
                </Field>
                {team.stages.length > 0 && (
                  <Field label="Stage">
                    <select
                      value={stageOf(team, editing.name) ?? ''}
                      onChange={(e) => setTeam(placeWorker(team, editing.name, e.target.value === '' ? null : Number(e.target.value)))}
                    >
                      <option value="">Any time (not in a stage)</option>
                      {team.stages.map((stage, at) => (
                        <option key={at} value={at}>
                          {at + 1} · {stage.name}
                        </option>
                      ))}
                    </select>
                  </Field>
                )}
              </div>
              {(providers.length > 1 || local.length > 0 || onLocal) && (
                <Field
                  label="Runs on"
                  hint={
                    localWorker
                      ? 'Arbor runs this worker itself, on a model on your own computer, and the architect hands it tasks through Arbor. It costs none of your subscription, and is far less capable than a provider’s model: give it work that is small and spelled out.'
                      : elsewhere
                      ? `Arbor runs this worker as an agent of its own on ${elsewhere.label}, and the architect hands it tasks through Arbor. It uses that account's limits, not the team's.`
                      : 'A worker can run on another provider than the team: a second opinion, or a cheaper pair of hands.'
                  }
                >
                  <select
                    value={onLocal && !leadLocal ? LOCAL : (elsewhere?.id ?? '')}
                    // Models and effort levels mean nothing across providers, so they go.
                    onChange={(e) => editWorker({ runs_on: e.target.value || null, model: e.target.value === LOCAL ? (local[0]?.name ?? null) : null, effort: null })}
                  >
                    <option value="">The team's own ({provider?.label ?? providerLabel(providers, team.provider)})</option>
                    {inOrder(providers)
                      .filter((p) => p.id !== team.provider)
                      .map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.label}
                          {p.needs_sign_in ? ' (not signed in)' : p.status === 'unavailable' ? ' (not set up)' : ''}
                        </option>
                      ))}
                    {(local.length > 0 || onLocal) && !leadLocal && <option value={LOCAL}>A local model</option>}
                  </select>
                </Field>
              )}
              {localWorker ? (
              <div className="row row-top">
                <Field label="Model">
                  <select value={editing.model ?? ''} onChange={(e) => editWorker({ model: e.target.value || null })}>
                    {leadLocal ? <option value="">Same as architect</option> : editing.model === null && <option value="">Choose one</option>}
                    {local.map((model) => (
                      <option key={model.id} value={model.name}>
                        {model.name} ({model.model}){model.enabled ? '' : ' (switched off)'}
                      </option>
                    ))}
                    {editing.model !== null && !local.some((model) => model.name === editing.model) && <option value={editing.model}>{editing.model} (no longer set up)</option>}
                  </select>
                </Field>
                <Field label="Effort" hint="How hard it thinks, for a model that reasons before it answers. Left alone, it is as the model is set under Local models.">
                  <LocalEffortPicker model={editing.model ?? (leadLocal ? team.architect_model : null)} value={editing.effort} onChange={(effort) => editWorker({ effort })} />
                </Field>
              </div>
              ) : (
              <div className="row row-top">
                <Field label="Model">
                  <ModelPicker
                    models={workerModels}
                    value={editing.model}
                    unset={elsewhere ? defaultLine(usualModel(workerModels)) : 'Same as architect'}
                    onChange={(model) => editWorker({ model, effort: effortOn(workerModels, model, editing.effort, workerLeading) })}
                  />
                </Field>
                <Field label="Effort" hint="How hard it thinks. More is slower and uses more of your limits.">
                  <EffortPicker models={workerModels} model={editing.model} inherited={workerLeading} value={editing.effort} onChange={(effort) => editWorker({ effort })} />
                </Field>
              </div>
              )}
              <Field label="When to use it" hint="The architect reads this to decide what to hand over.">
                <SpeechArea rows={3} value={editing.description} onValue={(description) => editWorker({ description })} />
              </Field>
              <Field label="Its instructions" hint="Standing instructions for this worker. It sees these and the architect's brief, nothing else.">
                <SpeechArea rows={5} value={editing.instructions} onValue={(instructions) => editWorker({ instructions })} />
              </Field>
            </>
          ) : borrowed ? (
            <>
              <div className="design-col-head">
                <h2>From your library</h2>
                <Button
                  small
                  variant="ghost"
                  icon={<UserMinus size={13} />}
                  onClick={() => {
                    setTeam(withAgent(team, borrowed, false));
                    select('architect');
                  }}
                >
                  Take off this team
                </Button>
              </div>
              <p className="design-note">
                <span className="mono">{borrowed.name}</span> is kept in your library and joins this team as it stands there each time the feature is started. What it is told and what it runs on are changed in the library, for every feature at once.
              </p>
              <Field label="When to use it">
                <p className="design-note">{borrowed.description}</p>
              </Field>
              <Field
                label="Runs on"
                hint={
                  borrowed.provider === LOCAL
                    ? 'Arbor runs it itself, on a model on your own computer, and the architect hands it tasks through Arbor. It shows in the tree like any worker, and costs none of your subscription.'
                    : runByArbor(borrowed, team.provider)
                    ? 'This feature runs on another provider, so Arbor runs it as an agent of its own there and the architect hands it tasks through Arbor. It shows in the tree like any worker, and uses that account’s limits, not the team’s.'
                    : 'One of the architect’s own workers in this feature.'
                }
              >
                <p className="design-note">{runsHere(borrowed)}</p>
              </Field>
              <Field label="Stage" hint={wrapsUp(team, borrowed) ? `It wraps the work up: its stage, ${CLOSING_STAGE}, comes after the team’s last, and the feature is not handed to you before it has run.` : undefined}>
                <select
                  value={stageOf(team, borrowed.name) ?? ''}
                  disabled={team.stages.length === 0}
                  onChange={(e) => setTeam(placeWorker(team, borrowed.name, e.target.value === '' ? null : Number(e.target.value)))}
                >
                  <option value="">{borrowed.place === 'at_end' ? `At the end (${CLOSING_STAGE})` : 'Any time (not in a stage)'}</option>
                  {team.stages.map((stage, at) => (
                    <option key={at} value={at}>
                      {at + 1} · {stage.name}
                    </option>
                  ))}
                </select>
              </Field>
              {borrowed.instructions && (
                <Field label="Its instructions">
                  <textarea readOnly rows={5} value={borrowed.instructions} />
                </Field>
              )}
              <span>
                <Button small icon={<Bot size={13} />} onClick={() => open({ kind: 'agents' })}>
                  Change it in the library
                </Button>
              </span>
            </>
          ) : staging ? (
            <>
              <div className="design-col-head">
                <h2>Stage {stageAt + 1}</h2>
                <span className="design-col-tools">
                  <Button small variant="ghost" icon={<ArrowUp size={13} />} disabled={stageAt === 0} title="Move this stage earlier" onClick={() => { setTeam(moveStage(team, stageAt, -1)); select({ stage: stageAt - 1 }); }} />
                  <Button small variant="ghost" icon={<ArrowDown size={13} />} disabled={stageAt === team.stages.length - 1} title="Move this stage later" onClick={() => { setTeam(moveStage(team, stageAt, 1)); select({ stage: stageAt + 1 }); }} />
                  <Button
                    small
                    variant="ghost"
                    icon={<Trash2 size={13} />}
                    onClick={() => {
                      setTeam(removeStage(team, stageAt));
                      select('architect');
                    }}
                  >
                    Remove
                  </Button>
                </span>
              </div>
              <Field label="Name">
                <input value={staging.name} onChange={(e) => setTeam(editStage(team, stageAt, { name: e.target.value }))} />
              </Field>
              <div className="field">
                <span className="field-label">Workers in this stage</span>
                <span className="design-note mono">{staging.workers.join(', ') || 'None: the architect does this stage itself.'}</span>
                <span className="field-hint">Drag a worker onto the stage in the picture to put it here, or press + on the stage for a new one. Drag it onto “Any time” to take it off. They work side by side.</span>
              </div>
              <div className="row row-top">
                <Field label="If it finds problems" hint="Going back is how a team improves its own work: review, fix, review again. In the picture: pull a line from the dot underneath this stage onto an earlier one.">
                  <select
                    value={staging.back_to ?? ''}
                    disabled={stageAt === 0}
                    onChange={(e) => setTeam(editStage(team, stageAt, { back_to: e.target.value === '' ? null : Number(e.target.value) }))}
                  >
                    <option value="">{stageAt === 0 ? 'Nothing before it to go back to' : 'Carry on to the next stage'}</option>
                    {team.stages.slice(0, stageAt).map((stage, at) => (
                      <option key={at} value={at}>
                        Go back to {at + 1} · {stage.name}
                      </option>
                    ))}
                  </select>
                </Field>
                {staging.back_to !== null && (
                  <Field label="At most" hint="Times it may send the work back. Also − and + on the line in the picture.">
                    <input
                      type="number"
                      min={1}
                      max={MOST_ROUNDS}
                      value={staging.max_rounds}
                      onChange={(e) => setTeam(editStage(team, stageAt, { max_rounds: Math.min(MOST_ROUNDS, Math.max(1, Math.round(Number(e.target.value)) || 1)) }))}
                    />
                  </Field>
                )}
              </div>
            </>
          ) : (
            <>
              <h2>Architect</h2>
              <p className="design-note">
                The agent you talk to. It plans the work and hands isolated tasks to the workers below it
                {workers.length === 0 && ', or to helpers of its own choosing when there are none'}.
              </p>
              {(providers.length > 1 || usableLocal(local).length > 0 || leadLocal) && (
                <div className="field">
                  <label className="field">
                    <span className="field-label">Runs on</span>
                    <select value={team.provider} onChange={(e) => setTeam(moveLead(team, providers, e.target.value, local))}>
                      {inOrder(providers).map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.label}
                          {p.needs_sign_in ? ' (not signed in)' : p.status === 'unavailable' ? ' (not set up)' : p.account ? `: ${p.account}` : ''}
                        </option>
                      ))}
                      {(usableLocal(local).length > 0 || leadLocal) && <option value={LOCAL}>A local model</option>}
                      {!provider && !leadLocal && <option value={team.provider}>{team.provider} (not available)</option>}
                    </select>
                    <span className="field-hint">
                      {leadLocal
                        ? 'Arbor runs the architect itself on a model on your own computer, and its workers run on local models too unless set to another provider. It costs none of your subscription.'
                        : 'The whole team runs on this account: the workers are its own sub-agents.'}
                    </span>
                  </label>
                  <ProviderProblem provider={provider} />
                  {providerNote}
                </div>
              )}
              {leadLocal ? (
              <div className="row row-top">
                <Field label="Model">
                  <LocalPicker value={team.architect_model} onChange={(model) => setTeam({ ...team, architect_model: model })} />
                </Field>
                <Field label="Effort" hint="How hard it thinks, for a model that reasons before it answers. Left alone, it is as the model is set under Local models.">
                  <LocalEffortPicker model={team.architect_model} value={team.architect_effort} onChange={(effort) => setTeam({ ...team, architect_effort: effort })} />
                </Field>
              </div>
              ) : (
              <div className="row row-top">
                <Field label="Model">
                  <ModelPicker
                    models={models}
                    value={team.architect_model}
                    unset={defaultLine(usual)}
                    onChange={(model) => setTeam({ ...team, architect_model: model, architect_effort: effortOn(models, model, team.architect_effort, usual) })}
                  />
                </Field>
                <Field label="Effort" hint="How hard it thinks. More is slower and uses more of your limits.">
                  <EffortPicker
                    models={models}
                    model={team.architect_model}
                    inherited={usual}
                    value={team.architect_effort}
                    onChange={(effort) => setTeam({ ...team, architect_effort: effort })}
                  />
                </Field>
              </div>
              )}
              <p className="design-note">{leadLocal ? 'A local model is far less capable than a provider’s: keep the work it leads small and spelled out.' : 'Use your most capable model here; workers can run on cheaper ones.'}</p>
              {workers.length > 0 && leading && !leading.delegates && (
                <p className="field-problem">
                  {leading.label} cannot start workers, so on it the architect would do everything itself. Pick another model for the architect, or remove the workers.
                </p>
              )}
              <Field label="Extra instructions" hint={instructionsHint ?? "Optional. Added to this feature's system prompt, after what every session is told and what the architect is told about leading its team."}>
                <SpeechArea
                  rows={5}
                  value={team.architect_instructions ?? ''}
                  onValue={(instructions) => setTeam({ ...team, architect_instructions: instructions || null })}
                />
              </Field>
            </>
          )}
          {!editing && !staging && !borrowed && library.length > 0 && (
            <div className="field">
              <span className="field-label">From your library</span>
              <div className="library-picks">
                {library.map((agent) => (
                  <label key={agent.id} className="library-pick" title={agent.description}>
                    <input type="checkbox" checked={used.includes(agent)} onChange={(e) => setTeam(withAgent(team, agent, e.target.checked))} />
                    <span className="library-pick-what">
                      <span className="mono">{agent.name}</span>
                      {agent.description}
                    </span>
                    <span className="library-pick-runs">{agent.place === 'at_end' ? 'at the end' : ''}</span>
                  </label>
                ))}
              </div>
              <span className="field-hint">Agents you keep under Agents, to use in any feature. The ticked ones are in this team; click one in the tree for how it runs here.</span>
            </div>
          )}
          {!editing && !staging && !borrowed && (
            <div className="field stages">
              <span className="field-label">Stages</span>
              {team.stages.map((stage, at) => (
                <button type="button" key={at} className="stage-row" onClick={() => select({ stage: at })}>
                  <span className="stage-row-name">
                    {at + 1} · {stage.name || 'unnamed'}
                  </span>
                  <span className="stage-row-who">{stage.workers.join(', ') || 'architect'}</span>
                  {stage.back_to !== null && team.stages[stage.back_to] && <span className="stage-row-back">↺ {team.stages[stage.back_to].name}</span>}
                </button>
              ))}
              <span>
                <Button small icon={<Plus size={13} />} onClick={() => { setTeam(addStage(team)); select({ stage: team.stages.length }); }}>
                  Add a stage
                </Button>
              </span>
              <span className="field-hint">
                {team.stages.length > 0
                  ? 'Stages run in this order, and the workers in a stage run side by side. In the picture, pull a line from the dot at the side of a stage onto the one that comes next, and from the dot underneath it onto an earlier one it sends the work back to. Let go anywhere on the stage. Arbor holds the feature back from Review until the last stage has seen the finished work.'
                  : 'Without stages the architect decides who works when. Add stages to set the order yourself, such as build, then review, then back to build while the review finds problems.'}
              </span>
            </div>
          )}
          {problem && <p className="design-problem">{problem}</p>}
          {advice && <span className="field-hint">{advice}</span>}
        </div>
      </section>
    </div>
  );
}
