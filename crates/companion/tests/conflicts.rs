//! Edits from several devices to one library. The host decides between them by
//! the time each edit was made, not by when it arrived, and a delete leaves a
//! time behind so an older edit that shows up later is refused.
//!
//! Time is controlled through the batch's `sent_at` and each op's
//! `created_at`: an op's age is their difference, and the host places the edit
//! that long before its own clock.

use overtone_companion::{
    CompanionOp, CompanionOpEnvelope, OpsBatchRequest, OpsBatchResponse, apply_ops, export_catalog,
    import_catalog,
};
use overtone_library::{Library, ScannedTrack};
use overtone_model::{
    AudioFormat, AudioProperties, DeviceId, EmbeddedKeyBpm, HostId, MetadataField, OpId,
    QualityReport, QualityVerdict, RemoteTrackId, RemoteVibeId, ReviewStatus, Secret, TrackId,
    TrackTags, VibeId, VibePath,
};

struct Host {
    lib: Library,
    track: TrackId,
    next_op: u32,
}

const NOW_ON_DEVICE: i64 = 1_000_000_000;

fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("fits")
}

impl Host {
    fn new() -> Self {
        let lib = Library::open_in_memory().expect("library");
        let track = lib
            .upsert_scanned(&ScannedTrack {
                path: "/m/a.flac".to_owned(),
                file_size: 1,
                modified_at: 1,
                audio_hash: Some("a".to_owned()),
                properties: AudioProperties {
                    format: Some(AudioFormat::Flac),
                    sample_rate_hz: Some(44_100),
                    bit_depth: Some(16),
                    channels: Some(2),
                    bitrate_kbps: None,
                    duration_ms: Some(1),
                },
                tags: TrackTags::default(),
                embedded: EmbeddedKeyBpm::default(),
            })
            .expect("track")
            .0;
        lib.save_quality_report(
            track,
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
        Self {
            lib,
            track,
            next_op: 0,
        }
    }

    fn vibe(&self, name: &str) -> VibeId {
        self.lib
            .create_vibe(&VibePath::parse(name).expect("path"))
            .expect("vibe")
            .id
    }

    /// Delivers `op` now, for an edit made `age_ms` ago, from a device that has
    /// sent nothing else.
    fn send(&mut self, op: CompanionOp, age_ms: i64) -> OpsBatchResponse {
        let device = format!("device-{}", self.next_op);
        self.send_from(&device, op, age_ms)
    }

    fn send_from(&mut self, device: &str, op: CompanionOp, age_ms: i64) -> OpsBatchResponse {
        self.next_op += 1;
        apply_ops(
            &mut self.lib,
            &DeviceId::new(device),
            &OpsBatchRequest {
                sent_at: NOW_ON_DEVICE,
                ops: vec![CompanionOpEnvelope {
                    op_id: OpId::new(format!("op-{}", self.next_op)),
                    created_at: NOW_ON_DEVICE - age_ms,
                    op,
                }],
                catalog_epoch: None,
                last_rev: None,
            },
        )
        .expect("apply")
    }

    fn assign(&self, vibe: VibeId, age_ms: i64) -> (CompanionOp, i64) {
        (
            CompanionOp::VibeAssign {
                remote_track_id: RemoteTrackId(self.track.0),
                vibe_slug: "dubs".to_owned(),
                vibe_id: Some(RemoteVibeId(vibe.0)),
            },
            age_ms,
        )
    }

    fn assigned(&self, vibe: VibeId) -> bool {
        self.lib
            .track(self.track)
            .expect("track")
            .vibes
            .contains(&vibe)
    }

    fn title(&self) -> Option<String> {
        self.lib
            .field_value(self.track, MetadataField::Title)
            .expect("field")
            .value
    }

    fn review(&self) -> ReviewStatus {
        self.lib
            .track(self.track)
            .expect("track")
            .quality
            .expect("report")
            .review
    }
}

fn unassign(host: &Host, vibe: VibeId) -> CompanionOp {
    CompanionOp::VibeUnassign {
        remote_track_id: RemoteTrackId(host.track.0),
        vibe_slug: "dubs".to_owned(),
        vibe_id: Some(RemoteVibeId(vibe.0)),
    }
}

fn set_title(host: &Host, value: &str) -> CompanionOp {
    CompanionOp::SetFieldOverride {
        remote_track_id: RemoteTrackId(host.track.0),
        field: MetadataField::Title,
        value: Some(value.to_owned()),
    }
}

fn clear_title(host: &Host) -> CompanionOp {
    CompanionOp::ClearFieldOverride {
        remote_track_id: RemoteTrackId(host.track.0),
        field: MetadataField::Title,
    }
}

fn review(host: &Host, status: ReviewStatus) -> CompanionOp {
    CompanionOp::SetReview {
        remote_track_id: RemoteTrackId(host.track.0),
        review: status,
    }
}

// An edit made at T=100 that arrives at T=300 must not beat another device's
// edit made at T=200 that arrives at T=310. Ages stand in for the times, with
// a wide gap (20 s; midpoint 10 s from each) so CI scheduling jitter between
// sends cannot invert them, while staying newer than 60 s setup edits.
const MADE_FIRST: i64 = 30_000;
const MADE_LATER: i64 = 10_000;

#[test]
fn a_later_vibe_unassign_beats_an_earlier_assign_that_arrived_first() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    let (assign, age) = host.assign(vibe, MADE_FIRST);
    assert_eq!(host.send(assign, age).applied.len(), 1);
    assert!(host.assigned(vibe));

