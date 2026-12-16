//! Persistence for mirror mode: which server a Mac mirrors, where the files
//! go, and which local track is which server track.

use overtone_model::{TrackId, UnixMillis};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{Library, LibraryError, now_millis};

/// What a Mac mirrors from one server, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MirrorConfig {
    pub host_id: String,
    /// Folder the downloaded files go into.
    pub root: String,
    /// Mirror every track, not just the chosen Vibes.
    pub all_tracks: bool,
    /// Slugs of the Vibes to mirror when `all_tracks` is off.
    pub vibe_slugs: Vec<String>,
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
    pub remote_track_id: i64,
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
            "INSERT INTO mirror_hosts (host_id, root, all_tracks, vibe_slugs) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (host_id) DO UPDATE SET root = excluded.root, \
             all_tracks = excluded.all_tracks, vibe_slugs = excluded.vibe_slugs",
            params![
                config.host_id,
                config.root,
                config.all_tracks,
                serde_json::to_string(&config.vibe_slugs).unwrap_or_else(|_| "[]".to_owned()),
            ],
        )?;
        Ok(())
    }

    pub fn mirror_config(&self, host_id: &str) -> Result<Option<MirrorConfig>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT host_id, root, all_tracks, vibe_slugs FROM mirror_hosts WHERE host_id = ?1",
                [host_id],
                decode_config,
            )
            .optional()?)
    }

    /// Every server this Mac mirrors.
    pub fn mirror_configs(&self) -> Result<Vec<MirrorConfig>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT host_id, root, all_tracks, vibe_slugs FROM mirror_hosts")?;
        let rows = stmt.query_map([], decode_config)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Stops mirroring `host_id`. Links go with it; no track or file does.
    pub fn remove_mirror_config(&self, host_id: &str) -> Result<(), LibraryError> {
        self.conn
            .execute("DELETE FROM mirror_hosts WHERE host_id = ?1", [host_id])?;
        self.conn
            .execute("DELETE FROM mirror_tracks WHERE host_id = ?1", [host_id])?;
        Ok(())
    }

    /// Every link for `host_id`.
    pub fn mirror_links(&self, host_id: &str) -> Result<Vec<MirrorLink>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT track_id, remote_track_id, remote_audio_hash, state, linked_at \
             FROM mirror_tracks WHERE host_id = ?1 ORDER BY linked_at, track_id",
        )?;
        let rows = stmt.query_map([host_id], |row| {
            Ok(MirrorLink {
                track_id: TrackId(row.get(0)?),
                remote_track_id: row.get(1)?,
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
    ) -> Result<Option<(String, MirrorLink)>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT host_id, remote_track_id, remote_audio_hash, state, linked_at \
                 FROM mirror_tracks WHERE track_id = ?1 AND state <> 'superseded'",
                [track.0],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        MirrorLink {
                            track_id: track,
                            remote_track_id: row.get(1)?,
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
        host_id: &str,
        track: TrackId,
        remote_track_id: i64,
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
                host_id,
                remote_track_id,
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
        host_id: &str,
        old: TrackId,
        new: TrackId,
        remote_track_id: i64,
        remote_audio_hash: &str,
    ) -> Result<(), LibraryError> {
        let tx = self.conn.unchecked_transaction()?;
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
                host_id,
                remote_track_id,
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
    /// server track: files on this computer that are present, and not already
    /// a mirror link or a phone-style placeholder.
    pub fn mirror_candidates_with_hash(&self, hash: &str) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id FROM tracks t WHERE t.audio_hash = ?1 AND t.missing_since IS NULL \
             AND NOT EXISTS (SELECT 1 FROM companion_tracks c WHERE c.track_id = t.id) \
             AND NOT EXISTS (SELECT 1 FROM mirror_tracks m WHERE m.track_id = t.id) \
             ORDER BY t.id",
        )?;
        let rows = stmt.query_map([hash], |row| Ok(TrackId(row.get(0)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

fn decode_config(row: &rusqlite::Row<'_>) -> rusqlite::Result<MirrorConfig> {
    let slugs: String = row.get(3)?;
    Ok(MirrorConfig {
        host_id: row.get(0)?,
        root: row.get(1)?,
        all_tracks: row.get(2)?,
        vibe_slugs: serde_json::from_str(&slugs).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracks::tests::scanned;

    fn library() -> (Library, TrackId, TrackId) {
        let mut lib = Library::open_in_memory().expect("open");
        lib.upsert_companion_host("pi", "Pi", "http://pi", "t")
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
            host_id: "pi".into(),
            root: "/Mirror".into(),
            all_tracks: false,
            vibe_slugs: vec!["dubs".into(), "deep".into()],
        };
        lib.set_mirror_config(&config).expect("config");
        assert_eq!(lib.mirror_config("pi").expect("get"), Some(config.clone()));
        lib.link_mirror_track("pi", a, 7, Some("same"), MirrorState::Linked)
            .expect("link");
        assert_eq!(
            lib.mirror_link_for_track(a)
                .expect("link")
                .map(|(h, l)| (h, l.remote_track_id)),
            Some(("pi".to_owned(), 7))
        );
        assert!(lib.mirror_link_for_track(b).expect("none").is_none());

        // Only a track that is not already linked can be matched.
        assert_eq!(lib.mirror_candidates_with_hash("same").expect("c"), [b]);

        lib.remove_mirror_config("pi").expect("unlink");
        assert!(lib.mirror_config("pi").expect("get").is_none());
        assert!(lib.mirror_links("pi").expect("links").is_empty());
        assert!(lib.track(a).is_ok() && lib.track(b).is_ok(), "tracks stay");
    }

    #[test]
    fn deleting_the_host_or_a_track_removes_links_and_never_a_track() {
        let (lib, a, b) = library();
        lib.link_mirror_track("pi", a, 1, None, MirrorState::Linked)
            .expect("link");
        lib.link_mirror_track("pi", b, 2, None, MirrorState::Linked)
            .expect("link");
        lib.delete_companion_host("pi").expect("delete host");
        assert!(lib.mirror_links("pi").expect("links").is_empty());
        assert!(lib.track(a).is_ok() && lib.track(b).is_ok());
    }

    #[test]
    fn a_server_track_has_one_live_link_and_a_replaced_one_keeps_the_old_file() {
        let (lib, a, b) = library();
        lib.link_mirror_track("pi", a, 1, Some("old"), MirrorState::Linked)
            .expect("link");
        assert!(
            lib.link_mirror_track("pi", b, 1, Some("new"), MirrorState::Linked)
                .is_err(),
            "two live links to one server track are refused"
        );
        lib.supersede_mirror_track("pi", a, b, 1, "new")
            .expect("supersede");
        let links = lib.mirror_links("pi").expect("links");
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
