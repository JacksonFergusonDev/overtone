//! Persistence for mirror mode: which server a Mac mirrors, where the files
//! go, and which local track is which server track.

use std::collections::BTreeMap;

use overtone_model::{HostId, RemoteTrackId, RemoteVibeId, TrackId, UnixMillis};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{Library, LibraryError, now_millis};

/// What a Mac mirrors from one server, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorConfig {
    pub host_id: HostId,
    /// Folder the downloaded files go into.
    pub root: String,
    /// Mirror every track, not just the chosen Vibes.
    pub all_tracks: bool,
    /// Slugs of the Vibes to mirror when `all_tracks` is off.
    pub vibe_slugs: Vec<String>,
    /// The server's ID for each chosen slug that is known. A slug changes when
    /// the Vibe is renamed on the server and the ID does not, so this is what
    /// lets the choice follow a rename.
    pub vibe_ids: BTreeMap<String, RemoteVibeId>,
}

/// How a local track relates to a server track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MirrorState {
    Linked,
    Superseded,
    Gone,
}

impl MirrorState {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Linked => "linked",
            Self::Superseded => "superseded",
            Self::Gone => "gone",
        }
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "superseded" => Self::Superseded,
            "gone" => Self::Gone,
            _ => Self::Linked,
        }
    }
}

/// One local track linked to a server track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorLink {
    pub track_id: TrackId,
    pub remote_track_id: RemoteTrackId,
    /// The server's audio hash when the link was made.
    pub remote_audio_hash: Option<String>,
    pub state: MirrorState,
    pub linked_at: UnixMillis,
}

