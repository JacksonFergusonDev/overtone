//! Shader hot reload for development. Built only with the `hot-reload`
//! feature, which the app never turns on.
//!
//! With the feature, `shader!` (`gpu.rs`) starts each file of a shader with a
//! comment naming the file, and `gpu::module` calls [`apply`] on every source
//! it compiles. While [`watch`] is running, `apply` swaps each file's text for
//! what is on disk now, so building a visualizer again after an edit compiles
//! the new text. Nothing is cached, and nothing happens until `watch` is
//! called, so the examples that don't ask for it behave as before.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use notify::{EventKind, RecursiveMode, Watcher as _};

const MARKER: &str = "//@wgsl ";
/// Editors often save a file in several writes; changes this close are one.
const SETTLE: Duration = Duration::from_millis(40);

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// The repository root, from where `file!()` paths start.
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the crate sits two levels below the root")
}

/// Watches the visualizers' `.wgsl` files while it lives.
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
    changes: Receiver<PathBuf>,
}

/// Starts watching `crates/visualizer/src`, and makes [`apply`] read from disk.
///
/// # Errors
/// When the operating system can't watch the folder.
pub fn watch() -> notify::Result<Watcher> {
    let (tx, changes) = mpsc::channel();
    let mut inner = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        if !matches!(
            event.kind,
            EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
        ) {
            return;
        }
        for path in event.paths {
            if path.extension().is_some_and(|ext| ext == "wgsl") {
                tx.send(path).ok();
            }
        }
    })?;
    inner.watch(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        RecursiveMode::Recursive,
    )?;
    ACTIVE.store(true, Ordering::Release);
    Ok(Watcher {
        _inner: inner,
        changes,
    })
}

impl Watcher {
    /// The files that changed since the last call, without waiting.
    pub fn poll(&self) -> Vec<PathBuf> {
        self.settle(self.changes.try_recv().ok())
    }

    /// Waits up to `timeout` for a change, then for the editor to finish.
    pub fn wait(&self, timeout: Duration) -> Vec<PathBuf> {
        match self.changes.recv_timeout(timeout) {
            Ok(first) => self.settle(Some(first)),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => Vec::new(),
        }
    }

    fn settle(&self, first: Option<PathBuf>) -> Vec<PathBuf> {
        let Some(first) = first else {
            return Vec::new();
        };
        let mut paths = vec![first];
        while let Ok(path) = self.changes.recv_timeout(SETTLE) {
            paths.push(path);
        }
        paths.sort();
        paths.dedup();
        paths
    }
}

/// `source` with every file that `shader!` joined into it read from disk
/// again. A file that can't be read keeps the text it was built with.
pub(crate) fn apply(source: &str) -> Cow<'_, str> {
    if !ACTIVE.load(Ordering::Acquire) || !source.contains(MARKER) {
        return Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len());
    let mut lines = source.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let Some(name) = line.strip_prefix(MARKER) else {
            out.push_str(line);
            continue;
        };
        out.push_str(line);
        // The file's text runs to the next marker or the end.
        let mut embedded = String::new();
        while let Some(next) = lines.next_if(|next| !next.starts_with(MARKER)) {
            embedded.push_str(next);
        }
        let current = name
            .trim_end()
            .split_once(' ')
            .and_then(|(caller, file)| Some(root().join(caller).parent()?.join(file)))
            .and_then(|path| std::fs::read_to_string(path).ok());
        match current {
            Some(mut text) => {
                text.push('\n');
                out.push_str(&text);
            }
            None => out.push_str(&embedded),
        }
    }
    Cow::Owned(out)
}

/// Prints what is wrong with `source`, with the line, if it won't compile.
/// wgpu's own error only says that the shader failed.
pub(crate) fn explain(label: &str, source: &str) {
    use wgpu::naga::{front::wgsl, valid};
    let module = match wgsl::parse_str(source) {
        Ok(module) => module,
        Err(err) => {
            eprintln!("shader {label}: {}", err.emit_to_string(source));
            return;
        }
    };
    if let Err(err) =
        valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::all())
            .validate(&module)
    {
        eprintln!("shader {label}: {}", err.emit_to_string(source));
    }
}
