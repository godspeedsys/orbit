//! Adversarial review of the store track (10.5, 10.6, 10.7). Each test states what the specification asks for and works its
//! expected values out without the code under test.

#[path = "../../orbit-core/tests/doc_support/mod.rs"]
mod doc_support;
mod store_support;
#[path = "../../orbit-core/tests/sync_support/mod.rs"]
mod sync_support;

use std::path::{Path, PathBuf};

use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::lang::TextBase;
use orbit_core::sync::*;
use orbit_store::*;
use proptest::prelude::*;
use rusqlite::types::{Value, ValueRef};
use store_support::*;

fn asset_text(hash: &BlobHash) -> String {
    format!("asset(\"sha256:{}\")", hex(&hash.0))
}

// ---------------------------------------------------------------------------------------------------------------------
// 10.5, "Versioning": "a file from a newer program opens read-only", together with "Several processes on one file".
// ---------------------------------------------------------------------------------------------------------------------

/// A window of this program has the file open. A newer program opens the same file and migrates it to its format, as
/// "ordered SQL migrations run in one transaction on open" says it does. From then on the file is "a file from a newer
/// program" and this program may only read it: it does not know what the new format asks of a writer.
#[test]
fn a_file_migrated_by_a_newer_program_while_it_is_open_is_not_written() {
    let mut window = FilePeer::local("window", 0xc000);
    window.edit(vec![insert(1, None, None, "a")]);

    // The newer program's migration to file format 3: one transaction, as `migrate::run` does it.
    raw(&window.path)
        .execute_batch(
            "BEGIN IMMEDIATE;
             ALTER TABLE doc_records ADD COLUMN colour TEXT;
             INSERT INTO local_migrations VALUES (3, '2027-01-01T00:00:00Z');
             PRAGMA user_version = 3;
             COMMIT;",
        )
        .unwrap();
    // A process that starts now is told so.
    assert!(Store::open(&window.path).unwrap().read_only().is_some_and(|why| why.contains("format 3")));
    let before = std::fs::read(&window.path).unwrap();

    // The window goes on. Its first commit sees that somebody wrote; it loads again, as 10.5 says, and repeats the edit.
    window.replica.edit("edit", vec![insert(2, None, None, "b")]);
    let delta = window.replica.take_dirty();
    let first = window.store.commit(&window.replica, &delta, None, &[]);
    assert!(matches!(first, Err(StoreError::Moved)), "{first:?}");
    let loaded = window.store.replica();
    let written = loaded.and_then(|state| {
        let mut replica = Replica::from_parts(state, Box::new(Ids::from(0xd000)));
        replica.edit("edit", vec![insert(2, None, None, "b")]);
        let delta = replica.take_dirty();
        window.store.commit(&replica, &delta, None, &[])
    });
    assert!(
        matches!(written, Err(StoreError::ReadOnly(_))),
        "a program of format 2 wrote to a file of format 3: {written:?}"
    );
    assert_eq!(std::fs::read(&window.path).unwrap(), before, "the newer file is as the newer program left it");
}

/// The same for `set_remote`, which writes without a commit.
#[test]
fn a_file_migrated_by_a_newer_program_while_it_is_open_keeps_its_remote() {
    let mut window = FilePeer::local("window-remote", 0xc000);
    raw(&window.path).execute_batch("PRAGMA user_version = 3").unwrap();
    let set = window.store.set_remote(Some("https://example.org/doc"));
    assert!(matches!(set, Err(StoreError::ReadOnly(_))), "{set:?}");
    assert_eq!(table(&window.path, "SELECT remote FROM local_replica"), ["NULL"]);
}

// ---------------------------------------------------------------------------------------------------------------------
// 10.5 / 10.6: doc_blobs. "bytes BLOB -- NULL: referenced but not fetched yet".
// ---------------------------------------------------------------------------------------------------------------------

