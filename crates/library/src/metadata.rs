//! Metadata provenance: the DJ's values and accepted lookups, kept apart
//! from the file's values, plus lookup suggestions waiting for review.
//!
//! Rules, enforced here so the desktop app and CLI can't diverge:
//!
//! - A field's value is its override when one exists, else the file's.
//! - Lookups only add suggestions. They never touch Comment or Grouping,
//!   and propose `store_genre` rather than Genre.
//! - Accepting a suggestion that would replace a non-empty value (the
//!   DJ's or the file's) needs `replace = true`.
//! - Accepting one suggestion rejects the field's other pending ones; a
//!   rejected value is never suggested again by the same provider.

use std::collections::HashMap;

use overtone_model::{
    FieldSource, FieldValue, MaybeKnown, MetadataField, MetadataSuggestion, NewSuggestion,
    Provider, SuggestionId, SuggestionStatus, TrackId, TrackTags, UnixMillis,
};
use rusqlite::{OptionalExtension, params};

use crate::{Library, LibraryError, now_millis};

/// A track's overridden fields and their values. `None` hides the file's value.
pub type FieldOverrides = Vec<(MetadataField, Option<String>)>;

struct Override {
    value: Option<String>,
    source: FieldSource,
    provider: Option<MaybeKnown<Provider>>,
    provider_ref: Option<String>,
    set_at: i64,
}

fn parse_field(value: String) -> Result<MetadataField, LibraryError> {
    MetadataField::parse(&value).ok_or(LibraryError::Corrupt {
        column: "field",
        value,
    })
}

fn parse_source(value: String) -> Result<FieldSource, LibraryError> {
    FieldSource::parse(&value).ok_or(LibraryError::Corrupt {
        column: "source",
        value,
    })
}

fn resolve(field: MetadataField, tags: &TrackTags, found: Option<Override>) -> FieldValue {
    let file_value = field.file_value(tags);
    match found {
        Some(o) => FieldValue {
            field,
            value: o.value,
            source: o.source,
            provider: o.provider,
            provider_ref: o.provider_ref,
            set_at: Some(o.set_at),
            file_value,
        },
        None => FieldValue {
            field,
            value: file_value,
            source: FieldSource::File,
            provider: None,
            provider_ref: None,
            set_at: None,
            file_value: None,
        },
    }
}

impl Library {
    fn track_tags(&self, track: TrackId) -> Result<TrackTags, LibraryError> {
        Ok(self.track(track)?.tags)
    }

