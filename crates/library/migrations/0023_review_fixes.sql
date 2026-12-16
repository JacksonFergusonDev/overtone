-- Which version of the metadata reader last read each track's file. One number
-- for the whole library could not say that a file was skipped (unreadable, still
-- being copied, or on a disk that was not mounted) when a newer reader came, so
-- that file kept its old tags for good.
ALTER TABLE tracks ADD COLUMN reader_version INTEGER NOT NULL DEFAULT 0;
UPDATE tracks SET reader_version = COALESCE(
    (SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'scan.reader_version'), 0);
DELETE FROM settings WHERE key = 'scan.reader_version';

-- A Vibe here can be a Vibe on several hosts. With `vibe_id` alone as the key,
-- syncing with one host took the mapping away from the other.
CREATE TABLE companion_vibes_new (
    vibe_id        INTEGER NOT NULL REFERENCES vibes (id) ON DELETE CASCADE,
    host_id        TEXT NOT NULL REFERENCES companion_hosts (host_id) ON DELETE CASCADE,
    remote_vibe_id INTEGER NOT NULL,
    PRIMARY KEY (host_id, vibe_id),
    UNIQUE (host_id, remote_vibe_id)
) STRICT;
INSERT INTO companion_vibes_new (vibe_id, host_id, remote_vibe_id)
    SELECT vibe_id, host_id, remote_vibe_id FROM companion_vibes;
DROP TABLE companion_vibes;
ALTER TABLE companion_vibes_new RENAME TO companion_vibes;
CREATE INDEX companion_vibes_vibe ON companion_vibes (vibe_id);

-- When an edit was queued, on a clock that setting the time does not move: the
-- milliseconds since the device started, and which start that was. NULL where
-- the system has no such clock.
ALTER TABLE companion_outbox ADD COLUMN boot_id TEXT;
ALTER TABLE companion_outbox ADD COLUMN since_boot_ms INTEGER;
