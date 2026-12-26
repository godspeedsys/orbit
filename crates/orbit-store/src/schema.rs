//! Work package: Storage and sync. Implements the schema of 10.5, and creating and opening a file.

use std::cell::{Cell, OnceCell};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use orbit_core::doc::{APPLY_REV, OP_FORMAT};
use orbit_core::ids::{DocId, IdSource, ReplicaId};
use rusqlite::{params, Connection, DatabaseName, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};

use crate::migrate::{self, Migration, MIGRATIONS};
use crate::row::{id, one_row, unsigned};
use crate::{RandomIds, Store, StoreError};

/// 'ORB2', the `application_id` of every file this program writes.
pub const APPLICATION_ID: i64 = 0x4F52_4232;
/// 'ORB1': files that "held meshes, not a model; they are recognised and not migrated" (10.5).
const ORB1: i64 = 0x4F52_4231;
/// The file format this program writes, the `user_version` of 10.5. A change to [`SCHEMA`] raises it and adds the
/// [`Migration`] that brings an older file there.
pub const FILE_FORMAT: i64 = 2;

/// The schema of file format 2, that of 10.5: "table prefixes state the sync boundary: `doc_` and `log_` are synced content,
/// `local_` never leaves the machine."
///
/// It has two additions, both marked `10.5+`. `local_undo.joined`: an undo can take several changes and is still one step.
/// The columns of `local_refused` between `change_id` and `label`: a refused change is a whole change, and its ops cannot be
/// read without their format.
pub const SCHEMA: &str = r#"
PRAGMA application_id = 0x4F524232;      -- 'ORB2'
PRAGMA user_version   = 2;               -- file format version
PRAGMA journal_mode   = DELETE;          -- one self-contained file whenever no process has it open

CREATE TABLE orb_meta (                  -- one row
  doc_id     BLOB NOT NULL,              -- 16 bytes
  format     INTEGER NOT NULL,           -- the op format of this document's log (1)
  sequencer  TEXT NOT NULL CHECK (sequencer IN ('local', 'remote')),
  created_by TEXT NOT NULL
);

-- SOURCE: the confirmed state, exactly the fold of log_changes in seq order.
CREATE TABLE doc_records (
  id       BLOB PRIMARY KEY,             -- 16 bytes
  parent   BLOB REFERENCES doc_records(id),
  pos      INTEGER NOT NULL,             -- index among siblings; a local materialisation of Document.order
  kind     TEXT NOT NULL,                -- 'block:wall', 'block:@<id>' (a defined kind), 'group', 'let', 'param', 'define',
                                         -- 'for', 'if', 'else', 'require', 'defaults:wall', 'section:symbol'
  name     TEXT,
  note     TEXT,
  deleted  INTEGER NOT NULL DEFAULT 0,
  name_by  BLOB NOT NULL, place_by BLOB NOT NULL, live_by BLOB NOT NULL, note_by BLOB NOT NULL,  -- writers (10.2)
  name_at  BLOB NOT NULL, place_at BLOB NOT NULL, live_at BLOB NOT NULL, note_at BLOB NOT NULL   -- last touched by
) WITHOUT ROWID;
CREATE INDEX doc_records_tree ON doc_records(parent, pos);

CREATE TABLE doc_fields (
  record  BLOB NOT NULL REFERENCES doc_records(id),
  name    TEXT NOT NULL,
  expr    TEXT,                          -- ExprSrc: canonical text with @id references; NULL: reset to default
  by      BLOB NOT NULL,                 -- writer
  touched BLOB NOT NULL,                 -- last touched by
  PRIMARY KEY (record, name)
) WITHOUT ROWID;

CREATE TABLE doc_blobs (                 -- binary assets, addressed by content; never in the log (10.6)
  hash BLOB PRIMARY KEY,                 -- SHA-256 of the bytes
  size INTEGER NOT NULL, mime TEXT NOT NULL,
  bytes BLOB                             -- NULL: referenced but not fetched yet
) WITHOUT ROWID;

