// Testing a workflow: run it once, asking nothing, to see how it performs. A test is kept
// by Arbor as a schedule in hiding that belongs to the workflow, so it is shown and stopped the
// way a schedule's run is, and what it reported is read the same way: every test it has had
// is there to read under Reports, whether or not one is run now.

import { ChevronDown, ChevronRight, ExternalLink, Play, Square } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import { firstProvider, rememberedFolder, rememberedMode } from '../team';
import type { PermissionMode, Schedule, Workflow } from '../types';
import { Modal } from './Dialogs';
import { SpeechArea, useAfterSpeech } from './Dictation';
import { FolderField, PermissionField, Runs, ago, lasted, useNow } from './Schedules';
import { Button, Field, Spinner } from './ui';

/** The test that belongs to a workflow: there is none until it is first tested. */
export function useTest(workflow: number): Schedule | undefined {
  return useStore((s) => s.schedules.find((schedule) => schedule.trial && schedule.job?.workflow === workflow));
}

/** A test in a few words, for a row: under way, or how the last one went. */
export function TestStatus({ workflow }: { workflow: number }) {
  const test = useTest(workflow);
  const now = useNow(test?.running != null);
  if (!test) return null;
  const last = test.last_run;
  if (test.running) {
    return (
      <span className="schedule-running" title={test.running.doing ?? undefined}>
        <Spinner size={11} /> Running for {lasted(now - test.running.since_ms)}
      </span>
    );
  }
  if (!last) return null;
  return (
    <span className={last.delivered ? '' : 'tone-red'} title={new Date(last.at_ms).toLocaleString()}>
      Ran {ago(last.at_ms, now).toLowerCase()}: {last.note}
    </span>
  );
}

/** How many tests of a workflow there are to read of. */
function testRuns(test: Schedule | undefined): number {
  return test ? (test.last_run ? 1 : 0) + test.earlier_runs.length : 0;
}

/**
 * The button that opens what a workflow's tests reported, as a schedule's Reports does. There
 * is none until it has been tested, or while nothing of it is to be seen.
 */
export function TestReports({ workflow, showing, setShowing, small }: { workflow: number; showing: boolean; setShowing: (showing: boolean) => void; small?: boolean }) {
  const test = useTest(workflow);
  if (testRuns(test) === 0 && !test?.running) return null;
  return (
    <Button
      small={small}
      icon={showing ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
      aria-expanded={showing}
      title="What it reported, each time it was run from here"
      onClick={(event) => {
        // In a row that opens on a click: this is not opening it.
        event.stopPropagation();
        setShowing(!showing);
      }}
    >
      Reports
    </Button>
  );
}

/**
 * The button that runs `workflow` once. It asks first which folder to run in, what the team may
 * do there with nobody to ask, and what the architect should know for this run alone, which may
 * be nothing. While a run is at work it only shows that run (`onRun`).
 */
export function RunNow({ workflow, small, disabled, title, onRun }: { workflow: Pick<Workflow, 'id' | 'name' | 'team'>; small?: boolean; disabled?: boolean; title?: string; onRun: () => void }) {
  const send = useStore((s) => s.send);
  const defaultCwd = useStore((s) => s.defaultCwd);
  const test = useTest(workflow.id);
  const [asking, setAsking] = useState(false);
  const [prompt, setPrompt] = useState('');
  const project = useStore((s) => s.project);
  // Until one is chosen: the project that is open, or where it ran the last time.
  const [chosen, setCwd] = useState<string | null>(null);
  const cwd = chosen ?? project ?? test?.job?.cwd ?? (rememberedFolder() || defaultCwd);
  const providers = useStore((s) => s.providers);
  // Until one is chosen: what it was last run with, or what the last feature was created with.
  const [picked, setMode] = useState<PermissionMode | null>(null);
  const mode = picked ?? test?.job?.permission_mode ?? rememberedMode();
  const [run, waiting, speech] = useAfterSpeech(() => {
    send({ type: 'test_workflow', id: workflow.id, cwd: cwd.trim(), permission_mode: mode, prompt: prompt.trim() });
    setAsking(false);
    setPrompt('');
    onRun();
  });
  const cancel = () => {
    speech.drop();
    setAsking(false);
  };
  return (
    // In a row that opens on a click: nothing here is opening it.
    <div style={{ display: 'contents', cursor: 'auto' }} onClick={(event) => event.stopPropagation()}>
      <Button small={small} icon={<Play size={11} fill="currentColor" />} disabled={disabled} title={title ?? 'Run it once now, to see how it performs. It takes real usage.'} onClick={() => (test?.running ? onRun() : setAsking(true))}>
        Run now
      </Button>
      {asking && (
        <Modal
          title={`Run ${workflow.name}`}
          onClose={cancel}
          footer={
            <>
              <Button onClick={cancel}>Cancel</Button>
              <Button variant="primary" icon={waiting ? <Spinner size={13} /> : <Play size={11} fill="currentColor" />} aria-busy={waiting !== null} disabled={cwd.trim() === ''} onClick={() => run()}>
                Run
              </Button>
            </>
          }
        >
          <p className="modal-text">It runs once as last saved, with nobody to ask. It takes real usage.</p>
          <FolderField cwd={cwd} setCwd={setCwd} hint="The team works inside this folder, as it is: not in a copy. What it changes is changed there." />
          <PermissionField
            mode={mode}
            setMode={setMode}
            runsOn={workflow.team.provider || firstProvider(providers)}
            hint="Nobody is there to ask when it runs. Whatever the team would have asked about is refused, and the run’s steps say so."
          />
          <Field label="Anything to tell the architect" hint="Optional, and for this run alone: what to work on, how you want it done, or what to be aware of. Left empty, the architect goes by the workflow as it is.">
            <SpeechArea autoFocus rows={4} value={prompt} onValue={setPrompt} placeholder="Work on the open ticket about sign-in. Keep the change small, and do not touch the migrations." />
          </Field>
        </Modal>
      )}
    </div>
  );
}

/** What is said of a test of `workflow` while it runs, and what each test of it reported. */
export function WorkflowTest({ workflow }: { workflow: Workflow }) {
  const test = useTest(workflow.id);
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const running = test?.running ?? null;
  const now = useNow(running !== null);

  // Opened from a button that may be far above it: bring it into view.
  const panel = useRef<HTMLElement>(null);
  useEffect(() => panel.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' }), []);
  return (
    <section className="workflow-test" ref={panel}>
      <h2>Runs</h2>
      {running && (
        <div className="row">
          <span className="schedule-next schedule-running" title={running.doing ?? undefined}>
            <Spinner size={11} /> At work for {lasted(now - running.since_ms)}
            {running.doing ? `: ${running.doing}` : ''}
          </span>
          {running.card != null && (
            <Button small icon={<ExternalLink size={12} />} onClick={() => open({ kind: 'feature', card: running.card! })} title="Open the team’s session while it works">
              Watch
            </Button>
          )}
          <Button small icon={<Square size={10} fill="currentColor" />} onClick={() => test && send({ type: 'stop_schedule', id: test.id })} title="Stop this run">
            Stop
          </Button>
        </div>
      )}
      <p className="field-hint">Run now runs the workflow once as last saved, in a folder you choose, with nobody to ask, and with whatever you add for the architect for that run. It takes real usage.</p>
      {running && testRuns(test) > 0 && <p className="field-hint">{testRuns(test) === 1 ? 'The run before this one' : 'The runs before this one'}</p>}
      {test && test.job && testRuns(test) > 0 && <Runs schedule={test} folder={test.job.cwd} />}
    </section>
  );
}
