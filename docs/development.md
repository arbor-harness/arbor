[← Back to the README](../README.md)

# Development

## Layout

```
crates/arbor-core      Everything the app does, with no interface.
  src/event.rs           What an agent can report, whichever CLI is behind it.
  src/agent.rs           AgentSpec, Role, and the Provider trait an adapter implements.
  src/claude/            Spawns `claude` and translates its JSON protocol to and from events.
  src/codex/             The same for `codex app-server` and its JSON-RPC protocol.
  src/gemini/            The same for Antigravity's `agy acp` and the Agent Client Protocol.
  src/process.rs         Running a CLI as a child process and making sure it is gone when asked.
  src/transcript.rs      One agent's terminal, built from events.
  src/tree.rs            A session's agents as a tree, each with its own transcript.
  src/run.rs             One session: its tree, whether it is working, what it is blocked on.
  src/board.rs           The Kanban board, each card's team design, and the schedules.
  src/schedule.rs        What is done on a timer: questions put to a session, agents run on a task.
  src/servers.rs         Tool servers the person set up, and what each was given to present.
  src/local/             Models on the person's own computer: finding them, asking them, and
                         the worker that does one task with one.
  src/tools.rs           The tool server agents use to reach the application.
  src/plan.rs            The stages a team works in, and following a team through them.
  src/workflow.rs        Workflows: teams kept under a name, and asking an architect to choose one.
  src/history.rs         What every session did, kept in SQLite as it happens.
  src/document.rs        Reading a Markdown file an agent wrote, to be shown formatted.
  src/images.rs          The images and files put in with a prompt: keeping them, handing them to an agent.
  src/pictures.rs        The pictures in a file that is not one: a PDF's pages drawn, a document's images taken out.
  src/unattended.rs      One task run with nobody there, for programs that measure coding agents.
  src/hub.rs             All of it as one running application: commands in, updates out.
  src/hub/local.rs       The hub's part in local models: setting them up, handing them tasks.
  src/hub/jobs.rs        The hub's part in schedules that run an agent: starting it, keeping its report.
  src/hub/archive.rs     The hub's part in the archive: the tools agents look it up with.
  src/hub/chat.rs        Chats: conversations with a model that build nothing.
  src/hub/workflows.rs   The hub's part in workflows: keeping them, and the choosing before a start.
  src/hub/setup_tools.rs The library, the workflows and the schedules as tools, for agents to set up themselves.
  examples/drive.rs      Runs one agent from the command line and prints its events.
  examples/local.rs      Finds model servers, tries a model, or hands one a task.
crates/arbor-voice     Dictation, with no interface: commands in, updates out.
  src/mic.rs             Recording from the microphone.
  src/audio.rs           Making a recording fit for the model: one channel, 16 kHz, no silence.
  src/models.rs          The speech models on offer, and downloading one safely.
  src/transcribe.rs      Speech to text with Whisper: the careful reading, and the quick one.
  src/live.rs            Words while they are still being said: quick readings of a recording under way.
  src/load.rs            How busy the computer is, which decides how many threads the model gets.
  examples/dictate.rs    Records for a few seconds and prints what was said.
crates/arbor-server    Serves the interface over a WebSocket: to a browser on this machine as a
                       program of its own, and to a phone from inside the desktop app.
  src/once.rs            `arbor-server run`: one task in a folder, then exit.
bench                  Measuring Arbor beside other harnesses: see bench/README.md.
crates/arbor-tui       The terminal interface.
desktop                The interface (React and TypeScript).
  src/api.ts             Reaches the Rust side: Tauri's channel in the app, a WebSocket in a browser.
  src/store.ts           The state the interface draws, kept in step by applying updates.
  src/dictation.ts       Which box is being talked into, and putting the words at its caret.
  src/title.ts           A feature's title, worked out from its description.
  src/markdown.ts        Telling which names and links point at a Markdown file.
  src/components/        Board, feature page, agent tree, terminal, dialogs.
  src-tauri/             The desktop window (Rust). Starts the hub and passes messages along.
    src/phone.rs         Letting a phone in: the switch, the token, the code to scan.
    src/neighbours.rs    The other computers on the network a phone can switch to.
    src/network.rs       Which of the computer's addresses is on the home network.
```

The interface holds no logic of its own: it sends commands to the hub and draws the updates it
gets back. A new provider is one more implementation of `Provider` that emits the same events.

`desktop/package.json` pins the Tauri JavaScript packages to the same minor versions as the Tauri
crates in `Cargo.lock`. Tauri refuses to build when they differ, so upgrade both together.

## Tests

```sh
cargo test                                      # engine, server, terminal interface
cargo test -p arbor-desktop                     # desktop shell (needs WebKitGTK on Linux)
cd desktop && npm run typecheck
```

The protocol tests replay sessions captured from the real CLIs
(`crates/arbor-core/tests/fixtures`). The process tests run stand-in `claude`, `codex` and
`agy` scripts, the hub tests use scripted agents, the local-model tests use a pretend model
server, and the dictation tests use a pretend microphone and
a pretend speech model, so no test needs a login, a network or a sound card.

To find out whether dictation works on a machine, `cargo run --release -p arbor-voice --example
dictate` records five seconds from the microphone and prints what it heard, and before that
the words it made out while it was still listening (`--list` prints the microphones it can
see). One test runs the real speech model on a recording of your own when told where they are:
`ARBOR_TEST_SPEECH_MODEL`, `ARBOR_TEST_SPEECH_WAV` and `ARBOR_TEST_SPEECH_WORDS` (words that
must appear, separated by commas). With the first two set, another
(`real_speech_is_shown_while_it_is_said`) plays the recording at the speed it was made and
prints the words as they would be shown, with when; add `-- --nocapture` to see them.

`arbor-server run --task "..." -C DIR` does one task with nobody there and exits when it is
over; the tests in `crates/arbor-server/tests` run it against stand-in CLIs. The checks for
the benchmark adapter are Python and are run apart from cargo's: see
[bench/README.md](../bench/README.md#what-has-been-checked).

To see what Arbor makes of a local model without starting a feature, `cargo run -p arbor-core
--example local` lists the model servers it finds on this computer; with `--url ADDRESS --model
NAME --try` it says whether that model uses tools and how fast it is; and with a task in
quotes it hands the model the task and prints everything the worker does (`--cwd DIR`,
`--mode bypass`).

To see what an adapter makes of a CLI, `cargo run -p arbor-core --example drive -- codex "List
the files"` prints every event of one turn; `--wire-log DIR` keeps the CLI's raw output.
`--servers FILE` gives the agent tool servers, and with `--check-servers` the CLI only tries
them and says what it found.
