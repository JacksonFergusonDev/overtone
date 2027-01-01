-- Planned sets: blocks in the order they are meant to be played. A block may
-- be in several sets, and more than once in one.
CREATE TABLE set_plans (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    slug TEXT NOT NULL UNIQUE,
    notes TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE set_plan_blocks (
    plan_id INTEGER NOT NULL REFERENCES set_plans (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    block_id INTEGER NOT NULL REFERENCES blocks (id) ON DELETE CASCADE,
    PRIMARY KEY (plan_id, position)
) STRICT, WITHOUT ROWID;

CREATE INDEX set_plan_blocks_block ON set_plan_blocks (block_id);
