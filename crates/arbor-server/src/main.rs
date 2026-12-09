//! Arbor in a browser tab: the same application the desktop window shows, served on this
//! machine only. Useful for developing the interface, and for running Arbor on a machine
//! without a display.
//!
//! Whoever can reach this server can run agents, and agents can run commands. So it listens on
//! the loopback address only and every connection must present the token printed at startup.
//!
//! `arbor-server run` serves nothing: it does one task in a folder with nobody there, and
//! exits when the task is over. See [`once`].

mod once;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use arbor_core::Provider;
use arbor_core::claude::ClaudeCode;
use arbor_core::codex::Codex;
use arbor_core::gemini::Gemini;
use arbor_core::hub::{Hub, HubConfig};
use arbor_server::{Callers, Served, Ui, random_token};
use clap::Parser;

/// The CLIs that run agents, and whether they may be billed per token.
#[derive(Debug, clap::Args)]
struct Clis {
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
    /// while logged in with an API key instead of a ChatGPT account, and Antigravity may see
    /// GEMINI_API_KEY.
    #[arg(long)]
    allow_api_key: bool,
}

impl Clis {
    fn providers(self) -> Vec<Arc<dyn Provider>> {
        vec![
            Arc::new(ClaudeCode {
                binary: self.claude_bin,
                subscription_only: !self.allow_api_key,
                ..ClaudeCode::default()
            }),
            Arc::new(Codex {
                binary: self.codex_bin,
                subscription_only: !self.allow_api_key,
                config: self.codex_config,
                ..Codex::default()
            }),
            Arc::new(Gemini {
                binary: self.gemini_bin,
                subscription_only: !self.allow_api_key,
                ..Gemini::default()
            }),
        ]
    }
}

#[derive(Debug, clap::Subcommand)]
enum Action {
    /// Do one task in a folder with nobody there, and exit when it is over: 0 when the
    /// architect handed the work over, 124 when its time ran out, 1 otherwise.
    Run(once::Args),
}

/// Serve Arbor to a browser on this machine.
#[derive(Debug, Parser)]
#[command(name = "arbor-server", version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    action: Option<Action>,

    /// Port to listen on, on 127.0.0.1 only.
    #[arg(long, default_value_t = 4317)]
    port: u16,

    /// The built interface to serve (the `dist` folder of `desktop`).
    #[arg(long, value_name = "DIR", default_value = "desktop/dist")]
    ui: PathBuf,

    /// Folder offered for new features.
    #[arg(short = 'C', long, value_name = "DIR", default_value = ".")]
    cwd: PathBuf,

    /// File the board is saved in.
    #[arg(long, value_name = "FILE", default_value = "arbor-board.json")]
    board: PathBuf,

    #[command(flatten)]
    clis: Clis,

    /// Use this access token instead of a random one. For scripted use on a trusted machine.
    #[arg(
        long,
        env = "ARBOR_TOKEN",
        value_name = "TOKEN",
        hide_env_values = true
    )]
    token: Option<String>,

    /// Also accept connections from the interface's development server at this origin,
    /// e.g. http://localhost:5173.
    #[arg(long, value_name = "ORIGIN")]
    dev_origin: Option<String>,

    /// Where dictation keeps its speech model and settings. Dictation records from this
    /// machine's microphone, which is the machine the browser is on.
    #[cfg(feature = "dictation")]
    #[arg(long, value_name = "DIR")]
    speech_dir: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> anyhow::Result<std::process::ExitCode> {
    let cli = Cli::parse();
    if let Some(Action::Run(args)) = cli.action {
        return once::main(args).await;
    }
    let cwd = cli
        .cwd
        .canonicalize()
        .with_context(|| format!("folder {}", cli.cwd.display()))?;
    let token = match cli.token {
        Some(token) if token.len() >= 16 => token,
        Some(_) => anyhow::bail!("--token must be at least 16 characters"),
        None => random_token()?,
    };

    let providers = cli.clis.providers();
    let hub = Hub::start(HubConfig {
        providers,
        store: cli.board,
        default_cwd: cwd.display().to_string(),
    });

    let mut origins = vec![
        format!("http://127.0.0.1:{}", cli.port),
        format!("http://localhost:{}", cli.port),
    ];
    origins.extend(cli.dev_origin);
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let served = Served::new(
        hub.clone(),
        token.clone(),
        Callers::Origins(origins),
        Ui::Folder(cli.ui),
        stopped,
    );
    #[cfg(feature = "dictation")]
    let served = served.with_voice(arbor_voice::Voice::start(
        arbor_voice::VoiceConfig::on_this_machine(
            cli.speech_dir.unwrap_or_else(arbor_voice::default_dir),
        ),
    ));

    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, cli.port));
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("listening on {address}"))?;
    println!("Arbor is at http://{address}/#token={token}");
    println!("Keep that link to yourself: it controls agents that can run commands here.");

    tokio::spawn(async move {
        stop_signal().await;
        let _ = stop.send(true);
    });
    arbor_server::run(listener, Arc::new(served)).await?;
    hub.shutdown().await;
    Ok(std::process::ExitCode::SUCCESS)
}

async fn stop_signal() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate()).expect("signal handler");
        tokio::select! {
            _ = interrupt => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = interrupt.await;
}
