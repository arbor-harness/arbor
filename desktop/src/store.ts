// Everything the interface shows, kept in step with the Rust side by applying its updates.

import { create } from 'zustand';
import { type Backend, type Computers, type PhoneStatus, connect } from './api';
import { useDictation } from './dictation';
import { limitKey, rememberLimits, rememberedLimits } from './limits';
import { projectOf, rememberProject, rememberProjects, rememberedProject, rememberedProjects } from './projects';
import type { Card, Column, Command, Disk, Entry, FoundServer, Level, LibraryAgent, LocalView, OwnServer, ProviderInfo, RateLimit, RunView, Schedule, Server, SessionPrompt, Snapshot, TeamDesign, TeamSuggestion, Update, Watch, WatchSetUp, WatchTool, WatchTry, WatchWords, Workflow } from './types';

export type View =
  | { kind: 'board' }
  | { kind: 'schedules' }
  | { kind: 'watches' }
  | { kind: 'agents' }
  | { kind: 'workflows' }
  /** What every feature's agents used. */
  | { kind: 'spend' }
  /** Everything that is set up once: the system prompt, tool servers, local models, accounts. */
  | { kind: 'settings' }
  /** One workflow being changed, or with no id a new one being made: from `from` if a team is given, such as a feature's. */
  | { kind: 'workflow'; id: number | null; from?: TeamDesign }
  | { kind: 'feature'; card: number }
  /** The chats: one of them, or with no card the start of a new one. */
  | { kind: 'chat'; card?: number }
  /** What was put away: all of it, or one feature of it. */
  | { kind: 'archive'; card?: number };

/** What a feature made out of a chat starts from: the words, and the chat's folder. */
export interface FeatureSeed {
  description: string;
  cwd: string;
}

export interface Toast {
  id: number;
  level: Level;
  text: string;
}

export interface Confirm {
  title: string;
  body: string;
  action: string;
  danger?: boolean;
  /** Offers "Don't ask again", remembered under this name. Once ticked, `ask` runs it at once. */
  skippable?: string;
  run: () => void;
}

const SKIPPED = 'arbor-skip-confirm:';

/** Whether the person ticked "Don't ask again" on the confirmation kept under `name`. */
export function isSkipped(name: string): boolean {
  try {
    return localStorage.getItem(SKIPPED + name) === '1';
  } catch {
    return false;
  }
}

export function skipFromNowOn(name: string): void {
  try {
    localStorage.setItem(SKIPPED + name, '1');
  } catch {
    // Nowhere to keep it: the question is asked again next time.
  }
}

