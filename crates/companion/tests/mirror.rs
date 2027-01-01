//! Mirror mode against a real server over localhost. Only temporary
//! directories are used: the "server" library and its music, and the "Mac"
//! library and its mirror folder.
#![cfg(all(feature = "server", feature = "mirror"))]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

use overtone_companion::mirror::{
    FREE_SPACE_MARGIN_BYTES, FreeSpace, MirrorPlan, MirrorProgress, MirrorRunContext,
    ServerMirrorReport, fetch_and_plan, plan_mirror, prepare_pass, run_mirror,
};
use overtone_companion::server::{CompanionServerHandle, start_server};
use overtone_companion::{
    CatalogResponse, CompanionClient, CompanionError, CompanionOp, CompanionServerConfig,
    export_catalog,
};
use overtone_core::scan::import_paths;
use overtone_fs::ProtectedRoots;
use overtone_library::{Library, MirrorConfig, MirrorState};
use overtone_model::{HostId, OpId, RemoteTrackId, RemoteVibeId, TrackId};
use overtone_testkit::{Fixture, Signal, write_fixture};
use tempfile::TempDir;

static HOST: LazyLock<HostId> = LazyLock::new(|| HostId::new("server"));

struct World {
    dir: TempDir,
    server_lib: Library,
    mac_lib_path: PathBuf,
    mac: Library,
    mirror_root: PathBuf,
    client: CompanionClient,
    server: CompanionServerHandle,
    _runtime: tokio::runtime::Runtime,
}

fn write_audio(path: &Path, seed: u64, fixture: Fixture) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    let signal = Signal {
        seconds: 0.5,
        seed,
        ..Signal::cd(18_000.0)
    };
    write_fixture(path, &signal, fixture).expect("fixture");
}

impl World {
    fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        let server_lib_path = base.join("server.sqlite");
        let server_lib = Library::open(&server_lib_path).expect("server library");
        let mac_lib_path = base.join("mac.sqlite");
        let mac = Library::open(&mac_lib_path).expect("mac library");
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let server = runtime
            .block_on(start_server(CompanionServerConfig {
                library_path: server_lib_path,
                host_id: HOST.clone(),
                host_name: "Pi".to_owned(),
                transcode_cache_dir: base.join("transcodes"),
                transcode_cache_limit_bytes: 1 << 30,
                bind_addr: "127.0.0.1:0".parse().expect("address"),
                max_concurrent_transcodes: 1,
                epoch_marker: None,
            }))
            .expect("server");
        let url = format!("http://127.0.0.1:{}", server.port());
        let code = server.create_pairing().expect("pairing").code;
        let token = CompanionClient::pair(&url, &code, "Mac")
            .expect("pair")
            .token;
        mac.companion_client()
            .upsert_companion_host(&HOST, "Pi", &url, &token)
            .expect("host");
        let mirror_root = base.join("Mirror");
        std::fs::create_dir(&mirror_root).expect("mirror folder");
        Self {
            client: CompanionClient::new(&url, &token),
            dir,
            server_lib,
            mac_lib_path,
            mac,
            mirror_root,
            server,
            _runtime: runtime,
        }
    }

    /// A track on the server: a real file in the server's music folder, scanned.
    fn server_track(&mut self, name: &str, seed: u64) -> (TrackId, PathBuf) {
        let path = self.dir.path().join("server-music").join(name);
        let fixture = if Path::new(name).extension().is_some_and(|e| e == "wav") {
            Fixture::Wav { bits: 16 }
        } else {
            Fixture::Flac { bits: 16 }
        };
        write_audio(&path, seed, fixture);
        import_paths(&mut self.server_lib, std::slice::from_ref(&path)).expect("import");
        let canonical = std::fs::canonicalize(&path).expect("canonical");
        let id = self
            .server_lib
            .track_by_path(canonical.to_str().expect("utf-8"))
            .expect("query")
            .expect("track")
            .id;
        (id, canonical)
    }

    fn config(&self, all: bool, vibes: &[&str]) -> MirrorConfig {
        let config = MirrorConfig {
            host_id: HOST.clone(),
            root: self.mirror_root.to_string_lossy().into_owned(),
            all_tracks: all,
            vibe_slugs: vibes.iter().map(ToString::to_string).collect(),
            vibe_ids: BTreeMap::new(),
        };
        self.mac.set_mirror_config(&config).expect("config");
        config
    }

    fn catalog(&self) -> CatalogResponse {
        export_catalog(&self.server_lib, &HOST, 0).expect("catalog")
    }

    fn plan(&self, config: &MirrorConfig) -> MirrorPlan {
        self.plan_for(config, &self.catalog())
    }

    fn plan_for(&self, config: &MirrorConfig, catalog: &CatalogResponse) -> MirrorPlan {
        let links = self.mac.mirror_links(&HOST).expect("links");
        plan_mirror(catalog, &links, config, &|hash| {
            self.mac
                .mirror_candidates_with_hash(&HOST, hash)
                .expect("candidates")
        })
    }

    /// Adds a file to the Mac's library, as the app does.
    fn ingest(&self, file: &Path) -> Result<TrackId, CompanionError> {
        let mut lib = Library::open(&self.mac_lib_path)?;
        import_paths(&mut lib, &[file.to_path_buf()]).expect("import");
        lib.track_by_path(file.to_str().expect("utf-8"))?
            .map(|track| track.id)
            .ok_or_else(|| CompanionError::Mirror(format!("{} not found", file.display())))
    }

    fn try_run(
        &self,
        config: &MirrorConfig,
        catalog: &CatalogResponse,
        free: FreeSpace<'_>,
        ingest: &mut dyn FnMut(&Path) -> Result<TrackId, CompanionError>,
        cancel: &AtomicBool,
    ) -> Result<ServerMirrorReport, CompanionError> {
        self.try_run_with_progress(config, catalog, free, ingest, &|_| {}, cancel)
    }

    fn try_run_with_progress(
        &self,
        config: &MirrorConfig,
        catalog: &CatalogResponse,
        free: FreeSpace<'_>,
        ingest: &mut dyn FnMut(&Path) -> Result<TrackId, CompanionError>,
        on_progress: &dyn Fn(&MirrorProgress),
        cancel: &AtomicBool,
    ) -> Result<ServerMirrorReport, CompanionError> {
        let roots = ProtectedRoots::none();
        let plan = self.plan_for(config, catalog);
        let ctx = MirrorRunContext {
            lib: &self.mac,
            client: &self.client,
            catalog,
            config,
            roots: &roots,
            free_space: free,
            on_progress,
            cancel,
        };
        run_mirror(&ctx, &plan, ingest)
    }

    /// A pass over the catalog as it is now, counting the files it tries.
    /// `after_each_file` runs when a file has been added to the library.
    fn run_counting(
        &self,
        config: &MirrorConfig,
        after_each_file: &dyn Fn(),
    ) -> (ServerMirrorReport, u64) {
        let attempted = Cell::new(0);
        let report = self
            .try_run_with_progress(
                config,
                &self.catalog(),
                &|_| None,
                &mut |file| {
                    let track = self.ingest(file);
                    after_each_file();
                    track
                },
                // The last call, with no file name, says the pass is over.
                &|progress| {
                    attempted.set(attempted.get() + u64::from(!progress.file_name.is_empty()));
                },
                &AtomicBool::new(false),
            )
            .expect("mirror");
        (report, attempted.get())
    }

    /// Moves a file in the server's music folder and rescans the folder, as
    /// the server does on its own: the new path is a new server track, and the
    /// old one is flagged missing.
    fn move_on_server(&mut self, from: &Path, to: &Path) -> PathBuf {
        std::fs::create_dir_all(to.parent().expect("parent")).expect("mkdir");
        std::fs::rename(from, to).expect("move");
        overtone_core::scan::scan_roots(
            &mut self.server_lib,
            &[std::fs::canonicalize(self.dir.path().join("server-music")).expect("root")],
            &|_| {},
        )
        .expect("rescan");
        std::fs::canonicalize(to).expect("canonical")
    }

    /// The server's tracks that are not flagged missing.
    fn live_remote_ids(&self) -> Vec<RemoteTrackId> {
        self.catalog()
            .tracks
            .iter()
            .filter(|t| t.missing_since.is_none())
            .map(|t| t.remote_track_id)
            .collect()
    }

    fn run_with(
        &self,
        config: &MirrorConfig,
        free: impl Fn(&Path) -> Option<u64>,
        cancel: &AtomicBool,
    ) -> ServerMirrorReport {
        self.try_run(
            config,
            &self.catalog(),
            &free,
            &mut |file| self.ingest(file),
            cancel,
        )
        .expect("mirror")
    }

    fn run(&self, config: &MirrorConfig) -> ServerMirrorReport {
        self.run_with(config, |_| None, &AtomicBool::new(false))
    }
}

