// Testing a workflow: run it once, asking nothing, to see how it performs. A test is kept
// by Arbor as a schedule in hiding that belongs to the workflow, so it is shown and stopped the
// way a schedule's run is, and what it reported is read the same way: every test it has had
// is there to read under Reports, whether or not one is run now.

import { ChevronDown, ChevronRight, ExternalLink, Square } from 'lucide-react';
import { useEffect, useRef } from 'react';
import { useStore } from '../store';
import { rememberedMode } from '../team';
import type { Schedule, Workflow } from '../types';
import { Runs, ago, lasted, useNow } from './Schedules';
import { Button, Spinner } from './ui';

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

/** A function that starts a test of `workflow`: in the project's folder, as a new feature starts, asking nothing. */
export function useRunTest(workflow: Pick<Workflow, 'id'>): () => void {
  const send = useStore((s) => s.send);
  const defaultCwd = useStore((s) => s.defaultCwd);
  return () =>
    send({
      type: 'test_workflow',
      id: workflow.id,
      cwd: defaultCwd,
      permission_mode: rememberedMode(),
    });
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
      <p className="field-hint">Run now runs the workflow once as last saved, in the project’s folder, with no task typed and nobody to ask. It takes real usage.</p>
      {running && testRuns(test) > 0 && <p className="field-hint">{testRuns(test) === 1 ? 'The run before this one' : 'The runs before this one'}</p>}
      {test && test.job && testRuns(test) > 0 && <Runs schedule={test} folder={test.job.cwd} />}
    </section>
  );
}
