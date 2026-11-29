-- One structural import check per track: what a strict importer, such as
-- a DJ app's, may refuse in the file. Runs at scan time; kept beside the
-- ffmpeg integrity check, never instead of it.

CREATE TABLE import_checks (
    track_id INTEGER PRIMARY KEY REFERENCES tracks (id) ON DELETE CASCADE,
    -- JSON array of ImportFinding.
    findings TEXT NOT NULL,
    -- 'problem', 'caution', or NULL when nothing was found.
    worst TEXT CHECK (worst IN ('problem', 'caution')),
    file_modified_at INTEGER NOT NULL,
    checker_version INTEGER NOT NULL,
    checked_at INTEGER NOT NULL
) STRICT;

CREATE INDEX import_checks_worst ON import_checks (worst) WHERE worst IS NOT NULL;
