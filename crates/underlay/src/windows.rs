use std::num::NonZeroIsize;
use std::sync::{Mutex, OnceLock, PoisonError};

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
    Win32WindowHandle, WindowHandle,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONULL,
    MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HTTRANSPARENT, HWND_BOTTOM, RegisterClassExW, SW_HIDE,
    SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindow, WM_ERASEBKGND,
    WM_NCHITTEST, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP,
};

use crate::{Area, Display, SAVING_HZ};

/// The window class of the underlay.
const CLASS: windows_sys::core::PCWSTR = windows_sys::core::w!("OvertoneUnderlay");

/// The handle of a top-level window, such as Tauri's, to put an underlay in.
pub fn window_of(window: &impl HasWindowHandle) -> Option<NonZeroIsize> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd),
        _ => None,
    }
}

/// Pixels per inch at a scale of 1.
const BASE_DPI: f64 = 96.0;

impl Display {
    /// The display that shows most of the window `hwnd`, a top-level window
    /// of this process. Returns `None` while the window isn't on a display.
    #[allow(clippy::cast_precision_loss)]
    pub fn showing(hwnd: NonZeroIsize) -> Option<Self> {
        let window = hwnd.get() as HWND;
        // SAFETY: plain queries that only read the handle; a stale one makes
        // them fail rather than crash.
        #[allow(unsafe_code)]
        let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONULL) };
        if monitor.is_null() {
            return None;
        }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = u32::try_from(size_of::<MONITORINFOEXW>()).ok()?;
        // SAFETY: `info` is a MONITORINFOEXW whose size is set, which
        // GetMonitorInfoW accepts in place of a MONITORINFO.
        #[allow(unsafe_code)]
        let found = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) };
        if found == 0 {
            return None;
        }
        let mut mode = DEVMODEW {
            dmSize: u16::try_from(size_of::<DEVMODEW>()).ok()?,
            ..DEVMODEW::default()
        };
        // SAFETY: `szDevice` is the nul-terminated name GetMonitorInfoW gave,
        // and `mode` is a DEVMODEW whose size is set.
        #[allow(unsafe_code)]
        let current = unsafe {
            EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &raw mut mode)
        };
        // 0 and 1 mean the hardware's default rate, which Windows doesn't name.
        let hz = if current != 0 && mode.dmDisplayFrequency > 1 {
            mode.dmDisplayFrequency as f32
        } else {
            60.0
        };
        Some(Self {
            hz: if battery_saver() {
                hz.min(SAVING_HZ)
            } else {
                hz
            },
            // Windows scales by drawing larger, never by shrinking a larger
            // picture, so every pixel of the window is a real one.
            sharpness: 1.0,
        })
    }
}

/// Whether Windows is saving battery, when it slows down background work.
fn battery_saver() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: fills in the struct it is given.
    #[allow(unsafe_code)]
    let read = unsafe { GetSystemPowerStatus(&raw mut status) };
    read != 0 && status.SystemStatusFlag == 1
}

/// A native child window beneath the web view. It is never destroyed, so the
/// handle stays valid for as long as the parent window lives.
///
/// The GPU draws into it through `DirectComposition` (`wgpu`'s
/// `Dx12SwapchainKind::DxgiFromVisual`), which Windows composes in the order
/// of the child windows. The web view's window is above this one, so where
/// the page is transparent, this one shows through.
#[derive(Debug, Clone, Copy)]
pub struct Underlay {
    window: NonZeroIsize,
    parent: NonZeroIsize,
}

