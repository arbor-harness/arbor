[← Back to the README](../README.md)

# How your subscriptions are used

Arbor never handles the credentials of your subscriptions. It starts each CLI in the mode meant
for other programs to drive, and the CLI uses the login it already has. The one thing it does
keep is what you give a [tool server](mcp.md) to present.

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

## What differs between them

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
[run on another provider](providers.md#workers-on-another-provider). A [local model](local-models.md) is
neither, whether it is handed a chore or is a worker of the team: Arbor runs it itself, for a
team of any CLI.

## When a subscription is nearly used up

Once a subscription reports that 90% of its usage limit is gone and the limit has not reset,
Arbor stops sharing what is left between the features at work on it. It goes to the one that
comes first in the *In progress* column. Each of the others is asked to finish the step it is
on, commit it, note where the work stands and stop there, without starting new helpers, and
you are told which features were asked and which goes first. To change which goes first, move
its card up the column. A feature asked to stop is told to carry on from where it stopped
once the limit has reset or the features ahead of it are done, and has stayed so for ten
seconds: a feature ahead that is only between one turn and the next keeps its place. Anything
you say to it in the meantime reaches it as usual. If the limit runs out altogether, Arbor
moves the features cut off by it to another model or provider that has room, as it always
does, and a feature that was asked to stop stays stopped until the limit has room again, then
is told to carry on. Moving its card out of *In progress*, or to another provider, lets it go
without a word.

A [watch](watches.md#what-a-watch-is-made-of) can leave what its architect runs on to
whichever limit resets soonest, so that what is left of a subscription is used before it
starts over.

## Arbor's own tools

So that agents can work the board, ask other sessions questions, and hand small tasks to a
local model, Arbor serves its tools to its own agents on a port on this machine. The port
accepts connections from this machine only, each agent gets a token of its own that stops
working when the agent goes, and requests from web pages are refused. The tools offered to
other programs, when you switch that on, are on a second port with a key of their own, under
the same rules.