/// An asset of no bytes is an asset: its hash is the SHA-256 of nothing, e3b0c442…, and once it is there it is not missing.
#[test]
fn an_asset_of_no_bytes() {
    let nothing = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let empty = Blob::new("text/plain", Vec::new());
    assert_eq!(hex(&empty.hash.0), nothing);

    let mut peer = FilePeer::local("empty-blob", 0xc000);
    peer.edit(vec![with_fields(insert(1, None, None, "a"), &[("texture", &asset_text(&empty.hash))])]);
    assert_eq!(peer.store.missing_blobs().unwrap(), [empty.hash], "named, and not there yet");
    peer.commit_with(None, std::slice::from_ref(&empty));
    assert_eq!(peer.store.missing_blobs().unwrap(), [], "it is there: nothing is to be fetched");
    assert_eq!(peer.store.blob(empty.hash).unwrap(), Some(empty.clone()));
    assert_eq!(
        table(&peer.path, "SELECT typeof(bytes), length(bytes), size, mime FROM doc_blobs"),
        ["blob|0|0|text/plain"]
    );
    // And after a restart.
    peer.restart();
    assert_eq!(peer.store.missing_blobs().unwrap(), []);
    assert_eq!(peer.store.blob(empty.hash).unwrap(), Some(empty));
}

/// `missing_blobs` is "the assets that a field names and the file has no bytes for", and 10.6 keeps a blob "while any field,
/// live or tombstoned, names it". An edit that was never sent is dropped by its undo (10.3 rule 1): no field of any
/// document names its asset then, no change in the log or the queue does, and nothing is to be fetched for it.
#[test]
fn nothing_is_fetched_for_an_asset_that_no_field_names() {
    let mut hub = MemoryHub::new();
    let mut peer = FilePeer::attached("orphan", 0xc000);
    peer.edit(vec![insert(1, None, None, "a")]);
    peer.sync(&mut hub);
    assert!(peer.replica.state().pending.is_empty());

    let oak = BlobHash::of(b"oak");
    peer.edit(vec![set(1, "texture", &asset_text(&oak))]);
    assert_eq!(peer.store.missing_blobs().unwrap(), [oak]);
    let report = peer.undo().unwrap();
    assert_eq!((report.change, report.held), (None, false), "the unsent edit was dropped, not undone by a change");
    assert!(peer.replica.state().pending.is_empty());
    assert!(peer.replica.assets().is_empty(), "no field names it");
    assert_eq!(count(&peer.path, "log_changes"), 1);
    assert_eq!(count(&peer.path, "local_pending"), 0);
    // A new edit clears the redo side: nothing anywhere in the file can bring the asset back.
    peer.edit(vec![set(1, "w", "1m")]);
    peer.restart();
    assert_eq!(peer.store.missing_blobs().unwrap(), [], "an asset that nothing names is asked of the server for ever");
}

/// The same without any undo, as it happens to whoever is on the other side: a collaborator picks a texture and then
/// another one. "A change may arrive before the bytes it names", so the first is noted as missing; once the field names the
/// second, no field of this file names the first any more, and only the second is to be fetched.
#[test]
fn an_asset_that_a_field_named_once_is_not_missing_for_ever() {
    let mut hub = MemoryHub::new();
    let (mut author, mut reader) = (FilePeer::attached("picks", 0xa000), FilePeer::attached("reads", 0xb000));
    let (oak, ash) = (BlobHash::of(b"oak"), BlobHash::of(b"ash"));
    author.edit(vec![with_fields(insert(1, None, None, "floor"), &[("texture", &asset_text(&oak))])]);
    author.sync(&mut hub);
    reader.sync(&mut hub);
    assert_eq!(reader.store.missing_blobs().unwrap(), [oak]);

    author.edit(vec![set(1, "texture", &asset_text(&ash))]);
    author.sync(&mut hub);
    reader.sync(&mut hub);
    assert_eq!(outline(reader.replica.confirmed()), format!("floor{{texture={}}}", asset_text(&ash)));
    assert_eq!(reader.replica.assets(), [ash].into(), "what any field names, live or tombstoned, confirmed or pending");
    reader.restart();
    assert_eq!(reader.store.missing_blobs().unwrap(), [ash], "oak is asked of the server at every sync, for ever");
}

// ---------------------------------------------------------------------------------------------------------------------
// 10.5: local_replica.remote is "a URL, never a credential".
// ---------------------------------------------------------------------------------------------------------------------

