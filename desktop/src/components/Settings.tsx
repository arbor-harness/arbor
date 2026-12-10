import type { ReactNode } from 'react';
import { ChevronRight, Cpu, Globe, Mic, MousePointerClick, Plug, ScrollText, Smartphone } from 'lucide-react';
import { DICTATION_HERE, chosenModel, dictationProblem, useDictation } from '../dictation';
import { useStore } from '../store';
import { inOrder } from '../team';

/** One thing that is set up: what it is, where it stands, and the way into changing it. */
export interface Setting {
  key: string;
  icon: ReactNode;
  name: string;
  about: string;
  /** Where it stands, in a word or two. */
  detail: string;
  /** Whether it needs the person: a key that is missing, an account signed out. */
  alert?: boolean;
  /** Whether it cannot be used as things stand. */
  off?: boolean;
  /** For one that is only ever on or off, and changed right here: which it is. */
  on?: boolean;
  open: () => void;
}

/** Everything that is set up once for all of Arbor, and the accounts its agents run on. */
export function useSettings(): { arbor: Setting[]; accounts: Setting[] } {
  const arbor: Setting[] = [];

  const changed = useStore((s) => s.sessionPrompt.changed);
  const promptOpen = useStore((s) => s.setSessionPromptOpen);
  arbor.push({
    key: 'prompt',
    icon: <ScrollText size={16} />,
    name: 'System prompt',
    about: 'What every session is told from its start.',
    detail: changed ? 'yours' : 'Arbor’s own',
    open: () => promptOpen(true),
  });

  const servers = useStore((s) => s.servers);
  const serversOpen = useStore((s) => s.setServersOpen);
  const serving = servers.filter((server) => server.enabled);
  // One that agents go without until it is given its key again is worth a look.
  const keyless = serving.some((server) => server.problem);
  const signedOut = serving.some((server) => server.kind === 'url' && server.sign_in && !server.signed_in);
  arbor.push({
    key: 'servers',
    icon: <Plug size={16} />,
    name: 'MCP servers',
    about: 'Tools from outside Arbor that every agent can use, whichever provider runs it.',
    detail: servers.length === 0 ? 'none' : keyless ? 'needs a key' : signedOut ? 'needs signing in' : serving.length === servers.length ? `${serving.length} on` : `${serving.length} of ${servers.length} on`,
    alert: keyless || signedOut,
    open: () => serversOpen(true),
  });

  const browser = useStore((s) => s.browser);
  const send = useStore((s) => s.send);
  arbor.push({
    key: 'browser',
    icon: <Globe size={16} />,
    name: 'Claude in Chrome',
    about: 'Let Claude’s agents work in your own Chrome, signed in as you are. It needs the Claude extension there; agents started from now on get it.',
    detail: browser ? 'on' : 'off',
    on: browser,
    open: () => send({ type: 'set_browser', on: !browser }),
  });

  const computer = useStore((s) => s.computer);
  if (computer !== null) {
    arbor.push({
      key: 'computer',
      icon: <MousePointerClick size={16} />,
      name: 'Computer use',
      about: 'Let agents see your screen and work the mouse and keyboard, whichever model they run on. It is your own desktop, with everything you are signed in to.',
      detail: computer ? 'on' : 'off',
      on: computer,
      open: () => send({ type: 'set_computer', on: !computer }),
    });
  }

  const models = useStore((s) => s.local.models);
  const allOff = useStore((s) => s.local.off === true);
  const localOpen = useStore((s) => s.setLocalOpen);
  const local = models.filter((model) => model.enabled);
  // One that is switched on and cannot be given tasks as things stand is worth a look.
  const stuck = local.some((model) => model.problem && !model.trying && !model.checking);
  arbor.push({
    key: 'local',
    icon: <Cpu size={16} />,
    name: 'Local models',
    about: 'Models running on this computer, which take a feature’s small tasks at no cost to your subscriptions.',
    detail: models.length === 0 ? 'none' : allOff ? 'off for now' : stuck ? 'needs a look' : local.length === models.length ? `${local.length} on` : `${local.length} of ${models.length} on`,
    alert: stuck && !allOff,
    open: () => localOpen(true),
  });

  const status = useDictation((s) => s.status);
  const talking = useDictation((s) => s.field !== null);
  const dictationOpen = useDictation((s) => s.setSettingsOpen);
  if (DICTATION_HERE) {
    const problem = dictationProblem(status);
    const model = chosenModel(status);
    arbor.push({
      key: 'dictation',
      icon: <Mic size={16} className={talking ? 'tone-red' : ''} />,
      name: 'Dictation',
      about: problem ?? 'Talk instead of typing. What you say is written out on this computer.',
      detail: problem ? 'not available' : talking ? (status?.phase === 'transcribing' ? 'writing it out…' : 'listening…') : status?.download ? 'downloading…' : model?.installed ? model.label : 'set up',
      off: !!problem,
      open: () => dictationOpen(true),
    });
  }

  // Only the app on the computer says whether a phone is let in.
  const phone = useStore((s) => s.phone);
  const phoneOpen = useStore((s) => s.setPhoneOpen);
  if (phone) {
    arbor.push({
      key: 'phone',
      icon: <Smartphone size={16} />,
      name: 'Phone',
      about: 'Use Arbor from your phone while it is on the same Wi-Fi as this computer.',
      detail: phone.problem ? 'needs a look' : !phone.on ? 'off' : phone.connected > 0 ? `${phone.connected} connected` : 'on',
      alert: !!phone.problem,
      open: () => phoneOpen(true),
    });
  }

  const providers = useStore((s) => s.providers);
  const account = useStore((s) => s.account);
  const cards = useStore((s) => s.cards);
  const runs = useStore((s) => s.runs);
  // A session that turned out to be billed per token, by provider. Worth knowing at a glance.
  const billed = new Set(cards.filter((card) => runs[card.id]?.info?.auth.kind === 'api_key').map((card) => card.team.provider));
  const accounts = inOrder(providers).map((provider): Setting => {
    const perToken = billed.has(provider.id);
    return {
      key: provider.id,
      icon: <span className={`dot ${provider.status === 'ready' ? 'dot-waiting' : 'dot-none'}`} />,
      name: provider.label,
      about: perToken
        ? 'A session is being billed per token to an API account.'
        : `${provider.problem ?? provider.account ?? (provider.needs_sign_in ? 'Not signed in.' : 'Uses the sign-in its own app already has.')}${provider.version ? ` Version ${provider.version}.` : ''}`,
      detail: perToken
        ? 'API key'
        : provider.sign_in
          ? 'signing in…'
          : provider.status === 'checking'
            ? 'checking…'
            : provider.needs_sign_in
              ? 'sign in'
              : provider.status === 'unavailable'
                ? 'not set up'
                : 'ready',
      alert: perToken || (provider.needs_sign_in && !provider.sign_in),
      off: provider.status === 'unavailable',
      open: () => account(provider.id),
    };
  });

  return { arbor, accounts };
}

