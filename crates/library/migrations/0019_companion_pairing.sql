-- The pairing session of a companion host, kept in the database instead of
-- process memory. A headless server starts its pairing from a second process
-- (`overtone-server pair`), which the running server must see, and its
-- wrong-guess count must be shared too, or each process would allow its own
-- five guesses.

CREATE TABLE companion_pairing (
    id              INTEGER PRIMARY KEY CHECK (id = 1),
    code            TEXT NOT NULL,
    expires_at      INTEGER NOT NULL,
    failed_attempts INTEGER NOT NULL DEFAULT 0
) STRICT;
