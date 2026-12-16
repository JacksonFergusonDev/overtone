-- Mirror mode: a Mac keeps real copies of a home server's tracks in a folder
-- of its own, so Serato, Rekordbox, and Traktor can reference stable paths.
--
-- This is not `companion_tracks`, which marks a placeholder that may be
-- evicted. A mirrored track is an ordinary track, and its file is never
-- deleted or replaced by Overtone.

CREATE TABLE mirror_hosts (
    host_id    TEXT PRIMARY KEY REFERENCES companion_hosts (host_id) ON DELETE CASCADE,
    -- Folder the downloaded files go into.
    root       TEXT NOT NULL,
    -- 1 mirrors every track. Otherwise the tracks in the Vibes listed in
    -- `vibe_slugs` (a JSON array).
    all_tracks INTEGER NOT NULL DEFAULT 0 CHECK (all_tracks IN (0, 1)),
    vibe_slugs TEXT NOT NULL DEFAULT '[]'
) STRICT;

-- Which local track is which server track.
--   linked:     this file is the server's track.
--   superseded: the server's audio for this track changed. The old file stays,
--               and the new audio is a new file with its own link.
--   gone:       the server no longer has the track. The file stays.
CREATE TABLE mirror_tracks (
    track_id          INTEGER PRIMARY KEY REFERENCES tracks (id) ON DELETE CASCADE,
    host_id           TEXT NOT NULL REFERENCES companion_hosts (host_id) ON DELETE CASCADE,
    remote_track_id   INTEGER NOT NULL,
    remote_audio_hash TEXT,
    state             TEXT NOT NULL CHECK (state IN ('linked', 'superseded', 'gone')),
    linked_at         INTEGER NOT NULL
) STRICT;

CREATE UNIQUE INDEX mirror_tracks_remote
    ON mirror_tracks (host_id, remote_track_id) WHERE state <> 'superseded';
