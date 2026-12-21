CREATE TABLE collection_profiles (
    source TEXT PRIMARY KEY,
    profile TEXT NOT NULL
) STRICT;

CREATE TABLE collection_assignments (
    source TEXT NOT NULL REFERENCES collection_profiles(source) ON DELETE CASCADE,
    folder TEXT NOT NULL,
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    vibe_id INTEGER NOT NULL REFERENCES vibes(id) ON DELETE CASCADE,
    added INTEGER NOT NULL CHECK (added IN (0, 1)),
    PRIMARY KEY (source, folder, track_id, vibe_id)
) STRICT;
