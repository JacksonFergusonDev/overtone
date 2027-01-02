//! Saved transitions and blocks.

use std::collections::HashMap;

use overtone_model::{
    Block, BlockId, BlockTrack, SaveTarget, SavedTransition, TrackId, TransitionId,
    TransitionSettings, block_name,
};
use rusqlite::{OptionalExtension, Row, params};

use crate::{Library, LibraryError, now_millis};

const TRANSITION_COLUMNS: &str =
    "id, track_a, track_b, settings, notes, practiced, created_at, updated_at";

fn transition_from_row(row: &Row<'_>) -> rusqlite::Result<Result<SavedTransition, LibraryError>> {
    let settings: String = row.get(3)?;
    let Ok(parsed) = serde_json::from_str::<Option<TransitionSettings>>(&settings) else {
        return Ok(Err(LibraryError::Corrupt {
            column: "transitions.settings",
            value: settings,
        }));
    };
    Ok(Ok(SavedTransition {
        id: TransitionId(row.get(0)?),
        track_a: TrackId(row.get(1)?),
        track_b: TrackId(row.get(2)?),
        settings: parsed,
        notes: row.get(4)?,
        practiced: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    }))
}

fn found(changed: usize, kind: &'static str, id: i64) -> Result<(), LibraryError> {
    if changed == 0 {
        return Err(LibraryError::NotFound { kind, id });
    }
    Ok(())
}

impl Library {
    /// Every saved transition, newest first.
    pub fn transitions(&self) -> Result<Vec<SavedTransition>, LibraryError> {
        self.conn
            .prepare(&format!(
                "SELECT {TRANSITION_COLUMNS} FROM transitions ORDER BY id DESC"
            ))?
            .query_map([], transition_from_row)?
            .map(|row| row?)
            .collect()
    }

    pub fn transition(&self, id: TransitionId) -> Result<SavedTransition, LibraryError> {
        self.conn
            .query_row(
                &format!("SELECT {TRANSITION_COLUMNS} FROM transitions WHERE id = ?1"),
                [id.0],
                transition_from_row,
            )
            .optional()?
            .ok_or(LibraryError::NotFound {
                kind: "transition",
                id: id.0,
            })?
    }

    /// Saves the setup for `track_a` into `track_b`. An update keeps the notes
    /// and whether it was practiced. [`SaveTarget::SamePlaces`] updates the one
    /// saved before for the same two places, or else the notes made without a
    /// setup.
    pub fn save_transition(
        &self,
        track_a: TrackId,
        track_b: TrackId,
        settings: &TransitionSettings,
        target: SaveTarget,
    ) -> Result<SavedTransition, LibraryError> {
        let json = serde_json::to_string(settings).map_err(|err| LibraryError::Corrupt {
            column: "transitions.settings",
            value: err.to_string(),
        })?;
        let tx = self.write_tx()?;
        for track in [track_a, track_b] {
            self.require_track(track)?;
        }
        let now = now_millis();
        let existing: Option<i64> = match target {
            SaveTarget::SamePlaces => tx
                .query_row(
                    "SELECT id FROM transitions WHERE track_a = ?1 AND track_b = ?2 \
                     AND (settings = 'null' OR (settings ->> '$.point_a.anchor_id' = ?3 \
                     AND settings ->> '$.point_b.anchor_id' = ?4)) \
                     ORDER BY settings = 'null', id DESC LIMIT 1",
                    params![
                        track_a.0,
                        track_b.0,
                        settings.point_a.anchor_id,
                        settings.point_b.anchor_id
                    ],
                    |row| row.get(0),
                )
                .optional()?,
            SaveTarget::Transition(id) => {
                let saved = self.transition(id)?;
                if (saved.track_a, saved.track_b) != (track_a, track_b) {
                    return Err(LibraryError::NotFound {
                        kind: "transition",
                        id: id.0,
                    });
                }
                Some(id.0)
            }
            SaveTarget::New => None,
        };
        let id = if let Some(id) = existing {
            tx.execute(
                "UPDATE transitions SET settings = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, json, now],
            )?;
            id
        } else {
            tx.execute(
                "INSERT INTO transitions (track_a, track_b, settings, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![track_a.0, track_b.0, json, now],
            )?;
            tx.last_insert_rowid()
        };
        tx.commit()?;
        self.transition(TransitionId(id))
    }

