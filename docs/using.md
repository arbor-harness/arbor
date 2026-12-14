[← Back to the README](../README.md)

# Using Arbor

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
  [workflows](workflows.md) (picked by you, or by the architect when the feature starts), or one the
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
  you send. Gemini takes it up at once too, except that a feature leaving *Never ask* has its
  agents started again in the same conversation once they have nothing under way. Changing to *Never ask* also allows
  whatever is being asked at that moment.
- **Continue.** A feature whose agents have stopped can be continued: the architect comes back
  with the conversation it had. *Start again* throws that conversation away and begins from the
  brief.
- **MCP servers.** *MCP servers* at the foot of the sidebar is where tools from outside Arbor
  are set up for your agents: an issue tracker, a database, a script of your own. Set one up
  once and Claude Code and Codex agents are both given it. See
  [Tool servers](mcp.md).
- **Local models.** *Local models* under *Settings* is where a model running on this
  computer is set up to take small tasks, at no cost to any subscription. See
  [Local models](local-models.md).
- **Providers.** The foot of the sidebar shows each CLI, whether it is set up, and how much of
  its subscription limits is used. Click one to check it again, as after logging in.
- **Dictation.** The microphone in the corner of every prompt box. See [Dictation](dictation.md).
- **Archive.** Features that are done leave the board after a week and are kept there to look
  back through. See [The archive](archive.md).
- **Phone.** Use Arbor from your phone while it is on the same Wi-Fi. See
  [From your phone](phone.md).

## Closing, crashing, and picking up again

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

## Keeping the history small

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