/// Every file under `dir`, with its bytes.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.path().is_file() {
                out.insert(
                    entry.file_name().to_string_lossy().into_owned(),
                    std::fs::read(entry.path()).expect("read"),
                );
            }
        }
    }
    out
}

#[test]
fn a_new_track_is_downloaded_checked_placed_and_linked() {
    let mut w = World::new();
    let (_, flac) = w.server_track("a.flac", 1);
    let (_, wav) = w.server_track("b.wav", 2);
    let config = w.config(true, &[]);

    let plan = w.plan(&config);
    assert_eq!(
        (plan.download.len(), plan.link.len(), plan.already),
        (2, 0, 0)
    );
    assert!(plan.download_bytes() > 0);
    let report = w.run(&config);
    assert_eq!(
        (report.downloaded, report.failed.len()),
        (2, 0),
        "{report:?}"
    );

    let mirrored = files(&w.mirror_root);
    assert_eq!(mirrored["a.flac"], std::fs::read(flac).expect("read"));
    assert_eq!(mirrored["b.wav"], std::fs::read(wav).expect("read"));
    assert_eq!(mirrored.len(), 2, "no temporary or partial file is left");
    let links = w.mac.mirror_links(&HOST).expect("links");
    assert_eq!(links.len(), 2);
    assert!(links.iter().all(|l| l.state == MirrorState::Linked));
    assert_eq!(
        w.mac.tracks().expect("tracks").len(),
        2,
        "they are ordinary tracks"
    );

    let again = w.plan(&config);
    assert_eq!(
        (again.download.len(), again.already),
        (0, 2),
        "nothing left to do"
    );
}

