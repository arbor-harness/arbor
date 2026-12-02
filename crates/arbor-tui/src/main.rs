//! Arbor: run and watch coding agents from one terminal.

mod app;
mod render;
mod team;
mod tree_view;
mod ui;

use std::io::{self, stdout};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use arbor_core::claude::ClaudeCode;
use arbor_core::codex::Codex;
use arbor_core::gemini::Gemini;
use arbor_core::{AgentSpec, PermissionMode, Provider};
use clap::{Parser, ValueEnum};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    EventStream,
};
use crossterm::execute;
use futures::StreamExt;
use ratatui::DefaultTerminal;
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use app::App;
use team::Team;

/// Run and watch coding agents from one terminal.
///
/// Agents run through the Claude Code or Codex CLI you are already logged into, so they use
/// your subscription. Quitting stops every agent.
#[derive(Debug, Parser)]
#[command(name = "arbor", version)]
struct Cli {
    /// Send this as the first message of the first session.
    prompt: Option<String>,

    /// Directory the agents work in.
    #[arg(short = 'C', long, value_name = "DIR", default_value = ".")]
    cwd: PathBuf,

    /// Which CLI runs the agents.
    #[arg(long, value_enum, default_value_t = Runner::Claude)]
    provider: Runner,

    /// Model for new sessions, as the provider's CLI names it: "sonnet", for example.
    #[arg(short, long)]
    model: Option<String>,

    /// A team for the agent to lead: a TOML file of roles it can delegate to, each with its
    /// own model and instructions. See examples/team.toml.
    #[arg(long, value_name = "FILE")]
    team: Option<PathBuf>,

    /// What agents may do without asking first.
    #[arg(long, value_enum, default_value_t = Mode::Default)]
    permission_mode: Mode,

