//! The bar's frosted glass on Windows, and the bar's own window freed of the
//! system frame.
//!
//! Where Windows lends a Win32 window its host backdrop (Windows 11), the
//! glass is a composition layer in the bar's window, under the toolkit's
//! content and cut to the panel's shape ([`backdrop`]). Elsewhere it is a
//! plain system window under the bar holding a tinted acrylic, kept
//! [`GLASS_INSET`] inside the panel's edge (see [`super`]).

mod backdrop;

use std::cell::Cell;
use std::io;
use std::process::Command;
use std::sync::OnceLock;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{BLACK_BRUSH, ClientToScreen, GetStockObject};
use windows_sys::Win32::System::Console::{
    STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_HWNDNEXT, GWL_STYLE, GWLP_HWNDPARENT,
    GetClientRect, GetWindow, GetWindowLongW, RegisterClassW, SPI_SETNONCLIENTMETRICS,
    SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW,
    SetWindowLongPtrW, SetWindowLongW, SetWindowPos, ShowWindow, WM_SETTINGCHANGE, WNDCLASSW,
    WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME,
};

use super::{GLASS_INSET, GlassKind, PANEL_RADIUS, SHADOW_MARGIN, tint_alpha};
use backdrop::{Backdrop, Placement};

/// The colour the acrylic tints the blur with, as `0xBBGGRR`; the alpha above
/// it comes from [`tint_alpha`].
const TINT_COLOUR: u32 = 0x0014_1010;
const DWMWA_USE_HOSTBACKDROPBRUSH: u32 = 17;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
const DWMWCP_DONOTROUND: u32 = 1;
const DWMWCP_ROUND: u32 = 2;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
const DWMSBT_NONE: u32 = 1;
/// `ACCENT_ENABLE_ACRYLICBLURBEHIND` of the undocumented accent policy.
const ACCENT_ACRYLIC: u32 = 4;
/// The accent flag that makes the tint apply.
const ACCENT_TINTED: u32 = 2;
/// `WCA_ACCENT_POLICY`.
const ACCENT_POLICY: u32 = 19;
/// Every DWM attribute set here is one DWORD.
const DWORD_SIZE: u32 = 4;

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    tint: u32,
    animation: u32,
}

#[repr(C)]
struct CompositionData {
    attribute: u32,
    data: *mut core::ffi::c_void,
    size: usize,
}

type SetCompositionAttribute = unsafe extern "system" fn(HWND, *mut CompositionData) -> i32;

/// The bar's frosted glass, in whichever form this Windows gives it.
pub struct Glass {
    layer: Layer,
}

enum Layer {
    /// Cut to the panel's shape, in the bar's own window.
    Shaped(Backdrop),
    /// A window of its own under the bar.
    Inset(GlassWindow),
    /// Neither could be made.
    Absent,
}