    fn field_override(
        &self,
        track: TrackId,
        field: MetadataField,
    ) -> Result<Option<Override>, LibraryError> {
        self.conn
            .query_row(
                "SELECT value, source, provider, provider_ref, set_at \
                 FROM track_field_overrides WHERE track_id = ?1 AND field = ?2",
                params![track.0, field.as_str()],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()?
            .map(|(value, source, provider, provider_ref, set_at)| {
                Ok(Override {
                    value,
                    source: parse_source(source)?,
                    provider: provider.map(MaybeKnown::from_name),
                    provider_ref,
                    set_at,
                })
            })
            .transpose()
    }

    /// One field's current value and source.
    pub fn field_value(
        &self,
        track: TrackId,
        field: MetadataField,
    ) -> Result<FieldValue, LibraryError> {
        let tags = self.track_tags(track)?;
        Ok(resolve(field, &tags, self.field_override(track, field)?))
    }

    /// Every field's current value and source, in [`MetadataField::ALL`] order.
    pub fn field_values(&self, track: TrackId) -> Result<Vec<FieldValue>, LibraryError> {
        let tags = self.track_tags(track)?;
        MetadataField::ALL
            .into_iter()
            .map(|field| Ok(resolve(field, &tags, self.field_override(track, field)?)))
            .collect()
    }

    /// Every track's overrides, each track's in [`MetadataField::ALL`] order.
    /// For reading a whole library, where [`Self::field_values`] would cost
    /// dozens of queries per track.
    pub fn all_field_overrides(&self) -> Result<HashMap<TrackId, FieldOverrides>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id, field, value FROM track_field_overrides")?;
        let mut all: HashMap<TrackId, FieldOverrides> = HashMap::new();
        for row in stmt.query_map([], |row| {
            Ok((
                TrackId(row.get(0)?),
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })? {
            let (track, field, value) = row?;
            all.entry(track)
                .or_default()
                .push((parse_field(field)?, value));
        }
        let order = |field: MetadataField| MetadataField::ALL.iter().position(|f| *f == field);
        for overrides in all.values_mut() {
            overrides.sort_by_key(|(field, _)| order(*field));
        }
        Ok(all)
    }

    /// Sets a field to a value the DJ entered (`None` or blank clears it).
    /// The DJ's value wins over the file and over every lookup. Comment is
    /// refused: it changes only through vibe mirroring.
    pub fn set_user_field(
        &self,
        track: TrackId,
        field: MetadataField,
        value: Option<&str>,
    ) -> Result<FieldValue, LibraryError> {
        self.set_user_field_at(track, field, value, now_millis())
    }

    /// [`Self::set_user_field`] for an edit made at `set_at`, such as one
    /// made on a paired phone before it synced.
    pub fn set_user_field_at(
        &self,
        track: TrackId,
        field: MetadataField,
        value: Option<&str>,
        set_at: UnixMillis,
    ) -> Result<FieldValue, LibraryError> {
        if field == MetadataField::Comment {
            return Err(LibraryError::FieldNotAllowed {
                field,
                reason: "changes only through vibe mirroring",
            });
        }
        let tags = self.track_tags(track)?;
        let value = value.map(str::trim).filter(|v| !v.is_empty());
        self.conn.execute(
            "INSERT INTO track_field_overrides (track_id, field, value, source, set_at) \
             VALUES (?1, ?2, ?3, 'user', ?4) \
             ON CONFLICT (track_id, field) DO UPDATE SET value = excluded.value, \
             source = 'user', provider = NULL, provider_ref = NULL, suggestion_id = NULL, \
             set_at = excluded.set_at",
            params![track.0, field.as_str(), value, set_at],
        )?;
        Ok(resolve(field, &tags, self.field_override(track, field)?))
    }

    /// When the field's current override was set, if it has one.
    pub fn field_override_set_at(
        &self,
        track: TrackId,
        field: MetadataField,
    ) -> Result<Option<UnixMillis>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT set_at FROM track_field_overrides WHERE track_id = ?1 AND field = ?2",
                params![track.0, field.as_str()],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Drops the DJ's or an accepted lookup's value, so the file's value
    /// shows again. Returns whether there was an override.
    pub fn clear_field_override(
        &self,
        track: TrackId,
        field: MetadataField,
    ) -> Result<bool, LibraryError> {
        Ok(self.conn.execute(
            "DELETE FROM track_field_overrides WHERE track_id = ?1 AND field = ?2",
            params![track.0, field.as_str()],
        )? == 1)
    }

    /// Stores lookup suggestions as pending. Suggestions that equal the
    /// field's current value, or that the DJ already decided on, are
    /// skipped. Returns how many were added. Refuses fields lookups may not
    /// touch (Comment, Grouping, Genre).
    pub fn add_suggestions(
        &self,
        track: TrackId,
        suggestions: &[NewSuggestion],
    ) -> Result<usize, LibraryError> {
        if let Some(bad) = suggestions.iter().find(|s| !s.field.accepts_lookups()) {
            return Err(LibraryError::FieldNotAllowed {
                field: bad.field,
                reason: if bad.field == MetadataField::Genre {
                    "is the DJ's own; lookups suggest store_genre instead"
                } else {
                    "is the DJ's own and never filled by lookups"
                },
            });
        }
        let tags = self.track_tags(track)?;
        let now = now_millis();
        let tx = self.write_tx()?;
        let mut added = 0;
        for suggestion in suggestions {
            let value = suggestion.value.trim();
            if value.is_empty() {
                continue;
            }
            let current = {
                let found = tx
                    .query_row(
                        "SELECT value FROM track_field_overrides \
                         WHERE track_id = ?1 AND field = ?2",
                        params![track.0, suggestion.field.as_str()],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()?;
                found.unwrap_or_else(|| suggestion.field.file_value(&tags))
            };
            if current.as_deref() == Some(value) {
                continue;
            }
            added += tx.execute(
                "INSERT OR IGNORE INTO metadata_suggestions \
                 (track_id, field, value, provider, provider_ref, confidence, fetched_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    track.0,
                    suggestion.field.as_str(),
                    value,
                    suggestion.provider.as_str(),
                    suggestion.provider_ref,
                    suggestion.confidence,
                    now
                ],
            )?;
        }
        tx.commit()?;
        Ok(added)
    }

    /// Suggestions for one track (or every track), optionally only those
    /// with `status`, newest first within each track and field.
    pub fn suggestions(
        &self,
        track: Option<TrackId>,
        status: Option<SuggestionStatus>,
    ) -> Result<Vec<MetadataSuggestion>, LibraryError> {
        // One query for everything: after a bulk lookup the list spans the
        // whole library, so nothing here may cost a query per track.
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.track_id, s.field, s.value, s.provider, s.provider_ref, \
             s.confidence, s.fetched_at, s.status, s.decided_at, \
             t.title, t.artist, t.album, t.album_artist, t.remixer, t.label, t.genre, t.year, \
             t.bpm, t.musical_key, t.comment, t.grouping, t.catalog_number, t.isrc, \
             t.release_date, t.track_number, t.disc_number, \
             o.source, o.value, o.provider, o.provider_ref, o.set_at \
             FROM metadata_suggestions s JOIN tracks t ON t.id = s.track_id \
             LEFT JOIN track_field_overrides o \
             ON o.track_id = s.track_id AND o.field = s.field \
             WHERE (?1 IS NULL OR s.track_id = ?1) AND (?2 IS NULL OR s.status = ?2) \
             ORDER BY s.track_id, s.field, s.fetched_at DESC, s.id",
        )?;
        let mut rows = stmt.query(params![
            track.map(|t| t.0),
            status.map(SuggestionStatus::as_str)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let field = parse_field(row.get(2)?)?;
            let status: String = row.get(8)?;
            let status = SuggestionStatus::parse(&status).ok_or(LibraryError::Corrupt {
                column: "status",
                value: status,
            })?;
            let tags = TrackTags {
                title: row.get(10)?,
                artist: row.get(11)?,
                album: row.get(12)?,
                album_artist: row.get(13)?,
                remixer: row.get(14)?,
                label: row.get(15)?,
                genre: row.get(16)?,
                year: row.get(17)?,
                bpm: row.get(18)?,
                key: row.get(19)?,
                comment: row.get(20)?,
                grouping: row.get(21)?,
                catalog_number: row.get(22)?,
                isrc: row.get(23)?,
                release_date: row.get(24)?,
                track_number: row.get(25)?,
                disc_number: row.get(26)?,
            };
            let found = match row.get::<_, Option<String>>(27)? {
                Some(source) => Some(Override {
                    value: row.get(28)?,
                    source: parse_source(source)?,
                    provider: row.get::<_, Option<String>>(29)?.map(MaybeKnown::from_name),
                    provider_ref: row.get(30)?,
                    set_at: row.get(31)?,
                }),
                None => None,
            };
            out.push(MetadataSuggestion {
                id: SuggestionId(row.get(0)?),
                track_id: TrackId(row.get(1)?),
                field,
                value: row.get(3)?,
                provider: MaybeKnown::from_name(row.get(4)?),
                provider_ref: row.get(5)?,
                confidence: row.get(6)?,
                fetched_at: row.get(7)?,
                status,
                decided_at: row.get(9)?,
                current: resolve(field, &tags, found),
            });
        }
        Ok(out)
    }

    pub fn suggestion(&self, id: SuggestionId) -> Result<MetadataSuggestion, LibraryError> {
        let track: i64 = self
            .conn
            .query_row(
                "SELECT track_id FROM metadata_suggestions WHERE id = ?1",
                [id.0],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(LibraryError::NotFound {
                kind: "suggestion",
                id: id.0,
            })?;
        self.suggestions(Some(TrackId(track)), None)?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or(LibraryError::NotFound {
                kind: "suggestion",
                id: id.0,
            })
    }

    /// Accepts a pending suggestion: the value becomes the field's value
    /// with source `lookup`, and the field's other pending suggestions are
    /// rejected. When the field already holds a different non-empty value
    /// (the DJ's or the file's), `replace` must be true.
    pub fn accept_suggestion(
        &self,
        id: SuggestionId,
        replace: bool,
    ) -> Result<FieldValue, LibraryError> {
        // Taken before reading, so no edit lands between the checks and the write.
        let tx = self.write_tx()?;
        let suggestion = self.suggestion(id)?;
        if suggestion.status != SuggestionStatus::Pending {
            return Err(LibraryError::SuggestionDecided {
                id: id.0,
                status: suggestion.status.as_str(),
            });
        }
        if suggestion.replaces_value() && !replace {
            return Err(LibraryError::WouldReplace {
                field: suggestion.field,
                current: suggestion.current.value.clone().unwrap_or_default(),
            });
        }
        let now = now_millis();
        tx.execute(
            "INSERT INTO track_field_overrides \
             (track_id, field, value, source, provider, provider_ref, suggestion_id, set_at) \
             VALUES (?1, ?2, ?3, 'lookup', ?4, ?5, ?6, ?7) \
             ON CONFLICT (track_id, field) DO UPDATE SET value = excluded.value, \
             source = 'lookup', provider = excluded.provider, \
             provider_ref = excluded.provider_ref, suggestion_id = excluded.suggestion_id, \
             set_at = excluded.set_at",
            params![
                suggestion.track_id.0,
                suggestion.field.as_str(),
                suggestion.value,
                suggestion.provider.as_str(),
                suggestion.provider_ref,
                id.0,
                now
            ],
        )?;
        tx.execute(
            "UPDATE metadata_suggestions SET status = 'accepted', decided_at = ?2 WHERE id = ?1",
            params![id.0, now],
        )?;
        tx.execute(
            "UPDATE metadata_suggestions SET status = 'rejected', decided_at = ?3 \
             WHERE track_id = ?1 AND field = ?2 AND status = 'pending'",
            params![suggestion.track_id.0, suggestion.field.as_str(), now],
        )?;
        tx.commit()?;
        self.field_value(suggestion.track_id, suggestion.field)
    }

    /// Rejects a pending suggestion. The same provider won't suggest the
    /// same value for this field again.
    pub fn reject_suggestion(&self, id: SuggestionId) -> Result<(), LibraryError> {
        let suggestion = self.suggestion(id)?;
        if suggestion.status != SuggestionStatus::Pending {
            return Err(LibraryError::SuggestionDecided {
                id: id.0,
                status: suggestion.status.as_str(),
            });
        }
        self.conn.execute(
            "UPDATE metadata_suggestions SET status = 'rejected', decided_at = ?2 WHERE id = ?1",
            params![id.0, now_millis()],
        )?;
        Ok(())
    }

    /// Records that `track` was looked up with `provider`.
    pub fn record_lookup(
        &self,
        track: TrackId,
        provider: Provider,
        matched: bool,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO lookup_runs (track_id, provider, looked_up_at, matched) \
             VALUES (?1, ?2, ?3, ?4)",
            params![track.0, provider.as_str(), now_millis(), i64::from(matched)],
        )?;
        Ok(())
    }

    /// Present tracks never looked up with `provider`.
    pub fn tracks_needing_lookup(&self, provider: Provider) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id FROM tracks t \
             LEFT JOIN lookup_runs l ON l.track_id = t.id AND l.provider = ?1 \
             WHERE t.missing_since IS NULL AND l.track_id IS NULL \
             AND NOT EXISTS (SELECT 1 FROM companion_tracks c WHERE c.track_id = t.id) \
             ORDER BY t.path",
        )?;
        let ids = stmt
            .query_map([provider.as_str()], |row| row.get::<_, i64>(0))?
            .map(|id| id.map(TrackId))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Tracks with at least one pending suggestion.
    pub fn tracks_with_pending_suggestions(&self) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT track_id FROM metadata_suggestions \
             WHERE status = 'pending' ORDER BY track_id",
        )?;
        let ids = stmt
            .query_map([], |row| row.get::<_, i64>(0))?
            .map(|id| id.map(TrackId))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Tracks with at least one field whose value has `source`.
    pub fn tracks_with_field_source(
        &self,
        source: FieldSource,
    ) -> Result<Vec<TrackId>, LibraryError> {
        if source == FieldSource::File {
            let mut stmt = self.conn.prepare("SELECT id FROM tracks ORDER BY id")?;
            return Ok(stmt
                .query_map([], |row| row.get::<_, i64>(0))?
                .map(|id| id.map(TrackId))
                .collect::<Result<Vec<_>, _>>()?);
        }
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT track_id FROM track_field_overrides WHERE source = ?1 \
             ORDER BY track_id",
        )?;
        let ids = stmt
            .query_map([source.as_str()], |row| row.get::<_, i64>(0))?
            .map(|id| id.map(TrackId))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ScannedTrack;
    use overtone_model::{AudioProperties, TrackTags};

