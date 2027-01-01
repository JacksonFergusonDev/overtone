//! The user's edits to Vibes, fields, and reviews, each with the outbox record
//! that sends it to the paired hosts it concerns.
//!
//! The app and the CLI make these edits through here, so that neither makes one
//! of them without queueing it. Other changes to the library, such as rejecting
//! a suggestion or recovering from a backup, aren't queued.
//!
//! Call each function inside the `Library::transaction` that makes up the whole
//! edit: the functions don't open one, and without it an edit that failed to be
//! queued would stay (see [`crate::outbox`]).

use overtone_library::{Library, LibraryError};
use overtone_model::{
    FieldValue, MetadataField, ReviewStatus, SuggestionId, Track, TrackId, Vibe, VibeId, VibePath,
};

use crate::{CompanionOp, outbox};

/// Creates a Vibe, or returns the one that is there. The creation is queued
/// either way, because a host may not have the Vibe yet.
pub fn create_vibe(library: &Library, path: &VibePath) -> Result<Vibe, LibraryError> {
    let vibe = library.create_vibe(path)?;
    record_vibe_created(library, &vibe)?;
    Ok(vibe)
}

/// Queues what a collection import did in this transaction: the Vibes it
/// created, then its assignments in order. Each assignment is queued on its own,
/// so a host may be told more than once to create the same Vibe, which changes
/// nothing there.
pub fn record_collection_import(
    library: &Library,
    created: &[Vibe],
    assigned: &[(TrackId, VibeId)],
) -> Result<(), LibraryError> {
    for vibe in created {
        record_vibe_created(library, vibe)?;
    }
    for &(track, vibe) in assigned {
        record_vibe_assigned(library, &[track], vibe)?;
    }
    Ok(())
}

fn record_vibe_created(library: &Library, vibe: &Vibe) -> Result<(), LibraryError> {
    outbox::record_global_op(
        library,
        &CompanionOp::VibeCreate {
            path: vibe.path.to_string(),
        },
    )
}

pub fn rename_vibe(
    library: &Library,
    id: VibeId,
    new_path: &VibePath,
) -> Result<Vibe, LibraryError> {
    let old = library.vibe(id)?;
    let vibe = library.rename_vibe(id, new_path)?;
    record_vibe_path_change(library, &old, &vibe)?;
    Ok(vibe)
}

/// Moves a Vibe under `parent_id`, or to the top level. Hosts see a rename.
pub fn move_vibe(
    library: &Library,
    id: VibeId,
    parent_id: Option<VibeId>,
) -> Result<Vibe, LibraryError> {
    let old = library.vibe(id)?;
    let vibe = library.move_vibe(id, parent_id)?;
    record_vibe_path_change(library, &old, &vibe)?;
    Ok(vibe)
}

/// Queues nothing when the path stayed the same.
fn record_vibe_path_change(library: &Library, old: &Vibe, new: &Vibe) -> Result<(), LibraryError> {
    if old.path == new.path {
        return Ok(());
    }
    let remote_ids = outbox::remote_vibe_ids(library, new.id)?;
    outbox::record_global_vibe_op(
        library,
        &CompanionOp::VibeRename {
            old_slug: old.path.slug(),
            new_path: new.path.to_string(),
            vibe_id: None,
        },
        &remote_ids,
    )
}

pub fn delete_vibe(library: &Library, id: VibeId) -> Result<(), LibraryError> {
    let slug = library.vibe(id)?.path.slug();
    // Read first: the mapping goes with the Vibe.
    let remote_ids = outbox::remote_vibe_ids(library, id)?;
    library.delete_vibe(id)?;
    outbox::record_global_vibe_op(
        library,
        &CompanionOp::VibeDelete {
            slug,
            vibe_id: None,
        },
        &remote_ids,
    )
}

/// Adds tracks to a Vibe that exists.
pub fn assign_vibe(library: &Library, tracks: &[TrackId], id: VibeId) -> Result<(), LibraryError> {
    library.assign_vibe(tracks, id)?;
    record_vibe_assigned(library, tracks, id)
}

/// Hosts that aren't known to have the Vibe are told to create it first.
fn record_vibe_assigned(
    library: &Library,
    tracks: &[TrackId],
    id: VibeId,
) -> Result<(), LibraryError> {
    let vibe = library.vibe(id)?;
    outbox::record_vibe_unknown_to_hosts(library, tracks, id, &vibe.path)?;
    record_assign_ops(library, tracks, &vibe)
}

