//! Time travel for organization data. A snapshot is read-only and each selected
//! difference is rechecked inside the same transaction as the recovery.

use std::collections::{BTreeMap, BTreeSet};

use overtone_model::{MetadataField, ReviewStatus, TrackId, VibePath};
use rusqlite::{Connection, params};

use crate::transaction::ReadTx;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{BackupInfo, BackupReason, Library, LibraryError, backups, now_millis};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum OrganizationKind {
    Vibe,
    Membership,
    Review,
    Override,
}

impl OrganizationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vibe => "vibe",
            Self::Membership => "membership",
            Self::Review => "review",
            Self::Override => "override",
        }
    }

    fn parse(text: &str) -> Result<Self, LibraryError> {
        [Self::Vibe, Self::Membership, Self::Review, Self::Override]
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(|| LibraryError::Corrupt {
                column: "organization_history.kind",
                value: text.to_owned(),
            })
    }
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct OrganizationEvent {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub occurred_at: i64,
    pub kind: OrganizationKind,
    pub label: String,
    pub track_path: Option<String>,
    pub previous: Option<String>,
    pub current: Option<String>,
}

/// One selectable difference. Its ID binds it to the values seen in the preview.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct RecoveryChange {
    pub id: String,
    pub kind: OrganizationKind,
    pub label: String,
    pub track_path: Option<String>,
    pub snapshot: Option<String>,
    pub current: Option<String>,
    pub unavailable: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct RecoveryResult {
    pub applied: usize,
    pub backup: BackupInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct TrackIdentity {
    path: String,
    added_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct VibeRow {
    path: String,
    slug: String,
    created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct OverrideRow {
    value: Option<String>,
    source: String,
    provider: Option<String>,
    provider_ref: Option<String>,
    suggestion_id: Option<i64>,
}

struct OrganizationState {
    tracks: BTreeMap<i64, TrackIdentity>,
    paired_hosts: bool,
    linked_tracks: BTreeSet<i64>,
    vibes: BTreeMap<i64, VibeRow>,
    memberships: BTreeSet<(i64, i64)>,
    reviews: BTreeMap<i64, String>,
    overrides: BTreeMap<(i64, String), OverrideRow>,
}

fn read_rows<T>(
    conn: &Connection,
    sql: &str,
    read: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, LibraryError> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], read)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

impl OrganizationState {
    fn read(conn: &Connection) -> Result<Self, LibraryError> {
        let tracks = read_rows(conn, "SELECT id, path, added_at FROM tracks", |row| {
            Ok((
                row.get(0)?,
                TrackIdentity {
                    path: row.get(1)?,
                    added_at: row.get(2)?,
                },
            ))
        })?;
        let paired_hosts =
            conn.query_row("SELECT EXISTS(SELECT 1 FROM companion_hosts)", [], |row| {
                row.get(0)
            })?;
        let linked_tracks = read_rows(
            conn,
            "SELECT track_id FROM companion_tracks
             UNION SELECT track_id FROM mirror_tracks WHERE state <> 'superseded'",
            |row| row.get(0),
        )?;
        let vibes = read_rows(
            conn,
            "SELECT id, path, slug, created_at FROM vibes",
            |row| {
                Ok((
                    row.get(0)?,
                    VibeRow {
                        path: row.get(1)?,
                        slug: row.get(2)?,
                        created_at: row.get(3)?,
                    },
                ))
            },
        )?;
        let memberships = read_rows(conn, "SELECT track_id, vibe_id FROM track_vibes", |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        let reviews = read_rows(
            conn,
            "SELECT track_id, review FROM quality_reports",
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let overrides = read_rows(
            conn,
            "SELECT track_id, field, value, source, provider, provider_ref, suggestion_id FROM track_field_overrides",
            |row| {
                Ok((
                    (row.get(0)?, row.get(1)?),
                    OverrideRow {
                        value: row.get(2)?,
                        source: row.get(3)?,
                        provider: row.get(4)?,
                        provider_ref: row.get(5)?,
                        suggestion_id: row.get(6)?,
                    },
                ))
            },
        )?;
        Ok(Self {
            tracks: tracks.into_iter().collect(),
            paired_hosts,
            linked_tracks: linked_tracks.into_iter().collect(),
            vibes: vibes.into_iter().collect(),
            memberships: memberships.into_iter().collect(),
            reviews: reviews.into_iter().collect(),
            overrides: overrides.into_iter().collect(),
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
enum Entity<'a> {
    Vibe(i64),
    Membership(i64, i64),
    Review(i64),
    Override(i64, &'a str),
}

impl Entity<'_> {
    fn kind(self) -> OrganizationKind {
        match self {
            Self::Vibe(_) => OrganizationKind::Vibe,
            Self::Membership(..) => OrganizationKind::Membership,
            Self::Review(_) => OrganizationKind::Review,
            Self::Override(..) => OrganizationKind::Override,
        }
    }

    fn track(self) -> Option<i64> {
        match self {
            Self::Vibe(_) => None,
            Self::Membership(id, _) | Self::Review(id) | Self::Override(id, _) => Some(id),
        }
    }
}

fn recovery_error(message: impl Into<String>) -> LibraryError {
    LibraryError::Backup(message.into())
}

fn snapshot_lineage(snapshot: &Connection) -> Result<String, LibraryError> {
    if crate::migrations::current_version(snapshot)? < 32 {
        return Err(recovery_error(
            "This backup predates selective recovery. You can verify it or import it into an empty library.",
        ));
    }
    lineage(snapshot)
}

fn lineage(conn: &Connection) -> Result<String, LibraryError> {
    Ok(conn.query_row(
        "SELECT lineage FROM library_identity WHERE id = 1",
        [],
        |row| row.get(0),
    )?)
}

fn require_lineage(current: &Connection, expected: &str) -> Result<(), LibraryError> {
    if lineage(current)? != expected {
        return Err(recovery_error("This snapshot belongs to another library"));
    }
    Ok(())
}

type Diff<'a> = Vec<(Entity<'a>, RecoveryChange)>;

struct RawDiff<'a> {
    entity: Entity<'a>,
    label: String,
    snapshot: Option<String>,
    current: Option<String>,
    values: serde_json::Value,
    unavailable: Option<&'static str>,
}

fn describe_override(record: &OverrideRow) -> String {
    let value = record.value.as_deref().unwrap_or("(cleared)");
    match &record.provider {
        Some(provider) => format!("{value} ({provider})"),
        None => value.to_owned(),
    }
}

fn describe_membership(assigned: bool) -> Option<String> {
    assigned.then(|| "Assigned".to_owned())
}

fn resolve_unavailable(
    entity: Entity<'_>,
    old_track: Option<&TrackIdentity>,
    new_track: Option<&TrackIdentity>,
    live: &OrganizationState,
    base: Option<&'static str>,
) -> Option<&'static str> {
    let track = entity.track();
    if track.is_some_and(|id| live.linked_tracks.contains(&id))
        || (track.is_none() && live.paired_hosts)
    {
        Some("Recover synced organization data from the library that shares it")
    } else if track.is_some() && (old_track.is_none() || old_track != new_track) {
        Some("The same track must be present in both libraries")
    } else {
        base
    }
}

fn describe_change<'a>(
    raw: RawDiff<'a>,
    past: &'a OrganizationState,
    live: &'a OrganizationState,
) -> Result<(Entity<'a>, RecoveryChange), LibraryError> {
    let track = raw.entity.track();
    let old_track = track.and_then(|id| past.tracks.get(&id));
    let new_track = track.and_then(|id| live.tracks.get(&id));
    let unavailable = resolve_unavailable(raw.entity, old_track, new_track, live, raw.unavailable);
    let data = serde_json::to_vec(&(raw.entity, old_track, new_track, raw.values))
        .map_err(|error| recovery_error(error.to_string()))?;
    let fingerprint = blake3::hash(&data);
    let id = format!(
        "{}-{}",
        raw.entity.kind().as_str(),
        &fingerprint.to_hex()[..24]
    );
    Ok((
        raw.entity,
        RecoveryChange {
            id,
            kind: raw.entity.kind(),
            label: raw.label,
            track_path: new_track.or(old_track).map(|track| track.path.clone()),
            snapshot: raw.snapshot,
            current: raw.current,
            unavailable: unavailable.map(str::to_owned),
        },
    ))
}

fn diff_vibes<'a>(
    past: &'a OrganizationState,
    live: &'a OrganizationState,
    out: &mut Vec<RawDiff<'a>>,
) {
    let vibe_ids: BTreeSet<_> = past
        .vibes
        .keys()
        .chain(live.vibes.keys())
        .copied()
        .collect();
    for id in vibe_ids {
        let before = past.vibes.get(&id);
        let now = live.vibes.get(&id);
        if before == now {
            continue;
        }
        let label = before.or(now).map_or_default(|row| row.path.clone());
        let unavailable = if before.is_none() {
            Some("Vibes created after the snapshot are kept")
        } else if before
            .zip(now)
            .is_some_and(|(a, b)| a.created_at != b.created_at)
        {
            Some("This Vibe ID belongs to a different Vibe")
        } else {
            None
        };
        out.push(RawDiff {
            entity: Entity::Vibe(id),
            label,
            snapshot: before.map(|row| row.path.clone()),
            current: now.map(|row| row.path.clone()),
            values: serde_json::json!([before, now]),
            unavailable,
        });
    }
}

fn diff_memberships<'a>(
    past: &'a OrganizationState,
    live: &'a OrganizationState,
    out: &mut Vec<RawDiff<'a>>,
) {
    for &(track, vibe) in past.memberships.symmetric_difference(&live.memberships) {
        let before_vibe = past.vibes.get(&vibe);
        let now_vibe = live.vibes.get(&vibe);
        let label = now_vibe
            .or(before_vibe)
            .map_or_else(|| format!("Vibe #{vibe}"), |row| row.path.clone());
        let before = past.memberships.contains(&(track, vibe));
        let now = live.memberships.contains(&(track, vibe));
        let unavailable = (before_vibe.is_none()
            || before_vibe
                .zip(now_vibe)
                .is_some_and(|(a, b)| a.created_at != b.created_at))
        .then_some("This Vibe was created after the snapshot or has a different identity");
        out.push(RawDiff {
            entity: Entity::Membership(track, vibe),
            label,
            snapshot: describe_membership(before),
            current: describe_membership(now),
            values: serde_json::json!([before, now, before_vibe, now_vibe]),
            unavailable,
        });
    }
}

fn diff_reviews<'a>(
    past: &'a OrganizationState,
    live: &'a OrganizationState,
    out: &mut Vec<RawDiff<'a>>,
) {
    let review_ids: BTreeSet<_> = past
        .reviews
        .keys()
        .chain(live.reviews.keys())
        .copied()
        .collect();
    for track in review_ids {
        let before = past.reviews.get(&track);
        let now = live.reviews.get(&track);
        if before == now
            || (before.is_none() && now.is_some_and(|value| value == "unreviewed"))
            || (now.is_none() && before.is_some_and(|value| value == "unreviewed"))
        {
            continue;
        }
        let unavailable = (before.is_none() || now.is_none())
            .then_some("A quality report is needed in both libraries");
        out.push(RawDiff {
            entity: Entity::Review(track),
            label: "Quality review".to_owned(),
            snapshot: before.cloned(),
            current: now.cloned(),
            values: serde_json::json!([before, now]),
            unavailable,
        });
    }
}