    /// The Claude Code executable.
    #[arg(
        long,
        env = "ARBOR_CLAUDE_BIN",
        value_name = "PATH",
        default_value = "claude"
    )]
    claude_bin: PathBuf,

    /// The Codex executable.
    #[arg(
        long,
        env = "ARBOR_CODEX_BIN",
        value_name = "PATH",
        default_value = "codex"
    )]
    codex_bin: PathBuf,

    /// The Antigravity CLI's executable, which Gemini runs through.
    #[arg(
        long,
        env = "ARBOR_GEMINI_BIN",
        value_name = "PATH",
        default_value = "agy"
    )]
    gemini_bin: PathBuf,

    /// An extra setting for Codex, as its own `-c` option takes it. Repeat for several.
    #[arg(long = "codex-config", value_name = "KEY=VALUE")]
    codex_config: Vec<String>,

    /// Let agents be billed per token: Claude Code may see ANTHROPIC_API_KEY, Codex may run
    /// while logged in with an API key, and Antigravity may see GEMINI_API_KEY. By default only
    /// a subscription login is used.
    #[arg(long)]
    allow_api_key: bool,

    /// Save each agent's raw protocol output into this directory, for debugging.
    #[arg(long, value_name = "DIR")]
    wire_log: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Runner {
    Claude,
    Codex,
    Gemini,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Mode {
    /// Follow your Claude Code settings; everything else is asked for.
    Default,
    /// Allow file edits without asking.
    AcceptEdits,
    /// Read-only planning.
    Plan,
    /// Never ask. Only for sandboxes.
    Bypass,
}

fn main() -> ExitCode {
    match start(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("arbor: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn start(cli: Cli) -> anyhow::Result<()> {
    let cwd = cli
        .cwd
        .canonicalize()
        .with_context(|| format!("working directory {}", cli.cwd.display()))?;
    if let Some(dir) = &cli.wire_log {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }

    let provider: Arc<dyn Provider> = match cli.provider {
        Runner::Claude => Arc::new(ClaudeCode {
            binary: cli.claude_bin,
            subscription_only: !cli.allow_api_key,
            wire_log_dir: cli.wire_log,
            ..ClaudeCode::default()
        }),
        Runner::Codex => Arc::new(Codex {
            binary: cli.codex_bin,
            subscription_only: !cli.allow_api_key,
            wire_log_dir: cli.wire_log,
            config: cli.codex_config,
            ..Codex::default()
        }),
        Runner::Gemini => Arc::new(Gemini {
            binary: cli.gemini_bin,
            subscription_only: !cli.allow_api_key,
            wire_log_dir: cli.wire_log,
            ..Gemini::default()
        }),
    };
    let team = match &cli.team {
        Some(path) => Team::load(path)?,
        None => Team::default(),
    };
    let spec = AgentSpec {
        // The command line outranks the team file.
        model: cli.model.or_else(|| team.architect_model.clone()),
        instructions: team.architect_instructions.clone(),
        team: team.roles,
        permission_mode: match cli.permission_mode {
            Mode::Default => PermissionMode::Default,
            Mode::AcceptEdits => PermissionMode::AcceptEdits,
            Mode::Plan => PermissionMode::Plan,
            Mode::Bypass => PermissionMode::Bypass,
        },
        ..AgentSpec::new(cwd)
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        // Before any agent starts: without a terminal there is nothing to run them from.
        let mut terminal = init_terminal().context("this needs an interactive terminal")?;
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let mut app = App::new(provider, spec, events_tx);
        app.new_session();
        if let Some(prompt) = &cli.prompt {
            app.send_message(prompt);
        }
        let result = run(&mut terminal, &mut app, events_rx).await;
        restore_terminal();
        result
    });
    // Agents that were closed moments ago may still be stopping.
    runtime.shutdown_timeout(Duration::from_secs(2));
    result
}

async fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    mut agent_events: mpsc::UnboundedReceiver<app::SessionEvent>,
) -> anyhow::Result<()> {
    let mut terminal_events = EventStream::new();
    let mut ticks = tokio::time::interval(Duration::from_millis(100));
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut stop = StopSignals::new()?;

    // Once the terminal is gone (window closed, SIGHUP) there is nothing to draw on, but the
    // agents still have to be stopped before leaving.
    let mut terminal_alive = true;
    let mut redraw = true;
    while !app.finished() {
        if redraw && terminal_alive {
            terminal.draw(|frame| ui::draw(frame, app))?;
        }
        redraw = true;
        tokio::select! {
            event = terminal_events.next(), if terminal_alive => match event {
                Some(Ok(event)) => app.on_terminal_event(event),
                Some(Err(_)) | None => {
                    terminal_alive = false;
                    app.begin_quit();
                }
            },
            Some((session, event)) = agent_events.recv() => {
                app.on_agent_event(session, event);
                // Streaming output arrives in bursts; take what is ready before redrawing.
                while let Ok((session, event)) = agent_events.try_recv() {
                    app.on_agent_event(session, event);
                }
            }
            _ = ticks.tick() => redraw = app.on_tick(),
            hangup = stop.recv() => {
                terminal_alive &= !hangup;
                app.begin_quit();
            }
        }
    }
    Ok(())
}

/// Requests from outside to stop: SIGTERM, or SIGHUP when the terminal goes away.
struct StopSignals {
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(unix)]
    hangup: tokio::signal::unix::Signal,
}

impl StopSignals {
    fn new() -> io::Result<Self> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Ok(Self {
                terminate: signal(SignalKind::terminate())?,
                hangup: signal(SignalKind::hangup())?,
            })
        }
        #[cfg(not(unix))]
        Ok(Self {})
    }

    /// Waits for a stop request. Returns whether the terminal went away with it.
    async fn recv(&mut self) -> bool {
        #[cfg(unix)]
        tokio::select! {
            _ = self.terminate.recv() => false,
            _ = self.hangup.recv() => true,
        }
        #[cfg(not(unix))]
        std::future::pending::<bool>().await
    }
}

fn init_terminal() -> io::Result<DefaultTerminal> {
    // Raw mode and the alternate screen, with a panic hook that undoes both.
    let terminal = ratatui::try_init()?;
    if let Err(error) = execute!(stdout(), EnableMouseCapture, EnableBracketedPaste) {
        restore_terminal();
        return Err(error);
    }
    let restore = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(stdout(), DisableMouseCapture, DisableBracketedPaste);
        restore(info);
    }));
    Ok(terminal)
}

fn restore_terminal() {
    let _ = execute!(stdout(), DisableMouseCapture, DisableBracketedPaste);
    let _ = ratatui::try_restore();
}
