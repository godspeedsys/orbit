//! Work package: Storage and sync. The `.orb` file (10.5): SQLite holding source and its history, never geometry.
//!
//! **Using it.** [`Store::replica`] loads what `Replica::from_parts` takes. After every step of the replica hand
//! `Replica::take_dirty` to [`Store::commit`], also between `Replica::next_request` and carrying the request out: that commit
//! is what marks the changes of a push as sent. `Request::LocalLog` is answered by [`Store::log`]. After **any** error of
//! `commit` the file is as it was before it and behind the replica: load the replica again.
#![forbid(unsafe_code)]
// "No panics" (section 14).
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::todo
    )
)]

use std::cell::{Cell, OnceCell};
use std::fmt;

pub mod blobs;
#[cfg(test)]
mod crash;
#[cfg(test)]
mod kills;
pub mod load;
pub mod log;
pub mod migrate;
mod notices;
mod row;
pub mod save;
pub mod schema;
pub mod texts;

pub use blobs::Blob;

use orbit_core::doc::encode::DecodeError;
use orbit_core::ids::{DocId, IdSource};

/// An open `.orb` file (10.5). Its methods stand in the files that implement them: `create` and `open` in `schema.rs`,
/// `replica` in `load.rs`, `commit` in `save.rs`, `log` and `data_version` in `log.rs`, `text_base` in `texts.rs`, `blob` in `blobs.rs`.
pub struct Store {
    db: rusqlite::Connection,
    doc: DocId,
    /// the file format this program knows
    format: i64,
    /// Why nothing may be written. It can come to that while the file is open: `Store::examine` says so.
    read_only: OnceCell<String>,
    /// What the file held when `replica` or `commit` last touched it. None: `commit` has nothing to go by.
    stored: Cell<Option<load::Stored>>,
}

/// Why the store could not do what it was asked.
#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    /// The file is not an `.orb` this program knows: another application's, or an `ORB1` file, which held meshes and is
    /// "recognised and not migrated" (10.5).
    NotOrb(String),
    /// The file is an `.orb`, but what it holds does not decode.
    Corrupt(String),
    /// The file, or the document in it, is from a newer program, or cannot be written safely, and this program only reads
    /// it (10.5). What it says is what `Store::read_only` says.
    ReadOnly(String),
    /// Another process has written to the file since `Store::replica` read it: the head of `log_changes` or
    /// `local_pending` moved. Nothing was written; load the replica again, make the edit again, and commit (10.5, "Several
    /// processes on one file").
    Moved,
    /// What was asked for does not go with this file: it exists already, the replica was not loaded from it or has steps it was
    /// not told of, a blob is not what it says, or a remote is not a plain URL. Nothing was written.
    Refused(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Sqlite(e) => write!(f, "{e}"),
            StoreError::NotOrb(why) => write!(f, "not an .orb file: {why}"),
            StoreError::Corrupt(why) => write!(f, "damaged .orb file: {why}"),
            StoreError::ReadOnly(why) => write!(f, "opened read-only: {why}"),
            StoreError::Moved => write!(f, "another process has changed the file"),
            StoreError::Refused(why) => write!(f, "nothing was written: {why}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Sqlite(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> StoreError {
        use rusqlite::ErrorCode;
        match e {
            // A value of the wrong type or size, or text that is not UTF-8.
            rusqlite::Error::FromSqlConversionFailure(..)
            | rusqlite::Error::IntegralValueOutOfRange(..)
            | rusqlite::Error::InvalidColumnType(..) => StoreError::Corrupt(e.to_string()),
            _ => match e.sqlite_error_code() {
                Some(ErrorCode::NotADatabase) => StoreError::NotOrb(e.to_string()),
                Some(ErrorCode::DatabaseCorrupt) => StoreError::Corrupt(e.to_string()),
                _ => StoreError::Sqlite(e),
            },
        }
    }
}

impl From<DecodeError> for StoreError {
    fn from(e: DecodeError) -> StoreError {
        match e {
            DecodeError::NewerFormat(format) => {
                StoreError::ReadOnly(format!("E-FORMAT-NEWER: a change is in op format {format}"))
            }
            DecodeError::Undecodable(why) => StoreError::Corrupt(why),
        }
    }
}

/// The random id source of the store: "random 128-bit values in UUIDv7 layout" (10.1).
#[derive(Clone, Copy, Debug, Default)]
pub struct RandomIds;

impl IdSource for RandomIds {
    fn next(&mut self) -> u128 {
        uuid::Uuid::now_v7().as_u128()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_ids_are_uuid_v7() {
        let mut ids = RandomIds;
        let (a, b) = (ids.next(), ids.next());
        assert_ne!(a, b);
        assert_eq!((a >> 76) & 0xf, 7);
    }
}
