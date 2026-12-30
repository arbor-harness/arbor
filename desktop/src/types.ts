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
  /** Where it was put in the picture of the team, as [x, y]. Unset: wherever the picture lays it out. */
  at?: [number, number] | null;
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
  /** Whether the architect runs in its CLI's fast mode. Off unless chosen: it costs more. */
  architect_fast: boolean;
  architect_instructions: string | null;
  workers: Role[];
  /** The order the workers are used in. Empty leaves the order to the architect. */
  stages: Stage[];
  /** The agents from the library this team uses, by id. Read from the library at each start. */
  library: number[];
  /** The workflow this team was laid out by, by its id, if it was. It says where the team came from and no more. */
  workflow?: number | null;
  /** Whether the architect is to choose a workflow for the feature when it is first started. */
  choose_workflow?: boolean;
  /** Where what is not a stage was put in the picture, as [x, y]: "architect", "loose", "closing". */
  places?: Record<string, [number, number]>;
}

/** What a workflow is made of, as it is sent to be saved. */
export interface WorkflowDraft {
  /** What the person calls it: "Build and review". */
  name: string;
  /** What kind of work it is for. An architect asked to choose reads this to decide. */
  description: string;
  /** The team it gives a feature. Its provider is the one its model names belong to. */
  team: TeamDesign;
}

/** A way of laying work out, kept to follow in any feature. Mirrors `arbor-core`'s `workflow`. */
export interface Workflow extends WorkflowDraft {
  id: number;
}

/** The architect's answer when asked what team it wants: the team, or why there is none. */
export interface TeamSuggestion {
  team: TeamDesign | null;
  /** Why this team, in the architect's words. */
  reasoning: string | null;
  problem: string | null;
}

/** An image or other file the person put in with what they said, kept by Arbor. */
export interface Image {
  /** What Arbor keeps it as. */
  id: string;
  /** What the person's own file was called. */
  name: string;
}

export interface CardDraft {
  title: string;
  description: string;
  /** The images and other files that go with the description, shown to the architect along with it. */
  images?: Image[];
  cwd: string;
  team: TeamDesign;
  permission_mode: PermissionMode;
  /** The ticket it is for in a tracker outside Arbor, such as Linear: its web address, or its id there. */
  ticket?: string | null;
}

/** What a feature's agents work until it is met: they are sent back to it each time they stop. */
export interface Goal {
  text: string;
  /** A command that passes once the goal is met, run in the feature's folder. */
  check?: string | null;
  /** How often the agents may be sent back, and how often they have been. */
  limit: number;
  rounds: number;
  /** `blocked`: the architect cannot go on without the person. `gave_up`: the limit was reached. */
  standing: 'open' | 'met' | 'blocked' | 'gave_up';
  /** What was last found: what shows it is met, why it is blocked, or how the check went. */
  last?: string | null;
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
  /**
   * Where its conversation was had, when the card has since been moved to another provider and
   * has said nothing there yet. Continued, the architect there is told what was said.
   */
  moved_from?: { provider: string; session: string | null } | null;
  /** What its agents work until it is met, when the person set that. */
  goal?: Goal | null;
  /** Where the work stands, in the architect's own words, as it last noted it. */
  progress: ProgressNote | null;
  /** The notes before the current one, oldest first. */
  earlier_notes: ProgressNote[];
  /** The commits and pull requests its agents shipped, checked by Arbor. Kept oldest first; `latestShipped` gives the order to show them in. */
  shipped: Shipped[];
  /** When it was made and each time it changed column since, oldest first. Empty for cards
   * made before this was kept. */
  moves: Move[];
  /** The commit its folder was at when its agents were last started on its brief, if known. */
  started_from?: string | null;
  /** The schedule this card is a run of; null for an ordinary feature. */
  schedule: number | null;
  /** The watch this card is a run of, if it is one: kept off the board like a schedule's run. */
  watch?: number | null;
  /** A chat: a conversation with a model that builds nothing. Kept off the board. */
  chat?: boolean;
  /** Set once the feature was put away: off the board, its conversation kept as its story. */
  archived?: Archived | null;
}

/** A card arriving in a column: made (in the backlog), or moved there. */
export interface Move {
  column: Column;
  at_ms: number;
}

