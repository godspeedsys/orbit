//! Opening files that are not this program's: foreign ones, damaged ones, newer ones and those no one may write. Every one is
//! an error or a file that opens read-only, never a panic (10.5, "Versioning"; section 14, the fuzzing of the `.orb` reader).

#[path = "../../orbit-core/tests/doc_support/mod.rs"]
mod doc_support;
mod store_support;
#[path = "../../orbit-core/tests/sync_support/mod.rs"]
mod sync_support;

use std::path::{Path, PathBuf};

use orbit_core::doc::*;
use orbit_core::sync::*;
use orbit_store::*;
use proptest::prelude::*;
use rusqlite::types::Value;
use store_support::*;

/// A file with something in every table that a load reads, and what it holds.
fn sample(name: &str) -> (PathBuf, ReplicaState) {
    let mut hub = MemoryHub::new();
    let mut peer = FilePeer::attached(name, 0xa000);
    peer.edit(vec![group(1, None, None, "g"), with_fields(insert(2, Some(1), None, "a"), &[("w", "1m")])]);
    peer.edit(vec![set(2, "w", "2m"), note(1, "n"), insert(3, None, Some(1), "b")]);
    peer.sync(&mut hub);
    peer.edit(vec![Op::Undecodable("x".into())]);
    peer.edit(vec![set(2, "w", "3m")]);
    peer.edit(vec![del(1)]);
    peer.undo();
    let path = new_path(name);
    std::fs::copy(&peer.path, &path).unwrap();
    let state = reopened(&path);
    assert!(!state.log.is_empty() && !state.pending.is_empty() && !state.undo.is_empty() && !state.refused.is_empty());
    (path, state)
}

fn load(path: &Path) -> Result<ReplicaState, StoreError> {
    Store::open(path)?.replica()
}

fn assert_not_orb(path: &Path, why: &str) {
    let failed = Store::open(path).map(|_| ());
    assert!(matches!(&failed, Err(StoreError::NotOrb(text)) if text.contains(why)), "{failed:?}");
}

#[test]
fn a_file_that_does_not_exist() {
    let path = new_path("missing");
    assert!(matches!(Store::open(&path), Err(StoreError::Sqlite(_))));
    assert!(!path.exists(), "opening does not create");
    assert!(Store::create(&path.join("no/such/directory.orb"), DOC).is_err());
    assert!(Store::open(path.parent().unwrap()).is_err(), "a directory");
}

#[test]
fn foreign_files() {
    let path = new_path("foreign");
    std::fs::write(&path, "wall south { from: (0, 0) }\n".repeat(200)).unwrap();
    assert_not_orb(&path, "not a database");
    std::fs::write(&path, [0xffu8; 5000]).unwrap();
    assert_not_orb(&path, "not a database");
    std::fs::write(&path, "").unwrap();
    assert_not_orb(&path, "application id is 0x00000000");
    raw(&path).execute_batch("CREATE TABLE orb_meta (doc_id)").unwrap();
    assert_not_orb(&path, "application id is 0x00000000");
    // "`ORB1` files held meshes, not a model; they are recognised and not migrated."
    raw(&path).execute_batch("PRAGMA application_id = 0x4F524231; PRAGMA user_version = 1").unwrap();
    assert_not_orb(&path, "ORB1");
    remove(&path);
}