impl Glass {
    /// The glass for the bar's `window`, which this also readies: no rounded
    /// corners or border of the system's, since the panel draws its own.
    pub fn new(window: &gpui::Window) -> Self {
        let Some(bar) = hwnd_of(window) else {
            return Self {
                layer: Layer::Absent,
            };
        };
        set_attribute(bar, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
        set_attribute(bar, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        let layer = if let Some(backdrop) = shaped(bar) {
            Layer::Shaped(backdrop)
        } else if let Some(glass) = GlassWindow::new() {
            Layer::Inset(glass)
        } else {
            Layer::Absent
        };
        Self { layer }
    }

    /// How the glass meets the panel.
    pub fn kind(&self) -> GlassKind {
        match self.layer {
            Layer::Shaped(_) => GlassKind::Shaped,
            Layer::Inset(_) => GlassKind::Inset,
            Layer::Absent => GlassKind::Absent,
        }
    }

    /// Keep the glass under the panel as the bar's window moves and resizes.
    pub fn follow(&self, window: &gpui::Window) {
        match &self.layer {
            Layer::Shaped(backdrop) => {
                let scale = window.scale_factor();
                let size = window.viewport_size();
                let placement = Placement {
                    left: SHADOW_MARGIN * scale,
                    top: SHADOW_MARGIN * scale,
                    width: (f32::from(size.width) - 2.0 * SHADOW_MARGIN) * scale,
                    height: (f32::from(size.height) - 2.0 * SHADOW_MARGIN) * scale,
                    radius: PANEL_RADIUS * scale,
                };
                if let Err(error) = backdrop.place(placement) {
                    tracing::debug!(%error, "could not place the glass layer");
                }
            }
            Layer::Inset(glass) => glass.follow(window),
            Layer::Absent => {}
        }
    }

    /// Tint the glass for `shade` percent of darkening (see [`tint_alpha`]).
    pub fn set_shade(&self, shade: u8) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a fraction of 255"
        )]
        let alpha = (tint_alpha(shade) * 255.0).round() as u8;
        match &self.layer {
            Layer::Shaped(backdrop) => {
                if let Err(error) = backdrop.set_tint(alpha) {
                    tracing::debug!(%error, "could not tint the glass layer");
                }
            }
            Layer::Inset(glass) => set_accent(glass.hwnd, alpha),
            Layer::Absent => {}
        }
    }
}

/// The composition layer, where Windows lets a Win32 window use the host
/// backdrop: from Windows 11 on, since earlier ones refuse the attribute.
fn shaped(bar: HWND) -> Option<Backdrop> {
    if !set_attribute(bar, DWMWA_USE_HOSTBACKDROPBRUSH, 1) {
        return None;
    }
    Backdrop::new(bar)
        .inspect_err(|error| {
            tracing::warn!(%error, "could not lay the glass layer; using a glass window");
        })
        .ok()
}

/// A plain window under the bar holding the acrylic, for a Windows without
/// the host backdrop. It cannot take the panel's shape, so it stays
/// [`GLASS_INSET`] inside the panel's edge.
struct GlassWindow {
    hwnd: HWND,
    /// The bar's window, once it is the glass's owned window.
    bar: Cell<HWND>,
    /// Where the glass was last put, so an unchanged frame moves nothing.
    placed: Cell<Option<(i32, i32, i32, i32)>>,
}

impl GlassWindow {
    #[expect(unsafe_code, reason = "creating a plain Win32 window")]
    fn new() -> Option<Self> {
        let class = class_name();
        // SAFETY: a null name asks for this process's own module.
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        // SAFETY: the class is registered by `class_name`, its name is
        // NUL-terminated and 'static, and every other pointer may be null.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                -2000,
                -2000,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            tracing::warn!("could not create the glass window; the bar shows no blur");
            return None;
        }
        set_attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        set_attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        set_attribute(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        set_attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE);
        // SAFETY: `hwnd` is the live window just created.
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        Some(Self {
            hwnd,
            bar: Cell::new(std::ptr::null_mut()),
            placed: Cell::new(None),
        })
    }

    /// Keep the glass right under the bar's panel, 5 px inside its edge, and
    /// directly below the bar: another window slipping in between (a
    /// terminal, say) would show through the panel unblurred.
    #[expect(unsafe_code, reason = "positioning Win32 windows")]
    fn follow(&self, window: &gpui::Window) {
        let Some(bar) = hwnd_of(window) else {
            return;
        };
        if self.bar.get() != bar {
            // Owned by the glass, the bar always stays above it.
            // SAFETY: both handles are live windows of this thread.
            unsafe { SetWindowLongPtrW(bar, GWLP_HWNDPARENT, self.hwnd as isize) };
            self.bar.set(bar);
        }
        let Some((left, top, width, height)) = client_area(bar) else {
            return;
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a margin of a few dozen pixels"
        )]
        let edge = ((SHADOW_MARGIN + GLASS_INSET) * window.scale_factor()).ceil() as i32;
        let placed = (left + edge, top + edge, width - 2 * edge, height - 2 * edge);
        // SAFETY: `bar` is a live window of this thread.
        let below = unsafe { GetWindow(bar, GW_HWNDNEXT) } == self.hwnd;
        if below && self.placed.get() == Some(placed) {
            return;
        }
        self.placed.set(Some(placed));
        let (x, y, width, height) = placed;
        // SAFETY: both handles are live windows of this thread. Inserting the
        // glass after the bar puts it directly under the bar.
        unsafe { SetWindowPos(self.hwnd, bar, x, y, width, height, SWP_NOACTIVATE) };
    }
}

