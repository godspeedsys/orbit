//! Work package: Storage and sync. How ids, hashes and numbers stand in the columns of 10.5: an id is 16 bytes, most
//! significant first, a hash 32.

use orbit_core::doc::encode::decode_log_ops;
use orbit_core::doc::{Change, Slot};
use orbit_core::ids::{ChangeId, ReplicaId};
use rusqlite::{Connection, Row};

use crate::StoreError;

pub fn id(row: &Row<'_>, at: usize) -> rusqlite::Result<u128> {
    row.get(at).map(u128::from_be_bytes)
}

pub fn id_or_null(row: &Row<'_>, at: usize) -> rusqlite::Result<Option<u128>> {
    Ok(row.get::<_, Option<[u8; 16]>>(at)?.map(u128::from_be_bytes))
}

/// The slot whose writer is in column `by` and whose toucher in `touched`.
pub fn slot(row: &Row<'_>, by: usize, touched: usize) -> rusqlite::Result<Slot> {
    Ok(Slot { by: ChangeId(id(row, by)?), touched: ChangeId(id(row, touched)?) })
}

/// A number as SQLite holds it. One above `i64::MAX`, which only a faulty peer can have put in a change, shows as a negative
/// one: it is part of what is hashed, so it has to come back as it was.
pub fn signed(number: u64) -> i64 {
    number as i64
}

/// Reads what `signed` made.
pub fn unsigned(number: i64) -> u64 {
    number as u64
}

/// Reads the columns `change_id, prev, base_seq, base_hash, format, apply_rev, label, ops`, from `at` on: the part of a
/// change that every table of changes has.
///
/// Ops that do not decode are no error. In the log they are a change like any other (10.2), and a change made here can hold
/// an op that its own format cannot state: it has no effect, and must not keep the file from opening.
pub fn change(row: &Row<'_>, at: usize, replica: ReplicaId) -> Result<Change, StoreError> {
    let format = row.get(at + 4)?;
    let ops: Vec<u8> = row.get(at + 7)?;
    Ok(Change {
        id: ChangeId(id(row, at)?),
        replica,
        prev: ChangeId(id(row, at + 1)?),
        base_seq: unsigned(row.get(at + 2)?),
        base_hash: row.get(at + 3)?,
        format,
        apply_rev: row.get(at + 5)?,
        label: row.get(at + 6)?,
        ops: decode_log_ops(format, &ops)?,
    })
}

/// All rows of a query that takes no parameters.
pub fn rows<T>(
    db: &Connection,
    sql: &str,
    read: impl Fn(&Row<'_>) -> Result<T, StoreError>,
) -> Result<Vec<T>, StoreError> {
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([])?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        all.push(read(row)?);
    }
    Ok(all)
}

/// The row of a table that has exactly one.
pub fn one_row<T>(
    db: &Connection,
    sql: &str,
    read: impl Fn(&Row<'_>) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let mut all = rows(db, sql, read)?;
    match (all.pop(), all.is_empty()) {
        (Some(row), true) => Ok(row),
        _ => Err(StoreError::Corrupt(format!("not one row: {sql}"))),
    }
}
