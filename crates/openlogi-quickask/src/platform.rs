//! Window chrome the toolkit leaves to the platform, and opening a terminal.
//!
//! On Windows the bar is two windows. The toolkit's own window is fully
//! see-through and paints the bar: rounded corners, border and shadow. Under
//! it sits a plain system window holding the frosted glass. Windows blurs
//! only behind a window with its own 8 px corners and ignores any shape cut
//! into it, so the glass stops [`GLASS_INSET`] inside the bar, where those
//! corners fit within the bar's curve; a rim on the bar covers that strip.
//! Elsewhere the panel's own translucent fill stands in for the glass.

/// Room around the panel, inside the window, for the panel's shadow.
pub const SHADOW_MARGIN: f32 = 24.0;
/// The panel's corner radius.
pub const PANEL_RADIUS: f32 = 22.0;
/// How far inside the panel's edge the glass stops: the least inset at which
/// an 8 px corner fits inside a [`PANEL_RADIUS`] one, rounded up.
#[cfg_attr(
    not(target_os = "windows"),
    expect(dead_code, reason = "only the Windows glass window is inset")
)]
pub const GLASS_INSET: f32 = 5.0;
/// Whether a glass window blurs what is behind the bar.
pub const HAS_GLASS: bool = cfg!(target_os = "windows");

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::{Glass, frameless, open_terminal};

#[cfg(not(target_os = "windows"))]
mod other;
#[cfg(not(target_os = "windows"))]
pub use other::{Glass, frameless, open_terminal};
