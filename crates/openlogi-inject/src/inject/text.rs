//! Text through the clipboard: paste a string into the focused application,
//! read the current selection, and search the web for it.
//!
//! Pasting is how long, multi-line text reaches an application reliably:
//! typing it key by key is slow, depends on the keyboard layout, and a
//! newline would send a chat message early. Every operation here puts the
//! user's clipboard back the way it found it.

use std::thread;
use std::time::{Duration, Instant};

use openlogi_core::binding::Action;

use super::platform;

/// How long the target application gets to read a pasted clipboard before
/// the previous contents are restored. A paste is handled asynchronously by
/// the receiving window, so restoring sooner can paste the old text.
const PASTE_SETTLE: Duration = Duration::from_millis(350);

/// How long a copy may take to reach the clipboard before the selection is
/// taken to be empty.
const COPY_TIMEOUT: Duration = Duration::from_millis(600);
const COPY_POLL: Duration = Duration::from_millis(25);

/// Paste `text` into the focused application, then press Enter when
/// `submit` is set. The clipboard is restored afterwards.
///
/// Blocks for a few hundred milliseconds: call it from an action worker,
/// never the input hook.
pub fn paste_text(text: &str, submit: bool) {
    let previous = platform::clipboard_read();
    if !platform::clipboard_write(text) {
        tracing::warn!("could not place the text on the clipboard");
        return;
    }
    super::execute(&Action::Paste);
    thread::sleep(PASTE_SETTLE);
    if submit {
        match "Enter".parse() {
            Ok(enter) => platform::press_combo(&enter),
            Err(error) => tracing::warn!(%error, "Enter is not a key combo"),
        }
    }
    restore(previous);
}

/// Copy the current selection and return its text, or `None` when nothing
/// is selected. The clipboard is restored afterwards.
///
/// Blocks for up to [`COPY_TIMEOUT`]: call it from an action worker.
#[must_use]
pub fn copy_selection() -> Option<String> {
    let previous = platform::clipboard_read();
    let marker = format!(
        "\u{2063}openlogi-selection-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    );
    if !platform::clipboard_write(&marker) {
        return None;
    }
    super::execute(&Action::Copy);
    let deadline = Instant::now() + COPY_TIMEOUT;
    let mut selection = None;
    while Instant::now() < deadline {
        thread::sleep(COPY_POLL);
        if let Some(text) = platform::clipboard_read()
            && text != marker
        {
            selection = Some(text);
            break;
        }
    }
    restore(previous);
    selection.filter(|text| !text.trim().is_empty())
}

/// The clipboard's text, or `None` when it holds no text.
#[must_use]
pub fn clipboard_text() -> Option<String> {
    platform::clipboard_read()
}

/// Copy the selection and open `template` with it URL-encoded in place of
/// every `{}`. A site that takes no query in its URL gets a template without
/// `{}`: the selection is then left on the clipboard, ready to paste there.
/// With nothing selected the site still opens, so the slot also works as a
/// plain shortcut to it.
pub(super) fn search_selection(template: &str) {
    let selection = copy_selection().unwrap_or_default();
    let selection = selection.trim();
    if !template.contains("{}") && !selection.is_empty() {
        platform::clipboard_write(selection);
    }
    let url = template.replace("{}", &urlencoding::encode(selection));
    if let Err(error) = opener::open(&url) {
        tracing::warn!(%error, "could not open the search URL");
    }
}

fn restore(previous: Option<String>) {
    // An empty clipboard cannot be restored as text; leaving the pasted text
    // there is the lesser surprise.
    if let Some(previous) = previous {
        platform::clipboard_write(&previous);
    }
}

/// Read stdout of `command_line` as the clipboard text (macOS and Linux helpers).
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn command_read(command_line: &[&str]) -> Option<String> {
    let (program, args) = command_line.split_first()?;
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|error| tracing::warn!(%error, program, "clipboard helper could not start"))
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Feed `text` to `command_line`'s stdin to set the clipboard (macOS and Linux).
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn command_write(command_line: &[&str], text: &str) -> bool {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let Some((program, args)) = command_line.split_first() else {
        return false;
    };
    let Ok(mut child) = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|error| tracing::warn!(%error, program, "clipboard helper could not start"))
    else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
    child.wait().is_ok_and(|status| status.success()) && written
}
