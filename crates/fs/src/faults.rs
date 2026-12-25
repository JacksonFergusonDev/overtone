//! Stopping a journaled write at a chosen point, for crash tests.
//!
//! [`crate::journal`] calls [`point`] around every change it makes to disk.
//! In a normal build that does nothing. With the `fault-injection` feature
//! (or in this crate's own tests) a test can make the write crash, fail, or
//! hang at any one of them.

#[cfg(not(any(test, feature = "fault-injection")))]
#[allow(clippy::unnecessary_wraps, reason = "the test version can fail")]
pub(crate) fn point() -> std::io::Result<()> {
    Ok(())
}

/// The moment between the last check of the files and changing one, where no
/// other check can help.
#[cfg(not(any(test, feature = "fault-injection")))]
pub(crate) fn window() {}

/// Whether to flush files to the drive. Always, outside crash tests.
#[cfg(not(any(test, feature = "fault-injection")))]
pub(crate) fn flushes() -> bool {
    true
}

#[cfg(any(test, feature = "fault-injection"))]
pub use injected::{Fault, Run, run, run_while, run_while_in_window};
#[cfg(any(test, feature = "fault-injection"))]
pub(crate) use injected::{flushes, point, window};

#[cfg(any(test, feature = "fault-injection"))]
mod injected {
    use std::cell::{Cell, RefCell};
    use std::io::Write;
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

    /// What happens at the chosen point.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Fault {
        /// Stop as a crash would: nothing after the point runs, not even
        /// error handling.
        Crash,
        /// One I/O error. Later points succeed, so error handling can work.
        Fail,
        /// One I/O error, and a crash this many points later, while the
        /// error is handled.
        FailThenCrash(usize),
        /// Every point from this one on fails, as when a drive is unplugged.
        FailFromHere,
        /// Print `held` and wait to be killed.
        Hold,
    }

    /// How [`run`] ended.
    #[derive(Debug)]
    pub enum Run<T> {
        /// The work returned, having reached this many points.
        Returned(T, usize),
        Crashed,
    }

    struct CrashMarker;

    /// What another program does at a point.
    type Intrusion = (usize, Box<dyn FnOnce()>);

    thread_local! {
        static INTRUSION: RefCell<Option<Intrusion>> = const { RefCell::new(None) };
        /// The same, but counting windows.
        static WINDOW_INTRUSION: RefCell<Option<Intrusion>> = const { RefCell::new(None) };
        static WINDOWS: Cell<usize> = const { Cell::new(0) };
        static ARMED: Cell<Option<(usize, Fault)>> = const { Cell::new(None) };
        static REACHED: Cell<usize> = const { Cell::new(0) };
        /// A full flush takes milliseconds, these tests make thousands of
        /// writes, and nothing here cuts the power. So a thread that has
        /// called [`run`] stops flushing.
        static FLUSHES: Cell<bool> = const { Cell::new(true) };
    }

    /// Runs `work` on this thread with `fault` at the point numbered `at`,
    /// counting from 0.
    pub fn run<T>(at: usize, fault: Fault, work: impl FnOnce() -> T) -> Run<T> {
        FLUSHES.set(false);
        ARMED.set(Some((at, fault)));
        REACHED.set(0);
        let result = catch_unwind(AssertUnwindSafe(work));
        ARMED.set(None);
        match result {
            Ok(value) => Run::Returned(value, REACHED.get()),
            Err(payload) if payload.is::<CrashMarker>() => Run::Crashed,
            Err(payload) => resume_unwind(payload),
        }
    }

    /// Runs `work` on this thread, and `intrude` when it reaches the point
    /// numbered `at`, as another program would. Returns the result and how
    /// many points there were.
    pub fn run_while<T>(
        at: usize,
        intrude: impl FnOnce() + 'static,
        work: impl FnOnce() -> T,
    ) -> (T, usize) {
        INTRUSION.set(Some((at, Box::new(intrude))));
        let result = run(usize::MAX, Fault::Crash, work);
        INTRUSION.set(None);
        match result {
            Run::Returned(value, points) => (value, points),
            Run::Crashed => unreachable!("no crash was asked for"),
        }
    }

    /// [`run_while`], but `intrude` runs in the window before the change
    /// numbered `at`. Returns the result and how many changes there were.
    pub fn run_while_in_window<T>(
        at: usize,
        intrude: impl FnOnce() + 'static,
        work: impl FnOnce() -> T,
    ) -> (T, usize) {
        WINDOWS.set(0);
        WINDOW_INTRUSION.set(Some((at, Box::new(intrude))));
        let (value, _) = run_while(usize::MAX, || {}, work);
        WINDOW_INTRUSION.set(None);
        (value, WINDOWS.get())
    }

    pub(crate) fn window() {
        let reached = WINDOWS.get();
        WINDOWS.set(reached + 1);
        let due = WINDOW_INTRUSION
            .with_borrow_mut(|slot| slot.take_if(|(intrude_at, _)| *intrude_at == reached));
        if let Some((_, intrude)) = due {
            intrude();
        }
    }

    pub(crate) fn flushes() -> bool {
        FLUSHES.get()
    }

    pub(crate) fn point() -> std::io::Result<()> {
        let Some((at, fault)) = ARMED.get() else {
            return Ok(());
        };
        let reached = REACHED.get();
        REACHED.set(reached + 1);
        let due = INTRUSION
            .with_borrow_mut(|slot| slot.take_if(|(intrude_at, _)| *intrude_at == reached));
        if let Some((_, intrude)) = due {
            intrude();
        }
        let failed = || Err(std::io::Error::other("injected failure"));
        match fault {
            Fault::Crash if reached == at => resume_unwind(Box::new(CrashMarker)),
            Fault::Hold if reached == at => {
                println!("held");
                let _ = std::io::stdout().flush();
                loop {
                    std::thread::park();
                }
            }
            Fault::FailThenCrash(later) if reached == at + later => {
                resume_unwind(Box::new(CrashMarker))
            }
            Fault::Fail | Fault::FailThenCrash(_) if reached == at => failed(),
            Fault::FailFromHere if reached >= at => failed(),
            _ => Ok(()),
        }
    }
}
