//! Window chrome the toolkit leaves to the platform.

/// Ask Windows 11 to round the window's corners, so the acrylic backdrop
/// follows the bar's rounded shape. Older Windows and other platforms keep
/// their default.
#[cfg(target_os = "windows")]
#[expect(
    unsafe_code,
    reason = "DwmSetWindowAttribute is the only way to ask for rounded corners"
)]
pub fn round_corners(window: &gpui::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = handle.hwnd.get() as HWND;
    let preference = DWMWCP_ROUND.cast_unsigned();
    let Ok(size) = u32::try_from(std::mem::size_of::<u32>()) else {
        return;
    };
    // SAFETY: `preference` outlives this synchronous call, and `size` is the
    // DWORD the corner preference takes. Windows 10 rejects the attribute,
    // which only leaves the corners square.
    let hr = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE.cast_unsigned(),
            std::ptr::from_ref(&preference).cast(),
            size,
        )
    };
    if hr < 0 {
        tracing::debug!("rounded corners unsupported (HRESULT {hr:#x})");
    }
}

/// Other platforms draw the window's shape from its transparent background.
#[cfg(not(target_os = "windows"))]
pub fn round_corners(_window: &gpui::Window) {}