/// Adds tracks to the Vibe at `path`, creating it if needed, and returns it
/// with its new track count. A new Vibe is created on every paired host, as
/// [`create_vibe`] does; one that was there only on the hosts of `tracks` that
/// aren't known to have it, as [`assign_vibe`] does.
pub fn assign_vibe_at_path(
    library: &Library,
    tracks: &[TrackId],
    path: &VibePath,
) -> Result<Vibe, LibraryError> {
    let existed = library.vibe_by_path(path)?.is_some();
    let vibe = library.create_vibe(path)?;
    library.assign_vibe(tracks, vibe.id)?;
    if existed {
        record_vibe_assigned(library, tracks, vibe.id)?;
    } else {
        // Every host was just told to create it, so telling the hosts that
        // aren't known to have it would only repeat that.
        record_vibe_created(library, &vibe)?;
        record_assign_ops(library, tracks, &vibe)?;
    }
    library.vibe(vibe.id)
}

fn record_assign_ops(
    library: &Library,
    tracks: &[TrackId],
    vibe: &Vibe,
) -> Result<(), LibraryError> {
    for &track in tracks {
        outbox::record_track_vibe_op(library, track, Some(vibe.id), |remote_track_id| {
            CompanionOp::VibeAssign {
                remote_track_id,
                vibe_slug: vibe.path.slug(),
                vibe_id: None,
            }
        })?;
    }
    Ok(())
}

pub fn unassign_vibe(
    library: &Library,
    tracks: &[TrackId],
    id: VibeId,
) -> Result<(), LibraryError> {
    library.unassign_vibe(tracks, id)?;
    let vibe = library.vibe(id)?;
    for &track in tracks {
        outbox::record_track_vibe_op(library, track, Some(id), |remote_track_id| {
            CompanionOp::VibeUnassign {
                remote_track_id,
                vibe_slug: vibe.path.slug(),
                vibe_id: None,
            }
        })?;
    }
    Ok(())
}

/// Sets a field to the user's own value (`None` or blank clears it).
pub fn set_user_field(
    library: &Library,
    track: TrackId,
    field: MetadataField,
    value: Option<&str>,
) -> Result<FieldValue, LibraryError> {
    let updated = library.set_user_field(track, field, value)?;
    record_field_value(library, track, &updated)?;
    Ok(updated)
}

/// Queues the value as it was stored, not as it was typed.
fn record_field_value(
    library: &Library,
    track: TrackId,
    updated: &FieldValue,
) -> Result<(), LibraryError> {
    outbox::record_track_op(library, track, |remote_track_id| {
        CompanionOp::SetFieldOverride {
            remote_track_id,
            field: updated.field,
            value: updated.value.clone(),
        }
    })
}

/// Drops the user's value or an accepted lookup, and returns what the field
/// shows without it.
pub fn clear_field_override(
    library: &Library,
    track: TrackId,
    field: MetadataField,
) -> Result<FieldValue, LibraryError> {
    library.clear_field_override(track, field)?;
    outbox::record_track_op(library, track, |remote_track_id| {
        CompanionOp::ClearFieldOverride {
            remote_track_id,
            field,
        }
    })?;
    library.field_value(track, field)
}

pub fn accept_suggestion(
    library: &Library,
    id: SuggestionId,
    replace: bool,
) -> Result<FieldValue, LibraryError> {
    let track = library.suggestion(id)?.track_id;
    let updated = library.accept_suggestion(id, replace)?;
    // The host doesn't have this suggestion, so it gets the value.
    record_field_value(library, track, &updated)?;
    Ok(updated)
}

