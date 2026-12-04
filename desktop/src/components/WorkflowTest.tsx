// Testing a workflow: run it once, on a task, in a folder, to see how it performs. A test is kept
// by Arbor as a schedule in hiding that belongs to the workflow, so it is shown and stopped the
// way a schedule's run is, and what it reported is read the same way.

import { ExternalLink, Play, Square } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import { firstProvider, rememberedFolder, rememberedMode } from '../team';
import type { PermissionMode, Schedule, Workflow } from '../types';
import { SpeechArea } from './Dictation';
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
        <Spinner size={11} /> Test running for {lasted(now - test.running.since_ms)}
      </span>
    );
  }
  if (!last) return null;
  return (
    <span className={last.delivered ? '' : 'tone-red'} title={new Date(last.at_ms).toLocaleString()}>
      Tested {ago(last.at_ms, now).toLowerCase()}: {last.note}
    </span>
  );
}

/** What a test of `workflow` is given, where it runs, what is said of it while it runs, and what it reported. */
export function WorkflowTest({ workflow, unsaved = false }: { workflow: Workflow; unsaved?: boolean }) {
  const test = useTest(workflow.id);
  const send = useStore((s) => s.send);
  const open = useStore((s) => s.open);
  const providers = useStore((s) => s.providers);
  const defaultCwd = useStore((s) => s.defaultCwd);
  const [task, setTask] = useState(test?.question ?? '');
  const [cwd, setCwd] = useState(() => test?.job?.cwd ?? (rememberedFolder() || defaultCwd));
  const [mode, setMode] = useState<PermissionMode>(() => test?.job?.permission_mode ?? rememberedMode());
  const running = test?.running ?? null;
  const now = useNow(running !== null);
  const runsOn = workflow.team.provider || firstProvider(providers);
  const ready = task.trim() !== '' && cwd.trim() !== '' && !unsaved && running === null;

  // Opened from a button that may be far above it: bring it into view.
  const panel = useRef<HTMLElement>(null);
  useEffect(() => panel.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' }), []);
  return (
    <section className="workflow-test" ref={panel}>
      <h2>Test it</h2>
      <p className="design-note">Run the workflow once, to see how it performs. A test runs the workflow as last saved.</p>
      <Field label="What should it do for the test?">
        <SpeechArea rows={3} value={task} onValue={setTask} placeholder="Add a --verbose flag to the build script, with a test." />
      </Field>
      <FolderField cwd={cwd} setCwd={setCwd} hint="The team works inside this folder, as it is: not in a copy. What it changes is changed there." />
      <PermissionField
        mode={mode}
        setMode={setMode}
        runsOn={runsOn}
        hint="Nobody is there to ask. Whatever the team would have asked about is refused, and the run’s steps say so."
      />
      <div className="row">
        {running ? (
          <>
            <span className="schedule-next schedule-running" title={running.doing ?? undefined}>
              <Spinner size={11} /> At work for {lasted(now - running.since_ms)}
              {running.doing ? `: ${running.doing}` : ''}
            </span>
            {running.card != null && (
              <Button small icon={<ExternalLink size={12} />} onClick={() => open({ kind: 'feature', card: running.card! })} title="Open the team’s session while it works">
                Watch
              </Button>
            )}
            <Button small icon={<Square size={10} fill="currentColor" />} onClick={() => test && send({ type: 'stop_schedule', id: test.id })} title="Stop this test">
              Stop
            </Button>
          </>
        ) : (
          <Button
            variant="primary"
            icon={<Play size={11} fill="currentColor" />}
            disabled={!ready}
            onClick={() =>
              send({
                type: 'test_workflow',
                id: workflow.id,
                task: task.trim(),
                cwd: cwd.trim(),
                permission_mode: mode,
              })
            }
          >
            Run test
          </Button>
        )}
      </div>
      {unsaved && <p className="design-problem">There are changes that are not saved. Save first, then test.</p>}
      <p className="field-hint">It runs the whole workflow once on this task, in this folder, with nobody to ask. It takes real usage.</p>
      {running && test?.last_run && <p className="field-hint">The test before this one</p>}
      {test && test.job && (test.last_run || test.earlier_runs.length > 0) && <Runs schedule={test} folder={test.job.cwd} />}
    </section>
  );
}
