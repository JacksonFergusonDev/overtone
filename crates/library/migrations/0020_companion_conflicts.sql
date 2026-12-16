-- Several devices editing one library: every edit needs a time that survives
-- a delete, and ids that stay unique for ever.
--
-- Times are the server's clock. A trigger records when a row changed on this
-- machine. The code that applies a device's edit then writes the edit's own
-- time over it (the time the edit was made, placed on this clock), so an edit
-- made earlier but synced later does not beat one made later.

-- When a track was removed from a Vibe. `track_vibes.added_at` is the time of
-- the assignment, so a pair's last change is the later of the two.
-- No foreign keys: a track or Vibe being deleted must not be blocked by them.
CREATE TABLE track_vibe_tombstones (
    track_id   INTEGER NOT NULL,
    vibe_id    INTEGER NOT NULL,
    removed_at INTEGER NOT NULL,
    PRIMARY KEY (track_id, vibe_id)
) STRICT, WITHOUT ROWID;

-- When a field override was cleared. `track_field_overrides.set_at` is the
-- time of the last set.
CREATE TABLE field_override_tombstones (
    track_id   INTEGER NOT NULL,
    field      TEXT NOT NULL,
    cleared_at INTEGER NOT NULL,
    PRIMARY KEY (track_id, field)
) STRICT, WITHOUT ROWID;

-- Which device last edited a thing, and the time that was stored for it. A
-- device's edits are placed on this clock by when they arrive, so a slow
-- request can make one look later than the next edit from the same device.
-- The device's own order is right, and this is how the host knows it.
-- `what` is 'vibe:<id>', 'field:<name>', or 'review'.
CREATE TABLE companion_edit_authors (
    track_id  INTEGER NOT NULL,
    what      TEXT NOT NULL,
    device_id TEXT NOT NULL,
    edited_at INTEGER NOT NULL,
    PRIMARY KEY (track_id, what)
) STRICT, WITHOUT ROWID;

-- A removal leaves a tombstone, kept for as long as the track and the Vibe are:
-- a phone can come back after any time with an older edit. When the track or
-- Vibe is itself deleted, the rows go by cascade and fire this trigger too,
-- but they need no tombstone, because an edit for a deleted track or Vibe is
-- refused anyway. The parent's delete trigger (`vibes_drop_tombstones`, `tracks_drop_tombstones`) removes
-- them. Checking in this trigger that the parent still exists does not work:
-- it still does while the cascade runs.
CREATE TRIGGER track_vibes_tombstone AFTER DELETE ON track_vibes
BEGIN
    INSERT OR REPLACE INTO track_vibe_tombstones (track_id, vibe_id, removed_at)
    VALUES (OLD.track_id, OLD.vibe_id, CAST(unixepoch('subsec') * 1000 AS INTEGER));
END;

CREATE TRIGGER track_vibes_clear_tombstone AFTER INSERT ON track_vibes
BEGIN
    DELETE FROM track_vibe_tombstones
    WHERE track_id = NEW.track_id AND vibe_id = NEW.vibe_id;
END;

CREATE TRIGGER vibes_drop_tombstones AFTER DELETE ON vibes
BEGIN
    DELETE FROM track_vibe_tombstones WHERE vibe_id = OLD.id;
    DELETE FROM companion_edit_authors WHERE what = 'vibe:' || OLD.id;
END;

CREATE TRIGGER field_override_tombstone AFTER DELETE ON track_field_overrides
BEGIN
    INSERT OR REPLACE INTO field_override_tombstones (track_id, field, cleared_at)
    VALUES (OLD.track_id, OLD.field, CAST(unixepoch('subsec') * 1000 AS INTEGER));
END;

CREATE TRIGGER field_override_clear_tombstone AFTER INSERT ON track_field_overrides
BEGIN
    DELETE FROM field_override_tombstones
    WHERE track_id = NEW.track_id AND field = NEW.field;
END;

CREATE TRIGGER tracks_drop_tombstones AFTER DELETE ON tracks
BEGIN
    DELETE FROM track_vibe_tombstones WHERE track_id = OLD.id;
    DELETE FROM field_override_tombstones WHERE track_id = OLD.id;
    DELETE FROM companion_edit_authors WHERE track_id = OLD.id;
END;

-- When the review last changed. `reviewed_at` is NULL for Unreviewed, so a
-- reset had no time.
ALTER TABLE quality_reports ADD COLUMN review_changed_at INTEGER;
UPDATE quality_reports SET review_changed_at = reviewed_at WHERE reviewed_at IS NOT NULL;

CREATE TRIGGER quality_reports_review_changed AFTER UPDATE OF review ON quality_reports
WHEN NEW.review IS NOT OLD.review
BEGIN
    UPDATE quality_reports
    SET review_changed_at = CAST(unixepoch('subsec') * 1000 AS INTEGER)
    WHERE track_id = NEW.track_id;
END;

-- Vibe ids are never reused. A SQLite rowid is the largest id plus one, so
-- deleting the newest Vibe and creating another would hand the new Vibe the old
-- one's id, and an offline device's edit for the old Vibe would land in it.
CREATE TABLE vibe_id_high_water (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    high INTEGER NOT NULL
) STRICT;

INSERT INTO vibe_id_high_water (id, high) SELECT 1, COALESCE(MAX(id), 0) FROM vibes;

CREATE TRIGGER vibes_high_water AFTER INSERT ON vibes
BEGIN
    UPDATE vibe_id_high_water SET high = max(high, NEW.id) WHERE id = 1;
END;

-- Nor are track ids, for the same reason.
CREATE TABLE track_id_high_water (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    high INTEGER NOT NULL
) STRICT;

INSERT INTO track_id_high_water (id, high) SELECT 1, COALESCE(MAX(id), 0) FROM tracks;

CREATE TRIGGER tracks_high_water AFTER INSERT ON tracks
BEGIN
    UPDATE track_id_high_water SET high = max(high, NEW.id) WHERE id = 1;
END;

-- The catalog epoch the host last synced with. A new epoch (a restored backup
-- or a new database) means revision numbers can't be compared, so the next
-- sync takes a full catalog.
ALTER TABLE companion_hosts ADD COLUMN catalog_epoch TEXT;

-- Edits a host did not apply, kept for 30 days so they are not lost without a
-- trace.
CREATE TABLE companion_rejected_ops (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    host_id     TEXT NOT NULL,
    op_id       TEXT NOT NULL,
    kind        TEXT NOT NULL,
    payload     TEXT NOT NULL,
    reason      TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    rejected_at INTEGER NOT NULL
) STRICT;

CREATE INDEX companion_rejected_ops_host ON companion_rejected_ops (host_id, rejected_at);
