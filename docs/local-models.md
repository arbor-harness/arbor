[← Back to the README](../README.md)

# Local models

A team's architect and workers run on a subscription, and everything they do comes out of it.
A good deal of what a team does needs no such model: committing what was built, running the
tests and saying which failed, finding where a name is used. A model running on your own
computer can do that, and what it does there costs nothing. Arbor hands it those tasks.

- **Setting one up.** *Local models* under *Settings*. Arbor looks where each
  runtime listens unless told otherwise (Ollama, LM Studio, llama.cpp, vLLM, SGLang, Jan,
  Docker Model Runner, KoboldCpp, text-generation-webui) and lists the models it finds: *Add*
  beside one is all it takes. A server on another port, or on another computer, is added by
  its address. Anything that serves the OpenAI chat-completions API works. No CLI is involved,
  and nothing is installed. For example, Inkling 2 Mini served by Ollama shows up by itself.
- **Tried before it is used.** A model is tried when you add it, and whenever you press the
  button on its row: it is asked to call a tool, and timed. That says whether it can be given
  tasks at all, since a model that does not use tools can neither run a command nor open a
  file and is told to no architect, and how fast it writes on your computer. Trying a model
  makes its server load it, which takes a while for a large one. Whether each model is still
  there is asked far more often, and costs nothing.
- **What it is given.** You say how far to trust each one. *Small tasks*, the usual choice,
  are:
  - git chores: status and diff summaries, staging, a commit message written from the diff,
    committing, making or switching a branch, pushing, fetching, tagging, finding when a line
    changed;
  - running a check and reporting: tests, a linter, a type check, a build or a formatter, and
    which tests failed or which lines the errors are on;
  - finding things: where a name is defined or used, which files match a pattern, what a
    file or a folder holds;
  - mechanical edits that are spelled out: a rename across a few files, a version number, a
    changelog entry, a typo, an import;
  - boilerplate from a pattern: a test case modelled on the one beside it, a config entry,
    comments for a function;
  - boiling output down: the gist of a long log, the changes between two commits as a list,
    a draft of a pull request description from the diff.

  *A worker's tasks too* adds self-contained pieces of code from a clear brief: one function,
  the tests for one module, a fix whose cause is already known. That is for a model you trust
  to write code, and it gets more steps and more time. Neither is given what takes judgement
  or an understanding of the whole codebase: design, a feature that spans files, a bug whose
  cause is unknown, a merge conflict. You can add a line of your own for the architect to
  read, such as "use it for every commit and push".
- **The architect decides.** You need not put a local model in a team. The architect of every
  feature, whichever CLI runs it, is told which local models there are and what suits them,
  and hands tasks over itself, with a tool Arbor gives it (`local_task`). What it is told is
  under *What every architect is told about them* in the same dialog, and in each session's
  system prompt. An architect asked to suggest a team is told too, so that it proposes no
  worker for chores.
- **Its workers hand tasks over too.** Most of a feature's test runs, searches and commits
  are a worker's, not the architect's. So each worker of a team is told of the local models
  after its own instructions, in fewer words, and the architect is told to say the same to
  any helper it brings in by itself.