impl Drop for GlassWindow {
    #[expect(unsafe_code, reason = "destroying the Win32 window")]
    fn drop(&mut self) {
        let bar = self.bar.get();
        if !bar.is_null() {
            // Destroying an owner destroys its owned windows: let the bar go
            // first. A bar already gone makes this a harmless failure.
            // SAFETY: `bar` is a window handle; a stale one only fails.
            unsafe { SetWindowLongPtrW(bar, GWLP_HWNDPARENT, 0) };
        }
        // SAFETY: `self.hwnd` is the window this value created.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

/// Take the system frame off the bar's window. Windows would otherwise draw
/// its shadow and border around the whole see-through window, shadow margin
/// included (on Windows 10, a dark line along the top), and keep invisible
/// frame edges at its sides and bottom.
///
/// Restyling makes the window report a new size, which the toolkit cannot
/// take in the middle of one of its own updates, so this runs on the event
/// loop's next turn.
pub fn frameless(window: &gpui::Window, cx: &mut gpui::App) {
    let Some(bar) = hwnd_of(window) else {
        return;
    };
    cx.spawn(async move |_| strip_frame(bar)).detach();
}

#[expect(unsafe_code, reason = "restyling a Win32 window")]
fn strip_frame(bar: HWND) {
    // The window becomes what was its client area, so the content stays put.
    let Some((x, y, width, height)) = client_area(bar) else {
        return;
    };
    // SAFETY: `bar` is a live window of this thread.
    let style = unsafe { GetWindowLongW(bar, GWL_STYLE) }.cast_unsigned();
    let style = (style
        & !(WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX))
        | WS_POPUP;
    // SAFETY: `bar` is a live window of this thread, and no call here runs
    // inside the toolkit's own handling of it.
    unsafe {
        SetWindowLongW(bar, GWL_STYLE, style.cast_signed());
        SetWindowPos(
            bar,
            std::ptr::null_mut(),
            x,
            y,
            width,
            height,
            SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        // The toolkit measures the frame when it makes the window and again
        // on this notice; without it, each later resize would add the frame
        // that is gone.
        SendMessageW(bar, WM_SETTINGCHANGE, SPI_SETNONCLIENTMETRICS as usize, 0);
    }
}

/// Where the bar's content sits on screen, as left, top, width and height:
/// its client area, which is the whole window once it is frameless.
#[expect(unsafe_code, reason = "reading a Win32 window's client area")]
fn client_area(bar: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut client = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: `bar` is a window of this thread, and both out-pointers outlive
    // these synchronous calls.
    let read = unsafe {
        GetClientRect(bar, &raw mut client) != 0 && ClientToScreen(bar, &raw mut origin) != 0
    };
    read.then_some((origin.x, origin.y, client.right, client.bottom))
}

/// Run `command` through `launcher` in a console window of its own (Windows
/// Terminal, when it is the default terminal).
#[expect(unsafe_code, reason = "dropping this process's standard handles")]
pub fn open_terminal(launcher: &[String], command: &str) -> io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    /// `CREATE_NEW_CONSOLE`.
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    let Some((program, args)) = launcher.split_first() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "nenhum launcher em [quick_ask]",
        ));
    };
    // A handle this window inherited (a log file, NUL) would reach the shell
    // in place of its new console, and Claude Code needs the console. With
    // none, the new console's own handles are used. The window closes right
    // after, so it loses nothing.
    for handle in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: clearing a standard handle only changes what
        // `GetStdHandle` answers from now on.
        unsafe { SetStdHandle(handle, std::ptr::null_mut()) };
    }
    Command::new(program)
        .args(args)
        .arg(command)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(drop)
}

