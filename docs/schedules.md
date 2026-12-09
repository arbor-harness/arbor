[← Back to the README](../README.md)

# Schedules

*Schedules* in the sidebar does things on a timer. A schedule does one of three things: gives a
task to a [workflow](workflows.md)'s whole team, gives one to a single agent from your
[library](agents.md), or puts a question to a feature's session. They stack: a
schedule runs a workflow, a workflow is a team of agents, and each is kept once and used
wherever it is named. Timing is a five-field cron expression in this computer's local time,
with presets for the common cases. The pencil on a schedule's row changes anything about it:
what it runs, its task, its timing. Its reports stay.

**Run a workflow.** Pick a workflow, a folder, and the task, such as taking the oldest ticket
that is ready and opening a pull request for it every night. Each time the schedule comes due,
Arbor starts that workflow's team afresh in the folder: an architect with the workflow's
workers and library agents, taking the task through its stages, exactly as a feature that
picked the workflow would. The workflow and its agents are used as they are then, so one put
right is right in every schedule that runs it. Deleting a workflow deletes the schedules that
ran it.

- **Stopping early.** A run need not go through the stages when there is nothing to do. Say in
  the task, or in the workflow's instructions for its architect, when that is: "if the latest
  Playwright run on main is green, there is nothing to do". The architect finds that out
  first, by itself, and if it is so it runs no stage, says what it found in a line, and the run
  is over. Otherwise the stages run as laid out. The check is the architect's own, so it costs
  one short turn of its model and no more.
- **Time.** A team has three hours for a run, where a single agent has 45 minutes.

**Run one agent.** For a small chore that needs no team: pick an agent from the library, a
folder, and the task it is given, such as merging the pull requests that are approved every
hour. Arbor starts that agent afresh in the folder, as the library has it then: its
instructions, its model, its effort. It has no architect and no stages.

What both have in common:

- **Each run is a session.** A run is a feature of its own, kept off the board and belonging to
  its schedule. While it is at work it shows among the sessions in the sidebar and *Watch* on
  the row opens it; afterwards *Reports* has *Open session*. It is the same page as any
  feature: the conversation, the agents, the changes, the notes, and it can be continued
  there. The sessions of the last eleven runs are kept, and a schedule's runs go with it when it is
  deleted.
- **Its report.** The last words of the run are kept with the schedule as its report, and the
  next run is shown them, so it can go on from there. *Reports* shows the latest, the steps
  taken and how long it took, beside a list of the runs before it by day: the last 49 are
  kept, with a mark on those that failed.
- **Permissions.** Nobody is there to ask when it runs, so you choose what it may do when you
  make the schedule. Whatever it would have asked about beyond that is refused, and shows among
  its steps.
- **What it can reach.** The folder as it is (not a copy of the project), the tool servers you
  set up, and Arbor's own tools, so it can add a feature to the board or ask a session
  something. An agent set to run on "whatever the feature runs on" runs on the first CLI that
  is ready; a workflow runs on the provider it was laid out for.
- **While it is at work** the row says what it is doing, and *Stop* ends that run. A schedule
  that comes due while its last run is still going skips that turn.
- An agent on a local model run alone keeps its report only, and has no session to open.
- Deleting an agent from the library deletes the schedules that ran it alone.

**Ask a session.** A scheduled question is delivered to the session itself, as if you had typed
it: it joins the conversation, the architect answers in its terminal, and it may act on what
was asked. If the session's agents are stopped, they are brought back first.

*Run now* and *Ask now* do it immediately. Schedules only run while Arbor is open. Runs that
came due while it was closed are skipped, not made up for, and a run at work when Arbor closes
is stopped.