fn diff_overrides<'a>(
    past: &'a OrganizationState,
    live: &'a OrganizationState,
    out: &mut Vec<RawDiff<'a>>,
) {
    let override_keys: BTreeSet<_> = past.overrides.keys().chain(live.overrides.keys()).collect();
    for key in override_keys {
        let before = past.overrides.get(key);
        let now = live.overrides.get(key);
        if before == now {
            continue;
        }
        out.push(RawDiff {
            entity: Entity::Override(key.0, &key.1),
            label: key.1.clone(),
            snapshot: before.map(describe_override),
            current: now.map(describe_override),
            values: serde_json::json!([before, now]),
            unavailable: None,
        });
    }
}

fn differences<'a>(
    past: &'a OrganizationState,
    live: &'a OrganizationState,
) -> Result<Diff<'a>, LibraryError> {
    let mut raw = Vec::new();
    diff_vibes(past, live, &mut raw);
    diff_memberships(past, live, &mut raw);
    diff_reviews(past, live, &mut raw);
    diff_overrides(past, live, &mut raw);
    raw.into_iter()
        .map(|entry| describe_change(entry, past, live))
        .collect()
}

impl Library {
    /// Newest first. Provide the last returned ID to move back through history.
    pub fn organization_history(
        &self,
        before: Option<i64>,
        limit: u32,
        kind: Option<OrganizationKind>,
    ) -> Result<Vec<OrganizationEvent>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, occurred_at, kind, label, track_path, previous, current
             FROM organization_history
             WHERE id < ?1 AND (?2 IS NULL OR kind = ?2)
             ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![
                before.unwrap_or(i64::MAX),
                kind.map(OrganizationKind::as_str),
                limit.clamp(1, 500)
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get::<_, String>(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )?;
        rows.map(|row| {
            let (id, occurred_at, kind, label, track_path, previous, current) = row?;
            Ok(OrganizationEvent {
                id,
                occurred_at,
                kind: OrganizationKind::parse(&kind)?,
                label,
                track_path,
                previous,
                current,
            })
        })
        .collect()
    }

