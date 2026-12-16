//! Server settings, and checking them before anything starts.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use overtone_core::scan::add_root;
use overtone_fs::ProtectedRoots;
use overtone_library::Library;

/// Everything `overtone-server run` is configured with.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Where the server keeps its own data: the library database and the
    /// transcode cache. Never the music folder.
    pub state_dir: PathBuf,
    /// Folders that hold the music. Read only.
    pub music_roots: Vec<PathBuf>,
    /// Address the companion API listens on.
    pub bind: SocketAddr,
    /// Name phones show for this server.
    pub host_name: String,
    /// Time between scheduled scans. Zero turns the schedule off, so scans
    /// run only when asked (`SIGHUP`).
    pub scan_interval: Duration,
    /// A file modified this recently is not read yet, because it may still be
    /// copying in.
    pub settle: Duration,
    /// Worker threads for the audit. Each can hold about 400 MB, so a small
    /// board wants 2.
    pub audit_threads: usize,
    /// Size the AAC transcode cache is trimmed to.
    pub transcode_cache_limit_bytes: u64,
    /// ffmpeg encodes that may run at once.
    pub max_concurrent_transcodes: usize,
}

impl ServerConfig {
    /// Library database inside the state directory.
    #[must_use]
    pub fn library_path(&self) -> PathBuf {
        self.state_dir.join("library.sqlite")
    }

    /// AAC transcode cache inside the state directory.
    #[must_use]
    pub fn transcode_dir(&self) -> PathBuf {
        self.state_dir.join("transcode-cache")
    }

    /// Checks the settings, creates the state directory, opens (and if needed
    /// migrates) the library, and registers the music folders.
    pub fn prepare(&self) -> Result<Prepared, ServerError> {
        if self.music_roots.is_empty() {
            return Err(ServerError::NoMusicRoot);
        }
        let protected = ProtectedRoots::from_environment();
        let mut roots = Vec::new();
        for root in &self.music_roots {
            let canonical = std::fs::canonicalize(root)
                .ok()
                .filter(|path| path.is_dir())
                .ok_or_else(|| ServerError::MusicRootUnavailable(root.clone()))?;
            protected
                .check(&canonical)
                .map_err(|err| ServerError::Protected(err.to_string()))?;
            roots.push(canonical);
        }

        // Decide where the state folder will be before creating anything, so a
        // refused folder is not left behind inside the music.
        let state = resolve_planned(&self.state_dir);
        protected
            .check(&state)
            .map_err(|err| ServerError::Protected(err.to_string()))?;
        for root in &roots {
            if overlaps(&state, root) {
                return Err(ServerError::StateInsideMusic {
                    state: state.clone(),
                    music: root.clone(),
                });
            }
        }
        std::fs::create_dir_all(&state).map_err(|source| ServerError::Io {
            path: state.clone(),
            source,
        })?;

        let library = Library::open(&state.join("library.sqlite"))?;
        let host_id = overtone_companion::ensure_host_id(&library)?;
        check_catalog_epoch(&state, &library)?;
        for root in &roots {
            add_root(&library, root)?;
        }
        Ok(Prepared {
            library_path: state.join("library.sqlite"),
            transcode_dir: state.join("transcode-cache"),
            host_id,
            music_roots: roots,
        })
    }
}

/// Gives clients a new catalog epoch if the database was replaced, for example
/// by restoring a backup. A file beside the database remembers the epoch the
/// server last ran with. If the database says something else, its revision
/// numbers may repeat ones clients already saw, so every client must take a
/// full catalog.
fn check_catalog_epoch(state: &Path, library: &Library) -> Result<(), ServerError> {
    let marker = state.join("catalog-epoch");
    let epoch = library.companion_catalog_epoch()?;
    let remembered = std::fs::read_to_string(&marker).ok();
    let epoch = if remembered.is_some_and(|text| text.trim() != epoch) {
        log::warn!(
            "the library database is not the one this server last ran with: starting a new catalog epoch, so phones will download the full catalog once"
        );
        library.rotate_companion_catalog_epoch()?
    } else {
        epoch
    };
    std::fs::write(&marker, &epoch).map_err(|source| ServerError::Io {
        path: marker,
        source,
    })
}

/// The absolute form of `path` with symlinks resolved in the part that exists,
/// which is how it will resolve once created.
fn resolve_planned(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = absolute.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(mut resolved) = std::fs::canonicalize(existing) {
            resolved.extend(rest.iter().rev());
            return resolved;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                existing = parent;
            }
            _ => return absolute,
        }
    }
}

/// Whether one folder is the other or lies inside it.
fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Settings that passed [`ServerConfig::prepare`], with the library ready.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub library_path: PathBuf,
    pub transcode_dir: PathBuf,
    pub host_id: String,
    /// Canonical music folders.
    pub music_roots: Vec<PathBuf>,
}

/// Why the server could not start.
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("no music folder given: pass --music at least once")]
    NoMusicRoot,
    #[error("music folder {0} does not exist or is not a folder")]
    MusicRootUnavailable(PathBuf),
    #[error("{0}")]
    Protected(String),
    #[error(
        "the state folder {state} and the music folder {music} overlap. The server deletes old \
         files from its transcode cache, so it must never share a folder with your music"
    )]
    StateInsideMusic { state: PathBuf, music: PathBuf },
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("no server data in {0}: start the server with `run` first, or check --state-dir")]
    NoServerData(PathBuf),
    #[error(
        "the server listens on loopback only, which a phone cannot reach. Pass --public-url with \
         the address the phone will use (for example the https address `tailscale serve` shows), \
         or listen on a network address with --bind"
    )]
    NeedsPublicUrl,
    #[error("{0} is not an address a phone can use: start it with http:// or https://")]
    BadPublicUrl(String),
    #[error("no active paired phone matches {0}. Run `devices list`")]
    NoSuchDevice(String),
    #[error("several active phones are named {name}: revoke one by its ID ({})", ids.join(", "))]
    AmbiguousDevice { name: String, ids: Vec<String> },
    #[error("could not draw the QR code: {0}")]
    Qr(String),
    #[error(transparent)]
    Library(#[from] overtone_library::LibraryError),
    #[error(transparent)]
    Core(#[from] overtone_core::CoreError),
    #[error(transparent)]
    Companion(#[from] overtone_companion::CompanionError),
}
