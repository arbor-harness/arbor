// The shapes the Rust side sends and accepts. They mirror `arbor-core`'s `hub`, `board`,
// `event` and `transcript` modules; a change there needs the same change here.

export type Column = 'backlog' | 'in_progress' | 'review' | 'done';
export type PermissionMode = 'default' | 'accept_edits' | 'plan' | 'bypass';
export type Level = 'info' | 'warn' | 'error';

/** A kind of worker the architect can delegate to. */
export interface Role {
  name: string;
  description: string;
  instructions: string;
  model: string | null;
  /** How hard it should think, in the provider's own words; null leaves it to the provider. */
  effort: string | null;
  /**
   * The provider this worker runs on, when it is not the team's own. Arbor then runs it as an
   * agent of its own on that provider, and the architect hands it tasks through Arbor.
   */
  runs_on: string | null;
}

/**
 * One step in the order a team works in. Its workers work side by side; stages follow one
 * another; and a stage may send the work back to an earlier one while it finds problems.
 */
export interface Stage {
  name: string;
  /** The workers of this stage, by name. With none, the architect does the stage itself. */
  workers: string[];
  /** The earlier stage, counted from 0, the work goes back to when this one finds problems. */
  back_to: number | null;
  /** How many times it may send the work back. */
  max_rounds: number;
  /** A stage Arbor added after the team's own, for the library agents that wrap the work up. */
  closing?: boolean;
}

/** When in a feature's work a library agent is used: whenever it suits, or to wrap the work up. */
export type Place = 'any_time' | 'at_end';

/** What a library agent is made of, as it is sent to be saved. */
export interface AgentDraft {
  /** How an architect refers to it. */
  name: string;
  /** When to use it. An architect reads this to decide. */
  description: string;
  instructions: string;
  /** The account that runs it, by provider id. Null: whichever account the feature runs on. */
  provider: string | null;
  /** In the words of that provider's CLI. Null leaves it to the CLI, or to the architect. */
  model: string | null;
  effort: string | null;
  place: Place;
  /** Whether a new feature is given it without anybody asking. */
  every_feature: boolean;
}

/** An agent kept in the library, to use in any feature. Mirrors `arbor-core`'s `library`. */
export interface LibraryAgent extends AgentDraft {
  id: number;
}

export interface TeamDesign {
  /** Which CLI runs this team, by its provider's id. The workers are that CLI's own sub-agents. */
  provider: string;
  architect_model: string | null;
  /** How hard the architect should think; null leaves it to the provider. */
  architect_effort: string | null;
  architect_instructions: string | null;
  workers: Role[];
  /** The order the workers are used in. Empty leaves the order to the architect. */
  stages: Stage[];
  /** The agents from the library this team uses, by id. Read from the library at each start. */
  library: number[];
}

/** The architect's answer when asked what team it wants: the team, or why there is none. */
export interface TeamSuggestion {
  team: TeamDesign | null;
  /** Why this team, in the architect's words. */
  reasoning: string | null;
  problem: string | null;
}

export interface CardDraft {
  title: string;
  description: string;
  cwd: string;
  team: TeamDesign;
  permission_mode: PermissionMode;
  /** The ticket it is for in a tracker outside Arbor, such as Linear: its web address, or its id there. */
  ticket?: string | null;
  /** Whether its agents work in a copy of the project of their own, rather than in the folder itself. */
  own_copy?: boolean;
}

/** A feature's own copy of its project: a git worktree on a branch made for it. */
export interface OwnCopy {
  /** The project's own checkout. */
  repo: string;
  /** The top of the copy. */
  root: string;
  /** Where in the copy the agents work. */
  place: string;
  branch: string;
}

/** The room left on the disk Arbor keeps its work on. */
export interface Disk {
  free_bytes: number | null;
  low: boolean;
}

export interface Card extends CardDraft {
  id: number;
  /** Its own copy of the project, once made. */
  copy?: OwnCopy | null;
  column: Column;
  /** Set once the card has a conversation, which can then be continued or asked questions. */
  session: string | null;
  /** Where the work stands, in the architect's own words, as it last noted it. */
  progress: ProgressNote | null;
  /** The notes before the current one, oldest first. */
  earlier_notes: ProgressNote[];
  /** The commits and pull requests its agents shipped, oldest first, checked by Arbor. */
  shipped: Shipped[];
  /** When it was made and each time it changed column since, oldest first. Empty for cards
   * made before this was kept. */
  moves: Move[];
  /** The commit its folder was at when its agents were last started on its brief, if known. */
  started_from?: string | null;
}