/** What was noted of a feature when it was put away. */
export interface Archived {
  at_ms: number;
  /** The last thing its architect said. */
  report?: string | null;
  /** The changes its agents made to files, a line each. */
  changed?: string[];
}

/** One line of a feature's conversation, read back as a story. */
/** What one agent used on one model, over a whole feature. */
export interface SpendLine {
  /** The worker's id; null for the architect. */
  agent: string | null;
  name: string;
  model: string | null;
  /** 0 when not known. */
  requests: number;
  /** Tokens read that were not in the cache. */
  input: number;
  cache_write: number;
  cache_read: number;
  output: number;
  /** Tokens known only as a total, counted in none of the others. */
  unsplit: number;
  /** At API list prices, where the model's are known. */
  cost_usd: number | null;
  /** That cost by its kinds, where the requests were logged one by one and priced. */
  costs: SpendCosts | null;
  /** For a line on a local model: what its tokens would have cost on the model in `instead_of`. */
  instead_usd: number | null;
  instead_of: string | null;
}

/** What requests cost by the kind of token, and what the cache did to that. */
export interface SpendCosts {
  input: number;
  cache_write: number;
  cache_read: number;
  output: number;
  /** How much less reading back from the cache cost than reading the same fresh. */
  saved_reading: number;
  /** How much more writing to the cache cost than reading the same fresh. */
  extra_writing: number;
}

export interface FeatureSpend {
  card: number;
  lines: SpendLine[];
}