#[test]
fn a_track_already_on_the_mac_is_linked_without_a_download() {
    let mut w = World::new();
    let (_, source) = w.server_track("a.flac", 1);
    // The Mac already has the same audio, under another name, elsewhere.
    let mine = w.dir.path().join("my music/Artist - Title.flac");
    std::fs::create_dir_all(mine.parent().expect("parent")).expect("mkdir");
    std::fs::copy(&source, &mine).expect("copy");
    import_paths(
        &mut Library::open(&w.mac_lib_path).expect("mac"),
        std::slice::from_ref(&mine),
    )
    .expect("scan");
    let config = w.config(true, &[]);

    let plan = w.plan(&config);
    assert_eq!((plan.link.len(), plan.download.len()), (1, 0));
    let report = w.run(&config);
    assert_eq!((report.linked, report.downloaded), (1, 0));
    assert!(files(&w.mirror_root).is_empty(), "nothing was downloaded");
    let link = &w.mac.mirror_links(&HOST).expect("links")[0];
    assert_eq!(
        w.mac.track(link.track_id).expect("track").path,
        std::fs::canonicalize(&mine)
            .expect("canonical")
            .to_string_lossy()
    );
}

#[test]
fn duplicates_and_tracks_without_a_hash_are_left_for_the_user() {
    let mut w = World::new();
    let (_, source) = w.server_track("a.flac", 1);
    let mut mac = Library::open(&w.mac_lib_path).expect("mac");
    for name in ["one.flac", "two.flac"] {
        let copy = w.dir.path().join("my music").join(name);
        std::fs::create_dir_all(copy.parent().expect("parent")).expect("mkdir");
        std::fs::copy(&source, &copy).expect("copy");
        import_paths(&mut mac, &[copy]).expect("scan");
    }
    let config = w.config(true, &[]);
    let plan = w.plan(&config);
    assert_eq!(
        (plan.link.len(), plan.download.len(), plan.unmatched.len()),
        (0, 0, 1)
    );
    assert!(plan.unmatched[0].reason.contains("Several tracks"));

    // No hash on the server: it can't be checked, so it is not downloaded.
    let mut catalog = w.catalog();
    catalog.tracks[0].audio_hash = None;
    let plan = plan_mirror(&catalog, &[], &config, &|_| Vec::new());
    assert_eq!((plan.download.len(), plan.unmatched.len()), (0, 1));
}

#[test]
fn only_the_chosen_vibes_are_mirrored() {
    let mut w = World::new();
    let (a, _) = w.server_track("a.flac", 1);
    w.server_track("b.flac", 2);
    let vibe = w
        .server_lib
        .create_vibe(&"Dubs".parse().expect("path"))
        .expect("vibe");
    w.server_lib.assign_vibe(&[a], vibe.id).expect("assign");
    let config = w.config(false, &["dubs"]);
    assert_eq!(w.plan(&config).download.len(), 1);
    let report = w.run(&config);
    assert_eq!(report.downloaded, 1);
    assert!(files(&w.mirror_root).contains_key("a.flac"));
    // The server's Vibe came along, and the track is in it on the Mac too.
    let mac_track = w.mac.mirror_links(&HOST).expect("links")[0].track_id;
    let mac_vibes = w.mac.vibes().expect("vibes");
    assert_eq!(mac_vibes.len(), 1);
    assert_eq!(
        w.mac.track(mac_track).expect("track").vibes,
        [mac_vibes[0].id]
    );
    assert!(
        w.plan(&w.config(true, &[])).download.len() == 1,
        "everything is a choice"
    );
}

#[test]
fn a_file_with_the_same_name_is_never_overwritten() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    // The DJ already has a different file called a.flac in the folder.
    std::fs::write(w.mirror_root.join("a.flac"), b"the DJ's own file").expect("write");
    let config = w.config(true, &[]);
    let report = w.run(&config);
    assert_eq!(report.downloaded, 1, "{report:?}");
    let mirrored = files(&w.mirror_root);
    assert_eq!(mirrored["a.flac"], b"the DJ's own file");
    assert!(mirrored.contains_key("a (2).flac"));
    assert_eq!(mirrored.len(), 2);
}

#[test]
fn a_track_the_server_drops_stays_on_the_mac_flagged_gone() {
    let mut w = World::new();
    let (id, _) = w.server_track("a.flac", 1);
    let config = w.config(true, &[]);
    w.run(&config);
    let before = files(&w.mirror_root);

    // The server's operator removes the track from its library.
    w.server_lib.forget_track(id).expect("forget");
    let plan = w.plan(&config);
    assert_eq!(plan.gone.len(), 1);
    let report = w.run(&config);
    assert_eq!(report.gone, 1);
    assert_eq!(files(&w.mirror_root), before, "the file is untouched");
    let link = &w.mac.mirror_links(&HOST).expect("links")[0];
    assert_eq!(link.state, MirrorState::Gone);
    assert!(
        w.mac.track(link.track_id).is_ok(),
        "the track is still in the library"
    );
}

#[test]
fn audio_the_server_replaced_arrives_as_a_new_file_and_the_old_one_stays() {
    let mut w = World::new();
    let (id, server_file) = w.server_track("a.flac", 1);
    let config = w.config(true, &[]);
    w.run(&config);
    let first = files(&w.mirror_root)["a.flac"].clone();

    // The server's copy is replaced by different audio, and rescanned.
    write_audio(&server_file, 99, Fixture::Flac { bits: 16 });
    let mut lib = Library::open(&w.dir.path().join("server.sqlite")).expect("server");
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&server_file)
        .expect("open")
        .set_modified(later)
        .expect("mtime");
    import_paths(&mut lib, &[server_file]).expect("rescan");
    assert_eq!(lib.track(id).expect("track").id, id);

    let plan = w.plan(&config);
    assert_eq!((plan.superseded.len(), plan.download.len()), (1, 0));
    let report = w.run(&config);
    assert_eq!((report.superseded, report.downloaded), (1, 1), "{report:?}");
    let mirrored = files(&w.mirror_root);
    assert_eq!(
        mirrored["a.flac"], first,
        "the old file is exactly as it was"
    );
    assert_ne!(
        mirrored["a (2).flac"], first,
        "the new audio is its own file"
    );
    let states: Vec<_> = w
        .mac
        .mirror_links(&HOST)
        .expect("links")
        .iter()
        .map(|l| l.state)
        .collect();
    assert!(states.contains(&MirrorState::Superseded) && states.contains(&MirrorState::Linked));
    assert_eq!(w.plan(&config).already, 1);
}