/// The user name and password of a URL stand before the `@` of its authority (RFC 3986, 3.2.1), however the reference is
/// spelled. Every one of these is read by common URL parsers as holding the password `secret`.
#[test]
fn a_remote_with_a_password_is_refused_however_it_is_spelled() {
    let mut peer = FilePeer::local("credential", 0xc000);
    let mut stored = Vec::new();
    for url in [
        "https://user:secret@example.org/doc",
        "HTTPS://user:secret@example.org/doc",
        // A reference without a scheme, which is completed with the scheme in use.
        "//user:secret@example.org/doc",
        // What a user types.
        "user:secret@example.org/doc",
        // WHATWG URL: in a special scheme a backslash is a slash.
        "https:\\\\user:secret@example.org/doc",
        "https:/\\user:secret@example.org/doc",
    ] {
        if peer.store.set_remote(Some(url)).is_ok() {
            stored.push((url, peer.store.remote().unwrap()));
            peer.store.set_remote(None).unwrap();
        }
    }
    assert!(stored.is_empty(), "stored with their passwords: {stored:#?}");
}

// ---------------------------------------------------------------------------------------------------------------------
// 10.7 case 8 and section 14 ("fuzzing of the .orb reader"): a file may come from anybody.
// ---------------------------------------------------------------------------------------------------------------------

/// A file with something in every local table: a log, a queue with a sent change, a held undo and an unsent edit, an undo
/// stack with both sides, refused changes and notices.
fn sample(file: &str) -> PathBuf {
    let mut hub = MemoryHub::new();
    let mut peer = FilePeer::attached(file, 0xa000);
    peer.watched = false;
    peer.edit(vec![group(1, None, None, "g"), with_fields(insert(2, Some(1), None, "a"), &[("w", "1m")])]);
    peer.edit(vec![set(2, "w", "2m"), note(1, "n"), insert(3, None, Some(1), "b")]);
    peer.sync(&mut hub);
    peer.edit(vec![Op::Undecodable("x".into())]);
    peer.edit(vec![set(2, "w", "3m")]);
    peer.replica.next_request();
    peer.commit();
    peer.undo();
    peer.edit(vec![del(1)]);
    peer.edit(vec![name(3, "c")]);
    peer.undo();
    let path = new_path(file);
    std::fs::copy(&peer.path, &path).unwrap();
    path
}

/// A state with its ops as the columns of 10.5 give them back: each list of ops is read in the format that stands beside it,
/// and an undo's inverse in the format of this program.
fn as_stored(state: &ReplicaState) -> ReplicaState {
    let read = |format: u16, ops: &mut Vec<Op>| *ops = decode_log_ops(format, &encode_ops(ops)).unwrap();
    let mut state = state.clone();
    state.log.iter_mut().for_each(|pulled| read(pulled.change.format, &mut pulled.change.ops));
    state.pending.iter_mut().for_each(|pending| read(pending.change.format, &mut pending.change.ops));
    state.refused.iter_mut().for_each(|refused| read(refused.change.format, &mut refused.change.ops));
    state.undo.iter_mut().for_each(|entry| read(OP_FORMAT, &mut entry.inverse));
    state
}

