//! Energy levels the DJ gave to tracks.

use overtone_model::{EnergyLevel, TrackEnergy, TrackId};
use rusqlite::{params, types::Type};

use crate::{Library, LibraryError};

impl Library {
    /// Every level that was set, in track order.
    pub fn track_energy(&self) -> Result<Vec<TrackEnergy>, LibraryError> {
        let levels = self
            .conn
            .prepare("SELECT track_id, level FROM track_energy ORDER BY track_id")?
            .query_map([], |row| {
                let level: u8 = row.get(1)?;
                Ok(TrackEnergy {
                    track_id: TrackId(row.get(0)?),
                    level: EnergyLevel::try_from(level).map_err(|err| {
                        rusqlite::Error::FromSqlConversionFailure(1, Type::Integer, Box::new(err))
                    })?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(levels)
    }

    /// Gives `tracks` a level, or clears it with `None`. Changes all of them
    /// or none.
    pub fn set_track_energy(
        &self,
        tracks: &[TrackId],
        level: Option<EnergyLevel>,
    ) -> Result<(), LibraryError> {
        let tx = self.write_tx()?;
        for id in tracks {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?1)",
                [id.0],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(LibraryError::NotFound {
                    kind: "track",
                    id: id.0,
                });
            }
            match level {
                Some(level) => tx.execute(
                    "INSERT INTO track_energy (track_id, level) VALUES (?1, ?2) \
                     ON CONFLICT (track_id) DO UPDATE SET level = excluded.level",
                    params![id.0, u8::from(level)],
                )?,
                None => tx.execute("DELETE FROM track_energy WHERE track_id = ?1", [id.0])?,
            };
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ScannedTrack;

    #[test]
    fn levels_are_set_replaced_and_cleared_together() {
        let library = Library::open_in_memory().expect("open");
        let [a, b] = ["/m/a.flac", "/m/b.flac"].map(|path| {
            library
                .upsert_scanned(&ScannedTrack {
                    path: path.to_owned(),
                    ..ScannedTrack::default()
                })
                .expect("track")
                .0
        });
        let level = |n| Some(EnergyLevel::try_from(n).expect("level"));
        let levels = || -> Vec<(TrackId, u8)> {
            let all = library.track_energy().expect("levels");
            all.iter().map(|e| (e.track_id, e.level.into())).collect()
        };
        library.set_track_energy(&[a, b], level(2)).expect("set");
        library.set_track_energy(&[b], level(5)).expect("replace");
        assert_eq!(levels(), [(a, 2), (b, 5)]);

        assert!(matches!(
            library.set_track_energy(&[a, TrackId(99)], level(4)),
            Err(LibraryError::NotFound { kind: "track", .. })
        ));
        assert_eq!(levels(), [(a, 2), (b, 5)], "nothing changed");

        library.set_track_energy(&[a], None).expect("clear");
        assert_eq!(levels(), [(b, 5)]);
    }
}
