//! The glass as a composition layer under the toolkit's own content, in the
//! bar's window itself: the blurred backdrop, tinted and clipped to the
//! panel's rounded rectangle with smooth corners.

use std::cell::Cell;

use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionColorBrush, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::core::{Interface as _, Result};
use windows_numerics::{Vector2, Vector3};

/// The panel's area of the window, in the window's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

/// The blurred backdrop behind the panel, tinted and cut to its shape.
///
/// Fields drop in order: the visuals first, the dispatcher queue they run on
/// last.
pub struct Backdrop {
    /// Covers the panel, clipped to its shape; the blur and tint fill it.
    panel: ContainerVisual,
    shape: CompositionRoundedRectangleGeometry,
    tint: CompositionColorBrush,
    /// Where the layer last went, so an unchanged frame changes nothing.
    placed: Cell<Option<Placement>>,
    /// Keeps the layer on the window.
    _target: DesktopWindowTarget,
    _compositor: Compositor,
    /// The queue composition needs on this thread, when this made it.
    _queue: Option<DispatcherQueueController>,
}

impl Backdrop {
    /// Lay the layer on `hwnd`, under the toolkit's content. The window must
    /// already be allowed the host backdrop (`DWMWA_USE_HOSTBACKDROPBRUSH`).
    #[expect(unsafe_code, reason = "WinRT composition interop for a Win32 window")]
    pub fn new(hwnd: *mut core::ffi::c_void) -> Result<Self> {
        // A compositor needs a dispatcher queue on its thread.
        let queue = if DispatcherQueue::GetForCurrentThread().is_ok() {
            None
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the size of a three-field struct"
            )]
            let options = DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                // The toolkit has already set up COM on this thread.
                apartmentType: DQTAT_COM_NONE,
            };
            // SAFETY: plain data in, an owned controller out.
            Some(unsafe { CreateDispatcherQueueController(options)? })
        };
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        // The toolkit shows its content through a topmost target; this one
        // stays below it.
        // SAFETY: `hwnd` is the bar's live window, owned by this thread.
        let target = unsafe { interop.CreateDesktopWindowTarget(HWND(hwnd), false)? };
        let panel = compositor.CreateContainerVisual()?;
        target.SetRoot(&panel)?;
        let shape = compositor.CreateRoundedRectangleGeometry()?;
        panel.SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
        let blur = compositor.CreateSpriteVisual()?;
        blur.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
        blur.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let tint = compositor.CreateColorBrush()?;
        let tinted = compositor.CreateSpriteVisual()?;
        tinted.SetBrush(&tint)?;
        tinted.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let layers = panel.Children()?;
        layers.InsertAtBottom(&blur)?;
        layers.InsertAtTop(&tinted)?;
        Ok(Self {
            panel,
            shape,
            tint,
            placed: Cell::new(None),
            _target: target,
            _compositor: compositor,
            _queue: queue,
        })
    }

    /// Put the layer under the panel.
    pub fn place(&self, placement: Placement) -> Result<()> {
        if self.placed.get() == Some(placement) {
            return Ok(());
        }
        let size = Vector2 {
            X: placement.width,
            Y: placement.height,
        };
        self.panel.SetOffset(Vector3 {
            X: placement.left,
            Y: placement.top,
            Z: 0.0,
        })?;
        self.panel.SetSize(size)?;
        self.shape.SetSize(size)?;
        self.shape.SetCornerRadius(Vector2 {
            X: placement.radius,
            Y: placement.radius,
        })?;
        self.placed.set(Some(placement));
        Ok(())
    }

    /// Tint the blur `alpha` of the way to the panel's dark colour.
    pub fn set_tint(&self, alpha: u8) -> Result<()> {
        self.tint.SetColor(Color {
            A: alpha,
            R: 0x10,
            G: 0x10,
            B: 0x14,
        })
    }
}