interface State {
  /** `null` while starting up; a message if the Rust side could not be reached. */
  problem: string | null;
  ready: boolean;
  backend: Backend | null;
  seq: number;
  cards: Card[];
  /** The cards that are runs of a schedule's agent or of a watch: kept off the board. */
  runCards: Card[];
  /** The chats: conversations with a model that build nothing. Kept off the board. */
  chats: Card[];
  /** The features that were put away: done, and off the board. */
  archived: Card[];
  /** How many days a done feature stays on the board before it is put away; null for never. */
  archiveAfterDays: number | null;
  /** Whether agents started from now on may work in the person's own browser. */
  browser: boolean;
  /** Whether agents may use the computer: its screen, mouse and keyboard. Null where this Arbor cannot. */
  computer: boolean | null;
  runs: Record<number, RunView>;
  /** Per card, each agent's terminal, indexed by node id. */
  transcripts: Record<number, Entry[][]>;
  schedules: Schedule[];
  /** What is read every so often, and what is new in it put to a model. */
  watches: Watch[];
  /** What each source a watch's form tried gave, by the form's own number. */
  watchTried: Record<number, WatchTry>;
  /** What setting a watch up from words is doing, and then what it set up, by the asker's own number. */
  watchSettingUp: Record<number, string>;
  watchSetUp: Record<number, WatchSetUp>;
  /** What was said towards a watch not yet made, by `new` or the id of the watch being changed. It outlives the dialog. */
  watchWords: Record<string, WatchWords>;
  keepWatchWords(key: string, words: WatchWords | null): void;
  /** The read-only tools of each server a watch's form asked about, by the form's own number. */
  watchTools: Record<number, { server: number; tools: WatchTool[]; problem: string | null }>;
  /** Subscription usage, by provider id. */
  usage: Record<string, RateLimit>;
  /** Which limits the sidebar shows, where the person chose: by `limitKey`. */
  limitsShown: Record<string, boolean>;
  defaultCwd: string;
  /** The CLIs that can run agents. The first is offered by default. */
  providers: ProviderInfo[];
  /** The room left on the disk Arbor keeps its work on. */
  disk: Disk;
  /** What every session is told from its start. */
  sessionPrompt: SessionPrompt;
  /** The tool servers set up for every agent to use. */
  servers: Server[];
  /** How programs outside Arbor reach its own tools, if they are let in. */
  ownServer: OwnServer;
  /** Whether each server a form sent was saved, by the form's own number: null, or why not. */
  serverSaved: Record<number, string | null>;
  /** The agents designed to use in any feature. */
  agents: LibraryAgent[];
  /** Whether each library agent a form sent was saved, by the form's own number: null, or why not. */
  agentSaved: Record<number, string | null>;
  /** The ways of laying work out kept to follow in any feature. */
  workflows: Workflow[];
  /** Whether each workflow a form sent was saved, by the form's own number: null, or why not. */
  workflowSaved: Record<number, string | null>;
  /** The features about to start, their architects choosing a workflow first. */
  choosing: number[];
  /** The models on this computer that are given small tasks, and the servers found here. */
  local: LocalView;
  /** Whether each local model a form sent was saved, by the form's own number: null, or why not. */
  localSaved: Record<number, string | null>;
  /** The models of each server a form asked about, by the form's own number, or why there is no list. */
  localListed: Record<number, { server: FoundServer | null; problem: string | null }>;
  /** Teams architects have proposed for the feature being described, by the request's number. */
  suggested: Record<number, TeamSuggestion>;

  view: View;
  /** The project whose board is showing, by its folder; null shows every project's features. */
  project: string | null;
  /** Projects added by hand, by folder: they are listed before they have a feature. */
  addedProjects: string[];
  /** Per card, the agent whose terminal is showing. */
  selectedNode: Record<number, number>;
  newFeatureOpen: boolean;
  /** What the new feature being described starts from, when it was made out of something said in a chat. */
  featureSeed: FeatureSeed | null;
  /** The dialog for who is signed in to each provider. */
  accountsOpen: boolean;
  /** The dialog for what every session is told from its start. */
  sessionPromptOpen: boolean;
  /** The dialog for the tool servers every agent is given. */
  serversOpen: boolean;
  /** The dialog for the models on this computer. */
  localOpen: boolean;
  /** The dialog for letting a phone in. */
  phoneOpen: boolean;
  /** Whether a phone may reach Arbor; null where that is not this window's to say. */
  phone: PhoneStatus | null;
  /** On a phone: the computer this is, and the others it can switch to. */
  computers: Computers | null;
  /** The connection to Arbor was lost and is being made again (a browser or a phone only). */
  offline: boolean;
  /** On a narrow screen the sidebar is a drawer: whether it is out. */
  sideOpen: boolean;
  /** A feature was just created to be started: open it as soon as it exists. */
  openNewCard: boolean;
  /** A chat was just started: open it as soon as it exists. */
  openNewChat: boolean;
  /** The chats that were answered while something else was on screen, and not looked at since. */
  unreadChats: number[];
  confirm: Confirm | null;
  toasts: Toast[];
  /** The Markdown files being read, the one on screen last; those before it are behind "Back". */
  documents: { folder: string; path: string }[];

