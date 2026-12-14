//! No glass: the panel's own translucent fill stands in for it.

use std::io;
use std::process::Command;

use super::GlassKind;
use crate::claude::shell_quote;

/// Stands in for the Windows glass: there is none here.
pub struct Glass;

impl Glass {
    pub fn new(_window: &gpui::Window) -> Self {
        Self
    }

    /// The panel's own fill stands in for the glass.
    #[expect(
        clippy::unused_self,
        reason = "the same call tells the Windows glass apart"
    )]
    pub fn kind(&self) -> GlassKind {
        GlassKind::Absent
    }

    /// Nothing to keep in step with the bar.
    #[expect(
        clippy::unused_self,
        reason = "the same call keeps the Windows glass under the bar"
    )]
    pub fn follow(&self, _window: &gpui::Window) {}

    /// Nothing to tint: the panel's fill carries the shade.
    #[expect(clippy::unused_self, reason = "the same call tints the Windows glass")]
    pub fn set_shade(&self, _shade: u8) {}
}

/// The window already has no system frame here.
pub fn frameless(_window: &gpui::Window, _cx: &mut gpui::App) {}

/// Run `command` through `launcher` in a terminal window of its own.
pub fn open_terminal(launcher: &[String], command: &str) -> io::Result<()> {
    if launcher.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "nenhum launcher em [quick_ask]",
        ));
    }
    if cfg!(target_os = "macos") {
        // Terminal runs one shell line, in a new window.
        let line = launcher
            .iter()
            .map(String::as_str)
            .chain([command])
            .map(shell_quote)
            .collect::<Vec<_>>()
            .join(" ");
        let line = line.replace('\\', "\\\\").replace('"', "\\\"");
        Command::new("osascript")
            .arg("-e")
            .arg(format!(
                "tell application \"Terminal\" to activate\ntell application \"Terminal\" to do script \"{line}\""
            ))
            .spawn()
            .map(drop)
    } else {
        Command::new("x-terminal-emulator")
            .arg("-e")
            .args(launcher)
            .arg(command)
            .spawn()
            .map(drop)
    }
}