#[test]
fn a_full_disk_stops_before_downloading() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    let config = w.config(true, &[]);
    let report = w.run_with(&config, |_| Some(1024), &AtomicBool::new(false));
    assert!(report.out_of_space);
    assert_eq!(report.downloaded, 0);
    assert!(files(&w.mirror_root).is_empty(), "no partial file either");
}

#[test]
fn a_download_stopped_part_way_picks_up_where_it_left_off() {
    let mut w = World::new();
    let (_, source) = w.server_track("a.flac", 1);
    let bytes = std::fs::read(&source).expect("read");
    let config = w.config(true, &[]);
    let hash = w.catalog().tracks[0].audio_hash.clone().expect("hash");
    let part = w
        .mirror_root
        .join(format!(".{}.part", hash.replace([':', '/'], "_")));
    std::fs::write(&part, &bytes[..bytes.len() / 2]).expect("partial");
    let tag = w.mirror_root.join(format!(
        "{}.etag",
        part.file_name().expect("name").to_string_lossy()
    ));
    std::fs::write(&tag, server_file_tag(&source)).expect("tag");

    let report = w.run(&config);
    assert_eq!(
        (report.downloaded, report.failed.len()),
        (1, 0),
        "{report:?}"
    );
    assert_eq!(files(&w.mirror_root)["a.flac"], bytes);
    assert!(!part.exists() && !tag.exists());
}

/// The server's name for this version of a file.
fn server_file_tag(path: &Path) -> String {
    let meta = std::fs::metadata(path).expect("metadata");
    let modified = meta
        .modified()
        .expect("modified")
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970");
    format!("\"{:x}-{:x}\"", meta.len(), modified.as_nanos())
}

#[test]
fn a_partial_file_of_another_version_is_started_again() {
    let mut w = World::new();
    let (id, source) = w.server_track("a.flac", 1);
    let bytes = std::fs::read(&source).expect("read");
    let dest = w.dir.path().join("partial");
    let tag = w.dir.path().join("partial.etag");
    let stale = vec![7u8; bytes.len() / 2];
    let download = || {
        w.client
            .download_original_resumable(RemoteTrackId(id.0), &dest)
            .expect("download");
        assert!(!tag.exists());
        std::fs::read(&dest).expect("read")
    };

    // The right version goes on from what is there, whatever it holds.
    std::fs::write(&dest, &stale).expect("partial");
    std::fs::write(&tag, server_file_tag(&source)).expect("tag");
    let resumed = download();
    assert_eq!(resumed[..stale.len()], stale);
    assert_eq!(resumed[stale.len()..], bytes[stale.len()..]);

    // Retagged at the same size since, or never named: from the start.
    for old_tag in [Some("\"1-1\""), None] {
        std::fs::write(&dest, &stale).expect("partial");
        if let Some(old_tag) = old_tag {
            std::fs::write(&tag, old_tag).expect("tag");
        }
        assert_eq!(download(), bytes);
    }
}

#[test]
fn mirroring_again_after_stopping_links_the_copies_of_duplicates() {
    let mut w = World::new();
    let (one, _) = w.server_track("one/a.flac", 1);
    let (two, _) = w.server_track("two/a.flac", 1);
    let config = w.config(true, &[]);
    assert_eq!(w.run(&config).downloaded, 2);
    let links = |w: &World| -> BTreeMap<RemoteTrackId, TrackId> {
        let links = w.mac.mirror_links(&HOST).expect("links");
        links
            .into_iter()
            .map(|link| (link.remote_track_id, link.track_id))
            .collect()
    };
    let before = links(&w);
    assert_eq!(
        before.keys().copied().collect::<Vec<_>>(),
        [RemoteTrackId(one.0), RemoteTrackId(two.0)]
    );

    w.mac.remove_mirror_config(&HOST).expect("stop");
    let config = w.config(true, &[]);
    let report = w.run(&config);
    assert_eq!((report.linked, report.downloaded), (2, 0), "{report:?}");
    assert_eq!(links(&w), before, "each to the track it was");
}

#[test]
fn audio_replaced_with_a_file_the_mac_has_is_linked_not_downloaded() {
    let mut w = World::new();
    let (id, source) = w.server_track("a.flac", 1);
    let config = w.config(true, &[]);
    w.run(&config);
    // A better rip of the same track, copied from the Mac over the server's.
    let mine = w.dir.path().join("my music/better.flac");
    write_audio(&mine, 2, Fixture::Flac { bits: 16 });
    let mine = std::fs::canonicalize(&mine).expect("canonical");
    let mine = w.ingest(&mine).expect("ingest");
    write_audio(&source, 2, Fixture::Flac { bits: 16 });
    std::fs::File::options()
        .write(true)
        .open(&source)
        .expect("open")
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .expect("mtime");
    import_paths(&mut w.server_lib, &[source]).expect("rescan");

    let files_before = files(&w.mirror_root);
    let report = w.run(&config);
    assert_eq!(
        (report.superseded, report.linked, report.downloaded),
        (1, 1, 0),
        "{report:?}"
    );
    assert_eq!(files(&w.mirror_root), files_before);
    let (_, link) = w.mac.mirror_link_for_track(mine).expect("q").expect("link");
    assert_eq!(
        (link.remote_track_id, link.state),
        (RemoteTrackId(id.0), MirrorState::Linked)
    );
    assert_eq!(w.plan(&config).already, 1);
}

