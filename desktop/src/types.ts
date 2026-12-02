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
}

export interface TeamDesign {
  /** Which CLI runs this team, by its provider's id. The workers are that CLI's own sub-agents. */
  provider: string;
  architect_model: string | null;
  architect_instructions: string | null;
  workers: Role[];
}

export interface CardDraft {
  title: string;
  description: string;
  cwd: string;
  team: TeamDesign;
  permission_mode: PermissionMode;
}

export interface Card extends CardDraft {
  id: number;
  column: Column;
  /** Set once the card has a conversation, which can then be continued or asked questions. */
  session: string | null;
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
}

export type ToolState =
  | { status: 'running' }
  | { status: 'awaiting_approval' }
  | { status: 'done'; output: string; is_error: boolean }
  | { status: 'abandoned' };

export type Answer = { status: 'pending' } | { status: 'given'; text: string } | { status: 'failed'; reason: string };

/** One thing in an agent's terminal. */
export type Entry =
  | { type: 'user'; text: string; from: 'person' | 'schedule' }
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
}

/** A CLI that can run a feature's agents, and what it offers on this machine right now. */
export interface ProviderInfo {
  id: string;
  label: string;
  status: 'checking' | 'ready' | 'unavailable';
  /** Why it cannot be used, or something to know before using it. */
  problem: string | null;
  /** How its CLI is logged in, in a few words. */
  account: string | null;
  version: string | null;
  models: ModelChoice[];
}

export interface Snapshot {
  seq: number;
  cards: Card[];
  runs: { card: number; run: RunView; transcripts: Entry[][] }[];
  schedules: Schedule[];
  usage: { provider: string; rate_limit: RateLimit }[];
  default_cwd: string;
  /** The first is offered by default. */
  providers: ProviderInfo[];
  warnings: string[];
}

export type Update = { seq: number } & (
  | { type: 'board'; cards: Card[] }
  | { type: 'run'; card: number; run: RunView }
  | { type: 'run_removed'; card: number }
  | { type: 'transcript'; card: number; node: number; items: { index: number; entry: Entry }[] }
  | { type: 'schedules'; schedules: Schedule[] }
  | { type: 'usage'; provider: string; rate_limit: RateLimit }
  | { type: 'providers'; providers: ProviderInfo[] }
  | { type: 'notice'; level: Level; text: string }
);

export type Command =
  | { type: 'create_card'; draft: CardDraft; start: boolean }
  | { type: 'edit_card'; id: number; draft: CardDraft }
  | { type: 'move_card'; id: number; column: Column; position: number | null }
  | { type: 'delete_card'; id: number }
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
  | { type: 'check_providers' };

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

export const COLUMNS: { id: Column; label: string; hint: string }[] = [
  { id: 'backlog', label: 'Backlog', hint: 'Described, not started' },
  { id: 'in_progress', label: 'In progress', hint: 'Agents are working' },
  { id: 'review', label: 'Review', hint: 'Waiting for you' },
  { id: 'done', label: 'Done', hint: 'Finished' },
];
