[← Back to the README](../README.md)

# Goals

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
