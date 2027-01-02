-- The track list last written to each block's Serato crate, as a JSON array of
-- `ptrk` strings, so that an order changed in Serato can be told apart from one
-- changed in Overtone.
CREATE TABLE serato_block_crates (
    block_id INTEGER NOT NULL REFERENCES blocks (id) ON DELETE CASCADE,
    serato_dir TEXT NOT NULL,
    filename TEXT NOT NULL,
    tracks TEXT NOT NULL,
    PRIMARY KEY (block_id, serato_dir)
) STRICT, WITHOUT ROWID;
