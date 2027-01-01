use clap::Subcommand;
use overtone_core::CoreError;
use overtone_core::library::{Library, LibraryError};
use overtone_core::model::{BlockId, SetPlan, block_name};

use super::blocks;
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub enum PlanCommand {
    /// List planned sets with their blocks in order.
    Ls,
    /// Create a planned set from blocks (by name) in the order given.
    Create {
        name: String,
        #[arg(required = true)]
        blocks: Vec<String>,
    },
    /// Replace a planned set's blocks, to reorder, add, or remove.
    Set {
        name: String,
        #[arg(required = true)]
        blocks: Vec<String>,
    },
    /// Rename a planned set.
    Rename { name: String, new_name: String },
    /// Delete a planned set. Its blocks stay.
    Delete { name: String },
}

/// Finds a planned set by name, ignoring case.
fn find(library: &Library, name: &str) -> Result<SetPlan, CoreError> {
    let wanted = block_name(name).map_err(LibraryError::from)?;
    library
        .set_plans()?
        .into_iter()
        .find(|plan| block_name(&plan.name).is_ok_and(|name| name.slug() == wanted.slug()))
        .ok_or_else(|| {
            CoreError::Library(LibraryError::NotFoundByName {
                kind: "planned set",
                name: name.to_owned(),
            })
        })
}

fn block_ids(library: &Library, names: &[String]) -> Result<Vec<BlockId>, CoreError> {
    names
        .iter()
        .map(|name| Ok(blocks::find(library, name)?.id))
        .collect()
}

pub fn run(library: &Library, command: &PlanCommand, out: &Output) -> Result<(), CoreError> {
    let saved = |plan: &SetPlan| {
        out.emit(plan, || {
            println!("Planned set {} ({} blocks)", plan.name, plan.blocks.len());
        });
    };
    match command {
        PlanCommand::Ls => list(library, out)?,
        PlanCommand::Create { name, blocks } => saved(&library.transaction(|library| {
            let ids = block_ids(library, blocks)?;
            Ok::<_, CoreError>(library.create_set_plan(name, &ids)?)
        })?),
        PlanCommand::Set { name, blocks } => saved(&library.transaction(|library| {
            let plan = find(library, name)?;
            let ids = block_ids(library, blocks)?;
            Ok::<_, CoreError>(library.update_set_plan_blocks(plan.id, &ids)?)
        })?),
        PlanCommand::Rename { name, new_name } => {
            let plan = library.transaction(|library| {
                let plan = find(library, name)?;
                Ok::<_, CoreError>(library.rename_set_plan(plan.id, new_name)?)
            })?;
            out.emit(&plan, || println!("Renamed {name} to {}", plan.name));
        }
        PlanCommand::Delete { name } => {
            let plan = library.transaction(|library| {
                let plan = find(library, name)?;
                library.delete_set_plan(plan.id)?;
                Ok::<_, CoreError>(plan)
            })?;
            out.emit(&plan, || {
                println!("Deleted {} (its blocks are untouched)", plan.name);
            });
        }
    }
    Ok(())
}

fn list(library: &Library, out: &Output) -> Result<(), CoreError> {
    let plans = library.set_plans()?;
    let blocks = library.blocks()?;
    out.emit(&plans, || {
        if plans.is_empty() {
            println!(
                "No planned sets yet. Create one with `overtone-cli plan create <name> <blocks>`."
            );
            return;
        }
        let mut t = table(&["Planned set", "#", "Block"]);
        for plan in &plans {
            if plan.blocks.is_empty() {
                t.add_row(vec![plan.name.clone(), String::new(), String::new()]);
            }
            for (at, id) in plan.blocks.iter().enumerate() {
                let block = blocks.iter().find(|block| block.id == *id);
                t.add_row(vec![
                    if at == 0 {
                        plan.name.clone()
                    } else {
                        String::new()
                    },
                    (at + 1).to_string(),
                    block.map_or_else(String::new, |block| block.name.clone()),
                ]);
            }
        }
        println!("{t}");
    });
    Ok(())
}
