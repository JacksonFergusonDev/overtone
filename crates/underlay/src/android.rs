use std::ffi::c_void;
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::Duration;

use jni::objects::{JClass, JObject, JValue};
use jni::{JNIEnv, NativeMethod};
use ndk::native_window::NativeWindow;
use raw_window_handle::{
    AndroidDisplayHandle, AndroidNdkWindowHandle, DisplayHandle, HandleError, HasDisplayHandle,
    HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle,
};
use tauri::webview::PlatformWebview;

use crate::{Area, Display, SAVING_HZ};

/// Maximum time `surfaceDestroyed` waits for the GPU thread to drop its
/// `wgpu::Surface` before returning to Android, avoiding an ANR if the GPU is
/// wedged.
const DESTROY_WAIT: Duration = Duration::from_secs(2);

type SurfaceCallback = Box<dyn Fn(SurfaceEvent) + Send + Sync + 'static>;

static CALLBACK: OnceLock<Mutex<Option<SurfaceCallback>>> = OnceLock::new();

fn callback_slot() -> &'static Mutex<Option<SurfaceCallback>> {
    CALLBACK.get_or_init(|| Mutex::new(None))
}

fn dispatch(event: SurfaceEvent) {
    if let Ok(guard) = callback_slot().lock()
        && let Some(callback) = guard.as_ref()
    {
        callback(event);
    }
}

/// Owns an acquired `ANativeWindow` for an Android `SurfaceView`.
///
/// Dropping it releases the `ANativeWindow` reference. `wgpu::Surface` takes
/// ownership of this value so the window stays valid for the surface's whole
/// lifetime.
pub struct NativeSurface {
    window: NativeWindow,
}

impl std::fmt::Debug for NativeSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeSurface")
            .field("width", &self.window.width())
            .field("height", &self.window.height())
            .finish()
    }
}

// SAFETY: `NativeWindow` holds a reference-counted `ANativeWindow*`, which the
// Android NDK allows passing across threads and releasing from any thread.
#[allow(unsafe_code)]
unsafe impl Send for NativeSurface {}
// SAFETY: Shared references only expose the raw pointer handle for surface
// creation; Vulkan synchronizes its own surface access.
#[allow(unsafe_code)]
unsafe impl Sync for NativeSurface {}

impl NativeSurface {
    pub fn size(&self) -> (u32, u32) {
        let w = u32::try_from(self.window.width()).unwrap_or(1).max(1);
        let h = u32::try_from(self.window.height()).unwrap_or(1).max(1);
        (w, h)
    }
}

impl HasWindowHandle for NativeSurface {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(
            self.window.ptr().cast::<c_void>(),
        ));
        // SAFETY: `self.window` owns a live `ANativeWindow` reference for the
        // duration of `&self`.
        #[allow(unsafe_code)]
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

impl HasDisplayHandle for NativeSurface {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let handle = RawDisplayHandle::Android(AndroidDisplayHandle::new());
        // SAFETY: Android's display handle carries no pointer or lifetime.
        #[allow(unsafe_code)]
        Ok(unsafe { DisplayHandle::borrow_raw(handle) })
    }
}

/// Lifecycle events from the Android `SurfaceView` sitting behind the `WebView`.
pub enum SurfaceEvent {
    Created(NativeSurface),
    Changed(u32, u32),
    /// The `SurfaceView` is tearing down. The receiver must drop its
    /// `wgpu::Surface` (and `NativeSurface`) and send on `ack` before
    /// `surfaceDestroyed` returns.
    Destroyed(mpsc::Sender<()>),
}

impl Display {
    /// Looks up the Android display refresh rate and power/thermal saving state
    /// on the UI thread, calling `found` with the result.
    pub fn showing_async(webview: &PlatformWebview, found: impl FnOnce(Self) + Send + 'static) {
        webview.jni_handle().exec(move |env, activity, _webview| {
            let hz = env
                .call_method(activity, "getDisplayRefreshRate", "()F", &[])
                .and_then(jni::objects::JValueGen::f)
                .unwrap_or(60.0);
            let saving = env
                .call_method(activity, "isDisplayPowerSaving", "()Z", &[])
                .and_then(jni::objects::JValueGen::z)
                .unwrap_or(false);
            let hz = if hz.is_finite() && hz > 0.0 { hz } else { 60.0 };
            found(Self {
                hz: if saving { hz.min(SAVING_HZ) } else { hz },
                sharpness: 1.0,
            });
        });
    }
}

