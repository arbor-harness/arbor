[← Back to the README](../README.md)

# Tool servers (MCP)

Agents can be given tools beyond their CLI's own, from servers that speak MCP, the Model
Context Protocol. Each CLI has its own place and its own format for setting these up. In Arbor
a server is set up once, under *MCP servers* at the foot of the sidebar, and the agents of
every feature are given it, whichever of Claude Code, Codex and Gemini runs them, or a
[local model](local-models.md).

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

## Arbor as a tool server itself

Arbor is an MCP server too, and its board is what it serves. Every agent it starts is given
these tools, with nothing to set up, and uses them without asking:

| Tool | What it does |
| --- | --- |
| `list_features`, `get_feature` | Read the board: each feature's column, what its agents are doing, its folder, its ticket, where its work stands, what it shipped. For a feature in its own copy of the project, `get_feature` also gives its branch and, under `changing`, the files its work changes so far. |
| `add_feature` | Put a feature on the board, in the backlog, or started straight away when asked to. It can name the [workflow](workflows.md) the feature follows, and agents from the library for its team. |
| `update_feature` | Change a feature's title, description or ticket. A feature's agents at work are told a new description in full: at once when an agent changes it, and once you have stopped typing when you do. |
| `move_feature` | Move a feature between columns, as dragging does: out of the backlog starts its agents, to done or back to the backlog stops them. |
| `message_feature` | Say something to another feature's architect, in its own conversation. |
| `list_sessions`, `ask_session` | Ask another session a question: see above. |
| `lay_out_work` | For an architect that was given no team only: set its own feature a team with stages, by one of your workflows or of its own design, and go on as that team in the same conversation. |
| `note_progress`, `note_shipped` | Keep the feature's own note of where its work stands, and links to what it shipped. `note_shipped` is refused once if messages reached the architect while it was working that it has not read yet: the refusal gives them in full, and the next call goes through. Its answer names any other feature at work that changes some of the same files. |
| `goal_status` | Say that the feature's [goal](goals.md) is met, with what shows it, or that it cannot be gone on with without you. |
| `list_models` | What agents can run on here: each provider, whether it is ready, its models and the effort levels each takes. And the [local models](local-models.md) you set up: what each is called, how much it can be trusted with, what you said it is for, and whether it is ready. |
| `list_agents`, `add_agent`, `update_agent`, `remove_agent` | The library of agents: design one (what it is for, its instructions, the provider, model and effort it runs on, or the local model, whether it wraps the work up or joins every feature), change it, or take it out. |
| `list_workflows`, `add_workflow`, `update_workflow`, `remove_workflow` | Workflows: lay one out (its own workers, the library agents it uses, its stages and which stage sends the work back to which, how many times), change it, or forget it. |
| `list_schedules`, `get_schedule` | What is done on a timer, how the last run went, and in full what a scheduled agent reported and did. |
| `add_schedule`, `update_schedule`, `remove_schedule`, `run_schedule` | Put a workflow's whole team, or one agent from the library, on a timer with a task, a folder and what it may do without asking, or have a feature's session asked a question on one; change its timing or task, switch it off or on, delete it, or run it now. |
| `list_watches`, `get_watch` | What is [watched](watches.md): each watch's source, whether it is on, how its last check went and what waits for triage, and in full what one found lately with each verdict, its runs and what they reported. |
| `add_watch`, `update_watch`, `remove_watch` | Have a source read every so often with no model (a read-only tool of a tool server, a web address, or a command) and work started when something appears, changes or goes away there; change one, switch it off, or delete it. |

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
[Local models](local-models.md).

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
- **What an agent may not do to another's work.** A feature's agents, and the agents a
  schedule or a watch runs, may not stop another feature's agents at work (by moving it to
  done or back to the backlog), nor change the description of another feature that has been
  started: that brief is yours. They may still retitle it, move one that is not running, and
  shape a feature nobody has started; `message_feature` reaches the architect of one that is.
  Nor may they change or delete an agent, workflow, schedule or watch they did not set up
  themselves: one you made, or another feature's. What a schedule's or a watch's agent sets up
  stays that schedule's or watch's own from one run to the next. Anything set up before Arbor
  kept who set it up counts as yours. Nor may they remove an agent or a workflow that something
  not their own relies on: a schedule or a watch that runs it, another feature's team, or a
  workflow that uses it, since removing it would delete or change those. A chat and a program
  outside Arbor act for you, and are not held to this.
- **Schedules an agent makes.** A scheduled agent works with nobody there to ask, so what it
  may do without asking is part of the schedule. Left unsaid, that is what its maker may do
  itself. A schedule that asks for more is still made, but switched off: you are told, it
  shows under *Schedules* with what it would be allowed, and it runs only once you switch it
  on. Its maker cannot switch it on, run it, or change its task. The same holds for any
  schedule that may do more than the agent calling: it can still change an agent or a
  workflow it set up itself that such a schedule runs, but when it changes what that agent is told or runs on, or
  the team the workflow lays out, the schedule is switched off and you are told, and it runs
  again only once you switch it on. A program
  outside Arbor counts as *Ask first*, the least an agent is
  started with. A schedule made this way says who set it up, on its row and to whoever it
  speaks to: its agent, or the session it asks, is told the words are that agent's and not
  yours.
- **Watches an agent makes.** A [watch](watches.md) starts work with nobody there to ask, so
  the same holds as for a schedule: one that lets what it starts do more without asking than
  its maker may is made switched off, and so is one whose agent or workflow is changed by a
  caller with less leave. And Arbor cannot tell that a command only reads, or what answers at
  a web address: a watch on either that an agent or a chat makes or changes is always
  switched off, shows the command or the address in full under *Watches*, and runs only once
  you switch it on. Its maker cannot switch it on. Values given for headers and variables are
  kept as a tool server's keys are, and no tool reads them back.
- **Chats.** A chat is given `list_models` and the tools that list, add, change and remove
  agents, workflows, schedules and watches, with `get_schedule` and `get_watch`, and nothing else of Arbor's: not the
  board's tools, not a feature's own (`lay_out_work`, `note_progress`, `note_shipped`,
  `goal_status`), and not `run_schedule`, since a chat starts no agents. It counts as *Ask
  first* whatever its own permissions are set to, as a program outside does: a schedule it
  makes that asks for more is made switched off and you are told, and so is one whose agent
  or workflow it changes. A schedule made from a chat says a chat made it.
- **Other programs.** Under *MCP servers*, *Arbor itself, for other programs* offers the same
  board, library, workflows and schedules to a program that is not one of Arbor's agents,
  such as Claude Code in a terminal: an address and a key to copy into it, both of which stay
  the same from then on. It is off until you switch it on, is reached from this computer
  only, and the key can be replaced at any time. A program with the key can start agents, so
  give it only to one you would let do that. It works while Arbor is open.
