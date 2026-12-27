-- History decisions are local, just like the imported history.
CREATE TABLE play_history_decisions (
    source TEXT NOT NULL,
    track_id INTEGER NOT NULL REFERENCES tracks (id) ON DELETE CASCADE,
    accepted INTEGER NOT NULL CHECK (accepted IN (0, 1)),
    PRIMARY KEY (source, track_id)
) STRICT, WITHOUT ROWID;

CREATE UNIQUE INDEX play_history_one_association
    ON play_history_decisions (source) WHERE accepted = 1;

-- Pin reviewed loads to their source group even if an import retags a load.
ALTER TABLE play_history_entries ADD COLUMN decision_source TEXT;
CREATE INDEX play_history_reviewed_source
    ON play_history_entries (decision_source) WHERE decision_source IS NOT NULL;

CREATE TRIGGER play_history_forget_source AFTER DELETE ON play_history_decisions
WHEN NOT EXISTS (SELECT 1 FROM play_history_decisions WHERE source = OLD.source)
BEGIN
    UPDATE play_history_entries SET decision_source = NULL WHERE decision_source = OLD.source;
END;
