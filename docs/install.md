[← Back to the README](../README.md)

# Install and run

## Install it

Installers are on the repository's [Releases](https://github.com/arbor-harness/arbor/releases) page. Download the one for your
computer:

| Computer | File | How |
| --- | --- | --- |
| Ubuntu, Debian | `Arbor_…_amd64.deb` | Open it, or `sudo apt install ./Arbor_*_amd64.deb`. Arbor then shows among your applications. |
| Other Linux | `Arbor_…_amd64.AppImage` | Make it executable (`chmod +x`) and open it. Nothing is installed. |
| Mac, Apple silicon or Intel, macOS 11 or later | `Arbor_…_universal.dmg` | Open it and drag Arbor to Applications. |

On a Mac, a build that was not signed with an Apple developer certificate is stopped the first
time: macOS says it cannot check the app, or that it is damaged. Open *System Settings → Privacy
& Security* and press *Open Anyway*, or run `xattr -cr /Applications/Arbor.app` once. Signed
builds open like any other app.

The installed app does not update itself: install the next release over it. It keeps its board,
history and accounts in the same place a copy run from source does, so the two share them.

You still need at least one of the CLIs below, installed and on your `PATH`.

Releases are made by `.github/workflows/release.yml`. Run it by hand, from the Actions tab or
with `gh workflow run release.yml`, and it does the rest from the newest `main`: raises the
version (the last number, unless you ask for `minor` or `major`), commits that to a branch
named `release/v…`, tags it, builds every platform, and attaches the installers to a draft
release for you to publish, or publishes it itself if asked. Nothing has to be pushed first.
`main` only takes pull requests, so the run ends with a link to open one from that branch:
merge it before the next release, so `main` says the version that was released. Pushing a tag
such as `v0.3.0` yourself still works, and builds that tag as it is. To have Mac builds signed,
add the `APPLE_…` secrets the workflow names to the repository.

## Run it from source

You need:

- Rust 1.94 or newer, and Node 20 or newer.
- At least one of the three CLIs installed. Signing in is done from inside Arbor (see
  [Accounts](using.md#using-it)); there is no command to run.
  - [Claude Code](https://claude.com/claude-code). Developed against Claude Code 2.1.333; older
    releases may reject the flags Arbor passes.
  - Codex. `npm install -g @openai/codex`. Developed against Codex CLI 0.172, whose app server
    Arbor talks to; much older releases will not answer.
  - Antigravity, for Gemini. `curl -fsSL https://antigravity.google/cli/install.sh | bash`
    installs it as `agy`. Developed against Antigravity CLI 1.5.21. Google's older Gemini CLI
    (`gemini`) is not what Arbor uses: Gemini 4 Neon and the Pro and Ultra plans are not offered
    through it.
- On Linux, WebKitGTK for the window:
  `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev libxdo-dev libssl-dev`.
  macOS needs only the Xcode command line tools.
- For dictation, CMake and a C++ compiler, which build the speech engine:
  `sudo apt install cmake build-essential libclang-dev libasound2-dev` on Linux,
  `brew install cmake` on macOS. Arbor can also be built without dictation; see
  [Settings for unusual setups](#settings-for-unusual-setups).

```sh
cd desktop
npm install
npm run tauri dev      # opens the app, rebuilding as you edit
npm run tauri build    # builds Arbor.app (macOS) or a .deb / AppImage (Linux)
```

The app has been built and run on Linux. It has not been run on macOS yet.

Arbor shows its own icon however it is started. On Linux a desktop takes a window's icon from a
desktop entry, which the `.deb` installs; a copy run from the build folder or from an AppImage
writes one for itself as it starts, to `~/.local/share/applications/arbor.desktop`, and removes
it again once a packaged Arbor is installed. The first start after that may still show the
generic icon, until the desktop has noticed the new entry.

## Without a window

The same interface can be served to a browser on the same machine, which is how it is developed
and tested:

```sh
cd desktop && npm install && npm run build && cd ..
cargo run -p arbor-server -- -C path/to/your/project
```

It prints a link containing an access token. Anyone with that link can run agents on your
machine, so the server listens on 127.0.0.1 only and refuses connections from other web pages.

`arbor-server run --task "..." -C path/to/a/folder` serves nothing: it does that one task in
that folder with nobody there, and exits when the task is over. It is how a program that
measures coding agents runs Arbor, and it never asks for leave, so it is for a container or
another sandbox only: [bench/README.md](../bench/README.md#what-arbor-is-in-this).

There is also a terminal interface, `cargo run -p arbor-tui`, from before the desktop app. It
runs sessions and shows the agent tree, but has no board. `--provider codex` runs it on Codex,
and `--provider gemini` on Gemini.

## Settings for unusual setups

- `ARBOR_CLAUDE_BIN`, `ARBOR_CODEX_BIN` and `ARBOR_GEMINI_BIN` (for `agy`) say where the CLIs
  are, if not on your `PATH`.
- `arbor-server --codex-config key=value` (repeatable), or `ARBOR_CODEX_CONFIG` for the desktop
  app with one setting per line, passes extra settings to Codex the way its own `-c` option
  takes them. This is how a Codex set up for another model provider is used.
- `ARBOR_SPEECH_MODEL=/path/to/model.bin` makes dictation use a speech model of your own, in
  the format whisper.cpp reads, instead of the ones it offers to download.
- Speech models and dictation's settings are kept in the app's data folder
  (`~/.local/share/dev.arbor.desktop/speech` on Linux,
  `~/Library/Application Support/dev.arbor.desktop/speech` on macOS), or wherever
  `ARBOR_SPEECH_DIR` says. `arbor-server` keeps them in `~/.local/share/arbor/speech` or
  `~/Library/Application Support/arbor/speech`, or wherever `--speech-dir` says.
- To build without dictation, and so without CMake and a C++ compiler:
  `npm run tauri build -- -- --no-default-features` for the app, and
  `cargo run -p arbor-server --no-default-features` for the server. The microphones then say
  that this copy was built without it.
