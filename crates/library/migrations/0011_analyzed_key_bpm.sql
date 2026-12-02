-- Key and BPM from Overtone's own analysis of the audio.
--
-- Kept apart from the tags (tracks.*) and the DJ apps' values (dj_key_bpm),
-- and never written to either. Each value records the algorithm and version
-- that produced it, and the audio hash it was computed from, so a better
-- analyzer or changed audio reruns only the stale rows. A row whose
-- *_algorithm is set but whose value is NULL was analyzed and found nothing
-- (silence), so it isn't retried.

CREATE TABLE analyzed_key_bpm (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    musical_key TEXT,
    key_algorithm TEXT,
    key_version INTEGER,
    key_audio_hash TEXT,
    key_analyzed_at INTEGER,
    bpm REAL,
    bpm_algorithm TEXT,
    bpm_version INTEGER,
    bpm_audio_hash TEXT,
    bpm_analyzed_at INTEGER
);
