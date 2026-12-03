// The library: agents designed once, each with its own instructions and the model it runs on,
// to use in any feature. Architects are told of the ones a feature uses when it starts.

import { Bot, Flag, Pencil, Plus, Trash2 } from 'lucide-react';
import { useEffect, useState } from 'react';
import { effortOn, usualModel } from '../models';
import { useStore } from '../store';
import { agentRunsOn, inOrder, usedAgents } from '../team';
import type { AgentDraft, LibraryAgent } from '../types';
import { Modal } from './Dialogs';
import { SpeechArea, useAfterSpeech, useKept } from './Dictation';
import { EffortPicker, ModelPicker } from './Models';
import { Button, Chip, Field, Spinner } from './ui';

export function Agents() {
  const agents = useStore((s) => s.agents);
  // The agent being changed, a new one being made, or nothing.
  const [editing, setEditing] = useState<LibraryAgent | 'new' | null>(null);

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Agents</h1>
          <p className="page-sub">
            Agents you design once and use in any feature, each with its own instructions and the model it runs on. A feature’s architect is told of the ones its team uses.
          </p>
        </div>
        <Button variant="primary" icon={<Plus size={15} />} onClick={() => setEditing('new')}>
          New agent
        </Button>
      </header>

      <div className="library">
        {agents.length === 0 && (
          <div className="schedules-empty">
            <Bot size={26} />
            <p>
              The library is empty. For example: an agent on a small, cheap model that merges the pull requests that are approved, used at the end of every feature.
            </p>
          </div>
        )}
        {agents.map((agent) => (
          <AgentRow key={agent.id} agent={agent} onEdit={() => setEditing(agent)} />
        ))}
      </div>
      {editing && <AgentForm agent={editing === 'new' ? null : editing} onClose={() => setEditing(null)} />}
    </div>
  );
}

function AgentRow({ agent, onEdit }: { agent: LibraryAgent; onEdit(): void }) {
  const providers = useStore((s) => s.providers);
  const send = useStore((s) => s.send);
  const ask = useStore((s) => s.ask);
  const agents = useStore((s) => s.agents);
  // The features whose teams use it now.
  const users = useStore((s) => s.cards.filter((card) => usedAgents(card.team, agents).includes(agent)).length);
  // The schedules that run it on a timer.
  const timed = useStore((s) => s.schedules.filter((schedule) => schedule.job?.agent === agent.id).length);
  const missing = agent.provider !== null && !providers.some((p) => p.id === agent.provider);
  return (
    <article className="library-agent">
      <div className="library-main">
        <p className="library-name">
          <span className="mono">{agent.name}</span>
          {agent.place === 'at_end' && (
            <Chip title="It wraps a feature up: it is given a stage of its own after the team’s last, which the feature is held to.">
              <Flag size={10} /> at the end
            </Chip>
          )}
          {agent.every_feature && <Chip title="A new feature is given it without anybody asking. It can be taken off a feature when the feature is made.">every feature</Chip>}
        </p>
        <p className="library-description">{agent.description}</p>
      </div>
      <div className="library-runs">
        <span className={missing ? 'tone-red' : ''}>{agentRunsOn(agent, providers)}</span>
        <span>{users === 0 ? 'Not used by any feature yet' : users === 1 ? 'Used by 1 feature' : `Used by ${users} features`}</span>
        {timed > 0 && <span>{timed === 1 ? 'Run by 1 schedule' : `Run by ${timed} schedules`}</span>}
      </div>
      <div className="schedule-actions">
        <Button small icon={<Pencil size={12} />} onClick={onEdit}>
          Change
        </Button>
        <button
          type="button"
          className="icon-btn"
          aria-label={`Delete ${agent.name}`}
          title="Delete this agent"
          onClick={() =>
            ask({
              title: `Delete ${agent.name}?`,
              body:
                (users === 0
                  ? 'It is taken out of the library.'
                  : `It is taken out of the library, and out of the ${users === 1 ? 'feature' : `${users} features`} whose team${users === 1 ? ' uses' : 's use'} it. Agents already at work in a feature are not stopped.`) +
                (timed === 0 ? '' : ` The ${timed === 1 ? 'schedule that runs' : `${timed} schedules that run`} it ${timed === 1 ? 'is' : 'are'} deleted with it.`),
              action: 'Delete',
              danger: true,
              run: () => send({ type: 'delete_agent', id: agent.id }),
            })
          }
        >
          <Trash2 size={15} />
        </button>
      </div>
    </article>
  );
}

const BLANK: AgentDraft = { name: '', description: '', instructions: '', provider: null, model: null, effort: null, place: 'any_time', every_feature: true };

