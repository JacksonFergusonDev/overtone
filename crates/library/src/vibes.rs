use overtone_model::{TrackId, Vibe, VibeId, VibePath};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{Library, LibraryError, now_millis};

/// Borrowed repository view for Vibes and track-vibe memberships.
#[derive(Clone, Copy)]
pub struct VibesRepo<'a> {
    library: &'a Library,
}

impl<'a> VibesRepo<'a> {
    pub(crate) fn new(library: &'a Library) -> Self {
        Self { library }
    }

    /// Creates a vibe and any enclosing vibes that don't exist yet. Returns
    /// the existing vibe unchanged if one with the same slug exists.
    pub fn create_vibe(&self, path: &VibePath) -> Result<Vibe, LibraryError> {
        let tx = self.library.write_tx()?;
        let id = ensure_vibe(&tx, path, now_millis())?;
        tx.commit()?;
        self.vibe(id)
    }

    pub fn vibe(&self, id: VibeId) -> Result<Vibe, LibraryError> {
        self.library
            .conn
            .query_row(
                "SELECT v.id, v.path, v.created_at, \
                 (SELECT COUNT(*) FROM track_vibes tv WHERE tv.vibe_id = v.id) \
                 FROM vibes v WHERE v.id = ?1",
                [id.0],
                vibe_from_row,
            )
            .optional()?
            .ok_or(LibraryError::NotFound {
                kind: "vibe",
                id: id.0,
            })?
    }

    /// Finds a vibe by path, ignoring case and whitespace differences.
    pub fn vibe_by_path(&self, path: &VibePath) -> Result<Option<Vibe>, LibraryError> {
        let id: Option<i64> = self
            .library
            .conn
            .query_row(
                "SELECT id FROM vibes WHERE slug = ?1",
                [path.slug()],
                |row| row.get(0),
            )
            .optional()?;
        id.map(|id| self.vibe(VibeId(id))).transpose()
    }