#[test]
fn a_download_that_does_not_match_is_refused_and_tried_again_next_time() {
    let mut w = World::new();
    let (_, source) = w.server_track("a.flac", 1);
    let bytes = std::fs::read(&source).expect("read");
    let config = w.config(true, &[]);
    let hash = w.catalog().tracks[0].audio_hash.clone().expect("hash");
    let part = w
        .mirror_root
        .join(format!(".{}.part", hash.replace([':', '/'], "_")));
    // A damaged partial file: right size to resume from, wrong bytes.
    std::fs::write(&part, vec![7u8; bytes.len() / 2]).expect("damaged");
    let tag = format!("{}.etag", part.display());
    std::fs::write(tag, server_file_tag(&source)).expect("tag");

    let report = w.run(&config);
    assert_eq!(report.downloaded, 0);
    assert_eq!(report.failed.len(), 1);
    assert!(
        files(&w.mirror_root).is_empty(),
        "nothing wrong was placed or left"
    );
    assert_eq!(w.run(&config).downloaded, 1, "the next pass starts clean");
}

#[test]
fn stopping_leaves_the_rest_for_next_time() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    w.server_track("b.flac", 2);
    let config = w.config(true, &[]);
    let report = w.run_with(&config, |_| None, &AtomicBool::new(true));
    assert!(report.cancelled);
    assert_eq!(report.downloaded, 0);
    assert_eq!(w.run(&config).downloaded, 2);
}

#[cfg(unix)]
#[test]
fn a_folder_reached_through_a_link_works_like_any_other() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    w.server_track("b.flac", 2);
    let link = w.mirror_root.with_file_name("Link to the mirror");
    std::os::unix::fs::symlink(&w.mirror_root, &link).expect("link");
    w.mirror_root = link;
    let config = w.config(true, &[]);
    let report = w.run(&config);
    assert_eq!(
        (report.downloaded, report.failed.len()),
        (2, 0),
        "{report:?}"
    );
    assert_eq!(w.plan(&config).already, 2);
}

#[test]
fn a_missing_folder_is_not_created() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    // The disk the folder is on is not connected.
    std::fs::remove_dir(&w.mirror_root).expect("unplug");
    let config = w.config(true, &[]);
    let result = w.try_run(
        &config,
        &w.catalog(),
        &|_| None,
        &mut |file| w.ingest(file),
        &AtomicBool::new(false),
    );
    assert!(matches!(result, Err(CompanionError::MirrorFolder { .. })));
    assert!(!w.mirror_root.exists());
}

#[test]
fn a_pass_that_would_not_fit_downloads_nothing() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    w.server_track("b.flac", 2);
    let config = w.config(true, &[]);
    let all = w.plan(&config).download_bytes();
    let just_short = FREE_SPACE_MARGIN_BYTES + all - 1;
    let report = w.run_with(&config, |_| Some(just_short), &AtomicBool::new(false));
    assert!(report.out_of_space);
    assert_eq!(report.downloaded, 0, "each file alone would fit");
    assert!(files(&w.mirror_root).is_empty());

    let report = w.run_with(&config, |_| Some(just_short + 1), &AtomicBool::new(false));
    assert_eq!((report.downloaded, report.out_of_space), (2, false));
}

#[test]
fn a_file_that_was_placed_but_not_added_is_picked_up_without_a_second_copy() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    w.server_track("b.flac", 2);
    let config = w.config(true, &[]);
    // Adding the first file to the library fails, as it would in a crash.
    let mut calls = 0;
    let report = w
        .try_run(
            &config,
            &w.catalog(),
            &|_| None,
            &mut |file| {
                calls += 1;
                if calls == 1 {
                    Err(CompanionError::Mirror("busy".to_owned()))
                } else {
                    w.ingest(file)
                }
            },
            &AtomicBool::new(false),
        )
        .expect("the other file still goes through");
    assert_eq!((report.downloaded, report.failed.len()), (1, 1));
    let placed = files(&w.mirror_root);
    assert_eq!(placed.len(), 2);

    let report = w.run(&config);
    assert_eq!(
        (report.linked, report.downloaded, report.failed.len()),
        (1, 0, 0)
    );
    assert_eq!(files(&w.mirror_root), placed, "no second copy");
    assert_eq!(w.plan(&config).already, 2);
}

#[test]
fn two_server_tracks_with_the_same_audio_and_name_get_a_file_each() {
    let mut w = World::new();
    w.server_track("one/a.flac", 1);
    w.server_track("two/a.flac", 1);
    let config = w.config(true, &[]);
    let report = w.run(&config);
    assert_eq!(report.downloaded, 2, "{report:?}");
    let names: Vec<String> = files(&w.mirror_root).into_keys().collect();
    assert_eq!(names, ["a (2).flac", "a.flac"]);
    assert_eq!(w.plan(&config).already, 2);
}

