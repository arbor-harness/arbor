[← Back to the README](../README.md)

# The archive

A feature that is done does not stay on the board for good. After a week in the done column it
is archived by itself: it leaves the board and the list of sessions, and is kept under *Archive*
in the sidebar. *Archive* on a done feature's page does it at once, and the Archive page has a
button for everything that is done. How long they stay is set there too: any number of days,
counted from the moment the feature was marked done, or not at all. Seven unless you say.

- **What is kept, whole:** the brief, every note the architect made of where the work stood,
  the last thing it said (its report, as a rule), the files its agents changed (a line each),
  and the links to what shipped. These are small and are never cut down.
- **What is kept, shortened:** the conversation, as its story. It is folded the way old
  chapters are (see above), but all of it, the last chapter included: what you said, what the
  architect said, each worker's report and the notes stay; what was run and read along the way
  goes. This cannot be undone, which is why it waits a week.
- **What goes:** the feature's own copy of the project, where all its work is already in the
  project or pushed. One with work that is nowhere else is kept, as it is when a feature is
  marked done.
- **Looking back.** The Archive page lists what was archived by the week it was done in, newest
  first, each with what it came to and what it shipped. The box at the top looks for words in
  titles, briefs, notes, reports and shipped links. A feature opens to everything kept of it.
- **Asking an agent.** Arbor's own tools include `search_archive` (by words, or by how many
  days back) and `read_archived`, so any session can be asked what was done about something
  last month and look it up. `list_features` no longer shows what is archived.
- **Bringing one back.** *Bring back to the board* puts it in the done column again, with what
  is kept of its conversation on screen. Started again from there, its architect gets the
  brief and its last note; the working that was let go is not there to hand it.
- A feature is not archived while its agents are at work or while a schedule still puts
  questions to it. A schedule's own runs are not features and are not archived.

On a board of 73 done features this took the history kept on disk from 16.2 MB to 3.1 MB, and
what the interface loads when it opens from 10.9 MB to 1.0 MB.

One caution if you point a team at Arbor's own source: `npm run tauri dev` rebuilds and restarts
the app whenever its source changes, so a team editing that folder restarts the app it is
running in, over and over. Work survives that now, but it is no way to work. Run the team from a
built copy of the app, or from a second copy of the repository.