    let response = host.send(unassign(&host, vibe), MADE_LATER);
    assert_eq!(response.applied.len(), 1, "{:?}", response.skipped);
    assert!(!host.assigned(vibe), "the later edit wins");
}

#[test]
fn an_earlier_assign_that_arrives_after_a_later_unassign_is_refused() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    // Assigned here a minute ago.
    host.lib
        .assign_vibe_at(&[host.track], vibe, now_ms() - 60_000)
        .expect("assign");
    host.send(unassign(&host, vibe), MADE_LATER);
    assert!(!host.assigned(vibe));

    let (assign, age) = host.assign(vibe, MADE_FIRST);
    let response = host.send(assign, age);
    assert_eq!(response.skipped.len(), 1, "stale edit refused");
    assert!(!host.assigned(vibe), "and the removal stands");
}

#[test]
fn an_earlier_unassign_that_arrives_after_a_later_assign_is_refused() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    let (assign, age) = host.assign(vibe, MADE_LATER);
    host.send(assign, age);
    let response = host.send(unassign(&host, vibe), MADE_FIRST);
    assert_eq!(response.skipped.len(), 1);
    assert!(host.assigned(vibe));
}

#[test]
fn an_unassign_for_a_pair_that_was_never_assigned_still_blocks_an_older_assign() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    host.send(unassign(&host, vibe), MADE_LATER);
    let (assign, age) = host.assign(vibe, MADE_FIRST);
    assert_eq!(host.send(assign, age).skipped.len(), 1);
    assert!(!host.assigned(vibe));
}

#[test]
fn the_host_stores_the_time_the_edit_was_made_not_when_it_arrived() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    let before = now_ms();
    let (assign, age) = host.assign(vibe, 60_000);
    host.send(assign, age);
    host.send(set_title(&host, "Old"), 60_000);
    host.send(review(&host, ReviewStatus::VerifiedOk), 60_000);
    host.send(unassign(&host, vibe), 50_000);
    // Arrival fell between `before` and `now_ms()`, so the stored edit time
    // must lie within `[before - age, now_ms() - age]` rather than at arrival.
    let made = |at: Option<i64>, age: i64| {
        let at = at.expect("time");
        at >= before - age && at <= now_ms() - age
    };
    let title = |host: &Host| {
        host.lib
            .field_override_changed_at(host.track, MetadataField::Title)
            .expect("t")
    };
    assert!(made(
        host.lib.vibe_pair_changed_at(host.track, vibe).expect("t"),
        50_000
    ));
    assert!(made(title(&host), 60_000));
    assert!(made(
        host.lib.review_changed_at(host.track).expect("t"),
        60_000
    ));
    host.send(clear_title(&host), 40_000);
    assert!(made(title(&host), 40_000));
    host.send(review(&host, ReviewStatus::Unreviewed), 40_000);
    assert!(made(
        host.lib.review_changed_at(host.track).expect("t"),
        40_000
    ));
}

