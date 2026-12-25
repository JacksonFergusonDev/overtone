-- What DJ apps recorded about tracks being played, as they recorded it.
--
-- Only facts are stored. What counts as a play, where a set starts, which
-- library track an entry is, and every statistic are worked out when read,
-- so a better rule or a rescan needs no migration.
--
-- An import adds and updates rows but never deletes them: clearing the
-- history in the DJ app doesn't erase it here. These tables have no
-- companion revision triggers, because history stays on the computer that
-- imported it.

CREATE TABLE play_history_sources (
    app TEXT NOT NULL CHECK (app IN ('serato', 'rekordbox', 'traktor')),
    path TEXT NOT NULL,
    -- The files' sizes and modification times, to skip an unchanged source.
    fingerprint TEXT NOT NULL,
    reader_version INTEGER NOT NULL,
    imported_at INTEGER NOT NULL,
    -- What couldn't be read there last time. NULL when everything was.
    problem TEXT,
    PRIMARY KEY (app, path)
) STRICT, WITHOUT ROWID;

CREATE TABLE play_history_sessions (
    id INTEGER PRIMARY KEY,
    app TEXT NOT NULL CHECK (app IN ('serato', 'rekordbox', 'traktor')),
    -- Identifies the session within its app. Serato: the start in seconds,
    -- with #2 and so on for another computer's that began in that second.
    source_key TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    -- Seconds east of UTC, when the app recorded it.
    utc_offset INTEGER,
    device TEXT,
    -- When an import last found it. Older than the source's imported_at once
    -- the DJ app has dropped the session.
    last_seen_at INTEGER NOT NULL,
    UNIQUE (app, source_key)
) STRICT;

CREATE TABLE play_history_entries (
    id INTEGER PRIMARY KEY,
    session_id INTEGER NOT NULL REFERENCES play_history_sessions (id) ON DELETE CASCADE,
    loaded_at INTEGER NOT NULL,
    released_at INTEGER,
    -- 0 when the app doesn't record decks.
    deck INTEGER NOT NULL DEFAULT 0,
    -- Tells apart two loads on one deck in the same second.
    occurrence INTEGER NOT NULL DEFAULT 0,
    -- The app's own played mark. NULL when it has none.
    marked_played INTEGER CHECK (marked_played IN (0, 1)),
    path TEXT,
    file_name TEXT,
    stream_uri TEXT,
    title TEXT,
    artist TEXT,
    album TEXT,
    genre TEXT,
    bpm REAL,
    musical_key TEXT,
    file_size INTEGER,
    duration_ms INTEGER,
    UNIQUE (session_id, loaded_at, deck, occurrence)
) STRICT;

-- The DJ's own word for a set, kept on every entry of that night's set,
-- counted or not. Whatever sets other rules make of them, they carry it.
CREATE TABLE play_history_labels (
    entry_id INTEGER PRIMARY KEY REFERENCES play_history_entries (id) ON DELETE CASCADE,
    label TEXT NOT NULL CHECK (label IN ('gig', 'practice', 'ignored')),
    labeled_at INTEGER NOT NULL
) STRICT;
