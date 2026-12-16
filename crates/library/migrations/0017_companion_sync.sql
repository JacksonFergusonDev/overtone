-- Desktop-to-mobile companion sync state: paired hosts (mobile), paired
-- devices (desktop), remote track mapping + audio cache state, offline vibe
-- pins, mobile mutation outbox, and desktop op deduplication.

CREATE TABLE companion_hosts (
    host_id        TEXT PRIMARY KEY,
    name           TEXT NOT NULL,
    base_url       TEXT NOT NULL,
    token          TEXT NOT NULL,
    last_rev       INTEGER NOT NULL DEFAULT 0,
    last_synced_at INTEGER,
    audio_quality  TEXT NOT NULL DEFAULT 'original'
        CHECK (audio_quality IN ('original', 'aac256', 'aac192')),
    cache_limit_mb INTEGER NOT NULL DEFAULT 4096,
    created_at     INTEGER NOT NULL
);

CREATE TABLE companion_devices (
    device_id    TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER,
    revoked_at   INTEGER
);

CREATE TABLE companion_tracks (
    track_id          INTEGER PRIMARY KEY REFERENCES tracks (id) ON DELETE CASCADE,
    host_id           TEXT NOT NULL REFERENCES companion_hosts (host_id) ON DELETE CASCADE,
    remote_track_id   INTEGER NOT NULL,
    remote_audio_hash TEXT,
    cache_path        TEXT,
    cache_quality     TEXT
        CHECK (cache_quality IS NULL OR cache_quality IN ('original', 'aac256', 'aac192')),
    cache_bytes       INTEGER NOT NULL DEFAULT 0,
    last_played_at    INTEGER,
    UNIQUE (host_id, remote_track_id)
);

CREATE INDEX companion_tracks_host_idx ON companion_tracks (host_id);
CREATE INDEX companion_tracks_lru_idx ON companion_tracks (last_played_at)
    WHERE cache_path IS NOT NULL;

CREATE TABLE companion_pinned_vibes (
    host_id   TEXT NOT NULL REFERENCES companion_hosts (host_id) ON DELETE CASCADE,
    vibe_slug TEXT NOT NULL,
    pinned_at INTEGER NOT NULL,
    PRIMARY KEY (host_id, vibe_slug)
) WITHOUT ROWID;

CREATE TABLE companion_outbox (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    op_id      TEXT NOT NULL UNIQUE,
    host_id    TEXT NOT NULL REFERENCES companion_hosts (host_id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    payload    TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX companion_outbox_host_idx ON companion_outbox (host_id, seq);

CREATE TABLE companion_applied_ops (
    op_id      TEXT PRIMARY KEY,
    device_id  TEXT NOT NULL,
    applied_at INTEGER NOT NULL
);