-- LOG: confirmed changes, immutable, the unit of sync.
CREATE TABLE log_changes (
  seq       INTEGER PRIMARY KEY,         -- dense from 1; assigned by the sequencer
  change_id BLOB NOT NULL UNIQUE,
  replica   BLOB NOT NULL,
  prev      BLOB NOT NULL,
  base_seq  INTEGER NOT NULL,
  base_hash BLOB NOT NULL,
  format    INTEGER NOT NULL,
  apply_rev INTEGER NOT NULL,
  label     TEXT NOT NULL,
  ops       BLOB NOT NULL,               -- canonical JSON
  hash      BLOB NOT NULL,               -- the log hash h_seq (10.2)
  user_id   TEXT,                        -- the server's record of who pushed it and when; outside the hash,
  server_ms INTEGER                      -- absent for a locally sequenced change
);

-- LOCAL: this replica only.
CREATE TABLE local_replica ( replica_id BLOB NOT NULL, remote TEXT, pulled INTEGER NOT NULL DEFAULT 0,
                             folded_rev INTEGER NOT NULL );   -- remote: a URL, never a credential. folded_rev: the apply
                                                              -- revision that produced doc_*; another program re-folds on open
CREATE TABLE local_pending (             -- made here, not yet confirmed, in order
  n INTEGER PRIMARY KEY AUTOINCREMENT, change_id BLOB NOT NULL UNIQUE, prev BLOB NOT NULL,
  base_seq INTEGER NOT NULL, base_hash BLOB NOT NULL, format INTEGER NOT NULL, apply_rev INTEGER NOT NULL,
  label TEXT NOT NULL, ops BLOB NOT NULL, sent INTEGER NOT NULL DEFAULT 0,
  waits_for BLOB                         -- an undo held until this change is confirmed (10.3)
);
CREATE TABLE local_mine ( change_id BLOB PRIMARY KEY );   -- every change made in this file: what "my own" means (10.6)
CREATE TABLE local_refused (             -- made here and not taken, kept for the author, in the order of the rowid
  change_id BLOB PRIMARY KEY, prev BLOB NOT NULL, base_seq INTEGER NOT NULL, base_hash BLOB NOT NULL,   -- 10.5+
  format INTEGER NOT NULL, apply_rev INTEGER NOT NULL,                                                  -- 10.5+
  label TEXT NOT NULL, ops BLOB NOT NULL, reason TEXT NOT NULL
);
CREATE TABLE local_undo (
  n INTEGER PRIMARY KEY AUTOINCREMENT, change_id BLOB NOT NULL, inverse BLOB NOT NULL,
  confirmed INTEGER NOT NULL,            -- 0: the inverse is still the provisional one
  state TEXT NOT NULL CHECK (state IN ('done', 'undone')),
  joined INTEGER NOT NULL DEFAULT 0      -- 10.5+: 1: one step with the row before it
);
CREATE TABLE local_notices ( n INTEGER PRIMARY KEY AUTOINCREMENT, notice BLOB NOT NULL, seen INTEGER NOT NULL DEFAULT 0 );
CREATE TABLE local_texts ( path TEXT PRIMARY KEY, text BLOB NOT NULL, idmap BLOB NOT NULL, seq INTEGER NOT NULL );   -- 10.4
CREATE TABLE local_migrations ( version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL );
"#;

/// The columns of a table, each with its type; none when there is no such table.
fn columns(db: &Connection, table: &str) -> Result<BTreeSet<String>, StoreError> {
    let mut names = db.prepare("SELECT name || ' ' || type FROM pragma_table_info(?1)")?;
    let names = names.query_map([table], |row| row.get(0))?.collect::<Result<_, _>>()?;
    Ok(names)
}