/** A card arriving in a column: made (in the backlog), or moved there. */
export interface Move {
  column: Column;
  at_ms: number;
}

/** One thing a feature's agents shipped: a pull request, or a pushed commit. */
export interface Shipped {
  url: string;
  /** "Pull request #12", or a commit's short id and subject. */
  label: string;
  at_ms: number;
}

/** The architect's short account of where a feature's work stands. It outlives a restart. */
export interface ProgressNote {
  done: string;
  left: string;
  at_ms: number;
}

/** A question put to a card's session on a timer. */
export interface Schedule {
  id: number;
  card: number;
  question: string;
  /** Five-field cron expression, in this machine's local time. */
  cron: string;
  enabled: boolean;
  last_run: { at_ms: number; delivered: boolean; note: string } | null;
  /** The timing in words. */
  description: string;
  /** When it next comes due; null while switched off. */
  next_run_ms: number | null;
}

export interface ScheduleDraft {
  card: number;
  question: string;
  cron: string;
}

export type NodeState = 'planned' | 'idle' | 'working' | 'done' | 'failed' | 'stopped';

/** One agent in a session's tree. Node 0 is the architect. */
export interface NodeView {
  id: number;
  parent: number | null;
  children: number[];
  title: string;
  role: string | null;
  model: string | null;
  state: NodeState;
  activity: string | null;
  description: string | null;
  tokens: number | null;
  tool_uses: number | null;
  awaiting_approval: boolean;
  /** The stage of the plan this agent belongs to, counted from 0. */
  stage: number | null;
}

/** Where a team is in the stages it was given. */
export interface PlanView {
  /** The stage whose workers were started most recently. */
  current: number | null;
  /** How many times each stage has been begun. */
  begun: number[];
  /** How many times each stage has sent the work back. */
  went_back: number[];
}

export interface ApprovalView {
  id: string;
  tool: string;
  summary: string;
  detail: string;
  /** The agent that is asking. */
  node: number;
}

export type Auth = { kind: 'login' } | { kind: 'api_key'; source: string } | { kind: 'unknown' };

export interface SessionInfo {
  session_id: string;
  model: string | null;
  cwd: string | null;
  permission_mode: string | null;
  auth: Auth;
  provider_version: string | null;
}

export type TurnOutcome =
  | { status: 'completed' }
  | { status: 'interrupted' }
  | { status: 'failed'; reason: string };

export interface TurnSummary {
  outcome: TurnOutcome;
  duration_ms: number | null;
  session_cost_usd: number | null;
  input_tokens: number;
  output_tokens: number;
}

export interface RunView {
  status: 'idle' | 'working' | 'ended';
  /** Whether there is an agent process to talk to. */
  live: boolean;
  working_since_ms: number | null;
  info: SessionInfo | null;
  headline: string | null;
  last_turn: TurnSummary | null;
  approvals: ApprovalView[];
  nodes: NodeView[];
  /** Null when the team was given no stages. */
  plan: PlanView | null;
  /** Stopped in the middle of work without being asked to: Arbor was closed, or died. */
  interrupted: boolean;
  /** A change of model or effort is waiting for the agents to have nothing under way. */
  switching: boolean;
  /**
   * What the architect was told from its start, word for word, on top of its CLI's own system
   * prompt. Null when nothing was added, or for a session started before this was kept.
   */
  prompt: string | null;
}

/** What every session's architect is told from its start, before what its own feature adds. */
export interface SessionPrompt {
  /** The words in force. Empty when the person chose to have nothing said. */
  text: string;
  /** The words Arbor itself wrote, which `text` is unless the person changed it. */
  usual: string;
  changed: boolean;
}

export type ToolState =
  | { status: 'running' }
  | { status: 'awaiting_approval' }
  | { status: 'done'; output: string; is_error: boolean }
  | { status: 'abandoned' };

export type Answer = { status: 'pending' } | { status: 'given'; text: string } | { status: 'failed'; reason: string };

/** One thing in an agent's terminal. */
export type Entry =
  | { type: 'user'; text: string; from: 'person' | 'schedule' | 'tools' }
  /** Another session asked this one a question; a copy of this conversation answered it. */
  | { type: 'asked'; by: string; question: string; answer: Answer }
  | { type: 'text'; kind: 'assistant' | 'reasoning'; text: string; streaming: boolean }
  | { type: 'tool'; name: string; summary: string; state: ToolState }
  | { type: 'notice'; level: Level; text: string }
  | ({ type: 'turn_end' } & TurnSummary);

