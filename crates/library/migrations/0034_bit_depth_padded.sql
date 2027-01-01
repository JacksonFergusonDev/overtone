-- Records whether a file declaring more than 16 bits holds zero-padded audio
-- (either the whole file or whole passages), so the Library and CLI can filter
-- for padded files without re-auditing or parsing reason text at runtime.
-- Existing reports from analyzer version 5+ already note this in `reason`.

ALTER TABLE quality_reports ADD COLUMN bit_depth_padded INTEGER NOT NULL DEFAULT 0
    CHECK (bit_depth_padded IN (0, 1));

UPDATE quality_reports
SET bit_depth_padded = 1
WHERE reason LIKE '%padded with zeros to %';

-- Compiling the UPDATE above evaluates the AFTER UPDATE trigger on
-- quality_reports, which causes SQLite to seed sqlite_sequence with seq = 0
-- for organization_history even on an empty database. Remove that empty
-- entry so fresh libraries stay empty for portable archive import.
DELETE FROM sqlite_sequence
WHERE name = 'organization_history' AND seq = 0;