    fn library_with_track(tags: TrackTags) -> (Library, TrackId) {
        let lib = Library::open_in_memory().expect("open");
        let scanned = ScannedTrack {
            path: "/music/a.flac".into(),
            file_size: 1,
            modified_at: 1,
            audio_hash: None,
            properties: AudioProperties::default(),
            tags,
            embedded: overtone_model::EmbeddedKeyBpm::default(),
        };
        lib.upsert_scanned(&scanned).expect("insert");
        let id = lib
            .track_by_path("/music/a.flac")
            .expect("query")
            .expect("track")
            .id;
        (lib, id)
    }

    fn suggestion(field: MetadataField, value: &str) -> NewSuggestion {
        NewSuggestion {
            field,
            value: value.into(),
            provider: Provider::MusicBrainz,
            provider_ref: Some("mbid-1".into()),
            confidence: Some(0.9),
        }
    }

    /// Another version's provider doesn't make the library unreadable, and
    /// its suggestions can still be accepted.
    #[test]
    fn an_unknown_provider_is_kept() {
        let (lib, id) = library_with_track(TrackTags::default());
        lib.add_suggestions(
            id,
            &[
                suggestion(MetadataField::Label, "Hospital"),
                suggestion(MetadataField::Year, "2015"),
            ],
        )
        .expect("add");
        lib.conn
            .execute(
                "UPDATE metadata_suggestions SET provider = 'beatport' WHERE field = 'label'",
                [],
            )
            .expect("other version");
        let list = lib.suggestions(None, None).expect("list");
        assert_eq!(list.len(), 2);
        let beatport = MaybeKnown::Unknown("beatport".to_owned());
        assert_eq!(list[0].provider, beatport);
        assert_eq!(list[1].provider, Provider::MusicBrainz.into());

        let accepted = lib.accept_suggestion(list[0].id, false).expect("accept");
        assert_eq!(accepted.provider, Some(beatport.clone()));
        let values = lib.field_values(id).expect("values");
        assert!(values.iter().any(|v| v.provider == Some(beatport.clone())));
        let current = &lib.suggestion(list[0].id).expect("get").current;
        assert_eq!(current.provider, Some(beatport));
        let stored: String = lib
            .conn
            .query_row("SELECT provider FROM track_field_overrides", [], |row| {
                row.get(0)
            })
            .expect("stored");
        assert_eq!(stored, "beatport");
    }