#[test]
fn a_later_override_clear_beats_an_earlier_set_that_arrived_first() {
    let mut host = Host::new();
    host.send(set_title(&host, "From the phone"), MADE_FIRST);
    assert_eq!(host.title().as_deref(), Some("From the phone"));
    let response = host.send(clear_title(&host), MADE_LATER);
    assert_eq!(response.applied.len(), 1, "{:?}", response.skipped);
    assert_eq!(host.title(), None, "cleared: the file's value shows again");
}

#[test]
fn an_older_override_set_cannot_bring_back_a_cleared_value() {
    let mut host = Host::new();
    host.lib
        .set_user_field_at(host.track, MetadataField::Title, Some("Mine"), 1)
        .expect("set");
    // The Mac clears it (a plain library call, stamped by the trigger), then a
    // phone that was offline sends the edit it made before that.
    host.lib
        .clear_field_override(host.track, MetadataField::Title)
        .expect("clear");
    let response = host.send(set_title(&host, "Stale"), 60_000);
    assert_eq!(response.skipped.len(), 1, "no resurrection");
    assert_eq!(host.title(), None);
}

#[test]
fn a_newer_set_after_a_clear_is_accepted_and_the_tombstone_goes() {
    let mut host = Host::new();
    host.send(clear_title(&host), MADE_FIRST);
    let response = host.send(set_title(&host, "New"), MADE_LATER);
    assert_eq!(response.applied.len(), 1);
    assert_eq!(host.title().as_deref(), Some("New"));
}

#[test]
fn a_later_review_reset_beats_an_earlier_verify_that_arrived_first() {
    let mut host = Host::new();
    host.send(review(&host, ReviewStatus::VerifiedOk), MADE_FIRST);
    assert_eq!(host.review(), ReviewStatus::VerifiedOk);
    let response = host.send(review(&host, ReviewStatus::Unreviewed), MADE_LATER);
    assert_eq!(response.applied.len(), 1, "{:?}", response.skipped);
    assert_eq!(host.review(), ReviewStatus::Unreviewed);
}

#[test]
fn an_older_verify_cannot_undo_a_later_reset() {
    let mut host = Host::new();
    host.send(review(&host, ReviewStatus::VerifiedOk), 60_000);
    host.send(review(&host, ReviewStatus::Unreviewed), MADE_LATER);
    // `reviewed_at` is empty for Unreviewed, so without a time of its own the
    // reset would lose to any older verify.
    let response = host.send(review(&host, ReviewStatus::ReplaceWanted), MADE_FIRST);
    assert_eq!(response.skipped.len(), 1);
    assert_eq!(host.review(), ReviewStatus::Unreviewed);
}

#[test]
fn a_desktop_review_made_here_beats_an_older_phone_edit() {
    let mut host = Host::new();
    host.lib
        .set_review(host.track, ReviewStatus::ReplaceWanted)
        .expect("review");
    let response = host.send(review(&host, ReviewStatus::VerifiedOk), 60_000);
    assert_eq!(response.skipped.len(), 1);
    assert_eq!(host.review(), ReviewStatus::ReplaceWanted);
}

#[test]
fn ops_name_a_vibe_by_id_so_a_rename_does_not_lose_them() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    host.lib
        .rename_vibe(vibe, &VibePath::parse("Rollers").expect("path"))
        .expect("rename");
    // The phone queued this before it saw the rename, so it says "dubs".
    let (assign, age) = host.assign(vibe, 1_000);
    assert_eq!(host.send(assign, age).applied.len(), 1);
    assert!(host.assigned(vibe));

    // An older host or phone that only knows the slug still works.
    let by_slug = CompanionOp::VibeAssign {
        remote_track_id: RemoteTrackId(host.track.0),
        vibe_slug: "rollers".to_owned(),
        vibe_id: None,
    };
    assert_eq!(host.send(by_slug, 500).applied.len(), 1);
}