pub fn set_review(
    library: &Library,
    track: TrackId,
    review: ReviewStatus,
) -> Result<Track, LibraryError> {
    library.set_review(track, review)?;
    outbox::record_track_op(library, track, |remote_track_id| CompanionOp::SetReview {
        remote_track_id,
        review,
    })?;
    library.track(track)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use overtone_library::{MirrorConfig, MirrorState, ScannedTrack};
    use overtone_model::{
        AudioProperties, EmbeddedKeyBpm, FieldSource, HostId, NewSuggestion, Provider,
        QualityReport, QualityVerdict, RemoteTrackId, RemoteVibeId, Secret, TrackTags,
    };

    use super::*;

    const DESKTOP: &str = "desktop";
    const SERVER: &str = "server";
    const ON_DESKTOP: RemoteTrackId = RemoteTrackId(77);
    const ON_SERVER: RemoteTrackId = RemoteTrackId(42);

    /// A library paired with a desktop and mirroring a server, with one track
    /// from each and one that is only here.
    struct Fixture {
        library: Library,
        from_desktop: TrackId,
        mirrored: TrackId,
        local: TrackId,
    }

    fn path(text: &str) -> VibePath {
        text.parse().expect("path")
    }

    fn scanned(path: &str) -> ScannedTrack {
        ScannedTrack {
            path: path.to_owned(),
            file_size: 1,
            modified_at: 1,
            audio_hash: Some(path.to_owned()),
            properties: AudioProperties::default(),
            tags: TrackTags::default(),
            embedded: EmbeddedKeyBpm::default(),
        }
    }

    fn fixture() -> Fixture {
        let library = Library::open_in_memory().expect("library");
        for host in [DESKTOP, SERVER] {
            library
                .companion_client()
                .upsert_companion_host(
                    &HostId::new(host),
                    "Host",
                    "http://host:4242",
                    &Secret::new("token"),
                )
                .expect("host");
        }
        library
            .set_mirror_config(&MirrorConfig {
                host_id: HostId::new(SERVER),
                root: "/m".to_owned(),
                all_tracks: true,
                vibe_slugs: Vec::new(),
                vibe_ids: BTreeMap::new(),
            })
            .expect("mirror");
        let track = |path: &str| {
            let (id, _) = library.upsert_scanned(&scanned(path)).expect("track");
            library
                .save_quality_report(
                    id,
                    &QualityReport {
                        verdict: QualityVerdict::Warning,
                        cutoff_hz: None,
                        confidence: None,
                        reason: None,
                        analyzer_version: 1,
                        analyzed_at: 1,
                        review: ReviewStatus::Unreviewed,
                        reviewed_at: None,
                        spectral_verdict: None,
                        spectral_confidence: None,
                        model: None,
                        bit_depth_padded: false,
                    },
                )
                .expect("report");
            id
        };
        let from_desktop = track("companion://desktop/77/a.flac");
        let mirrored = track("/m/b.flac");
        let local = track("/local/c.flac");
        library
            .companion_client()
            .upsert_companion_track(from_desktop, &HostId::new(DESKTOP), ON_DESKTOP, None)
            .expect("companion track");
        library
            .link_mirror_track(
                &HostId::new(SERVER),
                mirrored,
                ON_SERVER,
                None,
                MirrorState::Linked,
            )
            .expect("link");
        Fixture {
            library,
            from_desktop,
            mirrored,
            local,
        }
    }

    impl Fixture {
        /// Makes `edit` as the app and the CLI do, in one transaction.
        fn edit<T>(&self, edit: impl FnOnce(&Library) -> Result<T, LibraryError>) -> T {
            self.library.transaction(edit).expect("edit")
        }

        /// A Vibe made before pairing, so no host was told about it. The
        /// desktop is known to have it as `id` when one is given.
        fn vibe(&self, name: &str, id: Option<i64>) -> VibeId {
            let vibe = self.library.create_vibe(&path(name)).expect("vibe").id;
            if let Some(id) = id {
                self.library
                    .companion_client()
                    .replace_companion_vibe_map(
                        &HostId::new(DESKTOP),
                        &HashMap::from([(RemoteVibeId(id), vibe)]),
                    )
                    .expect("map");
            }
            vibe
        }

        fn suggest(&self, value: &str) -> SuggestionId {
            self.library
                .add_suggestions(
                    self.from_desktop,
                    &[NewSuggestion {
                        field: MetadataField::Label,
                        value: value.to_owned(),
                        provider: Provider::Discogs,
                        provider_ref: None,
                        confidence: None,
                    }],
                )
                .expect("suggest");
            self.library
                .suggestions(Some(self.from_desktop), None)
                .expect("suggestions")
                .into_iter()
                .find(|suggestion| suggestion.value == value)
                .expect("added")
                .id
        }

        /// What is queued for `host`, in the order it will be sent.
        fn queued(&self, host: &str) -> Vec<CompanionOp> {
            self.library
                .companion_client()
                .list_companion_outbox(&HostId::new(host))
                .expect("outbox")
                .iter()
                .map(|entry| serde_json::from_str(&entry.payload).expect("op"))
                .collect()
        }
    }

    fn created(path: &str) -> CompanionOp {
        CompanionOp::VibeCreate {
            path: path.to_owned(),
        }
    }

    fn assigned(track: RemoteTrackId, slug: &str, id: Option<i64>) -> CompanionOp {
        CompanionOp::VibeAssign {
            remote_track_id: track,
            vibe_slug: slug.to_owned(),
            vibe_id: id.map(RemoteVibeId),
        }
    }

    #[test]
    fn creating_a_vibe_is_queued_for_every_host_even_when_it_exists() {
        let f = fixture();
        let first = f.edit(|library| create_vibe(library, &path("Dubs")));
        let again = f.edit(|library| create_vibe(library, &path("dubs")));
        assert_eq!(first.id, again.id);
        for host in [DESKTOP, SERVER] {
            // The second names the Vibe as it is stored.
            assert_eq!(f.queued(host), [created("Dubs"), created("Dubs")]);
        }
    }

    #[test]
    fn renames_and_moves_are_queued_only_when_the_path_changes() {
        let f = fixture();
        let dubs = f.vibe("Dubs", Some(9));
        let parent = f.vibe("Sets", None);
        f.edit(|library| rename_vibe(library, dubs, &path("Dubs")));
        f.edit(|library| move_vibe(library, dubs, None));
        assert_eq!(f.queued(DESKTOP), []);

        f.edit(|library| rename_vibe(library, dubs, &path("Rollers")));
        let moved = f.edit(|library| move_vibe(library, dubs, Some(parent)));
        assert_eq!(moved.path, path("Sets/Rollers"));
        let renames = |vibe_id: Option<RemoteVibeId>| {
            [("dubs", "Rollers"), ("rollers", "Sets/Rollers")].map(|(old, new)| {
                CompanionOp::VibeRename {
                    old_slug: old.to_owned(),
                    new_path: new.to_owned(),
                    vibe_id,
                }
            })
        };
        assert_eq!(f.queued(DESKTOP), renames(Some(RemoteVibeId(9))));
        assert_eq!(f.queued(SERVER), renames(None));
    }

    #[test]
    fn deleting_a_vibe_names_it_by_the_id_the_host_had_for_it() {
        let f = fixture();
        let dubs = f.vibe("Dubs", Some(9));
        f.edit(|library| delete_vibe(library, dubs));
        assert_eq!(
            f.queued(DESKTOP),
            [CompanionOp::VibeDelete {
                slug: "dubs".to_owned(),
                vibe_id: Some(RemoteVibeId(9)),
            }]
        );
        assert_eq!(f.queued(SERVER), [], "a mirror holds part of a library");
    }

    #[test]
    fn assigning_creates_the_vibe_first_only_on_hosts_that_lack_it() {
        let f = fixture();
        let dubs = f.vibe("Dubs", Some(9));
        let tracks = [f.from_desktop, f.mirrored, f.local];
        f.edit(|library| assign_vibe(library, &tracks, dubs));
        assert_eq!(f.queued(DESKTOP), [assigned(ON_DESKTOP, "dubs", Some(9))]);
        assert_eq!(
            f.queued(SERVER),
            [created("Dubs"), assigned(ON_SERVER, "dubs", None)]
        );

        f.edit(|library| unassign_vibe(library, &tracks, dubs));
        assert_eq!(
            f.queued(DESKTOP)[1..],
            [CompanionOp::VibeUnassign {
                remote_track_id: ON_DESKTOP,
                vibe_slug: "dubs".to_owned(),
                vibe_id: Some(RemoteVibeId(9)),
            }]
        );
        assert_eq!(f.queued(SERVER).len(), 3);
    }

    #[test]
    fn assigning_by_path_tells_every_host_about_a_new_vibe_once() {
        let f = fixture();
        let new =
            f.edit(|library| assign_vibe_at_path(library, &[f.mirrored, f.local], &path("Late")));
        assert_eq!(new.track_count, 2);
        assert_eq!(f.queued(DESKTOP), [created("Late")]);
        assert_eq!(
            f.queued(SERVER),
            [created("Late"), assigned(ON_SERVER, "late", None)]
        );
    }

    #[test]
    fn assigning_by_path_to_an_old_vibe_tells_only_the_tracks_hosts() {
        let f = fixture();
        f.vibe("Dubs", None);
        f.edit(|library| assign_vibe_at_path(library, &[f.mirrored], &path("dubs")));
        assert_eq!(f.queued(DESKTOP), []);
        assert_eq!(
            f.queued(SERVER),
            [created("Dubs"), assigned(ON_SERVER, "dubs", None)]
        );
    }

    #[test]
    fn a_collection_import_queues_new_vibes_then_each_assignment() {
        let f = fixture();
        f.edit(|library| {
            let vibe = library.create_vibe(&path("Dubs"))?;
            library.assign_vibe_in_import(&[f.from_desktop, f.local], vibe.id)?;
            let assigned = [(f.from_desktop, vibe.id), (f.local, vibe.id)];
            record_collection_import(library, &[vibe], &assigned)
        });
        // The repeated creation changes nothing on the host.
        assert_eq!(
            f.queued(DESKTOP),
            [
                created("Dubs"),
                created("Dubs"),
                assigned(ON_DESKTOP, "dubs", None)
            ]
        );
        assert_eq!(f.queued(SERVER), [created("Dubs")]);
    }

    #[test]
    fn field_edits_and_reviews_are_queued_for_the_tracks_host() {
        let f = fixture();
        let suggestion = f.suggest("Hyperdub");
        let genre = MetadataField::Genre;
        for track in [f.from_desktop, f.local] {
            f.edit(|library| set_user_field(library, track, genre, Some(" Dubstep ")));
            f.edit(|library| set_user_field(library, track, genre, Some(" ")));
            let shown = f.edit(|library| clear_field_override(library, track, genre));
            assert_eq!(shown.source, FieldSource::File);
            let reviewed = f.edit(|library| set_review(library, track, ReviewStatus::VerifiedOk));
            assert_eq!(
                reviewed.quality.expect("report").review,
                ReviewStatus::VerifiedOk
            );
        }
        f.edit(|library| accept_suggestion(library, suggestion, false));

        let set = |field, value: Option<&str>| CompanionOp::SetFieldOverride {
            remote_track_id: ON_DESKTOP,
            field,
            value: value.map(str::to_owned),
        };
        assert_eq!(
            f.queued(DESKTOP),
            [
                set(genre, Some("Dubstep")),
                set(genre, None),
                CompanionOp::ClearFieldOverride {
                    remote_track_id: ON_DESKTOP,
                    field: genre,
                },
                CompanionOp::SetReview {
                    remote_track_id: ON_DESKTOP,
                    review: ReviewStatus::VerifiedOk,
                },
                set(MetadataField::Label, Some("Hyperdub")),
            ]
        );
        assert_eq!(f.queued(SERVER), []);
    }

    #[test]
    fn a_failed_edit_queues_nothing() {
        let f = fixture();
        let dubs = f.vibe("Dubs", None);
        f.vibe("Taken", None);
        let decided = f.suggest("Hyperdub");
        f.library
            .reject_suggestion(decided)
            .expect("reject suggestion");
        let (no_vibe, no_track) = (VibeId(999), TrackId(999));
        let tracks = [f.from_desktop, no_track];
        // On a host, but never analyzed, so it can't be reviewed.
        let (unanalyzed, _) = f
            .library
            .upsert_scanned(&scanned("companion://desktop/78/d.flac"))
            .expect("track");
        f.library
            .companion_client()
            .upsert_companion_track(unanalyzed, &HostId::new(DESKTOP), RemoteTrackId(78), None)
            .expect("companion track");

        // Each failure is caught inside a transaction that then commits, so
        // anything queued before it would still be there.
        f.edit(|library| {
            rename_vibe(library, dubs, &path("Taken")).expect_err("taken");
            rename_vibe(library, no_vibe, &path("New")).expect_err("rename");
            move_vibe(library, dubs, Some(dubs)).expect_err("into itself");
            delete_vibe(library, no_vibe).expect_err("delete");
            assign_vibe(library, &tracks, dubs).expect_err("track");
            assign_vibe(library, &[f.from_desktop], no_vibe).expect_err("assign");
            assign_vibe_at_path(library, &tracks, &path("New")).expect_err("new");
            unassign_vibe(library, &[f.from_desktop], no_vibe).expect_err("unassign");
            set_user_field(library, f.from_desktop, MetadataField::Comment, None)
                .expect_err("comment");
            accept_suggestion(library, decided, true).expect_err("decided");
            set_review(library, unanalyzed, ReviewStatus::VerifiedOk).expect_err("review");
            Ok(())
        });
        for host in [DESKTOP, SERVER] {
            assert_eq!(f.queued(host), []);
        }
    }
}