export interface RateWindow {
  name: string;
  utilization: number | null;
  resets_at: number | null;
}

export interface RateLimit {
  status: string | null;
  windows: RateWindow[];
}

/** A model a provider offers. Any other name its CLI accepts can still be typed. */
export interface ModelChoice {
  id: string;
  label: string;
  note: string | null;
  /** The one the CLI uses when none is chosen. */
  default: boolean;
  /** Whether an agent on this model can hand work to sub-agents. */
  delegates: boolean;
  /** The exact version an alias such as "opus" stands for right now, when the CLI says. */
  resolved: string | null;
  /** The effort levels it can be asked for, least first. Empty if it has none. */
  efforts: string[];
  /** The effort it uses when none is asked for, when the CLI says. */
  default_effort: string | null;
}

/** A sign-in the person is in the middle of, in their browser. */
export interface SignIn {
  /** The page to sign in on, once known, for when the browser did not open. */
  url: string | null;
  /** Whether a code shown by that page can be handed over. */
  accepts_code: boolean;
}

/** A CLI that can run a feature's agents, and what it offers on this machine right now. */
export interface ProviderInfo {
  id: string;
  label: string;
  /** Which CLI this is an account of: "claude" for "claude" and "claude-2" alike. */
  kind: string;
  /** An account added in Arbor, which can be removed again. */
  added: boolean;
  /** Whether another account of this CLI can be added. */
  can_add: boolean;
  status: 'checking' | 'ready' | 'unavailable';
  /** Why it cannot be used, or something to know before using it. */
  problem: string | null;
  /** How its CLI is logged in, in a few words. */
  account: string | null;
  version: string | null;
  models: ModelChoice[];
  /** What stands in the way is that nobody is signed in, which signing in from here fixes. */
  needs_sign_in: boolean;
  /** A sign-in that is under way. */
  sign_in: SignIn | null;
  /** Whether its agents are given the tool servers set up in Arbor. */
  tool_servers: boolean;
}

/** How a tool server is reached: by a command run on this computer, or at a web address. */
export type Reach =
  | { kind: 'command'; command: string; /** The environment variables it is given, by name. */ env: string[] }
  | {
      kind: 'url';
      url: string;
      /** The headers sent with every call, by name. */
      headers: string[];
      /** Present when it has no key to give and is signed in to in a browser instead. */
      sign_in?: SignInSettings;
    };

/**
 * How Arbor stands with a service that is signed in to in a browser. Most services need none
 * of it: Arbor introduces itself. Some want each app registered with them by hand.
 */
export interface SignInSettings {
  /** Arbor as the service knows it. */
  client_id?: string;
  /** A secret is kept to go with the client ID. It is never sent here. */
  secret: boolean;
  /** The port on this computer the browser comes back to, when the service has to be told. */
  port?: number;
  /** What to ask to be allowed, in place of what the server suggests. */
  scopes?: string;
}

/** `SignInSettings` as it is sent to be saved. A null secret with `keep_secret` keeps the saved one. */
export interface SignInDraft {
  client_id: string | null;
  client_secret: string | null;
  keep_secret: boolean;
  port: number | null;
  scopes: string | null;
}

/** What one provider's app made of a tool server when it was asked to try it. */
export interface ServerCheck {
  provider: string;
  label: string;
  /** The tools it found there. */
  tools: string[];
  /** Why it could not reach the server; null when it did. */
  problem: string | null;
}

/**
 * A tool server (MCP) set up for every agent to use. What it is trusted with never comes here:
 * only the names its keys and values go under.
 */
export type Server = {
  id: number;
  /** How its tools are named for agents. */
  name: string;
  /** Switched off, it is kept but no agent is given it. */
  enabled: boolean;
  /** Agents may use any of its tools without asking. */
  trusted: boolean;
  /** Why agents are not given it as it stands: something it needs is no longer on this computer. */
  problem: string | null;
  /** The providers' apps are being asked to try it. */
  checking: boolean;
  /** What each made of it when last tried. Empty until it has been tried. */
  checks: ServerCheck[];
  /** For one that is signed in to in a browser: whether somebody is signed in. */
  signed_in: boolean;
  /** A sign-in to it is under way. */
  signing_in: boolean;
  /** The page to sign in on, once the sign-in under way has found it. */
  sign_in_url: string | null;
  /** Why the last sign-in did not work, or why the one there was is no longer good. */
  sign_in_problem: string | null;
} & Reach;