    pub fn preview_recovery(&self, id: &str) -> Result<Vec<RecoveryChange>, LibraryError> {
        let (identity, past) = self.read_organization_snapshot(id)?;
        let live = self.read_snapshot(|lib| {
            require_lineage(&lib.conn, &identity)?;
            OrganizationState::read(&lib.conn)
        })?;
        Ok(differences(&past, &live)?
            .into_iter()
            .map(|(_, change)| change)
            .collect())
    }

    pub fn recover_organization(
        &self,
        id: &str,
        selected: &[String],
    ) -> Result<RecoveryResult, LibraryError> {
        let selected: BTreeSet<_> = selected.iter().collect();
        if selected.is_empty() {
            return Err(recovery_error("Select at least one change to recover"));
        }
        let (identity, past) = self.read_organization_snapshot(id)?;
        self.transaction(|library| {
            require_lineage(&library.conn, &identity)?;
            let live = OrganizationState::read(&library.conn)?;
            let diff = differences(&past, &live)?;
            let mut chosen = Vec::new();
            for (entity, change) in &diff {
                if selected.contains(&change.id) {
                    if let Some(reason) = &change.unavailable {
                        return Err(recovery_error(reason));
                    }
                    chosen.push(*entity);
                }
            }
            if chosen.len() != selected.len() {
                return Err(recovery_error(
                    "The selected differences changed. Preview the snapshot again.",
                ));
            }
            validate_vibes(&past, &live, &chosen)?;
            let backup = library
                .backup_for_transaction(BackupReason::BeforeRecovery)?
                .info;
            library.apply_recovery(&past, &chosen)?;
            Ok(RecoveryResult {
                applied: chosen.len(),
                backup,
            })
        })
    }

