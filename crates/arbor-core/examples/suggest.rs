//! Asks an architect what team it would want for a feature, without starting the feature, and
//! prints its answer: what the "Architect suggests" choice of a new feature shows.
//!
//! ```sh
//! cargo run -p arbor-core --example suggest -- claude . "Add a dark theme, with a test."
//! ```

use std::sync::Arc;
use std::time::Duration;

use arbor_core::Provider;
use arbor_core::claude::ClaudeCode;
use arbor_core::codex::Codex;
use arbor_core::gemini::Gemini;
use arbor_core::hub::{Change, Command, Hub, HubConfig};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(provider), Some(cwd), Some(description)) = (args.next(), args.next(), args.next())
    else {
        eprintln!("usage: suggest <claude|codex|gemini> <folder> <what should be built> [model]");
        std::process::exit(2);
    };
    let model = args.next();

    // A board of its own, thrown away afterwards: nothing here touches the application's.
    let dir = std::env::temp_dir().join(format!("arbor-suggest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder for a throwaway board");
    let providers: Vec<Arc<dyn Provider>> = vec![
        Arc::new(ClaudeCode::default()),
        Arc::new(Codex::default()),
        Arc::new(Gemini::default()),
    ];
    let hub = Hub::start(HubConfig {
        providers,
        store: dir.join("board.json"),
        default_cwd: cwd.clone(),
    });
    let mut updates = hub.subscribe();

    // The models on offer are part of what the architect is asked, so wait to know them.
    let known = async {
        loop {
            let snapshot = hub.snapshot().await.expect("the hub is running");
            let ready = snapshot
                .providers
                .iter()
                .any(|p| p.id == provider && p.status != arbor_core::ProviderStatus::Checking);
            if ready {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(60), known).await;

    hub.command(Command::SuggestTeam {
        request: 1,
        description,
        cwd,
        provider,
        model,
        effort: None,
    });
    while let Ok(update) = updates.recv().await {
        if let Change::TeamSuggested { .. } = update.change {
            println!(
                "{}",
                serde_json::to_string_pretty(&update.change).unwrap_or_default()
            );
            break;
        }
    }
    hub.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}