#[test]
fn a_deleted_vibe_wins_over_an_assign_made_after_the_delete_by_the_clock() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    host.lib.delete_vibe(vibe).expect("delete");
    let (assign, age) = host.assign(vibe, 10);
    let response = host.send(assign, age);
    assert_eq!(response.skipped.len(), 1);
    assert!(
        response.skipped[0].reason.contains("deleted"),
        "{:?}",
        response.skipped
    );
    // An unassign from a Vibe that is gone has nothing to do, and is not an error.
    assert_eq!(host.send(unassign(&host, vibe), 10).applied.len(), 1);
}

#[test]
fn a_new_vibe_never_takes_over_a_deleted_vibes_id() {
    let mut host = Host::new();
    let old = host.vibe("Dubs");
    host.lib.delete_vibe(old).expect("delete");
    let new = host.vibe("Rollers");
    // An offline phone still means the old Vibe.
    let (assign, age) = host.assign(old, 10);
    assert_eq!(host.send(assign, age).skipped.len(), 1);
    assert!(
        !host.assigned(new),
        "the edit must not land in an unrelated Vibe"
    );
}

#[test]
fn deleting_a_vibe_or_a_track_leaves_no_tombstones() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    host.send(set_title(&host, "x"), 5_000);
    let (assign, age) = host.assign(vibe, 5_000);
    host.send(assign, age);
    host.lib.delete_vibe(vibe).expect("delete vibe");
    assert_eq!(
        host.lib.vibe_pair_changed_at(host.track, vibe).expect("t"),
        None
    );
    host.lib.forget_track(host.track).expect("forget");
    assert_eq!(
        host.lib
            .field_override_changed_at(host.track, MetadataField::Title)
            .expect("t"),
        None
    );
}

#[test]
fn resending_an_op_does_not_apply_it_twice() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    let envelope = CompanionOpEnvelope {
        op_id: OpId::new("same"),
        created_at: NOW_ON_DEVICE - 1000,
        op: host.assign(vibe, 0).0,
    };
    let batch = OpsBatchRequest {
        sent_at: NOW_ON_DEVICE,
        ops: vec![envelope],
        catalog_epoch: None,
        last_rev: None,
    };
    apply_ops(&mut host.lib, &DeviceId::new("device"), &batch).expect("first");
    host.lib
        .unassign_vibe(&[host.track], vibe)
        .expect("unassign");
    let second = apply_ops(&mut host.lib, &DeviceId::new("device"), &batch).expect("second");
    assert_eq!(second.applied, [OpId::new("same")]);
    assert!(!host.assigned(vibe), "the repeat changed nothing");
}

#[test]
fn a_devices_own_later_edit_wins_even_if_its_earlier_one_was_slow_to_arrive() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    // The phone assigns and sends at once, but the request takes 5 seconds to
    // get through, so the host takes the edit for one made just now. The phone
    // unassigned a second after that first edit, and sends it without delay.
    let (assign, _) = host.assign(vibe, 0);
    assert_eq!(host.send_from("phone", assign, 0).applied.len(), 1);
    let response = host.send_from("phone", unassign(&host, vibe), 4_000);
    assert_eq!(response.applied.len(), 1, "{:?}", response.skipped);
    assert!(!host.assigned(vibe));

    host.send_from("phone", set_title(&host, "First"), 0);
    host.send_from("phone", set_title(&host, "Second"), 4_000);
    assert_eq!(host.title().as_deref(), Some("Second"));
    host.send_from("phone", clear_title(&host), 8_000);
    assert_eq!(host.title(), None);

    host.send_from("phone", review(&host, ReviewStatus::VerifiedOk), 0);
    host.send_from("phone", review(&host, ReviewStatus::Unreviewed), 4_000);
    assert_eq!(host.review(), ReviewStatus::Unreviewed);

    // It does not make the phone's edits newer than they are: another device's
    // edit in between still wins, and so does one made here.
    assert_eq!(host.send(set_title(&host, "Mac"), 0).applied.len(), 1);
    let response = host.send_from("phone", set_title(&host, "Third"), 4_000);
    assert_eq!(response.skipped.len(), 1);
    host.lib
        .set_review(host.track, ReviewStatus::ReplaceWanted)
        .expect("review here");
    let response = host.send_from("phone", review(&host, ReviewStatus::VerifiedOk), 4_000);
    assert_eq!(response.skipped.len(), 1);
}

