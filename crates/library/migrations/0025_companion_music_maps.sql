-- Track maps travel to paired phones. The desktop's catalog says when each
-- track's map was made, so a new map raises the catalog revision like a new
-- waveform does.
CREATE TRIGGER companion_rev_music_maps_insert AFTER INSERT ON music_maps BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_music_maps_update AFTER UPDATE ON music_maps BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;
CREATE TRIGGER companion_rev_music_maps_delete AFTER DELETE ON music_maps BEGIN
    UPDATE companion_revision SET rev = rev + 1;
END;

-- On the phone: when the desktop made the map its catalog last listed, and
-- which of the desktop's maps this phone last fetched.
ALTER TABLE companion_tracks ADD COLUMN remote_music_map_at INTEGER;
ALTER TABLE companion_tracks ADD COLUMN music_map_fetched_at INTEGER;

-- Ask each paired desktop for its full catalog once, so every track learns
-- whether the desktop has a map for it.
UPDATE companion_hosts SET last_rev = 0;
