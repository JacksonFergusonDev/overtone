-- Let the library hold Opus and Vorbis tracks: `format` gains both names.
-- SQLite can't widen a CHECK constraint in place, so the table is made again,
-- as in 0027. Dropping it also drops its index and triggers, which come back
-- below as they were. Dropping a table fires no triggers, and copying into the
-- new one comes before its triggers exist, so no revision or tombstone moves.

CREATE TABLE tracks_new (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    file_size INTEGER NOT NULL,
    modified_at INTEGER NOT NULL,
    audio_hash TEXT,
    format TEXT CHECK (
        format IN ('flac', 'wav', 'aiff', 'alac', 'mp3', 'aac', 'opus', 'vorbis', 'other')
    ),
    sample_rate_hz INTEGER,
    bit_depth INTEGER,
    channels INTEGER,
    bitrate_kbps INTEGER,
    duration_ms INTEGER,
    title TEXT,
    artist TEXT,
    album TEXT,
    album_artist TEXT,
    remixer TEXT,
    label TEXT,
    genre TEXT,
    year INTEGER,
    bpm REAL,
    musical_key TEXT,
    comment TEXT,
    grouping TEXT,
    added_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    missing_since INTEGER,
    catalog_number TEXT,
    isrc TEXT,
    release_date TEXT,
    track_number TEXT,
    disc_number TEXT,
    embedded_bpm REAL,
    embedded_bpm_source TEXT,
    embedded_key TEXT,
    embedded_key_source TEXT,
    reader_version INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT INTO tracks_new (
    id, path, file_size, modified_at, audio_hash, format, sample_rate_hz,
    bit_depth, channels, bitrate_kbps, duration_ms, title, artist, album,
    album_artist, remixer, label, genre, year, bpm, musical_key, comment,
    grouping, added_at, updated_at, missing_since, catalog_number, isrc,
    release_date, track_number, disc_number, embedded_bpm,
    embedded_bpm_source, embedded_key, embedded_key_source, reader_version
)
SELECT
    id, path, file_size, modified_at, audio_hash, format, sample_rate_hz,
    bit_depth, channels, bitrate_kbps, duration_ms, title, artist, album,
    album_artist, remixer, label, genre, year, bpm, musical_key, comment,
    grouping, added_at, updated_at, missing_since, catalog_number, isrc,
    release_date, track_number, disc_number, embedded_bpm,
    embedded_bpm_source, embedded_key, embedded_key_source, reader_version
FROM tracks;
DROP TABLE tracks;
ALTER TABLE tracks_new RENAME TO tracks;

CREATE INDEX tracks_audio_hash ON tracks (audio_hash) WHERE audio_hash IS NOT NULL;

CREATE TRIGGER companion_rev_tracks_insert AFTER INSERT ON tracks BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_tracks_update AFTER UPDATE ON tracks BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_tracks_delete AFTER DELETE ON tracks BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER tracks_drop_tombstones AFTER DELETE ON tracks
BEGIN
    DELETE FROM track_vibe_tombstones WHERE track_id = OLD.id;
    DELETE FROM field_override_tombstones WHERE track_id = OLD.id;
    DELETE FROM companion_edit_authors WHERE track_id = OLD.id;
END;
CREATE TRIGGER tracks_high_water AFTER INSERT ON tracks
BEGIN
    UPDATE track_id_high_water SET high = max(high, NEW.id) WHERE id = 1;
END;