#[test]
fn a_file_that_is_not_named_like_audio_is_refused() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    let config = w.config(true, &[]);
    let mut catalog = w.catalog();
    catalog.tracks[0].file_name = "a.command".to_owned();
    let report = w
        .try_run(
            &config,
            &catalog,
            &|_| None,
            &mut |file| w.ingest(file),
            &AtomicBool::new(false),
        )
        .expect("mirror");
    assert_eq!((report.downloaded, report.failed.len()), (0, 1));
    assert!(files(&w.mirror_root).is_empty());
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_a_partial_file_is_not_written_through() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    let config = w.config(true, &[]);
    let hash = w.catalog().tracks[0].audio_hash.clone().expect("hash");
    let part = format!(".{}.part", hash.replace([':', '/'], "_"));
    let mine = w.dir.path().join("mine.txt");
    std::fs::write(&mine, b"").expect("write");
    std::os::unix::fs::symlink(&mine, w.mirror_root.join(part)).expect("link");
    let report = w.run(&config);
    assert_eq!((report.downloaded, report.failed.len()), (0, 1));
    assert_eq!(std::fs::read(&mine).expect("read"), b"");
}

#[test]
fn the_servers_ids_for_its_vibes_are_kept_for_later_edits() {
    let mut w = World::new();
    let (a, _) = w.server_track("a.flac", 1);
    let dubs = w
        .server_lib
        .create_vibe(&"Dubs".parse().expect("path"))
        .expect("vibe")
        .id;
    w.server_lib.assign_vibe(&[a], dubs).expect("assign");
    let config = w.config(true, &[]);
    w.run(&config);
    let mine = w.mac.vibes().expect("vibes")[0].id;
    let map = w
        .mac
        .companion_client()
        .companion_vibe_map(&HOST)
        .expect("map");
    assert_eq!(map.get(&RemoteVibeId(dubs.0)), Some(&mine));

    // A rename on the server does not lose the match.
    w.server_lib
        .rename_vibe(dubs, &"Rollers".parse().expect("path"))
        .expect("rename");
    w.run(&config);
    let map = w
        .mac
        .companion_client()
        .companion_vibe_map(&HOST)
        .expect("map");
    assert_eq!(map.get(&RemoteVibeId(dubs.0)), Some(&mine));
}

#[test]
fn a_file_moved_on_the_server_is_linked_to_its_new_id_and_not_downloaded_again() {
    let mut w = World::new();
    let (_, file) = w.server_track("one/a.flac", 1);
    let config = w.config(true, &[]);
    w.run(&config);
    let mirrored = files(&w.mirror_root);
    let before = w.mac.mirror_links(&HOST).expect("links");
    assert_eq!(before.len(), 1);

    // The server's operator moves the file to another folder.
    let music = w.dir.path().join("server-music");
    w.move_on_server(&file, &music.join("two/a.flac"));
    let new_id = w.live_remote_ids();
    assert_eq!(new_id.len(), 1);
    assert_ne!(new_id[0], before[0].remote_track_id, "a new server track");

    let plan = w.plan(&config);
    assert_eq!(
        (plan.moved.len(), plan.download.len(), plan.gone.len()),
        (1, 0, 0),
        "{plan:?}"
    );
    let report = w.run(&config);
    assert_eq!(
        (
            report.moved,
            report.downloaded,
            report.gone,
            report.failed.len()
        ),
        (1, 0, 0, 0),
        "{report:?}"
    );
    assert_eq!(files(&w.mirror_root), mirrored, "one file, untouched");
    let after = w.mac.mirror_links(&HOST).expect("links");
    assert_eq!(after.len(), 1, "no second track");
    assert_eq!(
        after[0].track_id, before[0].track_id,
        "the same local track"
    );
    assert_eq!(after[0].remote_track_id, new_id[0]);
    assert_eq!(after[0].state, MirrorState::Linked);
    assert_eq!(w.mac.tracks().expect("tracks").len(), 1);
    assert_eq!(w.plan(&config).already, 1, "nothing left to do");
}

