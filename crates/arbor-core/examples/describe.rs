//! Prints what each CLI says about itself on this machine: whether it is installed, who is
//! signed in, and the models and effort levels it offers. What the application shows comes
//! from exactly this.
//!
//! ```sh
//! cargo run -p arbor-core --example describe
//! ```

use arbor_core::Provider;
use arbor_core::claude::ClaudeCode;
use arbor_core::codex::Codex;
use arbor_core::gemini::Gemini;

#[tokio::main]
async fn main() {
    let providers: [Box<dyn Provider>; 3] = [
        Box::new(ClaudeCode::default()),
        Box::new(Codex::default()),
        Box::new(Gemini::default()),
    ];
    for provider in providers {
        let info = provider.describe().await;
        println!(
            "{}",
            serde_json::to_string_pretty(&info).unwrap_or_default()
        );
    }
}
