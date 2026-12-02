# Arbor

A desktop app for running teams of coding agents. "Arbor" is a working name.

You describe a feature on a Kanban board, give it a team (an architect on your most capable
model, with workers on cheaper ones), and start it. Each feature shows its agents as a tree. Click
any agent to see its terminal: what it is running, what it said, and what it is asking permission
to do.

Agents run through the Claude Code and Codex CLIs you are already logged into, so they use your
Claude and ChatGPT subscriptions. Each feature picks which of the two runs its team. Gemini is
not connected yet.

## Run it

You need:

- Rust 1.88 or newer, and Node 20 or newer.
- At least one of the two CLIs, logged in:
  - [Claude Code](https://claude.com/claude-code). Run `claude` once and sign in. Developed
    against Claude Code 2.1.333; older releases may reject the flags Arbor passes.
  - Codex. `npm install -g @openai/codex`, then `codex login` and sign in with your ChatGPT
    account. Developed against Codex CLI 0.172, whose app server Arbor talks to; much older
    releases will not answer.
- On Linux, WebKitGTK for the window:
  `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev libxdo-dev libssl-dev`.
  macOS needs only the Xcode command line tools.

```sh
cd desktop
npm install
npm run tauri dev      # opens the app, rebuilding as you edit
npm run tauri build    # builds Arbor.app (macOS) or a .deb / AppImage (Linux)
```

The app has been built and run on Linux. It has not been run on macOS yet.

### Without a window

The same interface can be served to a browser on the same machine, which is how it is developed
and tested:

```sh
cd desktop && npm install && npm run build && cd ..
cargo run -p arbor-server -- -C path/to/your/project
```

It prints a link containing an access token. Anyone with that link can run agents on your
machine, so the server listens on 127.0.0.1 only and refuses connections from other web pages.

There is also a terminal interface, `cargo run -p arbor-tui`, from before the desktop app. It
runs sessions and shows the agent tree, but has no board. `--provider codex` runs it on Codex.

## Using it

- **Board.** *New feature* takes a title, a description of what to build, the folder to work in,
  which CLI it runs on, a team, and what the agents may do without asking. Drag a card into
  *In progress*, or press *Start*, to begin. A card moves to *Review* by itself when its agents
  have finished and nothing is waiting on you. Dragging it to *Done* stops its agents.
- **Brief and team.** Open a card to edit its brief and design its team as a tree. Click the
  architect or a worker to set its model and instructions; *Add a worker* adds one. With no
  workers, the architect decides for itself what help to bring in. The models offered are the
  ones that feature's CLI has; Codex's list is read from the CLI itself, so it stays current.
- **Agents at work.** Once started, the tree is live. Click an agent to see its terminal below.
  Messages you type go to the architect; workers only hear from the architect.
- **Approvals.** When an agent wants to do something it needs permission for, the card, the
  sidebar and the agent's box turn purple and the request appears above the message box with
  exactly what would run. *Allow*, *Deny*, or *Deny and stop the turn*.
- **Continue.** A feature whose agents have stopped can be continued: the architect comes back
  with the conversation it had. *Start again* throws that conversation away and begins from the
  brief.
- **Providers.** The foot of the sidebar shows each CLI, whether it is set up, and how much of
  its subscription limits is used. Click one to check it again, as after logging in.

Closing the app stops every agent. The board, the schedules and each feature's conversation are
kept, so after a restart a feature can be continued. What its terminals showed before the
restart is not kept.

### Sessions asking each other

Every architect can see the other features that have a conversation and put a question to any of
them, for something only that session knows: an interface it designed, why it chose something,
what it has finished. It does this by itself when its work calls for it. The two need not run on
the same CLI: a Claude session can ask a Codex one, and the other way round.

The question is answered by a read-only copy of the other session's conversation. The copy knows
everything that session knows so far, including a turn still in progress, and can read files but
change nothing. The session being asked is not interrupted and does not learn that it was asked.
Both terminals show the exchange: the asker's as an *Ask session* step with the answer, the
other's as an *Asked by …* block.

An answer is another agent's output, and the asker is told to check it before relying on it. A
copy made to answer a question cannot ask questions itself, so questions never chain or loop.
Each answer reads the other session's whole conversation, which counts against your usage like
any other work.

### Schedules

*Schedules* in the sidebar puts a question to a session on a timer, such as a status summary
every morning. Timing is a five-field cron expression in this computer's local time, with
presets for the common cases.

A scheduled question is delivered to the session itself, as if you had typed it: it joins the
conversation, the architect answers in its terminal, and it may act on what was asked. If the
session's agents are stopped, they are brought back first. *Ask now* delivers it immediately.

Schedules only run while Arbor is open. Runs that came due while it was closed are skipped, not
made up for.

## How your subscriptions are used

Arbor never handles credentials. It starts each CLI in the mode meant for other programs to
drive, and the CLI uses the login it already has.

**Claude Code** is run headless (`claude --print` with its JSON protocol). One thing would
silently change who pays: with `ANTHROPIC_API_KEY` set in the environment, headless Claude Code
bills that API account instead. Arbor hides that variable from the agents it starts. If a session
reports that it is using an API key anyway, the feature's header says so in red.

**Codex** is run as `codex app-server`, the interface OpenAI's own editor extensions use. Before
any work is asked for, Arbor asks it how it is logged in. Not logged in, it says to run
`codex login`. Logged in with an API key rather than a ChatGPT account, it refuses to start,
since that would be billed per token. `arbor-server --allow-api-key` lifts both safeguards.

### What differs between the two

They are different programs, and some of that shows:

- **Permissions.** Claude Code asks about each action. Codex confines its agents to a sandbox
  and asks before they step outside it. So *Ask first* on Codex means agents read freely and ask
  before changing anything, and the second setting lets them edit and run commands inside the
  folder without asking, while still asking before they reach outside it or onto the network.
- **Workers.** On Claude Code, workers are defined ahead of time with their model and
  instructions. Codex has no such thing: a sub-agent is whatever the agent starting it says. So
  on Codex the architect is told each worker's model and instructions and asked to pass them on,
  and to name each task after its worker, which is how a sub-agent is matched to its role in the
  tree. What a Codex worker was asked is not reported, so its terminal starts with its own work.
- **Messages mid-turn.** Codex takes a message into the turn under way. Claude Code holds it
  until the turn ends.
- **Stopping a turn.** Codex leaves a stopped turn's command running and its sub-agents working.
  Arbor stops the sub-agents too and ends the commands they were in the middle of. Something an
  agent had deliberately left running from an earlier turn is not touched; *Stop agents* ends
  everything.
- **Cost.** Claude Code reports what a session would have cost at API prices; Codex does not.

Workers are always sub-agents of the architect's own CLI. A team cannot yet mix the two.

### Arbor's own tools

So that agents can ask other sessions questions, Arbor serves two tools to its own agents on a
port on this machine. The port accepts connections from this machine only, each agent gets a
token of its own that stops working when the agent goes, and requests from web pages are
refused.

## How much of this has been tried

The Claude side has been run against the real CLI with a real subscription.

The Codex side has been run against the real Codex CLI (0.172), but with a stand-in model behind
it rather than a ChatGPT login, since none was available where this was written. That covers
everything between Arbor and the CLI: starting, resuming and copying conversations, commands,
edits, approvals, sub-agents on other models, interrupts, Arbor's tools, and both directions of
sessions asking each other. It does not cover two things, which are the first to check with a
real login: that a logged-in account is reported the way the protocol's own description says,
and how well a real model follows the instructions about leading its team.

## Layout

```
crates/arbor-core      Everything the app does, with no interface.
  src/event.rs           What an agent can report, whichever CLI is behind it.
  src/agent.rs           AgentSpec, Role, and the Provider trait an adapter implements.
  src/claude/            Spawns `claude` and translates its JSON protocol to and from events.
  src/codex/             The same for `codex app-server` and its JSON-RPC protocol.
  src/process.rs         Running a CLI as a child process and making sure it is gone when asked.
  src/transcript.rs      One agent's terminal, built from events.
  src/tree.rs            A session's agents as a tree, each with its own transcript.
  src/run.rs             One session: its tree, whether it is working, what it is blocked on.
  src/board.rs           The Kanban board, each card's team design, and the schedules.
  src/schedule.rs        Cron timing for questions put to a session.
  src/tools.rs           The tool server agents use to reach the application.
  src/hub.rs             All of it as one running application: commands in, updates out.
  examples/drive.rs      Runs one agent from the command line and prints its events.
crates/arbor-server    Serves the interface to a browser over a WebSocket.
crates/arbor-tui       The terminal interface.
desktop                The interface (React and TypeScript).
  src/api.ts             Reaches the Rust side: Tauri's channel in the app, a WebSocket in a browser.
  src/store.ts           The state the interface draws, kept in step by applying updates.
  src/components/        Board, feature page, agent tree, terminal, dialogs.
  src-tauri/             The desktop window (Rust). Starts the hub and passes messages along.
```

The interface holds no logic of its own: it sends commands to the hub and draws the updates it
gets back. A new provider is one more implementation of `Provider` that emits the same events.

`desktop/package.json` pins the Tauri JavaScript packages to the same minor versions as the Tauri
crates in `Cargo.lock`. Tauri refuses to build when they differ, so upgrade both together.

### Settings for unusual setups

- `ARBOR_CLAUDE_BIN` and `ARBOR_CODEX_BIN` say where the CLIs are, if not on your `PATH`.
- `arbor-server --codex-config key=value` (repeatable), or `ARBOR_CODEX_CONFIG` for the desktop
  app with one setting per line, passes extra settings to Codex the way its own `-c` option
  takes them. This is how a Codex set up for another model provider is used.

## Tests

```sh
cargo test                                      # engine, server, terminal interface
cargo test -p arbor-desktop                     # desktop shell (needs WebKitGTK on Linux)
cd desktop && npm run typecheck
```

The protocol tests replay sessions captured from the real CLIs
(`crates/arbor-core/tests/fixtures`). The process tests run stand-in `claude` and `codex`
scripts, and the hub tests use scripted agents, so no test needs a login or a network.

To see what an adapter makes of a CLI, `cargo run -p arbor-core --example drive -- codex "List
the files"` prints every event of one turn; `--wire-log DIR` keeps the CLI's raw output.
