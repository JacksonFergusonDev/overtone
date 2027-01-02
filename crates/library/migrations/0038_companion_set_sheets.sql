-- On a phone: each paired desktop's planned sets as of the last sync, as JSON.
-- They are only shown, so they are kept whole instead of as rows.
CREATE TABLE companion_set_sheets (
    host_id TEXT PRIMARY KEY REFERENCES companion_hosts (host_id) ON DELETE CASCADE,
    sheets TEXT NOT NULL,
    synced_at INTEGER NOT NULL
) STRICT;
