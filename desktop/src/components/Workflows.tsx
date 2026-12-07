// Workflows: ways of laying work out, each a team and the order it works in, kept under a name
// to follow in any feature. A new feature is given one by picking it, or its architect is left
// to choose among them when the feature starts.

import { ArrowLeft, Play, Plus, Trash2, Workflow as WorkflowIcon } from 'lucide-react';
import { useEffect, useState } from 'react';
import { useStore } from '../store';
import { firstProvider, kindOf, planLine, starterTeam, teamForWorkflow, teamProblem, workersLine } from '../team';
import type { TeamDesign, Workflow, WorkflowDraft } from '../types';
import { SpeechArea, useAfterSpeech, useKept } from './Dictation';
import { TeamDesigner, type Part } from './Feature';
import { Button, Field, Spinner } from './ui';
import { TestReports, TestStatus, WorkflowTest, useRunTest, useTest } from './WorkflowTest';

export function Workflows() {
  const workflows = useStore((s) => s.workflows);
  const open = useStore((s) => s.open);

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Workflows</h1>
          <p className="page-sub">
            Ways of laying work out that you want followed: who does what, in what order, and who checks it. Pick one for a new feature, or let its architect choose among them.
          </p>
        </div>
        <Button variant="primary" icon={<Plus size={15} />} onClick={() => open({ kind: 'workflow', id: null })}>
          New workflow
        </Button>
      </header>

      <div className="library">
        {workflows.length === 0 && (
          <div className="schedules-empty">
            <WorkflowIcon size={26} />
            <p>
              No workflows yet. For example: explore, then build, then a review that sends the work back to be built again while it finds problems. A team that worked well on a feature can
              be kept as one from that feature’s Brief and team.
            </p>
          </div>
        )}
        {workflows.map((workflow) => (
          <WorkflowRow key={workflow.id} workflow={workflow} />
        ))}
      </div>
    </div>
  );
}

function WorkflowRow({ workflow }: { workflow: Workflow }) {
  const send = useStore((s) => s.send);
  const ask = useStore((s) => s.ask);
  const open = useStore((s) => s.open);
  const library = useStore((s) => s.agents);
  // The features laid out by it.
  const users = useStore((s) => s.cards.filter((card) => card.team.workflow === workflow.id).length);
  const edit = () => open({ kind: 'workflow', id: workflow.id });
  const [testing, setTesting] = useState(false);
  const test = useTest(workflow.id);
  const runTest = useRunTest(workflow);
  return (
    <>
      <article
        className="library-agent"
        role="button"
        tabIndex={0}
        aria-label={`Open ${workflow.name}`}
        onClick={edit}
        onKeyDown={(event) => {
          // Only the row itself: a key pressed on the delete button inside it is that button's.
          if (event.target !== event.currentTarget) return;
          if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            edit();
          }
        }}
      >
        <div className="library-main">
          <p className="library-name">{workflow.name}</p>
          <p className="library-description">{workflow.description}</p>
          <p className="workflow-plan">{planLine(workflow.team.stages)}</p>
        </div>
        <div className="library-runs">
          <span>{workersLine(workflow.team, library)}</span>
          <TestStatus workflow={workflow.id} />
          <span>{users === 0 ? 'Not followed by any feature yet' : users === 1 ? 'Followed by 1 feature' : `Followed by ${users} features`}</span>
        </div>
        <div className="schedule-actions">
          <TestReports small workflow={workflow.id} showing={testing} setShowing={setTesting} />
          <Button
            small
            icon={<Play size={11} fill="currentColor" />}
            title="Run it once now, to see how it performs. It takes real usage."
            onClick={(event) => {
              event.stopPropagation();
              if (!test?.running) runTest();
              setTesting(true);
            }}
          >
            Run now
          </Button>
          <button
            type="button"
            className="icon-btn"
            aria-label={`Delete ${workflow.name}`}
            title="Delete this workflow"
            onClick={(event) => {
              // The row opens on a click; deleting it is not opening it.
              event.stopPropagation();
              ask({
                title: `Delete ${workflow.name}?`,
                body: users === 0 ? 'It is no longer offered for new features.' : `It is no longer offered for new features. The ${users === 1 ? 'feature' : `${users} features`} laid out by it keep${users === 1 ? 's its team' : ' their teams'}.`,
                action: 'Delete',
                danger: true,
                run: () => send({ type: 'delete_workflow', id: workflow.id }),
              });
            }}
          >
            <Trash2 size={15} />
          </button>
        </div>
      </article>
      {testing && <WorkflowTest workflow={workflow} />}
    </>
  );
}