#[test]
fn edits_arriving_at_the_same_moment_still_resolve_by_time() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("library.sqlite");
    let setup = Library::open(&path).expect("library");
    let tracks: Vec<TrackId> = (0..150)
        .map(|n| {
            setup
                .upsert_scanned(&ScannedTrack {
                    path: format!("/m/{n}.flac"),
                    file_size: 1,
                    modified_at: 1,
                    audio_hash: None,
                    properties: AudioProperties::default(),
                    tags: TrackTags::default(),
                    embedded: EmbeddedKeyBpm::default(),
                })
                .expect("track")
                .0
        })
        .collect();
    let vibe = setup
        .create_vibe(&VibePath::parse("Dubs").expect("path"))
        .expect("vibe")
        .id;

    let start = std::sync::Barrier::new(2);
    let send_all = |device: &str, age_ms: i64, assign: bool| {
        let mut lib = Library::open(&path).expect("library");
        for track in &tracks {
            let remote_track_id = RemoteTrackId(track.0);
            let (vibe_slug, vibe_id) = ("dubs".to_owned(), Some(RemoteVibeId(vibe.0)));
            let op = if assign {
                CompanionOp::VibeAssign {
                    remote_track_id,
                    vibe_slug,
                    vibe_id,
                }
            } else {
                CompanionOp::VibeUnassign {
                    remote_track_id,
                    vibe_slug,
                    vibe_id,
                }
            };
            start.wait();
            apply_ops(
                &mut lib,
                &DeviceId::new(device),
                &OpsBatchRequest {
                    sent_at: NOW_ON_DEVICE,
                    ops: vec![CompanionOpEnvelope {
                        op_id: OpId::new(format!("{device}-{}", track.0)),
                        created_at: NOW_ON_DEVICE - age_ms,
                        op,
                    }],
                    catalog_epoch: None,
                    last_rev: None,
                },
            )
            .expect("apply");
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| send_all("phone", 60_000, true));
        scope.spawn(|| send_all("mac", 30_000, false));
    });
    assert_eq!(
        setup.tracks_in_vibe(vibe).expect("members"),
        [],
        "the unassign was made later for every track"
    );
}

#[test]
fn a_removal_is_remembered_however_long_ago_it_was() {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    host.send(unassign(&host, vibe), 100 * DAY);
    host.send(clear_title(&host), 100 * DAY);
    // A phone that was in a drawer for months sends what it queued before that.
    let (assign, age) = host.assign(vibe, 110 * DAY);
    assert_eq!(host.send(assign, age).skipped.len(), 1);
    let response = host.send(set_title(&host, "Old"), 110 * DAY);
    assert_eq!(response.skipped.len(), 1);
}

#[test]
fn an_edit_for_a_removed_track_never_lands_on_another() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    let old = host.track;
    host.lib.forget_track(old).expect("forget");
    let new = host
        .lib
        .upsert_scanned(&ScannedTrack {
            path: "/m/other.flac".to_owned(),
            file_size: 1,
            modified_at: 1,
            audio_hash: None,
            properties: AudioProperties::default(),
            tags: TrackTags::default(),
            embedded: EmbeddedKeyBpm::default(),
        })
        .expect("track")
        .0;
    let (assign, age) = host.assign(vibe, 10);
    assert_eq!(host.send(assign, age).skipped.len(), 1);
    assert_ne!(old, new, "SQLite would have reused the id");
    assert!(host.lib.track(new).expect("track").vibes.is_empty());
}

