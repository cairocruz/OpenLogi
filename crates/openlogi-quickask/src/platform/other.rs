//! No glass window: the panel's own translucent fill is the glass.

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