    #[test]
    fn file_values_have_file_source_until_overridden() {
        let (lib, id) = library_with_track(TrackTags {
            label: Some("Hospital".into()),
            ..TrackTags::default()
        });
        let label = lib.field_value(id, MetadataField::Label).expect("value");
        assert_eq!(label.source, FieldSource::File);
        assert_eq!(label.value.as_deref(), Some("Hospital"));

        let set = lib
            .set_user_field(id, MetadataField::Label, Some(" Hospital Records "))
            .expect("set");
        assert_eq!(set.source, FieldSource::User);
        assert_eq!(set.value.as_deref(), Some("Hospital Records"));
        assert_eq!(set.file_value.as_deref(), Some("Hospital"));

        assert!(
            lib.clear_field_override(id, MetadataField::Label)
                .expect("clear")
        );
        let back = lib.field_value(id, MetadataField::Label).expect("value");
        assert_eq!(back.source, FieldSource::File);
        assert_eq!(back.value.as_deref(), Some("Hospital"));
    }

    #[test]
    fn comment_is_never_a_user_override() {
        let (lib, id) = library_with_track(TrackTags::default());
        assert!(matches!(
            lib.set_user_field(id, MetadataField::Comment, Some("x")),
            Err(LibraryError::FieldNotAllowed { .. })
        ));
    }

