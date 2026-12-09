[← Back to the README](../README.md)

# Workflows

A team designed for one feature belongs to that feature. A way of laying work out that you want
followed again and again goes under **Workflows**, in the sidebar: a team and the order it
works in, kept under a name. *New workflow* opens the same designer a feature's *Brief and
team* has, starting from the starter team: workers, each with its model and instructions; the
stages they work in; where a stage sends the work back to; agents from your
[library](agents.md). It takes a name and a line saying what kind of work it is for.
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
