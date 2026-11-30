-- Key and BPM beyond the standard tags.
--
-- The embedded_* columns hold what a scan found in the file outside the
-- standard tags (Mixed In Key's data, Serato's analysis tags, TXXX frames),
-- with the source of each value.
--
-- dj_key_bpm holds what each DJ app's own library says, replaced wholesale
-- on each import from that app.

ALTER TABLE tracks ADD COLUMN embedded_bpm REAL;
ALTER TABLE tracks ADD COLUMN embedded_bpm_source TEXT;
ALTER TABLE tracks ADD COLUMN embedded_key TEXT;
ALTER TABLE tracks ADD COLUMN embedded_key_source TEXT;

CREATE TABLE dj_key_bpm (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    source TEXT NOT NULL,
    bpm REAL,
    musical_key TEXT,
    imported_at INTEGER NOT NULL,
    PRIMARY KEY (track_id, source)
) WITHOUT ROWID;

CREATE INDEX dj_key_bpm_source ON dj_key_bpm (source);