    fn read_organization_snapshot(
        &self,
        id: &str,
    ) -> Result<(String, OrganizationState), LibraryError> {
        let store = self.backup_store()?;
        let snapshot = backups::read_only(&store.snapshot_path(id)?)?;
        let tx = ReadTx::begin(&snapshot)?;
        Ok((snapshot_lineage(&tx)?, OrganizationState::read(&tx)?))
    }

    fn apply_recovery(
        &self,
        past: &OrganizationState,
        chosen: &[Entity<'_>],
    ) -> Result<(), LibraryError> {
        let now = now_millis();
        // Temporarily move chosen slugs out of the way so swaps are atomic.
        // The history trigger watches path, which only changes in the second pass.
        for entity in chosen {
            if let Entity::Vibe(id) = entity {
                self.conn.execute(
                    "UPDATE vibes SET slug = '#recovering/' || id WHERE id = ?1",
                    [id],
                )?;
            }
        }
        for entity in chosen {
            let Entity::Vibe(id) = entity else { continue };
            let vibe = &past.vibes[id];
            self.conn.execute(
                "INSERT INTO vibes (id, path, slug, created_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET path = excluded.path, slug = excluded.slug",
                params![id, vibe.path, vibe.slug, vibe.created_at],
            )?;
        }
        for entity in chosen {
            match *entity {
                Entity::Vibe(_) => {}
                Entity::Membership(track, vibe) => {
                    if past.memberships.contains(&(track, vibe)) {
                        self.conn.execute("INSERT INTO track_vibes (track_id, vibe_id, added_at) VALUES (?1, ?2, ?3)", params![track, vibe, now])?;
                    } else {
                        self.conn.execute(
                            "DELETE FROM track_vibes WHERE track_id = ?1 AND vibe_id = ?2",
                            params![track, vibe],
                        )?;
                    }
                }
                Entity::Review(track) => {
                    let review = ReviewStatus::parse(&past.reviews[&track])
                        .ok_or_else(|| recovery_error("Invalid saved quality review"))?;
                    self.set_review_at(TrackId(track), review, now)?;
                }
                Entity::Override(track, field) => {
                    self.recover_override(
                        track,
                        field,
                        past.overrides.get(&(track, field.to_owned())),
                        now,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn recover_override(
        &self,
        track: i64,
        field: &str,
        saved: Option<&OverrideRow>,
        now: i64,
    ) -> Result<(), LibraryError> {
        if MetadataField::parse(field).is_none() {
            return Err(recovery_error(format!(
                "Unknown saved metadata field {field}"
            )));
        }
        if let Some(row) = saved {
            self.conn.execute(
                "INSERT INTO track_field_overrides (track_id, field, value, source, provider, provider_ref, suggestion_id, set_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6,
                     (SELECT id FROM metadata_suggestions WHERE id = ?7 AND track_id = ?1
                      AND field = ?2 AND value IS ?3 AND provider IS ?5 AND provider_ref IS ?6), ?8)
                 ON CONFLICT(track_id, field) DO UPDATE SET
                    value = excluded.value, source = excluded.source, provider = excluded.provider,
                    provider_ref = excluded.provider_ref, suggestion_id = excluded.suggestion_id,
                    set_at = excluded.set_at",
                params![track, field, row.value, row.source, row.provider, row.provider_ref, row.suggestion_id, now],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM track_field_overrides WHERE track_id = ?1 AND field = ?2",
                params![track, field],
            )?;
        }
        Ok(())
    }
}

fn validate_vibes(
    past: &OrganizationState,
    live: &OrganizationState,
    chosen: &[Entity<'_>],
) -> Result<(), LibraryError> {
    let mut final_vibes: BTreeMap<_, _> = live.vibes.iter().collect();
    for entity in chosen {
        if let Entity::Vibe(id) = entity {
            final_vibes.insert(
                id,
                past.vibes
                    .get(id)
                    .ok_or_else(|| recovery_error("Missing saved Vibe"))?,
            );
        }
    }
    for entity in chosen {
        if let Entity::Membership(_, vibe) = entity
            && !final_vibes.contains_key(vibe)
        {
            return Err(recovery_error(
                "Select the missing Vibe along with its memberships",
            ));
        }
    }
    if !chosen
        .iter()
        .any(|entity| matches!(entity, Entity::Vibe(_)))
    {
        return Ok(());
    }
    let mut slugs = BTreeSet::new();
    let mut paths = Vec::new();
    for vibe in final_vibes.values() {
        let path = VibePath::parse(&vibe.path)?;
        if path.slug() != vibe.slug || !slugs.insert(&vibe.slug) {
            return Err(recovery_error(format!(
                "The Vibe path {} conflicts with another Vibe",
                vibe.path
            )));
        }
        paths.push(path);
    }
    for path in paths {
        for ancestor in path.ancestors() {
            if !slugs.contains(&ancestor.slug()) {
                return Err(recovery_error(format!(
                    "The Vibe {path} needs its parent {ancestor}. Select the related Vibe changes together."
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