#[test]
fn a_link_that_was_already_gone_follows_the_file_when_it_turns_up_elsewhere() {
    let mut w = World::new();
    let (_, file) = w.server_track("one/a.flac", 1);
    let config = w.config(true, &[]);
    w.run(&config);
    let mirrored = files(&w.mirror_root);

    // The file leaves the server, and a pass notices.
    let music = w.dir.path().join("server-music");
    let hidden = w.dir.path().join("away/a.flac");
    w.move_on_server(&file, &hidden);
    assert_eq!(w.run(&config).gone, 1);
    assert_eq!(
        w.mac.mirror_links(&HOST).expect("links")[0].state,
        MirrorState::Gone
    );

    // Later it comes back under another folder.
    w.move_on_server(&hidden, &music.join("two/a.flac"));
    let report = w.run(&config);
    assert_eq!(
        (report.moved, report.downloaded, report.gone),
        (1, 0, 0),
        "{report:?}"
    );
    assert_eq!(files(&w.mirror_root), mirrored);
    let links = w.mac.mirror_links(&HOST).expect("links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].state, MirrorState::Linked);
    assert_eq!(links[0].remote_track_id, w.live_remote_ids()[0]);
}

#[test]
fn a_chosen_vibe_follows_a_rename_on_the_server() {
    let mut w = World::new();
    let (a, _) = w.server_track("a.flac", 1);
    let (b, _) = w.server_track("b.flac", 2);
    let dubs = w
        .server_lib
        .create_vibe(&"Dubs".parse().expect("path"))
        .expect("vibe");
    w.server_lib.assign_vibe(&[a], dubs.id).expect("assign");
    let config = w.config(false, &["dubs"]);

    // A first look remembers the server's ID for the choice.
    let (catalog, seen, plan) = fetch_and_plan(&w.mac, &w.client, &config).expect("plan");
    assert_eq!(seen.vibe_ids.get("dubs"), Some(&RemoteVibeId(dubs.id.0)));
    assert_eq!(plan.download.len(), 1);
    assert_eq!(w.mac.mirror_config(&HOST).expect("get"), Some(seen.clone()));
    w.try_run(
        &seen,
        &catalog,
        &|_| None,
        &mut |f| w.ingest(f),
        &AtomicBool::new(false),
    )
    .expect("mirror");

    // The server renames the Vibe and puts another track in it.
    w.server_lib
        .rename_vibe(dubs.id, &"Rollers".parse().expect("path"))
        .expect("rename");
    w.server_lib.assign_vibe(&[b], dubs.id).expect("assign");
    let stored = w.mac.mirror_config(&HOST).expect("get").expect("config");
    let (_, now, plan) = fetch_and_plan(&w.mac, &w.client, &stored).expect("plan");
    assert_eq!(now.vibe_slugs, ["rollers"], "the choice followed the Vibe");
    assert_eq!(now.vibe_ids.get("rollers"), Some(&RemoteVibeId(dubs.id.0)));
    assert_eq!(plan.download.len(), 1, "the new track in it is mirrored");
    assert!(plan.missing_vibes.is_empty());
    assert_eq!(w.mac.mirror_config(&HOST).expect("get"), Some(now), "saved");

    // The server deletes the Vibe: nothing is mirrored for it, and that shows.
    w.server_lib.delete_vibe(dubs.id).expect("delete");
    let stored = w.mac.mirror_config(&HOST).expect("get").expect("config");
    let (catalog, kept, plan) = fetch_and_plan(&w.mac, &w.client, &stored).expect("plan");
    assert_eq!(
        kept.vibe_slugs,
        ["rollers"],
        "still chosen until the user says"
    );
    assert_eq!(
        (plan.download.len(), plan.missing_vibes.clone()),
        (0, vec!["rollers".to_owned()])
    );
    let report = w
        .try_run(
            &kept,
            &catalog,
            &|_| None,
            &mut |f| w.ingest(f),
            &AtomicBool::new(false),
        )
        .expect("mirror");
    assert_eq!(report.missing_vibes, ["rollers"]);
}

#[test]
fn a_vibe_renamed_on_this_mac_is_followed_because_the_edit_goes_first() {
    let mut w = World::new();
    let (a, _) = w.server_track("a.flac", 1);
    let dubs = w
        .server_lib
        .create_vibe(&"Dubs".parse().expect("path"))
        .expect("vibe");
    w.server_lib.assign_vibe(&[a], dubs.id).expect("assign");
    let config = w.config(false, &["dubs"]);
    fetch_and_plan(&w.mac, &w.client, &config).expect("remember the ID");

    // The rename is made here and waits in the queue, as the app queues it.
    let host = w
        .mac
        .companion_client()
        .companion_host(&HOST)
        .expect("get")
        .expect("host");
    let rename = CompanionOp::VibeRename {
        old_slug: "dubs".to_owned(),
        new_path: "Rollers".to_owned(),
        vibe_id: Some(RemoteVibeId(dubs.id.0)),
    };
    w.mac
        .companion_client()
        .enqueue_companion_op(
            &OpId::new("rename-1"),
            &HOST,
            rename.kind(),
            rename.remote_track_id(),
            &serde_json::to_string(&rename).expect("json"),
        )
        .expect("queue");

    // A pass sends it before it fetches the catalog, so the choice follows.
    let stored = w.mac.mirror_config(&HOST).expect("get").expect("config");
    let pass = prepare_pass(&w.mac, &host, &w.client, &stored).expect("pass");
    assert_eq!((pass.edits_sent, pass.edits_rejected), (1, 0));
    assert_eq!(pass.config.vibe_slugs, ["rollers"]);
    assert!(pass.plan.missing_vibes.is_empty(), "{:?}", pass.plan);
    assert_eq!(w.mac.mirror_config(&HOST).expect("get"), Some(pass.config));
}

#[test]
fn a_server_that_disappears_ends_the_pass_after_one_more_file() {
    let mut w = World::new();
    for (name, seed) in [("a.flac", 1), ("b.flac", 2), ("c.flac", 3), ("d.flac", 4)] {
        w.server_track(name, seed);
    }
    let config = w.config(true, &[]);
    let addr = w.server.addr();
    let stopped_once = Cell::new(false);
    let (report, attempted) = w.run_counting(&config, &|| {
        if !stopped_once.replace(true) {
            // The first file is in. Now the server goes away.
            w.server.shutdown();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while std::net::TcpStream::connect(addr).is_ok() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "server at {addr} still accepted connections 10s after shutdown"
                );
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    });
    assert_eq!(report.downloaded, 1, "{report:?}");
    assert_eq!(attempted, 2, "one more file was tried, then the pass ended");
    assert_eq!(report.failed.len(), 1, "the other two were never attempted");
    let reason = report.stopped.as_deref().expect("a reason");
    assert!(reason.contains("isn't answering"), "{reason}");
    assert_eq!(files(&w.mirror_root).len(), 1, "what finished stays");
    assert_eq!(w.mac.mirror_links(&HOST).expect("links").len(), 1);
}

#[test]
fn a_revoked_token_ends_the_pass_with_a_reason() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    w.server_track("b.flac", 2);
    let config = w.config(true, &[]);
    for device in w
        .server_lib
        .companion_server()
        .list_companion_devices()
        .expect("devices")
    {
        w.server_lib
            .companion_server()
            .revoke_companion_device(&device.device_id)
            .expect("revoke");
    }
    let (report, attempted) = w.run_counting(&config, &|| {});
    assert_eq!((report.downloaded, attempted), (0, 1), "{report:?}");
    assert!(
        report
            .stopped
            .as_deref()
            .expect("a reason")
            .contains("Reconnect")
    );
    assert!(files(&w.mirror_root).is_empty());
}

