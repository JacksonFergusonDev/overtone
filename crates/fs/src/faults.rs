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

/// Whether to flush files to the drive. Always, outside crash tests.
#[cfg(not(any(test, feature = "fault-injection")))]
pub(crate) fn flushes() -> bool {
    true
}

#[cfg(any(test, feature = "fault-injection"))]
pub use injected::{Fault, Run, run};
#[cfg(any(test, feature = "fault-injection"))]
pub(crate) use injected::{flushes, point};

#[cfg(any(test, feature = "fault-injection"))]
mod injected {
    use std::cell::Cell;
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

    thread_local! {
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

    pub(crate) fn flushes() -> bool {
        FLUSHES.get()
    }

    pub(crate) fn point() -> std::io::Result<()> {
        let Some((at, fault)) = ARMED.get() else {
            return Ok(());
        };
        let reached = REACHED.get();
        REACHED.set(reached + 1);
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
            Fault::Fail if reached == at => failed(),
            Fault::FailFromHere if reached >= at => failed(),
            _ => Ok(()),
        }
    }
}
