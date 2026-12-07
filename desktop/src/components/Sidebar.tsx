import { Fragment, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from 'react';
import { Archive, ArrowLeft, Bot, CalendarClock, Coins, Cpu, Folder, MessagesSquare, Mic, Plug, Plus, ScrollText, Settings, SquareKanban, Workflow } from 'lucide-react';
import { DICTATION_HERE, chosenModel, dictationProblem, useDictation } from '../dictation';
import { isShown, limitsOf } from '../limits';
import { projectsOf } from '../projects';
import { useStore } from '../store';
import type { Column } from '../types';
import { inOrder } from '../team';
import { Computers, PhoneRow } from './Phone';
import { ToneDot, runTone, workingLine } from './ui';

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
  const scheduled = useStore((s) => s.schedules.filter((schedule) => schedule.enabled && !schedule.trial).length);
  const library = useStore((s) => s.agents.length);
  const workflows = useStore((s) => s.workflows.length);
  const archivedCount = useStore((s) => s.archived.length);
  const chatCount = useStore((s) => s.chats.length);
  const unreadChats = useStore((s) => s.unreadChats.length);
  // A session that turned out to be billed per token, by provider. Worth knowing at a glance.
  const billed = new Set(cards.filter((card) => runs[card.id]?.info?.auth.kind === 'api_key').map((card) => card.team.provider));

  // What has agents attached: what is ready for the person to review first, then what is being
  // worked on, and what is done last. Within each, in the order it was created.
  // A scheduled run is listed only while it is at work; finished ones are reached from the
  // schedule's reports.
  const runCards = useStore((s) => s.runCards);
  // A chat is listed only while its model is answering or waiting to be allowed something:
  // the chats themselves are kept under Chat, and would fill this list otherwise.
  const chats = useStore((s) => s.chats);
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
  const projectsRef = useRef<HTMLDivElement>(null);
  const sessionsRef = useRef<HTMLDivElement>(null);
  const footRef = useRef<HTMLDivElement>(null);
  const projectsHeight = useDragHeight('arbor-side-projects', PROJECTS_MIN, projectsRef, sessionsRef, 1);
  // On a phone: whether the drawer shows the settings in place of the sessions.
  const [settings, setSettings] = useState(false);
  const footHeight = useDragHeight('arbor-side-foot', FOOT_MIN, footRef, sessionsRef, -1);

  return (
    <aside className={`sidebar ${settings ? 'is-settings' : ''}`}>
      <div className="brand">
        <Logo />
        <span>Arbor</span>
      </div>

      {/* On a phone this part is the one list that scrolls; in the window it is not a box at all. */}
      <div className="side-main">
      <Computers />
      <nav className="nav">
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
        {/* One board per folder, listed even when there is only one. The list scrolls by itself
            when it is long, so that it never pushes the sessions out of sight. */}
        <div className="nav-projects" ref={projectsRef} style={projectsHeight.style}>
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
      </nav>

      <Splitter drag={projectsHeight} label="Drag to make the list of projects taller or shorter. Double-click to fit it again." />
      <div className="side-label">Sessions</div>
      {/* Once something beside them has been dragged, the sessions keep only their own least
          height rather than a share of the window, so that the drag has room to go. */}
      <div className="sessions" ref={sessionsRef} style={projectsHeight.style || footHeight.style ? { minHeight: SESSIONS_MIN } : undefined}>
        {sessions.length === 0 && jobs.length === 0 && <p className="side-empty">Features you start show up here with their agents, and chats while they are being answered.</p>}
        {jobs.map((schedule) => (
          <button
            type="button"
            key={`schedule-${schedule.id}`}
            className={`session ${view.kind === 'schedules' ? 'is-active' : ''}`}
            title={schedule.trial ? 'A workflow’s test at work. Open the workflow.' : 'A schedule’s agent at work. Open the schedules.'}
            onClick={() => open(schedule.trial && schedule.job?.workflow != null ? { kind: 'workflow', id: schedule.job.workflow } : { kind: 'schedules' })}
          >
            <span className="session-mark">
              <ToneDot tone="working" />
            </span>
            <span className="session-text">
              <span className="session-title">{schedule.trial ? `Test of ${flows.find((w) => w.id === schedule.job?.workflow)?.name ?? 'a workflow'}` : (agents.find((agent) => agent.id === schedule.job?.agent)?.name ?? schedule.question)}</span>
              <span className="session-detail">{schedule.running?.doing ?? schedule.question}</span>
            </span>
            <CalendarClock size={12} className="session-kind" />
          </button>
        ))}
        {sessions.map((card) => {
          const run = runs[card.id];
          const tone = runTone(run);
          const detail =
            tone === 'approval'
              ? `Approve ${run.approvals[0].tool}?`
              : tone === 'working'
                ? workingLine(run)
                : tone === 'interrupted'
                  ? 'Cut off when Arbor closed. Continue?'
                  : (run.headline ?? (tone === 'ended' ? 'Stopped' : 'Waiting for you'));
          const active = (view.kind === 'chat' || view.kind === 'feature') && view.kind === (card.chat ? 'chat' : 'feature') && view.card === card.id;
          return (
            <button
              type="button"
              key={card.id}
              className={`session ${active ? 'is-active' : ''}`}
              title={card.chat ? 'A chat being answered. Open the chat.' : undefined}
              onClick={() => open({ kind: card.chat ? 'chat' : 'feature', card: card.id })}
            >
              <span className="session-mark">
                <ToneDot tone={tone} />
              </span>
              <span className="session-text">
                <span className="session-title">{card.title}</span>
                <span className={`session-detail ${tone === 'approval' ? 'tone-purple' : ''}`}>{detail}</span>
              </span>
              {card.schedule != null && <CalendarClock size={12} className="session-kind" />}
              {card.chat && <MessagesSquare size={12} className="session-kind" />}
              {run.nodes.length > 1 && <span className="session-agents">{run.nodes.length}</span>}
            </button>
          );
        })}
      </div>
      </div>

      <Splitter drag={footHeight} label="Drag to make this part taller or shorter. Double-click to fit it again." />
      {/* A phone's drawer has no room to show the settings under a long list of sessions: there
          they are behind this button, which stays at the foot of the drawer. */}
      <button type="button" className="side-more" aria-expanded={settings} onClick={() => setSettings(!settings)}>
        {settings ? <ArrowLeft size={15} /> : <Settings size={15} />}
        <span>{settings ? 'Back to sessions' : 'Settings and limits'}</span>
      </button>
      <div className="side-foot" ref={footRef} style={footHeight.style}>
        <SystemPromptRow />
        <ServersRow />
        <LocalRow />
        {DICTATION_HERE && <DictationRow />}
        <PhoneRow />
        {inOrder(providers).map((provider) => (
          <div key={provider.id} className="provider-block">
            <button
              type="button"
              className={`provider ${provider.status === 'unavailable' ? 'is-off' : ''}`}
              title={`${provider.problem ?? provider.account ?? provider.label}${provider.version ? `\nVersion ${provider.version}` : ''}\n${provider.needs_sign_in ? 'Click to sign in.' : 'Click for your accounts.'}`}
              onClick={() => account(provider.id)}
            >
              <span className={`dot ${provider.status === 'ready' ? 'dot-waiting' : 'dot-none'}`} />
              <span>{provider.label}</span>
              {billed.has(provider.id) ? (
                <span className="provider-auth tone-red" title="A session is being billed per token to an API account">
                  API key
                </span>
              ) : (
                <span className={`provider-auth ${provider.needs_sign_in && !provider.sign_in ? 'tone-red' : ''}`}>
                  {provider.sign_in
                    ? 'signing in…'
                    : provider.status === 'checking'
                      ? 'checking…'
                      : provider.needs_sign_in
                        ? 'sign in'
                        : provider.status === 'unavailable'
                          ? 'not set up'
                          : (provider.account ?? 'ready')}
                </span>
              )}
            </button>
            <Usage provider={provider.id} />
          </div>
        ))}
      </div>
    </aside>
  );
}

