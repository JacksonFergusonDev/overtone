//! Holds the one renderer, which takes a moment to start.

use std::sync::{Mutex, MutexGuard};

use crate::error::CommandError;

/// Something that is started when first needed.
///
/// Starting a renderer waits for the main thread, where the commands that
/// steer it run. So `current` is never locked during a start: a command that
/// waited for it there would leave each thread waiting for the other.
pub(super) struct Slot<T> {
    current: Mutex<Option<T>>,
    /// Held during a start, so that two requests don't start two. Never lock
    /// it on the main thread.
    starting: Mutex<()>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            current: Mutex::new(None),
            starting: Mutex::new(()),
        }
    }
}

impl<T: Clone> Slot<T> {
    pub(super) fn lock(&self) -> Result<MutexGuard<'_, Option<T>>, CommandError> {
        self.current
            .lock()
            .map_err(|_| CommandError::internal("visualizer lock poisoned"))
    }

    /// What is there if it `runs`, or else what `start` returns. `prepare`
    /// gives a new one the settings made before it is there for others, with
    /// `current` locked, so none made during the start is lost.
    pub(super) fn get_or_start(
        &self,
        runs: impl Fn(&T) -> bool,
        start: impl FnOnce() -> Result<T, CommandError>,
        prepare: impl FnOnce(&T) -> Result<(), CommandError>,
    ) -> Result<T, CommandError> {
        let _starting = self
            .starting
            .lock()
            .map_err(|_| CommandError::internal("visualizer start lock poisoned"))?;
        if let Some(running) = self.lock()?.as_ref().filter(|current| runs(current)) {
            return Ok(running.clone());
        }
        let started = start()?;
        let mut current = self.lock()?;
        prepare(&started)?;
        *current = Some(started.clone());
        Ok(started)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    const DEADLINE: Duration = Duration::from_secs(30);

    #[test]
    fn a_start_never_holds_up_the_thread_it_waits_for() {
        let slot = Arc::new(Slot::<u32>::default());
        let (begun, has_begun) = mpsc::channel();
        let (go_on, wait) = mpsc::channel::<()>();
        let starting = Arc::clone(&slot);
        let start = std::thread::spawn(move || {
            starting.get_or_start(
                |_| true,
                || {
                    begun.send(()).expect("test is waiting");
                    wait.recv_timeout(DEADLINE)
                        .map_err(|_| CommandError::internal("the main thread never answered"))?;
                    Ok(1)
                },
                |_| Ok(()),
            )
        });
        has_begun.recv_timeout(DEADLINE).expect("started");
        // As the main thread does: a command first, then the renderer's request.
        let (looked, answer) = mpsc::channel();
        let main = Arc::clone(&slot);
        std::thread::spawn(move || {
            let empty = main.lock().map(|current| current.is_none());
            looked.send(empty).expect("test is waiting");
            let _ = go_on.send(());
        });
        let empty = answer.recv_timeout(DEADLINE).expect("the command returned");
        assert!(empty.expect("lock"));
        assert_eq!(start.join().expect("thread").expect("started"), 1);
    }

    #[test]
    fn starts_again_only_once_the_last_one_stopped() {
        let slot = Slot::<u32>::default();
        let get = |runs: bool, next: u32| {
            slot.get_or_start(|_| runs, || Ok(next), |_| Ok(()))
                .expect("start")
        };
        assert_eq!(get(true, 1), 1);
        assert_eq!(get(true, 2), 1);
        assert_eq!(get(false, 3), 3);
    }
}