    #[test]
    fn lookups_cannot_touch_personal_fields_or_genre() {
        let (lib, id) = library_with_track(TrackTags::default());
        for field in [
            MetadataField::Comment,
            MetadataField::Grouping,
            MetadataField::Genre,
        ] {
            assert!(matches!(
                lib.add_suggestions(id, &[suggestion(field, "x")]),
                Err(LibraryError::FieldNotAllowed { .. })
            ));
        }
        assert_eq!(
            lib.add_suggestions(id, &[suggestion(MetadataField::StoreGenre, "Drum & Bass")])
                .expect("store genre"),
            1
        );
    }

    #[test]
    fn suggestions_are_pending_until_accepted() {
        let (lib, id) = library_with_track(TrackTags::default());
        lib.add_suggestions(id, &[suggestion(MetadataField::Label, "Hospital")])
            .expect("add");
        let value = lib.field_value(id, MetadataField::Label).expect("value");
        assert_eq!(value.value, None, "a suggestion is not the track's value");

        let pending = lib
            .suggestions(Some(id), Some(SuggestionStatus::Pending))
            .expect("list");
        assert_eq!(pending.len(), 1);
        assert!(!pending[0].replaces_value());
        assert_eq!(lib.tracks_with_pending_suggestions().expect("ids"), [id]);

        let accepted = lib.accept_suggestion(pending[0].id, false).expect("accept");
        assert_eq!(accepted.source, FieldSource::Lookup);
        assert_eq!(accepted.provider, Some(Provider::MusicBrainz.into()));
        assert_eq!(accepted.provider_ref.as_deref(), Some("mbid-1"));
        assert_eq!(accepted.value.as_deref(), Some("Hospital"));
        assert!(
            lib.tracks_with_pending_suggestions()
                .expect("ids")
                .is_empty()
        );
        assert_eq!(
            lib.tracks_with_field_source(FieldSource::Lookup)
                .expect("ids"),
            [id]
        );
    }