function AgentForm({ agent, onClose }: { agent: LibraryAgent | null; onClose(): void }) {
  const providers = useStore((s) => s.providers);
  const send = useStore((s) => s.send);
  // Kept, so that words arriving after the form has gone still reach what it saves.
  const [draft, setDraft, kept] = useKept<AgentDraft>(() => {
    if (!agent) return BLANK;
    const { id: _id, ...rest } = agent;
    return rest;
  });
  const change = (patch: Partial<AgentDraft>) => setDraft((was) => ({ ...was, ...patch }));

  // The form stays open on what was typed until it hears whether that was saved.
  const [saving, setSaving] = useState<number | null>(null);
  const verdict = useStore((s) => (saving === null ? undefined : s.agentSaved[saving]));
  useEffect(() => {
    if (saving === null || verdict === undefined) return;
    if (verdict === null) onClose();
    else setSaving(null);
  }, [saving, verdict, onClose]);
  // Why the last try was refused, until something is changed.
  const [refused, setRefused] = useState<string | null>(null);
  useEffect(() => {
    if (typeof verdict === 'string') setRefused(verdict);
  }, [verdict]);

  const provider = providers.find((p) => p.id === draft.provider);
  const models = provider?.models ?? [];
  const usual = usualModel(models);
  const nameFits = /^[A-Za-z0-9_-]*$/.test(draft.name.trim());
  const ready = draft.name.trim() !== '' && nameFits && draft.description.trim() !== '';
  // Pressed while still talking, it goes ahead once the last words are in: also when the form
  // was closed meanwhile, unless by Cancel.
  const [save, waiting, speech] = useAfterSpeech(() => {
    const draft = kept.current;
    if (draft.name.trim() === '' || !nameFits || draft.description.trim() === '') return;
    const request = 1 + Math.floor(Math.random() * 2 ** 31);
    setRefused(null);
    setSaving(request);
    send({ type: 'save_agent', id: agent?.id ?? null, draft: { ...draft, name: draft.name.trim() }, request });
  });
  const busy = saving !== null || waiting !== null;
  const cancel = () => {
    speech.drop();
    onClose();
  };

  return (
    <Modal
      wide
      title={agent ? `Change ${agent.name}` : 'New agent'}
      onClose={onClose}
      footer={
        <>
          <Button onClick={cancel}>Cancel</Button>
          <Button variant="primary" disabled={!ready || busy} icon={busy ? <Spinner size={13} /> : undefined} aria-busy={busy} onClick={save}>
            {agent ? 'Save' : 'Add to library'}
          </Button>
        </>
      }
    >
      <Field label="Name" hint={nameFits ? 'What an architect calls it. Letters, digits, - and _.' : undefined}>
        <input className="mono" spellCheck={false} autoFocus={!agent} value={draft.name} placeholder="pr-merger" onChange={(e) => change({ name: e.target.value })} />
        {!nameFits && <span className="field-problem">A name may only use letters, digits, - and _.</span>}
      </Field>
      <Field label="When to use it" hint="An architect reads this to decide what to hand it.">
        <SpeechArea rows={2} value={draft.description} onValue={(description) => change({ description })} placeholder="Merges this repository’s open pull requests that are approved and mergeable. Use it once the work is finished." />
      </Field>
      <Field label="Its instructions" hint="Standing instructions. It sees these and the task the architect writes for it, nothing else.">
        <SpeechArea
          rows={6}
          value={draft.instructions}
          onValue={(instructions) => change({ instructions })}
          placeholder="List the open pull requests with gh. Merge each one that is approved and mergeable; leave the others alone. Report which you merged and which you left, and why."
        />
      </Field>

      <div className="field">
        <div className="row row-top">
          <Field label="Runs on">
          <select value={draft.provider ?? ''} onChange={(e) => change({ provider: e.target.value || null, model: null, effort: null })}>
            <option value="">Whatever the feature runs on</option>
            {inOrder(providers).map((p) => (
              <option key={p.id} value={p.id}>
                {p.label}
                {p.needs_sign_in ? ' (not signed in)' : p.status === 'unavailable' ? ' (not set up)' : ''}
              </option>
            ))}
            {draft.provider !== null && !provider && <option value={draft.provider}>{draft.provider} (not available)</option>}
          </select>
        </Field>
          {draft.provider !== null && (
            <>
              <Field label="Model">
                <ModelPicker
                  bare
                  models={models}
                  value={draft.model}
                  unset="Default"
                  onChange={(model) => change({ model, effort: effortOn(models, model, draft.effort, usual) })}
                />
              </Field>
              <Field label="Effort">
                <EffortPicker models={models} model={draft.model} inherited={usual} value={draft.effort} onChange={(effort) => change({ effort })} />
              </Field>
            </>
          )}
        </div>
        <span className="field-hint">
          {draft.provider === null
            ? 'It is one of the architect’s own workers in every feature, on the architect’s model. Choose a provider to give it a model of its own.'
            : `In a feature that runs on ${provider?.label ?? 'this provider'} it is one of the architect’s own workers, on this model. In a feature that runs on another, Arbor runs it as an agent of its own on ${provider?.label ?? 'this provider'} and the architect hands it tasks through Arbor, so it keeps this model wherever it is used.`}
        </span>
      </div>

      <div className="field">
        <span className="field-label">Where it comes in</span>
        <label className="library-option">
          <input type="radio" name="agent-place" checked={draft.place === 'any_time'} onChange={() => change({ place: 'any_time' })} />
          <span>
            <span>Whenever the architect has a task that suits it</span>
          </span>
        </label>
        <label className="library-option">
          <input type="radio" name="agent-place" checked={draft.place === 'at_end'} onChange={() => change({ place: 'at_end' })} />
          <span>
            <span>At the end, to wrap the work up</span>
            <span className="check-note">It gets a stage of its own after the team’s last, and the feature is not handed to you before it has run.</span>
          </span>
        </label>
      </div>
      <div className="field">
        <span className="field-label">Which features</span>
        <label className="library-option">
          <input type="checkbox" checked={draft.every_feature} onChange={(e) => change({ every_feature: e.target.checked })} />
          <span>
            <span>Give it to every new feature</span>
            <span className="check-note">It can be taken off a feature when the feature is made. Switched off, it is used only where you add it, or where an architect asked to suggest a team asks for it.</span>
          </span>
        </label>
      </div>
      {refused && <p className="field-problem">{refused}</p>}
    </Modal>
  );
}
