//! `arbor-server run`: one task, done in a folder with nobody there.
//!
//! A program that measures coding agents hands each one a folder and a task, waits for it to
//! exit, and then looks at the folder. This is Arbor's side of that: it starts the hub with a
//! board of its own, runs the task as [`arbor_core::unattended`] has it, says what happens on
//! standard error as it goes, and exits with how it ended. Nothing is served and no window or
//! browser is opened.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context;
use arbor_core::board::TeamDesign;
use arbor_core::hub::{Hub, HubConfig};
use arbor_core::unattended::{self, Task};
use serde::Deserialize;

use crate::Clis;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// The task, word for word, or with a leading @ the file it is written in.
    #[arg(long, value_name = "TEXT|@FILE")]
    task: String,

    /// The folder to do it in. The agents work in this folder itself, never in a copy.
    #[arg(short = 'C', long, value_name = "DIR", default_value = ".")]
    cwd: PathBuf,

    /// Which CLI runs it: claude, codex or gemini. Without it, the one the team file names,
    /// and with no team file, claude.
    #[arg(long, value_name = "NAME")]
    provider: Option<String>,

    /// The model the architect runs on, as its CLI names it. Without it, the CLI's own choice.
    #[arg(long, value_name = "NAME")]
    model: Option<String>,

    /// How hard the architect thinks, in its CLI's own words.
    #[arg(long, value_name = "LEVEL")]
    effort: Option<String>,

    /// A team to give the architect: a JSON file holding a team as the board keeps one, or a
    /// workflow, which is a team under a name. Without it the architect brings in what help
    /// it sees fit, as for a feature made with no team.
    #[arg(long, value_name = "FILE", conflicts_with = "bare")]
    team: Option<PathBuf>,

    /// Leave the one agent as its CLI has it: none of Arbor's tools, nothing said on top of
    /// the CLI's own system prompt, no helpers. For measuring what Arbor adds.
    #[arg(long)]
    bare: bool,

    /// Stop it after this long and exit with 124: seconds, or a number with s, m or h.
    #[arg(long, value_name = "TIME", value_parser = time)]
    timeout: Option<Duration>,

    /// Write how it went here as JSON: the result, how long it took, the models, and the
    /// tokens and their cost by model and by agent.
    #[arg(long, value_name = "FILE")]
    report: Option<PathBuf>,

    /// Where to keep the board and the history of this run. Without it they are kept in a
    /// folder of their own under the system's temporary folder, and removed afterwards.
    #[arg(long, value_name = "DIR")]
    state: Option<PathBuf>,

    #[command(flatten)]
    clis: Clis,
}

/// A length of time as it is typed: "900", "900s", "15m", "2h".
fn time(text: &str) -> Result<Duration, String> {
    let text = text.trim();
    let (number, each) = match text.chars().last() {
        Some('s') => (&text[..text.len() - 1], 1),
        Some('m') => (&text[..text.len() - 1], 60),
        Some('h') => (&text[..text.len() - 1], 3600),
        _ => (text, 1),
    };
    let number: u64 = number.trim().parse().map_err(|_| {
        format!("\"{text}\" is not a time: give seconds, or a number with s, m or h")
    })?;
    match number.checked_mul(each) {
        Some(0) | None => Err(format!("\"{text}\" is not a time that can be waited for")),
        Some(seconds) => Ok(Duration::from_secs(seconds)),
    }
}

/// A team file: a team by itself, or a workflow, which has its team under `team`.
#[derive(Deserialize)]
#[serde(untagged)]
enum TeamFile {
    Workflow { team: TeamDesign },
    Team(TeamDesign),
}

fn read_team(path: &Path) -> anyhow::Result<TeamDesign> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("the team file {}", path.display()))?;
    let team = match serde_json::from_str(&text)
        .with_context(|| format!("the team file {} is not a team", path.display()))?
    {
        TeamFile::Workflow { team } | TeamFile::Team(team) => team,
    };
    // A team that uses agents from the library names them by their number on the board it
    // came from, which this run's board does not have.
    anyhow::ensure!(
        team.library.is_empty(),
        "the team file {} uses agents from the library, which a run of one task has none of: \
         write them out as workers",
        path.display()
    );
    Ok(team)
}

fn read_task(task: &str) -> anyhow::Result<String> {
    let text = match task.strip_prefix('@') {
        Some(file) => std::fs::read_to_string(file).with_context(|| format!("the task {file}"))?,
        None => task.to_owned(),
    };
    anyhow::ensure!(!text.trim().is_empty(), "the task is empty");
    Ok(text)
}