    #[test]
    fn replacing_a_value_needs_an_explicit_choice() {
        let (lib, id) = library_with_track(TrackTags {
            album: Some("From the file".into()),
            ..TrackTags::default()
        });
        lib.set_user_field(id, MetadataField::Label, Some("Mine"))
            .expect("set");
        lib.add_suggestions(
            id,
            &[
                suggestion(MetadataField::Label, "Theirs"),
                suggestion(MetadataField::Album, "Fetched album"),
            ],
        )
        .expect("add");
        for s in lib.suggestions(Some(id), None).expect("list") {
            assert!(s.replaces_value());
            assert!(matches!(
                lib.accept_suggestion(s.id, false),
                Err(LibraryError::WouldReplace { .. })
            ));
        }
        let label = lib.field_value(id, MetadataField::Label).expect("value");
        assert_eq!(label.source, FieldSource::User);
        assert_eq!(label.value.as_deref(), Some("Mine"));

        let album = lib
            .suggestions(Some(id), None)
            .expect("list")
            .into_iter()
            .find(|s| s.field == MetadataField::Album)
            .expect("album");
        let replaced = lib.accept_suggestion(album.id, true).expect("replace");
        assert_eq!(replaced.value.as_deref(), Some("Fetched album"));
        assert_eq!(replaced.file_value.as_deref(), Some("From the file"));
    }

    #[test]
    fn accepting_one_rejects_the_rest_and_rejections_stick() {
        let (lib, id) = library_with_track(TrackTags::default());
        lib.add_suggestions(
            id,
            &[
                suggestion(MetadataField::Label, "A"),
                suggestion(MetadataField::Label, "B"),
            ],
        )
        .expect("add");
        let all = lib.suggestions(Some(id), None).expect("list");
        lib.accept_suggestion(all[0].id, false).expect("accept");
        let after = lib.suggestions(Some(id), None).expect("list");
        assert_eq!(
            after
                .iter()
                .filter(|s| s.status == SuggestionStatus::Rejected)
                .count(),
            1
        );
        assert!(matches!(
            lib.accept_suggestion(all[0].id, false),
            Err(LibraryError::SuggestionDecided { .. })
        ));
        // The same provider re-suggesting a decided value adds nothing.
        let again = lib
            .add_suggestions(
                id,
                &[
                    suggestion(MetadataField::Label, "A"),
                    suggestion(MetadataField::Label, "B"),
                ],
            )
            .expect("re-add");
        assert_eq!(again, 0);
    }

    #[test]
    fn remembers_which_tracks_were_looked_up() {
        let (lib, id) = library_with_track(TrackTags::default());
        assert_eq!(
            lib.tracks_needing_lookup(Provider::MusicBrainz)
                .expect("ids"),
            [id]
        );
        lib.record_lookup(id, Provider::MusicBrainz, false)
            .expect("record");
        assert!(
            lib.tracks_needing_lookup(Provider::MusicBrainz)
                .expect("ids")
                .is_empty()
        );
        assert_eq!(
            lib.tracks_needing_lookup(Provider::Discogs).expect("ids"),
            [id]
        );
    }