/** The least height the list of projects can be dragged to: one row. */
const PROJECTS_MIN = 30;
/** The least height the foot can be dragged to. */
const FOOT_MIN = 96;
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
    const max = Math.max(min, was + room);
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

/** Whose words every session starts with, and the way to read and change them. */
function SystemPromptRow() {
  const changed = useStore((s) => s.sessionPrompt.changed);
  const open = useStore((s) => s.setSessionPromptOpen);
  return (
    <button type="button" className="provider" title="See and change what every session is told from its start" onClick={() => open(true)}>
      <ScrollText size={12} />
      <span>System prompt</span>
      <span className="provider-auth">{changed ? 'yours' : 'Arbor’s own'}</span>
    </button>
  );
}

/** How many tool servers agents are given, and the way to set them up. */
function ServersRow() {
  const servers = useStore((s) => s.servers);
  const open = useStore((s) => s.setServersOpen);
  const on = servers.filter((server) => server.enabled);
  // One that agents go without until it is given its key again is worth a look.
  const broken = on.some((server) => server.problem);
  const signedOut = on.some((server) => server.kind === 'url' && server.sign_in && !server.signed_in);
  const detail = servers.length === 0 ? 'none' : broken ? 'needs a key' : signedOut ? 'needs signing in' : on.length === servers.length ? `${on.length} on` : `${on.length} of ${servers.length} on`;
  return (
    <button type="button" className="provider" title="Tools from outside Arbor that every agent can use, whichever provider runs it" onClick={() => open(true)}>
      <Plug size={12} />
      <span>MCP servers</span>
      <span className={`provider-auth ${broken || signedOut ? 'tone-red' : ''}`}>{detail}</span>
    </button>
  );
}

