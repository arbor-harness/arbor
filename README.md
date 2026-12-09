# Arbor

A desktop app for running teams of coding agents. "Arbor" is a working name.

You describe a feature on a Kanban board, give it a team (an architect on your most capable
model, with workers on cheaper ones), and start it. Each feature shows its agents as a tree. Click
any agent to see its terminal: what it is running, what it said, and what it is asking permission
to do.

Agents run through the Claude Code, Codex and Antigravity CLIs you are already logged into, so
they use your Claude, ChatGPT and Google AI subscriptions. Each feature picks which of the three
runs its team. Gemini, Gemini 4 Neon on a Google AI Pro or Ultra plan included, runs through
Antigravity.

A model you run on your own computer can take a feature's small tasks off those subscriptions:
committing, running the tests, finding things. Each architect is told of it and hands such tasks
over by itself. See [Local models](#local-models).

You can talk instead of typing. Every box that takes a prompt has a microphone: press it, say
what you want, press it again, and it is there as text. While you talk, the words made out so
far are shown beside the box. Your speech is turned into text on your own computer and goes
nowhere else.

## Install it

Installers are on the repository's [Releases](../../releases) page. Download the one for your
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
version (the last number, unless you ask for `minor` or `major`), commits that, tags it, builds
every platform, and attaches the installers to a draft release for you to publish, or
publishes it itself if asked. Nothing has to be pushed first. Pushing a tag such as `v0.3.0`
yourself still works, and builds that tag as it is. To have Mac builds signed, add the
`APPLE_…` secrets the workflow names to the repository.

## Run it from source

You need:

- Rust 1.92 or newer, and Node 20 or newer.
- At least one of the three CLIs installed. Signing in is done from inside Arbor (see
  [Accounts](#using-it)); there is no command to run.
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
runs sessions and shows the agent tree, but has no board. `--provider codex` runs it on Codex,
and `--provider gemini` on Gemini.

## Using it

- **Accounts.** Arbor asks each CLI who is signed in and shows it in the sidebar. Click a
  provider there to see your accounts; if nobody is signed in, or the sign-in has run out, that
  click starts the CLI's own sign-in: your browser opens, and Arbor follows along until it is
  done. If the page shows a code instead of coming back by itself, paste it into the dialog.
  Arbor never sees a password or a key. A sign-in that runs out while agents are working is
  noticed and offered again.
- **More than one account.** *Add another account* in the same dialog signs a second person
  (or your second subscription) in to the same CLI, without signing the first out. Each account
  is a choice under *Runs on*, with its own usage shown in the sidebar, so each feature says
  which account its agents use; a team runs on one account. An added account is the same CLI
  given a folder of its own to keep its sign-in in (`CLAUDE_CONFIG_DIR` for Claude Code, which
  is how its own documentation says to keep accounts apart, and `CODEX_HOME` for Codex), kept
  beside the board. Your Claude Code settings, skills, agents, commands and plugins are shared
  with it, so it behaves the same. Removing an account signs it out and deletes that folder.
  Arbor does not move work between accounts by itself: which subscription a feature uses is
  always your choice. Gemini has one account: Antigravity keeps its sign-in in the system
  keyring, where a second one cannot be kept apart from the first.
- **Board.** *New feature* takes a description of what to build (the title is written from it
  unless you type your own), the folder to work in (it starts on the one the last feature was
  given), which CLI it runs on, a team, and what the agents may do without asking. Under the
  team is a line for each agent with the model it runs on and how much effort it puts in. The
  team can be the starter one, left for the architect to decide as it goes, one of your
  [workflows](#workflows) (picked by you, or by the architect when the feature starts), or one the
  architect proposes there and then: *Architect suggests* has it read what you wrote and look
  at the folder, changing nothing, and answer with the workers it wants, a model for each, the
  order they work in, and why. You look the proposal over, change the models if you like, or
  ask again. Drag a card into
  *In progress*, or press *Start*, to begin. A card moves to *Review* by itself when its agents
  have finished and nothing is waiting on you. Dragging it to *Done* stops its agents.
- **Brief and team.** Open a card to edit its brief and design its team as a tree. Click the
  architect or a worker to set its model, effort and instructions; *Add a worker* adds one. With
  no workers, the architect decides for itself what help to bring in. The models and effort
  levels offered are read from that feature's CLI, so they are the ones your account has today.
  Each model can be chosen by a name that follows its newest version or held to one fixed
  version, and *Another model…* takes any name the CLI accepts.
- **Changing models at work.** The model an agent runs on and how much effort it puts in are
  shown at the top of its terminal, each as a button of its own: press the model to give the
  architect or a worker of a team at work another one, or the effort to pick another level
  from a short list, with the model left as it is. It is saved with the feature and used from
  there on. A Claude Code architect
  changes over at its very next step, in the middle of a turn too. A Codex architect is told a
  worker's new model and uses it for that worker's next task. Anything else is fixed when the
  agents start, so Arbor starts them again with their conversation kept, as soon as none of
  them is in the middle of anything; a message sent meanwhile is held and delivered.
- **Changing provider at work.** The same button on the architect's terminal moves the whole
  team to another provider or another account, under *Runs on*: from Gemini to Claude Code,
  from Claude Code to Codex, or to a second account when the first has run out of its limits.
  A conversation belongs to the CLI that had it and cannot follow, so Arbor starts the agents
  on the new provider, as soon as none of them is in the middle of anything, and tells the
  architect there what was said so far: your messages and the architect's answers, the tools
  it used in a line each, and its last note of where the work stood. A very long conversation
  is passed on by how it began and its latest part. The terminal stays the one it was, with
  everything said before still in it. Workers keep their models only between accounts of the
  same CLI. Agents that had stopped are moved when the feature is continued. Moved back before
  anything was said on the new provider, the feature picks its own conversation up again.
- **Stages.** A team can be given the order to work in. Each stage has its workers, who work
  side by side; the stages follow one another; and a stage can send the work back to an earlier
  one for as long as it finds problems, up to a number of times you set. That is how a team
  improves its own work: build, review, back to build, review again. The starter team comes as
  *Explore → Build → Review*, with the review sending work back to the build. Click a stage in
  the tree, or in the architect's *Stages* list, to rename it, choose its workers, say where it
  goes back to, or move it; workers in no stage can be used at any time. The tree is drawn in
  those stages, while designing and while the agents work, with the stage in hand lit and the
  round it is on. The architect is the one who carries the plan out, so Arbor checks on it:
  a feature is not moved to *Review* until the last stage has seen the work as it finally
  stands (the architect is sent back to run it), and an architect that goes back more often
  than allowed is told to stop and report. Without stages, the architect decides the order.
- **Asking for more.** Workers run on cheaper models and less effort than the architect, which
  suits most tasks and not the odd one that is harder than it looked. A worker that cannot
  finish its task, or has tried a few ways without getting it right, is told to stop and say so
  to the architect, with what it thinks it would take: a more capable model, more effort, or
  both. The architect judges that, and can give the worker more for that one task, a step at a
  time, effort before model; it does the same when a task has come back wrong twice. The team
  you designed is not changed, and the architect says in its terminal each time it does this.
  In Claude Code and Codex the architect starts the worker again with more. In Gemini every
  worker runs on the architect's model, so there the architect takes the task on itself or
  tells you. This costs more of your subscription for those tasks. It applies to the workers
  of a team you designed, not to helpers the architect brings in by itself.
- **Agents at work.** Once started, the tree is live. Click an agent to see its terminal below.
  Messages you type go to the architect; workers only hear from the architect.
- **Markdown.** Agents write Markdown, and it is shown formatted wherever you read what they
  wrote: replies, their thinking, answers to other sessions, and the note of where the work
  stands. Headings, lists, task lists, tables, quotes and code all draw as such. A Markdown
  file is one click away: where an agent names one (`docs/plan.md`), links to one, or reads or
  writes one, click the name and the file opens formatted over what you were reading. Links
  between files and to headings inside a file work there, *Show as written* shows the file's
  own text, and *Reload* reads it again after an agent has changed it. Pictures kept beside a
  file are not shown, only ones from the web.
- **Approvals.** When an agent wants to do something it needs permission for, the card, the
  sidebar and the agent's box turn purple and the request appears above the message box with
  exactly what would run. *Allow*, *Deny*, or *Deny and stop the turn*. How often that happens
  is the feature's *Permissions* setting: *Ask first*, *Edit freely* (file edits go ahead,
  commands are asked about), or *Never ask*, where the architect and its workers edit files and
  run any command without asking. Nothing stands between agents and your computer in that mode,
  so keep it to folders you can afford to have changed. A new feature starts on whichever
  setting the last one was given.
  The setting can be changed while the agents work, beside the message box or in the brief.
  Claude Code and local models take it up at once. Codex takes it up with the next message
  you send, and a Gemini feature going to or from *Never ask* has its agents started again in
  the same conversation once they have nothing under way. Changing to *Never ask* also allows
  whatever is being asked at that moment.
- **Continue.** A feature whose agents have stopped can be continued: the architect comes back
  with the conversation it had. *Start again* throws that conversation away and begins from the
  brief.
- **MCP servers.** *MCP servers* at the foot of the sidebar is where tools from outside Arbor
  are set up for your agents: an issue tracker, a database, a script of your own. Set one up
  once and Claude Code and Codex agents are both given it. See
  [Tool servers](#tool-servers-mcp).
- **Local models.** *Local models* under *Settings* is where a model running on this
  computer is set up to take small tasks, at no cost to any subscription. See
  [Local models](#local-models).
- **Providers.** The foot of the sidebar shows each CLI, whether it is set up, and how much of
  its subscription limits is used. Click one to check it again, as after logging in.
- **Dictation.** The microphone in the corner of every prompt box. See [Dictation](#dictation).
- **Archive.** Features that are done leave the board after a week and are kept there to look
  back through. See [The archive](#the-archive).
- **Phone.** Use Arbor from your phone while it is on the same Wi-Fi. See
  [From your phone](#from-your-phone).

### Closing, crashing, and picking up again

Nothing a team has done is lost when Arbor closes, whether it was closed, crashed or was killed.

- **Everything comes back.** What each agent does is written to disk the moment it happens.
  Opened again, every feature shows what it showed: the tree of agents, each one's terminal,
  the stage the team was in and the round it was on.
- **Cut off is not the same as stopped.** A team that was in the middle of work when Arbor
  went away is marked *Interrupted*, on its card, in the sidebar and across the top of the
  feature. *Continue* gives the architect its own conversation back and tells it what was cut
  off: which workers were stopped part-way, what each had been asked, and its own last note of
  where things stood. It goes on from there by itself; it does not start over. Agents you
  stopped yourself are not picked up again unasked.
- **Where it stands.** The architect keeps a short note for each feature of what is done and
  what is left, and renews it whenever a stage or a substantial piece of work is finished. It
  is the conversation boiled down to what matters for going on with it. It shows across the
  top of the feature and on its card, it is kept with the board, and it is what the architect
  is handed after an interruption.
- **What shipped.** Whenever the architect pushes commits or opens a pull request, it tells
  Arbor, and the feature keeps a link to each under *Shipped*, with a count on its card. Arbor
  checks commits against the feature's repository first: a commit is linked only once a remote
  branch holds it, at the remote's web address. Links stay when the feature is started again.
- **Nothing runs unseen.** If Arbor dies without stopping its agents, they would carry on with
  nobody watching. The next time it opens it finds them and stops them, so that what is on
  screen is what is true.

Where things are kept, all in the app's data folder beside each other (or beside the file
`--board` names, for the browser server):

| What | Where |
| --- | --- |
| Features, teams, stages, the agent library, workflows, schedules, added accounts, progress notes, shipped links, tool servers, local models | `board.json`, rewritten whole on each change. Only you can read it |
| What your tool servers were given: keys, the values of headers and variables, and sign-ins; and the key of a local model's server, if it wants one | `board.secrets.json`. Only you can read it |
| What every session's agents did | `arbor.db`, an SQLite database: one row per thing that happened. Only you can read it |
| The architect's conversation itself | the CLI's own files; Arbor keeps its id |

The database keeps what a terminal shows, not everything that passed through: text that arrived
a few letters at a time is kept as the whole block, a tool call keeps its one-line summary
rather than the file it wrote, and very long tool output keeps its beginning and its end.
*Start again* and deleting a feature remove its rows.

### Keeping the history small

A session is a story with a great deal of working shown: every file read, every command and
what it printed, every stretch of thinking aloud. That is worth having while the work is fresh
and worth little later. So the history is kept in chapters, and old chapters are folded.

- **Notes are the chapters.** Each time the architect notes where the work stands, the note
  goes into its terminal too, and closes a chapter. Read one after another, the notes are the
  summary of the whole piece of work.
- **Old chapters are folded.** The chapter just closed and the work in hand are kept whole.
  Everything before is reduced to its story: what you said and the architect said, each
  worker's report, who was started and how they ended, the files that were changed (a line
  each), and the notes. What goes is the working: other tool calls with their output,
  permission requests and their answers, reasoning, and what a worker said along the way
  before its report. A line in the architect's terminal says how much was folded.
- **There is a ceiling.** A feature whose architect never notes anything is folded all the
  same once it holds more than about 1.5 MB, leaving the newest 400 KB whole.
- **It costs nothing to pick up from.** None of this is what an agent is given when work is
  continued. The architect gets its own conversation back from its CLI, which does its own
  compaction, plus Arbor's short handover and its last note. The database is for what you see.

Folding happens by itself when a note is made and when Arbor opens. What a session shows on
screen stays whole until then. `cargo run -p arbor-core --example history -- path/to/arbor.db`
prints how much is kept for each feature and what folding would save.

### The archive

A feature that is done does not stay on the board for good. After a week in the done column it
is archived by itself: it leaves the board and the list of sessions, and is kept under *Archive*
in the sidebar. *Archive* on a done feature's page does it at once, and the Archive page has a
button for everything that is done. How long they stay is set there too: any number of days,
counted from the moment the feature was marked done, or not at all. Seven unless you say.

- **What is kept, whole:** the brief, every note the architect made of where the work stood,
  the last thing it said (its report, as a rule), the files its agents changed (a line each),
  and the links to what shipped. These are small and are never cut down.
- **What is kept, shortened:** the conversation, as its story. It is folded the way old
  chapters are (see above), but all of it, the last chapter included: what you said, what the
  architect said, each worker's report and the notes stay; what was run and read along the way
  goes. This cannot be undone, which is why it waits a week.
- **What goes:** the feature's own copy of the project, where all its work is already in the
  project or pushed. One with work that is nowhere else is kept, as it is when a feature is
  marked done.
- **Looking back.** The Archive page lists what was archived by the week it was done in, newest
  first, each with what it came to and what it shipped. The box at the top looks for words in
  titles, briefs, notes, reports and shipped links. A feature opens to everything kept of it.
- **Asking an agent.** Arbor's own tools include `search_archive` (by words, or by how many
  days back) and `read_archived`, so any session can be asked what was done about something
  last month and look it up. `list_features` no longer shows what is archived.
- **Bringing one back.** *Bring back to the board* puts it in the done column again, with what
  is kept of its conversation on screen. Started again from there, its architect gets the
  brief and its last note; the working that was let go is not there to hand it.
- A feature is not archived while its agents are at work or while a schedule still puts
  questions to it. A schedule's own runs are not features and are not archived.

On a board of 73 done features this took the history kept on disk from 16.2 MB to 3.1 MB, and
what the interface loads when it opens from 10.9 MB to 1.0 MB.

One caution if you point a team at Arbor's own source: `npm run tauri dev` rebuilds and restarts
the app whenever its source changes, so a team editing that folder restarts the app it is
running in, over and over. Work survives that now, but it is no way to work. Run the team from a
built copy of the app, or from a second copy of the repository.

### Chat

Not everything is a feature yet. *Chat* in the sidebar is for talking something over with a
model before anything is built: ask about the project, try an idea out, see what the model makes
of it. Pick who to talk with (any provider you are signed in to, or a local model), the model
and how hard it thinks, and say the first thing. The chats you have had are listed beside the
conversation, the one spoken in last first, under when that was: today, yesterday, the last
week, the last month, older. Once there are a few, a box above the list finds a chat by words
in what it is called or how it began. Each is kept until you delete it.

A chat builds nothing. Its model can look around the folder it was started in, and is told to
change nothing there; it gets no copy of the project, no team and none of Arbor's tools, and it
is not on the board. It is listed among the sessions in the sidebar only while it is being
answered, or is waiting for you to allow something; after that it is found under *Chat* again.
A chat answered while you were looking at something else has a dot beside it, and so does
*Chat* in the sidebar, until you open it. A model left with nothing said for ten minutes is
stopped, as it is when you stop it or close Arbor, and saying something more in the chat picks
the conversation up again.

A chat starts on *Ask first*, so its model asks before it runs a command. The picker beside the
message box changes that at any time, as it does for a feature: the model takes the change up
as it runs, and *Never ask* also allows whatever it is asking at that moment.

When the model says something worth building, make a feature of it: *Make a feature of this*
under a reply takes the whole reply, and selecting any part of what was said offers the same
for the selection. Either opens the new feature form with those words as the description and
the chat's folder as its folder, for you to change before it goes on the board.

### The agent library

A worker designed in one feature's team belongs to that feature. An agent you want in feature
after feature goes in the library instead: **Agents**, in the sidebar. *New agent* takes a name,
when to use it, its standing instructions, and what it runs on: a provider, a model and an
effort, or *Whatever the feature runs on*.

- **Using one.** *New feature* lists the library under *From your library*: tick the ones this
  feature's team should have. An agent set to *Give it to every new feature* comes ticked, and
  is also given to a feature an agent adds with Arbor's tools. Afterwards the same list is in
  the feature's **Brief and team**, under the architect, and each agent in use shows in the
  tree: click it for how it runs in this feature.
- **One definition.** A team holds the agent by reference. Each time the feature is started or
  continued, the agent joins the team as the library then has it, so an agent put right once
  is right everywhere from the next start on. Deleting one takes it out of every team.
- **Its own model, anywhere.** In a feature that runs on the agent's provider it is one of the
  architect's own workers, on the agent's model. In a feature that runs on another, it is a
  [worker on another provider](#workers-on-another-provider): Arbor runs it there and the
  architect hands it tasks through Arbor. Either way the architect is told what it is for.
  What the agent runs on is changed in the library, not from a feature's terminal.
- **Architect suggests.** An architect asked to propose its team is told what the library
  holds, and names the agents it wants from it rather than proposing the same worker again.
- **At the end.** An agent set to come *at the end, to wrap the work up* is given a stage of
  its own, *Wrap up*, after the team's last: with stages of your own, after them, and with
  none, as the one thing that is fixed. The feature is not moved to *Review* until it has run
  on the finished work, and where your own last stage is a review, that review is still held
  to as before. Give such an agent a stage by hand and it is used there instead.

An agent that merges approved pull requests, set to a small model and to every feature, at the
end, is the kind of thing this is for. Two things to know about that one: it changes things
outside the folder, so in a feature that asks first it will ask you before each merge; and a
pull request opened by the feature itself has usually not been approved yet when its own
wrap-up runs, so what gets merged is what was approved earlier.

The library has been run for real with a Claude architect: an agent set to Codex handed its
task at the end of a feature, an agent set to Claude run as one of the architect's own workers,
and an architect asked to suggest a team choosing agents from the library. With a Codex or
Gemini architect it is covered by tests with stand-in agents only.

### Goals

A feature usually comes back to you each time its architect stops. Give it a goal and it does
not: each time the architect stops, Arbor looks at the goal first, and while it is not met
sends the architect back to work, with the reason. The feature stays in *In progress* until the
goal is met, and only then moves to *Review*.

Set one in the feature's *Goal* tab, or type it into the message box of a running session:

```
/goal Every test passes and the settings page works on a phone
check: cargo test
rounds: 20
```

It takes over from there: the agents are told at once, or as soon as their turn ends, and it
is the goal for that session from then on. `/goal` alone shows where it stands, and
`/goal clear` takes it away.

How a goal is known to be met:

- With a `check:` line, Arbor runs that command in the feature's folder each time the agents
  stop. The goal is met when the command passes (exits with 0). Otherwise the architect is sent
  back with the end of what it printed. A check may run for 15 minutes. Arbor runs it without
  asking, whatever the feature's permissions, since you typed it; an agent cannot give one.
- Without one, the architect says when the goal is met, with what shows it, through Arbor's
  `goal_status` tool. This is the architect's own word, so say something that can be seen to
  be true.

The agents stop before the goal is met when:

- They have been sent back as often as `rounds:` allows: 10 times unless you say otherwise, 100
  at most. The feature then moves to *Review* and says so.
- The architect says it cannot go on without you, with what it needs. Your answer sets it to
  work on the goal again.
- You interrupt or stop them, they are waiting for you to approve something, or their turn
  ended in an error such as a limit reached. Interrupting while a check runs calls the check
  off.

Saying anything to a feature whose goal was given up on starts the rounds afresh, and so does
starting the feature again. A goal that is met stays met until you set another. An agent that
adds a feature with `add_feature` can give it a goal, in words only. Goals are for features:
a chat or a schedule's run has none.

This has been run against the real Claude CLI for a goal with a check that was met on the
first round, set both ways. Being sent back, the limit, and a goal without a check have been
run with stand-in agents only, in the tests.

### Workflows

A team designed for one feature belongs to that feature. A way of laying work out that you want
followed again and again goes under **Workflows**, in the sidebar: a team and the order it
works in, kept under a name. *New workflow* opens the same designer a feature's *Brief and
team* has, starting from the starter team: workers, each with its model and instructions; the
stages they work in; where a stage sends the work back to; agents from your
[library](#the-agent-library). It takes a name and a line saying what kind of work it is for.
A team that worked well on a feature can be kept too: *Save this team as a workflow*, under
that feature's *Brief and team*.

- **Picking one.** *New feature* has a fourth choice of team, *A workflow*. Pick one by name
  and the feature starts out with that workflow's team, shown under it for you to change the
  models. The feature has a copy: changing its team afterwards does not change the workflow,
  and changing the workflow does not reach features already made.
- **Letting the architect choose.** The same choice starts on *Let the architect choose*. When
  the feature is started, its architect is first asked, where it can change nothing, which of
  your workflows fits what you wrote; it reads each one's name, what it is for, and its order
  of work. The card says *Architect is choosing a workflow* meanwhile, which takes some
  seconds. Then the feature starts with the team of the one it chose, and the first line in
  its terminal says which and why. If it judges that none fits, such as a one-line fix when
  every workflow is a full build and review, it says so and decides for itself what help to
  bring in, as under *Architect decides*. *Cancel* on the feature calls the choosing off.
- **On another provider.** A workflow's model names belong to the CLI it was designed on. In
  a feature on another, its workers start on the architect's model, for you to choose theirs;
  a worker set to run on a provider of its own keeps its model everywhere.
- **From an agent.** `add_feature` takes a `workflow`: a workflow's name, or `choose` to leave
  it to the new feature's architect.
- Deleting a workflow leaves the features laid out by it as they are.

Both ways have been run for real with a Claude architect: asked to choose between a build and
review workflow and a documentation one, it took the documentation one for a change to a
README and none for a two-line function, each time saying why. With a Codex or Gemini
architect it is covered by tests with stand-in agents only.

### A copy of the project for each feature

Two features started in one folder would edit the same files at once. So Arbor gives every
feature a git worktree beside the project instead, in `<project>-arbor/`, on a branch named
`arbor/<number>-<title>` cut from where the project stands. There is nothing to switch on. The
whole team works there, the architect and every worker it brings in, and is told to commit
there. The project's own folder is not touched.

- **Changes** shows the copy's work, and has **Merge into project**: what is committed on the
  feature's branch is merged into whatever branch the project has checked out. A merge that does
  not go through cleanly is undone and the project left as it was.
- When the feature is marked done or deleted, Arbor removes the copy and its branch, build
  output and all, but only if nothing would be lost: no changes left uncommitted, and nothing
  on the branch that the project is without. Otherwise the copy is kept and Arbor says where it
  is and why. **Remove copy** deletes it regardless, after asking.
- The copy starts from the project's last commit. Changes not committed there are not in it, and
  neither is anything git ignores: installed packages, build output, `.env` files. The agents
  have to make those again, so a first build in a copy is a slow one.
- Once a copy is removed, the conversation that was had in it cannot be continued; the feature
  can be started again, which makes a new copy.
- The folder has to be in a git repository. Where it is not, the agents work in the folder
  itself.
- A feature that was already under way in the folder itself before every feature was given a
  copy stays there.

Arbor also watches the room left on the disk it keeps its work on, and says so across the top
of the window when less than 2 GB is left: agents, and Arbor's own history, fail in odd ways on
a full disk.

### Workers on another provider

A team runs on one provider, and its workers are normally that provider's own sub-agents. Any
worker can instead be set to run on another provider you are signed in to: open the feature's
**Brief and team**, pick the worker, and change **Runs on**. A Claude architect can have a Codex
reviewer for a second opinion, or a Gemini worker for the cheap, plain jobs.

Arbor runs such a worker as an agent of its own, on that provider's account and limits, in the
feature's folder and under the feature's permissions. The architect hands it a task through one
of Arbor's tools and gets its report back as the result, marked as another agent's word. The
worker shows in the tree like any other, with its provider beside its model, and its approvals
come to you the same way.

An architect that was given no team (**Architect decides**) brings such a worker in by itself.
It is told what there is besides itself and that the point of help is to spend less: a local
model for chores, a helper of its own CLI on a cheaper model, and a worker on each other
provider that is ready, with that provider's models. It names the provider, and a model unless
the usual one will do, when it hands the task over. So a Claude architect working alone can ask
Codex to review what it wrote. An architect with a team uses the workers you gave it.

Such an architect can also lay the rest of the work out for itself, in the middle of the
conversation. It looks first, only far enough to judge the size of the work, and then finishes
it alone (the usual choice), hands a piece to a helper, or, when the work is large and a wrong
result would be costly, sets its own feature a team with stages: one of your workflows by name,
or workers and stages of its own, on cheaper models than its own, for what is still to do. A
notice in its terminal says that it did and why. Its agents are started again as that team once
none of them is in the middle of anything, in the same conversation and the same terminal, and
from there the feature is one with stages like any other: they show in the tree, the review has
to see the final work before the card moves to *Review*, and going back is limited. What it had
found out by then goes to every worker with its instructions. The layout is that feature's
alone, and nothing is added to your workflows. One that cannot be used is refused with the
reason and the architect carries on alone. A feature you gave a team or a workflow is never
changed this way.

What to know before leaning on it:

- The worker starts fresh for every task. It knows only what the architect writes in the task.
- At most four run at once for one feature, and a task is given up after 45 minutes.
- With no model picked, the worker runs on the model its provider lists as the default.
- Tool servers you added in Arbor are not yet passed to these workers.
- "Runs on" is set in the feature's team, not in the New feature dialog: add the feature to the
  backlog, set the worker, then start it.
- A Gemini worker's own steps are not shown, only its report, as with Gemini anywhere.

### Sessions asking each other

Every architect can see the other features that have a conversation and put a question to any of
them, for something only that session knows: an interface it designed, why it chose something,
what it has finished. It does this by itself when its work calls for it. The two need not run on
the same CLI: a Claude session can ask a Codex one, and the other way round. A Gemini session
can ask the others, but cannot be asked yet: Antigravity has no way to copy a conversation.

The question is answered by a read-only copy of the other session's conversation. The copy knows
everything that session knows so far, including a turn still in progress, and can read files but
change nothing. The session being asked is not interrupted and does not learn that it was asked.
Both terminals show the exchange: the asker's as an *Ask session* step with the answer, the
other's as an *Asked by …* block.

An answer is another agent's output, and the asker is told to check it before relying on it. A
copy made to answer a question cannot ask questions itself, so questions never chain or loop.
Each answer reads the other session's whole conversation, which counts against your usage like
any other work.

### Tool servers (MCP)

Agents can be given tools beyond their CLI's own, from servers that speak MCP, the Model
Context Protocol. Each CLI has its own place and its own format for setting these up. In Arbor
a server is set up once, under *MCP servers* at the foot of the sidebar, and the agents of
every feature are given it, whichever of Claude Code, Codex and Gemini runs them, or a
[local model](#local-models).

- **Two kinds.** A server is either at a web address, such as Linear's
  `https://mcp.linear.app/mcp`, with the API key it wants or a sign-in in your browser, and
  any other headers, or a command
  that runs on this computer, such as `npx -y @modelcontextprotocol/server-filesystem ~/notes`,
  with the environment variables it reads. One you wrote yourself is set up the same way. The
  command is written as in a terminal: quotes group words and `~` is your home folder, but
  nothing else is filled in and no shell runs it.
- **Signing in instead of a key.** Some servers have no key to give, such as Notion's
  `https://mcp.notion.com/mcp`: you sign in on the service's own page and allow Arbor in.
  Choose *Sign in in your browser* for such a server. When you save it your browser opens the
  page and Arbor waits for you there; *Sign in* on the server does the same later, and *Sign
  out* forgets the sign-in. You sign in once, for the agents of every CLI.
  - Most services let an app introduce itself, and need nothing more than that.
  - A few want each app registered with them by hand, as Slack's `https://mcp.slack.com/mcp`
    does. Create an app in the service's settings, give it the redirect address
    `http://localhost:PORT/callback` with a port you choose, and enter the client ID it gives
    you, its secret if it has one, and that port under *The service gave me a client ID*. What
    to ask to be allowed (scopes) can be narrowed there too, for an app that is allowed less
    than the server suggests.
  - A sign-in runs out, often within the hour, and agents work for longer. So no CLI is handed
    it: each is given an address on this computer instead, and Arbor passes what arrives there
    on to the server with the sign-in of the moment, renewing it when it has to. If the service
    stops taking the sign-in altogether, Arbor says so, the agents are told to ask you, and
    signing in again puts it right, for agents already at work too.
- **Tried by each CLI.** When a server is saved, and whenever you ask, Claude Code and Codex
  are each started with it and say whether they reached it and which tools it offers. No agent
  is started and no model is asked anything, so it costs none of your subscription. You know a
  server works in both before a feature depends on it. Antigravity has no way to say how it
  got on with a server short of starting an agent, so Gemini is not among those that try: the
  server says that Gemini agents are given it, and that how they get on shows when one uses it.
- **Asking first.** Unless *Let agents use its tools without asking* is ticked, an agent asks
  before using a tool that changes something, and a tool the server marks as only reading goes
  ahead. It works the same on Claude Code and Codex. Antigravity does not say which tools only
  read, so a Gemini agent asks before every tool of such a server. A feature set to *Never
  ask* is not asked either way.
- **When it takes effect.** Agents are given a server, or a change to one, the next time they
  are started or continued. One switched off is kept, and no agent is given it. One a CLI
  cannot reach, or one whose key is no longer on this computer, is said in the agent's
  terminal, and the agents go on without it.
- **What Arbor keeps.** Every agent has to present a server's key, so Arbor keeps what you
  enter: in a file beside the board that only you can read. The interface is never sent a
  value back, which is why changing a server shows *Saved* where a key is. A CLI is handed the
  values only when it starts an agent: Codex and Antigravity over their input, and Claude Code
  in a file only you can read, which is removed when the agent stops. They are never on a command line, where
  other users of the computer could read them, nor in the environment of the commands agents
  run and the servers they start. There is one exception: an address, a command or a
  variable's value with `${` in it reaches Claude Code through its environment, because
  written in the file Claude Code would take it for a reference to a variable and change it. A
  header's value it changes either way, so a key with `${` in it is not accepted at all.
  A sign-in is kept in the same file and handed to no CLI at all: see above.
- **Local models.** A local model has no CLI to reach a server, so Arbor reaches it on the
  model's behalf: a local worker, a local lead, and an agent a schedule runs on a local model
  are all given the same servers, and the model sees each tool as `mcp__server__tool`. Asking
  first works as above: a server not marked to be used without asking is asked about first,
  unless the tool only reads. A small model has little room, so when the servers' tools would
  take up more than a little of it the model is not shown them all: it is told which servers
  there are, looks up the tools it needs in a few words, and is shown how to call those. A
  server that cannot be reached is said in the terminal, and the model goes on without it.
- **Tools looked up, not loaded.** Antigravity hands a model no more than about 110 tools from
  all its servers together and leaves the rest out, whichever they are, so one server with
  hundreds of tools used to cost an agent Arbor's own: the ones it keeps its notes with. Codex
  takes them all, and pays for each in every turn. So the agents of those two reach your
  servers through Arbor, and none of a server's tools is loaded until it is wanted: the
  server offers `find_tools`, which looks its tools up in a few words and says what each
  takes, and `call_tool`, which calls one by name, with `call_read_only_tool` for the ones
  that only read, so that those need not be asked about. A server with three tools or fewer
  is given as it is, since nothing would be saved. Arbor's own tools are always given whole.
  Claude Code looks its tools up itself, and is given your servers as they are.
- **Who is not given them.** A copy of a session made to answer another session's question is
  to change nothing anywhere, so it gets Arbor's own tools and no others.
- **Not yet.** Signing in to a server from a browser on another computer than the one Arbor
  runs on: the browser has to come back to Arbor on the same machine.

Servers set up in a CLI itself are still used by that CLI's agents, as before.

### Arbor as a tool server itself

Arbor is an MCP server too, and its board is what it serves. Every agent it starts is given
these tools, with nothing to set up, and uses them without asking:

| Tool | What it does |
| --- | --- |
| `list_features`, `get_feature` | Read the board: each feature's column, what its agents are doing, its folder, its ticket, where its work stands, what it shipped. |
| `add_feature` | Put a feature on the board, in the backlog, or started straight away when asked to. It can name the [workflow](#workflows) the feature follows, and agents from the library for its team. |
| `update_feature` | Change a feature's title, description or ticket. |
| `move_feature` | Move a feature between columns, as dragging does: out of the backlog starts its agents, to done or back to the backlog stops them. |
| `message_feature` | Say something to another feature's architect, in its own conversation. |
| `list_sessions`, `ask_session` | Ask another session a question: see above. |
| `lay_out_work` | For an architect that was given no team only: set its own feature a team with stages, by one of your workflows or of its own design, and go on as that team in the same conversation. |
| `note_progress`, `note_shipped` | Keep the feature's own note of where its work stands, and links to what it shipped. |
| `goal_status` | Say that the feature's [goal](#goals) is met, with what shows it, or that it cannot be gone on with without you. |
| `list_models` | What agents can run on here: each provider, whether it is ready, its models and the effort levels each takes. And the [local models](#local-models) you set up: what each is called, how much it can be trusted with, what you said it is for, and whether it is ready. |
| `list_agents`, `add_agent`, `update_agent`, `remove_agent` | The library of agents: design one (what it is for, its instructions, the provider, model and effort it runs on, or the local model, whether it wraps the work up or joins every feature), change it, or take it out. |
| `list_workflows`, `add_workflow`, `update_workflow`, `remove_workflow` | Workflows: lay one out (its own workers, the library agents it uses, its stages and which stage sends the work back to which, how many times), change it, or forget it. |
| `list_schedules`, `get_schedule` | What is done on a timer, how the last run went, and in full what a scheduled agent reported and did. |
| `add_schedule`, `update_schedule`, `remove_schedule`, `run_schedule` | Put a workflow's whole team, or one agent from the library, on a timer with a task, a folder and what it may do without asking, or have a feature's session asked a question on one; change its timing or task, switch it off or on, delete it, or run it now. |

So a feature can be asked, in plain words, to work the board: "split this into three features
and start the first", or "tell the checkout feature the endpoint moved". And to set Arbor up as
you would by hand: "make me an agent that reviews migrations, on the cheapest model that
thinks hard", "lay out a workflow of build, review and ship with that agent as the reviewer,
and add this ticket as a feature that follows it", or "have the merger run every weekday at
nine in this project and tell me tomorrow what it reported".

A model laying a workflow out this way sees your local models too, so it can plan around them:
leave the test runs and commits to one rather than spend a paid worker on them. It can set an
agent of the library, or a worker of a workflow, to run on one: `"provider": "local"` (for a
worker, `"runs_on"`) with the local model's name as `"model"`. See
[Local models](#local-models).

- **Tickets.** A feature can carry the ticket it is for in a tracker such as Linear, by the
  ticket's web address. It shows on the card and at the top of the feature, and can be typed
  under *Brief and team*. With Linear set up under *MCP servers*, an agent has both sides: ask
  one to "bring my open Linear tickets in as features", or to "comment on each feature's
  ticket with what it shipped". Arbor refuses a second feature for the same ticket, so asking
  twice does not fill the board with copies.
- **What an agent may not do.** Move or message its own feature; delete a feature; give a
  feature it adds wider permissions than its own, since a new feature runs on the same
  provider with the same permissions as the one that added it. A copy made to answer a
  question can read the board, the library, the workflows and the schedules, and change
  nothing.
- **Schedules an agent makes.** A scheduled agent works with nobody there to ask, so what it
  may do without asking is part of the schedule. Left unsaid, that is what its maker may do
  itself. A schedule that asks for more is still made, but switched off: you are told, it
  shows under *Schedules* with what it would be allowed, and it runs only once you switch it
  on. Its maker cannot switch it on, run it, or change its task. The same holds for any
  schedule that may do more than the agent calling: it can still change the agent or the
  workflow such a schedule runs, but when it changes what that agent is told or runs on, or
  the team the workflow lays out, the schedule is switched off and you are told, and it runs
  again only once you switch it on. A program
  outside Arbor counts as *Ask first*, the least an agent is
  started with. A schedule made this way says who set it up, on its row and to whoever it
  speaks to: its agent, or the session it asks, is told the words are that agent's and not
  yours.
- **Other programs.** Under *MCP servers*, *Arbor itself, for other programs* offers the same
  board, library, workflows and schedules to a program that is not one of Arbor's agents,
  such as Claude Code in a terminal: an address and a key to copy into it, both of which stay
  the same from then on. It is off until you switch it on, is reached from this computer
  only, and the key can be replaced at any time. A program with the key can start agents, so
  give it only to one you would let do that. It works while Arbor is open.

### Local models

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
- **Or a worker of its own.** An agent in the [library](#the-agent-library), or a worker of a
  team or a workflow, can be set to run on a local model: choose *A local model* under *Runs
  on*, and which. It is then a worker like the rest, with a name, its own standing
  instructions and a place in the team's stages, that costs nothing: a tester that always
  runs the tests the way you say, a committer that writes commit messages your way. The
  architect hands it tasks through Arbor, as it does a
  [worker on another provider](#workers-on-another-provider), and Arbor runs the model. A
  [schedule](#schedules) can run such an agent on a timer. It is as capable as its model and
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
- **Tool servers.** The [tool servers](#tool-servers-mcp) you set up are given to local models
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
  *How hard it thinks*. Left alone, a small one may think for minutes over a commit.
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

### Schedules

*Schedules* in the sidebar does things on a timer. A schedule does one of three things: gives a
task to a [workflow](#workflows)'s whole team, gives one to a single agent from your
[library](#the-agent-library), or puts a question to a feature's session. They stack: a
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

### Images and files

A prompt can carry images and any other file: a screenshot of what is wrong, a drawing of what
is wanted, a log, a spreadsheet, a PDF. The box a feature is described in (when it is made, and
in its brief afterwards), the box a new chat is started in and the message box each take them
three ways: the button beside the microphone, pasting one into the text, or dropping a file onto
the box. They show above the text, small, each with a cross to take it out again, and up to
twelve go with one prompt, images and files together. One with no words is still a message.

The architect is shown the images themselves, along with the words: Claude Code and Gemini are
handed them inside the message, Codex is pointed at the files. Any other file is not shown: the
architect is told where it is kept, beside the name it had, and reads it from there as it would
any file. A feature's images and files go with its description when it starts. Workers are not
shown what the architect is shown, so the architect is told where each image is as a file too,
and can point a worker at one, or at any of the files. An agent reading one of them is never
asked about, whatever the feature lets its agents do, since the person handed it over; anything
else it does there is asked about as ever. In the architect's terminal they sit under what was
said with them; press an image to see it in full.

A file that has pictures in it is not left as words alone. When a PDF is attached, Arbor draws
each of its pages as an image, itself, with nothing else needed on the machine; from a Word,
PowerPoint, Excel, OpenDocument, Keynote, Pages, Numbers or EPUB file it takes out the pictures
placed in it (the pages of those are not drawn). These are kept beside the file, up to forty
for each, and the architect is shown them with the message as it is any image, up to twenty
images in one message with the ones sent as images; it is told where every one is kept, the
ones it was not shown included, to look at and to point a worker at. So a PDF of designs is
seen as designs by Claude Code, Codex and Gemini alike, not read as a file with no words in
it. A file whose pictures cannot be made, such as a PDF that needs a password, is still handed
over as the file it is.

Whether something is an image goes by what is in it, not by what it is called. PNG, JPEG, GIF
and WebP are taken as they are. Anything else the window can draw is redrawn as a PNG, and one
larger than providers take (over about 2,400 pixels on its longer side, or 4.5 MB) is made
smaller first. Any other file is kept as it is, up to 10 MB, under the ending its name had; one
whose name only claims it is an image is kept as a plain file. Both are kept in a folder called
`images` beside the board, readable by you alone, each once however often it is used, and one
that no feature and no conversation refers to any more is deleted the next time Arbor starts.
Nothing but the provider you send it to ever receives one.

### Dictation

Wherever a prompt is typed (a feature's description and brief, the message box, a worker's
instructions, a schedule's question) there is a microphone in the corner of the box. Press it
and talk. Press it again and what you said is written where the caret was. Ctrl+Shift+D (⌘⇧D on
a Mac) does the same from the keyboard, and Esc throws a recording away. Nothing is sent to an
agent until you send it, so you can read it over and fix a word first.

While you talk, the words made out so far appear in a dashed box under the field (above it, for
the message box). They are a quick first reading, made again every second or two, and they
change as more is said: a sentence you are halfway through is often finished off wrongly until
the rest of it arrives. They are there to show that you are being heard, and are never put in
the field. When you press the microphone again the whole recording is read once more, with
care, and that reading is the text you get.

Your speech is turned into text on your own computer, by OpenAI's Whisper model run by
whisper.cpp. No sound and no text leaves the machine, and there is no account, key or charge.
The first time you press a microphone, Arbor offers to download the model: 190 MB, from the
whisper.cpp project's files on Hugging Face, checked against a known fingerprint before it is
used. Recording starts by itself when it has arrived.

*Dictation* at the foot of the sidebar opens the settings: which microphone to use, and which
of two models. *Accurate* is the default. *Fast* is a third of the size and quicker, and gets
technical words wrong noticeably more often; it is there for computers the accurate one is too
slow on. Both understand English only. For another language, get a multilingual model in
whisper.cpp's format and point `ARBOR_SPEECH_MODEL` at it.

Worth knowing:

- **Wait for the button to turn red before you talk.** Opening a microphone takes a moment, and
  what is said before then is not recorded.
- The names of your features and workers are given to the model as words to expect, so they
  come out spelled your way. A file or function name it has never seen, it can only guess at.
- A sentence takes a few seconds to write out. The model runs on the processor, and its threads
  are badly slowed by having to share cores, so Arbor looks at how busy the computer is and
  gives it only as many threads as there are idle cores. While agents are running a build it is
  slower, but not the ten times slower it would otherwise be.
- The words shown while you talk are held to the same rule and to four threads at most, and
  the computer is left alone for a third of the time between readings. Those readings stop
  before the careful one begins, so the two never compete. Whenever you pause for a second and
  a half, the words before the pause are settled and only what follows is read again; if you
  talk on without pausing, the same is done every ten seconds at the nearest thing to a pause.
  That keeps a long dictation from falling behind.
- A recording stops by itself after ten minutes.
- Served to a browser by `arbor-server`, it is the microphone of the machine running the server
  that records, which is the machine the browser is on.
- On macOS the system asks once whether Arbor may use the microphone.

### From your phone

Arbor can be used from a phone's browser while the phone is on the same Wi-Fi as the computer.
Nothing is installed on the phone and nothing goes over the internet: the app on the computer
serves its own interface to the network it is on, and the phone opens it.

*Phone* at the foot of the sidebar switches it on (it is off until you do) and shows a code.
Point the phone's camera at the code and open the link. The page is the same Arbor, laid out one
column wide: the sidebar is behind the menu button, the board's columns are swiped between,
holding a card picks it up to move it, and dialogs fill the screen. Add the page to the home
screen to keep it like an app. The computer has to stay on with Arbor open; a phone that was
asleep connects again by itself.

- **More than one computer.** Each computer with *Phone* switched on tells the network its name.
  The phone's menu lists them under *Computers*, and tapping one goes to it. Scan each
  computer's code once; the phone keeps them apart from then on. A computer whose code this
  phone has not scanned says so when you go to it.
- **Who gets in.** The link in the code carries a token, and whoever has it can run agents on
  the computer, so show the code to nobody. Arbor answers only devices with an address on the
  same private network, and only its own page opened at the computer's address: a website open
  on the phone cannot reach it, with or without the token. *Make a new code* cuts off every
  phone until it scans the new one. The token is kept in `phone.json` beside the board, readable
  only by you.
- **What it does not protect against.** The connection is not encrypted, so someone already on
  your Wi-Fi who records its traffic can read the token. Keep it to a network you trust, and
  switch it off on one you share with strangers.
- **Dictation** is not offered on the phone: it records at the computer. The phone keyboard's
  own dictation works in every box.
- **If the phone cannot open the link:** check both are on the same Wi-Fi (not a guest
  network, which keeps devices apart), and that the computer's firewall lets port 7717 in. A
  VPN on the computer is fine: Arbor gives the address of the home network, not the VPN's. If
  the computer's address changes, scan the code again.
- A development build (`npm run tauri dev`) serves the phone what its dev server makes.

## How your subscriptions are used

Arbor never handles the credentials of your subscriptions. It starts each CLI in the mode meant
for other programs to drive, and the CLI uses the login it already has. The one thing it does
keep is what you give a [tool server](#tool-servers-mcp) to present.

**Claude Code** is run headless (`claude --print` with its JSON protocol). One thing would
silently change who pays: with `ANTHROPIC_API_KEY` set in the environment, headless Claude Code
bills that API account instead. Arbor hides that variable from the agents it starts. If a session
reports that it is using an API key anyway, the feature's header says so in red.

**Codex** is run as `codex app-server`, the interface OpenAI's own editor extensions use. Before
any work is asked for, Arbor asks it how it is logged in. Not logged in, it says so and offers
to sign in. Logged in with an API key rather than a ChatGPT account, it refuses to start,
since that would be billed per token. `arbor-server --allow-api-key` lifts both safeguards.

**Gemini** is run as `agy acp`, the Agent Client Protocol that editors use to put their own
window on Antigravity. Google's terms for Antigravity allow exactly this, running the unmodified
CLI behind another interface on your own plan, and forbid taking its sign-in out to use
anywhere else, which Arbor never does. Antigravity can also be set up to bill a Gemini API key
or Google Cloud per token; Arbor hides `GEMINI_API_KEY` and `AGY_ADC_AUTH` from it so that only
the Google sign-in is left. `--allow-api-key` lifts that too. Which models you are offered is
what `agy models` lists for your plan: Gemini 4 Neon needs Google AI Pro or Ultra.

### What differs between them

They are different programs, and some of that shows:

- **Permissions.** Claude Code asks about each action. Codex confines its agents to a sandbox
  and asks before they step outside it. So *Ask first* on Codex means agents read freely and ask
  before changing anything, and the second setting lets them edit and run commands inside the
  folder without asking, while still asking before they reach outside it or onto the network.
  *Never ask* turns Codex's sandbox off as well as its questions.
- **Workers.** On Claude Code, workers are defined ahead of time with their model and
  instructions. Codex has no such thing: a sub-agent is whatever the agent starting it says. So
  on Codex the architect is told each worker's model and instructions and asked to pass them on,
  and to name each task after its worker, which is how a sub-agent is matched to its role in the
  tree. What a Codex worker was asked is not reported, so its terminal starts with its own work.
  Antigravity's kinds of sub-agent are files in your project, which Arbor does not write. So on
  Gemini the architect is likewise told each worker's instructions and asked to pass them on to
  a sub-agent of its own kind. Such a worker runs on the architect's model, whatever model its
  role names. It has a place of its own in the tree and counts towards the stage it belongs to.
  Antigravity itself reports only that such a worker was started: the worker then works by
  itself and writes back to the architect when it is done. What it does in between, the model
  it runs on, its report and when it finished are read from the notes Antigravity keeps of every
  conversation, under `~/.gemini/antigravity-cli`. Should those not be found, the worker shows
  as at work until the architect's turn ends. What a worker needs your leave for is asked in the
  architect's terminal.
- **Messages mid-turn.** Codex and Gemini take a message into the turn under way. Claude Code
  holds it until the turn ends.
- **Stopping a turn.** Codex leaves a stopped turn's command running and its sub-agents working.
  Arbor stops the sub-agents too and ends the commands they were in the middle of. Something an
  agent had deliberately left running from an earlier turn is not touched; *Stop agents* ends
  everything.
- **Cost.** Claude Code reports what a session would have cost at API prices; Codex does not,
  and Gemini only when Antigravity says.
- **Usage.** Antigravity does not report how much of a plan's allowance is left to a program
  driving it, so the sidebar shows none for Gemini.
- **Arbor's tools on Gemini.** Antigravity asks before calling a tool server's tools. Arbor
  answers for its own, which it knows by the name Antigravity gives the tool; otherwise you
  are asked.
- **Tool servers you set up.** Codex is told of them over its input when a conversation is
  opened, and asks by itself before a tool the server does not mark as only reading. Claude
  Code reads them from a file, and asks about every tool of a server; Arbor answers for the
  ones marked as only reading, so that you are asked about the same tools on both.
  Antigravity is told of them over its input when a session is opened, and asks about every
  tool of a server without saying which only read; Arbor answers for the servers you said need
  no asking, and you are asked about the rest.

Workers are sub-agents of the architect's own CLI, unless one is set to
[run on another provider](#workers-on-another-provider). A [local model](#local-models) is
neither, whether it is handed a chore or is a worker of the team: Arbor runs it itself, for a
team of any CLI.

### Arbor's own tools

So that agents can work the board, ask other sessions questions, and hand small tasks to a
local model, Arbor serves its tools to its own agents on a port on this machine. The port
accepts connections from this machine only, each agent gets a token of its own that stops
working when the agent goes, and requests from web pages are refused. The tools offered to
other programs, when you switch that on, are on a second port with a key of their own, under
the same rules.

## How much of this has been tried

The Claude side has been run against the real CLI with a real subscription.

The Codex side has been run against the real Codex CLI (0.172), but with a stand-in model behind
it rather than a ChatGPT login, since none was available where this was written. That covers
everything between Arbor and the CLI: starting, resuming and copying conversations, commands,
edits, approvals, sub-agents on other models, interrupts, Arbor's tools, and both directions of
sessions asking each other. It does not cover two things, which are the first to check with a
real login: that a logged-in account is reported the way the protocol's own description says,
and how well a real model follows the instructions about leading its team.

A feature's own copy has been run for real once, through the interface: a Claude architect
fixing and committing in its copy, the merge into the project, and the copy being removed when
the feature was marked done. A merge that conflicts, a copy kept for unmerged work, and the
low-disk warning are covered by tests only; the warning has not been seen on a disk that was
actually full.

Workers on another provider have been run for real one way round: a Claude architect handing a
review to a Codex worker on a ChatGPT account, through the interface, including the worker
failing on a model its account could not use. A Claude architect with no team has also been
run for real bringing in a Codex reviewer of its own accord. A Gemini worker, a Codex or Gemini architect
handing work out, and such a worker asking for approval are covered by tests with stand-in
agents only.

Images in a prompt have been run for real on all three, through the interface in a browser: a
Claude architect (Haiku), a Codex one on a ChatGPT account and a Gemini one each read the text
out of an image sent with a feature's description, and the Claude one out of one sent with a
later message. Dropping a file onto the box has only been tried in a browser, not in the
desktop window, where pasting and the button were not tried either. Files other than images
have so far been tried only in Arbor's own tests, against a pretend agent. The pages drawn of
a PDF were looked at beside the PDF itself for one made by Chrome, with text, pictures,
gradients and shadows on it, and Claude (Haiku) said what was on them when handed them as Arbor
hands them over; the rest of the way there has been run only in those tests.

The Gemini side has been run against the real Antigravity CLI (1.5.21) only as far as it goes
with nobody signed in, since no Google sign-in was available where this was written: starting
it, the handshake, being told nobody is signed in, and the start of its sign-in. Everything
after a sign-in (opening a session, choosing a model and effort, a turn's output, approvals,
stopping) is written from the protocol's specification and from what the CLI itself says it
supports, and tested against a stand-in. The first things to check with a real sign-in: that
`agy models` is read correctly, that Gemini 4 Neon is chosen when asked for, and what a turn
looks like (`drive -- gemini --wire-log DIR "…"` below keeps the CLI's raw output).

Tool servers have also been run against the real Antigravity CLI (1.5.23), with a Google
sign-in and the same two stand-in servers, through `drive` rather than the interface: a Gemini
agent calling a tool of each, one of a server marked as needing no asking going ahead, and one
of a server not so marked being asked about and refused.

Tool servers have been run against the real Claude Code (2.1.322) and Codex (0.173.0) CLIs on
Linux, with real subscriptions and two stand-in servers, one run as a command and one at a web
address on the same machine. Through the browser interface: setting each up, both CLIs trying
them, a feature on each CLI calling their tools, a tool that only reads going ahead and one
that writes being asked about, a server marked as needing no asking, a stopped Codex session
continued with its servers, and a server changed, switched off and removed. What each agent's
process was started with was read back, to see that nothing a server was given is on its
command line or in its environment. Outside the interface: a Claude Code worker using a
server its architect was given, read and write alike, through Arbor's adapter from the command
line; and a Codex sub-agent doing the same, with Codex driven by hand. Not tried: a real
service such as Linear, for want of a key; the desktop window as against the browser; macOS.

Local models have been run on Linux against a real Ollama (0.22.1), on a computer with no
graphics card, with two small models: Qwen 3 at 4 billion parameters and Qwen 2.5 at 3 billion.
Through the browser interface: Arbor finding the server and what it has, a cloud model marked
as not local, a model added with one click and tried (it used the tool, at 11 tokens a second,
and the warning about Ollama's 4,096 tokens of room came up). From the command line, with real
tool calls: a commit made, a test run with its two failures named, and a task whose every
question was refused, which then ran nothing. In features with a real Claude Code architect:
the architect handing a test run to the local model without being asked to, the worker showing
in the tree with a terminal of its own, a report that began "Needs more:" taken back by the
architect, and a commit the model said it had made and had not, which the architect caught
from Arbor's record and put right. What it showed of models that small: the 4B one thought for
seven minutes over its first answer, which is what the limit on one answer is for; the 3B one,
in 4,096 tokens of room, finished one task in four, and that one with an edit nobody asked for;
given 16,000 tokens it ran the tests and named both failures correctly in half a minute. Not
tried: Inkling 2 Mini or any model near its size, a graphics card, any runtime but Ollama (the
others are found and spoken to in the same way, and tested against a stand-in), a server that
wants a key, Codex or Gemini as the architect that hands over, the desktop window, macOS.

Dictation has been run end to end on Linux, in the browser interface and in the desktop window,
with a virtual microphone and synthesised speech: the download, recording through PulseAudio,
the words arriving at the caret, the keyboard shortcut, throwing a recording away, and a spoken
message being answered by an agent. The accurate model wrote out all four test sentences without
a mistake, in about three and a half seconds each on four slow cores; the fast one got a word
wrong in three of the four. It has not been tried with a real microphone or a human voice. Nor
on macOS, where the microphone permission and the choice of which processor cores to use are
written from documentation and not from experience.

The words shown while talking have been run with the accurate model on synthesised speech
played at the speed it was spoken, in recordings of 4 to 37 seconds, with and without pauses:
the first words came after about a second and a half, a new reading every one to two and a half
seconds after that (four threads of a twelve-core desktop that was also compiling), and every
sentence was accounted for. Now and then a reading of the first second or two after a pause
repeats words from before the pause, and is put right by the next one. Stopping them took under
a quarter of a second. How they look was checked in a browser with made-up words. Not tried: a
real microphone and a human voice, the fast model, a slow computer, and the desktop window
while it is actually recording.

Arbor on a phone has been run on Linux with a browser at a phone's size standing in for the
phone, reaching the desktop app at the computer's address on the network: the code and the
switch in the app's own window, a feature created, started on Haiku and answered from the
"phone", a second copy of Arbor found and switched to and back, a wrong token, another
website and a name pointed at the computer all refused, and the address chosen rightly with a
VPN up. Not tried: a real phone (iOS or Android) over real Wi-Fi, a touch screen's dragging of
cards, a firewall, two separate computers, and macOS.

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

### Settings for unusual setups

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

To see what Arbor makes of a local model without starting a feature, `cargo run -p arbor-core
--example local` lists the model servers it finds on this computer; with `--url ADDRESS --model
NAME --try` it says whether that model uses tools and how fast it is; and with a task in
quotes it hands the model the task and prints everything the worker does (`--cwd DIR`,
`--mode bypass`).

To see what an adapter makes of a CLI, `cargo run -p arbor-core --example drive -- codex "List
the files"` prints every event of one turn; `--wire-log DIR` keeps the CLI's raw output.
`--servers FILE` gives the agent tool servers, and with `--check-servers` the CLI only tries
them and says what it found.
