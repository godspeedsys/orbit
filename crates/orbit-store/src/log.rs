//! Work package: Storage and sync. Implements the confirmed log, `log_changes` (10.5, 10.6).

use orbit_core::doc::encode::encode_ops;
use orbit_core::ids::ReplicaId;
use orbit_core::sync::Pulled;
use rusqlite::{params, Connection, Row};

use crate::row::{change, id, signed, unsigned};
use crate::{Store, StoreError};

/// The columns that [`read`] takes.
pub(crate) const COLUMNS: &str =
    "seq, replica, user_id, server_ms, hash, change_id, prev, base_seq, base_hash, format, apply_rev, label, ops";

/// A row of the log, with its log hash.
pub(crate) fn read(row: &Row<'_>) -> Result<(Pulled, [u8; 32]), StoreError> {
    let pulled = Pulled {
        seq: unsigned(row.get(0)?),
        change: change(row, 5, ReplicaId(id(row, 1)?))?,
        user: row.get(2)?,
        server_ms: row.get::<_, Option<i64>>(3)?.map(unsigned),
    };
    Ok((pulled, row.get(4)?))
}

/// Appends rows. Whether one of them names an asset is the answer.
pub(crate) fn append(db: &Connection, new: &[(Pulled, [u8; 32])]) -> Result<bool, StoreError> {
    let marks = "?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13";
    let mut insert = db.prepare_cached(&format!("INSERT INTO log_changes ({COLUMNS}) VALUES ({marks})"))?;
    let mut assets = false;
    for (Pulled { seq, change, user, server_ms }, hash) in new {
        let ops = encode_ops(&change.ops);
        assets |= names_asset(&ops);
        insert.execute(params![
            signed(*seq),
            change.replica.0.to_be_bytes(),
            user,
            server_ms.map(signed),
            hash,
            change.id.0.to_be_bytes(),
            change.prev.0.to_be_bytes(),
            signed(change.base_seq),
            change.base_hash,
            change.format,
            change.apply_rev,
            change.label,
            ops,
        ])?;
    }
    Ok(assets)
}

/// Whether encoded ops may hold an `asset("sha256:…")`.
pub(crate) fn names_asset(ops: &[u8]) -> bool {
    ops.windows(7).any(|text| text == b"sha256:")
}

impl Store {
    /// The confirmed changes after sequence number `after`, at most `max_count` of them, in order: what answers
    /// `Request::LocalLog`. Section 10.6; 15.2 item 8.
    pub fn log(&self, after: u64, max_count: u32) -> Result<Vec<Pulled>, StoreError> {
        let sql = format!("SELECT {COLUMNS} FROM log_changes WHERE seq > ?1 ORDER BY seq LIMIT ?2");
        let mut select = self.db.prepare_cached(&sql)?;
        let mut rows = select.query(params![i64::try_from(after).unwrap_or(i64::MAX), max_count])?;
        let mut page = Vec::new();
        while let Some(row) = rows.next()? {
            page.push(read(row)?.0);
        }
        Ok(page)
    }

    /// `PRAGMA data_version`, which moves when another process has written to the file. "A viewer polls" it, and reloads
    /// when it moves. Section 10.5.
    ///
    /// The number means something only beside another one from this same `Store`, whose own commits do not move it.
    pub fn data_version(&self) -> Result<u64, StoreError> {
        Ok(unsigned(data_version(&self.db)?))
    }
}

pub(crate) fn data_version(db: &Connection) -> Result<i64, StoreError> {
    Ok(db.pragma_query_value(None, "data_version", |row| row.get(0))?)
}