  boot(): Promise<void>;
  send(command: Command): void;
  open(view: View): void;
  /** Any card there is, by its number: a feature, a chat, a run of a schedule, or one put away. */
  cardOf(id: number): Card | undefined;
  /** Open a card wherever it is kept: among the features, the chats or the archive. */
  openCard(id: number): void;
  /** Show one project's board, or with null the board of everything. */
  openProject(project: string | null): void;
  /** Start a project in `folder`, and show its board. */
  addProject(folder: string): void;
  /** Take a project off the list. Its features, if it has any, keep it there. */
  removeProject(folder: string): void;
  selectNode(card: number, node: number): void;
  setNewFeatureOpen(open: boolean): void;
  /** Describe a new feature, starting from `seed`: something said in a chat. */
  makeFeature(seed: FeatureSeed): void;
  setAccountsOpen(open: boolean): void;
  setSessionPromptOpen(open: boolean): void;
  setServersOpen(open: boolean): void;
  setLocalOpen(open: boolean): void;
  setPhoneOpen(open: boolean): void;
  setSideOpen(open: boolean): void;
  /** Ask again which computers there are. */
  lookForComputers(): void;
  /** Look at how letting a phone in stands, switch it on or off, or make its link anew. */
  phoneDo(what: 'look' | 'on' | 'off' | 'renew'): void;
  /**
   * Show who is signed in to what and, if nobody is signed in to `provider`, start signing in
   * to it there and then: the browser opens without anything more being asked.
   */
  account(provider: string): void;
  /** Show one of a provider's limits in the sidebar, or stop showing it. */
  showLimit(provider: string, name: string, shown: boolean): void;
  ask(confirm: Confirm | null): void;
  /** Show a Markdown file, formatted. A relative `path` is relative to `folder`. */
  openDocument(folder: string, path: string): void;
  backDocument(): void;
  closeDocuments(): void;
  toast(level: Level, text: string): void;
  dismissToast(id: number): void;
  /** Move a card on screen at once; the Rust side's answer follows and agrees. */
  moveCard(id: number, column: Column, position: number | null): void;
}

const UNREAD = 'arbor-unread-chats';

function rememberedUnread(): number[] {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(UNREAD) ?? '[]');
    return Array.isArray(kept) ? kept.filter((id): id is number => typeof id === 'number') : [];
  } catch {
    return [];
  }
}

function rememberUnread(chats: number[]): void {
  try {
    localStorage.setItem(UNREAD, JSON.stringify(chats));
  } catch {
    // Nowhere to keep it: the marks last until the page is loaded again.
  }
}

/** `unread` without `chat`, which has now been looked at. */
function read(unread: number[], chat: number): number[] {
  if (!unread.includes(chat)) return unread;
  const left = unread.filter((id) => id !== chat);
  rememberUnread(left);
  return left;
}

let nextToast = 1;

