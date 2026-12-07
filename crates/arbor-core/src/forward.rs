//! Passing on what one worker found out, so that the next does not find it out again.
//!
//! A worker starts knowing nothing and sees only its brief. Left to itself each one reads its
//! own way into the code, so a feature that goes through an explorer, an implementer, a tester
//! and a reviewer buys the same understanding of the repository four times, and most of an
//! implementer's requests go on looking rather than changing. The understanding exists after
//! the first of them: it is in the explorer's report, which only the architect has read. So
//! the architect is told to carry it forward in every later brief, and each worker is told to
//! work from what it is given instead of looking again. The words are the same whichever CLI
//! the team runs in.

/// What an architect with a team is told about carrying findings from one worker to the next.
pub const ARCHITECT: &str = "What one worker finds out about the code, no later worker should \
    have to find out again. A worker starts knowing nothing, and unless its brief says \
    otherwise it reads its own way into the code first, so the same understanding gets paid \
    for once per worker. When you send a worker to explore, ask it to report a map: the files \
    that matter with their paths, the line numbers of the parts in question, and how those \
    parts connect. Keep that map, and put it into the brief of every worker after it, the one \
    that builds, the one that tests and the one that reviews alike: the map as it was \
    reported where it bears on that worker's task, not a line that sums it up, together with \
    what the workers before it changed and where. Say in the brief that the map is to be \
    worked from and not made again: the worker goes straight to the files and lines it names, \
    and looks further only where the map is wrong or says nothing. Add to the map what later \
    workers report, so that it is still right for the next one. What you have read yourself \
    goes into the briefs the same way.";

/// The same for an architect with no team, about the helpers it brings in. Follows what it is
/// told about briefing them.
pub const ALONE: &str = "What one helper found out, the next should not find out again: put \
    the files, the line numbers and how the parts connect, as you or an earlier helper found \
    them, into each later brief, and say there that it is to be worked from and not looked up \
    again.";

/// What every worker is told about a brief that carries such findings, after its own standing
/// instructions.
pub const WORKER: &str = "When your brief gives you a map of the code (files, line numbers, \
    how the parts connect) or what earlier workers found and changed, work from it: do not \
    survey the code again to form your own picture. Go straight to the files and lines it \
    names, read what your task needs there, and look further only where the map is wrong or \
    says nothing about something you need. Finish your report with what you would add to or \
    correct in that map: the files and lines you found or changed, exactly, so that the next \
    worker can start from them.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_here_needs_quoting() {
        // Two CLIs hand a worker its words inside a quoted paragraph of the architect's.
        for told in [ARCHITECT, ALONE, WORKER] {
            assert!(!told.contains('"'), "{told}");
            assert!(!told.contains('\n'), "{told}");
        }
    }
}
