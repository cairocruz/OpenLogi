//! `openlogi claude-hook` — pass one Claude Code hook event to the agent,
//! which shows it on keyboards set to the Claude Code lighting theme.
//!
//! Claude Code runs this from its hooks, with the event's JSON on stdin. It
//! prints nothing, because Claude reads a `UserPromptSubmit` hook's output as
//! context, and it always exits successfully, because some exit statuses
//! block the prompt: a keyboard that cannot light up must never get in
//! Claude Code's way. Claude Code shows a background hook's output nowhere,
//! so a hook the agent did not take is noted in [`NOTES`] instead.

use std::fmt::Display;
use std::fs::OpenOptions;
use std::io::{Read as _, Write as _};
use std::path::Path;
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
                agent::call(client.claude_hook(context::current(), session.clone(), event, at_ms))
                    .await
            {
                debug!(?failure, ?event, "the agent did not take the hook");
                note(
                    event,
                    &session,
                    &format_args!("the agent did not take it: {failure:?}"),
                );
            }
        }
        Err(error) => {
            debug!(%error, ?event, "no agent to take the hook");
            note(
                event,
                &session,
                &format_args!("no agent to take it: {error}"),
            );
        }
    }
}

/// The file, in the state directory beside the agent's log, that holds a
/// line for each hook the agent did not take.
const NOTES: &str = "claude-hook.log";
/// The size past which the notes start over.
const NOTES_CAP: u64 = 64 * 1024;

/// Note that `event` of `session` did not reach the agent, and `why`.
fn note(event: ClaudeHookEvent, session: &str, why: &dyn Display) {
    match openlogi_core::paths::state_dir() {
        Ok(dir) => note_in(&dir, SystemTime::now(), event, session, why),
        Err(error) => debug!(%error, "no state directory to note the hook in"),
    }
}

fn note_in(dir: &Path, at: SystemTime, event: ClaudeHookEvent, session: &str, why: &dyn Display) {
    let path = dir.join(NOTES);
    let start_over = std::fs::metadata(&path).is_ok_and(|notes| notes.len() > NOTES_CAP);
    let mut options = OpenOptions::new();
    if start_over {
        options.write(true).truncate(true);
    } else {
        options.append(true);
    }
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| options.create(true).open(&path))
        .and_then(|mut notes| {
            writeln!(
                notes,
                "{} {event:?} session {} — {why}",
                humantime::format_rfc3339_seconds(at),
                session.get(..8).unwrap_or(session),
            )
        });
    if let Err(error) = written {
        debug!(%error, "could not note the hook");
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

    #[test]
    fn a_hook_the_agent_did_not_take_is_noted_with_its_time_and_reason() {
        let dir = tempfile::tempdir().expect("temp dir");
        let at = UNIX_EPOCH + std::time::Duration::from_secs(1_766_500_000);
        note_in(
            dir.path(),
            at,
            ClaudeHookEvent::Stop,
            "0d3f9a2c-5be1-4c55",
            &"no agent to take it: refused",
        );
        note_in(dir.path(), at, ClaudeHookEvent::Prompt, "s1", &"timed out");
        let notes = std::fs::read_to_string(dir.path().join(NOTES)).expect("notes");
        assert_eq!(
            notes,
            "2025-12-23T14:26:40Z Stop session 0d3f9a2c — no agent to take it: refused\n\
             2025-12-23T14:26:40Z Prompt session s1 — timed out\n"
        );
    }

    #[test]
    fn the_notes_start_over_past_their_cap() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(NOTES);
        let full = usize::try_from(NOTES_CAP + 1).expect("cap fits");
        std::fs::write(&path, "x".repeat(full)).expect("old notes");
        note_in(
            dir.path(),
            UNIX_EPOCH,
            ClaudeHookEvent::Stop,
            "s1",
            &"timed out",
        );
        let notes = std::fs::read_to_string(&path).expect("notes");
        assert_eq!(notes, "1970-01-01T00:00:00Z Stop session s1 — timed out\n");
    }
}
