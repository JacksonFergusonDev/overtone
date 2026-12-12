-- A track whose Beat This! and Music Understanding beat grids disagree is
-- flagged for a person to check. The flag is computed when both analyses
-- exist (when the track is opened in the Visualizer), so it records the
-- audio it was computed from and is ignored once the audio changes. NULL
-- means no flag, or never compared.

ALTER TABLE analyzed_key_bpm ADD COLUMN bpm_review TEXT;
ALTER TABLE analyzed_key_bpm ADD COLUMN bpm_review_audio_hash TEXT;
