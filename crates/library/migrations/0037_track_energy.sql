-- How much energy a track has, from 1 to 5, as the DJ rated it. Overtone never
-- sets it: measured energy is relative to each track's own loudest part, so it
-- can't be compared between tracks.
CREATE TABLE track_energy (
    track_id INTEGER PRIMARY KEY REFERENCES tracks (id) ON DELETE CASCADE,
    level INTEGER NOT NULL CHECK (level BETWEEN 1 AND 5)
) STRICT;
