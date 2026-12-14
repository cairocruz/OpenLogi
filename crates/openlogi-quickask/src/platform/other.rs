//! No glass window: the panel's own translucent fill is the glass.

use std::io;
use std::process::Command;

use crate::claude::shell_quote;

/// Stands in for the Windows glass window.
pub struct Glass;

impl Glass {
    pub fn new() -> Self {
        Self
    }

    /// Nothing to keep in step with the bar.
    #[expect(
        clippy::unused_self,
        reason = "the same call keeps the Windows glass under the bar"
    )]
    pub fn follow(&self, _window: &gpui::Window) {}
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
