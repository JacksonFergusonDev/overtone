-- Store the target remote track ID directly on companion_outbox rows so the
-- library crate does not inspect companion JSON payloads with json_extract.
ALTER TABLE companion_outbox ADD COLUMN remote_track_id INTEGER;

UPDATE companion_outbox
SET remote_track_id = json_extract(payload, '$.remote_track_id')
WHERE json_valid(payload) AND typeof(json_extract(payload, '$.remote_track_id')) = 'integer';

CREATE INDEX companion_outbox_host_track_idx
    ON companion_outbox (host_id, remote_track_id)
    WHERE remote_track_id IS NOT NULL;