impl Underlay {
    /// Adds a hidden child window to `parent`, below its other children,
    /// which include the web view. Call it on the thread that owns `parent`.
    /// The child stays until the parent goes, so later calls for the same
    /// parent return the same one.
    pub fn behind(parent: NonZeroIsize) -> Option<Self> {
        static MADE: Mutex<Vec<Underlay>> = Mutex::new(Vec::new());
        let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = made.iter().find(|underlay| underlay.parent == parent) {
            return Some(*existing);
        }
        let class = register_class()?;
        // SAFETY: the class is registered, the parent is a live window of
        // this thread, and every pointer argument is null or a static string.
        #[allow(unsafe_code)]
        let window = unsafe {
            CreateWindowExW(
                // No redirection bitmap: DirectComposition provides all of
                // its content, so nothing paints over the GPU's picture.
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE,
                class,
                std::ptr::null(),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                parent.get() as HWND,
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        let window = NonZeroIsize::new(window as isize)?;
        let underlay = Self { window, parent };
        underlay.to_bottom(SWP_NOMOVE | SWP_NOSIZE);
        made.push(underlay);
        Some(underlay)
    }

    /// Moves the window to `area` of the page, which covers the parent's
    /// whole client area. Call it on the parent's thread.
    #[allow(clippy::cast_possible_truncation)]
    pub fn set_area(self, area: Area) {
        // SAFETY: reads the DPI of a live window, or 0 for a stale one.
        #[allow(unsafe_code)]
        let dpi = unsafe { GetDpiForWindow(self.parent.get() as HWND) };
        let scale = if dpi == 0 {
            1.0
        } else {
            f64::from(dpi) / BASE_DPI
        };
        // Client sizes are far below 2^31 pixels.
        let pixels = |length: f64| (length * scale).round() as i32;
        self.place(
            pixels(area.x),
            pixels(area.y),
            pixels(area.width).max(1),
            pixels(area.height).max(1),
        );
    }

    /// Shows or hides the window. Call it on the parent's thread.
    pub fn set_visible(self, visible: bool) {
        // SAFETY: a live child window of this thread, or a stale handle,
        // which Windows rejects.
        #[allow(unsafe_code)]
        unsafe {
            ShowWindow(self.hwnd(), if visible { SW_SHOWNA } else { SW_HIDE });
        }
        if visible {
            // The web view may have been added or raised since.
            self.to_bottom(SWP_NOMOVE | SWP_NOSIZE);
        }
    }

    fn place(self, x: i32, y: i32, width: i32, height: i32) {
        // SAFETY: as in `set_visible`.
        #[allow(unsafe_code)]
        unsafe {
            SetWindowPos(
                self.hwnd(),
                HWND_BOTTOM,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE,
            );
        }
    }

    fn to_bottom(self, flags: u32) {
        // SAFETY: as in `set_visible`.
        #[allow(unsafe_code)]
        unsafe {
            SetWindowPos(self.hwnd(), HWND_BOTTOM, 0, 0, 0, 0, flags | SWP_NOACTIVATE);
        }
    }

    fn hwnd(self) -> HWND {
        self.window.get() as HWND
    }
}

/// Registers the window class once, and returns its name.
fn register_class() -> Option<*const u16> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    let registered = *REGISTERED.get_or_init(|| {
        let class = WNDCLASSEXW {
            cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(0),
            lpfnWndProc: Some(window_proc),
            // SAFETY: the handle of this module, which can't fail.
            #[allow(unsafe_code)]
            hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
            lpszClassName: CLASS,
            ..WNDCLASSEXW::default()
        };
        // SAFETY: a fully initialized class whose name is static.
        #[allow(unsafe_code)]
        let atom = unsafe { RegisterClassExW(&raw const class) };
        atom != 0
    });
    registered.then_some(CLASS)
}

/// Lets clicks through to the web view and never paints a background over
/// the GPU's picture.
#[allow(unsafe_code)]
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_ERASEBKGND => 1,
        // SAFETY: passes on what Windows gave this procedure.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

impl HasWindowHandle for Underlay {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = RawWindowHandle::Win32(Win32WindowHandle::new(self.window));
        // SAFETY: the window is never destroyed while its parent lives, and
        // the app's main window lives as long as the app.
        #[allow(unsafe_code)]
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

impl HasDisplayHandle for Underlay {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}
