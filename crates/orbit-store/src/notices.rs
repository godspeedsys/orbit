//! Work package: Storage and sync. Implements the notice rows, `local_notices` (10.5, 10.6). A notice that the user has
//! acknowledged stays in the table, marked as seen.

use orbit_core::doc::encode::{decode_notice, encode_notice};
use orbit_core::sync::Notice;
use rusqlite::{params, Connection};

use crate::row::{rows, signed};
use crate::StoreError;

/// The notices nobody has acknowledged, the oldest first.
pub(crate) fn read(db: &Connection) -> Result<Vec<Notice>, StoreError> {
    rows(db, "SELECT notice FROM local_notices WHERE seen = 0 ORDER BY n", |row| {
        Ok(decode_notice(&row.get::<_, Vec<u8>>(0)?)?)
    })
}

/// Marks the oldest `acknowledged` as seen, then adds the new ones.
pub(crate) fn write(db: &Connection, acknowledged: usize, new: &[Notice]) -> Result<(), StoreError> {
    if acknowledged > 0 {
        let oldest = "SELECT n FROM local_notices WHERE seen = 0 ORDER BY n LIMIT ?1";
        db.prepare_cached(&format!("UPDATE local_notices SET seen = 1 WHERE n IN ({oldest})"))?
            .execute([signed(acknowledged as u64)])?;
    }
    let mut insert = db.prepare_cached("INSERT INTO local_notices (notice) VALUES (?1)")?;
    for notice in new {
        insert.execute(params![encode_notice(notice)])?;
    }
    Ok(())
}