impl Library {
    /// Starts or changes mirroring from `config.host_id`, which must be a
    /// paired host.
    pub fn set_mirror_config(&self, config: &MirrorConfig) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO mirror_hosts (host_id, root, all_tracks, vibe_slugs, vibe_ids) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (host_id) DO UPDATE SET root = excluded.root, \
             all_tracks = excluded.all_tracks, vibe_slugs = excluded.vibe_slugs, \
             vibe_ids = excluded.vibe_ids",
            params![
                config.host_id.as_str(),
                config.root,
                config.all_tracks,
                serde_json::to_string(&config.vibe_slugs).unwrap_or_else(|_| "[]".to_owned()),
                serde_json::to_string(&config.vibe_ids).unwrap_or_else(|_| "{}".to_owned()),
            ],
        )?;
        Ok(())
    }

    /// Changes only the chosen Vibes of a mirror, which a pass does when the
    /// server renamed one. The folder and the scope stay as they are.
    pub fn set_mirror_vibes(
        &self,
        host_id: &HostId,
        vibe_slugs: &[String],
        vibe_ids: &BTreeMap<String, RemoteVibeId>,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE mirror_hosts SET vibe_slugs = ?2, vibe_ids = ?3 WHERE host_id = ?1",
            params![
                host_id.as_str(),
                serde_json::to_string(vibe_slugs).unwrap_or_else(|_| "[]".to_owned()),
                serde_json::to_string(vibe_ids).unwrap_or_else(|_| "{}".to_owned()),
            ],
        )?;
        Ok(())
    }

    pub fn mirror_config(&self, host_id: &HostId) -> Result<Option<MirrorConfig>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT host_id, root, all_tracks, vibe_slugs, vibe_ids \
                 FROM mirror_hosts WHERE host_id = ?1",
                [host_id.as_str()],
                decode_config,
            )
            .optional()?)
    }

    /// Every server this Mac mirrors.
    pub fn mirror_configs(&self) -> Result<Vec<MirrorConfig>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT host_id, root, all_tracks, vibe_slugs, vibe_ids FROM mirror_hosts")?;
        let rows = stmt.query_map([], decode_config)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Stops mirroring `host_id`. Links go with it; no track or file does.
    pub fn remove_mirror_config(&self, host_id: &HostId) -> Result<(), LibraryError> {
        let tx = self.write_tx()?;
        tx.execute(
            "DELETE FROM mirror_hosts WHERE host_id = ?1",
            [host_id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM mirror_tracks WHERE host_id = ?1",
            [host_id.as_str()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Every link for `host_id`.
    pub fn mirror_links(&self, host_id: &HostId) -> Result<Vec<MirrorLink>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT track_id, remote_track_id, remote_audio_hash, state, linked_at \
             FROM mirror_tracks WHERE host_id = ?1 ORDER BY linked_at, track_id",
        )?;
        let rows = stmt.query_map([host_id.as_str()], |row| {
            Ok(MirrorLink {
                track_id: TrackId(row.get(0)?),
                remote_track_id: RemoteTrackId(row.get(1)?),
                remote_audio_hash: row.get(2)?,
                state: MirrorState::parse(&row.get::<_, String>(3)?),
                linked_at: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The server track a local track is linked to, if it is.
    pub fn mirror_link_for_track(
        &self,
        track: TrackId,
    ) -> Result<Option<(HostId, MirrorLink)>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT host_id, remote_track_id, remote_audio_hash, state, linked_at \
                 FROM mirror_tracks WHERE track_id = ?1 AND state <> 'superseded'",
                [track.0],
                |row| {
                    Ok((
                        HostId::new(row.get::<_, String>(0)?),
                        MirrorLink {
                            track_id: track,
                            remote_track_id: RemoteTrackId(row.get(1)?),
                            remote_audio_hash: row.get(2)?,
                            state: MirrorState::parse(&row.get::<_, String>(3)?),
                            linked_at: row.get(4)?,
                        },
                    ))
                },
            )
            .optional()?)
    }

    /// Links `track` to the server's track `remote_track_id`, or updates the
    /// link it already has.
    pub fn link_mirror_track(
        &self,
        host_id: &HostId,
        track: TrackId,
        remote_track_id: RemoteTrackId,
        remote_audio_hash: Option<&str>,
        state: MirrorState,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO mirror_tracks \
             (track_id, host_id, remote_track_id, remote_audio_hash, state, linked_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT (track_id) DO UPDATE SET host_id = excluded.host_id, \
             remote_track_id = excluded.remote_track_id, \
             remote_audio_hash = excluded.remote_audio_hash, state = excluded.state",
            params![
                track.0,
                host_id.as_str(),
                remote_track_id.0,
                remote_audio_hash,
                state.as_str(),
                now_millis()
            ],
        )?;
        Ok(())
    }

    /// The server changed the audio of a track: `old` stays, flagged
    /// superseded, and `new` (a new file) takes over the link. One
    /// transaction, because a server track has one live link at a time.
    pub fn supersede_mirror_track(
        &self,
        host_id: &HostId,
        old: TrackId,
        new: TrackId,
        remote_track_id: RemoteTrackId,
        remote_audio_hash: &str,
    ) -> Result<(), LibraryError> {
        let tx = self.write_tx()?;
        tx.execute(
            "UPDATE mirror_tracks SET state = 'superseded' WHERE track_id = ?1",
            [old.0],
        )?;
        tx.execute(
            "INSERT INTO mirror_tracks \
             (track_id, host_id, remote_track_id, remote_audio_hash, state, linked_at) \
             VALUES (?1, ?2, ?3, ?4, 'linked', ?5) \
             ON CONFLICT (track_id) DO UPDATE SET host_id = excluded.host_id, \
             remote_track_id = excluded.remote_track_id, \
             remote_audio_hash = excluded.remote_audio_hash, state = 'linked'",
            params![
                new.0,
                host_id.as_str(),
                remote_track_id.0,
                remote_audio_hash,
                now_millis()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Changes only the state of a link.
    pub fn set_mirror_state(&self, track: TrackId, state: MirrorState) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE mirror_tracks SET state = ?2 WHERE track_id = ?1",
            params![track.0, state.as_str()],
        )?;
        Ok(())
    }

    /// Tracks in the library with this audio hash that could be matched to a
    /// track of the server `host_id`: files on this computer that are present,
    /// and not a phone-style placeholder, not a replaced (superseded) file, and
    /// not linked to another server. One that has no link is a plain match. One
    /// that is linked to this server is here too, because the server may have
    /// moved its track: the plan decides, from the catalog, whether the link
    /// still is live.
    ///
    /// Each comes with its file name, which tells copies of one audio apart.
    pub fn mirror_candidates_with_hash(
        &self,
        host_id: &HostId,
        hash: &str,
    ) -> Result<Vec<(TrackId, String)>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.path FROM tracks t LEFT JOIN mirror_tracks m ON m.track_id = t.id \
             WHERE t.audio_hash = ?2 AND t.missing_since IS NULL \
             AND NOT EXISTS (SELECT 1 FROM companion_tracks c WHERE c.track_id = t.id) \
             AND (m.track_id IS NULL OR (m.host_id = ?1 AND m.state IN ('linked', 'gone'))) \
             ORDER BY t.id",
        )?;
        let rows = stmt.query_map(params![host_id.as_str(), hash], |row| {
            let path: String = row.get(1)?;
            let name = path.rsplit(std::path::is_separator).next().unwrap_or(&path);
            Ok((TrackId(row.get(0)?), name.to_owned()))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

fn decode_config(row: &rusqlite::Row<'_>) -> rusqlite::Result<MirrorConfig> {
    let slugs: String = row.get(3)?;
    let ids: String = row.get(4)?;
    Ok(MirrorConfig {
        host_id: HostId::new(row.get::<_, String>(0)?),
        root: row.get(1)?,
        all_tracks: row.get(2)?,
        vibe_slugs: serde_json::from_str(&slugs).unwrap_or_default(),
        vibe_ids: serde_json::from_str(&ids).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use overtone_model::Secret;

    use super::*;
    use crate::tracks::tests::scanned;

    fn pi() -> HostId {
        HostId::new("pi")
    }

    fn library() -> (Library, TrackId, TrackId) {
        let lib = Library::open_in_memory().expect("open");
        lib.companion_client()
            .upsert_companion_host(&pi(), "Pi", "http://pi", &Secret::new("t"))
            .expect("host");
        let mut a = scanned("/m/a.flac");
        a.audio_hash = Some("same".into());
        let mut b = scanned("/m/b.flac");
        b.audio_hash = Some("same".into());
        let (a, _) = lib.upsert_scanned(&a).expect("a");
        let (b, _) = lib.upsert_scanned(&b).expect("b");
        (lib, a, b)
    }

    #[test]
    fn config_and_links_roundtrip_and_unlinking_keeps_every_track() {
        let (lib, a, b) = library();
        let config = MirrorConfig {
            host_id: pi(),
            root: "/Mirror".into(),
            all_tracks: false,
            vibe_slugs: vec!["dubs".into(), "deep".into()],
            vibe_ids: BTreeMap::from([("dubs".to_owned(), RemoteVibeId(7))]),
        };
        lib.set_mirror_config(&config).expect("config");
        assert_eq!(lib.mirror_config(&pi()).expect("get"), Some(config.clone()));
        let stored: String = lib
            .conn
            .query_row("SELECT vibe_ids FROM mirror_hosts", [], |row| row.get(0))
            .expect("stored");
        assert_eq!(stored, r#"{"dubs":7}"#, "as older versions store it");
        lib.link_mirror_track(
            &pi(),
            a,
            RemoteTrackId(7),
            Some("same"),
            MirrorState::Linked,
        )
        .expect("link");
        assert_eq!(
            lib.mirror_link_for_track(a)
                .expect("link")
                .map(|(h, l)| (h, l.remote_track_id)),
            Some((pi(), RemoteTrackId(7)))
        );
        assert!(lib.mirror_link_for_track(b).expect("none").is_none());

        // A linked track is a candidate too: the plan checks if its link is live.
        assert_eq!(
            lib.mirror_candidates_with_hash(&pi(), "same").expect("c"),
            [(a, "a.flac".to_owned()), (b, "b.flac".to_owned())]
        );

        // Changing only the chosen Vibes leaves the rest of the choice alone.
        let ids = BTreeMap::from([("deep".to_owned(), RemoteVibeId(9))]);
        lib.set_mirror_vibes(&pi(), &["deep".to_owned()], &ids)
            .expect("vibes");
        let changed = lib.mirror_config(&pi()).expect("get").expect("config");
        assert_eq!(
            (changed.vibe_slugs, changed.vibe_ids),
            (vec!["deep".to_owned()], ids)
        );
        assert_eq!(
            (changed.root.as_str(), changed.all_tracks),
            ("/Mirror", false)
        );

        lib.remove_mirror_config(&pi()).expect("unlink");
        assert!(lib.mirror_config(&pi()).expect("get").is_none());
        assert!(lib.mirror_links(&pi()).expect("links").is_empty());
        assert!(lib.track(a).is_ok() && lib.track(b).is_ok(), "tracks stay");
    }

    #[test]
    fn only_tracks_this_server_could_have_moved_are_candidates() {
        let (lib, a, b) = library();
        lib.companion_client()
            .upsert_companion_host(
                &HostId::new("other"),
                "Other",
                "http://other",
                &Secret::new("t"),
            )
            .expect("host");
        let scan = |path: &str| {
            let mut track = scanned(path);
            track.audio_hash = Some("same".into());
            lib.upsert_scanned(&track).expect("track").0
        };
        let (placeholder, replaced, elsewhere, gone, missing) = (
            scan("/m/placeholder.flac"),
            scan("/m/replaced.flac"),
            scan("/m/elsewhere.flac"),
            scan("/m/gone.flac"),
            scan("/m/missing.flac"),
        );
        lib.companion_client()
            .upsert_companion_track(placeholder, &pi(), RemoteTrackId(1), Some("same"))
            .expect("placeholder");
        lib.link_mirror_track(
            &pi(),
            a,
            RemoteTrackId(10),
            Some("same"),
            MirrorState::Linked,
        )
        .expect("link");
        lib.link_mirror_track(
            &pi(),
            replaced,
            RemoteTrackId(11),
            Some("same"),
            MirrorState::Superseded,
        )
        .expect("link");
        lib.link_mirror_track(
            &HostId::new("other"),
            elsewhere,
            RemoteTrackId(12),
            Some("same"),
            MirrorState::Linked,
        )
        .expect("link");
        lib.link_mirror_track(
            &pi(),
            gone,
            RemoteTrackId(13),
            Some("same"),
            MirrorState::Gone,
        )
        .expect("link");
        lib.set_missing(&[missing], Some(1)).expect("missing");
        assert_eq!(
            lib.mirror_candidates_with_hash(&pi(), "same")
                .expect("c")
                .into_iter()
                .map(|(track, _)| track)
                .collect::<Vec<_>>(),
            [a, b, gone],
            "linked, unlinked and gone; not a placeholder, a replaced file, another server's, or a missing file"
        );
    }

    #[test]
    fn deleting_the_host_or_a_track_removes_links_and_never_a_track() {
        let (lib, a, b) = library();
        lib.link_mirror_track(&pi(), a, RemoteTrackId(1), None, MirrorState::Linked)
            .expect("link");
        lib.link_mirror_track(&pi(), b, RemoteTrackId(2), None, MirrorState::Linked)
            .expect("link");
        lib.companion_client()
            .delete_companion_host(&pi())
            .expect("delete host");
        assert!(lib.mirror_links(&pi()).expect("links").is_empty());
        assert!(lib.track(a).is_ok() && lib.track(b).is_ok());
    }

    #[test]
    fn a_server_track_has_one_live_link_and_a_replaced_one_keeps_the_old_file() {
        let (lib, a, b) = library();
        lib.link_mirror_track(&pi(), a, RemoteTrackId(1), Some("old"), MirrorState::Linked)
            .expect("link");
        assert!(
            lib.link_mirror_track(&pi(), b, RemoteTrackId(1), Some("new"), MirrorState::Linked)
                .is_err(),
            "two live links to one server track are refused"
        );
        lib.supersede_mirror_track(&pi(), a, b, RemoteTrackId(1), "new")
            .expect("supersede");
        let links = lib.mirror_links(&pi()).expect("links");
        assert_eq!(links.len(), 2);
        assert!(
            links
                .iter()
                .any(|l| l.track_id == a && l.state == MirrorState::Superseded)
        );
        assert!(
            links
                .iter()
                .any(|l| l.track_id == b && l.state == MirrorState::Linked)
        );
        assert!(
            lib.mirror_link_for_track(a).expect("q").is_none(),
            "superseded is not the live link"
        );
    }
}
