//! On Linux the GPU can't draw into a native window below the page: on X11 a
//! child window always covers the pixels GTK draws into its parent, so the
//! page's controls would disappear behind the picture. Instead the web view
//! moves into a `gtk::Overlay`, above a drawing area, and the GPU's frames
//! are copied back to memory and painted there. That works the same on X11
//! and Wayland, and GTK paints them on its own frame clock, which keeps the
//! visualizer in step with the display.

use std::cell::RefCell;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gtk::prelude::*;
use gtk::{cairo, glib};
use tauri::webview::PlatformWebview;

use crate::{Area, Display};

/// How long the drawing thread waits for GTK to paint the last frame before
/// it decides that nobody can see the window.
const PAINT_WAIT: Duration = Duration::from_millis(100);

/// The most GTK paints a second when the display doesn't say.
const DEFAULT_HZ: f32 = 60.0;

impl Display {
    /// The display that shows most of `webview`. Returns `None` off the GTK
    /// thread, or while the window isn't on any display.
    // Refresh rates fit in 32 bits many times over.
    #[allow(clippy::cast_precision_loss)]
    pub fn showing(webview: &PlatformWebview) -> Option<Self> {
        if !gtk::is_initialized_main_thread() {
            return None;
        }
        let page = webview.inner();
        let window = page.window()?;
        let monitor = window.display().monitor_at_window(&window)?;
        // In thousandths of a hertz, or 0 when unknown.
        let millihertz = monitor.refresh_rate();
        Some(Self {
            hz: if millihertz > 0 {
                millihertz as f32 / 1000.0
            } else {
                DEFAULT_HZ
            },
            // GTK 3 scales by whole numbers, drawing larger rather than
            // shrinking a larger picture, so every pixel is a real one.
            sharpness: 1.0,
        })
    }
}

/// A frame from the GPU: blue, green, red, and alpha bytes, sRGB encoded.
struct Picture {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
}

#[derive(Default)]
struct State {
    /// The newest frame, until GTK paints it.
    pending: Option<Picture>,
    /// Whether a frame went to GTK that it hasn't painted yet.
    unpainted: bool,
    area: Option<Area>,
    visible: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    painted: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What only the GTK thread may touch.
struct Canvas {
    area: gtk::DrawingArea,
    /// What the underlay shares with the drawing thread, for a stage that
    /// starts again after its GPU failed.
    shared: Arc<Shared>,
    /// The frame on screen, painted again whenever GTK asks.
    shown: Option<cairo::ImageSurface>,
}

thread_local! {
    static CANVAS: RefCell<Option<Canvas>> = const { RefCell::new(None) };
}

/// Asks GTK to paint again, from any thread.
fn redraw() {
    glib::MainContext::default().invoke(|| {
        CANVAS.with_borrow(|canvas| {
            if let Some(canvas) = canvas {
                canvas.area.queue_draw();
            }
        });
    });
}

/// A drawing area beneath the page, and the frames waiting to be painted in
/// it. Copies share it, and any thread may hand it frames.
#[derive(Clone)]
pub struct Underlay {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Underlay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Underlay").finish_non_exhaustive()
    }
}

impl Underlay {
    /// Moves `webview` into an overlay, above a drawing area that is empty
    /// until frames arrive. Returns `None` off the GTK thread, or if the web
    /// view isn't packed in a box as Tauri packs it. The drawing area stays
    /// until the app quits, so later calls return the same one.
    pub fn behind(webview: &PlatformWebview) -> Option<Self> {
        if !gtk::is_initialized_main_thread() {
            return None;
        }
        let existing = CANVAS.with_borrow(|canvas| canvas.as_ref().map(|c| Arc::clone(&c.shared)));
        if let Some(shared) = existing {
            return Some(Self { shared });
        }
        let page = webview.inner();
        let page: &gtk::Widget = page.upcast_ref();
        let container = page.parent()?.downcast::<gtk::Box>().ok()?;
        let position = container
            .children()
            .iter()
            .position(|child| child == page)
            .and_then(|position| i32::try_from(position).ok())?;
        let (expand, fill, padding, pack_type) = container.query_child_packing(page);

        let area = gtk::DrawingArea::new();
        let overlay = gtk::Overlay::new();
        overlay.add(&area);
        // `remove` drops the box's reference, and `page` keeps one for us.
        container.remove(page);
        overlay.add_overlay(page);
        container.pack_start(&overlay, expand, fill, padding);
        container.set_child_packing(&overlay, expand, fill, padding, pack_type);
        container.reorder_child(&overlay, position);
        overlay.show_all();
        page.grab_focus();

        let shared = Arc::new(Shared::default());
        let painter = Arc::clone(&shared);
        area.connect_draw(move |_, cr| {
            paint(&painter, cr);
            glib::Propagation::Proceed
        });
        CANVAS.set(Some(Canvas {
            area,
            shared: Arc::clone(&shared),
            shown: None,
        }));
        Some(Self { shared })
    }

