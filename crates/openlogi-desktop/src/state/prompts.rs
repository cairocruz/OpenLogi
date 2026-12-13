//! The prompt library the Prompts settings page edits.

use super::events::StateEvents;
use super::{AppState, StateEvent};
use openlogi_core::config::PromptLibrary;

impl AppState {
    /// The configured prompt library, in the user's order.
    #[must_use]
    pub fn prompt_library(&self) -> &PromptLibrary {
        &self.config.prompts
    }

    /// Replace the prompt library, refill the Actions Ring prompt fans with
    /// its favorites, and hand the result to the agent.
    pub fn commit_prompts(&mut self, library: PromptLibrary) -> StateEvents {
        if self.config.prompts == library {
            return StateEvent::SettingsChanged.into();
        }
        self.config.edit(|config| {
            config.prompts = library;
            config.sync_prompt_fans();
        });
        self.persist_and_reload("prompt library");
        StateEvent::SettingsChanged.into()
    }
}
