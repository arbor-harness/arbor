// One feature: its agents as a tree, and under it either the selected agent's terminal or the
// feature's brief and team design.

import { ArrowLeft, Folder, FolderOpen, Play, SendHorizontal, Square, Trash2, UserMinus } from 'lucide-react';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { count, duration, shortModel } from '../format';
import { useStore } from '../store';
import { moveTeam, newWorker, permissionChoices, teamProblem } from '../team';
import { COLUMNS, type ApprovalView, type Card, type CardDraft, type ModelChoice, type NodeView, type Role, type RunView } from '../types';
import { AgentTree, type TreeItem } from './AgentTree';
import { SpeechArea } from './Dictation';
import { Terminal } from './Terminal';
import { Button, Chip, Field, NodeMark, ToneDot, runTone, toneLabel } from './ui';

type Tab = 'activity' | 'design';

export function Feature({ card }: { card: Card }) {
  const run = useStore((s) => s.runs[card.id]);
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const ask = useStore((s) => s.ask);
  const toast = useStore((s) => s.toast);
  const { draft, change, flush } = useDraft(card);
  const [tab, setTab] = useState<Tab>(run ? 'activity' : 'design');
  /** Which part of the team is being edited: the architect or a worker by position. */
  const [designing, setDesigning] = useState<'architect' | number>('architect');

  // The moment agents start, show what they are doing.
  const hasRun = run !== undefined;
  useEffect(() => setTab(hasRun ? 'activity' : 'design'), [hasRun]);

  const start = () => {
    const problem = teamProblem(draft.team);
    if (problem) return toast('error', problem);
    flush();
    send({ type: 'start_card', id: card.id });
  };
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

  const tone = runTone(run);
  const column = COLUMNS.find((c) => c.id === card.column)!;

  return (
    <div className="feature">
      <header className="feature-head">
        <button type="button" className="icon-btn" onClick={() => open({ kind: 'board' })} aria-label="Back to the board">
          <ArrowLeft size={17} />
        </button>
        <div className="feature-title">
          <h1>{draft.title || 'Untitled feature'}</h1>
          <div className="feature-chips">
            <Chip tone={card.column}>{column.label}</Chip>
            {run && (
              <Chip tone={tone}>
                <ToneDot tone={tone} />
                {toneLabel(tone)}
              </Chip>
            )}
            <Chip title={card.cwd}>
              <Folder size={11} />
              <span className="mono">{card.cwd}</span>
            </Chip>
            {run?.info?.auth.kind === 'api_key' && (
              <Chip tone="failed" title="Billed per token to an API account, not covered by a subscription">
                API key: {run.info.auth.source}
              </Chip>
            )}
          </div>
        </div>
        <div className="feature-actions">
          {run?.live ? (
            <Button icon={<Square size={12} fill="currentColor" />} onClick={() => send({ type: 'stop_card', id: card.id })}>
              Stop agents
            </Button>
          ) : card.session ? (
            <>
              {/* It has a conversation: pick that up, or throw it away and begin from the brief. */}
              <Button onClick={restart}>Start again</Button>
              <Button variant="primary" icon={<Play size={13} fill="currentColor" />} onClick={() => send({ type: 'continue_card', id: card.id })}>
                Continue
              </Button>
            </>
          ) : (
            <Button variant="primary" icon={<Play size={13} fill="currentColor" />} onClick={start}>
              Start
            </Button>
          )}
          <button type="button" className="icon-btn" onClick={remove} aria-label="Delete this feature" title="Delete this feature">
            <Trash2 size={16} />
          </button>
        </div>
      </header>

      <div className="tabs" role="tablist">
        <button type="button" role="tab" aria-selected={tab === 'activity'} className={tab === 'activity' ? 'is-active' : ''} disabled={!run} onClick={() => setTab('activity')}>
          Agents at work
        </button>
        <button type="button" role="tab" aria-selected={tab === 'design'} className={tab === 'design' ? 'is-active' : ''} onClick={() => setTab('design')}>
          Brief and team
        </button>
        {tab === 'design' && run && <span className="tabs-note">Changes here apply the next time this feature is started.</span>}
      </div>

      {tab === 'activity' && run ? (
        <Activity card={card} run={run} />
      ) : (
        <Design card={card} draft={draft} change={change} selected={designing} select={setDesigning} />
      )}
    </div>
  );
}

