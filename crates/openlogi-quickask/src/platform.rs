//! Window chrome the toolkit leaves to the platform.

/// The window background to ask the toolkit for. On Windows the toolkit
/// leaves the window see-through and [`dress`] puts the system's acrylic
/// behind it; elsewhere the panel's own translucent fill is the glass.
pub const BACKGROUND: gpui::WindowBackgroundAppearance =
    gpui::WindowBackgroundAppearance::Transparent;

/// Give the window Windows 11's flyout look: the acrylic backdrop the Start
/// menu uses, in its dark tint, behind rounded corners. Windows 10 rejects
/// the attributes it lacks and keeps the plain window.
#[cfg(target_os = "windows")]
#[expect(
    unsafe_code,
    reason = "DWM window attributes are only reachable through dwmapi"
)]
pub fn dress(window: &gpui::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea,
        DwmSetWindowAttribute,
    };
    use windows_sys::Win32::UI::Controls::MARGINS;

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = handle.hwnd.get() as HWND;
    let set = |attribute: i32, value: i32| {
        let Ok(size) = u32::try_from(std::mem::size_of::<i32>()) else {
            return;
        };
        // SAFETY: `value` outlives this synchronous call and `size` is the
        // size of the DWORD every attribute set here takes.
        let hr = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attribute.cast_unsigned(),
                std::ptr::from_ref(&value).cast(),
                size,
            )
        };
        if hr < 0 {
            tracing::debug!(attribute, "window attribute unsupported (HRESULT {hr:#x})");
        }
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    // The backdrop shows only where the frame reaches, so stretch the frame
    // over the whole client area.
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    // SAFETY: `margins` outlives this synchronous call.
    let hr = unsafe { DwmExtendFrameIntoClientArea(hwnd, &raw const margins) };
    if hr < 0 {
        tracing::debug!("frame extension unsupported (HRESULT {hr:#x})");
    }
    set(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW);
}

/// Other platforms draw the glass from the panel's translucent fill.
#[cfg(not(target_os = "windows"))]
pub fn dress(_window: &gpui::Window) {}
