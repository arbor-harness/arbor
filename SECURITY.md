# Security

Arbor starts coding agents on your computer and lets them read files and run commands there. A
flaw in it can therefore do real harm, and reports of one are welcome.

## Telling us about a flaw

Please do not open a public issue for it: an issue is read by everyone, including whoever would
use the flaw before it is mended.

Report it privately instead. On this repository's page, open **Security**, then **Report a
vulnerability**. That opens a report only the maintainers can read.

Say what you can of:

- the version of Arbor (the release you installed: it is in the installer's name), or the commit
  if you built it yourself, and whether it was the desktop app, `arbor-server` or the phone page;
- your operating system;
- what you did, what happened, and what should have happened instead;
- what someone could do with it.

Something that shows the flaw at work is the most useful thing you can send. Leave out real
keys, tokens and other people's data: a made-up one shows the same thing.

## What happens next

Arbor is kept by one person in their own time, so these are intentions and not promises:

- an answer within a week that the report was read;
- a mend in the next release for anything that lets someone else run agents on your computer or
  read what Arbor keeps, and sooner than the next release if it is being used;
- your name in the release notes, if you want it there.

Please give it that time before writing about the flaw in public.

## Which versions are mended

The newest release only. Arbor is before 1.0 and moves quickly; older releases are not gone
back to.

## What counts

Arbor is meant to keep these, and a way around any of them is a flaw:

- **Nobody but you runs agents on your computer.** The desktop app answers only itself. *Phone*
  access, when you switch it on, answers only a device on the same private network that holds
  the token from the code you showed it, and only Arbor's own page: another website open in the
  same browser is refused, with or without the token. `arbor-server` listens on this computer
  only and wants the token in its link.
- **Arbor's own tools are for its own agents.** The port they are served on takes connections
  from this computer only, each agent has a token of its own that stops working when the agent
  goes, and requests from web pages are refused.
- **What Arbor keeps is readable only by you**: the board, the history of what agents did, the
  phone token, and what your tool servers were given (keys, headers, sign-ins).
- **An agent does no more than the permissions you chose for it.** One set to ask first does not
  change a file or run a command without asking.
- **An API key in your environment is not used** unless you said so, so that a subscription is
  not swapped for a per-token bill without your knowing.
- **An installer from the releases page is what the source at that tag builds.**

## What does not

These are how Arbor is meant to work, or belong to someone else:

- **What an agent does with the permissions you gave it.** An agent told it need never ask can
  delete files, run any command and reach the network. That is the setting doing what it says.
- **A model being talked into something** by text in a file, a web page or a tool's answer,
  when all it then does is within its permissions. Arbor does not claim to stop that; the
  permissions are the guard. A way for such text to get *past* the permissions is a flaw, and
  does count.
- **Phone access on a network you do not trust.** The connection is not encrypted, so someone
  already on the same Wi-Fi who records its traffic can read the token.
  [From your phone](docs/phone.md) says so. Keep it to a network you trust.
- **Someone who already has your user account** on the computer. They can read what you can.
- **Flaws in Claude Code, Codex, Gemini, a local model's server or a tool server.** Arbor runs
  them; it does not make them. Tell their makers. If Arbor makes such a flaw worse, or easier to
  reach, that part is Arbor's and does count.

If you are not sure which side something falls on, report it privately anyway.