/** The card's editable fields, saved shortly after the last keystroke. */
function useDraft(card: Card) {
  const send = useStore((s) => s.send);
  const [draft, setDraft] = useState<CardDraft>(() => ({
    title: card.title,
    description: card.description,
    cwd: card.cwd,
    team: card.team,
    permission_mode: card.permission_mode,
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
  return { draft, change, flush };
}

// ---------------------------------------------------------------------------------------------
// Agents at work

function Activity({ card, run }: { card: Card; run: RunView }) {
  const selected = useStore((s) => s.selectedNode[card.id] ?? 0);
  const selectNode = useStore((s) => s.selectNode);
  const entries = useStore((s) => s.transcripts[card.id]?.[selected]);
  const node = run.nodes[selected] ?? run.nodes[0];

  const items: TreeItem[] = run.nodes.map((n) => ({
    id: String(n.id),
    parent: n.parent === null ? null : String(n.parent),
    children: n.children.map(String),
    title: n.title,
    role: n.role,
    model: n.model,
    state: n.state,
    status: nodeStatus(n),
    awaiting: n.awaiting_approval,
  }));
  const approval = run.approvals[0];

  return (
    <div className="feature-body">
      <section className="tree-pane" aria-label="Agents">
        <AgentTree items={items} root="0" selected={String(node.id)} onSelect={(id) => selectNode(card.id, Number(id))} />
      </section>

      <section className="terminal-pane" aria-label={`Terminal of ${node.title}`}>
        <header className="terminal-head">
          <NodeMark state={node.state} awaiting={node.awaiting_approval} />
          <span className="terminal-title">{node.title}</span>
          {node.role && node.role !== node.title && <Chip>{node.role}</Chip>}
          {node.model && <Chip>{shortModel(node.model)}</Chip>}
          <span className="terminal-meta">
            {node.tokens !== null && <span>{count(node.tokens)} tokens</span>}
            {node.tool_uses !== null && <span>{node.tool_uses} tool calls</span>}
            {node.id === 0 && run.status === 'working' && run.working_since_ms !== null && <Elapsed since={run.working_since_ms} />}
          </span>
        </header>
        {/* A fresh terminal per agent, so each remembers its own scroll position rules. */}
        <Terminal key={`${card.id}:${node.id}`} entries={entries ?? EMPTY} empty={emptyTerminal(node)} />
        {approval && <Approval card={card.id} approval={approval} asker={run.nodes[approval.node]} waiting={run.approvals.length - 1} />}
        <Composer card={card.id} run={run} viewingWorker={node.id !== 0} />
      </section>
    </div>
  );
}

const EMPTY: never[] = [];

function nodeStatus(node: NodeView): string {
  const used = node.tokens !== null ? ` · ${count(node.tokens)} tokens` : '';
  switch (node.state) {
    case 'working':
      return node.activity ?? 'Working…';
    case 'planned':
      return node.description ?? 'Not started';
    case 'idle':
      return 'Waiting for you';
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

function Approval({ card, approval, asker, waiting }: { card: number; approval: ApprovalView; asker: NodeView | undefined; waiting: number }) {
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

function Composer({ card, run, viewingWorker }: { card: number; run: RunView; viewingWorker: boolean }) {
  const send = useStore((s) => s.send);
  // Codex takes a message into the turn under way; Claude Code holds it until the turn ends.
  const joinsTurn = useStore((s) => s.cards.find((c) => c.id === card)?.team.provider === 'codex');
  const [text, setText] = useState('');
  const box = useRef<HTMLTextAreaElement>(null);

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

  if (!run.live) {
    return <div className="composer composer-off">These agents have stopped. Continue to pick the conversation back up.</div>;
  }
  const submit = () => {
    if (!text.trim()) return;
    send({ type: 'send_message', id: card, text });
    setText('');
  };
  const working = run.status === 'working';
  return (
    <div className="composer">
      <SpeechArea
        ref={box}
        rows={1}
        value={text}
        placeholder={
          viewingWorker
            ? 'Message the architect (workers only hear from the architect)…'
            : working
              ? joinsTurn
                ? 'Add a message to the turn under way…'
                : 'Queue a message for when this turn ends…'
              : 'Message the architect…'
        }
        onValue={setText}
        onKeyDown={(event) => {
          if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
            event.preventDefault();
            submit();
          }
        }}
      />
      {working && (
        <Button icon={<Square size={11} fill="currentColor" />} onClick={() => send({ type: 'interrupt', id: card })} title="Stop the current turn">
          Stop turn
        </Button>
      )}
      <Button variant="primary" icon={<SendHorizontal size={14} />} disabled={!text.trim()} onClick={submit} aria-label="Send" />
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Brief and team

interface DesignProps {
  draft: CardDraft;
  change(patch: Partial<CardDraft>): void;
  selected: 'architect' | number;
  select(part: 'architect' | number): void;
  /** The feature as saved, for what changing its provider would leave behind. */
  card: Card;
}

function Design({ card, draft, change, selected, select }: DesignProps) {
  const backend = useStore((s) => s.backend);
  const providers = useStore((s) => s.providers);
  const send = useStore((s) => s.send);
  const { team } = draft;
  const workers = team.workers;
  const editing = typeof selected === 'number' ? workers[selected] : undefined;
  const provider = providers.find((p) => p.id === team.provider);
  const models = provider?.models ?? [];
  const usual = models.find((model) => model.default);
  // The model the architect would run on, when it is one the provider has told us about.
  const leading = team.architect_model ? models.find((model) => model.id === team.architect_model) : usual;

  const items: TreeItem[] = [
    {
      id: 'architect',
      parent: null,
      children: [...workers.map((_, i) => `w${i}`), 'add'],
      title: 'architect',
      role: null,
      model: team.architect_model || (usual ? `${usual.id} (default)` : 'default model'),
      state: 'idle',
      status: workers.length ? 'Plans the work and delegates it' : 'Decides what help it needs',
    },
    ...workers.map((worker, i) => ({
      id: `w${i}`,
      parent: 'architect',
      children: [],
      title: worker.name || 'unnamed',
      role: null,
      model: worker.model || 'same as architect',
      state: 'planned' as const,
      status: worker.description || 'Needs a description',
    })),
    { id: 'add', parent: 'architect', children: [], title: 'Add a worker', role: null, model: null, state: 'add', status: '' },
  ];

  const setWorkers = (next: Role[]) => change({ team: { ...team, workers: next } });
  const onSelect = (id: string) => {
    if (id === 'add') {
      setWorkers([...workers, newWorker(workers, team.provider)]);
      select(workers.length);
    } else {
      select(id === 'architect' ? 'architect' : Number(id.slice(1)));
    }
  };
  const editWorker = (patch: Partial<Role>) => {
    if (typeof selected !== 'number') return;
    setWorkers(workers.map((worker, i) => (i === selected ? { ...worker, ...patch } : worker)));
  };
  const problem = teamProblem(team);

  return (
    <div className="feature-body">
      <section className="tree-pane" aria-label="Team">
        <AgentTree items={items} root="architect" selected={editing ? `w${selected}` : 'architect'} onSelect={onSelect} />
      </section>

      <section className="design-pane">
        <div className="design-col">
          <h2>Brief</h2>
          <Field label="Title">
            <input value={draft.title} onChange={(e) => change({ title: e.target.value })} />
          </Field>
          <Field label="What should be built" hint="Sent to the architect when the feature starts.">
            <SpeechArea rows={6} value={draft.description} onValue={(description) => change({ description })} />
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
          </Field>
          <Field label="Permissions">
            <select value={draft.permission_mode} onChange={(e) => change({ permission_mode: e.target.value as CardDraft['permission_mode'] })}>
              {permissionChoices(team.provider).map((choice) => (
                <option key={choice.mode} value={choice.mode}>
                  {choice.line}
                </option>
              ))}
            </select>
          </Field>
        </div>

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
                    setWorkers(workers.filter((_, i) => i !== selected));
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
                <Field label="Model">
                  <ModelInput models={models} value={editing.model} placeholder="same as architect" onChange={(model) => editWorker({ model })} />
                </Field>
              </div>
              <Field label="When to use it" hint="The architect reads this to decide what to hand over.">
                <SpeechArea rows={3} value={editing.description} onValue={(description) => editWorker({ description })} />
              </Field>
              <Field label="Its instructions" hint="Standing instructions for this worker. It sees these and the architect's brief, nothing else.">
                <SpeechArea rows={5} value={editing.instructions} onValue={(instructions) => editWorker({ instructions })} />
              </Field>
            </>
          ) : (
            <>
              <h2>Architect</h2>
              <p className="design-note">
                The agent you talk to. It plans the work and hands isolated tasks to the workers below it
                {workers.length === 0 && ', or to helpers of its own choosing when there are none'}.
              </p>
              {providers.length > 1 && (
                <div className="field">
                  <label className="field">
                    <span className="field-label">Runs on</span>
                    <select value={team.provider} onChange={(e) => change({ team: moveTeam(team, e.target.value) })}>
                      {providers.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.label}
                          {p.status === 'unavailable' ? ' (not set up)' : p.account ? `: ${p.account}` : ''}
                        </option>
                      ))}
                      {!provider && <option value={team.provider}>{team.provider} (not available)</option>}
                    </select>
                    <span className="field-hint">The whole team runs on this CLI: the workers are its own sub-agents.</span>
                  </label>
                  {provider?.status === 'unavailable' && provider.problem && (
                    <span className="field-problem">
                      {provider.problem}{' '}
                      <button type="button" className="link" onClick={() => send({ type: 'check_providers' })}>
                        Check again
                      </button>
                    </span>
                  )}
                  {card.session && team.provider !== card.team.provider && (
                    <span className="field-problem">
                      This feature’s conversation so far belongs to the provider it was on. On {provider?.label ?? team.provider} it starts a new one.
                    </span>
                  )}
                </div>
              )}
              <Field label="Model" hint="Use your most capable model here; workers can run on cheaper ones.">
                <ModelInput
                  models={models}
                  value={team.architect_model}
                  placeholder={usual ? `${usual.id} (default)` : 'default model'}
                  onChange={(model) => change({ team: { ...team, architect_model: model } })}
                />
              </Field>
              {workers.length > 0 && leading && !leading.delegates && (
                <p className="field-problem">
                  {leading.label} cannot start workers, so on it the architect would do everything itself. Pick another model for the architect, or remove the workers.
                </p>
              )}
              <Field label="Extra instructions" hint="Optional. Added to what the architect is told about leading its team.">
                <SpeechArea
                  rows={5}
                  value={team.architect_instructions ?? ''}
                  onValue={(instructions) => change({ team: { ...team, architect_instructions: instructions || null } })}
                />
              </Field>
            </>
          )}
          {problem && <p className="design-problem">{problem}</p>}
        </div>
      </section>
    </div>
  );
}

interface ModelInputProps {
  /** What the feature's provider offers. Any other name its CLI accepts can still be typed. */
  models: ModelChoice[];
  value: string | null;
  placeholder: string;
  onChange(model: string | null): void;
}

function ModelInput({ models, value, placeholder, onChange }: ModelInputProps) {
  // One list per set of models: a worker's input and the architect's can be on screen in turn.
  const list = `arbor-models-${models.map((model) => model.id).join('-') || 'none'}`;
  const known = models.find((model) => model.id === value);
  return (
    <>
      <input className="mono" spellCheck={false} list={list} value={value ?? ''} placeholder={placeholder} onChange={(e) => onChange(e.target.value.trim() || null)} />
      <datalist id={list}>
        {models.map((model) => (
          <option key={model.id} value={model.id} label={model.note ? `${model.label}: ${model.note}` : model.label} />
        ))}
      </datalist>
      {known?.note && <span className="field-hint">{known.note}</span>}
    </>
  );
}
