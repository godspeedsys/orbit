//! Work package: Storage and sync. Implements the asset rows, `doc_blobs` (10.5, 10.6). "A blob is kept while any field, live
//! or tombstoned, names it", so a row with bytes is never deleted: tombstones are for ever, and nothing collects the bytes
//! that only an overwritten field named. A row without bytes is a request to fetch them, and goes when no field names it.

use std::collections::{BTreeMap, BTreeSet};

use orbit_core::sync::{BlobHash, MAX_BLOB_BYTES};
use rusqlite::{params, Connection, OptionalExtension};

use crate::row::{one_row, rows, signed, unsigned};
use crate::{Store, StoreError};

/// The type of an asset nobody has said the type of.
const UNKNOWN: &str = "application/octet-stream";

/// One row of `doc_blobs`: a binary asset, addressed by its content (10.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blob {
    pub hash: BlobHash,
    /// 0 while the bytes have not been fetched
    pub size: u64,
    pub mime: String,
    /// None: referenced but not fetched yet.
    pub bytes: Option<Vec<u8>>,
}

impl Blob {
    /// An asset that is at hand.
    pub fn new(mime: &str, bytes: Vec<u8>) -> Blob {
        Blob { hash: BlobHash::of(&bytes), size: bytes.len() as u64, mime: mime.into(), bytes: Some(bytes) }
    }

    /// One that a sync has fetched, an entry of `SyncOutcome::blobs`. A transport does not say what type it is of.
    pub fn fetched(bytes: Vec<u8>) -> Blob {
        Blob::new(UNKNOWN, bytes)
    }

    /// Whether the bytes are what the rest says, and not too many.
    fn check(&self) -> Result<(), String> {
        let Some(bytes) = &self.bytes else { return Ok(()) };
        if bytes.len() > MAX_BLOB_BYTES {
            return Err(format!("E-ASSET-TOO-LARGE: an asset is at most {} MiB", MAX_BLOB_BYTES >> 20));
        }
        if self.size != bytes.len() as u64 || self.hash != BlobHash::of(bytes) {
            return Err("the bytes of an asset are not those of its hash".into());
        }
        Ok(())
    }
}

impl Store {
    /// The asset with a content hash, or None when the file has no row for it. Section 10.6; 15.2 item 8.
    pub fn blob(&self, hash: BlobHash) -> Result<Option<Blob>, StoreError> {
        let mut select = self.db.prepare_cached("SELECT size, mime, bytes FROM doc_blobs WHERE hash = ?1")?;
        let read = select.query_row([hash.0], |row| {
            Ok(Blob { hash, size: unsigned(row.get(0)?), mime: row.get(1)?, bytes: row.get(2)? })
        });
        let blob = read.optional()?;
        if let Some(Err(why)) = blob.as_ref().map(Blob::check) {
            return Err(StoreError::Corrupt(why));
        }
        Ok(blob)
    }

    /// The assets that a field names and the file has no bytes for: what to ask `Replica::fetch_blobs` for. A field of the
    /// confirmed document or of the one with the pending changes, as of the last `commit`. Section 10.6.
    pub fn missing_blobs(&self) -> Result<Vec<BlobHash>, StoreError> {
        rows(&self.db, "SELECT hash FROM doc_blobs WHERE typeof(bytes) = 'null' ORDER BY hash", |row| {
            Ok(BlobHash(row.get(0)?))
        })
    }
}

/// Adds assets. A row that has its bytes keeps them, since they can be no others; what may be new is the type.
pub(crate) fn write(db: &Connection, blobs: &[Blob]) -> Result<(), StoreError> {
    let mut insert = db.prepare_cached(
        "INSERT INTO doc_blobs (hash, size, mime, bytes) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (hash) DO UPDATE SET
           size = CASE WHEN bytes IS NULL THEN excluded.size ELSE size END,
           mime = CASE WHEN mime = ?5 THEN excluded.mime ELSE mime END,
           bytes = coalesce(bytes, excluded.bytes)",
    )?;
    for blob in blobs {
        blob.check().map_err(StoreError::Refused)?;
        insert.execute(params![blob.hash.0, signed(blob.size), blob.mime, blob.bytes, UNKNOWN])?;
    }
    Ok(())
}

/// Makes the rows without bytes, "NULL: referenced but not fetched yet", those of the assets that are named and not at hand.
/// `named` is all that any field names, `Replica::assets`.
pub(crate) fn keep_named(db: &Connection, named: &BTreeSet<BlobHash>) -> Result<(), StoreError> {
    // `typeof` is answered without reading the bytes, which can be 20 MiB in each row.
    let there: BTreeMap<BlobHash, bool> =
        rows(db, "SELECT hash, typeof(bytes) = 'null' FROM doc_blobs", |row| Ok((BlobHash(row.get(0)?), row.get(1)?)))?
            .into_iter()
            .collect();
    for hash in named.iter().filter(|hash| !there.contains_key(hash)) {
        db.prepare_cached("INSERT INTO doc_blobs (hash, size, mime, bytes) VALUES (?1, 0, ?2, NULL)")?
            .execute(params![hash.0, UNKNOWN])?;
    }
    for (hash, _) in there.iter().filter(|(hash, missing)| **missing && !named.contains(hash)) {
        db.prepare_cached("DELETE FROM doc_blobs WHERE hash = ?1")?.execute([hash.0])?;
    }
    Ok(())
}

/// Whether there is a row, or anything that may name an asset. The log is not asked: what it names and no field does, nobody
/// needs.
pub(crate) fn any(db: &Connection) -> Result<bool, StoreError> {
    let sql = "SELECT EXISTS (SELECT 1 FROM doc_blobs)
                   OR EXISTS (SELECT 1 FROM local_pending WHERE instr(ops, CAST('sha256:' AS BLOB)) > 0)
                   OR EXISTS (SELECT 1 FROM doc_fields WHERE instr(expr, 'sha256:') > 0)";
    one_row(db, sql, |row| Ok(row.get(0)?))
}
