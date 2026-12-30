//! Giving a worker more to think with when its task turns out to be beyond it.
//!
//! Workers are given cheaper models and less effort than the architect, which is right for most
//! of what they do and wrong for the odd task that is harder than it looked. A worker left to
//! itself keeps trying, or hands back something it does not trust. So each worker is told to
//! stop and say what it would take, a more capable model or more effort, and the architect is
//! told how to grant that for the one task. The words are the same whichever CLI the team runs
//! in; only how the architect gives a worker more differs, and each adapter says that.

use crate::agent::{ModelChoice, Role};

/// What every worker is told, after its own standing instructions.
pub const WORKER: &str = "If a task turns out to be more than you can do well, because you \
    cannot finish it, or you have tried a few ways and it is still not right, stop. Do not keep \
    trying the same thing, and do not hand back work you do not trust as if it were done. \
    Begin your answer with the line \"Needs more:\" and tell the architect what you tried, \
    where it is stuck, and what you think it would take: a more capable model, more effort \
    (more thinking before acting), or both. Leave what you have done in place, and say what \
    state it is in, so that the next attempt starts from there.";

/// Said to an architect that can give a worker more for a single task, after how.
const BY_STEPS: &str = "Go up a step at a time, effort before model, and put in the new brief \
    what the last attempt tried and where it stuck. Each time you give a worker more, say so to \
    the person in a line: which worker, what you gave it, and why. If the most there is was \
    not enough, do the task yourself or tell the person what is in the way.";

/// A worker's standing `instructions` with [`WORKER`] after them, for a CLI that hands a
/// worker its instructions itself.
pub fn standing(instructions: &str) -> String {
    format!("{}\n\n{}", instructions.trim(), closing())
        .trim()
        .to_owned()
}

/// Everything a worker is told after its own standing instructions, as one paragraph: when to
/// ask for more, to keep its report and its reading short ([`crate::terse`]), and to work from
/// what earlier workers found ([`crate::forward`]).
pub fn closing() -> String {
    format!(
        "{WORKER} {} {}",
        crate::terse::WORKER,
        crate::forward::WORKER
    )
}

/// What the architect is told about workers that ask for more. `how` is the way to give one
/// more for a single task in the CLI the team runs in, or `None` where there is no such way.
pub fn brief(how: Option<&str>) -> String {
    let mut brief = String::from(
        "A worker whose task is more than it can do well is told to stop and say so, in an \
         answer that begins \"Needs more:\", with what it thinks it would take: a more capable \
         model, more effort, or both. Judge that for yourself. A task that was unclear or too \
         large wants a better brief or splitting up, not a stronger worker. The same goes when \
         a worker has not asked but the same task has come back wrong twice: do not send it \
         out a third time unchanged. ",
    );
    match how {
        Some(how) => {
            brief.push_str(how.trim());
            brief.push(' ');
            brief.push_str(BY_STEPS);
        }
        None => brief.push_str(
            "Your workers all run on the model you run on, so there is no more to give one of \
             them here: take the task on yourself, split it into smaller ones, or tell the \
             person that it needs a more capable model than this team has.",
        ),
    }
    brief.push('\n');
    brief
}

/// What each of `workers` has to think with unless the architect says otherwise, as a list
/// for the architect: what "more" is more than.
pub fn usual(workers: &[Role]) -> String {
    let mut list = String::from("What each worker has unless you say otherwise:\n");
    for role in workers {
        let set = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty() && *value != "default")
                .map(str::to_owned)
        };
        let model = set(&role.model).unwrap_or_else(|| "the model you run on".to_owned());
        let effort = set(&role.effort).unwrap_or_else(|| "the usual".to_owned());
        list.push_str(&format!("- {}: {model}, effort {effort}\n", role.name));
    }
    list
}

/// The `models` a worker could be moved to, as a list for the architect. Empty when none are
/// known.
pub fn offered(models: &[ModelChoice]) -> String {
    let mut list = String::new();
    for model in models {
        list.push_str(&format!("- `{}`: {}.", model.id, model.label));
        if let Some(note) = model
            .note
            .as_deref()
            .map(|note| note.trim().trim_end_matches('.'))
            && !note.is_empty()
        {
            list.push_str(&format!(" {note}."));
        }
        if !model.efforts.is_empty() {
            list.push_str(&format!(" Effort levels: {}.", model.efforts.join(", ")));
        }
        list.push('\n');
    }
    if list.is_empty() {
        return list;
    }
    format!("The models there are:\n{list}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(name: &str, model: Option<&str>, effort: Option<&str>) -> Role {
        Role {
            name: name.into(),
            description: "Does things.".into(),
            instructions: String::new(),
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
            runs_on: None,
        }
    }

    #[test]
    fn a_worker_is_told_to_ask_after_its_own_instructions() {
        let told = standing("  You only read.  ");
        assert!(
            told.starts_with("You only read.\n\nIf a task turns out to be more"),
            "{told}"
        );
        assert!(told.contains("\"Needs more:\""));
        // One with no instructions of its own is told just this.
        assert_eq!(standing(" "), closing());
        assert!(told.ends_with(crate::forward::WORKER), "{told}");
        assert!(told.contains(crate::terse::WORKER), "{told}");
    }

    #[test]
    fn the_architect_is_told_what_it_can_do_about_it() {
        let granted = brief(Some("  Start it again with more.  "));
        assert!(granted.contains("\"Needs more:\""));
        assert!(granted.contains("unchanged. Start it again with more. Go up a step at a time"));
        assert!(granted.contains("say so to the person"));

        // Where a worker cannot be given more, the architect is not told to give it.
        let stuck = brief(None);
        assert!(stuck.contains("no more to give"), "{stuck}");
        assert!(!stuck.contains("Go up a step"));
    }

    #[test]
    fn what_more_is_more_than_is_listed() {
        let workers = [
            role("builder", Some("sonnet"), Some("low")),
            role("checker", Some("default"), None),
        ];
        assert_eq!(
            usual(&workers),
            "What each worker has unless you say otherwise:\n\
             - builder: sonnet, effort low\n\
             - checker: the model you run on, effort the usual\n"
        );

        let models = [ModelChoice {
            id: "gpt-big".into(),
            label: "GPT Big".into(),
            note: Some("For hard problems.".into()),
            default: true,
            delegates: true,
            resolved: None,
            efforts: vec!["low".into(), "high".into()],
            default_effort: None,
            fast: false,
        }];
        assert_eq!(
            offered(&models),
            "The models there are:\n- `gpt-big`: GPT Big. For hard problems. Effort levels: low, high.\n"
        );
        assert_eq!(offered(&[]), "");
    }
}
