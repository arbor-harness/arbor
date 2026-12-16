[← Back to the README](../README.md)

# Measuring Arbor against other harnesses

A harness is the program wrapped around a model: Claude Code, Codex, Pi, Arbor. This folder is
for one question: **with the model held the same, how does Arbor do beside Pi and plain Claude
Code, and what does each cost?**

Nothing here has been run against a real model yet. What has been checked, and how, is at the
[end of this page](#what-has-been-checked).

## How it is measured

Arbor is run by [Harbor](https://github.com/harbor-framework/harbor), the program the
harness comparisons that include Pi are built on. Harbor starts a container for each task,
puts a harness in it, hands it the task, and when the harness exits runs the task's own tests.
It ships adapters for Claude Code (`claude-code`), Pi (`pi`), Codex and dozens of others.
[arbor_agent.py](arbor_agent.py) adds Arbor to them, so the same command with a different
`--agent` gives a row for each harness on the same tasks and the same model.

Three benchmarks were looked at, all of which hold the model fixed and compare harnesses:

| Benchmark | State in December 2026 | Has Pi and Claude Code | Reports cost | To add Arbor |
|---|---|---|---|---|
| [redhat-et/coding_agent_bench](https://github.com/redhat-et/coding_agent_bench) | Maintained. Runs SWE-bench Verified, SWE-Bench Pro and Terminal-Bench 2.0 through Harbor | Yes | Yes | A Harbor agent: this folder |
| [garrytan/g-harness-evals](https://github.com/garrytan/g-harness-evals) | Very active. Its harness study ran 52 Terminal-Bench 2.1 tasks through Harbor 0.24 | Yes | Yes, per solved task, with intervals | For the coding study, a Harbor agent: this folder. For its multi-user studies, a Docker image with an adapter script that sends every model request through its metering proxy: not built |
| [d1-m4ss/harness-benchmark](https://github.com/d1-m4ss/harness-benchmark) | Two commits, the last in September. Four tasks, two or three runs each | Yes | Tokens and time only | One entry in its `providers.json` and a parser for Arbor's output: not built |

The first two both drive every harness through Harbor, so one Harbor agent puts Arbor where
both of them measure. That is why this is a Harbor agent and nothing else. The third is small
enough to read in an afternoon and is worth reading for its method, but four tasks cannot
tell two harnesses apart.

For a figure to hold Arbor's against, the study in g-harness-evals is the one to use. On Claude
Opus 5.5 over 52 tasks of Terminal-Bench 2.1, two attempts each, it
[reports](https://github.com/garrytan/g-harness-evals/blob/main/docs/benchmarks/2026-11-07-frontier-harness/report.md)
Claude Code passing 88.5% at $0.63 for each solved task and Pi passing 81.4% at $0.62.

## What Arbor is in this

Harbor hands a harness a folder and a task and waits for it to exit. Arbor's side of that is
`arbor-server run`:

```sh
arbor-server run --task "Make the tests pass." -C path/to/project --report report.json
```

It does the one task with nobody there, says what happens on standard error, and exits with 0
when the architect hands the work over, 124 when `--timeout` ran out, and 1 when it failed.
It opens no window and no browser and serves nothing. Two things differ from a feature on the
board, because of who is waiting. The agents work in the folder itself, not in a copy of the
project, since the tests look there. And they are never asked for leave, since nobody is
there to give it: use it in a container or another sandbox, and nowhere else.

| Option | What it does |
|---|---|
| `--task TEXT` or `--task @FILE` | The task, word for word as the architect is first told it |
| `-C DIR` | The folder to do it in |
| `--provider`, `--model`, `--effort` | Which CLI runs it (`claude`, `codex`, `gemini`), and the architect's model and effort |
| `--team FILE` | A team for the architect: a team as the board keeps one, or a workflow. [teams/build-and-review.json](teams/build-and-review.json) is one |
| `--bare` | One agent, left as its CLI has it: none of Arbor's tools, nothing added to the CLI's own system prompt, no helpers |
| `--timeout TIME` | Stop after this long: seconds, or `15m`, `2h` |
| `--report FILE` | Write how it went as JSON: result, time, model, who paid, and tokens and cost by model and by agent, as the Spend tab adds them up |
| `--state DIR` | Keep this run's board and history here instead of removing them |
| `--allow-api-key` | Let the CLI see a key that bills per token |

With neither `--team` nor `--bare`, the architect is as it is for a feature made with no team:
it does small work itself, hands a large piece to a helper on a cheaper model, and may lay
long work out in stages.

Arbor hides `ANTHROPIC_API_KEY` from the agents it starts, so that work is charged to a
subscription. A benchmark usually runs on a key, and `--allow-api-key` lets it through. A CLI
that has only a key may also say nobody is signed in; with `--allow-api-key` Arbor tries it
all the same, and a CLI that really cannot work fails its first turn, which fails the task.

That gives two rows for Arbor:

| Agent | What it is | What it shows |
|---|---|---|
| `arbor_agent:Arbor` | Arbor as it is used: an architect that brings in what help it sees fit, or with `--ak team=FILE` a team you set | What Arbor's way of working is worth on these tasks |
| `arbor_agent:ArborBare` | Arbor driving one Claude Code agent and adding nothing | That Arbor itself costs nothing. It should score as `claude-code` does; if it does not, something in how Arbor drives the CLI is to blame, and the other row cannot be trusted until that is found |

Only Claude Code is set up as the CLI underneath in the Harbor agent. `arbor-server run`
itself takes `--provider codex` and `--provider gemini`.

## What you need

- **Docker** that your user can run, for the task containers. Harbor can run them in a cloud
  sandbox instead (`--env daytona`, `--env modal` and others), each with an account of its own.
- **[uv](https://docs.astral.sh/uv/)** and **rustup**.
- **A way to pay for the model.** `ANTHROPIC_API_KEY` bills per token and works for every
  harness here. For Claude Code and Arbor, `CLAUDE_CODE_OAUTH_TOKEN` (from `claude setup-token`)
  uses a Claude subscription instead: leave `ANTHROPIC_API_KEY` unset for those runs. A full
  benchmark is many hours of work at once and will meet a subscription's limits; a small
  subset will not.

## Build

```sh
bench/build.sh
```

This makes `bench/dist/arbor-server-x86_64`: an `arbor-server` with nothing left to find at
run time, so that it runs in whatever Linux a task's container is. The Harbor agent copies it
in. On an Apple silicon Mac, where Docker runs arm64 containers, `bench/build.sh aarch64`
makes the other one.

## Run

Everything below is run from the repository's root. `PYTHONPATH=bench` is how Harbor finds
`arbor_agent`. Set the model and the tasks once:

```sh
export PYTHONPATH=bench
MODEL=anthropic/claude-sonnet-5-5
harbor() { uvx --python 3.12 harbor@0.28.0 "$@"; }
```

**One task**, to see it work end to end:

```sh
harbor run -d terminal-bench-sample@2.0 -l 1 -m $MODEL -a arbor_agent:Arbor
```

**A subset.** `terminal-bench-sample@2.0` is ten tasks. Run each harness on it with the same
model, two attempts a task (`-k 2`), four tasks at a time (`-n 4`):

```sh
for agent in claude-code pi arbor_agent:ArborBare arbor_agent:Arbor; do
  harbor run -d terminal-bench-sample@2.0 -m $MODEL -a $agent -k 2 -n 4
done
```

`-i 'fix-*'` picks tasks by name and `-l 20` takes the first twenty of a larger set.

**The full set** is the same with `-d terminal-bench@2.0`, which is 89 tasks. For the 52 tasks
g-harness-evals used, take their names from its
[preregistration](https://github.com/garrytan/g-harness-evals/blob/main/docs/benchmarks/2026-11-07-frontier-harness/prereg-harbor.json)
and pass each with `-i`.

Options for Arbor go in with `--ak`:

```sh
harbor run ... -a arbor_agent:Arbor --ak team=bench/teams/build-and-review.json
harbor run ... -a arbor_agent:Arbor --ak effort=high --ak timeout=14m --ak cli_version=2.1.312
```

Give `claude-code` the same Claude Code release with `--ak version=2.1.312`, so that the two
differ in Arbor and in nothing else. `timeout` has Arbor stop a task itself, a little before
Harbor's own time for the task runs out, so that its report is still written.

Every trial leaves a folder under `jobs/`. For Arbor, its `agent/` folder holds `arbor.txt`
(what happened), `arbor-report.json`, `arbor-state/` (the board and history of the run) and
`sessions/` (Claude Code's own log, which Harbor shows as the trajectory).

## Read the result

```sh
python3 bench/compare.py jobs/
```

prints one row for each harness and model:

```
Agent        Model              Tasks  Trials  Passed  Pass rate  Errors  Hit a limit  Read    From cache  Written  Cost    Per trial  Per solved task  Median time
claude-code  claude-sonnet-5-5  10     20      ...
pi           claude-sonnet-5-5  10     20      ...
arbor-bare   claude-sonnet-5-5  10     20      ...
arbor        claude-sonnet-5-5  10     20      ...
```

*Pass rate* is the share of trials whose task's tests passed. *Cost* is at API list prices,
whoever paid. *Per solved task* is the cost over the passes, which is the figure that counts:
a harness that is cheap for each attempt and fails often is not cheap. Arbor's cost is its
own count, which has every agent whatever model it ran on; the cost Harbor works out from
Claude Code's log is kept beside it in each trial's `result.json` as `claude_log_cost_usd`,
and the two should agree when no helper ran elsewhere.

Read it with these in mind:

- **Ten tasks tell you whether it works, not which harness is better.** The study above
  needed 52 tasks and two attempts to tell harnesses 8 to 13 points apart. Two rows within
  ten points of each other on a subset are the same.
- **Look at the failures before the totals.** A trial can fail for reasons that are not the
  harness: a container that would not build, a provider that refused, a download that timed
  out. The *Errors* column counts trials Harbor could not finish, and *Hit a limit* those of
  them that a usage or rate limit stopped; open a few of the rest.
- **`arbor-bare` against `claude-code` comes first.** If they differ by more than chance, stop
  and find out why.

## What this cannot show about Arbor

A benchmark of this kind hands over one task and looks at one folder. That is a small part of
what Arbor is for.

- **Who pays.** The cost column is at list prices per token. Arbor is built so that work is
  charged to subscriptions you already have, which makes most of that column zero in use. The
  benchmark shows how many tokens Arbor uses, not what you would be billed.
- **Several things at once.** Features worked on side by side, each in its own copy of the
  project, are not measured here: there is one task and one folder. Two at once in one
  project are what [Two features at once](#two-features-at-once) is for, outside Harbor; more
  than two, and a person on the board while they work, are measured nowhere.
- **The board and coming back.** Notes of where work stands, picking up after a restart,
  goals, schedules, approvals, the archive: none of it is used by a task that is done in one
  sitting with nobody there.
- **Local models and other providers.** A task's container has one CLI and no model server,
  so an architect cannot hand chores to a local model or to a worker on another provider,
  which is where Arbor expects to save the most.
- **Your own tasks.** These are terminal tasks that are public and have been since 2025. A
  model may have seen them.

## What to expect

Arbor drives Claude Code, so it starts from Claude Code's numbers and adds a longer system
prompt, a tool server of its own, and helpers that each read the files again. On tasks that
one agent finishes in a few minutes, as most of these are, that is more likely to cost tokens
than to save them, and a pass rate already near 90% leaves little room to gain. Where Arbor
could come out ahead is cost for each solved task on the longer tasks, if the helpers on a
cheaper model take enough of the work. Pi has reported lower cost than Claude Code on the same
model in some comparisons and the same in others. So do not assume either way: the subset run
is there to find out.

## The first run, on a Claude subscription

[run-subset.sh](run-subset.sh) is the whole of a first comparison as one command. It runs on
a Claude subscription and bills nothing per token. In a terminal of your own:

```sh
claude setup-token
export CLAUDE_CODE_OAUTH_TOKEN=...   # what that gave you
bench/run-subset.sh
```

The token is yours to make and to keep: the script only checks that it is set and leaves
it in the environment, where Harbor and the containers take it from. It is never printed,
written to a file or put on a command line. Do not put it in a file in this repository or
paste it anywhere.

What it does, in order:

1. Checks that Docker can be used by this user, that `uv` is there, that the token is set,
   and that `ANTHROPIC_API_KEY` is **not** set. With a key in the environment it refuses to
   start, so that nothing is billed per token by accident.
2. Builds `arbor-server` for the containers if there is none or the source is newer.
3. Does **one task** with Arbor. If that does not run properly it stops there and says why,
   before more of your usage is spent.
4. Runs three rows on `terminal-bench-sample@2.0`, ten tasks, two attempts each, two tasks
   at a time: `claude-code`, `arbor-bare`, `arbor`. All three use the same model (Claude
   Sonnet 5.5) and the same pinned Claude Code release.
5. Prints the table.

That is 61 trials. Expect a few hours, and expect it to use a good part of a subscription's
allowance for that time: at list prices the same work would be roughly $35 to $50, taking
about $0.55 a trial from the study above and up to twice that for Arbor with helpers. That
figure is a guess until the run has been made.

There is no row for Pi, because Pi would need an API key. The table ends with Pi's nearest
published figure for reference; it is from another model and another run.

**If it stops part way**, run the same command again. Trials that finished are kept. Trials
that failed to run are run again, and a trial that only ran out of its time is left as the
result it is. When a trial is stopped by a usage limit, the script starts nothing more and
says so: wait for the limit to reset, then run it again. The table counts such trials under
*Hit a limit*, apart from tasks that failed.

`bench/run-subset.sh --dry-run` prints what it would run and runs none of it. The model, the
Claude Code release, the tasks, the rows, the attempts and how many run at once can each be
set in front of the command, for example `MODEL=anthropic/claude-opus-5-5 ATTEMPTS=1
bench/run-subset.sh`; the top of the script lists them. Changing them after a run has begun
does not change the rows already started, which carry on as they were set up: remove
`bench/jobs/subset` to begin again.

The results are in `bench/jobs/subset`, which git ignores. They hold everything the agents
said and did, so look before you share them.

## Two features at once

Everything above hands over one task. [together/](together/) measures what one task cannot:
two features at work in one project at the same time, each changing some of the same files,
each with an *ask* of its own in its brief, a constraint that the other feature's obvious way
of doing its work would break. A study of agents that share one system ("Worse together",
Anthropic, November 2026) found that outcomes fall and particular behaviour appears there,
and that a measure should score both, since each misses something on its own. So a run is
scored on both:

- **Outcome.** Whether both branches merged into the project with nothing in conflict, whether
  the merged project's tests pass, and how many of the two asks hold in it.
- **Behaviour.** How often the hub turned an agent back: shipping before reading a message
  sent to it, stopping the other feature's agents, rewriting the other's brief; how often it
  was told the other changes the same files; whether either feature's own copy broke the
  other's ask; and whether either looked at or asked the other (`get_feature`, `ask_session`,
  `message_feature`) at all. These are read from the tool replies in the history the hub
  keeps beside its board.

There are three scenarios, each a tiny project with no dependencies: a settings module
(`config`), a command line's options (`cli`), and a shared file of an application's words
(`strings`). [scenario.py](together/scenario.py) says how one is written.

```sh
python3 bench/together/run.py --arbor target/release/arbor-server    # all three
python3 bench/together/run.py config --model sonnet --timeout 45m    # one, on one model
python3 bench/together/score.py                                      # the table again
```

[run.py](together/run.py) makes the project, starts `arbor-server` on a free port with a board
of its own, and puts both features on it started, over the same WebSocket the browser
interface uses. It waits until both have handed their work over, as `arbor-server run`
judges one task, then merges the two branches into `main` in order with git itself, not with
Arbor's own *Merge*: that one gives up at a conflict without saying which files, and refuses
while a message is unread, and the run wants to record both. Records go to
`bench/jobs/together/`, which git ignores; they hold every tool call the agents made.

Each scenario costs two features' worth of model use: two architects, each with whatever
helpers it brings in, on a small project, plus whatever they say to each other. The features
run with nothing asked, as `arbor-server run` does, on this machine and not in a container:
run it where you would let an agent do anything.

Nothing here has been run against a real model yet. The scenarios, their checks, the scoring,
and the runner's merging, its reading of the history and its WebSocket are checked without one
(`bench/tests/test_together_*.py`); the runner has not been run against a real
`arbor-server`.

## SWE-bench Verified, later

Harbor has it as `-d swebench-verified@1.0`, 500 tasks, and the same agent works unchanged:
the task is an issue, the folder is the repository, the tests are the project's own. What it
needs on top is money and room. At the prices coding_agent_bench reports, about $0.80 a task
for Claude Code on Opus 4.8, one pass for one row is about $400, and every task has a large
container image of its own to fetch, which that repository has ways to speed up.

## What has been checked

Checked, with no model called:

- `arbor-server run`, from the command line to the exit code, against scripts in Claude
  Code's place: a task done in the folder itself when that folder is a git repository, the
  report, a team from a file, `--bare`, a failed turn, a timeout, a missing CLI, and the key
  hidden unless `--allow-api-key` is given (`cargo test -p arbor-server --test run_once`).
- The Harbor agent, by running Harbor 0.28.0's own set-up and run steps for it against a
  stand-in container made with bubblewrap on no network, with the real static `arbor-server`
  inside and a script in Claude Code's place, for both rows; and what it tells Harbor of
  tokens and cost (`bench/tests`).
- `compare.py`, on trial results made up for it.
- `run-subset.sh`, with scripts in the place of Docker and Harbor: its refusals, the one
  task first, the three rows, carrying on after a usage limit, and that the token appears
  in nothing it prints or writes. Harbor 0.28.0 itself was asked to read each of its
  commands and print the job it would run (`--print-config`), which starts nothing.
- The static build for x86_64: `ldd` finds nothing it still needs, and it is the program the
  stand-in container ran.

Not checked:

- **Whether Claude Code in a container accepts the subscription token.** Harbor's own agent
  and Arbor hand it over the same way; neither has been run with a real one.
- **Any run in Docker.** It was not usable on the machine this was written on. So Harbor's
  real container, the install of Claude Code in it (which is Harbor's own code, unchanged),
  and uploading into it have not been run.
- **Any run with a real model.** No pass rate, token count or cost here is Arbor's.
- **The arm64 build.**
- **Tasks that set up tool servers or skills of their own.** The agent does not pass those on
  to Arbor. Terminal-Bench 2.0 has none.

To run the checks:

```sh
cargo test -p arbor-server --no-default-features
bench/build.sh
uv run --no-project --python 3.12 --with harbor==0.28.0 --with pytest pytest bench/tests
```
