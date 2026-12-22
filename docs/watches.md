[← Back to the README](../README.md)

# Watches

*Watches* in the sidebar starts work when something appears or changes, wherever Arbor can
read it: a new message in a channel, a pull request opened or pushed to, a service that turns
unhealthy, a build that fails. A [schedule](schedules.md) that checked for such news would wake
a model every time it came due, find nothing most of the time, and still react minutes late. A
watch has Arbor do the checking itself, with no model, and wakes one only when there is
something to judge. An hour with nothing new costs nothing.

Nothing in a watch knows any service by name. It reads a source, is told in a few words how
what comes back is to be read, and remembers what it saw.

## Setting one up from a sentence

*New watch* opens with one box: say what Arbor should watch and what it should do about it,
such as "Tell me when a release in #releases gets a grade below B, and have an agent look
into it". The strongest model that is ready takes it from there, or the one you choose
beside the button, which Arbor remembers for next time. If that one cannot be asked, Arbor
says why and asks another, a local one included. It:

- picks the source from the read-only tools of your tool servers, and looks up with those
  what it needs, such as the id that goes with a channel's name. Arbor makes each call for
  it, at most eight, and only of a tool its server marks as read-only;
- has the source read once, and works out how it is read and what counts;
- writes the brief from your words and says how often to check;
- picks the triage model, a local one if one is ready, and what to start: an agent of your
  library or a workflow that fits, and otherwise an architect alone.

What comes back is a draft and never a saved watch: a few sentences saying what is read and
how often, what is there right now, and what is started. Under it are *Create*, a box to
correct it in words ("only grades below B"), and *Show details*, the whole form described
below with the draft filled in. Changing a saved watch opens the same way.

Said by voice, it need not be stopped first: pressing the button while the microphone is on
stops it, waits for the last words to be written in, and then goes ahead with all of them.

What you said is kept until a watch is made of it. Opening the details while the model is
still at work shows it at work there, with your words under *What to watch for*, and the
form is filled in when it is done; *Back to words* returns to the draft. Closing the dialog
loses nothing either: it opens again as you left it, and *Start over* clears it.

Some things stay with you. What a run may do without asking is never set by the model: you
choose it under the draft, beside the folder, where a new watch starts with what you last
chose for a feature and a changed one keeps what you gave it. A command or a web address the
model proposes is shown in full and is run or read only once you say so. And when it cannot
find something you named, it says what is missing and offers the nearest things there are.

## Asking Arbor from Slack

With Slack set up as a [tool server](mcp.md), *New watch* offers *Answer @arbor in Slack*. It
writes out the words for a watch, for you to change and then set up like any other: Arbor
reads Slack as you for messages of your own that say `@arbor`, such as "@arbor can you do
this thread?", and starts an architect on each new one. The architect first reacts to the
message with a robot emoji (`robot_face`), so that you can see in Slack that Arbor picked it
up, or replies "On it" where it cannot react. It then does what the message asks, reads the
thread it is in when it speaks of one, and replies there with what was done.

- `@arbor` is plain text. Nothing is installed in Slack and nobody is added to the
  workspace: the message is found by searching, so within one interval of the watch and not
  at once. The reaction comes once a run has started on it, which is after that and after
  triage.
- As it is written, only your own messages are requests. A watch that took anybody's would
  have anybody who can write where you can read give work to your computer. Change the words
  only if that is what you want.
- Everything there when the watch is saved counts as seen. Only what is written afterwards
  starts work.
- Nobody is there to ask when a run is at work, so it is refused whatever it would have
  asked about. Under *Permissions*, below the draft, say what its runs may do without
  asking. Reacting
  and sending a message are not tools that only read, so for either they also need the
  Slack server set to need no asking, under [MCP servers](mcp.md).