    /// All vibes ordered so parents come before their children.
    pub fn vibes(&self) -> Result<Vec<Vibe>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT v.id, v.path, v.created_at, COUNT(tv.track_id) FROM vibes v \
             LEFT JOIN track_vibes tv ON tv.vibe_id = v.id GROUP BY v.id ORDER BY v.slug",
        )?;
        let vibes = stmt
            .query_map([], vibe_from_row)?
            .map(|row| row?)
            .collect::<Result<Vec<_>, LibraryError>>()?;
        Ok(vibes)
    }

    /// Renames a vibe, moving its nested vibes with it. Enclosing vibes of
    /// the new path are created if needed.
    pub fn rename_vibe(&self, id: VibeId, new_path: &VibePath) -> Result<Vibe, LibraryError> {
        let tx = self.library.write_tx()?;
        let old = self.vibe(id)?;
        if old.path.is_ancestor_of(new_path) {
            return Err(LibraryError::VibeExists(format!(
                "{new_path} (can't move a vibe inside itself)"
            )));
        }
        let new_path = &spelled_like_parents(&tx, new_path)?;
        let clash: Option<i64> = tx
            .query_row(
                "SELECT id FROM vibes WHERE slug = ?1 AND id != ?2",
                params![new_path.slug(), id.0],
                |row| row.get(0),
            )
            .optional()?;
        if clash.is_some() {
            return Err(LibraryError::VibeExists(new_path.to_string()));
        }

        let descendants = descendants_in(&tx, &old.path)?;
        if old.path != *new_path {
            self.library.backup_before_bulk_edit()?;
        }
        let old_depth = old.path.depth();
        let mut renamed = vec![(id, new_path.clone())];
        for (child_id, child_path) in descendants {
            let mut segments = new_path.segments().to_vec();
            segments.extend_from_slice(&child_path.segments()[old_depth..]);
            renamed.push((child_id, VibePath::parse(&segments.join("/"))?));
        }
        // Move every row to a temporary slug first (`#` never appears in a
        // real slug) so the unique index can't
        // trip on intermediate states, then write the final values.
        for (vibe_id, _) in &renamed {
            tx.execute(
                "UPDATE vibes SET slug = '#renaming/' || id WHERE id = ?1",
                [vibe_id.0],
            )?;
        }
        for (vibe_id, path) in &renamed {
            let clash: Option<i64> = tx
                .query_row(
                    "SELECT id FROM vibes WHERE slug = ?1",
                    [path.slug()],
                    |row| row.get(0),
                )
                .optional()?;
            if clash.is_some() {
                return Err(LibraryError::VibeExists(path.to_string()));
            }
            tx.execute(
                "UPDATE vibes SET path = ?2, slug = ?3 WHERE id = ?1",
                params![vibe_id.0, path.to_string(), path.slug()],
            )?;
        }
        let now = now_millis();
        for ancestor in new_path.ancestors() {
            ensure_vibe(&tx, &ancestor, now)?;
        }
        tx.commit()?;
        self.vibe(id)
    }

    /// Moves the subtree under an existing parent, or to the top level.
    pub fn move_vibe(&self, id: VibeId, parent_id: Option<VibeId>) -> Result<Vibe, LibraryError> {
        self.library.transaction(|library| {
            let vibe = library.vibe(id)?;
            let name = vibe.path.segments().last().expect("vibe path has a name");
            let destination = match parent_id {
                Some(parent_id) => library.vibe(parent_id)?.path.join(name)?,
                None => VibePath::parse(name)?,
            };
            if destination == vibe.path {
                return Ok(vibe);
            }
            library.rename_vibe(id, &destination)
        })
    }

    /// Deletes a vibe and every vibe nested inside it. Tracks are untouched.
    pub fn delete_vibe(&self, id: VibeId) -> Result<(), LibraryError> {
        let tx = self.library.write_tx()?;
        let vibe = self.vibe(id)?;
        self.library.backup_before_bulk_edit()?;
        for (child, _) in descendants_in(&tx, &vibe.path)? {
            tx.execute("DELETE FROM vibes WHERE id = ?1", [child.0])?;
        }
        tx.execute("DELETE FROM vibes WHERE id = ?1", [id.0])?;
        tx.commit()?;
        Ok(())
    }

    /// Adds tracks to a vibe. Tracks already in it are left as they are.
    pub fn assign_vibe(&self, tracks: &[TrackId], vibe: VibeId) -> Result<(), LibraryError> {
        self.change_memberships(tracks, vibe, true, true)
    }

    /// Removes tracks from a vibe.
    pub fn unassign_vibe(&self, tracks: &[TrackId], vibe: VibeId) -> Result<(), LibraryError> {
        self.change_memberships(tracks, vibe, false, true)
    }

    /// Import saves one snapshot for the complete batch before changing any rows.
    pub fn assign_vibe_in_import(
        &self,
        tracks: &[TrackId],
        vibe: VibeId,
    ) -> Result<(), LibraryError> {
        self.change_memberships(tracks, vibe, true, false)
    }

    fn change_memberships(
        self,
        tracks: &[TrackId],
        vibe: VibeId,
        add: bool,
        backup: bool,
    ) -> Result<(), LibraryError> {
        const BULK_TRACKS: usize = 10;
        let tx = self.library.write_tx()?;
        if add {
            self.vibe(vibe)?;
        }
        let snapshot = if backup && tracks.len() >= BULK_TRACKS {
            self.library.backup_before_bulk_edit()?
        } else {
            None
        };
        let mut changed = 0;
        if add {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO track_vibes (track_id, vibe_id, added_at) VALUES (?1, ?2, ?3)",
            )?;
            let now = now_millis();
            for track in tracks {
                changed += stmt.execute(params![track.0, vibe.0, now]).map_err(|err| {
                    if is_foreign_key_error(&err) {
                        LibraryError::NotFound {
                            kind: "track",
                            id: track.0,
                        }
                    } else {
                        err.into()
                    }
                })?;
            }
        } else {
            let mut stmt =
                tx.prepare("DELETE FROM track_vibes WHERE track_id = ?1 AND vibe_id = ?2")?;
            for track in tracks {
                changed += stmt.execute(params![track.0, vibe.0])?;
            }
        }
        if changed == 0
            && let Some(backup) = snapshot
        {
            self.library.discard_unchanged_bulk_backup(&backup);
        }
        tx.commit()?;
        Ok(())
    }

    /// Tracks assigned directly to `vibe`, ordered by path.
    pub fn tracks_in_vibe(&self, vibe: VibeId) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT t.id FROM track_vibes tv JOIN tracks t ON t.id = tv.track_id \
             WHERE tv.vibe_id = ?1 ORDER BY t.path",
        )?;
        let ids = stmt
            .query_map([vibe.0], |row| Ok(TrackId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Unique tracks assigned anywhere in the vibe's subtree, ordered by path.
    pub fn tracks_in_vibe_branch(&self, vibe: VibeId) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT DISTINCT t.id FROM vibes AS root
             JOIN vibes AS branch ON branch.id = root.id
                OR substr(branch.slug, 1, length(root.slug) + 1) = root.slug || '/'
             JOIN track_vibes tv ON tv.vibe_id = branch.id
             JOIN tracks t ON t.id = tv.track_id
             WHERE root.id = ?1 ORDER BY t.path",
        )?;
        let ids = stmt
            .query_map([vibe.0], |row| Ok(TrackId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Pairs of unrelated vibes where a Comment "contains" rule for the first
    /// hashtag would also match the second, such as `#dub` and `#dubtechno`.
    pub fn hashtag_prefix_collisions(&self) -> Result<Vec<(VibePath, VibePath)>, LibraryError> {
        let vibes = self.vibes()?;
        let mut collisions = Vec::new();
        for short in &vibes {
            let short_slug = short.path.slug();
            for long in &vibes {
                let long_slug = long.path.slug();
                if long_slug.len() > short_slug.len()
                    && long_slug.starts_with(&short_slug)
                    && !short.path.is_ancestor_of(&long.path)
                {
                    collisions.push((short.path.clone(), long.path.clone()));
                }
            }
        }
        Ok(collisions)
    }
}

impl Library {
    /// Returns a borrowed repository view for Vibe persistence.
    pub fn vibes_repo(&self) -> VibesRepo<'_> {
        VibesRepo::new(self)
    }

    /// Creates a vibe and any enclosing vibes that don't exist yet. Returns
    /// the existing vibe unchanged if one with the same slug exists.
    pub fn create_vibe(&self, path: &VibePath) -> Result<Vibe, LibraryError> {
        self.vibes_repo().create_vibe(path)
    }

    pub fn vibe(&self, id: VibeId) -> Result<Vibe, LibraryError> {
        self.vibes_repo().vibe(id)
    }

    /// Finds a vibe by path, ignoring case and whitespace differences.
    pub fn vibe_by_path(&self, path: &VibePath) -> Result<Option<Vibe>, LibraryError> {
        self.vibes_repo().vibe_by_path(path)
    }

    /// All vibes ordered so parents come before their children.
    pub fn vibes(&self) -> Result<Vec<Vibe>, LibraryError> {
        self.vibes_repo().vibes()
    }

    /// Renames a vibe, moving its nested vibes with it. Enclosing vibes of
    /// the new path are created if needed.
    pub fn rename_vibe(&self, id: VibeId, new_path: &VibePath) -> Result<Vibe, LibraryError> {
        self.vibes_repo().rename_vibe(id, new_path)
    }

    /// Moves the subtree under an existing parent, or to the top level.
    pub fn move_vibe(&self, id: VibeId, parent_id: Option<VibeId>) -> Result<Vibe, LibraryError> {
        self.vibes_repo().move_vibe(id, parent_id)
    }

    /// Deletes a vibe and every vibe nested inside it. Tracks are untouched.
    pub fn delete_vibe(&self, id: VibeId) -> Result<(), LibraryError> {
        self.vibes_repo().delete_vibe(id)
    }

    /// Adds tracks to a vibe. Tracks already in it are left as they are.
    pub fn assign_vibe(&self, tracks: &[TrackId], vibe: VibeId) -> Result<(), LibraryError> {
        self.vibes_repo().assign_vibe(tracks, vibe)
    }

    /// Removes tracks from a vibe.
    pub fn unassign_vibe(&self, tracks: &[TrackId], vibe: VibeId) -> Result<(), LibraryError> {
        self.vibes_repo().unassign_vibe(tracks, vibe)
    }

    /// Import saves one snapshot for the complete batch before changing any rows.
    pub fn assign_vibe_in_import(
        &self,
        tracks: &[TrackId],
        vibe: VibeId,
    ) -> Result<(), LibraryError> {
        self.vibes_repo().assign_vibe_in_import(tracks, vibe)
    }

    pub(crate) fn vibe_ids_for(&self, track: TrackId) -> Result<Vec<VibeId>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT vibe_id FROM track_vibes WHERE track_id = ?1 ORDER BY vibe_id")?;
        let ids = stmt
            .query_map([track.0], |row| Ok(VibeId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Tracks assigned directly to `vibe`, ordered by path.
    pub fn tracks_in_vibe(&self, vibe: VibeId) -> Result<Vec<TrackId>, LibraryError> {
        self.vibes_repo().tracks_in_vibe(vibe)
    }

    /// Unique tracks assigned anywhere in the vibe's subtree, ordered by path.
    pub fn tracks_in_vibe_branch(&self, vibe: VibeId) -> Result<Vec<TrackId>, LibraryError> {
        self.vibes_repo().tracks_in_vibe_branch(vibe)
    }

    /// Pairs of unrelated vibes where a Comment "contains" rule for the first
    /// hashtag would also match the second, such as `#dub` and `#dubtechno`.
    pub fn hashtag_prefix_collisions(&self) -> Result<Vec<(VibePath, VibePath)>, LibraryError> {
        self.vibes_repo().hashtag_prefix_collisions()
    }
}

/// `path` with each enclosing vibe that exists spelled as it is stored, so
/// `Dubs/Deep` below an existing `dubs` becomes `dubs/Deep`. Exports group
/// vibes by these names.
fn spelled_like_parents(tx: &Connection, path: &VibePath) -> Result<VibePath, LibraryError> {
    let mut segments = path.segments().to_vec();
    let mut stored = tx.prepare("SELECT path FROM vibes WHERE slug = ?1")?;
    for (segment, ancestor) in segments.iter_mut().zip(path.ancestors()) {
        let found = stored
            .query_row([ancestor.slug()], |row| row.get::<_, String>(0))
            .optional()?;
        if let Some(found) = found {
            parse_stored(found)?.name().clone_into(segment);
        }
    }
    Ok(VibePath::parse(&segments.join("/"))?)
}

fn ensure_vibe(tx: &Connection, path: &VibePath, now: i64) -> Result<VibeId, LibraryError> {
    let path = &spelled_like_parents(tx, path)?;
    for ancestor in path.ancestors() {
        insert_if_missing(tx, &ancestor, now)?;
    }
    insert_if_missing(tx, path, now)
}

fn insert_if_missing(tx: &Connection, path: &VibePath, now: i64) -> Result<VibeId, LibraryError> {
    let slug = path.slug();
    if let Some(id) = tx
        .query_row("SELECT id FROM vibes WHERE slug = ?1", [&slug], |row| {
            row.get::<_, i64>(0)
        })
        .optional()?
    {
        return Ok(VibeId(id));
    }
    // The id is one past the highest ever used, not one past the highest now,
    // so a deleted Vibe's id never comes back (see migration 0020).
    tx.execute(
        "INSERT INTO vibes (id, path, slug, created_at) VALUES \
         ((SELECT high + 1 FROM vibe_id_high_water WHERE id = 1), ?1, ?2, ?3)",
        params![path.to_string(), slug, now],
    )?;
    Ok(VibeId(tx.last_insert_rowid()))
}

fn descendants_in(
    tx: &Connection,
    parent: &VibePath,
) -> Result<Vec<(VibeId, VibePath)>, LibraryError> {
    let prefix = format!("{}/", parent.slug());
    let mut stmt = tx.prepare(
        "SELECT id, path FROM vibes WHERE substr(slug, 1, length(?1)) = ?1 ORDER BY slug",
    )?;
    let rows = stmt
        .query_map([&prefix], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(id, path)| Ok((VibeId(id), parse_stored(path)?)))
        .collect()
}

fn parse_stored(path: String) -> Result<VibePath, LibraryError> {
    VibePath::parse(&path).map_err(|_| LibraryError::Corrupt {
        column: "vibes.path",
        value: path,
    })
}

fn vibe_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<Vibe, LibraryError>> {
    let path: String = row.get(1)?;
    let id = VibeId(row.get(0)?);
    let created_at = row.get(2)?;
    let track_count = row.get(3)?;
    Ok(parse_stored(path).map(|path| Vibe {
        id,
        path,
        created_at,
        track_count,
    }))
}

fn is_foreign_key_error(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _)
            if e.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracks::tests::scanned;

    fn path(input: &str) -> VibePath {
        input.parse().expect("vibe path")
    }

    #[test]
    fn creating_a_nested_vibe_creates_its_parents() {
        let lib = Library::open_in_memory().expect("open");
        let deep = lib.create_vibe(&path("Dubs/Deep/Late")).expect("create");
        assert_eq!(deep.path, path("Dubs/Deep/Late"));
        let names: Vec<String> = lib
            .vibes()
            .expect("list")
            .iter()
            .map(|v| v.path.to_string())
            .collect();
        assert_eq!(names, ["Dubs", "Dubs/Deep", "Dubs/Deep/Late"]);
    }

    #[test]
    fn same_slug_returns_existing_vibe() {
        let lib = Library::open_in_memory().expect("open");
        let a = lib.create_vibe(&path("Deep House")).expect("a");
        let b = lib.create_vibe(&path("deep   house")).expect("b");
        assert_eq!(a.id, b.id);
        assert_eq!(b.path.to_string(), "Deep House");
        assert_eq!(
            lib.vibe_by_path(&path("DEEP HOUSE"))
                .expect("find")
                .map(|v| v.id),
            Some(a.id)
        );
    }

    #[test]
    fn assigns_and_counts_overlapping_vibes() {
        let lib = Library::open_in_memory().expect("open");
        let (t1, _) = lib.upsert_scanned(&scanned("/m/1.flac")).expect("t1");
        let (t2, _) = lib.upsert_scanned(&scanned("/m/2.flac")).expect("t2");
        let warmup = lib.create_vibe(&path("Warmup")).expect("warmup");
        let dubs = lib.create_vibe(&path("Dubs")).expect("dubs");
        lib.assign_vibe(&[t1, t2], warmup.id).expect("assign");
        lib.assign_vibe(&[t1], dubs.id).expect("assign");
        lib.assign_vibe(&[t1], dubs.id)
            .expect("assign twice is fine");

        assert_eq!(lib.vibe(warmup.id).expect("load").track_count, 2);
        assert_eq!(lib.track(t1).expect("t1").vibes, vec![warmup.id, dubs.id]);
        assert_eq!(
            lib.tracks_in_vibe(warmup.id).expect("members"),
            vec![t1, t2]
        );

        lib.unassign_vibe(&[t1], warmup.id).expect("unassign");
        assert_eq!(lib.tracks_in_vibe(warmup.id).expect("members"), vec![t2]);
        assert!(matches!(
            lib.assign_vibe(&[TrackId(999)], dubs.id),
            Err(LibraryError::NotFound { kind: "track", .. })
        ));
    }

    #[test]
    fn rename_moves_nested_vibes_and_keeps_tracks() {
        let lib = Library::open_in_memory().expect("open");
        let (track, _) = lib.upsert_scanned(&scanned("/m/1.flac")).expect("track");
        let dubs = lib.create_vibe(&path("Dubs")).expect("dubs");
        let deep = lib.create_vibe(&path("Dubs/Deep")).expect("deep");
        lib.assign_vibe(&[track], deep.id).expect("assign");

        lib.rename_vibe(dubs.id, &path("Bass/Dub")).expect("rename");
        let names: Vec<String> = lib
            .vibes()
            .expect("list")
            .iter()
            .map(|v| v.path.to_string())
            .collect();
        assert_eq!(names, ["Bass", "Bass/Dub", "Bass/Dub/Deep"]);
        assert_eq!(lib.vibe(deep.id).expect("deep").track_count, 1);
    }

    #[test]
    fn branch_membership_is_unique_and_follows_a_subtree_move() {
        let lib = Library::open_in_memory().expect("open");
        let (direct, _) = lib.upsert_scanned(&scanned("/m/1.flac")).expect("direct");
        let (nested, _) = lib.upsert_scanned(&scanned("/m/2.flac")).expect("nested");
        let root = lib.create_vibe(&path("Dubs")).expect("root");
        let child = lib.create_vibe(&path("Dubs/Deep")).expect("child");
        let target = lib.create_vibe(&path("Bass")).expect("target");
        let lookalike = lib.create_vibe(&path("Dubstep")).expect("lookalike");
        lib.assign_vibe(&[direct], root.id).expect("direct");
        lib.assign_vibe(&[direct, nested], child.id)
            .expect("nested");
        lib.assign_vibe(&[nested], lookalike.id).expect("lookalike");

        assert_eq!(lib.tracks_in_vibe(root.id).expect("direct"), vec![direct]);
        assert_eq!(
            lib.tracks_in_vibe_branch(root.id).expect("branch"),
            vec![direct, nested]
        );
        assert!(lib.move_vibe(root.id, Some(child.id)).is_err());
        assert!(lib.move_vibe(root.id, Some(VibeId(999))).is_err());
        let moved = lib.move_vibe(root.id, Some(target.id)).expect("move");
        assert_eq!(moved.id, root.id);
        assert_eq!(moved.path, path("Bass/Dubs"));
        assert_eq!(
            lib.vibe(child.id).expect("same child").path,
            path("Bass/Dubs/Deep")
        );
        assert_eq!(
            lib.tracks_in_vibe_branch(target.id).expect("branch"),
            vec![direct, nested]
        );
        lib.move_vibe(root.id, None).expect("move to root");
        assert!(
            lib.tracks_in_vibe_branch(target.id)
                .expect("empty")
                .is_empty()
        );
    }

    #[test]
    fn rename_rejects_clashes_and_self_nesting() {
        let lib = Library::open_in_memory().expect("open");
        let dubs = lib.create_vibe(&path("Dubs")).expect("dubs");
        lib.create_vibe(&path("Warmup")).expect("warmup");
        assert!(matches!(
            lib.rename_vibe(dubs.id, &path("warmup")),
            Err(LibraryError::VibeExists(_))
        ));
        assert!(matches!(
            lib.rename_vibe(dubs.id, &path("Dubs/Inner")),
            Err(LibraryError::VibeExists(_))
        ));
        let renamed = lib
            .rename_vibe(dubs.id, &path("dubs"))
            .expect("case-only rename");
        assert_eq!(renamed.path.to_string(), "dubs");
    }

    #[test]
    fn delete_removes_nested_vibes_only() {
        let lib = Library::open_in_memory().expect("open");
        let dubs = lib.create_vibe(&path("Dubs/Deep")).expect("deep");
        lib.create_vibe(&path("Dubstep")).expect("dubstep");
        let parent = lib
            .vibe_by_path(&path("Dubs"))
            .expect("find")
            .expect("exists");
        lib.delete_vibe(parent.id).expect("delete");
        let names: Vec<String> = lib
            .vibes()
            .expect("list")
            .iter()
            .map(|v| v.path.to_string())
            .collect();
        assert_eq!(names, ["Dubstep"]);
        assert!(matches!(
            lib.vibe(dubs.id),
            Err(LibraryError::NotFound { .. })
        ));
    }

    #[test]
    fn reports_hashtag_prefix_collisions_but_not_nesting() {
        let lib = Library::open_in_memory().expect("open");
        lib.create_vibe(&path("Dub")).expect("dub");
        lib.create_vibe(&path("Dub/Deep")).expect("nested");
        lib.create_vibe(&path("Dubtechno")).expect("dubtechno");
        let collisions = lib.hashtag_prefix_collisions().expect("collisions");
        assert_eq!(collisions, vec![(path("Dub"), path("Dubtechno"))]);
    }

    #[test]
    fn a_nested_vibe_takes_its_parents_spelling() {
        let lib = Library::open_in_memory().expect("open");
        lib.create_vibe(&path("dubs/Deep Cuts")).expect("parents");
        let late = lib.create_vibe(&path("Dubs/Deep-cuts/Late")).expect("late");
        assert_eq!(late.path.to_string(), "dubs/Deep Cuts/Late");

        let peak = lib.create_vibe(&path("Peak/Hour")).expect("peak");
        let moved = lib
            .rename_vibe(peak.id, &path("DUBS/Hour"))
            .expect("rename");
        assert_eq!(moved.path.to_string(), "dubs/Hour");
        // A vibe can still change the spelling of its own name.
        let respelled = lib
            .rename_vibe(moved.id, &path("Dubs/HOUR"))
            .expect("respell");
        assert_eq!(respelled.path.to_string(), "dubs/HOUR");
    }
}
