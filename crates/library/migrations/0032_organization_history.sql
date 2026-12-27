-- Library identity keeps recovery from applying one library's row ids to another.
CREATE TABLE library_identity (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    lineage TEXT NOT NULL
) STRICT;
INSERT INTO library_identity (id, lineage) VALUES (1, lower(hex(randomblob(16))));

-- The timeline follows committed writes from the desktop, CLI and companion.
-- The event keeps its labels and values when its source rows are deleted.
CREATE TABLE organization_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    occurred_at INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('vibe', 'membership', 'review', 'override')),
    label TEXT NOT NULL,
    track_path TEXT,
    previous TEXT,
    current TEXT
) STRICT;
CREATE INDEX organization_history_kind ON organization_history(kind, id);

-- The parent row may be gone when its cascaded edits are recorded.
-- Hold the original path just for the duration of the parent deletion.
CREATE TABLE organization_delete_paths (
    kind TEXT NOT NULL,
    id INTEGER NOT NULL,
    path TEXT NOT NULL,
    PRIMARY KEY (kind, id)
) STRICT, WITHOUT ROWID;

CREATE TRIGGER organization_history_track_delete_path BEFORE DELETE ON tracks
BEGIN
    INSERT INTO organization_delete_paths VALUES ('track', OLD.id, OLD.path);
END;

CREATE TRIGGER organization_history_track_clear_path AFTER DELETE ON tracks
BEGIN
    DELETE FROM organization_delete_paths WHERE kind = 'track' AND id = OLD.id;
END;

CREATE TRIGGER organization_history_vibe_delete_path BEFORE DELETE ON vibes
BEGIN
    INSERT INTO organization_delete_paths VALUES ('vibe', OLD.id, OLD.path);
END;

CREATE TRIGGER organization_history_vibe_clear_path AFTER DELETE ON vibes
BEGIN
    DELETE FROM organization_delete_paths WHERE kind = 'vibe' AND id = OLD.id;
END;

CREATE TRIGGER organization_history_vibe_insert AFTER INSERT ON vibes
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'vibe', NEW.path, NULL, NULL, NEW.path);
END;

CREATE TRIGGER organization_history_vibe_update AFTER UPDATE ON vibes
WHEN OLD.path IS NOT NEW.path
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'vibe', NEW.path, NULL, OLD.path, NEW.path);
END;

CREATE TRIGGER organization_history_vibe_delete AFTER DELETE ON vibes
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'vibe', OLD.path, NULL, OLD.path, NULL);
END;

CREATE TRIGGER organization_history_membership_insert AFTER INSERT ON track_vibes
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'membership', COALESCE((SELECT path FROM vibes WHERE id = NEW.vibe_id), 'Vibe #' || NEW.vibe_id), COALESCE((SELECT path FROM tracks WHERE id = NEW.track_id), 'Track #' || NEW.track_id), NULL, 'Assigned');
END;

CREATE TRIGGER organization_history_membership_delete AFTER DELETE ON track_vibes
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'membership', COALESCE((SELECT path FROM vibes WHERE id = OLD.vibe_id), (SELECT path FROM organization_delete_paths WHERE kind = 'vibe' AND id = OLD.vibe_id), 'Vibe #' || OLD.vibe_id), COALESCE((SELECT path FROM tracks WHERE id = OLD.track_id), (SELECT path FROM organization_delete_paths WHERE kind = 'track' AND id = OLD.track_id), 'Track #' || OLD.track_id), 'Assigned', NULL);
END;

CREATE TRIGGER organization_history_review_insert AFTER INSERT ON quality_reports
WHEN NEW.review != 'unreviewed'
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'review', 'Quality review', COALESCE((SELECT path FROM tracks WHERE id = NEW.track_id), 'Track #' || NEW.track_id), NULL, NEW.review);
END;

CREATE TRIGGER organization_history_review_update AFTER UPDATE ON quality_reports
WHEN OLD.review IS NOT NEW.review
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'review', 'Quality review', COALESCE((SELECT path FROM tracks WHERE id = NEW.track_id), 'Track #' || NEW.track_id), OLD.review, NEW.review);
END;

CREATE TRIGGER organization_history_review_delete AFTER DELETE ON quality_reports
WHEN OLD.review != 'unreviewed'
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'review', 'Quality review', COALESCE((SELECT path FROM tracks WHERE id = OLD.track_id), (SELECT path FROM organization_delete_paths WHERE kind = 'track' AND id = OLD.track_id), 'Track #' || OLD.track_id), OLD.review, NULL);
END;

CREATE TRIGGER organization_history_override_insert AFTER INSERT ON track_field_overrides
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'override', NEW.field, COALESCE((SELECT path FROM tracks WHERE id = NEW.track_id), 'Track #' || NEW.track_id), NULL, json_object('value', NEW.value, 'source', NEW.source, 'provider', NEW.provider));
END;

CREATE TRIGGER organization_history_override_update AFTER UPDATE ON track_field_overrides
WHEN OLD.value IS NOT NEW.value OR OLD.source IS NOT NEW.source OR OLD.provider IS NOT NEW.provider OR OLD.provider_ref IS NOT NEW.provider_ref
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'override', NEW.field, COALESCE((SELECT path FROM tracks WHERE id = NEW.track_id), 'Track #' || NEW.track_id), json_object('value', OLD.value, 'source', OLD.source, 'provider', OLD.provider), json_object('value', NEW.value, 'source', NEW.source, 'provider', NEW.provider));
END;

CREATE TRIGGER organization_history_override_delete AFTER DELETE ON track_field_overrides
BEGIN
    INSERT INTO organization_history (occurred_at, kind, label, track_path, previous, current)
    VALUES (CAST(unixepoch('subsec') * 1000 AS INTEGER), 'override', OLD.field, COALESCE((SELECT path FROM tracks WHERE id = OLD.track_id), (SELECT path FROM organization_delete_paths WHERE kind = 'track' AND id = OLD.track_id), 'Track #' || OLD.track_id), json_object('value', OLD.value, 'source', OLD.source, 'provider', OLD.provider), NULL);
END;
