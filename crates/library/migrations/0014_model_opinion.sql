-- Analyzer version 6 runs a trained model (lossprint) beside the spectral
-- rules on lossless files. The report keeps the spectral rules' own verdict
-- and confidence next to the combined one, and the model's opinion, so the
-- inspector can show both and explain when they disagree. All NULL in
-- reports from earlier analyzers.

ALTER TABLE quality_reports ADD COLUMN spectral_verdict TEXT
    CHECK (spectral_verdict IN ('unchecked', 'pass', 'warning', 'suspect', 'inconclusive'));
ALTER TABLE quality_reports ADD COLUMN spectral_confidence REAL;
ALTER TABLE quality_reports ADD COLUMN model_name TEXT;
ALTER TABLE quality_reports ADD COLUMN model_probability REAL;
ALTER TABLE quality_reports ADD COLUMN model_encoder TEXT;
ALTER TABLE quality_reports ADD COLUMN model_bitrate_kbps REAL;
