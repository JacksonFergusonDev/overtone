//! Planned sets: blocks in the order they are meant to be played.

use std::collections::HashMap;

use overtone_model::{BlockId, SetPlan, SetPlanId, block_name};
use rusqlite::params;

use crate::{Library, LibraryError, now_millis};

fn found(changed: usize, id: SetPlanId) -> Result<(), LibraryError> {
    if changed == 0 {
        return Err(LibraryError::NotFound {
            kind: "planned set",
            id: id.0,
        });
    }
    Ok(())
}

impl Library {
    /// Every planned set with its blocks in order, sorted by name.
    pub fn set_plans(&self) -> Result<Vec<SetPlan>, LibraryError> {
        let tx = self.read_tx()?;
        let mut blocks: HashMap<i64, Vec<BlockId>> = HashMap::new();
        let mut stmt =
            tx.prepare("SELECT plan_id, block_id FROM set_plan_blocks ORDER BY plan_id, position")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            blocks
                .entry(row.get(0)?)
                .or_default()
                .push(BlockId(row.get(1)?));
        }
        let plans = tx
            .prepare("SELECT id, name, notes, created_at, updated_at FROM set_plans ORDER BY slug")?
            .query_map([], |row| {
                let id: i64 = row.get(0)?;
                Ok(SetPlan {
                    id: SetPlanId(id),
                    name: row.get(1)?,
                    notes: row.get(2)?,
                    blocks: blocks.remove(&id).unwrap_or_default(),
                    created_at: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(plans)
    }

    pub fn set_plan(&self, id: SetPlanId) -> Result<SetPlan, LibraryError> {
        self.set_plans()?
            .into_iter()
            .find(|plan| plan.id == id)
            .ok_or(LibraryError::NotFound {
                kind: "planned set",
                id: id.0,
            })
    }

    /// Creates a planned set holding `blocks` in order.
    pub fn create_set_plan(&self, name: &str, blocks: &[BlockId]) -> Result<SetPlan, LibraryError> {
        let name = block_name(name)?;
        let tx = self.write_tx()?;
        self.require_free_plan_name(&name.slug(), name.name(), None)?;
        tx.execute(
            "INSERT INTO set_plans (name, slug, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![name.name(), name.slug(), now_millis()],
        )?;
        let id = SetPlanId(tx.last_insert_rowid());
        let plan = self.update_set_plan_blocks(id, blocks)?;
        tx.commit()?;
        Ok(plan)
    }

    pub fn rename_set_plan(&self, id: SetPlanId, name: &str) -> Result<SetPlan, LibraryError> {
        let name = block_name(name)?;
        let tx = self.write_tx()?;
        self.require_free_plan_name(&name.slug(), name.name(), Some(id))?;
        let changed = tx.execute(
            "UPDATE set_plans SET name = ?2, slug = ?3, updated_at = ?4 WHERE id = ?1",
            params![id.0, name.name(), name.slug(), now_millis()],
        )?;
        found(changed, id)?;
        tx.commit()?;
        self.set_plan(id)
    }

    pub fn update_set_plan_notes(
        &self,
        id: SetPlanId,
        notes: &str,
    ) -> Result<SetPlan, LibraryError> {
        let changed = self.conn.execute(
            "UPDATE set_plans SET notes = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.0, notes.trim(), now_millis()],
        )?;
        found(changed, id)?;
        self.set_plan(id)
    }

    /// Replaces a planned set's blocks.
    pub fn update_set_plan_blocks(
        &self,
        id: SetPlanId,
        blocks: &[BlockId],
    ) -> Result<SetPlan, LibraryError> {
        let tx = self.write_tx()?;
        let changed = tx.execute(
            "UPDATE set_plans SET updated_at = ?2 WHERE id = ?1",
            params![id.0, now_millis()],
        )?;
        found(changed, id)?;
        tx.execute("DELETE FROM set_plan_blocks WHERE plan_id = ?1", [id.0])?;
        for (position, block) in blocks.iter().enumerate() {
            self.block(*block)?;
            tx.execute(
                "INSERT INTO set_plan_blocks (plan_id, position, block_id) VALUES (?1, ?2, ?3)",
                params![id.0, i64::try_from(position).unwrap_or(i64::MAX), block.0],
            )?;
        }
        tx.commit()?;
        self.set_plan(id)
    }

    /// Deletes a planned set. Its blocks stay.
    pub fn delete_set_plan(&self, id: SetPlanId) -> Result<(), LibraryError> {
        let changed = self
            .conn
            .execute("DELETE FROM set_plans WHERE id = ?1", [id.0])?;
        found(changed, id)
    }

    fn require_free_plan_name(
        &self,
        slug: &str,
        name: &str,
        except: Option<SetPlanId>,
    ) -> Result<(), LibraryError> {
        let taken: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM set_plans WHERE slug = ?1 AND id IS NOT ?2)",
            params![slug, except.map(|id| id.0)],
            |row| row.get(0),
        )?;
        if taken {
            return Err(LibraryError::SetPlanExists(name.to_owned()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planned_set_keeps_its_blocks_in_order() {
        let library = Library::open_in_memory().expect("open");
        let block = |name| library.create_block(name, &[]).expect("block").id;
        let (warm, peak) = (block("Warm"), block("Peak"));
        let plan = library
            .create_set_plan("Friday", &[warm, peak, warm])
            .expect("create");
        assert_eq!(plan.blocks, [warm, peak, warm]);

        let plan = library
            .update_set_plan_blocks(plan.id, &[peak, warm])
            .expect("reorder");
        assert_eq!(plan.blocks, [peak, warm]);
        assert!(
            library
                .update_set_plan_blocks(plan.id, &[warm, BlockId(99)])
                .is_err()
        );
        assert_eq!(
            library.set_plan(plan.id).expect("unchanged").blocks,
            [peak, warm]
        );

        library.delete_block(peak).expect("delete block");
        assert_eq!(library.set_plan(plan.id).expect("plan").blocks, [warm]);
        library.delete_set_plan(plan.id).expect("delete");
        assert_eq!(library.blocks().expect("blocks").len(), 1);
        assert!(library.delete_set_plan(plan.id).is_err());
    }

    #[test]
    fn names_are_unique_among_planned_sets_only() {
        let library = Library::open_in_memory().expect("open");
        library.create_block("Friday", &[]).expect("block");
        let friday = library.create_set_plan("Friday", &[]).expect("plan");
        assert!(matches!(
            library.create_set_plan(" FRIDAY ", &[]),
            Err(LibraryError::SetPlanExists(_))
        ));
        assert!(library.create_set_plan("a/b", &[]).is_err());
        let renamed = library.rename_set_plan(friday.id, "FRIDAY").expect("own");
        assert_eq!(renamed.name, "FRIDAY");
        let noted = library
            .update_set_plan_notes(friday.id, " two hours ")
            .expect("notes");
        assert_eq!(noted.notes, "two hours");
    }
}