/// Whether every table of [`SCHEMA`] is there with every column. A file may hold more, such as an index somebody added.
///
/// The answer is why nothing may be written to the file, when it holds what makes SQLite change more than it is told to, or
/// less, and say nothing. A commit to such a file could succeed and leave another document than was committed. It can be
/// read all the same.
fn check_shape(db: &Connection) -> Result<Option<String>, StoreError> {
    let model = Connection::open_in_memory()?;
    model.execute_batch(SCHEMA)?;
    let mut tables =
        model.prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?;
    let tables: Vec<String> = tables.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
    let mut unsafe_to_write = trigger(db)?;
    let mut definition =
        db.prepare("SELECT lower(sql) FROM sqlite_schema WHERE type = 'table' AND name = ?1 COLLATE NOCASE")?;
    let mut cascades = db.prepare(
        "SELECT count(*) FROM pragma_foreign_key_list(?1) WHERE on_update <> 'NO ACTION' OR on_delete <> 'NO ACTION'",
    )?;
    for table in tables {
        let Some(sql) = definition.query_row([&table], |row| row.get::<_, String>(0)).optional()? else {
            return Err(StoreError::Corrupt(format!("there is no table {table}")));
        };
        if sql.starts_with("create virtual") {
            return Err(StoreError::Corrupt(format!("the table {table} is a virtual one")));
        }
        // `ON CONFLICT IGNORE` and `REPLACE` drop rows, and so do the actions of a foreign key.
        if sql.contains("conflict") || cascades.query_row([&table], |row| row.get::<_, i64>(0))? > 0 {
            unsafe_to_write.get_or_insert(format!("the table {table} has a rule that can drop rows unseen"));
        }
        let there = columns(db, &table)?;
        if let Some(missing) = columns(&model, &table)?.difference(&there).next() {
            return Err(StoreError::Corrupt(format!("the table {table} has no column {missing}")));
        }
    }
    Ok(unsafe_to_write)
}

/// Why a file that has a trigger may not be written: SQLite runs it inside every transaction of this program.
pub(crate) fn trigger(db: &Connection) -> Result<Option<String>, StoreError> {
    let sql = "SELECT name FROM sqlite_schema WHERE type = 'trigger' ORDER BY name LIMIT 1";
    let name: Option<String> = db.query_row(sql, [], |row| row.get(0)).optional()?;
    Ok(name.map(|name| format!("the file has a trigger, {name}, that can change what is written to it")))
}

/// Why this program, whose file format is `format`, may only read a file: the file or its document is from a newer program,
/// or it is not safe to write to.
fn why_read_only(db: &Connection, format: i64) -> Result<Option<String>, StoreError> {
    let version = migrate::version(db)?;
    if version > format {
        return Ok(Some(format!("the file is in format {version}, and this program knows {format}: update it")));
    }
    let unsafe_to_write = check_shape(db)?;
    let (_, op_format) = meta(db)?;
    if op_format > OP_FORMAT {
        return Ok(Some(format!(
            "E-FORMAT-NEWER: the document is in op format {op_format}, and this program knows {OP_FORMAT}"
        )));
    }
    Ok(unsafe_to_write)
}

/// Whether `url` is an absolute URL of a scheme that a remote can have, with no user name and no password in it.
///
/// It says what is allowed, as programs read the same text in different ways: to many of them a backslash is a slash, a line
/// break is nothing, slashes too many are skipped, and what has no scheme gets one.
fn check_remote(url: &str) -> Result<(), &'static str> {
    let (scheme, rest) = url.split_once("://").ok_or("it does not begin with a scheme, as in https://")?;
    if !["https", "http", "wss", "ws"].iter().any(|known| scheme.eq_ignore_ascii_case(known)) {
        return Err("its scheme is not https, http, wss or ws");
    }
    if url.chars().any(|c| c == '\\' || c.is_whitespace() || c.is_control()) {
        return Err("it holds a space, a backslash or a control character");
    }
    match rest.split(['/', '?', '#']).next() {
        None | Some("") => Err("it names no server"),
        Some(authority) if authority.contains('@') => Err("it holds a user name or a password"),
        Some(_) => Ok(()),
    }
}