/// A folder of this run's own under the system's temporary one.
fn own_folder() -> anyhow::Result<PathBuf> {
    let name = format!("arbor-run-{}", &arbor_server::random_token()?[..16]);
    Ok(std::env::temp_dir().join(name))
}

pub async fn main(args: Args) -> anyhow::Result<ExitCode> {
    let brief = read_task(&args.task)?;
    let cwd = args
        .cwd
        .canonicalize()
        .with_context(|| format!("folder {}", args.cwd.display()))?;
    let mut team = match &args.team {
        Some(path) => read_team(path)?,
        None => TeamDesign::default(),
    };
    if let Some(provider) = args.provider {
        team.provider = provider;
    }
    if args.model.is_some() {
        team.architect_model = args.model;
    }
    if args.effort.is_some() {
        team.architect_effort = args.effort;
    }
    // A workflow may be set to have its architect pick another before it starts. Here the
    // team is the one that was given.
    team.choose_workflow = false;

    let (state, ours) = match args.state {
        Some(state) => (state, false),
        None => (own_folder()?, true),
    };
    std::fs::create_dir_all(&state).with_context(|| format!("folder {}", state.display()))?;
    let state = state.canonicalize()?;

    // A CLI handed a key, or a subscription's token, in its environment may say nobody is
    // signed in and work all the same.
    let try_signed_out = args.clis.allow_api_key
        || std::env::var_os("CLAUDE_CODE_OAUTH_TOKEN").is_some_and(|token| !token.is_empty());
    let hub = Hub::start(HubConfig {
        providers: args.clis.providers(),
        store: state.join("board.json"),
        default_cwd: cwd.display().to_string(),
    });
    let task = Task {
        brief,
        cwd: cwd.display().to_string(),
        team,
        bare: args.bare,
        timeout: args.timeout,
        try_signed_out,
    };
    let mut told = |line: &str| eprintln!("{line}");
    let report = tokio::select! {
        report = unattended::run(&hub, task, &mut told) => Some(report),
        () = crate::stop_signal() => None,
    };
    hub.shutdown().await;
    if ours {
        let _ = std::fs::remove_dir_all(&state);
    }
    let Some(report) = report else {
        eprintln!("arbor: stopped before the task was over");
        return Ok(ExitCode::from(130));
    };

    if let Some(path) = &args.report {
        let json = serde_json::to_string_pretty(&report)?;
        std::fs::write(path, json + "\n")
            .with_context(|| format!("the report {}", path.display()))?;
    }
    match &report.problem {
        Some(why) => eprintln!("arbor: {:?}: {why}", report.result),
        None => eprintln!(
            "arbor: finished in {} s, {} agents",
            report.duration_ms / 1000,
            report.agents
        ),
    }
    Ok(ExitCode::from(report.result.exit_code()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_seconds_or_a_number_with_its_unit() {
        assert_eq!(time("900"), Ok(Duration::from_secs(900)));
        assert_eq!(time("90s"), Ok(Duration::from_secs(90)));
        assert_eq!(time("15m"), Ok(Duration::from_secs(900)));
        assert_eq!(time("2h"), Ok(Duration::from_secs(7200)));
        assert!(time("0").is_err());
        assert!(time("soon").is_err());
        assert!(time("").is_err());
    }

    #[test]
    fn a_team_file_is_a_team_or_a_workflow_with_one() {
        let dir = std::env::temp_dir().join(format!(
            "arbor-team-{}",
            &arbor_server::random_token().unwrap()[..12]
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let worker = r#"{"name":"tester","description":"Runs the tests.","instructions":"Run them.","model":null}"#;
        let team = format!(r#"{{"provider":"codex","workers":[{worker}]}}"#);
        let alone = dir.join("team.json");
        std::fs::write(&alone, &team).unwrap();
        let named = dir.join("workflow.json");
        std::fs::write(
            &named,
            format!(
                r#"{{"id":3,"name":"Build and test","description":"For code.","team":{team}}}"#
            ),
        )
        .unwrap();
        for file in [&alone, &named] {
            let team = read_team(file).unwrap();
            assert_eq!(team.provider, "codex");
            assert_eq!(team.workers[0].name, "tester");
        }
        // One that leans on a library this run does not have is refused, with why.
        let leaning = dir.join("leaning.json");
        std::fs::write(&leaning, r#"{"provider":"claude","library":[4]}"#).unwrap();
        assert!(
            read_team(&leaning)
                .unwrap_err()
                .to_string()
                .contains("library")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