export const useStore = create<State>()((set, get) => ({
  problem: null,
  ready: false,
  backend: null,
  seq: 0,
  cards: [],
  runCards: [],
  chats: [],
  archived: [],
  archiveAfterDays: 7,
  browser: false,
  computer: null,
  runs: {},
  transcripts: {},
  schedules: [],
  watches: [],
  watchTried: {},
  watchSettingUp: {},
  watchSetUp: {},
  watchWords: {},
  keepWatchWords(key, words) {
    const { [key]: _, ...rest } = get().watchWords;
    set({ watchWords: words ? { ...rest, [key]: words } : rest });
  },
  watchTools: {},
  usage: {},
  limitsShown: rememberedLimits(),
  defaultCwd: '',
  providers: [],
  disk: { free_bytes: null, low: false },
  sessionPrompt: { text: '', usual: '', changed: false },
  servers: [],
  ownServer: { enabled: false, url: null, token: null, problem: null },
  serverSaved: {},
  agents: [],
  agentSaved: {},
  workflows: [],
  workflowSaved: {},
  choosing: [],
  local: { models: [], found: [], finding: false, brief: null },
  localSaved: {},
  localListed: {},
  suggested: {},
  view: { kind: 'board' },
  project: rememberedProject(),
  addedProjects: rememberedProjects(),
  selectedNode: {},
  newFeatureOpen: false,
  featureSeed: null,
  accountsOpen: false,
  sessionPromptOpen: false,
  serversOpen: false,
  localOpen: false,
  phoneOpen: false,
  phone: null,
  computers: null,
  offline: false,
  sideOpen: false,
  openNewCard: false,
  openNewChat: false,
  unreadChats: rememberedUnread(),
  confirm: null,
  toasts: [],
  documents: [],

  async boot() {
    try {
      const backend = await connect();
      // Listen before asking for the snapshot, so nothing between the two is lost. Updates the
      // snapshot already includes are recognised by their sequence number and skipped.
      const early: Update[] = [];
      let loaded = false;
      const load = async () => {
        const snapshot = await backend.snapshot();
        set(fromSnapshot(snapshot));
        for (const warning of snapshot.warnings) get().toast('warn', warning);
      };
      backend.subscribe(
        (update) => (loaded ? set((state) => applyUpdate(state, update)) : early.push(update)),
        () => void load(),
      );
      await load();
      loaded = true;
      for (const update of early) set((state) => applyUpdate(state, update));
      backend.subscribeConnection?.((connected) => set({ offline: !connected }));
      set({ backend, ready: true });
      get().phoneDo('look');
      get().lookForComputers();
      useDictation.getState().boot(backend);
    } catch (error) {
      set({ problem: error instanceof Error ? error.message : String(error) });
    }
  },

  openDocument(folder, path) {
    set((state) => ({ documents: [...state.documents, { folder, path }] }));
  },
  backDocument() {
    set((state) => ({ documents: state.documents.slice(0, -1) }));
  },
  closeDocuments() {
    set({ documents: [] });
  },

  send(command) {
    // Starting something new means wanting to watch it, and to answer what it asks.
    if (command.type === 'create_card' && command.start) set({ openNewCard: true });
    if (command.type === 'create_chat') set({ openNewChat: true });
    get()
      .backend?.command(command)
      .catch((error: unknown) => {
        // Nothing was created, so there is nothing to open: without this, the next card to
        // appear for any reason would be opened over whatever was being read.
        if (command.type === 'create_card') set({ openNewCard: false });
        if (command.type === 'create_chat') set({ openNewChat: false });
        get().toast('error', error instanceof Error ? error.message : String(error));
      });
  },

  open(view) {
    set({ view, sideOpen: false });
    // A chat that is opened has been looked at.
    if (view.kind === 'chat' && view.card !== undefined) set({ unreadChats: read(get().unreadChats, view.card) });
  },
  cardOf(id) {
    const { cards, runCards, chats, archived } = get();
    for (const kept of [cards, runCards, chats, archived]) {
      const card = kept.find((card) => card.id === id);
      if (card) return card;
    }
    return undefined;
  },
  openCard(id) {
    const card = get().cardOf(id);
    if (!card) return;
    // What was being read over the top of everything is left for the feature.
    set({ documents: [] });
    get().open(card.chat ? { kind: 'chat', card: id } : card.archived ? { kind: 'archive', card: id } : { kind: 'feature', card: id });
  },
  openProject(project) {
    rememberProject(project);
    set({ project, view: { kind: 'board' }, sideOpen: false });
  },
  addProject(folder) {
    const project = projectOf(folder);
    if (!project) return;
    const added = get().addedProjects;
    if (!added.includes(project)) {
      rememberProjects([...added, project]);
      set({ addedProjects: [...added, project] });
    }
    get().openProject(project);
  },
  removeProject(folder) {
    const added = get().addedProjects.filter((project) => project !== folder);
    rememberProjects(added);
    set({ addedProjects: added });
    if (get().project === folder) get().openProject(null);
  },
  selectNode: (card, node) => set((state) => ({ selectedNode: { ...state.selectedNode, [card]: node } })),
  // What was suggested for one feature is of no use to the next.
  setNewFeatureOpen: (open) => set({ newFeatureOpen: open, featureSeed: null, suggested: {} }),
  makeFeature: (seed) => set({ newFeatureOpen: true, featureSeed: seed, suggested: {} }),
  setAccountsOpen: (open) => set({ accountsOpen: open }),
  showLimit(provider, name, shown) {
    const limitsShown = { ...get().limitsShown, [limitKey(provider, name)]: shown };
    rememberLimits(limitsShown);
    set({ limitsShown });
  },
  setSessionPromptOpen: (open) => set({ sessionPromptOpen: open }),
  setServersOpen: (open) => set({ serversOpen: open }),
  setLocalOpen: (open) => set({ localOpen: open }),
  setPhoneOpen: (open) => set({ phoneOpen: open }),
  setSideOpen(open) {
    set({ sideOpen: open });
    // The list is looked at when the drawer comes out, so it is asked for then.
    if (open) get().lookForComputers();
  },
  lookForComputers() {
    // A server that keeps no such list says so, and then there is nothing to show.
    void get()
      .backend?.computers?.()
      .then((computers) => {
        set({ computers });
        // Two home screen icons, one per computer, should not both be called "Arbor".
        document.title = `Arbor · ${computers.name}`;
      })
      .catch(() => {});
  },
  phoneDo(what) {
    const phone = get().backend?.phone;
    if (!phone) return;
    const asked = what === 'look' ? phone.status() : what === 'renew' ? phone.renew() : phone.set(what === 'on');
    void asked.then((status) => set({ phone: status })).catch((error) => get().toast('error', String(error)));
  },
  account(provider) {
    set({ accountsOpen: true });
    const known = get().providers.find((p) => p.id === provider);
    if (known?.needs_sign_in && !known.sign_in && known.status !== 'checking') get().send({ type: 'sign_in', provider });
  },
  ask(confirm) {
    if (confirm?.skippable && isSkipped(confirm.skippable)) return confirm.run();
    set({ confirm });
  },

  toast(level, text) {
    const id = nextToast++;
    set((state) => ({ toasts: [...state.toasts, { id, level, text }] }));
    setTimeout(() => get().dismissToast(id), level === 'error' ? 12000 : 6000);
  },
  dismissToast: (id) => set((state) => ({ toasts: state.toasts.filter((toast) => toast.id !== id) })),

  moveCard(id, column, position) {
    set((state) => ({ cards: moved(state.cards, id, column, position) }));
    get().send({ type: 'move_card', id, column, position });
  },
}));