    #[test]
    fn rescans_keep_overrides() {
        let (lib, id) = library_with_track(TrackTags {
            title: Some("Old".into()),
            ..TrackTags::default()
        });
        lib.set_user_field(id, MetadataField::Title, Some("Mine"))
            .expect("set");
        let rescanned = ScannedTrack {
            path: "/music/a.flac".into(),
            file_size: 2,
            modified_at: 2,
            audio_hash: None,
            properties: AudioProperties::default(),
            tags: TrackTags {
                title: Some("New in file".into()),
                ..TrackTags::default()
            },
            embedded: overtone_model::EmbeddedKeyBpm::default(),
        };
        lib.upsert_scanned(&rescanned).expect("rescan");
        let title = lib.field_value(id, MetadataField::Title).expect("value");
        assert_eq!(title.value.as_deref(), Some("Mine"));
        assert_eq!(title.file_value.as_deref(), Some("New in file"));
    }

    #[test]
    fn accepting_waits_for_an_edit_in_progress_and_then_asks() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let db = dir.path().join("library.sqlite");
        let lib = Library::open(&db).expect("open");
        let (id, _) = lib
            .upsert_scanned(&ScannedTrack {
                path: "/music/a.flac".into(),
                ..ScannedTrack::default()
            })
            .expect("insert");
        lib.add_suggestions(id, &[suggestion(MetadataField::Label, "Theirs")])
            .expect("add");
        let pending = lib.suggestions(Some(id), None).expect("list")[0].id;
        let (sender, receiver) = std::sync::mpsc::channel();
        let accepting = lib
            .transaction(|lib| {
                lib.set_user_field(id, MetadataField::Label, Some("Mine"))?;
                let accepting = std::thread::spawn(move || {
                    let other = Library::open(&db).expect("open again");
                    sender.send(()).expect("ready");
                    let result = other.accept_suggestion(pending, false);
                    let _ = sender.send(());
                    result
                });
                receiver.recv().expect("ready");
                // It can't finish while this edit is open. Waiting gives an
                // accept that read too early the time to do so.
                let finished = receiver.recv_timeout(std::time::Duration::from_millis(200));
                assert!(finished.is_err(), "accepted during another write");
                Ok::<_, LibraryError>(accepting)
            })
            .expect("edit");
        let result = accepting.join().expect("thread");
        assert!(
            matches!(result, Err(LibraryError::WouldReplace { .. })),
            "{result:?}"
        );
        let label = lib.field_value(id, MetadataField::Label).expect("value");
        assert_eq!(label.value.as_deref(), Some("Mine"));
    }

    #[test]
    fn listed_suggestions_show_each_fields_current_value() {
        let lib = Library::open_in_memory().expect("open");
        let mut ids = Vec::new();
        for name in ["a", "b"] {
            let (id, _) = lib
                .upsert_scanned(&ScannedTrack {
                    path: format!("/music/{name}.flac"),
                    tags: TrackTags {
                        title: Some(format!("Title {name}")),
                        artist: Some("Artist".into()),
                        album: Some("Album".into()),
                        album_artist: Some("Album artist".into()),
                        remixer: Some("Remixer".into()),
                        label: Some("Label".into()),
                        year: Some(2001),
                        bpm: Some(174.5),
                        key: Some("Am".into()),
                        catalog_number: Some("CAT1".into()),
                        isrc: Some("ISRC1".into()),
                        release_date: Some("2001-02-03".into()),
                        track_number: Some("4".into()),
                        disc_number: Some("5".into()),
                        ..TrackTags::default()
                    },
                    ..ScannedTrack::default()
                })
                .expect("insert");
            let all: Vec<NewSuggestion> = MetadataField::ALL
                .into_iter()
                .filter(|field| field.accepts_lookups())
                .map(|field| suggestion(field, "Theirs"))
                .collect();
            assert_eq!(lib.add_suggestions(id, &all).expect("add"), all.len());
            ids.push(id);
        }
        lib.set_user_field(ids[0], MetadataField::Label, Some("Mine"))
            .expect("set");
        lib.set_user_field(ids[1], MetadataField::Title, None)
            .expect("blank");
        let listed = lib.suggestions(None, None).expect("list");
        assert!(
            ids.iter()
                .all(|id| listed.iter().any(|s| s.track_id == *id))
        );
        for found in listed {
            assert_eq!(
                found.current,
                lib.field_value(found.track_id, found.field).expect("value"),
                "{:?}",
                found.field
            );
        }
    }
}
