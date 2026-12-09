[← Back to the README](../README.md)

# The agent library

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
  [worker on another provider](providers.md#workers-on-another-provider): Arbor runs it there and the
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
