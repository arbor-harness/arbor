# Arbor

**A desktop app for running teams of coding agents from a Kanban board, on the subscriptions
you already pay for instead of API prices.** Arbor drives the Claude Code, Codex and
Antigravity CLIs you are signed in to, so the work comes out of your Claude, ChatGPT and Google
AI plans, not a per-token bill, and a model on your own computer can take the small chores for
nothing.

Describe a feature, give it a team (an architect on your most capable model, workers on cheaper
ones), and start it. Each feature shows its agents as a live tree; click any agent to see what
it is running, what it said, and what it is asking permission to do.

<p align="center">
  <a href="https://github.com/arbor-harness/arbor/releases"><b>Download</b></a> ·
  <a href="#your-subscriptions-not-api-prices"><b>Subscriptions, not API prices</b></a> ·
  <a href="#your-first-feature-in-5-minutes"><b>First feature in 5 minutes</b></a> ·
  <a href="#what-you-can-do-with-it"><b>What you can do</b></a> ·
  <a href="#reference"><b>Reference</b></a>
</p>

![The board: features in Backlog, In progress, Review and Done, across three projects, with running sessions in the sidebar](docs/images/board.png)

<sub>"Arbor" is a working name. Every screenshot here shows a made-up demo board (three invented
projects, a made-up account), and the agent activity in them was scripted for the pictures.</sub>

## Install