#[test]
fn create_does_not_overwrite() {
    let (path, _) = sample("exists");
    let before = std::fs::read(&path).unwrap();
    let failed = Store::create(&path, DOC).map(|_| ());
    assert!(matches!(&failed, Err(StoreError::Refused(why)) if why.contains("already exists")), "{failed:?}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // An empty file is what a crash in `create` can leave.
    std::fs::write(&path, "").unwrap();
    Store::create(&path, DOC).unwrap();
    assert!(load(&path).is_ok());
    remove(&path);
}

#[test]
fn damaged_files_are_errors() {
    for (what, sql) in [
        ("a table is gone", "DROP TABLE local_mine"),
        ("a column is gone", "ALTER TABLE local_undo DROP COLUMN joined"),
        ("a column of another type", "DROP TABLE local_mine; CREATE TABLE local_mine (change_id TEXT PRIMARY KEY)"),
        ("a view in place of a table", "ALTER TABLE local_mine RENAME TO m; CREATE VIEW local_mine AS SELECT * FROM m"),
        ("a format there never was", "PRAGMA user_version = 1"),
        ("a format below all", "PRAGMA user_version = -7"),
        ("no document", "DELETE FROM orb_meta"),
        ("two documents", "INSERT INTO orb_meta SELECT * FROM orb_meta"),
        ("no replica", "DELETE FROM local_replica"),
        ("a document id of 15 bytes", "UPDATE orb_meta SET doc_id = zeroblob(15)"),
        ("a document id in text", "UPDATE orb_meta SET doc_id = '0000000000000000'"),
        ("an op format out of range", "UPDATE orb_meta SET format = -1"),
        ("a revision out of range", "UPDATE local_replica SET folded_rev = 65536"),
        ("a gap in the log", "UPDATE log_changes SET seq = 9 WHERE seq = 2"),
        ("the end of the log is gone", "DELETE FROM log_changes WHERE seq = 2"),
        ("a log hash cut short", "UPDATE log_changes SET hash = zeroblob(31) WHERE seq = 1"),
        ("ops that are no text", "UPDATE log_changes SET ops = x'ff' WHERE seq = 1"),
        ("a label that is no text", "UPDATE log_changes SET label = CAST(x'ff' AS TEXT)"),
        ("a kind there is none of", "UPDATE doc_records SET kind = 'wall' WHERE name = 'a'"),
        ("a malformed name", "UPDATE doc_records SET name = 'a b' WHERE name = 'a'"),
        ("one name twice", "UPDATE doc_records SET name = 'g'"),
        ("two at one place", "UPDATE doc_records SET pos = 0"),
        ("a place left empty", "UPDATE doc_records SET pos = 2 WHERE name = 'b'"),
        ("a place that is no number", "UPDATE doc_records SET pos = 'first'"),
        ("a parent that does not exist", "UPDATE doc_records SET parent = zeroblob(16) WHERE name = 'a'"),
        ("a circle", "UPDATE doc_records SET parent = id, pos = 0 WHERE name = 'g'"),
        ("a parent that holds nothing", "UPDATE doc_records SET kind = 'let' WHERE name = 'g'"),
        ("a writer that is no id", "UPDATE doc_records SET live_by = x''"),
        ("a field of nothing", "UPDATE doc_fields SET record = zeroblob(16)"),
        ("a malformed field key", "UPDATE doc_fields SET name = '9'"),
        ("an undo that is no text", "UPDATE local_undo SET inverse = x'ff'"),
        ("a notice there is none of", "UPDATE local_notices SET notice = CAST('{}' AS BLOB)"),
        ("a queued change without a base", "UPDATE local_pending SET base_hash = x''"),
        ("a refused change without an id", "UPDATE local_refused SET change_id = x''"),
        ("one's own change without an id", "UPDATE local_mine SET change_id = change_id || x'00'"),
    ] {
        let (path, _) = sample("damaged");
        raw(&path).execute_batch(&format!("PRAGMA foreign_keys = OFF; {sql}")).unwrap();
        let loaded = load(&path);
        assert!(matches!(loaded, Err(StoreError::Corrupt(_))), "{what}: {loaded:?}");
        assert!(loaded.unwrap_err().to_string().starts_with("damaged .orb file: "));
        remove(&path);
    }
}

/// A file that ends too early, at every length that is a page or not.
#[test]
fn files_that_are_cut_short() {
    let (path, state) = sample("cut");
    let whole = std::fs::read(&path).unwrap();
    for length in (0..whole.len()).step_by(1021).chain((0..whole.len()).step_by(4096)).chain([1, 16, 99, 100]) {
        std::fs::write(&path, &whole[..length]).unwrap();
        assert!(load(&path).is_err(), "{length} of {}", whole.len());
    }
    std::fs::write(&path, &whole).unwrap();
    assert_eq!(load(&path).unwrap(), state);
    remove(&path);
}

/// "A file from a newer program opens read-only."
#[test]
fn a_newer_file() {
    let (path, state) = sample("newer");
    raw(&path).execute_batch("PRAGMA user_version = 3; ALTER TABLE doc_records ADD COLUMN colour TEXT").unwrap();
    let before = std::fs::read(&path).unwrap();
    let mut store = Store::open(&path).unwrap();
    let why = "the file is in format 3, and this program knows 2: update it";
    assert_eq!(store.read_only(), Some(why));
    assert_eq!(store.replica().unwrap(), state, "what this program can read of it");
    assert_eq!(store.log(0, 9).unwrap(), state.log);

    let mut replica = Replica::from_parts(state, Box::new(Ids::from(0xf000)));
    replica.edit("edit", vec![del(3)]);
    let delta = replica.take_dirty();
    let failed = store.commit(&replica, &delta, None, &[]).unwrap_err();
    assert_eq!(failed.to_string(), format!("opened read-only: {why}"));
    assert!(matches!(store.set_remote(Some("https://example.org")), Err(StoreError::ReadOnly(_))));
    drop(store);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    // One that this program can make nothing of.
    raw(&path).execute_batch("ALTER TABLE doc_records RENAME TO doc_nodes").unwrap();
    assert!(matches!(Store::open(&path).unwrap().replica(), Err(StoreError::ReadOnly(_))));
    raw(&path).execute_batch("DROP TABLE orb_meta").unwrap();
    assert!(matches!(Store::open(&path), Err(StoreError::ReadOnly(_))));
    remove(&path);
}

/// "A replica that meets a format it does not know stops applying and goes read-only (`E-FORMAT-NEWER`)", and "shows the
/// newest state it can decode".
#[test]
fn a_document_in_a_newer_op_format() {
    let mut peer = FilePeer::local("newer-ops", 0xc000);
    peer.edit(vec![insert(1, None, None, "a")]);
    peer.edit(vec![set(1, "w", "1m")]);
    let older = peer.replica.state().clone();
    peer.edit(vec![set(1, "w", "2m")]);
    raw(&peer.path)
        .execute_batch(
            "UPDATE orb_meta SET format = 2; UPDATE log_changes SET format = 2, ops = CAST('?' AS BLOB) WHERE seq = 3",
        )
        .unwrap();
    let store = Store::open(&peer.path).unwrap();
    assert!(store.read_only().unwrap().starts_with("E-FORMAT-NEWER"));
    let state = store.replica().unwrap();
    assert_eq!((state.head, &state.log, &state.hashes), (2, &older.log, &older.hashes));
    assert_eq!(state.confirmed, older.confirmed);
    assert!(matches!(store.log(0, 9), Err(StoreError::ReadOnly(why)) if why.contains("E-FORMAT-NEWER")));
    assert_eq!(store.log(0, 2).unwrap(), older.log);

    // It is the document that says so, whatever its changes are.
    raw(&peer.path).execute("UPDATE orb_meta SET format = 1", []).unwrap();
    assert!(matches!(load(&peer.path), Err(StoreError::ReadOnly(_))));
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt;
    let (path, state) = sample("locked");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
    if std::fs::OpenOptions::new().write(true).open(&path).is_ok() {
        return; // the superuser writes everything
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.read_only(), Some("the file cannot be written"));
    assert_eq!(store.replica().unwrap(), state);
    let replica = Replica::from_parts(state, Box::new(RandomIds));
    assert!(matches!(store.commit(&replica, &ReplicaDelta::default(), None, &[]), Err(StoreError::ReadOnly(_))));
    remove(&path);
}

/// Somebody has looked at the file with a tool that left it in another journal mode, or added an index.
#[test]
fn harmless_changes_by_others() {
    let (path, state) = sample("wal");
    raw(&path)
        .execute_batch("PRAGMA journal_mode = WAL; CREATE INDEX extra ON doc_fields(expr); CREATE TABLE notes (n)")
        .unwrap();
    assert_eq!(load(&path).unwrap(), state);
    assert_eq!(table(&path, "PRAGMA journal_mode"), ["delete"]);
    remove(&path);
}

/// SQLite obeys what a file says of its own tables: a trigger, a conflict rule or the action of a foreign key can drop or
/// change what a commit has just written, and the commit succeeds. Such a file can be read and is not written.
#[test]
fn files_that_would_not_keep_what_is_written() {
    for (what, sql, why) in [
        (
            "a trigger",
            "CREATE TRIGGER quiet BEFORE INSERT ON doc_records BEGIN SELECT RAISE(IGNORE); END",
            "the file has a trigger, quiet, that can change what is written to it",
        ),
        (
            "a conflict rule",
            "CREATE TABLE m (change_id BLOB PRIMARY KEY ON CONFLICT REPLACE); INSERT INTO m SELECT * FROM local_mine;
             DROP TABLE local_mine; ALTER TABLE m RENAME TO local_mine",
            "the table local_mine has a rule that can drop rows unseen",
        ),
        (
            "a cascade",
            "CREATE TABLE m (change_id BLOB PRIMARY KEY REFERENCES local_pending(change_id) ON DELETE CASCADE);
             INSERT INTO m SELECT * FROM local_mine; DROP TABLE local_mine; ALTER TABLE m RENAME TO local_mine",
            "the table local_mine has a rule that can drop rows unseen",
        ),
    ] {
        // In a file that is opened, and in one that is open.
        for open_before in [false, true] {
            let (path, state) = sample("rules");
            let mut store = Store::open(&path).unwrap();
            assert_eq!(store.read_only(), None);
            raw(&path).execute_batch(&format!("PRAGMA foreign_keys = OFF; {sql}")).unwrap();
            let before = std::fs::read(&path).unwrap();
            if !open_before {
                store = Store::open(&path).unwrap();
                assert_eq!(store.read_only(), Some(why), "{what}");
            }
            assert_eq!(store.replica().unwrap(), state, "{what}: it can be read");
            assert_eq!(store.read_only(), Some(why), "{what}");
            let mut replica = Replica::from_parts(state, Box::new(Ids::from(0xf000)));
            replica.edit("edit", vec![insert(9, None, None, "c")]);
            let delta = replica.take_dirty();
            assert!(matches!(store.commit(&replica, &delta, None, &[]), Err(StoreError::ReadOnly(_))), "{what}");
            assert!(matches!(store.set_remote(None), Err(StoreError::ReadOnly(_))), "{what}");
            assert_eq!(std::fs::read(&path).unwrap(), before, "{what}");
            remove(&path);
        }
    }
}

/// "Several processes on one file" need not be the same program. Another one brings the file or its document to a newer
/// format while this one has it open; this one goes on reading and writes no more.
#[test]
fn a_file_that_becomes_newer_while_it_is_open() {
    for (what, sql, why) in [
        ("the file", "PRAGMA user_version = 3; ALTER TABLE doc_records ADD COLUMN colour TEXT", "format 3"),
        ("its document", "UPDATE orb_meta SET format = 2", "E-FORMAT-NEWER"),
    ] {
        for remote_first in [false, true] {
            let mut peer = FilePeer::local("becomes-newer", 0xc000);
            peer.edit(vec![insert(1, None, None, "a")]);
            raw(&peer.path).execute_batch(sql).unwrap();
            let before = std::fs::read(&peer.path).unwrap();
            assert_eq!(peer.store.read_only(), None, "{what}: nobody has looked yet");
            if remote_first {
                let set = peer.store.set_remote(Some("https://example.org"));
                assert!(matches!(&set, Err(StoreError::ReadOnly(text)) if text.contains(why)), "{what}: {set:?}");
            }
            let state = peer.store.replica().unwrap();
            assert_eq!(state.confirmed, *peer.replica.confirmed(), "{what}: what this program can read of it");
            assert!(peer.store.read_only().is_some_and(|text| text.contains(why)), "{what}: a window can say so");
            let delta = peer.replica.take_dirty();
            let failed = peer.store.commit(&peer.replica, &delta, None, &[Blob::fetched(vec![1])]);
            assert!(matches!(failed, Err(StoreError::ReadOnly(_))), "{what}: {failed:?}");
            assert_eq!(std::fs::read(&peer.path).unwrap(), before, "{what}");
        }
    }
}

/// `doc_*` is "exactly the fold of log_changes in seq order". A file altered into another well-formed one loads, and `verify`
/// tells.
#[test]
fn a_document_that_is_not_the_fold_of_its_log() {
    let (path, state) = sample("verify");
    assert!(!state.confirmed.records.is_empty());
    Store::open(&path).unwrap().verify().unwrap();
    for (sql, why) in [
        ("UPDATE doc_fields SET expr = '9m' WHERE name = 'w'", "the document is not the fold of its log"),
        ("UPDATE doc_records SET note = 'other' WHERE name = 'g'", "the document is not the fold of its log"),
        (
            "UPDATE log_changes SET hash = zeroblob(32) WHERE seq = 2",
            "the log hash of change 2 is not that of its fold",
        ),
        ("UPDATE log_changes SET label = 'other' WHERE seq = 1", "the log hash of change 1 is not that of its fold"),
    ] {
        let copy = new_path("verify-copy");
        std::fs::copy(&path, &copy).unwrap();
        raw(&copy).execute_batch(sql).unwrap();
        let store = Store::open(&copy).unwrap();
        assert!(store.replica().is_ok(), "{sql}");
        let failed = store.verify();
        assert!(matches!(&failed, Err(StoreError::Corrupt(text)) if text == why), "{sql}: {failed:?}");
        // The work of another revision is folded again on open and is not judged.
        raw(&copy).execute_batch("UPDATE local_replica SET folded_rev = 0").unwrap();
        Store::open(&copy).unwrap().verify().unwrap();
        remove(&copy);
    }
    remove(&path);
}

/// `store_v2.sql` is a file as format 2 has it, written by hand with hashes worked out by another program from the text of
/// 10.2. This program and every later one has to open it.
#[test]
fn a_file_of_format_2_opens() {
    let path = new_path("fixture");
    raw(&path).execute_batch(include_str!("fixtures/store_v2.sql")).unwrap();
    let store = Store::open(&path).unwrap();
    let state = store.replica().unwrap();
    store.verify().unwrap();
    assert_eq!(
        outline(&state.confirmed),
        "#2080380221834708174591113903996928003 -g[a{width=4m}\"the \\\"south\\\" wall\"]"
    );
    let mut log = Log { doc: Document::new(state.doc), hashes: Vec::new(), ..Log::new() };
    state.log.iter().for_each(|pulled| {
        log.fold(pulled.change.clone());
    });
    assert_eq!(log.hashes, state.hashes);
    assert_eq!(log.doc, state.confirmed);
    let labels: Vec<&str> = state.log.iter().map(|pulled| pulled.change.label.as_str()).collect();
    assert_eq!(labels, ["start", "widen", "clear"]);
    assert_eq!((state.remote, state.head, state.folded_rev, state.mine.len()), (false, 3, 1, 4));
    let inverses: Vec<&Vec<Op>> = state.undo.iter().map(|entry| &entry.inverse).collect();
    assert_eq!(inverses, log.folded.iter().map(|folded| &folded.applied.inverse).collect::<Vec<_>>());
    assert_eq!(state.notices, [Notice::ReadOnly { why: "new".into() }], "the other has been seen");
    assert_eq!((state.refused.len(), state.refused[0].change.base_hash), (1, state.hashes[3]));
    let base = store.text_base("house.oil").unwrap().unwrap();
    assert_eq!((base.text.as_str(), base.idmap.len(), base.seq), ("group g {}", 2, 1));
    let paint = store.blob(BlobHash::of(b"paint")).unwrap().unwrap();
    assert_eq!((paint.mime.as_str(), paint.bytes.as_deref()), ("text/plain", Some(&b"paint"[..])));

    // And it is a file to go on with.
    drop(store);
    let mut peer = FilePeer::open("fixture", path, Ids::from(0xf000));
    for _ in 0..3 {
        peer.undo();
    }
    assert!(peer.replica.confirmed().records.values().all(|record| record.deleted));
}

/// What a program does with a file once it is open.
fn use_it(path: &Path) {
    let Ok(mut store) = Store::open(path) else { return };
    for hash in store.missing_blobs().unwrap_or_default() {
        store.blob(hash).ok();
    }
    store.log(0, u32::MAX).ok();
    store.text_base("a.oil").ok();
    let Ok(state) = store.replica() else { return };
    let mut replica = Replica::from_parts(state, Box::new(Ids::from(0xf000)));
    replica.edit("edit", vec![insert(0xf1, None, None, "a"), set(2, "w", "4m")]);
    replica.undo();
    replica.undo();
    replica.next_request();
    let delta = replica.take_dirty();
    store.commit(&replica, &delta, None, &[]).ok();
}

fn value() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        prop_oneof![-2..4i64, Just(i64::MAX), Just(i64::MIN), Just(70_000)].prop_map(Value::Integer),
        Just(Value::Real(0.5)),
        "[a-z@:]{0,6}".prop_map(Value::Text),
        prop::collection::vec(any::<u8>(), 0..40).prop_map(Value::Blob),
        (0..5u8).prop_map(|n| Value::Blob([vec![0; 15], vec![n]].concat())),
        Just(Value::Blob(b"[]".to_vec())),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 150, failure_persistence: None, ..ProptestConfig::default() })]

    /// Some bytes are others than were written.
    #[test]
    fn flipped_bytes_do_no_harm(flips in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..12)) {
        thread_local!(static WHOLE: Vec<u8> = {
            let (path, _) = sample("flipped");
            let bytes = std::fs::read(&path).unwrap();
            remove(&path);
            bytes
        });
        let mut bytes = WHOLE.with(Clone::clone);
        for (at, byte) in flips {
            let at = at.index(bytes.len());
            bytes[at] = byte;
        }
        let path = new_path("flip");
        std::fs::write(&path, bytes).unwrap();
        use_it(&path);
        remove(&path);
    }

    /// Some values are of another type or size than the program ever writes, in rows that SQLite finds nothing wrong with.
    #[test]
    fn odd_values_do_no_harm(odd in prop::collection::vec((any::<prop::sample::Index>(), any::<prop::sample::Index>(), value()), 1..4)) {
        thread_local!(static FILE: PathBuf = sample("whole").0);
        let path = new_path("odd");
        FILE.with(|file| std::fs::copy(file, &path).unwrap());
        let columns = table(&path, "SELECT t.name || ' SET ' || c.name FROM sqlite_schema t, pragma_table_info(t.name) c WHERE t.type = 'table' AND t.name NOT LIKE 'sqlite_%'");
        for (column, row, value) in odd {
            let column = column.get(&columns);
            let (name, column) = column.split_once(" SET ").unwrap();
            let rows = count(&path, name) as usize;
            let key = &table(&path, &format!("SELECT name FROM pragma_table_info('{name}')"))[0];
            let row = row.index(rows.max(1));
            let db = raw(&path);
            db.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON").unwrap();
            // A key that is there already, or NULL where none may be, is SQLite's to refuse.
            db.execute(&format!("UPDATE {name} SET {column} = ?1 WHERE {key} IS (SELECT {key} FROM {name} LIMIT 1 OFFSET {row})"), [value]).ok();
        }
        use_it(&path);
        remove(&path);
    }
}
