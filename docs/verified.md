[← Back to the README](../README.md)

# How much of this has been tried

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
