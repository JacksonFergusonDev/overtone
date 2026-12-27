//! Write transactions that can contain each other.
//!
//! Library functions that write more than one row open their own transaction,
//! and SQLite transactions don't nest. Inside [`Library::transaction`] those
//! become savepoints, so a caller can read, decide, and write through several
//! functions as one step that no other process can get in between.

use std::ops::Deref;

use rusqlite::Connection;

use crate::{Library, LibraryError};

/// A write transaction, or a savepoint when one is open already. Dropping it
/// without [`Self::commit`] undoes its writes.
pub(crate) struct WriteTx<'a> {
    library: &'a Library,
    nested: bool,
    had_backup: bool,
    open: bool,
}

impl<'a> WriteTx<'a> {
    fn begin(library: &'a Library) -> Result<Self, LibraryError> {
        let nested = !library.conn.is_autocommit();
        // The write lock is taken at the start, so what is read inside can't
        // change before it is acted on.
        library.conn.execute_batch(if nested {
            "SAVEPOINT overtone_write"
        } else {
            "BEGIN IMMEDIATE"
        })?;
        Ok(Self {
            library,
            nested,
            had_backup: library.pending_backup.borrow().is_some(),
            open: true,
        })
    }

    pub(crate) fn commit(mut self) -> Result<(), LibraryError> {
        self.library.conn.execute_batch(if self.nested {
            "RELEASE overtone_write"
        } else {
            "COMMIT"
        })?;
        self.open = false;
        if !self.nested
            && let Some(backup) = self.library.pending_backup.borrow_mut().take()
        {
            backup.keep();
        }
        Ok(())
    }
}

impl Deref for WriteTx<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.library.conn
    }
}

impl Drop for WriteTx<'_> {
    fn drop(&mut self) {
        if self.open {
            let _ = self.library.conn.execute_batch(if self.nested {
                "ROLLBACK TO overtone_write; RELEASE overtone_write"
            } else {
                "ROLLBACK"
            });
            if !self.had_backup {
                self.library.pending_backup.borrow_mut().take();
            }
        }
    }
}

impl Library {
    pub(crate) fn write_tx(&self) -> Result<WriteTx<'_>, LibraryError> {
        WriteTx::begin(self)
    }

    /// Runs `write` as one step: all of it happens or, if it returns an error,
    /// none of it, and no other process writes in between. Only functions that
    /// take `&self` can be called inside.
    pub fn transaction<T, E: From<LibraryError>>(
        &self,
        write: impl FnOnce(&Self) -> Result<T, E>,
    ) -> Result<T, E> {
        let tx = self.write_tx()?;
        let value = write(self)?;
        tx.commit()?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_undoes_everything_including_finished_inner_transactions() {
        let lib = Library::open_in_memory().expect("open");
        let path = |text: &str| text.parse().expect("path");
        let kept: Result<(), LibraryError> = lib.transaction(|lib| {
            lib.create_vibe(&path("Dubs/Deep"))?;
            // A failed inner transaction undoes only itself.
            let dubs = lib.vibe_by_path(&path("Dubs"))?.expect("made above").id;
            assert!(lib.rename_vibe(dubs, &path("Dubs/Deep/No")).is_err());
            Ok(())
        });
        kept.expect("commit");
        assert_eq!(lib.vibes().expect("vibes").len(), 2);

        let undone: Result<(), LibraryError> = lib.transaction(|lib| {
            lib.create_vibe(&path("Rollers"))?;
            Err(LibraryError::VibeExists("stop".to_owned()))
        });
        assert!(undone.is_err());
        assert_eq!(lib.vibes().expect("vibes").len(), 2);
        // And the connection is usable again.
        lib.create_vibe(&path("Rollers")).expect("create");
    }
}