**[The latest release](https://github.com/arbor-harness/arbor/releases/latest)** says what changed in it. Download the file
for your computer from the [Releases](https://github.com/arbor-harness/arbor/releases) page.

| Computer | File | How |
| --- | --- | --- |
| Ubuntu, Debian | `Arbor_…_amd64.deb` | Open it. Arbor then shows among your applications. |
| Other Linux | `Arbor_…_amd64.AppImage` | Make it executable and open it. Nothing is installed. |
| Mac (Apple silicon or Intel, macOS 11+) | `Arbor_…_universal.dmg` | Open it and drag Arbor to Applications. |

You also need at least one of the three CLIs installed:
[Claude Code](https://claude.com/claude-code), Codex, or Antigravity (for Gemini). Signing in
to them is done from inside Arbor.

<details>
<summary><b>Mac says the app cannot be checked, updates, and which CLI versions</b></summary>

- An unsigned Mac build is stopped the first time it is opened: *System Settings → Privacy &
  Security → Open Anyway*.
- The installed app does not update itself: install the next release over it. The board,
  history and accounts are kept.
- Developed against Claude Code 2.1.333, Codex CLI 0.172 and Antigravity CLI 1.5.21.
- The app has been built and run on Linux. It has not been run on macOS yet.

Everything else, including running from source and how releases are made, is in
[docs/install.md](docs/install.md).

</details>

## Contents

- [Your subscriptions, not API prices](#your-subscriptions-not-api-prices)
- [What you can do with it](#what-you-can-do-with-it)
  - [Run a team on a feature](#1-run-a-team-on-a-feature) ·
    [Let the architect decide](#2-or-let-the-architect-decide-who-it-needs) ·
    [Stay in control](#3-stay-in-control-approvals-reports-and-what-shipped) ·
    [Many projects and sessions](#4-run-many-projects-and-sessions-at-once)
  - [Chat](#5-talk-something-over-without-building-anything) ·
    [Local models](#6-hand-the-chores-to-a-model-on-your-own-computer) ·
    [Agents and workflows](#7-keep-the-agents-and-team-layouts-you-like) ·
    [Schedules](#8-put-work-on-a-timer)
  - [Phone](#9-use-it-from-your-phone-and-switch-between-computers) ·
    [Archive](#10-look-back-the-archive) ·
    [Spend](#11-see-what-it-cost) ·
    [Settings](#12-settings-and-accounts)
- [Your first feature in 5 minutes](#your-first-feature-in-5-minutes)
- [More of the feature page](#more-of-the-feature-page)
- [Reference](#reference)
- [What has been tried, and what has not](#what-has-been-tried-and-what-has-not)
- [How your subscriptions are used](#how-your-subscriptions-are-used)
- [Build from source](#build-from-source)
- [Contributing](#contributing)
- [Security](#security)
- [License](#license)

## Your subscriptions, not API prices

Most agent harnesses take an API key and bill every token. Arbor takes no key. It starts the
CLIs you are already signed in to, in the mode each one offers for other programs to drive, and
the CLI uses its own sign-in. What your agents do counts against the plan you already have.

| | A harness that runs on an API key | Arbor |
| --- | --- | --- |
| What the work is charged to | Each token, as it is used | The Claude, ChatGPT and Google AI subscriptions you already have |
| Signing in | A key pasted into the tool | Each CLI's own sign-in, in your browser. Arbor never sees a password or a key |
| An API key left in your environment | Used | Hidden from the agents, so a subscription is not silently swapped for per-token billing |
| Committing, running tests, finding things | The paid model | A model on your own computer, at no cost to any subscription |
| Knowing where you stand | A bill afterwards | How much of each limit is used, at the foot of the sidebar, all the time |

<img src="docs/images/usage-dials.png" width="366" alt="Two dials at the foot of the sidebar: 22% of the Claude 5-hour limit used, 41% of the 7-day limit">

How Arbor makes a subscription go further:

- **Helpers on cheaper models.** Only the architect needs your most capable model. In the
  starter team the explorer and the reviewer run on the cheapest model and the implementer on a
  mid one. A worker that finds its task too hard says so, and the architect can give it more
  for that one task.
- **Local models for the chores.** Set one up once and every architect hands it the commits,
  test runs and searches. See [use case 6](#6-hand-the-chores-to-a-model-on-your-own-computer).
- **More than one account, more than one provider.** Each feature says which account it runs
  on. A team at work can be moved to a second account, or to another provider, when the first
  has run out of its limits.
- **Guards against paying twice.** `ANTHROPIC_API_KEY` and `GEMINI_API_KEY` are hidden from the
  agents, and Codex signed in with an API key instead of a ChatGPT account is refused. If a
  session reports that it is on an API key anyway, the feature's header says so in red.
- **You can see what it would have cost.** [Spend](#11-see-what-it-cost) shows, per feature
  and per model, what the work would have cost at API list prices where the CLI reports it
  (Claude Code does; Codex does not), how much the workers took off the architect, and what
  local models kept off the paid ones.

What to know: a subscription's own limits still apply, and Arbor does not move work between
accounts by itself. Antigravity does not report how much of a plan is left, so there is no dial
for Gemini. Details: [How your subscriptions are used](docs/subscriptions.md).

## What you can do with it

### 1. Run a team on a feature

Write what you want built, pick a team, press start. The starter team works in three stages:
an **explorer** on a cheap model maps the code, an **implementer** on a mid model builds, and
a **reviewer** checks the result and sends it back to be fixed if it finds problems. The
architect, on your most capable model, plans and hands out the work. The tree is live: the
stage in hand is lit, and clicking any agent opens its terminal below.

![A feature at work: architect, then Explore, Build and Review stages, with the implementer running tests](docs/images/session-workflow.png)

*The architect has sent the explorer (Haiku) and now the implementer (Sonnet) to work. The
review stage waits its turn, and may send the work back up to three times.*

Every feature gets its own copy of the project (a git worktree on its own branch), so two
features never edit the same files. More: [Using Arbor](docs/using.md),
[A copy of the project for each feature](docs/project-copies.md).

### 2. Or let the architect decide who it needs

Choose **Architect decides** and give no team at all. The architect looks first, then brings
in whatever help the work needs: explorers side by side, helpers on cheaper models, a worker on
another provider for a second opinion, a local model for the chores.

![A feature with no fixed team: the architect has started six helpers of its own, some finished, some working, one of them a local model](docs/images/session-tree.png)

*No stages here. The architect sent two explorers out together, then two builders and a test
writer, and handed a git chore to the local model `qwen3:8b` (far right).*

More: [Working across providers](docs/providers.md).

### 3. Stay in control: approvals, reports, and what shipped

When an agent wants to do something it needs permission for, the card, the sidebar and the
agent's box turn purple, and the request shows exactly what would run. You choose how often
that happens per feature: **Ask first**, **Edit freely**, or **Never ask**.

![An agent asking to run npm install, with Allow, Deny, and Deny and stop the turn](docs/images/session-approval.png)

When the agents finish, the card moves to **Review** by itself. The feature keeps the
architect's note of where the work stands and a link to every pull request and pushed commit.

![A finished feature: all stages done, a second round of build and review, the architect's report, and a link to the pull request](docs/images/session-review.png)

*This one went round twice: the reviewer found a problem, the implementer fixed it, and the
reviewer checked the fix.*

### 4. Run many projects and sessions at once

A project is a folder. Every project has its own board, and the board of everything shows them
together. Sessions that are working, waiting for you, or asking for approval are listed in the
sidebar wherever you are.

![The board of one project, trailhead, with the other projects and all running sessions in the sidebar](docs/images/board-project.png)

Nothing is lost when Arbor closes or crashes: every feature comes back as it was, and a team
that was cut off can be continued from where it stood. More:
[Closing, crashing, and picking up again](docs/using.md#closing-crashing-and-picking-up-again).

### 5. Talk something over without building anything

**Chat** is for asking about the project or trying an idea out, with any provider you are
signed in to or a local model. A chat changes nothing in the folder. When the model says
something worth building, *Make a feature of this* puts it on the board. Asked to, a chat also
sets up a reusable agent, a workflow or a schedule for you, so a team can be designed by
talking.

![A chat about making trails work offline, answered with three options and a comparison table, and a Make a feature of this button](docs/images/chat.png)

More: [Chat](docs/chat.md).

### 6. Hand the chores to a model on your own computer

Committing, running the tests, finding where a name is used: none of that needs a paid model.
Under *Settings → Local models*, Arbor finds Ollama, LM Studio, llama.cpp and others by
itself; **Add** beside a model is all it takes. Every architect is told about it and hands the
small tasks over, and what the model does there costs nothing.

![The Local models dialog: one model set up and tried, and the models Ollama has on this computer, with a cloud model marked as not local](docs/images/local-models.png)

A local model can also be a named worker in a team, or lead a whole workflow. Arbor keeps it on
a short lead and gives the architect its own record of what the model actually ran. More:
[Local models](docs/local-models.md).

### 7. Keep the agents and team layouts you like

**Agents** is your library: an agent with its own instructions and model, on any provider or a
local model, that you can add to any feature.

![The agent library: a merger on Haiku, a second-opinion reviewer on Codex, and a tester on a local model](docs/images/agents.png)

**Workflows** keep a whole team and the order it works in under a name. Pick one for a new
feature, or let the architect choose the one that fits.

![The workflow designer: architect, three stages with their workers, a review that sends work back, and a library agent](docs/images/workflow-design.png)

More: [The agent library](docs/agents.md), [Workflows](docs/workflows.md),
[Goals](docs/goals.md) (keep a team working until a check passes).

### 8. Put work on a timer

A schedule gives a task to a workflow's whole team, to one agent from your library, or puts a
question to a feature's session, on a cron timing. Each run keeps its report, and you choose
ahead of time what it may do without asking.

![Schedules: an hourly merger with its last report open, a nightly dependency check run by a workflow, and a weekday question to a session](docs/images/schedule-reports.png)

A watch is for news instead of a timing: Arbor reads a source itself every minute, with no
model (a tool of a tool server, a web address, a command), and starts work only when something
appears, changes or goes away there.

More: [Schedules](docs/schedules.md), [Watches](docs/watches.md).

### 9. Use it from your phone, and switch between computers

With *Phone* switched on in the desktop app's settings, Arbor shows a code. Scan it with a
phone on the same Wi-Fi and the same Arbor opens in the phone's browser, one column wide.
Nothing is installed and nothing goes over the internet. If more than one of your computers
has it switched on, the phone's menu lists them under *Computers* and tapping one goes to it.

<table>
  <tr>
    <td><img src="docs/images/phone-board.png" width="200" alt="The board on a phone"></td>
    <td><img src="docs/images/phone-in-progress.png" width="200" alt="The In progress column on a phone"></td>
    <td><img src="docs/images/phone-session.png" width="200" alt="A running session on a phone"></td>
    <td><img src="docs/images/phone-chat.png" width="200" alt="A chat on a phone"></td>
    <td><img src="docs/images/phone-menu.png" width="200" alt="The menu on a phone"></td>
  </tr>
  <tr>
    <td align="center"><sub>The board</sub></td>
    <td align="center"><sub>Swipe between columns</sub></td>
    <td align="center"><sub>A running session</sub></td>
    <td align="center"><sub>A chat</sub></td>
    <td align="center"><sub>The menu</sub></td>
  </tr>
</table>

<sub>These were taken in a browser at a phone's size (375 × 812). There is no picture of the
code to scan or of the *Computers* list: the code carries the computer's network address and
an access token.</sub>

More, including who can get in: [From your phone](docs/phone.md).

### 10. Look back: the archive

A feature that is done leaves the board after a week (any number of days, or never) and is
kept under **Archive**: its brief, the architect's notes and report, the files changed, and
what shipped. Search by words, open one to read it, or bring it back to the board.

![The archive: four features done this week, each with what it came to and what it shipped, a search box, and the number of days before archiving](docs/images/archive.png)

<details>
<summary><b>What an archived feature keeps</b> (screenshot)</summary>

![An archived feature: what was asked for, what its architect said at the end, the notes, the files changed, and Bring back to the board](docs/images/archive-open.png)

</details>

More: [The archive](docs/archive.md).

### 11. See what it cost

**Spend** shows what every feature's agents used: on which model, what that would cost at API
prices, how much the workers took off the architect, and what local models kept off the paid
ones.

![The Spend page: totals, a breakdown by model, and a breakdown by feature](docs/images/spend.png)

### 12. Settings and accounts

One page for what every feature works with: the system prompt, MCP servers, local models,
dictation, and the accounts agents run on.

![Settings: system prompt, MCP servers, Claude in Chrome, local models, dictation, and three accounts that are ready](docs/images/settings.png)

<details>
<summary><b>Accounts: sign in, add a second account, choose which limits to show</b> (screenshot)</summary>

![The Accounts dialog: Claude Code, Codex and Gemini, each signed in, with Switch account and Add another account](docs/images/accounts.png)

Arbor never sees a password or a key: it starts each CLI's own sign-in in your browser. More
than one account per CLI can be added, and each feature says which one it runs on.

</details>

Also there: [tool servers (MCP)](docs/mcp.md) set up once for every provider,
[dictation](docs/dictation.md) that turns speech into text on your own computer,
[images and files](docs/images-and-files.md) in any prompt, and
[the screen, mouse and keyboard](docs/computer-use.md) for any agent that needs a window.

## Your first feature in 5 minutes

The whole flow, start to review:

![Animated: describing a feature, starting it, the team working through Explore, Build and Review, an approval, and the finished report](docs/images/first-feature.gif)

<sub>35 seconds. The typing and clicking are at real speed. The agents in it are scripted
stand-ins, so work that takes a real team minutes goes by in seconds: that stretch carries the
yellow <b>Demo: agent work shortened to seconds</b> badge.</sub>

**1. Install Arbor and one CLI.** Download Arbor from
[Releases](https://github.com/arbor-harness/arbor/releases) and install at least one of
[Claude Code](https://claude.com/claude-code), Codex, or Antigravity.

**2. Sign in, inside Arbor.** Open *Settings* and click a provider under *Accounts*. If
nobody is signed in, Arbor starts that CLI's own sign-in: your browser opens, and Arbor follows
along until it is done. There is no command to run.

![Settings, with the accounts at the bottom](docs/images/settings.png)

**3. Describe the feature.** Press **New feature** on the board. Write what should be built
and what done looks like (the title is written from it). Pick the folder, which provider it
runs on, and a team: *Starter team* is a good first choice. Under the team, choose the model
for each agent.

![The New feature dialog, filled in: description, folder, Claude Code, Starter team, a model for each agent, agents from the library](docs/images/tutorial-new-feature.png)

**4. Start it.** Press **Create and start**. The feature opens with its agents as a tree, and
the architect gets to work in the terminal below.

![The feature just after starting: the explorer is working, the implementer and reviewer are waiting](docs/images/tutorial-started.png)

**5. Answer when you are asked.** On *Ask first*, an agent stops before anything that needs
your leave and shows exactly what it would run. **Allow**, **Deny**, or **Deny and stop the
turn**. To be asked less, change *Ask first* to *Edit freely* beside the message box.

![The implementer asks to run npm install nanoid](docs/images/tutorial-approval.png)

**6. Read the report.** When the team is done the card moves to **Review**. The architect's
report is at the end of its terminal, and anything it pushed or opened is linked under
*Shipped*. Type in the message box to ask for more.

![The finished feature: every stage done, the report, and the pull request under Shipped](docs/images/tutorial-review.png)

**7. Look at the changes and merge.** *Changes* shows everything the session changed in its
own copy of the project. **Merge into project** brings it into the branch your project has
checked out. Then **Mark done**.

![The Changes tab: four files changed, shown as a diff, with Merge into project](docs/images/tutorial-changes.png)

That is the whole loop. From here: give a feature a [goal](docs/goals.md) so it keeps working
until a check passes, save a team you liked as a [workflow](docs/workflows.md), or set up a
[local model](docs/local-models.md) to take the chores.

## More of the feature page

<details>
<summary><b>Notes</b>: where the work stands, kept by the architect</summary>

![The Notes tab: what is done and what is left, and the earlier note](docs/images/session-notes.png)

</details>

<details>
<summary><b>Brief and team</b>: edit the brief and design the team as a picture</summary>

![Brief and team: the team drawn as stages, with the brief and the architect's settings below](docs/images/session-brief.png)

</details>

<details>
<summary><b>Goal</b>: keep the agents working until something is true</summary>

![The Goal tab: a goal in words, a command that checks it, and how many rounds are allowed](docs/images/session-goal.png)

</details>

<details>
<summary><b>Spend</b>: what this one feature used</summary>

![A feature's Spend tab: cost, tokens, by model and by agent](docs/images/session-spend.png)

</details>

<details>
<summary><b>The library and workflow lists</b></summary>

![Changing an agent in the library: name, when to use it, instructions, what it runs on, where it comes in](docs/images/agent-edit.png)

![The list of workflows, each with its stages and its team](docs/images/workflows.png)

![The list of schedules](docs/images/schedules.png)

</details>

## Reference

Everything in detail. Nothing from the earlier, longer README was dropped: it lives in these
pages.

| Page | What is in it |
| --- | --- |
| [Install and run](docs/install.md) | Installers, running from source, the browser server and terminal interface, settings for unusual setups, how releases are made |
| [Using Arbor](docs/using.md) | Accounts, the board, brief and team, changing models and providers at work, stages, approvals, Markdown; closing, crashing and picking up again; how the history is kept small |
| [A copy of the project for each feature](docs/project-copies.md) | Worktrees, *Merge into project*, when a copy is removed |
| [Chat](docs/chat.md) | Talking to a model without building |
| [The agent library](docs/agents.md) | Agents you design once and use anywhere |
| [Workflows](docs/workflows.md) | Teams kept under a name, and letting the architect choose |
| [Goals](docs/goals.md) | `/goal`, checks, rounds |
| [Working across providers](docs/providers.md) | Workers on another provider, an architect with no team, sessions asking each other |
| [Local models](docs/local-models.md) | Setting one up, what it is given, limits, Ollama's context length |
| [Tool servers (MCP)](docs/mcp.md) | Your own tool servers, signing in to one, and Arbor as a tool server for other programs |
| [Schedules](docs/schedules.md) | Workflows, agents and questions on a timer |
| [Watches](docs/watches.md) | Work started when something appears or changes in a source Arbor reads with no model |
| [Images and files](docs/images-and-files.md) | Screenshots, PDFs and other files in a prompt |
| [Using the computer](docs/computer-use.md) | Agents that see the screen and work the mouse and keyboard, on Linux and macOS |
| [Dictation](docs/dictation.md) | Talking instead of typing, on your own computer |
| [From your phone](docs/phone.md) | Switching it on, more than one computer, who gets in |
| [The archive](docs/archive.md) | What is kept, searching, bringing a feature back |
| [How your subscriptions are used](docs/subscriptions.md) | How each CLI is run, who pays, what differs between them |
| [How much of this has been tried](docs/verified.md) | What was run for real, and what only in tests |
| [Development](docs/development.md) | Code layout and tests |
| [Measuring Arbor against other harnesses](bench/README.md) | Running one task with nobody there, and Arbor beside Pi and Claude Code on the same tasks and model |

## What has been tried, and what has not

In short; the full account, feature by feature, is in [docs/verified.md](docs/verified.md).

| | Run for real | Not yet |
| --- | --- | --- |
| Claude Code | The real CLI with a real subscription | |
| Codex | The real CLI (0.172) with a stand-in model; tool servers and a worker on a ChatGPT account for real | That a logged-in account is reported as the protocol says; how well a real model leads a team |
| Gemini | The real Antigravity CLI up to sign-in; tool servers and an image in a prompt with a Google sign-in | Most of what follows a sign-in, which is written from the protocol and tested against a stand-in |
| Local models | A real Ollama with two small models, no graphics card | Other runtimes (tested against a stand-in), larger models, a graphics card |
| Dictation | End to end on Linux with synthesised speech | A real microphone and a human voice |
| Phone | A browser at a phone's size reaching the desktop app over the network | A real phone over real Wi-Fi, a touch screen's dragging |
| Platforms | Linux | macOS |

## How your subscriptions are used

Arbor never handles the credentials of your subscriptions. It starts each CLI in the mode meant
for other programs to drive (`claude --print`, `codex app-server`, `agy acp`), and the CLI uses
the sign-in it already has. API keys in your environment are hidden from the agents so that a
subscription is not silently swapped for per-token billing. Details, and how the three CLIs
differ: [docs/subscriptions.md](docs/subscriptions.md).

## Build from source

<details>
<summary><b>What you need, and the commands</b> (for developers)</summary>

Rust 1.94 or newer, Node 20 or newer, at least one of the CLIs, and on Linux WebKitGTK. The
full list of packages is in [docs/install.md](docs/install.md#run-it-from-source).

```sh
cd desktop
npm install
npm run tauri dev      # opens the app, rebuilding as you edit
npm run tauri build    # builds Arbor.app (macOS) or a .deb / AppImage (Linux)
```

Code layout and tests: [docs/development.md](docs/development.md).

</details>

## Contributing

Bugs, ideas and changes are welcome: [CONTRIBUTING.md](CONTRIBUTING.md) says how, what a change has
to pass, and what will not be taken.

## Security

Found a flaw? Please report it privately, not in a public issue: [SECURITY.md](SECURITY.md) says how,
and what Arbor does and does not protect against.

## License

Arbor is open source under the [Apache License 2.0](LICENSE): free to use, change and share, for
anyone, a company included. Keep the license and the [NOTICE](NOTICE) with any copy you pass on.

The models Arbor runs are not part of it. Claude Code, Codex, Gemini and the rest are used under
your own account with each of them, and on their terms.