/** One secret of a server: an environment variable or a header. Null keeps the value already saved. */
export interface Secret {
  name: string;
  value: string | null;
}

export type ServerDraft = { name: string; enabled: boolean; trusted: boolean } & (
  | { kind: 'command'; command: string; env: Secret[] }
  | { kind: 'url'; url: string; headers: Secret[]; sign_in: SignInDraft | null }
);

export interface Snapshot {
  seq: number;
  cards: Card[];
  runs: { card: number; run: RunView; transcripts: Entry[][] }[];
  schedules: Schedule[];
  usage: { provider: string; rate_limit: RateLimit }[];
  default_cwd: string;
  /** The first is offered by default. */
  providers: ProviderInfo[];
  session_prompt: SessionPrompt;
  servers: Server[];
  own_server: OwnServer;
  /** The agents designed to use in any feature. */
  agents: LibraryAgent[];
  warnings: string[];
  disk: Disk;
}

/** Arbor's own tools as a program other than its agents reaches them, if any is let in. */
export interface OwnServer {
  enabled: boolean;
  /** Where it is reached. Null when switched off, or when it could not be opened. */
  url: string | null;
  /** The key a caller presents. */
  token: string | null;
  /** Why it is switched on and yet cannot be reached. */
  problem: string | null;
}

export type Update = { seq: number } & (
  | { type: 'board'; cards: Card[] }
  | { type: 'run'; card: number; run: RunView }
  | { type: 'run_removed'; card: number }
  | { type: 'transcript'; card: number; node: number; items: { index: number; entry: Entry }[] }
  | { type: 'schedules'; schedules: Schedule[] }
  | { type: 'usage'; provider: string; rate_limit: RateLimit }
  | { type: 'providers'; providers: ProviderInfo[] }
  | ({ type: 'team_suggested'; request: number } & TeamSuggestion)
  | { type: 'session_prompt'; prompt: SessionPrompt }
  | { type: 'servers'; servers: Server[] }
  | { type: 'own_server'; own_server: OwnServer }
  /** Whether a server sent to be saved was: null, or why not. `request` is the form's own number. */
  | { type: 'server_saved'; request: number; problem: string | null }
  | { type: 'agents'; agents: LibraryAgent[] }
  /** Whether a library agent sent to be saved was: null, or why not. */
  | { type: 'agent_saved'; request: number; problem: string | null }
  | { type: 'disk'; disk: Disk }
  | { type: 'notice'; level: Level; text: string }
);

export type Command =
  | { type: 'create_card'; draft: CardDraft; start: boolean }
  | { type: 'edit_card'; id: number; draft: CardDraft }
  | { type: 'move_card'; id: number; column: Column; position: number | null }
  | { type: 'delete_card'; id: number }
  | { type: 'merge_copy'; id: number }
  | { type: 'discard_copy'; id: number }
  | { type: 'start_card'; id: number }
  | { type: 'continue_card'; id: number }
  | { type: 'stop_card'; id: number }
  | { type: 'send_message'; id: number; text: string }
  | { type: 'interrupt'; id: number }
  | { type: 'answer_approval'; id: number; request: string; allow: boolean }
  | { type: 'create_schedule'; draft: ScheduleDraft }
  | { type: 'set_schedule_enabled'; id: number; enabled: boolean }
  | { type: 'delete_schedule'; id: number }
  | { type: 'run_schedule'; id: number }
  | { type: 'check_providers' }
  | { type: 'sign_in'; provider: string }
  | { type: 'sign_in_code'; provider: string; code: string }
  | { type: 'cancel_sign_in'; provider: string }
  | { type: 'add_account'; kind: string }
  | { type: 'remove_account'; provider: string }
  /** Have the architect propose its own team. `request` is the asker's number for the answer. */
  | { type: 'suggest_team'; request: number; description: string; cwd: string; provider: string; model: string | null; effort: string | null }
  | { type: 'cancel_suggestion'; request: number }
  /** What every session is told from its start, from now on. Null puts Arbor's own words back. */
  | { type: 'set_session_prompt'; text: string | null }
  /**
   * What one of a feature's agents runs on from here on: its architect, or the worker of that
   * name. Null leaves the choice to the CLI, or for a worker to the architect.
   */
  | { type: 'set_agent_model'; id: number; worker: string | null; model: string | null; effort: string | null }
  /**
   * Set up a tool server for every agent to use, or with an id change the one there is. With a
   * `request` number of the asker's own, whether it was saved is answered under that number.
   */
  | { type: 'save_server'; id: number | null; draft: ServerDraft; request: number | null }
  | { type: 'set_server_enabled'; id: number; enabled: boolean }
  | { type: 'delete_server'; id: number }
  /** Have each provider's app try a tool server, or with a null id all of them. */
  | { type: 'check_servers'; id: number | null }
  /** Sign in to a tool server in the browser. The page to open arrives with the server. */
  | { type: 'sign_in_server'; id: number }
  | { type: 'cancel_server_sign_in'; id: number }
  /** Forget the sign-in to a tool server. */
  | { type: 'sign_out_server'; id: number }
  /** Let programs other than Arbor's own agents use its tools, or stop letting them. */
  | { type: 'set_own_server'; enabled: boolean }
  /** Make a new key for those programs. The one before stops working. */
  | { type: 'renew_own_server_key' }
  /**
   * Put an agent in the library, or with an id change the one there is. With a `request` number
   * of the asker's own, whether it was saved is answered under that number.
   */
  | { type: 'save_agent'; id: number | null; draft: AgentDraft; request: number | null }
  /** Take an agent out of the library, and out of every team that used it. */
  | { type: 'delete_agent'; id: number };