export interface StoryLine {
  teller: 'person' | 'architect' | 'worker' | 'note' | 'changed' | 'arbor';
  /** Which worker, or which other session. */
  name?: string;
  text: string;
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

/** How one run of a schedule went. */
export interface ScheduleRun {
  at_ms: number;
  /** Whether the question reached the session, or the agent finished its task. */
  delivered: boolean;
  note: string;
  /** What the agent reported when it was done, for a schedule that runs one. */
  report: string | null;
  /** What the agent did, a line for each thing. Kept for the latest run only. */
  steps: string[];
  took_ms: number | null;
  /** The run's card while it exists; null for old runs, local-model runs, or once deleted. */
  card: number | null;
}

/** What a schedule runs on a task of its own: an agent from the library alone, or a workflow's whole team. */
export interface AgentJob {
  /** The library agent's id. 0, and not looked at, when it runs a workflow. */
  agent: number;
  /** The workflow's id, for a schedule that runs one: its team does the task. */
  workflow?: number | null;
  cwd: string;
  permission_mode: PermissionMode;
}

/** Something done on a timer: a question put to a card's session, or a task given to a workflow's team or to one agent. */
export interface Schedule {
  id: number;
  /** The card whose session is asked; null for a schedule that runs an agent. */
  card: number | null;
  /** The question, or the agent's task. */
  question: string;
  /** Five-field cron expression, in this machine's local time. */
  cron: string;
  enabled: boolean;
  job: AgentJob | null;
  last_run: ScheduleRun | null;
  /** The runs before the last, oldest first. */
  earlier_runs: ScheduleRun[];
  /** The timing in words. */
  description: string;
  /** When it next comes due; null while switched off. */
  next_run_ms: number | null;
  /** Its agent, while that is at work. */
  running: { since_ms: number; doing: string | null; card: number | null } | null;
  /** Who set it up with Arbor's tools, when that was not the person: "an agent of the feature …". */
  made_by?: string | null;
  /** A workflow's test, kept as a hidden schedule owned by the workflow: not a schedule to the person. */
  trial?: boolean;
}

export interface ScheduleDraft {
  card: number | null;
  question: string;
  cron: string;
  job: AgentJob | null;
}

/** Where a watch reads from, with no model: a read-only tool of a tool server, a web address read with GET, or a command that prints. Secrets by name only. */
export type WatchSource =
  | { kind: 'tool'; server: number; tool: string; arguments: unknown }
  | { kind: 'address'; url: string; headers: string[] }
  | { kind: 'command'; command: string; env: string[] };

/** A source as a form sends it: a secret's value left out keeps the saved one. */
export type WatchSourceDraft =
  | { kind: 'tool'; server: number; tool: string; arguments: unknown }
  | { kind: 'address'; url: string; headers: { name: string; value?: string | null }[] }
  | { kind: 'command'; command: string; env: { name: string; value?: string | null }[] };

/** How what a source returns is made into items. */
export interface WatchReading {
  /** Path to the items; '' for the whole result. */
  items: string;
  split?: { by: 'lines' } | { by: 'pattern'; pattern: string } | { by: 'table'; delimiter?: string };
  when: { path: string; is: 'equal' | 'not_equal' | 'above' | 'below' | 'at_least' | 'at_most' | 'contains' | 'lacks' | 'matches' | 'present' | 'absent'; value?: unknown }[];
  id: string[];
  ignore: string[];
  title?: string;
  time?: string;
  pages?: { argument: string; cursor?: string; first?: number };
}

export interface WatchCounts {
  appear: boolean;
  change: boolean;
  go: boolean;
}

/** Provider 'local' with a local model's name as `model`. */
export interface WatchModel {
  provider: string;
  model: string | null;
}

export type WatchStart = (
  | { runs: 'agent'; agent: number }
  | { runs: 'workflow'; workflow: number }
  | { runs: 'architect'; provider: string; model: string | null; effort: string | null }
) & { cwd: string; other_folders?: WatchFolder[]; permission_mode: PermissionMode };

/** Another folder a watch's runs may work in, and what it holds, which triage chooses by. */
export interface WatchFolder {
  cwd: string;
  about: string;
}

export type WatchVerdict = 'waiting' | 'missed' | 'ignore' | 'note' | 'join' | 'start';
export type WatchHappened = 'appeared' | 'changed' | 'went';

export interface WatchLogged {
  n: number;
  at_ms: number;
  id: string;
  title: string;
  text: string;
  what: WatchHappened;
  verdict: WatchVerdict;
  why: string;
  run?: number;
  /** What the person said it should have been. */
  should?: WatchVerdict;
}

export interface WatchRun {
  n: number;
  title: string;
  items: string[];
  card: number | null;
  state: 'waiting' | 'at_work' | 'ended';
  began_ms: number;
  ended_ms: number | null;
  note: string;
  report: string | null;
  /** The folder it works in, when it is not the watch's usual one. */
  cwd?: string;
}

export interface WatchTrouble {
  kind: 'unreachable' | 'sign_in' | 'too_often' | 'no_fit' | 'refused';
  why: string;
  since_ms: number;
}

/** Something read every so often with no model, what is new put to a triage model, which may start work. */
export interface Watch {
  id: number;
  name: string;
  source: WatchSource;
  words: string;
  reading: WatchReading;
  counts: WatchCounts;
  every_secs: number;
  brief: string;
  triage: WatchModel;
  start: WatchStart;
  enabled: boolean;
  /** Who set it up, when not the person. */
  made_by?: string;
  /** Why Arbor switched it off until the person switches it on, as a sentence to show. */
  held?: string;
  examples: { what: WatchHappened; text: string; was: WatchVerdict; should: WatchVerdict }[];
  /** The source in words, with the command or address in full. */
  from: string;
  next_check_ms: number | null;
  checking: boolean;
  sorting: boolean;
  settled: boolean;
  last_ok_ms: number | null;
  trouble: WatchTrouble | null;
  triage_trouble: string | null;
  /** Items held for triage. */
  waiting: number;
  /** Items there now. */
  here: number;
  by_text: boolean;
  missed: number;
  /** What triage used. */
  spent: { turns: number; tokens_in: number; tokens_out: number };
  /** Oldest first. */
  runs: WatchRun[];
  /** Oldest first, the last 120. */
  log: WatchLogged[];
}

export interface WatchDraft {
  name: string;
  source: WatchSourceDraft;
  words: string;
  reading: WatchReading;
  counts: WatchCounts;
  every_secs: number | null;
  brief: string;
  triage: WatchModel;
  start: WatchStart;
}

/** A watch as it is kept, without what is shown of it while it is read. */
export type WatchStored = Pick<Watch, 'id' | 'name' | 'source' | 'words' | 'reading' | 'counts' | 'every_secs' | 'brief' | 'triage' | 'start' | 'enabled' | 'examples'>;

/** A watch set up from words: a draft, never saved until the person says so, told in sentences. */
/** What the person has said towards a watch and what came of it, kept until a watch is made of it. */
export interface WatchWords {
  text: string;
  /** What was said since the draft shown was made, and answered with no draft. */
  held: string[];
  asked: { request: number; said: string[]; typed: boolean } | null;
  /** The request whose answer has been taken in, and the one whose answer brought the draft shown. */
  taken: number | null;
  drafted: number | null;
  /** The latest answer that brought a draft, and the latest of all. */
  shown: WatchSetUp | null;
  last: WatchSetUp | null;
  /** What the person said its runs may do without asking, once they have: never the model's to say. */
  mode?: PermissionMode;
}

export interface WatchSetUp {
  /** Its id is 0 for a new one. */
  watch: WatchStored | null;
  reads: string;
  found: string;
  starts: string;
  /** What reading it once found; null while `confirm` is awaited. */
  tried: WatchTry | null;
  /** The command or address proposed, in full, not yet run or read. */
  confirm: string | null;
  missing: string | null;
  nearest: string[];
  note: string;
  looked_up: string[];
  by: string;
  problem: string | null;
}

export interface WatchItem {
  id: string;
  title: string;
  text: string;
  hash: string;
  at_ms: number | null;
  by_text: boolean;
}

/** What a source gave when tried, read as a reading would read it; with a reading worked out, if one was asked for. */
export interface WatchTry {
  items: WatchItem[];
  entries: number;
  list: boolean;
  by_text: boolean;
  cut: boolean;
  sample: string;
  problem: string | null;
  proposed: { name: string; reading: WatchReading; counts: WatchCounts; note: string } | null;
}

export interface WatchTool {
  name: string;
  description: string;
  schema: unknown;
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
  /** What the agents left running behind their turns, such as a watch, each by its description. */
  background: string[];
  /** When the architect asked to be woken to look at something again. */
  wakes_ms: number | null;
  info: SessionInfo | null;
  headline: string | null;
  last_turn: TurnSummary | null;
  approvals: ApprovalView[];
  nodes: NodeView[];
  /** Null when the team was given no stages. */
  plan: PlanView | null;
  /** Stopped in the middle of work without being asked to: Arbor was closed, or died. */
  interrupted: boolean;
  /** The agents are gone because the person stopped them, not because Arbor was closed. */
  stopped: boolean;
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
  | { type: 'user'; text: string; from: 'person' | 'schedule' | 'watch' | 'tools'; images?: Image[] }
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
  /** What to call it, for a window the interface has no words of its own for. */
  label?: string | null;
  /** The models it covers, when they are not the provider's own. Not shown unless asked for. */
  group?: string | null;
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
  /** Whether it can run in the CLI's fast mode. */
  fast: boolean;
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
  /** Its agents are given the server, and it cannot try one beforehand: nothing was found out. */
  untried: boolean;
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

/** How much a local model is trusted with: chores only, or a worker's self-contained tasks too. */
export type Strength = 'small' | 'capable';

/** What came of having a local model answer something, to see what it can do. */
export interface LocalTried {
  /** Why it cannot be given tasks, if it cannot. */
  problem: string | null;
  /** Whether it called the tool it was offered. Null when it never got that far. */
  tools: boolean | null;
  /** Whether it read the picture it was shown. Null when it never got that far. */
  sees: boolean | null;
  tokens_per_second: number | null;
  /** Things worth knowing that do not stand in its way. */
  notes: string[];
}

/**
 * A model on the person's own computer, set up to be given a feature's small tasks. The key of
 * its server, if it has one, never comes here.
 */
export interface LocalModel {
  id: number;
  /** How an architect refers to it. */
  name: string;
  /** Where its server takes chat completions from. */
  url: string;
  /** What its server calls it. */
  model: string;
  enabled: boolean;
  strength: Strength;
  /** What to give it, in the person's own words. */
  tasks: string;
  /** How hard it should think, in its server's words; null leaves that to the model. */
  effort: string | null;
  /** Whether it used a tool when last tried; null until it has been. */
  tools: boolean | null;
  /** Whether it read a picture when last tried; null until it has been. One that does can use the computer. */
  sees: boolean | null;
  /** How many tasks its server is given at once. One beyond that waits its turn. */
  at_once: number;
  has_key: boolean;
  /** Its server is on this computer. What is sent to any other leaves the machine. */
  on_this_computer: boolean;
  /** Whether it is there is being asked. */
  checking: boolean;
  /** Why it cannot be given tasks as things stand, if it cannot. */
  problem: string | null;
  /** It is being tried. */
  trying: boolean;
  /** What came of trying it last, since Arbor started. */
  tried: LocalTried | null;
}

/** A local model as it is sent to be saved. A null key keeps the saved one; an empty one removes it. */
export interface LocalDraft {
  name: string;
  url: string;
  model: string;
  enabled: boolean;
  strength: Strength;
  tasks: string;
  effort: string | null;
  at_once: number;
  key: string | null;
}

/** A model server that was found, and the models it has. */
export interface FoundServer {
  /** What kind of server it is, as far as can be told. */
  label: string;
  url: string;
  models: FoundModel[];
}

export interface FoundModel {
  id: string;
  /** What is known of it in a few words, such as its size. */
  note: string | null;
  /** It does not run on this computer: its server passes what it is sent on to a service elsewhere. */
  elsewhere: boolean;
}

/** Everything about local models. */
export interface LocalView {
  models: LocalModel[];
  /** The servers found running on this computer when last looked for. */
  found: FoundServer[];
  finding: boolean;
  /** What every architect started from now on is told about them, word for word. */
  brief: string | null;
  /** Every one of them is switched off for now: none is given work until they are back on. */
  off?: boolean;
}

export interface Snapshot {
  seq: number;
  cards: Card[];
  runs: { card: number; run: RunView; transcripts: Entry[][] }[];
  schedules: Schedule[];
  watches?: Watch[];
  usage: { provider: string; rate_limit: RateLimit }[];
  default_cwd: string;
  /** The first is offered by default. */
  providers: ProviderInfo[];
  session_prompt: SessionPrompt;
  servers: Server[];
  own_server: OwnServer;
  /** The agents designed to use in any feature. */
  agents: LibraryAgent[];
  /** The ways of laying work out kept to follow in any feature. */
  workflows?: Workflow[];
  /** The features about to start, their architects choosing a workflow first. */
  choosing?: number[];
  local: LocalView;
  warnings: string[];
  disk: Disk;
  /** How many days a done feature stays on the board before it is put away; null for never. */
  archive_after_days?: number | null;
  /** Whether agents started from now on may work in the person's own browser. */
  browser?: boolean;
  /** Whether agents may see the screen and work the mouse and keyboard. Absent where this Arbor cannot. */
  computer?: boolean;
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
  | { type: 'archiving'; after_days: number | null }
  | { type: 'browser'; on: boolean }
  | { type: 'computer'; on: boolean }
  | { type: 'transcript'; card: number; node: number; items: { index: number; entry: Entry }[] }
  | { type: 'schedules'; schedules: Schedule[] }
  | { type: 'watches'; watches: Watch[] }
  | { type: 'watch_tried'; request: number; tried: WatchTry }
  | { type: 'watch_setting_up'; request: number; doing: string }
  | { type: 'watch_set_up'; request: number; set_up: WatchSetUp }
  | { type: 'watch_tools'; request: number; server: number; tools: WatchTool[]; problem: string | null }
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
  | { type: 'workflows'; workflows: Workflow[] }
  /** Whether a workflow sent to be saved was: null, or why not. */
  | { type: 'workflow_saved'; request: number; problem: string | null }
  /** Which features are about to start, their architects choosing a workflow first. */
  | { type: 'choosing'; cards: number[] }
  | { type: 'disk'; disk: Disk }
  | { type: 'local'; local: LocalView }
  /** Whether a local model sent to be saved was: null, or why not. */
  | { type: 'local_saved'; request: number; problem: string | null }
  /** The models of the server at an address that was typed, or why there is no list. */
  | { type: 'local_listed'; request: number; server: FoundServer | null; problem: string | null }
  | { type: 'notice'; level: Level; text: string }
);

export type Command =
  | { type: 'create_card'; draft: CardDraft; start: boolean }
  | { type: 'edit_card'; id: number; draft: CardDraft }
  | { type: 'set_permissions'; id: number; mode: PermissionMode }
  | { type: 'set_goal'; id: number; goal: { text: string; check: string | null; limit: number } | null }
  | { type: 'move_card'; id: number; column: Column; position: number | null }
  | { type: 'delete_card'; id: number }
  | { type: 'archive_card'; id: number }
  | { type: 'archive_done' }
  | { type: 'restore_card'; id: number }
  | { type: 'set_archive_after'; days: number | null }
  | { type: 'set_browser'; on: boolean }
  /** Let agents see the screen and work the mouse and keyboard, or stop letting them. */
  | { type: 'set_computer'; on: boolean }
  | { type: 'merge_copy'; id: number }
  | { type: 'discard_copy'; id: number }
  | { type: 'start_card'; id: number }
  | { type: 'continue_card'; id: number }
  | { type: 'stop_card'; id: number }
  | { type: 'switch_now'; id: number }
  | { type: 'send_message'; id: number; text: string; images?: Image[] }
  | { type: 'interrupt'; id: number }
  | { type: 'answer_approval'; id: number; request: string; allow: boolean }
  | { type: 'create_schedule'; draft: ScheduleDraft }
  | { type: 'update_schedule'; id: number; draft: ScheduleDraft }
  | { type: 'set_schedule_enabled'; id: number; enabled: boolean }
  | { type: 'delete_schedule'; id: number }
  | { type: 'run_schedule'; id: number }
  | { type: 'stop_schedule'; id: number }
  | { type: 'create_watch'; draft: WatchDraft }
  | { type: 'update_watch'; id: number; draft: WatchDraft }
  | { type: 'set_watch_enabled'; id: number; enabled: boolean }
  | { type: 'delete_watch'; id: number }
  | { type: 'check_watch'; id: number }
  | { type: 'try_watch'; request: number; source: WatchSourceDraft; reading: WatchReading; watch?: number; cwd?: string }
  | { type: 'set_up_watch'; request: number; model?: WatchModel; said: string[]; draft?: WatchDraft; watch?: number; confirmed?: boolean }
  | { type: 'work_out_watch'; request: number; source: WatchSourceDraft; words: string; model: WatchModel; watch?: number; cwd?: string }
  | { type: 'list_watch_tools'; request: number; server: number }
  | { type: 'mark_watch_verdict'; id: number; line: number; should: WatchVerdict | null }
  | { type: 'stop_watch_run'; id: number; run: number }
  | { type: 'test_workflow'; id: number; cwd: string; permission_mode: PermissionMode; prompt?: string }
  /** Start a chat with a model, opened with `text`. It builds nothing. */
  | { type: 'create_chat'; text: string; images?: Image[]; cwd: string; provider: string; model: string | null; effort: string | null }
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
   * name. Null leaves the choice to the CLI, or for a worker to the architect. Fast mode is
   * the architect's alone.
   */
  | { type: 'set_agent_model'; id: number; worker: string | null; model: string | null; effort: string | null; fast: boolean }
  /** Move a feature to another provider, its architect on this model, effort and fast mode there. */
  | { type: 'set_provider'; id: number; provider: string; model: string | null; effort: string | null; fast: boolean }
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
  | { type: 'delete_agent'; id: number }
  /** Keep a workflow, or with an id change the one there is. Answered under `request` like an agent. */
  | { type: 'save_workflow'; id: number | null; draft: WorkflowDraft; request: number | null }
  /** Forget a workflow. The features laid out by it keep their teams. */
  | { type: 'delete_workflow'; id: number }
  /** Set up a local model, or with an id change the one there is. It is tried straight away. */
  | { type: 'save_local_model'; id: number | null; draft: LocalDraft; request: number | null }
  | { type: 'set_local_model_enabled'; id: number; enabled: boolean }
  | { type: 'delete_local_model'; id: number }
  /** Look for model servers in the usual places on this computer. */
  | { type: 'find_local_models' }
  /** List the models of the server at a typed address. With an id and no key, that model's saved key is used. */
  | { type: 'list_local_models'; request: number; url: string; key: string | null; id: number | null }
  /** Have a local model answer something, to see whether it uses tools and how fast it is. */
  | { type: 'try_local_model'; id: number }
  /** Ask whether each local model that is switched on is there. */
  | { type: 'check_local_models' }
  /** Switch every local model off for now, stopping what they are at work on, or back on. */
  | { type: 'set_local_models_off'; off: boolean };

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
  /** Asked for everything since a commit: the commits made in the folder since, newest first. */
  commits: MadeCommit[];
}

/** A commit made in a feature's folder. */
export interface MadeCommit {
  id: string;
  /** The first line of what it says it does. */
  subject: string;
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
