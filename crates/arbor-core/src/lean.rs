//! Running a team on fewer tokens.
//!
//! Most of what a team costs is what its agents read, not what they write: every step sends the
//! whole conversation again, every worker pays for its own start, and every report a worker
//! sends back stays in the architect's conversation from then on. So a lean team is one whose
//! architect hands out short briefs and only work worth a worker's start, and whose workers
//! send back short reports. Both are a matter of what the agents are told, which is the same
//! for every CLI. What a worker starts with is the CLI's own business, and each adapter cuts
//! that down where its CLI lets it: see [`AgentSpec::lean`].

use crate::agent::AgentSpec;

/// What the architect of a lean team is told, on top of the rest.
pub const ARCHITECT: &str = "Keep this team lean. Every word a worker reads or writes is paid for again on each step \
     that follows.\n\
     - Briefs: give a worker the exact task, the files and facts it needs for it, and what to \
     send back. Leave out background it will not use.\n\
     - Size: a worker costs several thousand tokens to start, before it does anything. Do the \
     work yourself when it is smaller than that: a lookup, an edit to one file, a single \
     command. Never start a worker to check what you can check in one step.\n\
     - Reports: your workers are told to report in at most 15 lines. Ask one for more only \
     about the part you need.";

/// What each worker of a lean team is told, on top of its own instructions.
pub const WORKER: &str = "Report tersely when you are done: at most 15 lines, facts only. Say what you changed or \
     found, with file paths and line numbers, the commands you ran and how they came out, and \
     anything left unresolved. Do not tell the story of how you got there, restate the task, or \
     paste file contents or long output: quote only the lines that matter. If you have more \
     findings than fit, give one line to each.";

/// Make `spec` the start of a lean team.
pub fn apply(spec: &mut AgentSpec) {
    spec.lean = true;
    if spec.team.is_empty() {
        // Nobody to brief and no reports to read: there is nothing to tell an agent on its own.
        return;
    }
    spec.instructions = Some(after(spec.instructions.as_deref().unwrap_or_default(), ARCHITECT));
    for role in &mut spec.team {
        role.instructions = after(&role.instructions, WORKER);
    }
}

/// `added` as a paragraph of its own after `own`.
fn after(own: &str, added: &str) -> String {
    match own.trim() {
        "" => added.to_owned(),
        own => format!("{own}\n\n{added}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Role;

    fn role(instructions: &str) -> Role {
        Role {
            name: "builder".into(),
            description: "Builds.".into(),
            instructions: instructions.into(),
            model: None,
            effort: None,
        }
    }

    #[test]
    fn a_lean_team_is_told_so_after_what_it_was_already_told() {
        let mut spec = AgentSpec::new("/work");
        spec.instructions = Some("Prefer small changes.".into());
        spec.team = vec![role("You build."), role("  ")];
        apply(&mut spec);

        assert!(spec.lean);
        assert_eq!(
            spec.instructions,
            Some(format!("Prefer small changes.\n\n{ARCHITECT}"))
        );
        assert_eq!(spec.team[0].instructions, format!("You build.\n\n{WORKER}"));
        assert_eq!(spec.team[1].instructions, WORKER);
    }

    #[test]
    fn an_agent_with_no_team_is_told_nothing_more() {
        let mut spec = AgentSpec::new("/work");
        apply(&mut spec);
        assert!(spec.lean);
        assert_eq!(spec.instructions, None);
    }
}