/** Everything that is set up once: each row says where it stands and opens what changes it. */
export function Settings() {
  const { arbor, accounts } = useSettings();
  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Settings</h1>
          <p className="page-sub">What every feature works with: what its agents are told and given, and the accounts they run on.</p>
        </div>
      </header>
      <div className="settings">
        <section>
          <h2>Arbor</h2>
          {arbor.map((setting) => (
            <SettingRow key={setting.key} setting={setting} />
          ))}
        </section>
        <section>
          <h2>Accounts</h2>
          {accounts.map((setting) => (
            <SettingRow key={setting.key} setting={setting} />
          ))}
          <p className="settings-note">Which of an account’s usage limits are shown at the foot of the sidebar is chosen with the account.</p>
        </section>
      </div>
    </div>
  );
}

function SettingRow({ setting }: { setting: Setting }) {
  return (
    <button type="button" className={`setting ${setting.off ? 'is-off' : ''}`} onClick={setting.open} role={setting.on === undefined ? undefined : 'switch'} aria-checked={setting.on}>
      <span className="setting-icon">{setting.icon}</span>
      <span className="setting-what">
        <span className="setting-name">{setting.name}</span>
        <span className="setting-about">{setting.about}</span>
      </span>
      <span className={`setting-detail ${setting.alert ? 'tone-red' : ''}`}>{setting.detail}</span>
      {setting.on === undefined ? <ChevronRight size={15} className="setting-go" /> : <span className={`switch ${setting.on ? 'is-on' : ''}`} />}
    </button>
  );
}
