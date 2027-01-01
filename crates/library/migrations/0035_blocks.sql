-- Saved transitions between two tracks, and blocks: short ordered chains of
-- tracks that mix well.

-- `settings` is the Quick Double setup as JSON. A pair can have several, such
-- as one per drop.
CREATE TABLE transitions (
    id INTEGER PRIMARY KEY,
    track_a INTEGER NOT NULL REFERENCES tracks (id) ON DELETE CASCADE,
    track_b INTEGER NOT NULL REFERENCES tracks (id) ON DELETE CASCADE,
    settings TEXT NOT NULL,
    notes TEXT NOT NULL DEFAULT '',
    practiced INTEGER NOT NULL DEFAULT 0 CHECK (practiced IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE INDEX transitions_pair ON transitions (track_a, track_b);
CREATE INDEX transitions_track_b ON transitions (track_b);

-- `slug` is the normalized name, as for vibes: names become crates and
-- playlists, where two that differ only in case can't coexist.
CREATE TABLE blocks (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    slug TEXT NOT NULL UNIQUE,
    notes TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

-- A track may come back later in a block. `transition_id` is the saved
-- transition chosen for the mix into the next track, if one was chosen.
CREATE TABLE block_tracks (
    block_id INTEGER NOT NULL REFERENCES blocks (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    track_id INTEGER NOT NULL REFERENCES tracks (id) ON DELETE CASCADE,
    transition_id INTEGER REFERENCES transitions (id) ON DELETE SET NULL,
    PRIMARY KEY (block_id, position)
) STRICT, WITHOUT ROWID;

CREATE INDEX block_tracks_track ON block_tracks (track_id);
CREATE INDEX block_tracks_transition ON block_tracks (transition_id)
    WHERE transition_id IS NOT NULL;
