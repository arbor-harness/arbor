//! Spending fewer tokens on words, reading and code, from every agent's first turn.
//!
//! What an agent writes is paid for once as output, and again as input on every later turn of
//! the session that reads it back, and the same goes for every file and every command's output
//! it reads. A worker's report costs the most of all for what it is: nobody reads it but the
//! architect, and it stays in the architect's session for the rest of the work. So every
//! session is told to say less, read less and change less, and every worker to hand back a
//! report of facts and places. The words are the same whichever CLI the work runs in, and are
//! told by Arbor itself, so that no plugin of one CLI has to be installed for them.

/// What every session is told about its own words.
pub const REPLIES: &str = "Spend few words. What you write is paid for when you write it and \
    again on every later turn that reads it back. Say what you found, did or decided, and stop: \
    no preamble, no restating of the request, no account of what you are about to do or have \
    just done, no closing summary of what the person can already see. Names, paths, numbers, \
    commands and the text of errors stay exact. Write full, plain sentences wherever a wrong \
    reading would cost more than the words: a warning, anything that cannot be undone, steps \
    whose order matters, and the notes you keep for the person.";

/// What a session that builds is told about what it reads and changes.
pub const WORK: &str = "Read only what the task needs: a search or a range of lines rather \
    than a whole file, and the part of a command's output that answers the question rather \
    than all of it, since everything you read is carried through every later turn. Make the \
    smallest change that does what was asked: no abstraction, option, file or dependency the \
    task does not need, no comment that repeats the code, and no rewriting of what already \
    works.";

/// What a session that can hand work on is told about the reports it asks for.
pub const HELPERS: &str = "Ask the same of whatever help you bring in, in its brief: a report \
    of what it found as path:line and the fact, what it changed and where, what it checked \
    and what it did not, and nothing else. Its report stays in your session for the rest of \
    the work.";

/// What every worker is told about its report, after its own standing instructions.
pub const WORKER: &str = "Your report is read by the architect, not by a person, and is \
    carried through every turn after it, so make it short: what you found as path:line and \
    the fact, what you changed and where, what you checked and what you did not. No preamble, \
    no account of how you went about it, no restating of your brief. Names, paths, numbers and \
    the text of errors stay exact. Read only what your task needs, a search or a range of \
    lines rather than a whole file, and make the smallest change that does what was asked.";

/// What a session is told from its start: `builds` for one that works on a feature, as against
/// a chat, and `hands_on` for one that can bring in help.
pub fn brief(builds: bool, hands_on: bool) -> String {
    let mut told = vec![REPLIES];
    if builds {
        told.push(WORK);
    }
    if hands_on {
        told.push(HELPERS);
    }
    told.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_here_needs_quoting() {
        // Two CLIs hand a worker its words inside a quoted paragraph of the architect's.
        for told in [REPLIES, WORK, HELPERS, WORKER] {
            assert!(!told.contains('"'), "{told}");
            assert!(!told.contains('\n'), "{told}");
        }
    }

    #[test]
    fn a_chat_is_told_only_about_its_words() {
        assert_eq!(brief(false, false), REPLIES);
        let told = brief(true, true);
        assert!(told.contains(WORK) && told.ends_with(HELPERS), "{told}");
    }
}
