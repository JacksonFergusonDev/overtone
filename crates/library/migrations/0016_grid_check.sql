-- Which tracks the library pass has compared for the beat grid, so it only
-- analyzes new ones. The version is the fusion rules' version: a change to a
-- threshold bumps it and every flag is recomputed from cached results. The
-- audio hash makes a changed file due again, and saving a new track map
-- clears the version.

ALTER TABLE analyzed_key_bpm ADD COLUMN grid_checked_version INTEGER;
ALTER TABLE analyzed_key_bpm ADD COLUMN grid_checked_audio_hash TEXT;