/** Features on the board, and the cards that are runs of a schedule or of a watch. */
function splitCards(all: Card[]): { cards: Card[]; runCards: Card[]; chats: Card[]; archived: Card[] } {
  const chats = all.filter((card) => card.chat);
  const kept = all.filter((card) => !card.archived && !card.chat);
  return {
    cards: kept.filter((card) => !isRunCard(card)),
    runCards: kept.filter(isRunCard),
    chats,
    archived: all.filter((card) => card.archived && !isRunCard(card) && !card.chat),
  };
}

/** A run of a schedule or of a watch: kept off the board, and reached from what it is a run of. */
export function isRunCard(card: Card): boolean {
  return card.schedule != null || card.watch != null;
}

function fromSnapshot(snapshot: Snapshot): Partial<State> {
  const runs: Record<number, RunView> = {};
  const transcripts: Record<number, Entry[][]> = {};
  for (const { card, run, transcripts: said } of snapshot.runs) {
    runs[card] = run;
    transcripts[card] = said;
  }
  return {
    seq: snapshot.seq,
    ...splitCards(snapshot.cards),
    runs,
    transcripts,
    schedules: snapshot.schedules,
    watches: snapshot.watches ?? [],
    usage: Object.fromEntries(snapshot.usage.map(({ provider, rate_limit }) => [provider, rate_limit])),
    defaultCwd: snapshot.default_cwd,
    providers: snapshot.providers,
    disk: snapshot.disk,
    // A copy of Arbor from before there was an archive says nothing of it.
    archiveAfterDays: snapshot.archive_after_days === undefined ? 7 : snapshot.archive_after_days,
    browser: snapshot.browser === true,
    computer: snapshot.computer ?? null,
    sessionPrompt: snapshot.session_prompt,
    servers: snapshot.servers,
    ownServer: snapshot.own_server,
    agents: snapshot.agents,
    // A copy of Arbor from before there were workflows says nothing of them.
    workflows: snapshot.workflows ?? [],
    choosing: snapshot.choosing ?? [],
    // A copy of Arbor from before there were local models says nothing of them.
    local: snapshot.local ?? { models: [], found: [], finding: false, brief: null },
  };
}

