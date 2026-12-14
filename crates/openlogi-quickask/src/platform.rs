//! Window chrome the toolkit leaves to the platform, and opening a terminal.
//!
//! The toolkit's window is fully see-through and paints the bar itself:
//! rounded corners, border and shadow. On Windows the frosted glass goes
//! under the panel in one of two forms. Where Windows lends a Win32 window
//! its host backdrop (Windows 11), it is a composition layer in the bar's
//! own window, cut to the panel's shape. Elsewhere it is a plain system
//! window under the bar; Windows blurs only behind a whole window with its
//! own 8 px corners and ignores any shape cut into it, so that glass stops
//! [`GLASS_INSET`] inside the panel, where those corners fit within the
//! panel's curve, and a rim on the panel covers the strip. Without glass,
//! the panel's own translucent fill stands in for it.

/// Room around the panel, inside the window, for the panel's shadow.
pub const SHADOW_MARGIN: f32 = 24.0;
/// The panel's corner radius.
pub const PANEL_RADIUS: f32 = 22.0;
/// How far inside the panel's edge a glass window stops: the least inset at
/// which an 8 px corner fits inside a [`PANEL_RADIUS`] one, rounded up.
#[cfg_attr(
    not(target_os = "windows"),
    expect(dead_code, reason = "only the Windows glass window is inset")
)]
pub const GLASS_INSET: f32 = 5.0;

/// How the glass meets the panel, which decides what the panel draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(target_os = "windows"),
    expect(dead_code, reason = "only the Windows glass takes a shape")
)]
pub enum GlassKind {
    /// Cut to the panel's own shape: the panel draws no fill of its own.
    Shaped,
    /// Inside the panel's edge: the panel draws a rim over the strip left.
    Inset,
    /// No glass: the panel's own translucent fill stands in for it.
    Absent,
}

/// How opaque the glass's dark tint is for `shade` percent of darkening: a
/// quarter to begin with, clear enough to show the blur and dark enough for
/// white text, then the rest of the way in proportion.
pub fn tint_alpha(shade: u8) -> f32 {
    let shade = f32::from(shade.min(90)) / 100.0;
    0.25 + 0.75 * shade
}

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::{Glass, frameless, open_terminal};

#[cfg(not(target_os = "windows"))]
mod other;
#[cfg(not(target_os = "windows"))]
pub use other::{Glass, frameless, open_terminal};

#[cfg(test)]
mod tests {
    use super::tint_alpha;

    #[test]
    fn the_tint_starts_at_a_quarter_and_darkens_with_the_shade() {
        assert!((tint_alpha(0) - 0.25).abs() < f32::EPSILON);
        assert!((tint_alpha(50) - 0.625).abs() < f32::EPSILON);
        assert!(tint_alpha(75) > tint_alpha(50));
        // A hand-set shade past the darkest step still leaves some glass.
        assert!(tint_alpha(255) < 1.0);
    }
}
