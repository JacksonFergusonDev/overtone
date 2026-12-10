-- The facts the library shows from each music map (intro and outro bars,
-- instrumental, tempo movement), as JSON, so the library loads them
-- without decoding every map. NULL for a track whose analysis found no map
-- (silence, a file the framework can't read): the row still records that
-- the track was tried, so a library pass doesn't retry it until the audio
-- or Overtone's derivation changes.

ALTER TABLE music_maps ADD COLUMN summary TEXT;