/// Handle to the `SurfaceView` hosted by `MainActivity` behind `RustWebView`.
#[derive(Clone, Copy)]
pub struct Underlay {
    jni: tauri::wry::JniHandle,
}

impl std::fmt::Debug for Underlay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Underlay").finish_non_exhaustive()
    }
}

impl Underlay {
    /// Registers the JNI surface callbacks on `MainActivity`, attaches a hidden
    /// `SurfaceView` behind `webview`, and forwards its lifecycle events to
    /// `on_surface`.
    pub fn behind(
        webview: &PlatformWebview,
        on_surface: impl Fn(SurfaceEvent) + Send + Sync + 'static,
    ) -> Self {
        if let Ok(mut guard) = callback_slot().lock() {
            *guard = Some(Box::new(on_surface));
        }
        let jni = webview.jni_handle();
        jni.exec(|env, activity, _webview| {
            if let Ok(class) = env.get_object_class(activity) {
                let methods = [
                    NativeMethod {
                        name: "nativeOnSurfaceCreated".into(),
                        sig: "(Landroid/view/Surface;)V".into(),
                        fn_ptr: native_on_surface_created as *mut c_void,
                    },
                    NativeMethod {
                        name: "nativeOnSurfaceChanged".into(),
                        sig: "(II)V".into(),
                        fn_ptr: native_on_surface_changed as *mut c_void,
                    },
                    NativeMethod {
                        name: "nativeOnSurfaceDestroyed".into(),
                        sig: "()V".into(),
                        fn_ptr: native_on_surface_destroyed as *mut c_void,
                    },
                ];
                let _ = env.register_native_methods(&class, &methods);
            }
            let _ = env.call_method(activity, "attachUnderlay", "()V", &[]);
        });
        Self { jni }
    }

    /// Moves and resizes the `SurfaceView` to `area` (in CSS pixels from the
    /// top-left of the `WebView`).
    #[allow(clippy::cast_possible_truncation)]
    pub fn set_area(self, area: Area) {
        let x = area.x as f32;
        let y = area.y as f32;
        let w = area.width.max(1.0) as f32;
        let h = area.height.max(1.0) as f32;
        self.jni.exec(move |env, activity, _webview| {
            let _ = env.call_method(
                activity,
                "setUnderlayArea",
                "(FFFF)V",
                &[
                    JValue::Float(x),
                    JValue::Float(y),
                    JValue::Float(w),
                    JValue::Float(h),
                ],
            );
        });
    }

    /// Shows or hides the `SurfaceView` and toggles the `WebView`'s background
    /// transparency.
    pub fn set_visible(self, visible: bool) {
        self.jni.exec(move |env, activity, _webview| {
            let _ = env.call_method(
                activity,
                "setUnderlayVisible",
                "(Z)V",
                &[JValue::Bool(u8::from(visible))],
            );
        });
    }
}

extern "system" fn native_on_surface_created(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    surface: JObject<'_>,
) {
    if surface.is_null() {
        return;
    }
    // SAFETY: Android's `SurfaceHolder.Callback.surfaceCreated` passes a live
    // `android.view.Surface` and valid `JNIEnv`. `NativeWindow::from_surface`
    // acquires its own `ANativeWindow` reference and releases it on drop.
    #[allow(unsafe_code)]
    let window =
        unsafe { NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) };
    if let Some(window) = window {
        dispatch(SurfaceEvent::Created(NativeSurface { window }));
    }
}

extern "system" fn native_on_surface_changed(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    width: i32,
    height: i32,
) {
    let w = u32::try_from(width).unwrap_or(1).max(1);
    let h = u32::try_from(height).unwrap_or(1).max(1);
    dispatch(SurfaceEvent::Changed(w, h));
}

extern "system" fn native_on_surface_destroyed(_env: JNIEnv<'_>, _class: JClass<'_>) {
    let (ack_tx, ack_rx) = mpsc::channel();
    dispatch(SurfaceEvent::Destroyed(ack_tx));
    let _ = ack_rx.recv_timeout(DESTROY_WAIT);
}
