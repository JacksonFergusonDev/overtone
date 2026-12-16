-- A local edit clears the remembered remote device author for that item.
-- Without this, a local edit made in the same millisecond as a device's edit
-- leaves the device's (device_id, edited_at) row matching the new timestamp,
-- so a later, older op from that same device is mistaken for a continuation of
-- its own edit and overwrites the local change.
--
-- Remote ops call `set_companion_edit_author` right after applying the change
-- in the same transaction, so they still record their own device ID.

CREATE TRIGGER IF NOT EXISTS track_vibes_clear_author_on_insert AFTER INSERT ON track_vibes
BEGIN
    DELETE FROM companion_edit_authors
    WHERE track_id = NEW.track_id AND what = 'vibe:' || NEW.vibe_id;
END;

CREATE TRIGGER IF NOT EXISTS track_vibes_clear_author_on_delete AFTER DELETE ON track_vibes
BEGIN
    DELETE FROM companion_edit_authors
    WHERE track_id = OLD.track_id AND what = 'vibe:' || OLD.vibe_id;
END;

CREATE TRIGGER IF NOT EXISTS field_override_clear_author_on_insert AFTER INSERT ON track_field_overrides
BEGIN
    DELETE FROM companion_edit_authors
    WHERE track_id = NEW.track_id AND what = 'field:' || NEW.field;
END;

CREATE TRIGGER IF NOT EXISTS field_override_clear_author_on_update AFTER UPDATE ON track_field_overrides
BEGIN
    DELETE FROM companion_edit_authors
    WHERE track_id = NEW.track_id AND what = 'field:' || NEW.field;
END;

CREATE TRIGGER IF NOT EXISTS field_override_clear_author_on_delete AFTER DELETE ON track_field_overrides
BEGIN
    DELETE FROM companion_edit_authors
    WHERE track_id = OLD.track_id AND what = 'field:' || OLD.field;
END;

CREATE TRIGGER IF NOT EXISTS quality_reports_clear_author_on_review AFTER UPDATE OF review ON quality_reports
BEGIN
    DELETE FROM companion_edit_authors
    WHERE track_id = NEW.track_id AND what = 'review';
END;
