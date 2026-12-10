-- Musical maps from Apple's Music Understanding: beats, bars, labeled
-- sections, and instrument activity curves (engineering/plans/music-understanding.md).
--
-- `data` is opaque to the library: overtone-core's `music_map` module
-- encodes a `MusicMap` into it. `version` is the version of Overtone's
-- derived parts (section labels), and `audio_hash` the audio the map was
-- computed from, so a changed file or a newer derivation is rebuilt.
-- `os_build` is the macOS build whose models produced it. Never written to
-- tags or DJ apps.

CREATE TABLE music_maps (
    track_id INTEGER PRIMARY KEY REFERENCES tracks (id) ON DELETE CASCADE,
    algorithm TEXT NOT NULL,
    version INTEGER NOT NULL,
    os_build TEXT NOT NULL,
    audio_hash TEXT,
    data BLOB NOT NULL,
    analyzed_at INTEGER NOT NULL
) STRICT;