#[test]
fn a_delete_from_before_a_restore_never_removes_a_vibe_by_its_name() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    let batch = OpsBatchRequest {
        sent_at: NOW_ON_DEVICE,
        ops: vec![CompanionOpEnvelope {
            op_id: OpId::new("stale"),
            created_at: NOW_ON_DEVICE,
            op: CompanionOp::VibeDelete {
                slug: "dubs".to_owned(),
                vibe_id: Some(RemoteVibeId(vibe.0)),
            },
        }],
        catalog_epoch: Some("an-earlier-epoch".to_owned()),
        last_rev: Some(1),
    };
    let kept = apply_ops(&mut host.lib, &DeviceId::new("phone"), &batch).expect("apply");
    let left = host.lib.vibes().expect("vibes").len();
    assert_eq!((kept.skipped.len(), left), (1, 1), "{kept:?}");
    assert!(
        kept.skipped[0].reason.contains("restored"),
        "{:?}",
        kept.skipped[0]
    );
}

#[test]
fn a_delete_from_the_current_epoch_removes_the_vibe() {
    let mut host = Host::new();
    let vibe = host.vibe("Dubs");
    let epoch = host
        .lib
        .companion_server()
        .companion_catalog_epoch()
        .expect("epoch");
    let batch = OpsBatchRequest {
        sent_at: NOW_ON_DEVICE,
        ops: vec![CompanionOpEnvelope {
            op_id: OpId::new("current"),
            created_at: NOW_ON_DEVICE,
            op: CompanionOp::VibeDelete {
                slug: "dubs".to_owned(),
                vibe_id: Some(RemoteVibeId(vibe.0)),
            },
        }],
        catalog_epoch: Some(epoch),
        last_rev: Some(1),
    };
    let response = apply_ops(&mut host.lib, &DeviceId::new("phone"), &batch).expect("apply");
    assert_eq!(response.applied, [OpId::new("current")]);
    assert!(host.lib.vibes().expect("vibes").is_empty());
}

#[test]
fn an_older_edit_that_asks_for_what_is_there_is_not_turned_down() {
    let mut host = Host::new();
    let dubs = host.vibe("Dubs");
    let rollers = host.vibe("Rollers");
    let (assign, _) = host.assign(dubs, 0);
    // Each edit is made later by one device, then arrives from another that
    // made it first.
    let edits = [
        set_title(&host, "Same"),
        assign,
        unassign(&host, rollers),
        review(&host, ReviewStatus::VerifiedOk),
        clear_title(&host),
    ];
    for op in edits {
        assert_eq!(host.send(op.clone(), MADE_LATER).applied.len(), 1);
        let padded = match &op {
            CompanionOp::SetFieldOverride { .. } => set_title(&host, " Same "),
            _ => op.clone(),
        };
        let response = host.send(padded, MADE_FIRST);
        assert_eq!(response.applied.len(), 1, "{op:?}: {:?}", response.skipped);
    }
    // The newer time stays: an edit made in between is still too old.
    let between = i64::midpoint(MADE_FIRST, MADE_LATER);
    assert_eq!(
        host.send(set_title(&host, "Between"), between)
            .skipped
            .len(),
        1
    );
    assert_eq!(host.title(), None);
    assert_eq!(host.review(), ReviewStatus::VerifiedOk);
    assert!(host.assigned(dubs) && !host.assigned(rollers));
}

