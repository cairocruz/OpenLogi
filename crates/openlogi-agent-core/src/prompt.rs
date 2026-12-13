//! Pasting a library prompt into the focused application
//! ([`Action::InsertPrompt`]).
//!
//! [`Action::InsertPrompt`]: openlogi_core::binding::Action::InsertPrompt

use std::time::Duration;

use openlogi_core::config::Prompt;
use tracing::{info, warn};

/// How long the Actions Ring window gets to close before a prompt is pasted,
/// so the paste and the selection copy reach the application under it.
const RING_CLOSE_SETTLE: Duration = Duration::from_millis(150);

/// Paste `prompt` into the focused application on a worker thread, filling
/// its selection and clipboard placeholders first.
pub fn insert_prompt(prompt: Prompt) {
    let spawned = std::thread::Builder::new()
        .name("openlogi-insert-prompt".into())
        .spawn(move || {
            std::thread::sleep(RING_CLOSE_SETTLE);
            let selection = if prompt.uses_selection() {
                openlogi_inject::copy_selection().unwrap_or_default()
            } else {
                String::new()
            };
            let clipboard = if prompt.uses_clipboard() {
                openlogi_inject::clipboard_text().unwrap_or_default()
            } else {
                String::new()
            };
            let text = prompt.render(selection.trim(), clipboard.trim());
            openlogi_inject::paste_text(&text, prompt.submit);
            info!(id = %prompt.id, "inserted prompt");
        });
    if let Err(error) = spawned {
        warn!(%error, "could not start the prompt worker");
    }
}