    /// Keeps notes on `track_a` into `track_b` before there is a Quick Double
    /// setup. Stored as a transition whose settings are JSON `null`.
    pub fn note_transition(
        &self,
        track_a: TrackId,
        track_b: TrackId,
        notes: &str,
        practiced: bool,
    ) -> Result<SavedTransition, LibraryError> {
        let tx = self.write_tx()?;
        for track in [track_a, track_b] {
            self.require_track(track)?;
        }
        let existing: Option<i64> = tx
            .query_row(
                "SELECT id FROM transitions \
                 WHERE track_a = ?1 AND track_b = ?2 AND settings = 'null'",
                params![track_a.0, track_b.0],
                |row| row.get(0),
            )
            .optional()?;
        let id = if let Some(id) = existing {
            id
        } else {
            tx.execute(
                "INSERT INTO transitions (track_a, track_b, settings, created_at, updated_at) \
                 VALUES (?1, ?2, 'null', ?3, ?3)",
                params![track_a.0, track_b.0, now_millis()],
            )?;
            tx.last_insert_rowid()
        };
        let saved = self.annotate_transition(TransitionId(id), notes, practiced)?;
        tx.commit()?;
        Ok(saved)
    }

    /// Changes the DJ's own notes on a transition.
    pub fn annotate_transition(
        &self,
        id: TransitionId,
        notes: &str,
        practiced: bool,
    ) -> Result<SavedTransition, LibraryError> {
        let changed = self.conn.execute(
            "UPDATE transitions SET notes = ?2, practiced = ?3, updated_at = ?4 WHERE id = ?1",
            params![id.0, notes.trim(), practiced, now_millis()],
        )?;
        found(changed, "transition", id.0)?;
        self.transition(id)
    }

    pub fn delete_transition(&self, id: TransitionId) -> Result<(), LibraryError> {
        let changed = self
            .conn
            .execute("DELETE FROM transitions WHERE id = ?1", [id.0])?;
        found(changed, "transition", id.0)
    }