#[test]
fn renaming_a_vibe_the_host_never_had_is_not_an_error() {
    let mut host = Host::new();
    let rename = |vibe_id| CompanionOp::VibeRename {
        old_slug: "mine".to_owned(),
        new_path: "Still Mine".to_owned(),
        vibe_id,
    };
    let response = host.send(rename(None), 0);
    assert_eq!(response.applied.len(), 1, "{:?}", response.skipped);
    assert!(host.lib.vibes().expect("vibes").is_empty());
    // One the host did have, and that is gone, is worth telling the user.
    assert_eq!(
        host.send(rename(Some(RemoteVibeId(99))), 0).skipped.len(),
        1
    );
    // And a rename by name still works, for a Vibe created just before.
    host.vibe("Mine");
    assert_eq!(host.send(rename(None), 0).applied.len(), 1);
    assert_eq!(
        host.lib.vibes().expect("vibes")[0].path.to_string(),
        "Still Mine"
    );
}

/// The Vibe names of the one track a phone has from `host`.
fn vibes_of_track_from(phone: &Library, host: &str) -> Vec<String> {
    let track = phone
        .companion_client()
        .companion_track_by_remote_id(&HostId::new(host), RemoteTrackId(1))
        .expect("query")
        .expect("track")
        .track_id;
    phone
        .track(track)
        .expect("track")
        .vibes
        .into_iter()
        .map(|id| phone.vibe(id).expect("vibe").path.to_string())
        .collect()
}

#[test]
fn two_hosts_with_a_vibe_of_the_same_name_do_not_take_it_from_each_other() {
    let (mac, pi) = (Host::new(), Host::new());
    let mut phone = Library::open_in_memory().expect("phone");
    let sync = |phone: &mut Library, name: &str, host: &Host| {
        let catalog = export_catalog(&host.lib, &HostId::new(name), 0).expect("catalog");
        import_catalog(phone, &HostId::new(name), &catalog).expect("import");
    };
    for (name, host) in [("mac", &mac), ("pi", &pi)] {
        host.vibe("Padding");
        let dubs = host.vibe("Dubs");
        host.lib.assign_vibe(&[host.track], dubs).expect("assign");
        phone
            .companion_client()
            .upsert_companion_host(
                &HostId::new(name),
                name,
                "http://host",
                &Secret::new("token"),
            )
            .expect("host");
        sync(&mut phone, name, host);
    }
    phone
        .companion_client()
        .pin_companion_vibe(&HostId::new("mac"), "dubs")
        .expect("pin");
    phone
        .companion_client()
        .pin_companion_vibe(&HostId::new("pi"), "dubs")
        .expect("pin");
    let map = |phone: &Library, host: &str| {
        phone
            .companion_client()
            .companion_vibe_map(&HostId::new(host))
            .expect("map")
    };
    assert_eq!(map(&phone, "mac"), map(&phone, "pi"), "one Vibe, two hosts");
    assert_eq!(map(&phone, "mac").len(), 2);

    // Renamed on one host, it is another Vibe from then on.
    let dubs = mac.vibe("Dubs");
    mac.lib
        .rename_vibe(dubs, &VibePath::parse("Steppers").expect("path"))
        .expect("rename");
    for _ in 0..2 {
        sync(&mut phone, "mac", &mac);
        sync(&mut phone, "pi", &pi);
        assert_eq!(vibes_of_track_from(&phone, "mac"), ["Steppers"]);
        assert_eq!(vibes_of_track_from(&phone, "pi"), ["Dubs"]);
    }
    let pins = |host: &str| -> Vec<String> {
        let pins = phone
            .companion_client()
            .list_pinned_companion_vibes(&HostId::new(host))
            .expect("pins");
        pins.into_iter().map(|pin| pin.vibe_slug).collect()
    };
    assert_eq!(
        (pins("mac"), pins("pi")),
        (vec!["steppers".into()], vec!["dubs".into()])
    );

    // Deleted on one host, the other's stays, even without a track in it.
    for host in [&mac, &pi] {
        assert_eq!(host.lib.vibes().expect("vibes").len(), 2);
    }
    let padding = mac.vibe("Padding");
    mac.lib.delete_vibe(padding).expect("delete");
    sync(&mut phone, "mac", &mac);
    assert_eq!(map(&phone, "pi").len(), 2, "the Pi still has Padding");
}