/// The glass window class's name, registering the class on first use.
#[expect(unsafe_code, reason = "registering a Win32 window class")]
fn class_name() -> &'static [u16] {
    static CLASS: OnceLock<Vec<u16>> = OnceLock::new();
    CLASS.get_or_init(|| {
        let name: Vec<u16> = "OpenLogiQuickAskGlass\0".encode_utf16().collect();
        // SAFETY: a null name asks for this process's own module, and the
        // black brush is a stock object that is never freed.
        let (instance, brush) = unsafe {
            (
                GetModuleHandleW(std::ptr::null()),
                GetStockObject(BLACK_BRUSH),
            )
        };
        let class = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            hbrBackground: brush,
            lpszClassName: name.as_ptr(),
            ..WNDCLASSW::default()
        };
        // SAFETY: `class` outlives the call, and its name lives in this
        // static for the rest of the process.
        if unsafe { RegisterClassW(&raw const class) } == 0 {
            tracing::warn!("could not register the glass window class");
        }
        name
    })
}

/// The Win32 handle of the toolkit's `window`.
fn hwnd_of(window: &gpui::Window) -> Option<HWND> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

#[expect(
    unsafe_code,
    reason = "DWM window attributes are only reachable through dwmapi"
)]
/// Set a DWM attribute; whether this Windows took it.
fn set_attribute(hwnd: HWND, attribute: u32, value: u32) -> bool {
    // SAFETY: `value` outlives this synchronous call and is the DWORD every
    // attribute set here takes.
    let hr =
        unsafe { DwmSetWindowAttribute(hwnd, attribute, (&raw const value).cast(), DWORD_SIZE) };
    if hr < 0 {
        tracing::debug!(attribute, "window attribute unsupported (HRESULT {hr:#x})");
    }
    hr >= 0
}

/// Lay the acrylic behind `hwnd`, tinted `alpha` of the way to
/// [`TINT_COLOUR`], through user32's undocumented accent policy: the only
/// blur whose tint, and so whose transparency, is ours.
#[expect(unsafe_code, reason = "calling an undocumented user32 function")]
fn set_accent(hwnd: HWND, alpha: u8) {
    let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
    // SAFETY: the module name is NUL-terminated; user32 is always loaded in
    // a process with windows.
    let module = unsafe { GetModuleHandleW(user32.as_ptr()) };
    if module.is_null() {
        return;
    }
    // SAFETY: the function name is a NUL-terminated C string.
    let Some(found) =
        (unsafe { GetProcAddress(module, c"SetWindowCompositionAttribute".as_ptr().cast()) })
    else {
        tracing::debug!("SetWindowCompositionAttribute is missing; no blur");
        return;
    };
    // SAFETY: SetWindowCompositionAttribute has had this signature in every
    // user32 that exports it (Windows 7 and later).
    let set = unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, SetCompositionAttribute>(found)
    };
    let mut policy = AccentPolicy {
        state: ACCENT_ACRYLIC,
        flags: ACCENT_TINTED,
        tint: (u32::from(alpha) << 24) | TINT_COLOUR,
        animation: 0,
    };
    let mut data = CompositionData {
        attribute: ACCENT_POLICY,
        data: (&raw mut policy).cast(),
        size: std::mem::size_of::<AccentPolicy>(),
    };
    // SAFETY: `policy` and `data` outlive this synchronous call.
    unsafe { set(hwnd, &raw mut data) };
}
