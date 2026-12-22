-- Add Opus compact audio quality options (`opus160`, `opus128`) for companion
-- sync alongside the existing `original`, `aac256`, and `aac192` choices.
-- SQLite requires recreating tables to widen CHECK constraints; migrations.rs
-- disables foreign_keys outside the transaction and runs foreign_key_check
-- afterward so child rows in companion_tracks, companion_pinned_vibes,
-- companion_outbox, companion_vibes, mirror_hosts, and mirror_tracks survive.
--
-- last_rev goes back to 0, so the next sync takes the whole catalog: until now
-- this device was told that Opus and Vorbis tracks are of an unknown format.

CREATE TABLE companion_hosts_new (
    host_id        TEXT PRIMARY KEY,
    name           TEXT NOT NULL,
    base_url       TEXT NOT NULL,
    token          TEXT NOT NULL,
    last_rev       INTEGER NOT NULL DEFAULT 0,
    last_synced_at INTEGER,
    audio_quality  TEXT NOT NULL DEFAULT 'original'
        CHECK (audio_quality IN ('original', 'opus160', 'opus128', 'aac256', 'aac192')),
    cache_limit_mb INTEGER NOT NULL DEFAULT 4096,
    created_at     INTEGER NOT NULL,
    catalog_epoch  TEXT
);
INSERT INTO companion_hosts_new (
    host_id, name, base_url, token, last_rev, last_synced_at,
    audio_quality, cache_limit_mb, created_at, catalog_epoch
)
SELECT
    host_id, name, base_url, token, 0, last_synced_at,
    audio_quality, cache_limit_mb, created_at, catalog_epoch
FROM companion_hosts;
DROP TABLE companion_hosts;
ALTER TABLE companion_hosts_new RENAME TO companion_hosts;

CREATE TABLE companion_tracks_new (
    track_id             INTEGER PRIMARY KEY REFERENCES tracks (id) ON DELETE CASCADE,
    host_id              TEXT NOT NULL REFERENCES companion_hosts (host_id) ON DELETE CASCADE,
    remote_track_id      INTEGER NOT NULL,
    remote_audio_hash    TEXT,
    cache_path           TEXT,
    cache_quality        TEXT
        CHECK (cache_quality IS NULL OR cache_quality IN ('original', 'opus160', 'opus128', 'aac256', 'aac192')),
    cache_bytes          INTEGER NOT NULL DEFAULT 0,
    last_played_at       INTEGER,
    remote_waveform_at   INTEGER,
    remote_music_map_at  INTEGER,
    music_map_fetched_at INTEGER,
    UNIQUE (host_id, remote_track_id)
);
INSERT INTO companion_tracks_new (
    track_id, host_id, remote_track_id, remote_audio_hash, cache_path,
    cache_quality, cache_bytes, last_played_at, remote_waveform_at,
    remote_music_map_at, music_map_fetched_at
)
SELECT
    track_id, host_id, remote_track_id, remote_audio_hash, cache_path,
    cache_quality, cache_bytes, last_played_at, remote_waveform_at,
    remote_music_map_at, music_map_fetched_at
FROM companion_tracks;
DROP TABLE companion_tracks;
ALTER TABLE companion_tracks_new RENAME TO companion_tracks;

CREATE INDEX companion_tracks_host_idx ON companion_tracks (host_id);
CREATE INDEX companion_tracks_lru_idx ON companion_tracks (last_played_at)
    WHERE cache_path IS NOT NULL;
