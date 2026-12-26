//! Work package: Storage and sync. Implements the ordered migrations of `user_version` (10.5, "Versioning").

use rusqlite::{Connection, TransactionBehavior};

use crate::schema::trigger;
use crate::StoreError;

/// One step from a file format to the next.
#[derive(Clone, Copy)]
pub(crate) struct Migration {
    /// the format the file is in afterwards; the one before it is one less
    pub to: i64,
    pub sql: &'static str,
}

/// The migrations of this program, in order. Format 2 is the first there is, so there are none: `ORB1` files "are recognised
/// and not migrated".
pub(crate) const MIGRATIONS: &[Migration] = &[];

/// The format a file is in.
pub(crate) fn version(db: &Connection) -> Result<i64, StoreError> {
    Ok(db.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Notes in `local_migrations` when the file came to a format.
pub(crate) fn record(db: &Connection, version: i64) -> Result<(), StoreError> {
    let sql = "INSERT INTO local_migrations (version, applied_at) VALUES (?1, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))";
    db.execute(sql, [version])?;
    Ok(())
}

/// Brings a file to `format`: "ordered SQL migrations run in one transaction on open". One that is there or beyond is left
/// alone.
pub(crate) fn run(db: &mut Connection, format: i64, migrations: &[Migration]) -> Result<(), StoreError> {
    if version(db)? >= format {
        return Ok(());
    }
    if db.is_readonly(rusqlite::DatabaseName::Main)? {
        return Err(StoreError::ReadOnly("the file is in an older format and cannot be written".into()));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(why) = trigger(&tx)? {
        return Err(StoreError::ReadOnly(format!("the file is in an older format, and {why}")));
    }
    // Another process may have done it by now.
    let mut at = version(&tx)?;
    while at < format {
        let Some(next) = migrations.iter().find(|migration| migration.to == at + 1) else {
            return Err(StoreError::Corrupt(format!("there is no .orb file format {at}")));
        };
        tx.execute_batch(next.sql)?;
        at = next.to;
        record(&tx, at)?;
        tx.pragma_update(None, "user_version", at)?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    use orbit_core::ids::DocId;
    use orbit_core::sync::ReplicaState;

    use super::*;
    use crate::kills::{edited, journal, new_path};
    use crate::schema::FILE_FORMAT;
    use crate::Store;

    /// What formats 3 and 4 might bring.
    const LATER: &[Migration] = &[
        Migration { to: 3, sql: "ALTER TABLE local_undo ADD COLUMN colour TEXT; CREATE TABLE local_views (name TEXT)" },
        Migration { to: 4, sql: "INSERT INTO local_views VALUES ('front'); UPDATE local_undo SET colour = 'red'" },
    ];

    fn versions(path: &Path) -> (i64, Vec<i64>) {
        let db = Connection::open(path).unwrap();
        let mut select = db.prepare("SELECT version FROM local_migrations ORDER BY version").unwrap();
        let noted = select.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
        (version(&db).unwrap(), noted)
    }

    fn written(name: &str) -> (std::path::PathBuf, ReplicaState) {
        let path = new_path(name);
        let mut store = Store::create(&path, DocId(1)).unwrap();
        let state = edited(&mut store).state().clone();
        (path, state)
    }

    #[test]
    fn a_new_file_needs_no_migration() {
        let (path, _) = written("migrate-new");
        assert_eq!(versions(&path), (FILE_FORMAT, vec![FILE_FORMAT]));
        assert!(MIGRATIONS.iter().zip(3..).all(|(migration, to)| migration.to == to));
        assert_eq!(MIGRATIONS.last().map_or(2, |last| last.to), FILE_FORMAT, "every format is reached");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_file_of_an_older_format_opens_after_its_migrations() {
        let (path, state) = written("migrate-older");
        let store = Store::open_with(&path, 4, LATER).unwrap();
        assert_eq!(store.replica().unwrap(), state);
        assert_eq!(versions(&path), (4, vec![2, 3, 4]));
        let colour: String = store.db.query_row("SELECT colour FROM local_undo", [], |row| row.get(0)).unwrap();
        assert_eq!(colour, "red", "in order");
        drop(store);
        // Once is enough.
        let mut store = Store::open_with(&path, 4, LATER).unwrap();
        assert_eq!(versions(&path), (4, vec![2, 3, 4]));
        edited(&mut store);
        // And this program may now only read it.
        let store = Store::open(&path).unwrap();
        assert!(store.read_only().unwrap().contains("format 4"));
        assert_eq!(store.replica().unwrap().head, 2 * state.head);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_migration_that_fails_leaves_the_file_alone() {
        let (path, state) = written("migrate-fails");
        let before = std::fs::read(&path).unwrap();
        for sql in ["CREATE TABLE x (a); INSERT INTO nowhere VALUES (1)", "nonsense"] {
            let [first, _] = LATER else { panic!() };
            let steps = [*first, Migration { to: 4, sql }];
            assert!(matches!(Store::open_with(&path, 4, &steps), Err(StoreError::Sqlite(_))));
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
        // A step that nobody wrote.
        assert!(matches!(Store::open_with(&path, 5, LATER), Err(StoreError::Corrupt(_))));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(Store::open(&path).unwrap().replica().unwrap(), state);
        std::fs::remove_file(&path).unwrap();
    }

    /// 10.7, case 15, for "ordered SQL migrations run in one transaction on open": killed before any of its statements, the
    /// file is one of the old format with all it held, and opens after the migration.
    #[test]
    fn a_migration_that_is_killed_has_not_happened() {
        /// The file and its journal, as they were on the disk.
        type Moment = (Vec<u8>, Option<Vec<u8>>);
        thread_local! {
            static WATCHED: RefCell<(PathBuf, Vec<Moment>)> = RefCell::default();
        }
        let (path, state) = written("migrate-killed");
        let old = std::fs::read(&path).unwrap();
        let mut db = Connection::open(&path).unwrap();
        // So small a cache that pages go to the file before the end.
        db.execute_batch("PRAGMA cache_size = 1").unwrap();
        WATCHED.set((path.clone(), Vec::new()));
        db.trace(Some(|_| {
            WATCHED.with_borrow_mut(|(path, moments)| {
                moments.push((std::fs::read(&*path).unwrap(), std::fs::read(journal(path)).ok()));
            });
        }));
        // A table that is rewritten whole, larger than the cache.
        let fill =
            "CREATE TABLE local_fill AS WITH RECURSIVE n(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n LIMIT 300)
                    SELECT n, zeroblob(500) AS filling FROM n; UPDATE doc_records SET note = 'migrated'";
        let steps = [LATER[0], Migration { to: 4, sql: fill }];
        run(&mut db, 4, &steps).unwrap();
        db.trace(None);
        drop(db);
        let (_, moments) = WATCHED.take();
        assert!(moments.len() > 8, "every statement of the two steps");
        assert!(moments.iter().any(|(file, _)| *file != old), "no page was written before the end");
        let copy = new_path("migrate-kill");
        for (at, (file, hot)) in moments.iter().enumerate() {
            std::fs::write(&copy, file).unwrap();
            match hot {
                Some(bytes) => std::fs::write(journal(&copy), bytes).unwrap(),
                None => drop(std::fs::remove_file(journal(&copy))),
            }
            assert_eq!(versions(&copy), (2, vec![2]), "killed at statement {at}");
            assert_eq!(Store::open(&copy).unwrap().replica().unwrap(), state, "killed at statement {at}");
            let after = Store::open_with(&copy, 4, &steps).unwrap().replica().unwrap();
            assert_eq!(versions(&copy), (4, vec![2, 3, 4]));
            assert!(after.confirmed.records.values().all(|record| record.note.as_deref() == Some("migrated")));
        }
        for path in [&path, &copy] {
            std::fs::remove_file(path).unwrap();
            std::fs::remove_file(journal(path)).ok();
        }
    }

    /// A trigger would run inside the migration as inside anything else.
    #[test]
    fn a_file_with_a_trigger_is_not_migrated() {
        let (path, _) = written("migrate-trigger");
        let sql = "CREATE TRIGGER forget AFTER INSERT ON local_migrations BEGIN DELETE FROM local_undo; END";
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        let before = std::fs::read(&path).unwrap();
        let failed = Store::open_with(&path, 4, LATER).map(|_| ());
        assert!(matches!(&failed, Err(StoreError::ReadOnly(why)) if why.contains("forget")), "{failed:?}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_file(&path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_written_cannot_be_migrated() {
        use std::os::unix::fs::PermissionsExt;
        let (path, _) = written("migrate-locked");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        if std::fs::OpenOptions::new().write(true).open(&path).is_err() {
            assert!(matches!(Store::open_with(&path, 4, LATER), Err(StoreError::ReadOnly(_))));
        }
        std::fs::remove_file(&path).unwrap();
    }
}
