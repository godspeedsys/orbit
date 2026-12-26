//! Work package: Storage and sync. Implements the text base rows, `local_texts` (10.4, 10.5). The column `idmap` holds the ids
//! one after the other, 16 bytes each, in the order of `TextBase.idmap`.

use orbit_core::ids::RecordId;
use orbit_core::lang::TextBase;
use rusqlite::{params, Connection, OptionalExtension};

use crate::row::{signed, unsigned};
use crate::{Store, StoreError};

impl Store {
    /// The base row of a text file path, or None when the file was never exported or imported here. "The store keeps one
    /// base row per text file path." Section 10.4.
    ///
    /// The path is a key and no more: the caller spells a file always the same way.
    pub fn text_base(&self, path: &str) -> Result<Option<TextBase>, StoreError> {
        let mut select = self.db.prepare_cached("SELECT text, idmap, seq FROM local_texts WHERE path = ?1")?;
        let row = select
            .query_row([path], |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?, row.get::<_, i64>(2)?)));
        let Some((text, idmap, seq)) = row.optional()? else { return Ok(None) };
        let damaged = |what: &str| StoreError::Corrupt(format!("the base row of {path}: {what}"));
        let text = String::from_utf8(text).map_err(|_| damaged("the text is not UTF-8"))?;
        let ids = idmap.chunks(16).map(|id| Some(RecordId(u128::from_be_bytes(id.try_into().ok()?))));
        let idmap = ids.collect::<Option<_>>().ok_or_else(|| damaged("the id map is cut short"))?;
        Ok(Some(TextBase { path: path.into(), text, idmap, seq: unsigned(seq) }))
    }
}

/// "A new export or import replaces the row."
pub(crate) fn write(db: &Connection, base: &TextBase) -> Result<(), StoreError> {
    let idmap: Vec<u8> = base.idmap.iter().flat_map(|id| id.0.to_be_bytes()).collect();
    db.execute(
        "INSERT INTO local_texts (path, text, idmap, seq) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (path) DO UPDATE SET text = excluded.text, idmap = excluded.idmap, seq = excluded.seq",
        params![base.path, base.text.as_bytes(), idmap, signed(base.seq)],
    )?;
    Ok(())
}

/// The log is about to be sequenced anew, by the server: no number of the old one says what the author of a text had seen.
/// 0 claims nothing, so a foreign change the author had not seen is never passed over in silence.
pub(crate) fn forget_seqs(db: &Connection) -> Result<(), StoreError> {
    db.execute("UPDATE local_texts SET seq = 0", [])?;
    Ok(())
}