    /// Every block with its tracks in order, sorted by name.
    pub fn blocks(&self) -> Result<Vec<Block>, LibraryError> {
        let tx = self.read_tx()?;
        let mut tracks: HashMap<i64, Vec<BlockTrack>> = HashMap::new();
        let mut stmt = tx.prepare(
            "SELECT block_id, track_id, transition_id FROM block_tracks \
             ORDER BY block_id, position",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            tracks.entry(row.get(0)?).or_default().push(BlockTrack {
                track_id: TrackId(row.get(1)?),
                transition_id: row.get::<_, Option<i64>>(2)?.map(TransitionId),
            });
        }
        let blocks = tx
            .prepare("SELECT id, name, notes, created_at, updated_at FROM blocks ORDER BY slug")?
            .query_map([], |row| {
                let id: i64 = row.get(0)?;
                Ok(Block {
                    id: BlockId(id),
                    name: row.get(1)?,
                    notes: row.get(2)?,
                    tracks: tracks.remove(&id).unwrap_or_default(),
                    created_at: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(blocks)
    }

    pub fn block(&self, id: BlockId) -> Result<Block, LibraryError> {
        self.blocks()?
            .into_iter()
            .find(|block| block.id == id)
            .ok_or(LibraryError::NotFound {
                kind: "block",
                id: id.0,
            })
    }

    /// Creates a block holding `tracks` in order.
    pub fn create_block(&self, name: &str, tracks: &[TrackId]) -> Result<Block, LibraryError> {
        let name = block_name(name)?;
        let tx = self.write_tx()?;
        self.require_free_name(&name.slug(), name.name(), None)?;
        let now = now_millis();
        tx.execute(
            "INSERT INTO blocks (name, slug, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![name.name(), name.slug(), now],
        )?;
        let id = BlockId(tx.last_insert_rowid());
        let tracks: Vec<BlockTrack> = tracks
            .iter()
            .map(|&track_id| BlockTrack {
                track_id,
                transition_id: None,
            })
            .collect();
        let block = self.set_block_tracks(id, &tracks)?;
        tx.commit()?;
        Ok(block)
    }

    pub fn rename_block(&self, id: BlockId, name: &str) -> Result<Block, LibraryError> {
        let name = block_name(name)?;
        let tx = self.write_tx()?;
        self.require_free_name(&name.slug(), name.name(), Some(id))?;
        let changed = tx.execute(
            "UPDATE blocks SET name = ?2, slug = ?3, updated_at = ?4 WHERE id = ?1",
            params![id.0, name.name(), name.slug(), now_millis()],
        )?;
        found(changed, "block", id.0)?;
        tx.commit()?;
        self.block(id)
    }

    pub fn set_block_notes(&self, id: BlockId, notes: &str) -> Result<Block, LibraryError> {
        let changed = self.conn.execute(
            "UPDATE blocks SET notes = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.0, notes.trim(), now_millis()],
        )?;
        found(changed, "block", id.0)?;
        self.block(id)
    }

    /// Replaces a block's tracks. A chosen transition is dropped when it
    /// doesn't lead from its track into the next one, as after a reorder.
    pub fn set_block_tracks(
        &self,
        id: BlockId,
        tracks: &[BlockTrack],
    ) -> Result<Block, LibraryError> {
        let tx = self.write_tx()?;
        let changed = tx.execute(
            "UPDATE blocks SET updated_at = ?2 WHERE id = ?1",
            params![id.0, now_millis()],
        )?;
        found(changed, "block", id.0)?;
        tx.execute("DELETE FROM block_tracks WHERE block_id = ?1", [id.0])?;
        for (position, entry) in tracks.iter().enumerate() {
            self.require_track(entry.track_id)?;
            let next = tracks.get(position + 1).map(|next| next.track_id.0);
            tx.execute(
                "INSERT INTO block_tracks (block_id, position, track_id, transition_id) \
                 VALUES (?1, ?2, ?3, (SELECT id FROM transitions \
                 WHERE id = ?4 AND track_a = ?3 AND track_b = ?5))",
                params![
                    id.0,
                    i64::try_from(position).unwrap_or(i64::MAX),
                    entry.track_id.0,
                    entry.transition_id.map(|t| t.0),
                    next
                ],
            )?;
        }
        tx.commit()?;
        self.block(id)
    }

    /// Deletes a block. Its tracks and their transitions stay.
    pub fn delete_block(&self, id: BlockId) -> Result<(), LibraryError> {
        let changed = self
            .conn
            .execute("DELETE FROM blocks WHERE id = ?1", [id.0])?;
        found(changed, "block", id.0)
    }

    fn require_track(&self, id: TrackId) -> Result<(), LibraryError> {
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?1)",
            [id.0],
            |row| row.get(0),
        )?;
        found(usize::from(exists), "track", id.0)
    }

    fn require_free_name(
        &self,
        slug: &str,
        name: &str,
        except: Option<BlockId>,
    ) -> Result<(), LibraryError> {
        let taken: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM blocks WHERE slug = ?1 AND id IS NOT ?2)",
            params![slug, except.map(|id| id.0)],
            |row| row.get(0),
        )?;
        if taken {
            return Err(LibraryError::BlockExists(name.to_owned()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use overtone_model::{DeckSide, DoubleStretchMode, DoubleTransitionConfig, MixPoint};

    use super::*;
    use crate::ScannedTrack;

    fn library(tracks: usize) -> (Library, Vec<TrackId>) {
        let library = Library::open_in_memory().expect("open");
        let ids = (0..tracks)
            .map(|n| {
                library
                    .upsert_scanned(&ScannedTrack {
                        path: format!("/m/{n}.flac"),
                        ..ScannedTrack::default()
                    })
                    .expect("track")
                    .0
            })
            .collect();
        (library, ids)
    }

    fn settings(a: &str, b: &str) -> TransitionSettings {
        let point = |id: &str| MixPoint {
            anchor_id: id.to_owned(),
            label: id.to_owned(),
            position_sec: 61.5,
        };
        TransitionSettings {
            point_a: point(a),
            point_b: point(b),
            transition: DoubleTransitionConfig::default(),
            bass_owner: DeckSide::B,
            stretch_mode: DoubleStretchMode::Repitch,
            bar_offset_b: -4,
            nudge_ms: 2.5,
            post_drop_bars: 48,
        }
    }

    fn order(block: &Block) -> Vec<TrackId> {
        block.tracks.iter().map(|t| t.track_id).collect()
    }

    #[test]
    fn saving_the_same_drops_again_updates_the_transition() {
        let (library, ids) = library(2);
        let first = library
            .save_transition(
                ids[0],
                ids[1],
                &settings("drop-1", "drop-1"),
                SaveTarget::SamePlaces,
            )
            .expect("save");
        assert_eq!(first.settings, Some(settings("drop-1", "drop-1")));
        library
            .annotate_transition(first.id, " swap bass late ", true)
            .expect("notes");

        let mut changed = settings("drop-1", "drop-1");
        changed.bar_offset_b = 8;
        let again = library
            .save_transition(ids[0], ids[1], &changed, SaveTarget::SamePlaces)
            .expect("again");
        assert_eq!(again.id, first.id);
        assert_eq!(again.settings, Some(changed));
        assert_eq!(again.notes, "swap bass late");
        assert!(again.practiced);

        let other = library
            .save_transition(
                ids[0],
                ids[1],
                &settings("drop-2", "drop-1"),
                SaveTarget::SamePlaces,
            )
            .expect("other drop");
        let back = library
            .save_transition(
                ids[1],
                ids[0],
                &settings("drop-1", "drop-1"),
                SaveTarget::SamePlaces,
            )
            .expect("other way round");
        let all: Vec<_> = library
            .transitions()
            .expect("all")
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(all, [back.id, other.id, first.id]);
    }

    #[test]
    fn an_edited_transition_moves_its_places_and_save_as_new_adds_one() {
        let (library, ids) = library(2);
        let first = library
            .save_transition(
                ids[0],
                ids[1],
                &settings("drop-1", "drop-1"),
                SaveTarget::SamePlaces,
            )
            .expect("save");
        library
            .annotate_transition(first.id, "late swap", false)
            .expect("notes");

        let moved = library
            .save_transition(
                ids[0],
                ids[1],
                &settings("at:61234", "drop-1"),
                SaveTarget::Transition(first.id),
            )
            .expect("update");
        assert_eq!((moved.id, moved.notes.as_str()), (first.id, "late swap"));
        // The free point reads back as it was saved.
        assert_eq!(
            library.transitions().expect("all")[0].settings,
            Some(settings("at:61234", "drop-1"))
        );

        let second = library
            .save_transition(
                ids[0],
                ids[1],
                &settings("at:61234", "drop-1"),
                SaveTarget::New,
            )
            .expect("new");
        assert_ne!(second.id, first.id);
        assert_eq!(second.notes, "");
        assert_eq!(library.transitions().expect("all").len(), 2);

        let other_pair = library.save_transition(
            ids[1],
            ids[0],
            &settings("drop-1", "drop-1"),
            SaveTarget::Transition(first.id),
        );
        assert!(other_pair.is_err());
    }

    #[test]
    fn notes_come_before_a_setup_and_stay_with_it() {
        let (library, ids) = library(2);
        let noted = library
            .note_transition(ids[0], ids[1], " long blend ", false)
            .expect("note");
        assert_eq!((noted.settings, noted.notes.as_str()), (None, "long blend"));
        let practiced = library
            .note_transition(ids[0], ids[1], "long blend", true)
            .expect("again");
        assert_eq!(practiced.id, noted.id);

        let saved = library
            .save_transition(
                ids[0],
                ids[1],
                &settings("drop-1", "drop-1"),
                SaveTarget::SamePlaces,
            )
            .expect("save");
        assert_eq!(saved.id, noted.id);
        assert_eq!(
            (saved.notes.as_str(), saved.practiced),
            ("long blend", true)
        );
        let other = library
            .save_transition(
                ids[0],
                ids[1],
                &settings("drop-2", "drop-1"),
                SaveTarget::SamePlaces,
            )
            .expect("other drop");
        assert_ne!(other.id, noted.id, "the notes belong to the first setup");
        assert!(
            library
                .note_transition(ids[0], TrackId(99), "", true)
                .is_err()
        );
    }

    #[test]
    fn blocks_keep_order_repeats_and_only_fitting_transitions() {
        let (library, ids) = library(3);
        let block = library
            .create_block("Peak time", &[ids[2], ids[0], ids[2]])
            .expect("create");
        assert_eq!(order(&block), [ids[2], ids[0], ids[2]]);

        let saved = library
            .save_transition(
                ids[2],
                ids[0],
                &settings("drop-1", "drop-1"),
                SaveTarget::SamePlaces,
            )
            .expect("save");
        let with = |track_id| BlockTrack {
            track_id,
            transition_id: Some(saved.id),
        };
        let block = library
            .set_block_tracks(block.id, &[with(ids[2]), with(ids[0]), with(ids[1])])
            .expect("set");
        let chosen: Vec<_> = block.tracks.iter().map(|t| t.transition_id).collect();
        assert_eq!(chosen, [Some(saved.id), None, None]);

        // Another track in between: the transition no longer fits.
        let moved = library
            .set_block_tracks(block.id, &[with(ids[2]), with(ids[1]), with(ids[0])])
            .expect("move");
        assert!(moved.tracks.iter().all(|t| t.transition_id.is_none()));
    }

    #[test]
    fn names_are_unique_whatever_their_case() {
        let (library, _) = library(0);
        let peak = library.create_block("Peak", &[]).expect("peak");
        let late = library.create_block("Late", &[]).expect("late");
        assert!(matches!(
            library.create_block(" PEAK ", &[]),
            Err(LibraryError::BlockExists(_))
        ));
        assert!(matches!(
            library.rename_block(late.id, "peak"),
            Err(LibraryError::BlockExists(_))
        ));
        assert!(matches!(
            library.create_block("a/b", &[]),
            Err(LibraryError::InvalidBlockName(_))
        ));
        let renamed = library.rename_block(peak.id, "PEAK").expect("own name");
        assert_eq!(renamed.name, "PEAK");
        let names: Vec<_> = library
            .blocks()
            .expect("blocks")
            .into_iter()
            .map(|b| b.name)
            .collect();
        assert_eq!(names, ["Late", "PEAK"]);
    }

    #[test]
    fn a_failed_edit_changes_nothing() {
        let (library, ids) = library(1);
        let block = library.create_block("Peak", &ids).expect("create");
        let unknown = BlockTrack {
            track_id: TrackId(99),
            transition_id: None,
        };
        assert!(library.set_block_tracks(block.id, &[unknown]).is_err());
        assert_eq!(order(&library.block(block.id).expect("block")), ids);
        assert!(library.create_block("Late", &[TrackId(99)]).is_err());
        assert_eq!(library.blocks().expect("blocks").len(), 1);
        assert!(library.set_block_notes(BlockId(99), "x").is_err());
    }

    #[test]
    fn forgetting_a_track_closes_the_gap() {
        let (library, ids) = library(3);
        let block = library.create_block("Peak", &ids).expect("create");
        let saved = library
            .save_transition(
                ids[0],
                ids[1],
                &settings("drop-1", "drop-1"),
                SaveTarget::SamePlaces,
            )
            .expect("save");
        library
            .set_block_tracks(
                block.id,
                &ids.iter()
                    .map(|&track_id| BlockTrack {
                        track_id,
                        transition_id: Some(saved.id),
                    })
                    .collect::<Vec<_>>(),
            )
            .expect("choose");
        library.forget_track(ids[1]).expect("forget");
        let block = library.block(block.id).expect("block");
        assert_eq!(order(&block), [ids[0], ids[2]]);
        assert_eq!(block.tracks[0].transition_id, None);
        assert!(library.transitions().expect("transitions").is_empty());

        library.delete_block(block.id).expect("delete");
        assert!(library.blocks().expect("blocks").is_empty());
        assert!(library.delete_block(block.id).is_err());
    }
}
