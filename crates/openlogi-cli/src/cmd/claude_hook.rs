//! `openlogi claude-hook` — pass one Claude Code hook event to the agent,
//! which shows it on keyboards set to the Claude Code lighting theme.
//!
//! Claude Code runs this from its hooks, with the event's JSON on stdin. It
//! prints nothing, because Claude reads a `UserPromptSubmit` hook's output as
//! context, and it always exits successfully, because some exit statuses
//! block the prompt: a keyboard that cannot light up must never get in
//! Claude Code's way.

use std::io::Read as _;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, ValueEnum};
use openlogi_ipc::ClaudeHookEvent;
use serde::Deserialize;
use tarpc::context;
use tracing::debug;

use crate::agent;

/// Options for `openlogi claude-hook`.
#[derive(Debug, Args)]
pub struct ClaudeHookArgs {
    /// Report this event instead of reading a hook's JSON from stdin, to try
    /// the theme by hand.
    #[arg(long, value_enum)]
    event: Option<HookEvent>,
    /// The session a hand-made event belongs to.
    #[arg(long, default_value = "manual", requires = "event")]
    session: String,
}

/// The events `--event` can report, by what they show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum HookEvent {
    /// A session began: at rest.
    Start,
    /// A prompt was sent: at work.
    Prompt,
    /// A tool call waits for permission.
    Permission,
    /// A tool call finished: at work again.
    Tool,
    /// The turn finished.
    Stop,
    /// The turn ended on an API error.
    Failure,
    /// The turn was interrupted, or the prompt waits for the user.
    Idle,
    /// The session ended.
    End,
}

impl From<HookEvent> for ClaudeHookEvent {
    fn from(event: HookEvent) -> Self {
        match event {
            HookEvent::Start => Self::SessionStart,
            HookEvent::Prompt => Self::Prompt,
            HookEvent::Permission => Self::Permission,
            HookEvent::Tool => Self::ToolDone,
            HookEvent::Stop => Self::Stop,
            HookEvent::Failure => Self::Failure,
            HookEvent::Idle => Self::Idle,
            HookEvent::End => Self::SessionEnd,
        }
    }
}

/// The fields of a hook's input this command reads; Claude Code sends many
/// more.
#[derive(Debug, Deserialize)]
struct HookInput {
    session_id: String,
    hook_event_name: String,
    #[serde(default)]
    notification_type: Option<String>,
}

impl HookInput {
    /// The event this hook reports, or `None` for one the theme ignores.
    fn event(&self) -> Option<ClaudeHookEvent> {
        Some(match self.hook_event_name.as_str() {
            "SessionStart" => ClaudeHookEvent::SessionStart,
            "UserPromptSubmit" => ClaudeHookEvent::Prompt,
            "PermissionRequest" => ClaudeHookEvent::Permission,
            "PostToolUse" | "PostToolUseFailure" => ClaudeHookEvent::ToolDone,
            "Stop" => ClaudeHookEvent::Stop,
            "StopFailure" => ClaudeHookEvent::Failure,
            "Interrupt" => ClaudeHookEvent::Idle,
            // Register the hook with the `idle_prompt` matcher. A permission
            // prompt's notification comes seconds after its own hook, and
            // must not end it.
            "Notification"
                if self
                    .notification_type
                    .as_deref()
                    .is_none_or(|kind| kind == "idle_prompt") =>
            {
                ClaudeHookEvent::Idle
            }
            "SessionEnd" => ClaudeHookEvent::SessionEnd,
            _ => return None,
        })
    }
}

/// Report the event, and log rather than surface every failure.
pub async fn run(args: ClaudeHookArgs) {
    let at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    let (session, event) = match args.event {
        Some(event) => (args.session, event.into()),
        None => match read_hook() {
            Some(hook) => hook,
            None => return,
        },
    };
    match agent::connect().await {
        Ok(client) => {
            if let Err(failure) =
                agent::call(client.claude_hook(context::current(), session, event, at_ms)).await
            {
                debug!(?failure, ?event, "the agent did not take the hook");
            }
        }
        Err(error) => debug!(%error, ?event, "no agent to take the hook"),
    }
}

/// The session and event of the hook on stdin, or `None` for input that is
/// not one or an event the theme ignores.
fn read_hook() -> Option<(String, ClaudeHookEvent)> {
    let mut text = String::new();
    if let Err(error) = std::io::stdin().read_to_string(&mut text) {
        debug!(%error, "could not read the hook input");
        return None;
    }
    let input: HookInput = serde_json::from_str(&text)
        .inspect_err(|error| debug!(%error, "the hook input is not a Claude Code hook"))
        .ok()?;
    let event = input.event()?;
    Some((input.session_id, event))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(json: &str) -> Option<ClaudeHookEvent> {
        serde_json::from_str::<HookInput>(json)
            .expect("hook input")
            .event()
    }

    #[test]
    fn each_hook_the_theme_follows_maps_to_its_event() {
        for (name, expected) in [
            ("SessionStart", ClaudeHookEvent::SessionStart),
            ("UserPromptSubmit", ClaudeHookEvent::Prompt),
            ("PermissionRequest", ClaudeHookEvent::Permission),
            ("PostToolUse", ClaudeHookEvent::ToolDone),
            ("PostToolUseFailure", ClaudeHookEvent::ToolDone),
            ("Stop", ClaudeHookEvent::Stop),
            ("StopFailure", ClaudeHookEvent::Failure),
            ("Interrupt", ClaudeHookEvent::Idle),
            ("SessionEnd", ClaudeHookEvent::SessionEnd),
        ] {
            let json = format!(r#"{{"session_id":"s","hook_event_name":"{name}"}}"#);
            assert_eq!(event(&json), Some(expected), "{name}");
        }
        assert_eq!(
            event(r#"{"session_id":"s","hook_event_name":"PreCompact"}"#),
            None
        );
    }

    #[test]
    fn only_the_idle_notification_rests() {
        assert_eq!(
            event(r#"{"session_id":"s","hook_event_name":"Notification"}"#),
            Some(ClaudeHookEvent::Idle),
            "a hook registered with the idle_prompt matcher"
        );
        assert_eq!(
            event(
                r#"{"session_id":"s","hook_event_name":"Notification","notification_type":"idle_prompt"}"#
            ),
            Some(ClaudeHookEvent::Idle)
        );
        assert_eq!(
            event(
                r#"{"session_id":"s","hook_event_name":"Notification","notification_type":"permission_prompt"}"#
            ),
            None
        );
    }

    #[test]
    fn the_fields_it_does_not_use_are_ignored() {
        let input: HookInput = serde_json::from_str(
            r#"{"session_id":"abc","hook_event_name":"UserPromptSubmit","prompt":"hi","cwd":"/x"}"#,
        )
        .expect("hook input with more fields");
        assert_eq!(input.session_id, "abc");
        assert_eq!(input.event(), Some(ClaudeHookEvent::Prompt));
    }
}