- It starts on [whichever limit resets soonest](#what-a-watch-is-made-of), unless you say
  otherwise.

Whether it finds the right tool and reads its results well is worked out by the model that
sets the watch up, from what your Slack server offers. Look at what the draft says is there
right now before you create it.

## What a watch is made of

**A source**, one of three:

- **A tool of a tool server** you set up under [MCP servers](mcp.md), with its arguments.
  Only a tool its server marks as read-only can be a source. One that is not so marked is
  never called.
- **A web address**, read with GET and nothing else, with any headers it needs. A redirect is
  not followed: what you send along is for the address you gave.
- **A command** on this computer that prints what it finds, run with no shell (no pipes, no
  variables expanded), in the watch's folder, as a tool server's command is.

  Arbor cannot tell that a command only reads, or what answers at an address. So a watch on
  either that an agent or a chat makes or changes is always switched off, shows the command
  or the address in full, and runs only once you switch it on.

Header values and variables are kept the way a tool server's keys are: apart from the board,
readable by you only, and never shown again. A value stays with the address or the command it
was entered for: point the watch at another kind of source and it is not carried over, and
when an agent or a chat changes the address or the command at all, it is not either.

**A reading**: how items are picked out of what the source returns.

- *Where the items are.* A list is one item for each entry. Anything else is one item, which
  is there while its condition holds and gone when it does not: that is how a health check
  works. Data handed over as text is read as data; text that holds several items is cut by
  lines (a line that is data is read as data), as a table with a row of names, or by a
  pattern.
- *A condition* an item must meet to count, if any: "status is not ok", "error rate above 5",
  "labels contain prod".
- *What identifies an item*: the part that stays the same for as long as it exists. Where
  nothing does, an item's own text identifies it, and the watch says that a change cannot
  then be told from a new item.
- *Which parts do not matter*: a counter, a time of last update. A change to one of them is
  no change. They are still shown to whoever judges the item or works on it.
- Where it applies, *the time* an item is from, and how the source is asked for its *next
  page*.

You do not write this by hand. Pick the source, say in plain words what to watch for, and
*Work out* has one turn of a model describe the reading from what the source returned just
now. *Try* then shows the items Arbor finds with it, each with its identity, before the watch
is saved. The reading stays there to read and to edit.

**What counts**: items that appear, that change, that go away; any of the three. Where going
away does not count, an entry of a list that drops out and is back just as it was is the same
one still, and starts or continues nothing: a search that shows a message at one check and
not at the next does not have its run woken each time.

**How often** it checks: every 60 seconds unless you say, 30 at the least, and once a day at
the most rarely.

**A brief**, in your words: what matters here and what does not.

**A triage model**: any model Arbor can run. A [local model](local-models.md) is suggested,
since it costs none of your subscription.

**What to start**: a [workflow](workflows.md)'s whole team, one agent from your
[library](agents.md), or an architect with no team, which may lay out one of its own. And the
folder it works in, and what it may do without asking.

An architect can be left to *Whichever limit resets soonest* in place of one provider. Each
time a run starts, Arbor then takes the subscription you are signed in to whose usage limit
starts over soonest and still has room, on its usual model, so that what is left of it is
used before it is lost. A plan's short limit starts over every few hours whatever is done,
so a subscription is placed by the last of its limits to start over, and one that does not
say when its limits do comes after those that say. Should it run out under a run, the run
goes on with the next model or subscription by the same rule, where a run of any other watch
ends there. An agent asks for it with `"architect": {"provider": "soonest"}`.

The folder is yours to choose, in the form and when a watch is set up from what you say: it
is shown before the watch is saved. An agent that makes a watch without naming a folder gets
its own feature's project, and is told to name one when it is at work in no git repository.

**Other folders**, when the source's items belong to more than one project, such as the
issues of several repositories read in one go. For each, say what it holds, in the words the
items name it by. The triage model then says, with each item it starts work on, which folder
that work is done in, and the run's session is started there. What belongs in none of them
is done in the watch's own folder. An agent sets them with `other_folders` of `add_watch`
and `update_watch`.

Everything present when a watch is saved counts as seen. So does everything present after you
change where or how it reads.

A watch that is switched off reads nothing and starts nothing, *Check now* included. Runs of
it that are at work go on, and those that wait go on waiting.

## Checking

Arbor reads the source and compares it with what the watch remembers, which is kept across
restarts. No model is involved.

- A source that returns a page at a time is followed to its end, up to 200 items. At that
  limit nothing is taken to have gone on that check.
- A list that shows only its newest entries pushes the oldest out when new ones come. Those
  are out of sight, not gone, and are nothing new if they come back.
- Each thing asked of a source has 30 seconds and may return 2 MB.
- Nothing at all where the items are (a `null`) is read as no items, and nothing is taken to
  have gone on the strength of it: it is as often a source's way of saying it failed. One
  thing where there was a list before, such as a page saying the service is down, is a result
  the reading does not fit.
- **Trouble shows on the row**: a source that cannot be reached, a sign-in that ran out, a
  refusal for asking too often, a result the reading no longer fits. The watch then waits
  longer between tries, up to a quarter of an hour, or an hour for a source that asked to be
  left alone. It never stops trying, and a read that failed is never taken as every item
  having gone. A source that is down for a minute and back starts nothing by that alone.
- An answer from a web address that says it failed (a 500, say) is a failed read, and so is a
  command that exits with an error. If that is the very thing you want to hear of, have the
  condition test `$status`, the status of the answer or what the command exited with: then
  whatever comes back is read.

## Triage

What one check found goes to the triage model in a single turn: each item, whether it
appeared, changed or went, what it was before, your brief, and the watch's recent runs. The
model has nothing to act with. A local model is offered no tools at all, and so is Claude
Code's, which is started with none of its own tools and none of the tool servers set up in
it. A model of another CLI is started in an empty folder where it can change nothing, is
given no tool servers, and has whatever it asks leave for refused. For each item it answers one of:

- **ignore**: not what the brief is after;
- **note**: worth your seeing in the log, with no work to do;
- **part of a run already known**: ten alerts about one incident make one run;
- **start work**,

with a line of why. If the model cannot be reached, the items wait and the row says so. None
is dropped: they are sorted once it is back. A model that keeps failing is asked less and less
often of its own accord, up to every quarter of an hour; *Check now* asks it at once. An item
that waits is held once, however much happens to it meanwhile, and triage is asked about it as
it then is.

What happens to an item that already has a run needs no triage, and uses none: it goes
straight to that run.

## Runs

A run is a session that belongs to its watch, as a schedule's run belongs to its schedule:
kept off the board, listed with the watch, opened and continued like any feature, with its
last words kept as its report. It is given the item, what happened to it, where it came from
and your brief, and is told that the item's text comes from the source and is not your words.

- **One item has one run.** A change to an item whose run is at work is told to that session
  when its agent next pauses. If the run ended within the last day, it is continued.
- Triage may join different items to one run.
- **An item that goes away is told to its run**, so that the run can finish: a pull request
  merged, a service recovered.
- **At most three runs of a watch are at work at once.** The rest wait, and show as waiting.
- **Permissions.** Nobody is there to ask, so what a run may do is fixed by the watch.
  Whatever it would have asked about beyond that is refused.
- A run of one agent has 45 minutes, and a team has three hours, as for a schedule.

## After Arbor was closed

Watches only check while Arbor is open. The first check after it opens takes in everything
since. What is more than a day old is listed as missed and starts nothing; an item with no
time of its own counts as that old when Arbor was closed for more than a day. A run that was
at work when Arbor closed is stopped.

## The log

*Log* on a watch's row lists what it found by day, the latest first, as a schedule lists its
reports: when, the item, and the verdict. The line chosen is open beside the list, with what
happened to the item, the reason, and the item itself as it was read. *Runs* lists the work
it started the same way, with each run's report beside it.
*Wrong* on a line says what the verdict should have been. That is kept with the brief as an
example, and triage is shown it from then on, so a like item is sorted your way afterwards.
Marking a line starts nothing by itself.

The row also says what triage has used: how many turns and how many tokens. That is all a
watch itself spends; what its runs spend is theirs, and shows under *Spend*.

## Watches an agent makes

Agents and chats set watches up with `list_watches`, `get_watch`, `add_watch`, `update_watch`
and `remove_watch`: see [Tool servers](mcp.md). A watch made that way says who made it, on its
row and to the agents it starts. It is made switched off, for you to switch on, when

- it reads a command or a web address, whoever asks and whatever it may do; or
- it lets what it starts do more without asking than its maker may.

The same holds when an agent or a chat changes such a watch, or changes the agent or the
workflow that a watch starts with more leave than the caller has. Only you switch those on.

## Not here

Watches ask; nothing is pushed to them. A service's own push (a socket, a webhook) is not
used, so a watch reacts within one interval, not at once.