/// Whether the file ends with a page. SQLite notices when whole pages are missing at the end and not when a part of the last
/// one is, which may be a page that nobody reads for long.
fn check_length(db: &Connection, path: &Path) -> Result<(), StoreError> {
    // Within a transaction no other process is at work on the end of the file, nor has a crash left one to be undone.
    let tx = db.unchecked_transaction()?;
    tx.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
    let page: i64 = tx.pragma_query_value(None, "page_size", |row| row.get(0))?;
    let whole = std::fs::metadata(path).is_ok_and(|file| file.len() % unsigned(page).max(1) == 0);
    tx.finish()?;
    if whole {
        Ok(())
    } else {
        Err(StoreError::Corrupt("the file is cut short".into()))
    }
}

/// What every connection is set to before it reads anything. A file may come from anybody.
fn configure(db: &Connection) -> Result<(), StoreError> {
    db.busy_timeout(Duration::from_secs(5))?;
    db.set_prepared_statement_cache_capacity(64);
    db.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA cell_size_check = ON; PRAGMA foreign_keys = ON;")?;
    Ok(())
}

impl Store {
    /// Creates the `.orb` file of a document with no history, sequenced locally, with a replica id of its own. There must
    /// not be anything at `path` yet but an empty file. Section 10.5.
    ///
    /// The file is made in one transaction: after a crash it is whole, or `create` can be called again.
    pub fn create(path: &Path, doc: DocId) -> Result<Store, StoreError> {
        let exists = || StoreError::Refused(format!("{} already exists", path.display()));
        let holds_something = || std::fs::metadata(path).is_ok_and(|there| there.len() > 0);
        if holds_something() {
            // What a killed `create` has left is taken back by SQLite as soon as it reads the file. Anything else stays.
            let db =
                Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX);
            db.and_then(|db| db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))).ok();
            if holds_something() {
                return Err(exists());
            }
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut db = Connection::open_with_flags(path, flags)?;
        configure(&db)?;
        let replica = ReplicaId(RandomIds.next());
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Another process may have been faster.
        if tx.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get::<_, i64>(0))? > 0 {
            return Err(exists());
        }
        tx.execute_batch(SCHEMA)?;
        tx.execute(
            "INSERT INTO orb_meta (doc_id, format, sequencer, created_by) VALUES (?1, ?2, 'local', ?3)",
            params![doc.0.to_be_bytes(), OP_FORMAT, concat!("orbit ", env!("CARGO_PKG_VERSION"))],
        )?;
        tx.execute(
            "INSERT INTO local_replica (replica_id, remote, pulled, folded_rev) VALUES (?1, NULL, 0, ?2)",
            params![replica.0.to_be_bytes(), APPLY_REV],
        )?;
        migrate::record(&tx, FILE_FORMAT)?;
        tx.commit()?;
        Store::over(db, FILE_FORMAT)
    }

    /// Opens an `.orb` file: "ordered SQL migrations run in one transaction on open; a file from a newer program opens
    /// read-only", and so does one whose document is in a newer op format, and one that cannot be written, or not safely:
    /// [`Store::read_only`] says so. Section 10.5.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        Store::open_with(path, FILE_FORMAT, MIGRATIONS)
    }

    /// `open` for a program whose file format is `format`.
    pub(crate) fn open_with(path: &Path, format: i64, migrations: &[Migration]) -> Result<Store, StoreError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut db = Connection::open_with_flags(path, flags)?;
        configure(&db)?;
        match db.pragma_query_value(None, "application_id", |row| row.get(0))? {
            APPLICATION_ID => {}
            ORB1 => {
                return Err(StoreError::NotOrb("it is in the format ORB1, which held meshes and not a model".into()))
            }
            other => return Err(StoreError::NotOrb(format!("its application id is {other:#010x}"))),
        }
        check_length(&db, path)?;
        migrate::run(&mut db, format, migrations)?;
        Store::over(db, format)
    }

    /// A store over a file that is this program's own or a newer one's.
    fn over(db: Connection, format: i64) -> Result<Store, StoreError> {
        let why = why_read_only(&db, format)?;
        let doc = match (meta(&db), &why) {
            (Err(_), Some(why)) => return Err(StoreError::ReadOnly(why.clone())),
            (read, _) => read?.0,
        };
        let store = Store { db, doc, format, read_only: OnceCell::new(), stored: Cell::new(None) };
        if let Some(why) = why {
            store.only_read(why)?;
        } else if store.db.is_readonly(DatabaseName::Main)? {
            store.only_read("the file cannot be written".into())?;
        } else if store.db.pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0))? != "delete" {
            // Somebody else's setting. It stays when another process has the file open, and does no harm then.
            store.db.pragma_update_and_check(None, "journal_mode", "DELETE", |_| Ok(())).ok();
        }
        Ok(store)
    }

    /// Looks at the file again as `open` did, in the transaction the caller has begun. A newer program may have migrated it
    /// since, and then this one may no longer write to it, whatever it was when it was opened.
    ///
    /// `commit` need not call this: what `replica` has seen stands for as long as `data_version` does.
    pub(crate) fn examine(&self) -> Result<(), StoreError> {
        if self.read_only.get().is_none() {
            if let Some(why) = why_read_only(&self.db, self.format)? {
                self.only_read(why)?;
            }
        }
        Ok(())
    }

    /// From now on this program only reads the file. SQLite sees to it too.
    fn only_read(&self, why: String) -> Result<(), StoreError> {
        self.read_only.set(why).ok();
        self.db.execute_batch("PRAGMA query_only = ON")?;
        Ok(())
    }

    /// The document this file holds.
    pub fn doc(&self) -> DocId {
        self.doc
    }

    /// Why nothing can be written to this file, when nothing can: it is from a newer program, its document is in an op
    /// format this one does not know, it holds triggers or the like, or the file system does not allow it. Section 10.5.
    ///
    /// Another program can bring that about while the file is open. `replica` and `set_remote` notice it, so ask again after
    /// every `replica`.
    pub fn read_only(&self) -> Option<&str> {
        self.read_only.get().map(String::as_str)
    }

    /// Where the document is synced to: `local_replica.remote`. Section 10.5.
    pub fn remote(&self) -> Result<Option<String>, StoreError> {
        Ok(self.db.query_row("SELECT remote FROM local_replica", [], |row| row.get(0))?)
    }

    /// Sets what `remote` returns: "a URL, never a credential", so it takes an absolute `https`, `http`, `wss` or `ws` URL
    /// without a user name or a password, and nothing else.
    /// Whether the replica syncs at all is not decided here but by `Replica::attach`. Section 10.5.
    pub fn set_remote(&mut self, url: Option<&str>) -> Result<(), StoreError> {
        self.check_writable()?;
        if let Some(Err(why)) = url.map(check_remote) {
            // The text itself is left out: a message may end up in a log.
            return Err(StoreError::Refused(format!("the URL of the remote cannot be stored: {why}")));
        }
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        self.examine()?;
        self.check_writable()?;
        tx.execute("UPDATE local_replica SET remote = ?1 WHERE remote IS NOT ?1", [url])?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn check_writable(&self) -> Result<(), StoreError> {
        match self.read_only.get() {
            Some(why) => Err(StoreError::ReadOnly(why.clone())),
            None => Ok(()),
        }
    }
}

/// The one row of `orb_meta`: the document and the op format of its log.
fn meta(db: &Connection) -> Result<(DocId, u16), StoreError> {
    let row = one_row(db, "SELECT doc_id, format FROM orb_meta", |row| Ok((id(row, 0)?, row.get(1)?)))?;
    Ok((DocId(row.0), row.1))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_schema_is_valid_sql() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(super::SCHEMA).unwrap();
        let tables: i64 = db
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 13);
        let pragma = |name: &str| db.pragma_query_value(None, name, |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(pragma("application_id"), super::APPLICATION_ID);
        assert_eq!(pragma("user_version"), super::FILE_FORMAT);
        assert_eq!(&super::APPLICATION_ID.to_be_bytes()[4..], b"ORB2");
    }
}
