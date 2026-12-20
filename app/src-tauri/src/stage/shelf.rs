//! The visualizers that are built, and how much of them to keep.
//!
//! While the Visualizer is open, every one stays built, so that switching is
//! quick, but only those being drawn hold pictures, which are most of their
//! memory. Once it has been closed for a while, one is left, so that opening
//! it again is quick.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use overtone_visualizer::Visualizer;

/// How long after the Visualizer closes to keep every visualizer built, so
/// that a look at the Library doesn't cost building them all again.
pub const LINGER: Duration = Duration::from_secs(60);

/// A built visualizer, kept to show again soon.
pub struct Ready {
    pub name: String,
    pub visualizer: Box<dyn Visualizer>,
    pub look: usize,
    /// The size of its pictures, or none while it rests without them.
    pub size: Option<(u32, u32)>,
}

impl Ready {
    pub fn new(name: String, visualizer: Box<dyn Visualizer>) -> Self {
        Self {
            name,
            visualizer,
            look: 0,
            size: None,
        }
    }

    /// Makes the pictures `size`, if they aren't.
    pub fn fit(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.size != Some(size) {
            self.visualizer.resize(device, size.0, size.1);
            self.size = Some(size);
        }
    }

    /// Frees the pictures, if it has any.
    pub fn rest(&mut self) {
        if self.size.take().is_some() {
            self.visualizer.rest();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hours {
    Open,
    /// Closed, but perhaps not for long: until then, nothing is dropped.
    Closing(Instant),
    Closed,
}

pub struct Shelf {
    /// Least recently shown first, so the last is the one on screen.
    pub ready: Vec<Ready>,
    /// The looks of those taken down, for when each is built again.
    looks: HashMap<String, usize>,
    /// The visualizer asked for most recently, to keep while closed.
    favorite: Option<String>,
    hours: Hours,
    /// How long after closing to keep every visualizer.
    linger: Duration,
}

impl Default for Shelf {
    fn default() -> Self {
        Self {
            ready: Vec::new(),
            looks: HashMap::new(),
            favorite: None,
            hours: Hours::Closed,
            linger: LINGER,
        }
    }
}

impl Shelf {
    /// One that keeps every visualizer only for `linger` after closing.
    #[cfg(test)]
    pub fn lingering(linger: Duration) -> Self {
        Self {
            linger,
            ..Self::default()
        }
    }

    pub fn holds(&self, name: &str) -> bool {
        self.position(name).is_some()
    }

    pub fn position(&self, name: &str) -> Option<usize> {
        self.ready.iter().position(|ready| ready.name == name)
    }

    /// Whether `name` would stay if it were built now.
    pub fn has_room(&self, name: &str) -> bool {
        self.hours != Hours::Closed || self.favorite.as_deref() == Some(name)
    }

    /// Adds one that was just built, behind those that have been shown.
    pub fn add(&mut self, name: String, visualizer: Box<dyn Visualizer>) {
        let look = self.looks.remove(&name);
        let mut ready = Ready::new(name, visualizer);
        if let Some(look) = look {
            ready.look = look;
            ready.visualizer.set_look(look, true);
        }
        self.ready.insert(0, ready);
        self.trim();
    }

    /// Drops every visualizer, to be built again for another format, and
    /// returns their names. Each gets its look back when it is added again.
    pub fn take_down(&mut self) -> Vec<String> {
        std::mem::take(&mut self.ready)
            .into_iter()
            .map(|ready| {
                self.looks.insert(ready.name.clone(), ready.look);
                ready.name
            })
            .collect()
    }

    /// Notes that `name` is the one to keep while closed.
    pub fn favor(&mut self, name: &str) {
        self.favorite = Some(name.to_owned());
    }

    pub fn open(&mut self) {
        self.hours = Hours::Open;
    }

    /// Frees every picture, and most of the visualizers a while
    /// after `now`.
    pub fn close(&mut self, now: Instant) {
        self.rest_except(&[]);
        if self.hours == Hours::Open {
            self.hours = Hours::Closing(now + self.linger);
        }
    }

    /// When to call `tidy`, if there is something to wait for.
    pub fn closes_at(&self) -> Option<Instant> {
        match self.hours {
            Hours::Closing(at) => Some(at),
            Hours::Open | Hours::Closed => None,
        }
    }

    /// Drops all but one visualizer once it has been closed for long enough.
    /// Returns whether it did.
    pub fn tidy(&mut self, now: Instant) -> bool {
        if self.closes_at().is_none_or(|at| now < at) {
            return false;
        }
        self.hours = Hours::Closed;
        self.trim()
    }

    /// Frees the pictures of every visualizer but the ones in `drawn`.
    pub fn rest_except(&mut self, drawn: &[&str]) {
        for ready in &mut self.ready {
            if !drawn.contains(&ready.name.as_str()) {
                ready.rest();
            }
        }
    }

    fn trim(&mut self) -> bool {
        if self.hours != Hours::Closed || self.ready.len() < 2 {
            return false;
        }
        let kept = self
            .favorite
            .as_deref()
            .and_then(|name| self.position(name))
            .unwrap_or(self.ready.len() - 1);
        let kept = self.ready.swap_remove(kept);
        log::info!(
            "visualizer: kept {} and let go of {} others",
            kept.name,
            self.ready.len()
        );
        self.ready.clear();
        self.ready.push(kept);
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use overtone_visualizer::music::Moment;

    use super::*;

    /// Counts how often it was told to rest, and notes jumps to a look.
    struct Fake(Arc<AtomicUsize>, Arc<AtomicUsize>);

    impl Visualizer for Fake {
        fn looks(&self) -> usize {
            1
        }
        fn set_look(&mut self, index: usize, jump: bool) {
            assert!(jump, "a rebuilt visualizer starts in its look");
            self.1.store(index, Ordering::Relaxed);
        }
        fn rest(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
        fn resize(&mut self, _device: &wgpu::Device, _width: u32, _height: u32) {}
        fn update(&mut self, _dt: f32, _moment: &Moment) {}
        fn render(
            &mut self,
            _queue: &wgpu::Queue,
            _encoder: &mut wgpu::CommandEncoder,
            _target: &wgpu::TextureView,
        ) {
        }
    }

    fn add(shelf: &mut Shelf, name: &str) -> Arc<AtomicUsize> {
        let rests = Arc::new(AtomicUsize::new(0));
        shelf.add(
            name.to_owned(),
            Box::new(Fake(Arc::clone(&rests), Arc::default())),
        );
        rests
    }

    fn names(shelf: &Shelf) -> Vec<&str> {
        shelf.ready.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn while_closed_there_is_room_for_the_favorite_only() {
        let mut shelf = Shelf::default();
        shelf.favor("ink");
        assert!(shelf.has_room("ink") && !shelf.has_room("pulsar"));
        add(&mut shelf, "ink");
        // A page that loaded again asks for another, which takes its place.
        shelf.favor("pulsar");
        assert!(shelf.has_room("pulsar"));
        add(&mut shelf, "pulsar");
        assert_eq!(names(&shelf), ["pulsar"]);
        shelf.open();
        assert!(shelf.has_room("ink"));
    }

    #[test]
    fn closing_keeps_every_visualizer_for_a_while_and_then_the_favorite() {
        let mut shelf = Shelf::default();
        shelf.open();
        shelf.favor("ink");
        for name in ["pulsar", "ink", "particles"] {
            add(&mut shelf, name);
        }
        let closed = Instant::now();
        shelf.close(closed);
        // Hiding again doesn't start the wait over.
        shelf.close(closed + LINGER / 2);
        assert_eq!(shelf.closes_at(), Some(closed + LINGER));
        assert!(!shelf.tidy(closed + LINGER / 2));
        assert_eq!(shelf.ready.len(), 3);
        assert!(shelf.tidy(closed + LINGER));
        assert_eq!(names(&shelf), ["ink"]);
        assert_eq!(shelf.closes_at(), None);
        // One that was still being built doesn't stay either.
        add(&mut shelf, "fractal");
        assert_eq!(names(&shelf), ["ink"]);
    }

    #[test]
    fn opening_again_in_time_keeps_them_all() {
        let mut shelf = Shelf::default();
        shelf.open();
        add(&mut shelf, "pulsar");
        add(&mut shelf, "ink");
        let closed = Instant::now();
        shelf.close(closed);
        shelf.open();
        assert!(!shelf.tidy(closed + 2 * LINGER));
        assert_eq!(shelf.ready.len(), 2);
    }

    #[test]
    fn without_the_favorite_it_keeps_the_last_one_shown() {
        let mut shelf = Shelf::default();
        shelf.open();
        add(&mut shelf, "shown");
        add(&mut shelf, "built");
        // It was asked for, but is still being built.
        shelf.favor("slow");
        let closed = Instant::now();
        shelf.close(closed);
        shelf.tidy(closed + LINGER);
        assert_eq!(names(&shelf), ["shown"]);
        // It arrives, and is the one that opens next.
        add(&mut shelf, "slow");
        assert_eq!(names(&shelf), ["slow"]);
    }

    #[test]
    fn visualizers_built_again_keep_their_looks() {
        let mut shelf = Shelf::default();
        shelf.open();
        add(&mut shelf, "ink");
        add(&mut shelf, "pulsar");
        shelf.ready.last_mut().unwrap().look = 2;
        assert_eq!(shelf.take_down(), ["pulsar", "ink"]);
        // Switched back before either was built again.
        assert!(shelf.take_down().is_empty());
        let look = Arc::new(AtomicUsize::new(0));
        let ink = Fake(Arc::default(), Arc::clone(&look));
        shelf.add("ink".to_owned(), Box::new(ink));
        assert_eq!(shelf.ready[0].look, 2);
        assert_eq!(look.load(Ordering::Relaxed), 2);
        add(&mut shelf, "pulsar");
        assert_eq!(shelf.ready[0].look, 0);
    }

    #[test]
    fn only_visualizers_being_drawn_hold_pictures() {
        let mut shelf = Shelf::default();
        shelf.open();
        let rests = ["a", "b", "c"].map(|name| add(&mut shelf, name));
        let counts = || rests.each_ref().map(|r| r.load(Ordering::Relaxed));
        // New ones have no pictures to free.
        shelf.rest_except(&[]);
        assert_eq!(counts(), [0, 0, 0]);
        for ready in &mut shelf.ready {
            ready.size = Some((4, 4));
        }
        shelf.rest_except(&["a", "c"]);
        shelf.rest_except(&["a", "c"]);
        assert_eq!(counts(), [0, 1, 0]);
        shelf.close(Instant::now());
        assert_eq!(counts(), [1, 1, 1]);
        assert!(shelf.ready.iter().all(|ready| ready.size.is_none()));
    }
}