/** A speech model dictation can use. */
export interface VoiceModel {
  id: string;
  label: string;
  note: string;
  bytes: number;
  installed: boolean;
}

/** Everything needed to offer dictation. Mirrors `arbor-voice`. */
export interface VoiceStatus {
  phase: 'idle' | 'starting' | 'recording' | 'transcribing';
  models: VoiceModel[];
  /** The id of the model in use. */
  model: string;
  /** A model being fetched right now. */
  download: { model: string; received: number; total: number } | null;
  microphones: string[];
  /** The chosen microphone; null is the system's default. */
  microphone: string | null;
  /** Set instead of everything else when this copy of Arbor has no dictation. */
  unavailable?: string;
}

export type VoiceUpdate =
  | { type: 'status'; status: VoiceStatus }
  | { type: 'level'; level: number; elapsed_ms: number }
  /** While recording: the words made out so far. Only for showing; `heard` is what was said. */
  | { type: 'partial'; text: string }
  | { type: 'heard'; text: string }
  | { type: 'problem'; text: string };

export type VoiceCommand =
  | { type: 'start'; hints: string[] }
  | { type: 'finish' }
  | { type: 'cancel' }
  | { type: 'download'; model: string | null }
  | { type: 'choose_model'; model: string }
  | { type: 'choose_microphone'; name: string | null }
  | { type: 'refresh' };

/** A Markdown file, as it is on disk now. Mirrors `arbor-core`'s `document` module. */
export interface DocumentFile {
  /** Where it is, in full. */
  path: string;
  text: string;
}

/** Which changes are wanted. Mirrors `arbor-core`'s `changes` module, as do the rest. */
export type ChangeScope = { kind: 'uncommitted' } | { kind: 'since'; commit: string } | { kind: 'commit'; id: string };

export interface Changes {
  /** The top folder of the repository; every file's path is relative to it. */
  root: string;
  files: FileChange[];
  /** There was more than is here: files were left out. */
  truncated: boolean;
}

export interface FileChange {
  path: string;
  /** What it was called before, when it was renamed. */
  old_path: string | null;
  status: 'added' | 'deleted' | 'modified' | 'renamed';
  binary: boolean;
  added: number;
  removed: number;
  hunks: Hunk[];
  /** It changed more than is here: lines were left out. */
  truncated: boolean;
}

export interface Hunk {
  old_start: number;
  new_start: number;
  /** What the lines are inside of, such as the function, when git can tell. */
  section: string;
  /** Each led by a space (unchanged), `+` (put in), `-` (taken out) or `\` (a remark of git's). */
  lines: string[];
}

export const COLUMNS: { id: Column; label: string; hint: string }[] = [
  { id: 'backlog', label: 'Backlog', hint: 'Described, not started' },
  { id: 'in_progress', label: 'In progress', hint: 'Agents are working' },
  { id: 'review', label: 'Review', hint: 'Waiting for you' },
  { id: 'done', label: 'Done', hint: 'Finished' },
];
