# Contributing

Thank you for wanting to. Arbor is kept by one person in their own time, so this page is mostly
about what makes a change easy to take, and what will not be taken.

## Before you write code

- **A bug:** open an issue with the bug form. Say the version, your system, which CLI the agents
  ran on, and the steps. A fix can come with it or after.
- **Something new:** open an issue first and say what you want to be able to do. Arbor has
  opinions about how it works, and a large pull request nobody asked for may be turned down
  however good it is. A short conversation first saves your time.
- **A security flaw:** not an issue. [SECURITY.md](SECURITY.md) says how to report it privately.
- **A small mend** (a typo, a wrong sentence in the docs, an obvious slip): just send it.

## Building it

[docs/install.md](docs/install.md#run-it-from-source) says what to install and how to build and
run Arbor from source. [docs/development.md](docs/development.md) says what is where in the
code, and how each part is tested.

## What a change has to pass

The same checks run on every pull request, so run them first:

```sh
cargo fmt --all --check
cargo clippy --workspace --exclude arbor-voice --no-default-features --all-targets -- -D warnings
cargo test --workspace --exclude arbor-voice --no-default-features
cd desktop && npm ci && npm run build
```

Dictation (`arbor-voice`) is left out of them because it compiles a speech model's library,
which is slow; if you changed it, run `cargo test -p arbor-voice` as well.

Two more run beside those, and are described in
[.github/workflows/checks.yml](.github/workflows/checks.yml):

- **No keys or tokens in any commit.** If the search stops on something that is not a secret,
  say so in the pull request; `.gitleaks.toml` is where it is let pass, with the reason.
- **Every package may be shipped under Apache-2.0 and has no known flaw.** A new Rust package
  whose license is not yet listed in `deny.toml` fails the check. Packages under the GPL and
  its kin cannot be taken.

## What makes a change easy to take

- **One thing at a time.** A pull request that does one thing is read in one sitting. Tidying
  that is not needed for the change goes in its own.
- **A test for what you changed.** No test needs a login, a network or a microphone: the
  protocol tests replay recorded sessions, and the rest use stand-ins.
  [docs/development.md](docs/development.md#tests) says which is which. A mend comes with the
  test that would have caught the bug.
- **Nothing a person has to do in a terminal.** Signing in, setting up a provider, adding a tool
  server: whatever someone using Arbor needs to do, they do in the app.
- **Plain words.** Comments, messages on screen and the docs are written in full sentences for
  someone who has not read the code. Look at the file you are in and keep to how it reads.
- **Commit messages say what the change lets someone do**, in a sentence, as the history does:
  "Let a feature's permissions be changed while its agents work", not "refactor permission
  state". The body says why, and what was and was not tried.
- **Say what you ran.** In the pull request: what you tested by hand, on which system, with
  which CLI. "Not run on macOS" is a useful thing to know and no mark against the change.
- **Nothing personal in what you commit**: no real names, addresses, home folders, hostnames or
  account details in tests, fixtures or screenshots. Screenshots show a made-up board.

## What will not be taken

- Anything that takes an API key by default, or bills per token without the person saying so.
  Running on the subscriptions people already have is what Arbor is for.
- Telemetry, analytics, or anything that sends what a person does somewhere they did not choose.
- A change to how agents are given leave to act that makes them freer than the setting says.

## Your contribution's license

Arbor is under the [Apache License 2.0](LICENSE). By sending a change you agree that it is
yours to give and that it goes in under the same license, as section 5 of the license says.
There is no separate agreement to sign.

## How quickly

Not very. Issues and pull requests are read when there is time, usually within a week or two.
A pull request that has gone quiet is not refused; say so in it and it will be looked at.
