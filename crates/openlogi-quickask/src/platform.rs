//! Window chrome the toolkit leaves to the platform.

/// The window background to ask the toolkit for. On Windows the toolkit
/// leaves the window see-through and [`dress`] puts the system's acrylic
/// behind it; elsewhere the panel's own translucent fill is the glass.
pub const BACKGROUND: gpui::WindowBackgroundAppearance =
    gpui::WindowBackgroundAppearance::Transparent;

/// A Windows 11 system backdrop, as `DWMWA_SYSTEMBACKDROP_TYPE` numbers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// Mica, the backdrop of main windows.
    Mica = 2,
    /// Acrylic, the backdrop of flyouts and menus.
    Acrylic = 3,
    /// Mica Alt, the backdrop of tabbed windows.
    MicaAlt = 4,
}

/// What [`apply`] asks Windows for.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(
    not(target_os = "windows"),
    expect(dead_code, reason = "only Windows reads the chrome")
)]
pub struct Chrome {
    /// The system backdrop to draw behind the window, if any.
    pub backdrop: Option<Backdrop>,
    /// Stretch the frame over the client area, which a backdrop needs to
    /// show through.
    pub extend_frame: bool,
}

/// Give the window Windows 11's flyout look: the acrylic backdrop the Start
/// menu uses, in its dark tint, behind rounded corners.
pub fn dress(window: &gpui::Window) {
    apply(
        window,
        Chrome {
            backdrop: Some(Backdrop::Acrylic),
            extend_frame: true,
        },
    );
}

/// Ask Windows for `chrome`, the dark tint and rounded corners. Windows 10
/// rejects the attributes it lacks and keeps the plain window.
#[cfg(target_os = "windows")]
#[expect(
    unsafe_code,
    reason = "DWM window attributes are only reachable through dwmapi"
)]
pub fn apply(window: &gpui::Window, chrome: Chrome) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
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
    if chrome.extend_frame {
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
    }
    if let Some(backdrop) = chrome.backdrop {
        set(DWMWA_SYSTEMBACKDROP_TYPE, backdrop as i32);
    }
}

/// Other platforms draw the glass from the panel's translucent fill.
#[cfg(not(target_os = "windows"))]
pub fn apply(_window: &gpui::Window, _chrome: Chrome) {}

/// Whether Windows' "Transparency effects" setting is on, or `None` when it
/// cannot be read (and on other platforms).
pub fn transparency_enabled() -> Option<bool> {
    if !cfg!(target_os = "windows") {
        return None;
    }
    let output = std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "/v",
            "EnableTransparency",
        ])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    if text.contains("0x1") {
        Some(true)
    } else if text.contains("0x0") {
        Some(false)
    } else {
        None
    }
}