#[test]
fn one_file_that_fails_while_the_server_is_fine_does_not_end_the_pass() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    w.server_track("b.flac", 2);
    let config = w.config(true, &[]);
    let mut catalog = w.catalog();
    catalog.tracks[0].file_name = "a.command".to_owned();
    let report = w
        .try_run(
            &config,
            &catalog,
            &|_| None,
            &mut |file| w.ingest(file),
            &AtomicBool::new(false),
        )
        .expect("mirror");
    assert_eq!(
        (report.downloaded, report.failed.len()),
        (1, 1),
        "{report:?}"
    );
    assert_eq!(report.stopped, None);
}

#[test]
fn a_folder_that_disappears_ends_the_pass() {
    let mut w = World::new();
    for (name, seed) in [("a.flac", 1), ("b.flac", 2), ("c.flac", 3)] {
        w.server_track(name, seed);
    }
    let config = w.config(true, &[]);
    let removed = Cell::new(false);
    let (report, attempted) = w.run_counting(&config, &|| {
        if !removed.replace(true) {
            // The disk is unplugged after the first file. This is a
            // temporary folder made by the test.
            std::fs::remove_dir_all(&w.mirror_root).expect("unplug");
        }
    });
    assert_eq!(report.downloaded, 1, "{report:?}");
    assert_eq!(attempted, 2);
    assert!(
        report
            .stopped
            .as_deref()
            .expect("a reason")
            .contains("connect the disk")
    );
    assert!(!w.mirror_root.exists(), "the folder is not made again");
}

#[test]
fn a_finished_pass_tells_the_server_which_catalog_it_saw() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    let config = w.config(true, &[]);
    let stored = |w: &World| {
        let host = w
            .mac
            .companion_client()
            .companion_host(&HOST)
            .expect("get")
            .expect("host");
        (
            host.last_rev,
            w.mac
                .companion_client()
                .companion_host_epoch(&HOST)
                .expect("epoch"),
        )
    };
    assert_eq!(stored(&w), (0, None));

    // A pass that stops early has not acted on the catalog: nothing is stored.
    let catalog = w.client.fetch_catalog(0, None).expect("catalog");
    assert!(catalog.server_rev > 0 && !catalog.catalog_epoch.is_empty());
    let run = |free: FreeSpace<'_>, cancel: bool| {
        w.try_run(
            &config,
            &catalog,
            free,
            &mut |f| w.ingest(f),
            &AtomicBool::new(cancel),
        )
        .expect("mirror")
    };
    assert!(run(&|_| Some(1024), false).out_of_space);
    assert!(run(&|_| None, true).cancelled);
    assert_eq!(stored(&w), (0, None));
    // Also when the disk fills up after the pass has started: the total fits and
    // the first file does, and then something else takes the space.
    let calls = Cell::new(0);
    let filling = |_: &Path| {
        calls.set(calls.get() + 1);
        Some(if calls.get() <= 2 { u64::MAX } else { 1024 })
    };
    w.server_track("b.flac", 2);
    let catalog = w.client.fetch_catalog(0, None).expect("catalog");
    let report = w
        .try_run(
            &config,
            &catalog,
            &filling,
            &mut |f| w.ingest(f),
            &AtomicBool::new(false),
        )
        .expect("mirror");
    assert_eq!(
        (report.downloaded, report.out_of_space),
        (1, true),
        "{report:?}"
    );
    assert_eq!(stored(&w), (0, None));

    // A finished one stores its revision and epoch.
    let catalog = w.client.fetch_catalog(0, None).expect("catalog");
    let report = w
        .try_run(
            &config,
            &catalog,
            &|_| None,
            &mut |f| w.ingest(f),
            &AtomicBool::new(false),
        )
        .expect("mirror");
    assert_eq!(
        (report.downloaded, report.out_of_space),
        (1, false),
        "{report:?}"
    );
    assert_eq!(
        stored(&w),
        (catalog.server_rev, Some(catalog.catalog_epoch.clone()))
    );
}

#[test]
fn a_pass_that_stopped_because_the_folder_went_stores_no_catalog() {
    let mut w = World::new();
    w.server_track("a.flac", 1);
    w.server_track("b.flac", 2);
    let config = w.config(true, &[]);
    let (report, _) = w.run_counting(&config, &|| {
        // This is a temporary folder made by the test.
        let _ = std::fs::remove_dir_all(&w.mirror_root);
    });
    assert!(report.stopped.is_some(), "{report:?}");
    let host = w
        .mac
        .companion_client()
        .companion_host(&HOST)
        .expect("get")
        .expect("host");
    assert_eq!(host.last_rev, 0);
    assert_eq!(
        w.mac
            .companion_client()
            .companion_host_epoch(&HOST)
            .expect("epoch"),
        None
    );
}
