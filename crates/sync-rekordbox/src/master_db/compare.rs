//! Comparing two versions of a `master.db`, to say what restoring a backup
//! would undo, and checking one before it is put back.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::types::ValueRef;

use super::{ATTRIBUTE_CATEGORY, CATEGORY_NAME, MasterDb, ROOT_PARENT};
use crate::RekordboxError;

/// Rows of one table that differ between two databases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableDiff {
    pub table: String,
    /// Rows only the first database has.
    pub added: usize,
    /// Rows both have with different contents.
    pub changed: usize,
    /// Rows only the second database has.
    pub removed: usize,
}

/// How one database differs from an earlier one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DbDiff {
    /// Tables with differences, by name.
    pub tables: Vec<TableDiff>,
    /// Whether Rekordbox changed the tables themselves, as an update does.
    pub schema_changed: bool,
}

impl DbDiff {
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty() && !self.schema_changed
    }
}

type Hash = [u8; 32];

/// A table's columns and their place in its primary key, 0 for the others.
type Columns = BTreeMap<String, i64>;

/// Tables left out of every comparison. The registries hold Rekordbox
/// account credentials, which Overtone never reads, and a counter that moves
/// with every change.
fn is_skipped(table: &str) -> bool {
    table.starts_with("sqlite_") || table.to_ascii_lowercase().contains("registry")
}

/// Compares `now` with the earlier `then`, row by row, leaving out the
/// `Overtone` My Tag category and everything in it.
pub fn compare(now: &MasterDb, then: &MasterDb) -> Result<DbDiff, RekordboxError> {
    let (now_schema, then_schema) = (now.schema()?, then.schema()?);
    let mut diff = DbDiff {
        schema_changed: now_schema != then_schema,
        ..DbDiff::default()
    };
    let (now_owned, then_owned) = (now.owned_ids()?, then.owned_ids()?);
    let tables: BTreeSet<&String> = now_schema.keys().chain(then_schema.keys()).collect();
    for table in tables {
        let (now_columns, then_columns) = (now_schema.get(table), then_schema.get(table));
        // An update may add columns. Rows are compared on the ones both have.
        let columns: Columns = match (now_columns, then_columns) {
            (Some(a), Some(b)) => a
                .iter()
                .filter(|(name, _)| b.contains_key(*name))
                .map(|(name, pk)| (name.clone(), *pk))
                .collect(),
            (Some(only), None) | (None, Some(only)) => only.clone(),
            (None, None) => continue,
        };
        let rows = |db: &MasterDb, exists: bool, owned| {
            if exists {
                db.rows(table, &columns, owned)
            } else {
                Ok(HashMap::new())
            }
        };
        let mut left = rows(now, now_columns.is_some(), &now_owned)?;
        let mut found = TableDiff {
            table: table.clone(),
            added: 0,
            changed: 0,
            removed: 0,
        };
        for (key, hash) in rows(then, then_columns.is_some(), &then_owned)? {
            match left.remove(&key) {
                None => found.removed += 1,
                Some(now) if now != hash => found.changed += 1,
                Some(_) => {}
            }
        }
        found.added = left.len();
        if found.added + found.changed + found.removed > 0 {
            diff.tables.push(found);
        }
    }
    Ok(diff)
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl MasterDb {
    /// Runs SQLite's `integrity_check`, which reads the whole file.
    pub fn check_integrity(&self) -> Result<(), RekordboxError> {
        let mut stmt = self.conn.prepare("PRAGMA integrity_check")?;
        let found: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        if found == ["ok"] {
            return Ok(());
        }
        Err(RekordboxError::NotMasterDb(format!(
            "it's damaged ({})",
            found.join("; ")
        )))
    }

    fn schema(&self) -> Result<BTreeMap<String, Columns>, RekordboxError> {
        let mut stmt = self
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
        let tables = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut schema = BTreeMap::new();
        for table in tables.into_iter().filter(|table| !is_skipped(table)) {
            let mut stmt = self
                .conn
                .prepare("SELECT name, pk FROM pragma_table_info(?1)")?;
            let columns = stmt
                .query_map([&table], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<_, _>>()?;
            schema.insert(table, columns);
        }
        Ok(schema)
    }

    /// IDs of the `Overtone` category and its tags, deleted ones included.
    fn owned_ids(&self) -> Result<BTreeSet<String>, RekordboxError> {
        let mut stmt = self.conn.prepare(
            "WITH own AS (SELECT ID FROM djmdMyTag \
             WHERE Name = ?1 AND ParentID = ?2 AND Attribute = ?3) \
             SELECT ID FROM own UNION SELECT ID FROM djmdMyTag WHERE ParentID IN own",
        )?;
        Ok(stmt
            .query_map(
                rusqlite::params![CATEGORY_NAME, ROOT_PARENT, ATTRIBUTE_CATEGORY],
                |row| row.get(0),
            )?
            .collect::<Result<_, _>>()?)
    }

    /// A hash of each row by a hash of its primary key.
    fn rows(
        &self,
        table: &str,
        columns: &Columns,
        owned: &BTreeSet<String>,
    ) -> Result<HashMap<Hash, Hash>, RekordboxError> {
        let mut out = HashMap::new();
        if columns.is_empty() {
            return Ok(out);
        }
        let list: Vec<String> = columns.keys().map(|column| quoted(column)).collect();
        let owner = match table {
            "djmdMyTag" => Some("ID"),
            "djmdSongMyTag" => Some("MyTagID"),
            _ => None,
        }
        .and_then(|name| columns.keys().position(|column| column == name));
        let has_key = columns.values().any(|pk| *pk > 0);
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {} FROM {}",
            list.join(", "),
            quoted(table)
        ))?;
        let mut rows = stmt.query([])?;
        let mut repeats: HashMap<Hash, u64> = HashMap::new();
        while let Some(row) = rows.next()? {
            if let Some(at) = owner
                && let ValueRef::Text(id) = row.get_ref(at)?
                && owned.contains(&*String::from_utf8_lossy(id))
            {
                continue;
            }
            let mut key = blake3::Hasher::new();
            let mut contents = blake3::Hasher::new();
            for (at, pk) in columns.values().enumerate() {
                let value = row.get_ref(at)?;
                hash_value(&mut contents, value);
                if *pk > 0 {
                    hash_value(&mut key, value);
                }
            }
            let contents: Hash = contents.finalize().into();
            if !has_key {
                // Equal rows are told apart by counting them.
                let seen = repeats.entry(contents).or_default();
                *seen += 1;
                key.update(&contents).update(&seen.to_le_bytes());
            }
            out.insert(key.finalize().into(), contents);
        }
        Ok(out)
    }
}

/// Adds a value with its type and length, so no two rows look alike.
fn hash_value(hasher: &mut blake3::Hasher, value: ValueRef<'_>) {
    let (kind, bytes): (u8, &[u8]) = match value {
        ValueRef::Null => (0, &[]),
        ValueRef::Integer(number) => (1, &number.to_le_bytes()),
        ValueRef::Real(number) => (2, &number.to_le_bytes()),
        ValueRef::Text(bytes) => (3, bytes),
        ValueRef::Blob(bytes) => (4, bytes),
    };
    hasher
        .update(&[kind])
        .update(&(bytes.len() as u64).to_le_bytes())
        .update(bytes);
}
