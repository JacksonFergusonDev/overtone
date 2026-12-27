CREATE TABLE library_health_current (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    refresh_sequence INTEGER NOT NULL,
    captured_sequence INTEGER NOT NULL,
    captured_at INTEGER,
    findings TEXT
) STRICT;

INSERT INTO library_health_current (id, refresh_sequence, captured_sequence) VALUES (1, 0, 0);

CREATE TABLE library_health_snapshots (
    id INTEGER PRIMARY KEY,
    captured_at INTEGER NOT NULL,
    counts TEXT NOT NULL
) STRICT;
