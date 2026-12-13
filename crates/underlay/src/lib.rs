//! A native view behind the app's web page, for the GPU to draw into.
//!
//! The page covers the whole window, so a native picture has to sit beneath
//! it and show through where the page is transparent. Buttons and text stay
//! in the page, on top.
//!
//! This is one of the workspace's two exceptions to `forbid(unsafe_code)`:
//! Tauri hands out the web view as a raw pointer, and `wgpu` takes the native
//! view as one. Both conversions live here.
#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSScreen, NSView, NSWindowOrderingMode};
use objc2_core_foundation::{CFArray, CFRetained};
use objc2_core_graphics::{CGDisplayCopyAllDisplayModes, CGDisplayCopyDisplayMode, CGDisplayMode};
use objc2_foundation::{
    NSNumber, NSPoint, NSProcessInfo, NSProcessInfoThermalState, NSRect, NSSize, ns_string,
};
use raw_window_handle::{
    AppKitWindowHandle, DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle,
    RawWindowHandle, WindowHandle,
};
use tauri::webview::PlatformWebview;

/// A rectangle in the page's own units, from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The height of the whole page. The page ends at the bottom of the
    /// window but may start below a title bar that the window counts as its
    /// own, so areas are measured up from the bottom.
    pub page_height: f64,
}

/// What the display that shows the page can do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Display {
    /// Most pictures it shows in a second.
    pub hz: f32,
    /// Real pixels for each pixel macOS draws, along a side. The display
    /// sizes that fit more on screen draw a larger picture and shrink it.
    pub sharpness: f32,
}

/// Pictures a second are capped at this in Low Power Mode or when the Mac is
/// hot, as macOS itself does on fast displays.
const SAVING_HZ: f32 = 60.0;
/// `kDisplayModeNativeFlag`: the mode matches the display's real pixels.
const NATIVE_MODE: u32 = 0x0200_0000;

impl Display {
    /// The display that shows most of `webview`. Returns `None` off the main
    /// thread, or while the window isn't on any display.
    // Refresh rates fit in 32 bits many times over.
    #[allow(clippy::cast_precision_loss)]
    pub fn showing(webview: &PlatformWebview) -> Option<Self> {
        MainThreadMarker::new()?;
        let page = NonNull::new(webview.inner().cast::<NSView>())?;
        // SAFETY: as in `Underlay::behind`.
        #[allow(unsafe_code)]
        let screen = unsafe { page.as_ref() }.window()?.screen()?;
        let hz = screen.maximumFramesPerSecond() as f32;
        let process = NSProcessInfo::processInfo();
        let saving = process.isLowPowerModeEnabled()
            || process.thermalState().0 >= NSProcessInfoThermalState::Serious.0;
        Some(Self {
            hz: if saving { hz.min(SAVING_HZ) } else { hz },
            sharpness: sharpness(&screen).unwrap_or(1.0),
        })
    }
}

// Close enough: only the ratio of two such areas matters.
#[allow(clippy::cast_precision_loss)]
fn sharpness(screen: &NSScreen) -> Option<f32> {
    let id = screen
        .deviceDescription()
        .objectForKey(ns_string!("NSScreenNumber"))?
        .downcast::<NSNumber>()
        .ok()?
        .unsignedIntValue();
    let area = |mode: &CGDisplayMode| {
        CGDisplayMode::pixel_width(Some(mode)) as f32
            * CGDisplayMode::pixel_height(Some(mode)) as f32
    };
    let drawn = area(&*CGDisplayCopyDisplayMode(id)?);
    // SAFETY: no options are passed, and the array that comes back holds
    // display modes, as documented.
    #[allow(unsafe_code)]
    let modes = unsafe {
        CFRetained::cast_unchecked::<CFArray<CGDisplayMode>>(CGDisplayCopyAllDisplayModes(
            id, None,
        )?)
    };
    let real = modes
        .iter()
        .filter(|mode| CGDisplayMode::io_flags(Some(mode)) & NATIVE_MODE != 0)
        .map(|mode| area(&mode))
        .fold(0.0, f32::max);
    (real > 0.0 && drawn > 0.0).then(|| (real / drawn).sqrt().min(1.0))
}

/// A native view beneath the page. It is never freed, so copies of the
/// handle stay valid on any thread for as long as the app runs.
#[derive(Debug, Clone, Copy)]
pub struct Underlay {
    view: NonNull<NSView>,
}

// SAFETY: the pointer is only dereferenced on the main thread (`on_main`
// checks), and the view it points to is never freed.
#[allow(unsafe_code)]
unsafe impl Send for Underlay {}
// SAFETY: as above; a shared reference gives no more access than a copy.
#[allow(unsafe_code)]
unsafe impl Sync for Underlay {}

impl Underlay {
    /// Adds a hidden view right behind `webview`. Returns `None` off the main
    /// thread or if the web view isn't in a window. Call it once per window,
    /// because the view stays until the app quits.
    pub fn behind(webview: &PlatformWebview) -> Option<Self> {
        let main = MainThreadMarker::new()?;
        let page = NonNull::new(webview.inner().cast::<NSView>())?;
        // SAFETY: Tauri passes its live WKWebView, an NSView subclass, and
        // keeps it alive while `webview` is borrowed. We are on the main
        // thread.
        #[allow(unsafe_code)]
        let page = unsafe { page.as_ref() };
        // SAFETY: a plain getter; the parent is retained while we use it.
        #[allow(unsafe_code)]
        let parent = unsafe { page.superview() }?;
        let view = NSView::initWithFrame(NSView::alloc(main), parent.bounds());
        // Follows the window until the page reports its new size.
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        view.setHidden(true);
        parent.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Below, Some(page));
        // Never released, so every copy of the pointer stays valid.
        NonNull::new(Retained::into_raw(view)).map(|view| Self { view })
    }

    /// Moves the view to `area` of the page. Does nothing off the main thread.
    pub fn set_area(self, area: Area) {
        self.on_main(|view| {
            // SAFETY: a plain getter; the parent is retained while we use it.
            #[allow(unsafe_code)]
            let Some(parent) = (unsafe { view.superview() }) else {
                return;
            };
            let below = area.page_height - area.y - area.height;
            let y = if parent.isFlipped() {
                parent.bounds().size.height - below - area.height
            } else {
                below
            };
            view.setFrame(NSRect::new(
                NSPoint::new(area.x, y),
                NSSize::new(area.width.max(1.0), area.height.max(1.0)),
            ));
        });
    }

    /// Shows or hides the view. Does nothing off the main thread.
    pub fn set_visible(self, visible: bool) {
        self.on_main(|view| view.setHidden(!visible));
    }

    fn on_main(self, f: impl FnOnce(&NSView)) {
        if MainThreadMarker::new().is_some() {
            // SAFETY: the view is never freed (see `behind`), and AppKit
            // allows access to it here, on the main thread.
            #[allow(unsafe_code)]
            f(unsafe { self.view.as_ref() });
        }
    }
}

impl HasWindowHandle for Underlay {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = RawWindowHandle::AppKit(AppKitWindowHandle::new(self.view.cast::<c_void>()));
        // SAFETY: the pointer is to an NSView that is never freed.
        #[allow(unsafe_code)]
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

impl HasDisplayHandle for Underlay {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::appkit())
    }
}
