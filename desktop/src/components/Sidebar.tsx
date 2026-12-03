import { Bot, CalendarClock, Cpu, Folder, Mic, Plug, Plus, ScrollText, SquareKanban, Workflow } from 'lucide-react';
import { chosenModel, dictationProblem, useDictation } from '../dictation';
import { projectsOf } from '../projects';
import { useStore } from '../store';
import type { Column, RateLimit } from '../types';
import { inOrder } from '../team';
import { ToneDot, runTone, workingLine } from './ui';

// In the order they are shown. Claude calls its limit on Fable alone "seven_day_overage_included".
const WINDOWS: Record<string, string> = {
  five_hour: '5-hour limit',
  seven_day: '7-day limit',
  seven_day_overage_included: 'Fable limit',
};

// What a window is called. One that is not among those above is named by how long it runs,
// as Codex reports it: a free plan there has a single window of thirty days.
function windowLabel(name: string): string | null {
  if (WINDOWS[name]) return WINDOWS[name];
  const minutes = Number(/^(\d+)_minutes$/.exec(name)?.[1]);
  if (!minutes) return null;
  if (minutes % 1440 === 0) return `${minutes / 1440}-day limit`;
  if (minutes % 60 === 0) return `${minutes / 60}-hour limit`;
  return `${minutes}-minute limit`;
}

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
  const usage = useStore((s) => s.usage);
  const providers = useStore((s) => s.providers);
  const account = useStore((s) => s.account);
  const scheduled = useStore((s) => s.schedules.filter((schedule) => schedule.enabled).length);
  const library = useStore((s) => s.agents.length);
  const workflows = useStore((s) => s.workflows.length);
  // A session that turned out to be billed per token, by provider. Worth knowing at a glance.
  const billed = new Set(cards.filter((card) => runs[card.id]?.info?.auth.kind === 'api_key').map((card) => card.team.provider));

  // What has agents attached: what is ready for the person to review first, then what is being
  // worked on, and what is done last. Within each, in the order it was created.
  const sessions = cards
    .filter((card) => runs[card.id])
    .sort((a, b) => SESSION_ORDER[a.column] - SESSION_ORDER[b.column] || a.id - b.id);

  return (
    <aside className="sidebar">
      <div className="brand">
        <Logo />
        <span>Arbor</span>
      </div>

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
      </nav>

      <div className="side-label">Sessions</div>
      <div className="sessions">
        {sessions.length === 0 && <p className="side-empty">Features you start show up here with their agents.</p>}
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
          const active = view.kind === 'feature' && view.card === card.id;
          return (
            <button
              type="button"
              key={card.id}
              className={`session ${active ? 'is-active' : ''}`}
              onClick={() => open({ kind: 'feature', card: card.id })}
            >
              <span className="session-mark">
                <ToneDot tone={tone} />
              </span>
              <span className="session-text">
                <span className="session-title">{card.title}</span>
                <span className={`session-detail ${tone === 'approval' ? 'tone-purple' : ''}`}>{detail}</span>
              </span>
              {run.nodes.length > 1 && <span className="session-agents">{run.nodes.length}</span>}
            </button>
          );
        })}
      </div>

      <div className="side-foot">
        <SystemPromptRow />
        <ServersRow />
        <LocalRow />
        <DictationRow />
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
            {usage[provider.id] && <Usage usage={usage[provider.id]} />}
          </div>
        ))}
      </div>
    </aside>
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

function Usage({ usage }: { usage: RateLimit }) {
  const known = Object.keys(WINDOWS);
  const place = (name: string) => (known.includes(name) ? known.indexOf(name) : known.length);
  const windows = usage.windows
    .flatMap((w) => {
      const label = w.label ?? windowLabel(w.name);
      return label && w.utilization !== null ? [{ ...w, label }] : [];
    })
    .sort((a, b) => place(a.name) - place(b.name));
  if (windows.length === 0) return null;
  return (
    <div className="usage">
      {windows.map((w) => {
        const used = Math.round((w.utilization ?? 0) * 100);
        const tone = used >= 90 ? 'red' : used >= 70 ? 'yellow' : 'accent';
        return (
          <div key={w.name} className="usage-row" title={`${used}% of your ${w.label} is used`}>
            <span className="usage-label">{w.label}</span>
            <span className="usage-bar">
              <span className={`usage-fill fill-${tone}`} style={{ width: `${Math.min(used, 100)}%` }} />
            </span>
            <span className="usage-value">{used}%</span>
          </div>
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
