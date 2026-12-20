//! A native view behind the app's web page, for the GPU to draw into.
//!
//! The page covers the whole window, so a native picture has to sit beneath
//! it and show through where the page is transparent. Buttons and text stay
//! in the page, on top.
//!
//! This is one of the workspace's two exceptions to `forbid(unsafe_code)`:
//! Tauri hands out the web view as a raw pointer (or JNI handle on Android),
//! and `wgpu` takes the native view as one. Both conversions live here.
//!
//! Each system does it its own way:
//!
//! - **macOS:** an `NSView` below the `WKWebView`.
//! - **Android:** a `SurfaceView` below the `WebView`.
//! - **Windows:** a child window below the `WebView2`, drawn through
//!   `DirectComposition`.
//! - **Linux:** a GTK drawing area below the `WebKitGTK` view, painted with
//!   frames copied back from the GPU (see `linux.rs` for why).
#![cfg(any(
    target_os = "macos",
    target_os = "android",
    target_os = "windows",
    target_os = "linux"
))]

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "android")]
pub use android::{NativeSurface, SurfaceEvent, Underlay};
#[cfg(target_os = "linux")]
pub use linux::Underlay;
#[cfg(target_os = "macos")]
pub use macos::{Headroom, Underlay, edr_headroom};
#[cfg(target_os = "windows")]
pub use windows::{Underlay, window_of};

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
    /// Real pixels for each pixel the system draws, along a side. The display
    /// sizes that fit more on screen draw a larger picture and shrink it.
    pub sharpness: f32,
}

/// Pictures a second are capped at this in Low Power Mode or when the device is
/// hot, matching macOS and Android power-saving behavior, and while Windows
/// saves battery.
#[cfg(not(target_os = "linux"))]
pub(crate) const SAVING_HZ: f32 = 60.0;
