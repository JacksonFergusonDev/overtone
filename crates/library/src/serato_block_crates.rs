//! What was last written to each block's Serato crate.

use overtone_model::BlockId;
use rusqlite::params;

use crate::{Library, LibraryError};

/// One block's crate in one `_Serato_` folder, as Overtone left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeratoBlockCrate {
    pub block_id: BlockId,
    pub serato_dir: String,
    pub filename: String,
    /// The crate's `ptrk` strings, in order.
    pub tracks: Vec<String>,
}

impl Library {
    pub fn serato_block_crates(&self) -> Result<Vec<SeratoBlockCrate>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT block_id, serato_dir, filename, tracks FROM serato_block_crates")?;
        let mut rows = stmt.query([])?;
        let mut crates = Vec::new();
        while let Some(row) = rows.next()? {
            let tracks: String = row.get(3)?;
            crates.push(SeratoBlockCrate {
                block_id: BlockId(row.get(0)?),
                serato_dir: row.get(1)?,
                filename: row.get(2)?,
                tracks: serde_json::from_str(&tracks).map_err(|_| LibraryError::Corrupt {
                    column: "serato_block_crates.tracks",
                    value: tracks,
                })?,
            });
        }
        Ok(crates)
    }

    /// Remembers what was written. A block deleted meanwhile is left out.
    pub fn record_serato_block_crates(
        &self,
        crates: &[SeratoBlockCrate],
    ) -> Result<(), LibraryError> {
        let tx = self.write_tx()?;
        for written in crates {
            tx.execute(
                "INSERT OR REPLACE INTO serato_block_crates \
                 (block_id, serato_dir, filename, tracks) \
                 SELECT id, ?2, ?3, ?4 FROM blocks WHERE id = ?1",
                params![
                    written.block_id.0,
                    written.serato_dir,
                    written.filename,
                    serde_json::Value::from(written.tracks.clone()).to_string()
                ],
            )?;
        }
        tx.commit()
    }

    /// Forgets a folder's crates, after something other than a sync wrote them.
    pub fn forget_serato_block_crates(&self, serato_dir: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "DELETE FROM serato_block_crates WHERE serato_dir = ?1",
            [serato_dir],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crate_is_kept_per_folder_and_goes_with_its_block() {
        let library = Library::open_in_memory().expect("open");
        let block = library.create_block("Peak", &[]).expect("block");
        let written = |dir: &str, tracks: &[&str]| SeratoBlockCrate {
            block_id: block.id,
            serato_dir: dir.to_owned(),
            filename: "Overtone%%Blocks%%Peak.crate".to_owned(),
            tracks: tracks.iter().map(|&t| t.to_owned()).collect(),
        };
        library
            .record_serato_block_crates(&[written("/a", &["1", "2"]), written("/b", &["3"])])
            .expect("record");
        library
            .record_serato_block_crates(&[written("/a", &["2", "1"])])
            .expect("again");
        let mut all = library.serato_block_crates().expect("all");
        all.sort_by(|a, b| a.serato_dir.cmp(&b.serato_dir));
        assert_eq!(all, [written("/a", &["2", "1"]), written("/b", &["3"])]);

        library.forget_serato_block_crates("/b").expect("forget");
        assert_eq!(library.serato_block_crates().expect("all").len(), 1);
        library.delete_block(block.id).expect("delete");
        assert!(library.serato_block_crates().expect("all").is_empty());
        library
            .record_serato_block_crates(&[written("/a", &[])])
            .expect("a deleted block is left out");
        assert!(library.serato_block_crates().expect("all").is_empty());
    }
}
