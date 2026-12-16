[← Back to the README](../README.md)

# A copy of the project for each feature

Two features started in one folder would edit the same files at once. So Arbor gives every
feature a git worktree beside the project instead, in `<project>-arbor/`, on a branch named
`arbor/<number>-<title>` cut from where the project stands. There is nothing to switch on. The
whole team works there, the architect and every worker it brings in, and is told to commit
there. The project's own folder is not touched.

- **Changes** shows the copy's work, and has **Merge into project**: what is committed on the
  feature's branch is merged into whatever branch the project has checked out. A merge that does
  not go through cleanly is undone and the project left as it was. It waits while the
  architect has yet to read a message sent to it in the middle of its work, and once merged
  Arbor names any other feature at work that changes some of the same files. Each feature's
  agents can see that too: `get_feature` lists the files another feature's copy changes.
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
