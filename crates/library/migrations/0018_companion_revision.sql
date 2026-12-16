-- Companion sync: a catalog revision that can't miss a change, and what the
-- phone needs to follow desktop renames, deletes, and re-analysis.
--
-- Triggers bump the revision for every write to a table the catalog is built
-- from, so scans, audits, accepted suggestions, and CLI edits all reach the
-- phone without each call site having to remember to.

CREATE TABLE companion_revision (
    id  INTEGER PRIMARY KEY CHECK (id = 1),
    rev INTEGER NOT NULL
) STRICT;

INSERT INTO companion_revision (id, rev) VALUES (1, 1);

CREATE TRIGGER companion_rev_tracks_insert AFTER INSERT ON tracks BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_tracks_update AFTER UPDATE ON tracks BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_tracks_delete AFTER DELETE ON tracks BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

CREATE TRIGGER companion_rev_vibes_insert AFTER INSERT ON vibes BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_vibes_update AFTER UPDATE ON vibes BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_vibes_delete AFTER DELETE ON vibes BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

CREATE TRIGGER companion_rev_track_vibes_insert AFTER INSERT ON track_vibes BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_track_vibes_update AFTER UPDATE ON track_vibes BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_track_vibes_delete AFTER DELETE ON track_vibes BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

CREATE TRIGGER companion_rev_quality_reports_insert AFTER INSERT ON quality_reports BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_quality_reports_update AFTER UPDATE ON quality_reports BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_quality_reports_delete AFTER DELETE ON quality_reports BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

CREATE TRIGGER companion_rev_loudness_reports_insert AFTER INSERT ON loudness_reports BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_loudness_reports_update AFTER UPDATE ON loudness_reports BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_loudness_reports_delete AFTER DELETE ON loudness_reports BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

CREATE TRIGGER companion_rev_waveforms_insert AFTER INSERT ON waveforms BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_waveforms_update AFTER UPDATE ON waveforms BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_waveforms_delete AFTER DELETE ON waveforms BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

CREATE TRIGGER companion_rev_track_field_overrides_insert AFTER INSERT ON track_field_overrides BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_track_field_overrides_update AFTER UPDATE ON track_field_overrides BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_track_field_overrides_delete AFTER DELETE ON track_field_overrides BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

CREATE TRIGGER companion_rev_dj_key_bpm_insert AFTER INSERT ON dj_key_bpm BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_dj_key_bpm_update AFTER UPDATE ON dj_key_bpm BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_dj_key_bpm_delete AFTER DELETE ON dj_key_bpm BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

CREATE TRIGGER companion_rev_analyzed_key_bpm_insert AFTER INSERT ON analyzed_key_bpm BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_analyzed_key_bpm_update AFTER UPDATE ON analyzed_key_bpm BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_analyzed_key_bpm_delete AFTER DELETE ON analyzed_key_bpm BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

-- Which desktop Vibe a phone's Vibe came from, so a rename on the desktop
-- renames it here and a delete removes it.
CREATE TABLE companion_vibes (
    vibe_id        INTEGER PRIMARY KEY REFERENCES vibes (id) ON DELETE CASCADE,
    host_id        TEXT NOT NULL REFERENCES companion_hosts (host_id) ON DELETE CASCADE,
    remote_vibe_id INTEGER NOT NULL,
    UNIQUE (host_id, remote_vibe_id)
) STRICT;

-- Offline pins are kept by slug, so they follow the Vibe when it is renamed
-- (including the temporary slug a rename passes through) and go with it.
CREATE TRIGGER companion_pins_follow_rename AFTER UPDATE OF slug ON vibes BEGIN
    UPDATE OR REPLACE companion_pinned_vibes SET vibe_slug = NEW.slug
    WHERE vibe_slug = OLD.slug;
END;

CREATE TRIGGER companion_pins_follow_delete AFTER DELETE ON vibes BEGIN
    DELETE FROM companion_pinned_vibes WHERE vibe_slug = OLD.slug;
END;

-- When the desktop computed the waveform this phone last saw in the catalog.
-- A different time means a cached waveform is out of date.
ALTER TABLE companion_tracks ADD COLUMN remote_waveform_at INTEGER;
