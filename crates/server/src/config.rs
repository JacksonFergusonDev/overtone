//! Server settings, and checking them before anything starts.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use overtone_core::model::{DeviceId, HostId};
use overtone_core::scan::add_root;
use overtone_fs::ProtectedRoots;
use overtone_library::Library;

/// Where `run` listens unless told otherwise: loopback, for `tailscale serve`.
pub const DEFAULT_BIND: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4242);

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
        let epoch_marker = state.join("catalog-epoch");
        let (_, new_epoch) = overtone_companion::epoch::check_on_start(&library, &epoch_marker)?;
        if new_epoch {
            log::warn!(
                "the library database is older than, or not the one, this server last ran with (a restored backup?): \
                 starting a new catalog epoch, so phones download the full catalog once"
            );
        }
        for root in &roots {
            add_root(&library, root)?;
        }
        Ok(Prepared {
            library_path: state.join("library.sqlite"),
            transcode_dir: state.join("transcode-cache"),
            epoch_marker,
            host_id,
            music_roots: roots,
        })
    }
}

/// The absolute form of `path` as it will resolve once created: symlinks are
/// resolved in the part that exists, and each `..` goes up from there, also
/// after a folder that does not exist yet.
fn resolve_planned(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            _ => {
                resolved.push(component);
                if let Ok(existing) = std::fs::canonicalize(&resolved) {
                    resolved = existing;
                }
            }
        }
    }
    resolved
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
    /// Remembers the highest catalog revision phones were told.
    pub epoch_marker: PathBuf,
    pub host_id: HostId,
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
    #[error(
        "the library in {0} is from an older version of overtone-server. Start the server (or \
         restart it, if it still runs the old version): it keeps a copy of the library and \
         upgrades it. Then try again"
    )]
    NeedsUpgrade(PathBuf),
    #[error("no server data in {0}: start the server with `run` first, or check --state-dir")]
    NoServerData(PathBuf),
    #[error(
        "the server listens on {0}, which only this machine can reach. Pass --public-url with \
         the address the phone should use (for example the https:// address that `tailscale serve` \
         prints), or start the server on a network address with --bind"
    )]
    NeedsPublicUrl(SocketAddr),
    #[error("{0} is not an address a phone can use: start it with http:// or https://")]
    BadPublicUrl(String),
    #[error("no active paired phone matches {0}. Run `devices list`")]
    NoSuchDevice(String),
    #[error("several active phones are named {name}: revoke one by its ID ({})", ids.iter().map(DeviceId::as_str).collect::<Vec<_>>().join(", "))]
    AmbiguousDevice { name: String, ids: Vec<DeviceId> },
    #[error("could not draw the QR code: {0}")]
    Qr(String),
    #[error("the scan stopped unexpectedly: {0}")]
    ScanStopped(String),
    #[error(transparent)]
    Library(#[from] overtone_library::LibraryError),
    #[error(transparent)]
    Core(#[from] overtone_core::CoreError),
    #[error(transparent)]
    Companion(#[from] overtone_companion::CompanionError),
}
