//! Opening the quick-ask window ([`Action::QuickAsk`], [`Action::RepoAsk`]).
//! Pasting a library prompt lives in `openlogi_agent_core::prompt`.
//!
//! [`Action::QuickAsk`]: openlogi_core::binding::Action::QuickAsk
//! [`Action::RepoAsk`]: openlogi_core::binding::Action::RepoAsk

use std::path::PathBuf;
use std::process::Command;
use tracing::{info, warn};

/// The quick-ask window's executable, beside the agent's own.
const QUICK_ASK_EXECUTABLE: &str = "openlogi-quickask";

/// Open the quick-ask window, in repository mode when `repository` is set.
pub fn open_quick_ask(repository: bool) {
    let Some(binary) = quick_ask_binary() else {
        warn!("quick-ask window binary not found");
        return;
    };
    let mode = if repository { "repo" } else { "question" };
    match Command::new(&binary).args(["--mode", mode]).spawn() {
        Ok(_) => info!(mode, "opened the quick-ask window"),
        Err(error) => {
            warn!(%error, path = %binary.display(), "could not open the quick-ask window")
        }
    }
}

fn quick_ask_binary() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let sibling = executable.parent()?.join(format!(
        "{QUICK_ASK_EXECUTABLE}{}",
        std::env::consts::EXE_SUFFIX
    ));
    sibling.is_file().then_some(sibling)
}