/** One workflow being changed, or a new one being made: from a team that is given, or from the starter team. */
export function WorkflowEditor({ id, from }: { id: number | null; from?: TeamDesign }) {
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const library = useStore((s) => s.agents);
  const existing = useStore((s) => (id === null ? undefined : s.workflows.find((workflow) => workflow.id === id)));
  const back = () => open({ kind: 'workflows' });

  // Kept, so that words arriving after the page was left still reach what it saves.
  const [draft, setDraft, kept] = useKept<WorkflowDraft>(() => {
    if (existing) return { name: existing.name, description: existing.description, team: existing.team };
    if (from) return { name: '', description: '', team: teamForWorkflow(from) };
    const { providers } = useStore.getState();
    const provider = firstProvider(providers);
    return { name: '', description: '', team: starterTeam(provider, kindOf(providers, provider)) };
  });
  const change = (patch: Partial<WorkflowDraft>) => setDraft((was) => ({ ...was, ...patch }));
  const [designing, setDesigning] = useState<Part>('architect');
  // The tests panel, which is out of the way until asked for: by Reports, or by running a test.
  const [testing, setTesting] = useState(false);
  const test = useTest(existing?.id ?? -1);
  const runTest = useRunTest({ id: existing?.id ?? -1 });

  // The page stays on what was typed until it hears whether that was saved.
  const [saving, setSaving] = useState<number | null>(null);
  const verdict = useStore((s) => (saving === null ? undefined : s.workflowSaved[saving]));
  // Why the last try was refused, until it is tried again.
  const [refused, setRefused] = useState<string | null>(null);
  useEffect(() => {
    if (saving === null || verdict === undefined) return;
    if (verdict === null) return useStore.getState().open({ kind: 'workflows' });
    setRefused(verdict);
    setSaving(null);
  }, [saving, verdict]);

  const { team } = draft;
  /** What stands in the way of saving `draft`, if anything does. */
  const problemWith = (draft: WorkflowDraft) =>
    draft.name.trim() === ''
      ? 'Give it a name.'
      : draft.description.trim() === ''
        ? 'Say what kind of work it is for.'
        : draft.team.workers.length + draft.team.stages.length + (draft.team.library ?? []).length === 0
          ? 'It lays nothing out yet: give it workers, or stages for the architect to go through.'
          : teamProblem(draft.team, library);
  const problem = problemWith(draft);
  const changed = !!existing && JSON.stringify({ name: draft.name.trim(), description: draft.description.trim(), team: draft.team }) !== JSON.stringify({ name: existing.name, description: existing.description, team: existing.team });
  // Pressed while still talking, it goes ahead once the last words are in: also when the page
  // was left meanwhile, unless by Cancel.
  const [save, waiting, speech] = useAfterSpeech(() => {
    const draft = kept.current;
    if (problemWith(draft)) return;
    const request = 1 + Math.floor(Math.random() * 2 ** 31);
    setRefused(null);
    setSaving(request);
    send({ type: 'save_workflow', id, draft: { ...draft, name: draft.name.trim() }, request });
  });
  const busy = saving !== null || waiting !== null;

  if (id !== null && !existing && saving === null) {
    return (
      <div className="page">
        <header className="page-head">
          <div>
            <h1>Workflows</h1>
            <p className="page-sub">That workflow is no longer there.</p>
          </div>
          <Button onClick={back}>Back to workflows</Button>
        </header>
      </div>
    );
  }

  return (
    <div className="feature">
      <header className="feature-head">
        <button type="button" className="icon-btn" onClick={back} aria-label="Back to workflows">
          <ArrowLeft size={17} />
        </button>
        <div className="feature-title">
          <h1>{draft.name.trim() || (existing ? existing.name : 'New workflow')}</h1>
          <div className="feature-chips">
            <span className="page-sub">{existing ? 'A workflow. Features already laid out by it keep the teams they have.' : 'A workflow, to follow in any feature.'}</span>
          </div>
        </div>
        <div className="feature-actions">
          <Button
            onClick={() => {
              speech.drop();
              back();
            }}
          >
            Cancel
          </Button>
          {existing && <TestReports workflow={existing.id} showing={testing} setShowing={setTesting} />}
          {existing && (
            <Button
              icon={<Play size={11} fill="currentColor" />}
              disabled={changed}
              title={changed ? 'Save the changes first, then run it' : 'Run it once now, to see how it performs. It takes real usage.'}
              onClick={() => {
                if (!test?.running) runTest();
                setTesting(true);
              }}
            >
              Run now
            </Button>
          )}
          <Button variant="primary" disabled={problem !== null || busy} title={problem ?? undefined} icon={busy ? <Spinner size={13} /> : undefined} aria-busy={busy} onClick={save}>
            {existing ? 'Save' : 'Save workflow'}
          </Button>
        </div>
      </header>
      <TeamDesigner
        team={team}
        setTeam={(next) => change({ team: next })}
        selected={designing}
        select={setDesigning}
        instructionsHint="Optional. Every architect that follows this workflow is told this, after what every session is told and before a feature’s own instructions."
      >
        <h2>Workflow</h2>
        <Field label="Name" hint="What you pick it by.">
          <input autoFocus={!existing} value={draft.name} placeholder="Build and review" onChange={(e) => change({ name: e.target.value })} />
        </Field>
        <Field label="What it is for" hint="The kind of work it suits. An architect left to choose a workflow reads this to decide.">
          <SpeechArea
            rows={4}
            value={draft.description}
            onValue={(description) => change({ description })}
            placeholder="Changes to code that is already there, where a mistake would be costly: look first, build, then a review that sends it back until it is right."
          />
        </Field>
        <p className="design-note">
          Design its team in the picture: add stages and workers, drag a worker onto the stage it works in, and pull a line from one stage to the next to set the order. Click anything to
          change it, and move things to where you want them. A feature that follows this workflow starts with a copy of this team, which can then be changed for that feature alone.
        </p>
        {!existing && !from && <p className="design-note">It starts out as the starter team. Change it into the way you want the work done.</p>}
        {refused && <p className="design-problem">{refused}</p>}
        {existing && testing && <WorkflowTest workflow={existing} />}
      </TeamDesigner>
    </div>
  );
}