    /// Puts the picture in `area` of the page.
    pub fn set_area(&self, area: Area) {
        self.shared.lock().area = Some(area);
        redraw();
    }

    /// Shows or hides the picture. A hidden one waits for no frames.
    pub fn set_visible(&self, visible: bool) {
        {
            let mut state = self.shared.lock();
            state.visible = visible;
            if !visible {
                state.pending = None;
                state.unpainted = false;
            }
        }
        self.shared.painted.notify_all();
        if !visible {
            CANVAS.with_borrow_mut(|canvas| {
                if let Some(canvas) = canvas {
                    canvas.shown = None;
                }
            });
        }
        redraw();
    }

    /// Waits a little for GTK to paint the last frame. `false` means it
    /// hasn't, so the window is probably hidden or covered, or that GTK hasn't
    /// shown the drawing area yet.
    pub fn ready(&self) -> bool {
        let state = self.shared.lock();
        let (state, _) = self
            .shared
            .painted
            .wait_timeout_while(state, PAINT_WAIT, |state| state.unpainted || !state.visible)
            .unwrap_or_else(PoisonError::into_inner);
        state.visible && !state.unpainted
    }

    /// Hands GTK a frame of `width` × `height` pixels, 4 bytes each, in blue,
    /// green, red, and alpha order, with no gaps between rows.
    pub fn show(&self, pixels: Vec<u8>, width: u32, height: u32) {
        {
            let mut state = self.shared.lock();
            if !state.visible {
                return;
            }
            state.pending = Some(Picture {
                pixels,
                width,
                height,
            });
            state.unpainted = true;
        }
        redraw();
    }
}

/// Paints the newest frame into its area. Runs on the GTK thread.
fn paint(shared: &Shared, cr: &cairo::Context) {
    let (picture, area, visible) = {
        let mut state = shared.lock();
        (state.pending.take(), state.area, state.visible)
    };
    let painted = picture.is_some();
    CANVAS.with_borrow_mut(|canvas| {
        let Some(canvas) = canvas else {
            return;
        };
        if let Some(picture) = picture {
            canvas.shown = surface(picture);
        }
        if let (true, Some(area)) = (visible, area) {
            draw(cr, area, canvas.shown.as_ref());
        }
    });
    if painted {
        shared.lock().unpainted = false;
        shared.painted.notify_all();
    }
}

/// Wraps a frame's bytes, without copying them, as a cairo surface.
fn surface(picture: Picture) -> Option<cairo::ImageSurface> {
    let width = i32::try_from(picture.width).ok()?;
    let height = i32::try_from(picture.height).ok()?;
    // Cairo's RGB24 is these bytes on a little-endian machine, with the alpha
    // byte ignored: the stage's last pass doesn't promise to write it.
    let stride = cairo::Format::Rgb24.stride_for_width(picture.width).ok()?;
    if stride != width * 4 {
        return None;
    }
    cairo::ImageSurface::create_for_data(
        picture.pixels,
        cairo::Format::Rgb24,
        width,
        height,
        stride,
    )
    .inspect_err(|err| log::error!("underlay: could not wrap a frame: {err}"))
    .ok()
}

/// Stretches `shown` over `area`, which is in the page's units, or fills it
/// with black until there is a frame, so the theme's background never shows.
fn draw(cr: &cairo::Context, area: Area, shown: Option<&cairo::ImageSurface>) {
    let _ = cr.save();
    cr.rectangle(area.x, area.y, area.width, area.height);
    cr.clip();
    let Some(shown) = shown.filter(|shown| shown.width() > 0 && shown.height() > 0) else {
        cr.set_source_rgb(0.0, 0.0, 0.0);
        let _ = cr.paint();
        let _ = cr.restore();
        return;
    };
    let (width, height) = (f64::from(shown.width()), f64::from(shown.height()));
    cr.translate(area.x, area.y);
    cr.scale(area.width / width, area.height / height);
    if cr.set_source_surface(shown, 0.0, 0.0).is_ok() {
        cr.source().set_filter(cairo::Filter::Good);
        let _ = cr.paint();
    }
    let _ = cr.restore();
}