function applyUpdate(state: State, update: Update): Partial<State> {
  if (update.seq <= state.seq) return {};
  const seq = update.seq;
  switch (update.type) {
    case 'board': {
      // A card that no longer exists cannot stay open.
      const open = state.view.kind === 'feature' ? state.view.card : null;
      const split = splitCards(update.cards);
      // Nor can one that was just put away: it is in the archive now.
      const gone = open !== null && !update.cards.some((card) => card.id === open && !card.archived);
      // One brought back from the archive while it was being read is no longer there to read.
      const reading = state.view.kind === 'archive' ? state.view.card : undefined;
      const back = reading !== undefined && !split.archived.some((card) => card.id === reading);
      const wasRun = open !== null ? state.runCards.find((card) => card.id === open) : undefined;
      const created = state.openNewCard ? split.cards.find((card) => !state.cards.some((old) => old.id === card.id)) : undefined;
      // A chat just started is the one to show, and one that was deleted cannot stay open.
      const started = state.openNewChat ? split.chats.find((chat) => !state.chats.some((old) => old.id === chat.id)) : undefined;
      const talking = state.view.kind === 'chat' ? state.view.card : undefined;
      const ended = talking !== undefined && !split.chats.some((chat) => chat.id === talking);
      const view: View | undefined = started
        ? { kind: 'chat', card: started.id }
        : created
          ? { kind: 'feature', card: created.id }
          : gone
            ? { kind: wasRun ? (wasRun.watch != null ? 'watches' : 'schedules') : 'board' }
            : back
              ? { kind: 'feature', card: reading }
              : ended
                ? { kind: 'chat' }
                : undefined;
      // A chat that is gone has nothing left to look at.
      const unreadChats = state.unreadChats.filter((id) => split.chats.some((chat) => chat.id === id));
      if (unreadChats.length !== state.unreadChats.length) rememberUnread(unreadChats);
      return { seq, ...split, unreadChats, ...(view ? { view } : {}), ...(created ? { openNewCard: false } : {}), ...(started ? { openNewChat: false } : {}) };
    }
    case 'run': {
      const runs = { ...state.runs, [update.card]: update.run };
      // A chat answered while something else was on screen is marked, to be found again.
      const was = state.runs[update.card];
      const answered = was?.status === 'working' && update.run.status !== 'working' && state.chats.some((chat) => chat.id === update.card);
      const watching = state.view.kind === 'chat' && state.view.card === update.card;
      if (!answered || watching || state.unreadChats.includes(update.card)) return { seq, runs };
      const unreadChats = [...state.unreadChats, update.card];
      rememberUnread(unreadChats);
      return { seq, runs, unreadChats };
    }
    case 'archiving':
      return { seq, archiveAfterDays: update.after_days };
    case 'browser':
      return { seq, browser: update.on };
    case 'computer':
      return { seq, computer: update.on };
    case 'run_removed': {
      const { [update.card]: _run, ...runs } = state.runs;
      const { [update.card]: _said, ...transcripts } = state.transcripts;
      const { [update.card]: _node, ...selectedNode } = state.selectedNode;
      return { seq, runs, transcripts, selectedNode };
    }
    case 'transcript': {
      const agents = [...(state.transcripts[update.card] ?? [])];
      for (let node = agents.length; node <= update.node; node++) agents[node] = [];
      const entries = [...agents[update.node]];
      for (const { index, entry } of update.items) entries[index] = entry;
      agents[update.node] = entries;
      return { seq, transcripts: { ...state.transcripts, [update.card]: agents } };
    }
    case 'schedules':
      return { seq, schedules: update.schedules };
    case 'watches':
      return { seq, watches: update.watches };
    case 'watch_tried':
      return { seq, watchTried: { ...state.watchTried, [update.request]: update.tried } };
    case 'watch_setting_up':
      return { seq, watchSettingUp: { ...state.watchSettingUp, [update.request]: update.doing } };
    case 'watch_set_up':
      return { seq, watchSetUp: { ...state.watchSetUp, [update.request]: update.set_up } };
    case 'watch_tools':
      return { seq, watchTools: { ...state.watchTools, [update.request]: { server: update.server, tools: update.tools, problem: update.problem } } };
    case 'usage':
      return { seq, usage: { ...state.usage, [update.provider]: update.rate_limit } };
    case 'providers': {
      // A sign-in that ran out while agents were working: say so where it can be put right,
      // rather than leaving a failed turn to be puzzled over.
      const lapsed = update.providers.some((now) => now.needs_sign_in && state.providers.find((was) => was.id === now.id)?.status === 'ready');
      return { seq, providers: update.providers, ...(lapsed ? { accountsOpen: true } : {}) };
    }
    case 'team_suggested': {
      const { team, reasoning, problem } = update;
      return { seq, suggested: { ...state.suggested, [update.request]: { team, reasoning, problem } } };
    }
    case 'session_prompt':
      return { seq, sessionPrompt: update.prompt };
    case 'servers':
      return { seq, servers: update.servers };
    case 'own_server':
      return { seq, ownServer: update.own_server };
    case 'disk':
      return { seq, disk: update.disk };
    case 'server_saved':
      return { seq, serverSaved: { ...state.serverSaved, [update.request]: update.problem } };
    case 'agents':
      return { seq, agents: update.agents };
    case 'agent_saved':
      return { seq, agentSaved: { ...state.agentSaved, [update.request]: update.problem } };
    case 'workflows':
      return { seq, workflows: update.workflows };
    case 'workflow_saved':
      return { seq, workflowSaved: { ...state.workflowSaved, [update.request]: update.problem } };
    case 'choosing':
      return { seq, choosing: update.cards };
    case 'local':
      return { seq, local: update.local };
    case 'local_saved':
      return { seq, localSaved: { ...state.localSaved, [update.request]: update.problem } };
    case 'local_listed':
      return { seq, localListed: { ...state.localListed, [update.request]: { server: update.server, problem: update.problem } } };
    case 'notice': {
      const toast = { id: nextToast++, level: update.level, text: update.text };
      setTimeout(() => useStore.getState().dismissToast(toast.id), update.level === 'error' ? 12000 : 6000);
      return { seq, toasts: [...state.toasts, toast] };
    }
  }
}

/** The same move the Rust side makes: into `column`, as its `position`-th card or last, noting
 * when it arrived if the column is a new one. */
function moved(cards: Card[], id: number, column: Column, position: number | null): Card[] {
  const card = cards.find((c) => c.id === id);
  if (!card) return cards;
  const rest = cards.filter((c) => c.id !== id);
  const inColumn = rest.filter((c) => c.column === column);
  const before = position === null ? undefined : inColumn[position];
  const at = before ? rest.indexOf(before) : rest.length;
  const moves = card.column === column ? card.moves : [...card.moves, { column, at_ms: Date.now() }];
  return [...rest.slice(0, at), { ...card, column, moves }, ...rest.slice(at)];
}
