import { useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from 'react';
import { Archive, Bot, CalendarClock, Coins, Folder, MessagesSquare, Plus, Radar, Settings, SquareKanban, Workflow } from 'lucide-react';
import { isShown, limitsOf, type Limit } from '../limits';
import { projectsOf } from '../projects';
import { useStore } from '../store';
import type { Card, Column } from '../types';
import { inOrder } from '../team';
import { Computers } from './Phone';
import { useSettings } from './Settings';
import { Rename, ToneDot, backgroundLine, renameCard, runTone, workingLine } from './ui';

// Where a session sits in the list, by the column its card is in. A card moves to Review by
// itself once its agents hand the work back.
const SESSION_ORDER: Record<Column, number> = { review: 0, in_progress: 1, backlog: 2, done: 3 };

export function Sidebar() {
  const cards = useStore((s) => s.cards);
  const runs = useStore((s) => s.runs);
  const view = useStore((s) => s.view);
  const open = useStore((s) => s.open);
  const project = useStore((s) => s.project);
  const added = useStore((s) => s.addedProjects);
  const openProject = useStore((s) => s.openProject);
  const addProject = useStore((s) => s.addProject);
  const pickFolder = useStore((s) => s.backend?.pickFolder);
  const projects = projectsOf(cards, added, project);
  const providers = useStore((s) => s.providers);
  const account = useStore((s) => s.account);
  const usage = useStore((s) => s.usage);
  const limitsShown = useStore((s) => s.limitsShown);
  // The accounts that report limits the person has not asked to be left out: the foot is theirs.
  const metered = inOrder(providers)
    .map((provider) => ({ provider, limits: limitsOf(usage[provider.id]).filter((limit) => isShown(limitsShown, provider.id, limit)) }))
    .filter((each) => each.provider.status !== 'unavailable' && each.limits.length > 0);
  // Whether anything that is set up needs the person: a key that is missing, an account signed out.
  const settings = useSettings();
  const attention = [...settings.arbor, ...settings.accounts].some((setting) => setting.alert);
  const scheduled = useStore((s) => s.schedules.filter((schedule) => schedule.enabled && !schedule.trial).length);
  const watching = useStore((s) => s.watches.filter((watch) => watch.enabled).length);
  const library = useStore((s) => s.agents.length);
  const workflows = useStore((s) => s.workflows.length);
  const archivedCount = useStore((s) => s.archived.length);
  const chatCount = useStore((s) => s.chats.length);
  const unreadChats = useStore((s) => s.unreadChats.length);

  // What has agents attached: what is ready for the person to review first, then what is being
  // worked on, and what is done last. Within each, in the order it was created.
  // A scheduled run is listed only while it is at work; finished ones are reached from the
  // schedule's reports.
  const runCards = useStore((s) => s.runCards);
  // A chat is listed only while its model is answering or waiting to be allowed something:
  // the chats themselves are kept under Chat, and would fill this list otherwise.
  const chats = useStore((s) => s.chats);
  const send = useStore((s) => s.send);
  // The session whose name is being typed over, if any.
  const [renaming, setRenaming] = useState<number | null>(null);
  const rename = (card: Card, title: string | null) => {
    setRenaming(null);
    if (title !== null) send(renameCard(card, title));
  };
  const busy = (id: number) => runs[id]?.live && (runs[id].status === 'working' || runs[id].approvals.length > 0);
  const sessions = [...cards, ...runCards.filter((card) => runs[card.id]?.live), ...chats.filter((card) => busy(card.id))]
    .filter((card) => runs[card.id])
    .sort((a, b) => SESSION_ORDER[a.column] - SESSION_ORDER[b.column] || a.id - b.id);
  // A schedule's agent at work belongs to no feature, and is a session all the same for as long
  // as it runs.
  const schedules = useStore((s) => s.schedules);
  const agents = useStore((s) => s.agents);
  const flows = useStore((s) => s.workflows);
  const jobs = schedules.filter((schedule) => schedule.job && schedule.running && !schedule.running.card);

  // The list of projects and the foot can each be made taller or shorter by dragging the line
  // beside it. Whatever room they are given comes out of the sessions, which never go below
  // their own least height.
  const navRef = useRef<HTMLElement>(null);
  const sessionsRef = useRef<HTMLDivElement>(null);
  const footRef = useRef<HTMLDivElement>(null);
  const navHeight = useDragHeight('arbor-side-nav', NAV_MIN, navRef, sessionsRef, 1);
  const footHeight = useDragHeight('arbor-side-foot-small', FOOT_MIN, footRef, sessionsRef, -1);

  return (
    <aside className="sidebar">
      <div className="brand">
        <Logo />
        <span>Arbor</span>
      </div>

      {/* On a phone this part is the one list that scrolls; in the window it is not a box at all. */}
      <div className="side-main">
      <Computers />
      <nav className="nav" ref={navRef} style={navHeight.style}>
        <button
          type="button"
          className={`nav-item ${view.kind === 'board' && project === null ? 'is-active' : ''}`}
          title="Every project's features on one board"
          onClick={() => openProject(null)}
        >
          <SquareKanban size={16} />
          <span>Board</span>
          <span className="nav-count">{cards.length}</span>
        </button>
        {/* One board per folder, listed even when there is only one. */}
        <div className="nav-projects">
          {projects.map((p) => (
            <button
              type="button"
              key={p.folder}
              className={`nav-item is-sub ${view.kind === 'board' && project === p.folder ? 'is-active' : ''}`}
              title={p.folder}
              onClick={() => openProject(p.folder)}
            >
              <Folder size={14} />
              <span className="nav-name">{p.name}</span>
              <span className="nav-count">{p.cards}</span>
            </button>
          ))}
        </div>
        {pickFolder && (
          <button
            type="button"
            className="nav-item is-sub is-quiet"
            title="Choose a folder. It gets a board of its own."
            onClick={async () => {
              const folder = await pickFolder();
              if (folder) addProject(folder);
            }}
          >
            <Plus size={14} />
            <span>Add project</span>
          </button>
        )}
        <button type="button" className={`nav-item ${view.kind === 'chat' ? 'is-active' : ''}`} title="Talk something over with a model. Nothing is built until you make a feature of it." onClick={() => open({ kind: 'chat' })}>
          <MessagesSquare size={16} />
          <span>Chat</span>
          {unreadChats > 0 && <span className="nav-unread" title={unreadChats === 1 ? 'A chat was answered since you last looked' : `${unreadChats} chats were answered since you last looked`} />}
          {chatCount > 0 && <span className="nav-count">{chatCount}</span>}
        </button>
        <button type="button" className={`nav-item ${view.kind === 'schedules' ? 'is-active' : ''}`} onClick={() => open({ kind: 'schedules' })}>
          <CalendarClock size={16} />
          <span>Schedules</span>
          {scheduled > 0 && <span className="nav-count">{scheduled}</span>}
        </button>
        <button type="button" className={`nav-item ${view.kind === 'watches' ? 'is-active' : ''}`} title="Something read every so often, and what is new in it sorted by a model" onClick={() => open({ kind: 'watches' })}>
          <Radar size={16} />
          <span>Watches</span>
          {watching > 0 && <span className="nav-count">{watching}</span>}
        </button>
        <button
          type="button"
          className={`nav-item ${view.kind === 'agents' ? 'is-active' : ''}`}
          title="Agents you design once and use in any feature"
          onClick={() => open({ kind: 'agents' })}
        >
          <Bot size={16} />
          <span>Agents</span>
          {library > 0 && <span className="nav-count">{library}</span>}
        </button>
        <button
          type="button"
          className={`nav-item ${view.kind === 'workflows' || view.kind === 'workflow' ? 'is-active' : ''}`}
          title="Ways of laying work out that you define once and follow in any feature"
          onClick={() => open({ kind: 'workflows' })}
        >
          <Workflow size={16} />
          <span>Workflows</span>
          {workflows > 0 && <span className="nav-count">{workflows}</span>}
        </button>
        <button type="button" className={`nav-item ${view.kind === 'archive' ? 'is-active' : ''}`} title="Features that are done and off the board, to look back through" onClick={() => open({ kind: 'archive' })}>
          <Archive size={16} />
          <span>Archive</span>
          {archivedCount > 0 && <span className="nav-count">{archivedCount}</span>}
        </button>
        <button type="button" className={`nav-item ${view.kind === 'spend' ? 'is-active' : ''}`} title="What every feature’s agents used: how much, on which models, and how much the workers took" onClick={() => open({ kind: 'spend' })}>
          <Coins size={16} />
          <span>Spend</span>
        </button>
        <button type="button" className={`nav-item ${view.kind === 'settings' ? 'is-active' : ''}`} title="The system prompt, MCP servers, local models, dictation, your phone and your accounts" onClick={() => open({ kind: 'settings' })}>
          <Settings size={16} />
          <span>Settings</span>
          {attention && <span className="nav-unread is-alert" title="Something here needs you" />}
        </button>
      </nav>

      <Splitter drag={navHeight} label="Drag to make the part above taller or shorter. Double-click to fit it again." />
      <div className="side-label">Sessions</div>
      {/* Once something beside them has been dragged, the sessions keep only their own least
          height rather than a share of the window, so that the drag has room to go. */}
      <div className="sessions" ref={sessionsRef} style={navHeight.style || footHeight.style ? { minHeight: SESSIONS_MIN } : undefined}>
        {sessions.length === 0 && jobs.length === 0 && <p className="side-empty">Features you start show up here with their agents, and chats while they are being answered.</p>}
        {jobs.map((schedule) => (
          <button
            type="button"
            key={`schedule-${schedule.id}`}
            className={`session ${view.kind === 'schedules' ? 'is-active' : ''}`}
            title={schedule.trial ? 'A workflow run from its page, at work. Open the workflow.' : 'A schedule’s agent at work. Open the schedules.'}
            onClick={() => open(schedule.trial && schedule.job?.workflow != null ? { kind: 'workflow', id: schedule.job.workflow } : { kind: 'schedules' })}
          >
            <span className="session-mark">
              <ToneDot tone="working" />
            </span>
            <span className="session-text">
              <span className="session-title">{schedule.trial ? `Run of ${flows.find((w) => w.id === schedule.job?.workflow)?.name ?? 'a workflow'}` : (agents.find((agent) => agent.id === schedule.job?.agent)?.name ?? schedule.question)}</span>
              <span className="session-detail">{schedule.running?.doing ?? schedule.question}</span>
            </span>
            <CalendarClock size={12} className="session-kind" />
          </button>
        ))}
        {sessions.map((card) => {
          const run = runs[card.id];
          const done = card.column === 'done';
          const tone = runTone(run, done);
          const detail =
            tone === 'approval'
              ? `Approve ${run.approvals[0].tool}?`
              : tone === 'working'
                ? workingLine(run)
                : tone === 'background'
                  ? backgroundLine(run)
                  : tone === 'interrupted'
                    ? 'Cut off when Arbor closed. Continue?'
                    : (run.headline ?? (tone === 'ended' ? (done ? 'Done' : 'Stopped') : 'Waiting for you'));
          const active = (view.kind === 'chat' || view.kind === 'feature') && view.kind === (card.chat ? 'chat' : 'feature') && view.card === card.id;
          if (renaming === card.id)
            return (
              <div key={card.id} className={`session ${active ? 'is-active' : ''}`}>
                <span className="session-mark">
                  <ToneDot tone={tone} />
                </span>
                <span className="session-text">
                  <Rename value={card.title} className="session-title" done={(title) => rename(card, title)} />
                  <span className={`session-detail ${tone === 'approval' ? 'tone-purple' : ''}`}>{detail}</span>
                </span>
              </div>
            );
          return (
            <button
              type="button"
              key={card.id}
              className={`session ${active ? 'is-active' : ''}`}
              title={card.chat ? 'A chat being answered. Open the chat. Double-click to rename it.' : 'Double-click to rename'}
              onClick={() => open({ kind: card.chat ? 'chat' : 'feature', card: card.id })}
              onDoubleClick={() => setRenaming(card.id)}
              onKeyDown={(e) => e.key === 'F2' && setRenaming(card.id)}
            >
              <span className="session-mark">
                <ToneDot tone={tone} />
              </span>
              <span className="session-text">
                <span className="session-title">{card.title}</span>
                <span className={`session-detail ${tone === 'approval' ? 'tone-purple' : ''}`}>{detail}</span>
              </span>
              {card.schedule != null && <CalendarClock size={12} className="session-kind" />}
              {card.watch != null && <Radar size={12} className="session-kind" />}
              {card.chat && <MessagesSquare size={12} className="session-kind" />}
              {run.nodes.length > 1 && <span className="session-agents">{run.nodes.length}</span>}
            </button>
          );
        })}
      </div>
      </div>

      {/* The foot is the usage limits alone, a small dial for each, side by side across its width. Everything that is set up is
          behind Settings above. */}
      {metered.length > 0 && (
        <>
          <Splitter drag={footHeight} label="Drag to make this part taller or shorter. Double-click to fit it again." />
          <div className="side-foot" ref={footRef} style={footHeight.style}>
            {metered.flatMap(({ provider, limits }) =>
              limits.map((limit) => <Dial key={`${provider.id}/${limit.name}`} limit={limit} account={provider.account ?? provider.label} of={limit.group ?? provider.label.split(' ')[0]} open={() => account(provider.id)} />),
            )}
          </div>
        </>
      )}
    </aside>
  );
}

/** The least height the boards and pages above the sessions are squeezed or dragged to. It scrolls below what it holds. */
const NAV_MIN = 150;
/** The least height the foot can be dragged to. */
const FOOT_MIN = 37;
/** The least the sessions are left with when something beside them is dragged taller. */
const SESSIONS_MIN = 132;

interface DragHeight {
  style: { height: number; minHeight: number } | undefined;
  start: (event: ReactPointerEvent<HTMLDivElement>) => void;
  reset: () => void;
}

function rememberedHeight(key: string): number | null {
  try {
    const kept = Number(localStorage.getItem(key));
    return Number.isFinite(kept) && kept > 0 ? kept : null;
  } catch {
    return null;
  }
}

function rememberHeight(key: string, height: number | null): void {
  try {
    if (height === null) localStorage.removeItem(key);
    else localStorage.setItem(key, String(Math.round(height)));
  } catch {
    // Nowhere to keep it: the part fits what it holds again next time.
  }
}

/**
 * A height set by dragging, kept from one start of Arbor to the next. `direction` is 1 when
 * dragging down makes the part taller, and -1 when dragging up does. Until it is dragged, the
 * part is as tall as what it holds.
 */
function useDragHeight(
  key: string,
  min: number,
  part: RefObject<HTMLElement | null>,
  sessions: RefObject<HTMLElement | null>,
  direction: 1 | -1,
): DragHeight {
  const [height, setHeight] = useState<number | null>(() => rememberedHeight(key));
  const start = (event: ReactPointerEvent<HTMLDivElement>) => {
    const element = part.current;
    if (!element || event.button !== 0) return;
    event.preventDefault();
    const handle = event.currentTarget;
    handle.setPointerCapture(event.pointerId);
    const from = event.clientY;
    const was = element.getBoundingClientRect().height;
    // As far as it can grow before the sessions would go below their least height.
    const room = Math.max(0, (sessions.current?.getBoundingClientRect().height ?? 0) - SESSIONS_MIN);
    // And no taller than what it holds.
    const max = Math.max(min, was + Math.min(room, element.scrollHeight - element.clientHeight));
    let now = was;
    const move = (e: PointerEvent) => {
      now = Math.min(max, Math.max(min, was + direction * (e.clientY - from)));
      setHeight(now);
    };
    const end = () => {
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', end);
      handle.removeEventListener('pointercancel', end);
      document.body.classList.remove('is-resizing-rows');
      rememberHeight(key, now);
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', end);
    handle.addEventListener('pointercancel', end);
    document.body.classList.add('is-resizing-rows');
  };
  const reset = () => {
    setHeight(null);
    rememberHeight(key, null);
  };
  return { style: height === null ? undefined : { height: Math.max(min, height), minHeight: min }, start, reset };
}

/** The line between two parts of the sidebar, which is dragged to move it. */
function Splitter({ drag, label }: { drag: DragHeight; label: string }) {
  return (
    <div
      className={`side-splitter ${drag.style ? 'is-set' : ''}`}
      role="separator"
      aria-orientation="horizontal"
      title={label}
      onPointerDown={drag.start}
      onDoubleClick={drag.reset}
    />
  );
}

/** When a limit starts over, in words: "in 3 hours", "on Tuesday". */
function resets(at: number | null): string {
  if (at === null) return '';
  const minutes = Math.round((at * 1000 - Date.now()) / 60_000);
  if (minutes <= 0) return '';
  if (minutes < 60) return `\nStarts over in ${minutes} minute${minutes === 1 ? '' : 's'}`;
  if (minutes < 24 * 60) return `\nStarts over in ${Math.round(minutes / 60)} hour${Math.round(minutes / 60) === 1 ? '' : 's'}`;
  return `\nStarts over on ${new Date(at * 1000).toLocaleDateString(undefined, { weekday: 'long', month: 'short', day: 'numeric' })}`;
}

// The dial's arc: two thirds of a circle about (30, 30), open at the bottom, from lower left
// over the top to lower right.
const ARC = 'M 9.2 42 A 24 24 0 1 1 50.8 42';

/**
 * How much of one limit is used: a small dial with a needle, the percent, and under it whose
 * limit it is. `of` is the account, or the maker of the models a limit of theirs is on.
 */
function Dial({ limit, account, of, open }: { limit: Limit; account: string; of: string; open: () => void }) {
  const used = Math.max(0, Math.min(limit.used, 100));
  const tone = limit.used >= 90 ? 'red' : limit.used >= 70 ? 'yellow' : 'accent';
  const name = limit.label.replace(/ limit$/, '');
  return (
    <button
      type="button"
      className={`dial dial-${tone}`}
      title={`${limit.used}% of your ${limit.group ? `${limit.group} ` : ''}${limit.label} is used${resets(limit.resets_at)}\n${account}\nClick for your accounts, and which limits are shown here.`}
      onClick={open}
    >
      <svg viewBox="0 0 60 48" width="24" height="19" aria-hidden="true">
        <path className="dial-track" d={ARC} />
        {/* The path is a hundred long by decree, so that the part drawn is the percent itself. */}
        {used > 0 && <path className="dial-fill" d={ARC} pathLength={100} strokeDasharray={`${used} 100`} />}
        {/* Straight up is half; the arc runs 120 degrees to either side of it. */}
        <g className="dial-needle" style={{ transform: `rotate(${(used - 50) * 2.4}deg)` }}>
          <line x1="30" y1="30" x2="30" y2="13" />
        </g>
        <circle className="dial-hub" cx="30" cy="30" r="4" />
      </svg>
      <span className="dial-text">
        <span className="dial-value">{limit.used}%</span>
        <span className="dial-label">
          {of} {name}
        </span>
      </span>
    </button>
  );
}

function Logo() {
  return (
    <svg width="22" height="22" viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <rect x="9" y="2.5" width="6" height="5" rx="1.6" fill="var(--accent)" />
      <rect x="2.5" y="16.5" width="6" height="5" rx="1.6" fill="var(--accent)" opacity="0.7" />
      <rect x="15.5" y="16.5" width="6" height="5" rx="1.6" fill="var(--accent)" opacity="0.7" />
      <path d="M12 7.5v4.2M5.5 16.5v-2.4a2.4 2.4 0 0 1 2.4-2.4h8.2a2.4 2.4 0 0 1 2.4 2.4v2.4" stroke="var(--accent)" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  );
}