/** How many models on this computer are given small tasks, and the way to set them up. */
function LocalRow() {
  const models = useStore((s) => s.local.models);
  const open = useStore((s) => s.setLocalOpen);
  const on = models.filter((model) => model.enabled);
  // One that is switched on and cannot be given tasks as things stand is worth a look.
  const broken = on.some((model) => model.problem && !model.trying && !model.checking);
  const detail = models.length === 0 ? 'none' : broken ? 'needs a look' : on.length === models.length ? `${on.length} on` : `${on.length} of ${models.length} on`;
  return (
    <button type="button" className="provider" title="Models running on this computer, which take a feature’s small tasks at no cost to your subscriptions" onClick={() => open(true)}>
      <Cpu size={12} />
      <span>Local models</span>
      <span className={`provider-auth ${broken ? 'tone-red' : ''}`}>{detail}</span>
    </button>
  );
}

/** Where dictation stands, and the way into its settings. */
function DictationRow() {
  const status = useDictation((s) => s.status);
  const talking = useDictation((s) => s.field !== null);
  const open = useDictation((s) => s.setSettingsOpen);
  const problem = dictationProblem(status);
  const model = chosenModel(status);
  const detail = problem
    ? 'not available'
    : talking
      ? status?.phase === 'transcribing'
        ? 'writing it out…'
        : 'listening…'
      : status?.download
        ? 'downloading…'
        : model?.installed
          ? model.label
          : 'set up';
  return (
    <button type="button" className={`provider ${problem ? 'is-off' : ''}`} title={problem ?? 'Dictation settings'} onClick={() => open(true)}>
      <Mic size={12} className={talking ? 'tone-red' : ''} />
      <span>Dictation</span>
      <span className="provider-auth">{detail}</span>
    </button>
  );
}

/** How much of a provider's limits is used: those the person has not asked to be left out. */
function Usage({ provider }: { provider: string }) {
  const usage = useStore((s) => s.usage[provider]);
  const choices = useStore((s) => s.limitsShown);
  const limits = limitsOf(usage).filter((limit) => isShown(choices, provider, limit));
  if (limits.length === 0) return null;
  return (
    <div className="usage">
      {limits.map((limit, at) => {
        const tone = limit.used >= 90 ? 'red' : limit.used >= 70 ? 'yellow' : 'accent';
        return (
          <Fragment key={limit.name}>
            {/* Limits on other makers' models are under the name of their group. */}
            {limit.group && limit.group !== limits[at - 1]?.group && <div className="usage-group">{limit.group}</div>}
            <div className="usage-row" title={`${limit.used}% of your ${limit.group ? `${limit.group} ` : ''}${limit.label} is used`}>
              <span className="usage-label">{limit.label}</span>
              <span className="usage-bar">
                <span className={`usage-fill fill-${tone}`} style={{ width: `${Math.min(limit.used, 100)}%` }} />
              </span>
              <span className="usage-value">{limit.used}%</span>
            </div>
          </Fragment>
        );
      })}
    </div>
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