/// What a program does with a file once it is open: it loads, edits, undoes, redoes, syncs and commits, and opens the file
/// again. An error is fine. A panic is not, and neither is a file that loaded and then cannot be loaded any more.
fn use_it(path: &Path) {
    let Ok(mut store) = Store::open(path) else { return };
    let Ok(state) = store.replica() else { return };
    let mut hub = MemoryHub::new();
    let mut replica = Replica::from_parts(state, Box::new(Ids::from(0xf000)));
    let commit = |replica: &mut Replica, store: &mut Store| {
        let delta = replica.take_dirty();
        store.commit(replica, &delta, None, &[]).is_ok()
    };
    if !commit(&mut replica, &mut store) {
        return;
    }
    for round in 0..6u128 {
        match round % 3 {
            0 => drop(replica.undo()),
            1 => drop(replica.redo()),
            _ => drop(replica.edit("edit", vec![insert(0xf1 + round, None, None, "z"), set(2, "w", "4m")])),
        }
        if !commit(&mut replica, &mut store) {
            return;
        }
        for _ in 0..4 {
            let Some(request) = replica.next_request() else { break };
            if !commit(&mut replica, &mut store) {
                return;
            }
            let response = match &request {
                Request::LocalLog { after, max_count } => match store.log(*after, *max_count) {
                    Ok(page) => Response::Pulled(page),
                    Err(_) => return,
                },
                request => request.send(&mut hub.link("fuzz"), DOC).unwrap(),
            };
            replica.handle(response);
            if !commit(&mut replica, &mut store) {
                return;
            }
        }
    }
    // Every commit succeeded, so the file holds what the replica holds, and a new process reads that.
    let reopened = Store::open(path).and_then(|store| store.replica());
    let memory = as_stored(replica.state());
    match reopened {
        Ok(file) => {
            assert!(file.confirmed == memory.confirmed, "confirmed");
            assert!(file.log == memory.log, "log");
            assert!(file.hashes == memory.hashes, "hashes");
            assert!(file.pending == memory.pending, "pending: {:#?}\nmemory: {:#?}", file.pending, memory.pending);
            assert!(file.undo == memory.undo, "undo: {:#?}\nmemory: {:#?}", file.undo, memory.undo);
            assert!(file.mine == memory.mine, "mine: {:?}\nmemory: {:?}", file.mine, memory.mine);
            assert!(file.notices == memory.notices, "notices: {:#?}\nmemory: {:#?}", file.notices, memory.notices);
            assert!(
                file.refused == memory.refused,
                "refused: {} in the file, {} in memory",
                file.refused.len(),
                memory.refused.len()
            );
            assert!(
                file == memory,
                "the rest: {:?} {:?}",
                (file.remote, file.folded_rev, file.head),
                (memory.remote, memory.folded_rev, memory.head)
            );
        }
        Err(e) => panic!("the file loaded, every commit succeeded, and now it does not load: {e}"),
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    /// Values of the right type in the wrong place: an id of one row in another row's column, a flag flipped, a row gone or
    /// doubled. SQLite finds nothing wrong with any of it, and the types are those the program writes.
    #[test]
    fn rows_that_are_wired_wrongly_do_no_harm(
        wires in prop::collection::vec(
            (any::<prop::sample::Index>(), any::<prop::sample::Index>(), any::<prop::sample::Index>(), any::<prop::sample::Index>(), 0..14u8),
            1..5,
        ),
    ) {
        thread_local!(static FILE: PathBuf = sample("wired"));
        let path = new_path("wire");
        FILE.with(|file| std::fs::copy(file, &path).unwrap());
        let tables = [
            "local_pending", "local_undo", "local_mine", "local_refused", "local_notices", "local_replica", "log_changes",
            "local_pending", "local_undo", "doc_records", "doc_fields", "orb_meta",
        ];
        for (table_at, column_at, row_at, from_at, what) in wires {
            let name = tables[table_at.index(tables.len())];
            let columns = table(&path, &format!("SELECT name FROM pragma_table_info('{name}')"));
            let column = column_at.get(&columns);
            let rows = count(&path, name) as usize;
            let db = raw(&path);
            db.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
            let row = row_at.index(rows.max(1));
            let target = format!("rowid IS (SELECT rowid FROM {name} LIMIT 1 OFFSET {row})");
            let target = if name.starts_with("doc_") {
                // WITHOUT ROWID: by its key.
                let key = if name == "doc_records" { "id" } else { "record || name" };
                format!("{key} IS (SELECT {key} FROM {name} LIMIT 1 OFFSET {row})")
            } else {
                target
            };
            match what {
                // A value of the same storage class from anywhere in the file.
                0..=5 => {
                    let mut values: Vec<Value> = Vec::new();
                    for other in tables {
                        for other_column in table(&path, &format!("SELECT name FROM pragma_table_info('{other}')")) {
                            let sql = format!("SELECT {other_column} FROM {other} WHERE typeof({other_column}) = (SELECT typeof({column}) FROM {name} WHERE {target})");
                            let mut select = db.prepare(&sql).unwrap();
                            // A text that is not UTF-8 is passed on as its bytes: this is the test's own reading.
                            let read = |row: &rusqlite::Row<'_>| {
                                Ok(match row.get_ref(0)? {
                                    ValueRef::Null => Value::Null,
                                    ValueRef::Integer(n) => Value::Integer(n),
                                    ValueRef::Real(x) => Value::Real(x),
                                    ValueRef::Text(text) => match std::str::from_utf8(text) {
                                        Ok(text) => Value::Text(text.into()),
                                        Err(_) => Value::Blob(text.to_vec()),
                                    },
                                    ValueRef::Blob(bytes) => Value::Blob(bytes.to_vec()),
                                })
                            };
                            let found: Vec<Value> = select.query_map([], read).unwrap().filter_map(Result::ok).collect();
                            values.extend(found);
                        }
                    }
                    if values.is_empty() {
                        continue;
                    }
                    let value = from_at.get(&values).clone();
                    db.execute(&format!("UPDATE {name} SET {column} = ?1 WHERE {target}"), [value]).ok();
                }
                6 => drop(db.execute(&format!("DELETE FROM {name} WHERE {target}"), [])),
                7 => drop(db.execute(&format!("UPDATE {name} SET {column} = NOT {column} WHERE {target} AND typeof({column}) = 'integer' AND {column} IN (0, 1)"), [])),
                8 => drop(db.execute(&format!("UPDATE {name} SET {column} = NULL WHERE {target}"), [])),
                // A number at an edge.
                9 => {
                    let edges = [-1, 0, 1, 2, i64::MAX, i64::MIN, i64::MAX - 1, 1 << 32, 65_535, 65_536];
                    let value = *from_at.get(&edges);
                    db.execute(&format!("UPDATE {name} SET {column} = ?1 WHERE {target} AND typeof({column}) = 'integer'"), [value]).ok();
                }
                // The same bytes as the other of text and blob; a blob that is a byte short or long.
                10 => drop(db.execute(&format!("UPDATE {name} SET {column} = CASE typeof({column}) WHEN 'text' THEN CAST({column} AS BLOB) WHEN 'blob' THEN CAST({column} AS TEXT) ELSE {column} END WHERE {target}"), [])),
                11 => drop(db.execute(&format!("UPDATE {name} SET {column} = substr({column}, 1, length({column}) - 1) WHERE {target} AND typeof({column}) = 'blob'"), [])),
                12 => drop(db.execute(&format!("UPDATE {name} SET {column} = {column} || x'00' WHERE {target} AND typeof({column}) = 'blob'"), [])),
                // A row twice, where the table lets it be.
                _ => {
                    let others: Vec<&str> = columns.iter().map(String::as_str).filter(|column| *column != "n").collect();
                    let others = others.join(", ");
                    db.execute(&format!("INSERT INTO {name} ({others}) SELECT {others} FROM {name} WHERE {target}"), []).ok();
                }
            }
        }
        use_it(&path);
        remove(&path);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 10.5, "What is written together", with what the columns can hold.
// ---------------------------------------------------------------------------------------------------------------------

/// Texts at the caps of 10.6 and beyond what a text file usually holds: a path that is empty, one with a line break and a
/// NUL, a text of 2 MiB, an id map of 50,000 ids. "The store keeps one base row per text file path."
#[test]
fn text_bases_at_their_limits() {
    let mut peer = FilePeer::local("texts-limits", 0xc000);
    let ids: Vec<RecordId> = (0..50_000u128).map(|n| RecordId(u128::MAX - n * 0x1_0000_0001)).collect();
    let bases = [
        TextBase { path: String::new(), text: String::new(), idmap: Vec::new(), seq: 0 },
        TextBase { path: "a\nb\u{0}c.oil".into(), text: "\u{0}".into(), idmap: vec![RecordId(0)], seq: u64::MAX },
        TextBase { path: "A.oil".into(), text: "é".repeat(1 << 20), idmap: ids, seq: i64::MAX as u64 + 1 },
        TextBase { path: "a.oil".into(), text: "lower".into(), idmap: vec![RecordId(1)], seq: 1 },
    ];
    for base in &bases {
        peer.commit_with(Some(base), &[]);
    }
    peer.restart();
    for base in &bases {
        assert_eq!(peer.store.text_base(&base.path).unwrap().as_ref(), Some(base), "{:?}", base.path);
    }
    assert_eq!(count(&peer.path, "local_texts"), 4, "A.oil and a.oil are two paths");
    assert_eq!(peer.store.text_base("a\nb").unwrap(), None, "a path is not cut at a NUL");
}

/// `Store::log(after, max_count)` "answers `Request::LocalLog`" (15.2 item 8) for every pair of numbers a replica can ask
/// with. Expected: the changes with after < seq <= after + max_count.
#[test]
fn the_log_at_every_number() {
    let mut peer = FilePeer::local("log-numbers", 0xc000);
    for id in 1..=9 {
        peer.edit(vec![insert(id, None, None, "")]);
    }
    let all = peer.replica.state().log.clone();
    for after in [0, 1, 8, 9, 10, i64::MAX as u64 - 1, i64::MAX as u64, i64::MAX as u64 + 1, u64::MAX - 1, u64::MAX] {
        for max_count in [0, 1, 2, 9, 10, i32::MAX as u32, i32::MAX as u32 + 1, u32::MAX] {
            let expected: Vec<Pulled> = all
                .iter()
                .filter(|pulled| pulled.seq > after && (pulled.seq - after.min(9)) <= u64::from(max_count))
                .cloned()
                .collect();
            assert_eq!(peer.store.log(after, max_count).unwrap(), expected, "{after}, {max_count}");
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 10.5: `pos` is "index among siblings; a local materialisation of Document.order".
// ---------------------------------------------------------------------------------------------------------------------

/// The order as the columns `parent` and `pos` give it to anybody with `sqlite3`.
fn order_in_file(path: &Path) -> Vec<(String, i64)> {
    let db = raw(path);
    let mut select = db
        .prepare("SELECT coalesce(hex(parent), '') || '/' || hex(id), pos FROM doc_records ORDER BY parent, pos")
        .unwrap();
    let mut all: Vec<(String, i64)> =
        select.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().map(Result::unwrap).collect();
    all.sort();
    all
}

/// The same from the document in memory, by nothing but `Document.order`.
fn order_in_memory(doc: &Document) -> Vec<(String, i64)> {
    let mut all = Vec::new();
    for (parent, children) in &doc.order {
        for (pos, child) in children.iter().enumerate() {
            let parent = parent.map_or(String::new(), |id| format!("{:032X}", id.0));
            all.push((format!("{parent}/{:032X}", child.0), pos as i64));
        }
    }
    all.sort();
    all
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 60, failure_persistence: None, ..ProptestConfig::default() })]

    /// Many changes between two commits, each moving records between three bodies, to the front, the middle and the end, and
    /// back to where they were. After every commit `pos` is the index among the siblings, dense from 0, for every body.
    #[test]
    fn places_after_many_moves_in_one_step(
        steps in prop::collection::vec(prop::collection::vec((0..12u128, 0..4u8, 0..13u8, any::<bool>()), 1..12), 1..8),
    ) {
        let mut peer = FilePeer::local("moves", 0xc000);
        peer.watched = false;
        let mut ops = vec![group(100, None, None, "p"), group(101, None, Some(100), "q"), group(102, Some(100), None, "r")];
        ops.extend((0..12).map(|id| insert(id + 1, [None, Some(100), Some(101), Some(102)][id as usize % 4], None, "")));
        peer.edit(ops);
        prop_assert_eq!(order_in_file(&peer.path), order_in_memory(peer.replica.confirmed()));
        for step in steps {
            for (id, parent, place, also_delete) in step {
                let parent = [None, Some(100), Some(101), Some(102)][parent as usize];
                let siblings = peer.replica.confirmed().children(parent.map(r));
                let after = siblings.get(place as usize % (siblings.len() + 1)).map(|id| id.0);
                let mut ops = vec![mv(id + 1, parent, after)];
                if also_delete {
                    ops.push(del(id + 1));
                    ops.push(mv((id + 5) % 12 + 1, parent, Some(id + 1)));
                }
                peer.replica.edit("move", ops);
            }
            // One commit for all of them.
            peer.commit();
            let state = reopened(&peer.path);
            prop_assert_eq!(order_in_file(&peer.path), order_in_memory(peer.replica.confirmed()));
            prop_assert_eq!(&state.confirmed, peer.replica.confirmed());
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 10.5, "Several processes on one file", and 10.3 rule 1.
// ---------------------------------------------------------------------------------------------------------------------

/// "The undo rule that drops an unsent change (10.3) reads the committed flag inside its own `BEGIN IMMEDIATE`, so a second
/// process on the file cannot race it." Two processes have the file open with one unsent change. One pushes it; the other,
/// which loaded before, undoes it. Whatever the order of their commits, the change that reached the server is not dropped
/// from the file without an undo that is pushed after it.
#[test]
fn an_undo_never_drops_what_another_process_has_pushed() {
    let mut hub = MemoryHub::new();
    let mut window = FilePeer::attached("window", 0xc000);
    window.sync(&mut hub);
    window.edit(vec![insert(1, None, None, "a")]);
    let mut agent = FilePeer::open("window", window.path.clone(), Ids::from(0xe000));
    // The agent syncs: the change is marked as sent and pushed, but its answer has not been pulled by anybody.
    assert!(agent.step(&mut hub), "head");
    assert!(matches!(agent.replica.next_request(), Some(Request::Push(_))));
    agent.commit();
    let pushed = hub.link("window").push(DOC, &[agent.replica.state().pending[0].change.clone()]).unwrap();
    assert_eq!(pushed, [PushResult::Sequenced(1)]);

    // The window, which read the file before that, undoes its edit.
    window.replica.undo();
    let delta = window.replica.take_dirty();
    let raced = window.store.commit(&window.replica, &delta, None, &[]);
    assert!(matches!(raced, Err(StoreError::Moved)), "{raced:?}");
    window.restart();
    let report = window.undo().unwrap();
    assert!(report.held, "what may be on the server is undone by a change, held until its target is confirmed");
    window.sync(&mut hub);
    window.sync(&mut hub);
    let log = hub.log(DOC).unwrap();
    assert_eq!(log.len(), 2, "the edit and its undo");
    assert_eq!(outline(window.replica.confirmed()), "-a");
    assert_stored(&window.path, &window.replica);
}

/// A commit that writes nothing "leaves the file alone and wakes no viewer"; one that writes anything wakes every viewer
/// (`PRAGMA data_version` moves), whichever table it wrote to. Independent check: the bytes of the file.
#[test]
fn a_viewer_is_woken_exactly_when_the_file_changes() {
    let mut hub = MemoryHub::new();
    let mut peer = FilePeer::attached("woken", 0xc000);
    peer.sync(&mut hub);
    peer.edit(vec![insert(1, None, None, "a")]);
    let viewer = Store::open(&peer.path).unwrap();
    let mut seen = (viewer.data_version().unwrap(), std::fs::read(&peer.path).unwrap());
    let mut step = |what: &str, peer: &mut FilePeer, act: &dyn Fn(&mut FilePeer)| {
        act(peer);
        let now = (viewer.data_version().unwrap(), std::fs::read(&peer.path).unwrap());
        assert_eq!(now.0 != seen.0, now.1 != seen.1, "{what}: the viewer and the bytes disagree");
        let changed = now.1 != seen.1;
        seen = now;
        changed
    };
    assert!(!step("nothing", &mut peer, &|peer| peer.commit()));
    assert!(step("sent", &mut peer, &|peer| {
        peer.replica.next_request();
        peer.commit();
    }));
    assert!(!step("nothing again", &mut peer, &|peer| peer.commit()));
    assert!(step("a remote", &mut peer, &|peer| peer.store.set_remote(Some("https://example.org")).unwrap()));
    assert!(step("a text", &mut peer, &|peer| {
        let base = TextBase { path: "a".into(), text: "t".into(), idmap: Vec::new(), seq: 0 };
        peer.commit_with(Some(&base), &[]);
    }));
    assert!(step("a blob", &mut peer, &|peer| peer.commit_with(None, &[Blob::new("a/b", vec![1])])));
    // The same blob again is nothing new.
    assert!(!step("the blob again", &mut peer, &|peer| peer.commit_with(None, &[Blob::new("a/b", vec![1])])));
    // The same text again is nothing new.
    assert!(!step("the text again", &mut peer, &|peer| {
        let base = TextBase { path: "a".into(), text: "t".into(), idmap: Vec::new(), seq: 0 };
        peer.commit_with(Some(&base), &[]);
    }));
}

// ---------------------------------------------------------------------------------------------------------------------
// 10.5: doc_* is "the confirmed state, exactly the fold of log_changes in seq order", and a file may come from anybody.
// ---------------------------------------------------------------------------------------------------------------------

/// `Store::open` takes a file that "may hold more, such as an index somebody added". A trigger is more of that kind, and
/// SQLite runs it inside every transaction of the store (`trusted_schema = OFF` is about functions and virtual tables, not
/// about triggers). Then either such a file is not opened for writing, or a commit that says `Ok` has written what it was
/// given: the file a new process reads is the replica that was committed.
#[test]
fn a_commit_that_succeeds_has_written_what_it_was_given() {
    for (n, more) in [
        "CREATE TRIGGER quiet BEFORE INSERT ON doc_records BEGIN SELECT RAISE(IGNORE); END",
        "CREATE TRIGGER forget AFTER INSERT ON log_changes BEGIN DELETE FROM local_undo; END",
    ]
    .into_iter()
    .enumerate()
    {
        let mut peer = FilePeer::local(&format!("trigger-{n}"), 0xc000);
        peer.edit(vec![with_fields(insert(1, None, None, "a"), &[("w", "1m")]), insert(2, None, Some(1), "b")]);
        raw(&peer.path).execute_batch(more).unwrap();

        let Ok(mut store) = Store::open(&peer.path) else { continue };
        if store.read_only().is_some() {
            continue;
        }
        let Ok(state) = store.replica() else { continue };
        let mut replica = Replica::from_parts(state, Box::new(Ids::from(0xd000)));
        replica.edit("edit", vec![insert(3, None, None, "c"), mv(2, None, None)]);
        let delta = replica.take_dirty();
        if store.commit(&replica, &delta, None, &[]).is_err() {
            continue;
        }
        assert_eq!(outline(replica.confirmed()), "b c a{w=1m}");
        let file = reopened(&peer.path);
        assert_eq!(outline(&file.confirmed), "b c a{w=1m}", "{more}: the commit said Ok");
        assert_eq!(file.undo.len(), replica.state().undo.len(), "{more}: the commit said Ok");
        assert_eq!(file.log.len(), 2);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Paths that are not files.
// ---------------------------------------------------------------------------------------------------------------------

/// A directory, a file in a directory that is not there, a name with a NUL in it, a name that is not UTF-8: each is an
/// error and none a panic, and nothing is left behind.
#[test]
fn paths_that_are_not_files_are_errors() {
    let dir = new_path("a-directory");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(Store::open(&dir).is_err());
    assert!(Store::create(&dir, DOC).is_err());
    let nowhere = dir.join("missing").join("model.orb");
    assert!(Store::open(&nowhere).is_err());
    assert!(Store::create(&nowhere, DOC).is_err());
    assert!(!nowhere.exists());
    let nul = dir.join("a\u{0}b.orb");
    assert!(Store::open(&nul).is_err());
    assert!(Store::create(&nul, DOC).is_err());
    // Opening a file that is not there does not make it.
    let absent = dir.join("absent.orb");
    assert!(Store::open(&absent).is_err());
    assert!(!absent.exists(), "open has made a file");
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let odd = dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9.orb"));
        // Where the file system takes such a name, the file is a file like any other.
        if let Ok(mut store) = Store::create(&odd, DOC) {
            let mut replica = Replica::from_parts(store.replica().unwrap(), Box::new(Ids::from(0xc000)));
            replica.edit("edit", vec![insert(1, None, None, "a")]);
            let delta = replica.take_dirty();
            store.commit(&replica, &delta, None, &[]).unwrap();
            drop(store);
            assert_eq!(outline(&Store::open(&odd).unwrap().replica().unwrap().confirmed), "a");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