- **Or a worker of its own.** An agent in the [library](agents.md), or a worker of a
  team or a workflow, can be set to run on a local model: choose *A local model* under *Runs
  on*, and which. It is then a worker like the rest, with a name, its own standing
  instructions and a place in the team's stages, that costs nothing: a tester that always
  runs the tests the way you say, a committer that writes commit messages your way. The
  architect hands it tasks through Arbor, as it does a
  [worker on another provider](providers.md#workers-on-another-provider), and Arbor runs the model. A
  [schedule](schedules.md) can run such an agent on a timer. It is as capable as its model and
  no more, so what goes for a local model's tasks goes for its: small, and spelled out. A
  model that is renamed keeps its workers; one that is removed leaves them with nothing to
  run on, and a feature that uses one says so when it is started.
- **Or the lead.** A local model can lead a feature, a workflow, or a schedule's run of a
  workflow, in place of a CLI: choose it as what the team runs on. Its workers run on that
  model too unless they are set to run on another local model or a CLI, and it hands them
  tasks through Arbor. With a local lead and local workers, a workflow costs nothing at all.
  The lead works with the same four tools and permissions as a local worker, keeps its
  conversation so that it can be continued, and takes a bounded number of steps a turn: when
  it has used them it says where it got to, and you tell it to go on. Give it a workflow that
  spells the work out; a small model leads no better than it works.
- **How the work is done.** Arbor runs the local model itself: it asks the model what to do
  next, does it, and shows the model what came of it. The model has four tools: run a command,
  read a file, write one, and change one. It works in the feature's folder, and shows in the
  feature's tree as one more worker, with a terminal of its own and its tokens counted.
- **Tool servers.** The [tool servers](mcp.md) you set up are given to local models
  too: to a worker, to a lead, and to an agent a schedule runs on one. The model sees their
  tools as `mcp__server__tool` beside its own four. One from a server not marked to be used
  without asking is asked about first, unless it only reads. When there are too many tools
  for the model's room, it is given one more tool instead, to look up the ones it needs, and
  is shown how to call just those.
- **Permissions** are the feature's own. On *Ask first*, reading files in the folder and
  commands that only look (`git status`, `git log`, `git diff`, `ls`, `grep` and the like,
  with nothing chained to them and no path that leads out of the folder) go ahead, and
  anything else is asked about among the feature's approvals. *Edit freely* lets it change
  files in the folder as well. *Never ask* asks nothing.
- **Kept on a short lead.** A small model is not a careful one: it can go round in circles,
  and it can say a thing is done when it is not. So a task is bounded on every side: 30 steps
  (60 for a capable model), 15 minutes in all (30), 5 minutes for one command and for one
  answer (10), and a call made a fourth time running ends it. Long output is cut to its
  beginning and end. A model that stops straight after a mistake is sent back once. And its
  report is handed to the architect together with Arbor's own record of the commands it
  actually ran, how each ended, and the files it changed. The architect is told to go by the
  record. A model that finds its task beyond it says so, and the architect takes the task
  back.
- **Thinking.** A model that reasons before it answers can be asked to do less of it, under
  *How hard it thinks*. Left alone, a small one may think for minutes over a commit. A worker,
  an architect or a library agent on a local model can be given an effort of its own where its
  model is chosen, which is used in place of the model's.
- **One task at a time.** Most model servers answer one request at a time, and a second sent
  meanwhile slows both or fails. So a local model is given one task at once, and a task handed
  over while it is busy waits its turn: the architect that asked gets its report later. The
  tasks of every feature count, and so do those of other models at the same server. If your
  server is set up to answer several requests together, raise *Tasks at once* for the model,
  up to 16. A task that has waited half an hour is handed back to the architect undone.
- **Ollama and room.** Ollama gives a model room for only 4,096 tokens unless told otherwise,
  on a computer with little graphics memory. A task with tools fills that at once, and the
  model then forgets what it was asked. Arbor says so when it tries such a model, and shows
  it less at a time, but the cure is in Ollama: raise *Context length* in its settings to
  16,000 or more.
- **Not on this computer.** Some of what a local server lists is not local: Ollama's cloud
  models are passed on to its own service. Arbor marks those, and does not offer to add them.
  A model at an address on another computer can be added, and is said to be elsewhere: what
  it is given, the contents of files included, is sent there.
- **What it saves.** Each step an architect takes means its whole conversation read again, and
  whatever a command printed read on top. A task handed over costs it the words of the task
  and of the report. The saving grows with the size of the chore, and depends on the local
  model doing it right: one that fails costs more than it saved, because the architect then
  does the task as well. A model that is too small for its tasks is better switched off.
- **Not yet.** Pictures.
