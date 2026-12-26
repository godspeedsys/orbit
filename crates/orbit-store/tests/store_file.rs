//! `Store` on whole files: what one step of a replica changes is there when the file is opened again, every table of 10.5
//! gives back what was put in, and what goes wrong is an error that leaves the file as it was.

#[path = "../../orbit-core/tests/doc_support/mod.rs"]
mod doc_support;
mod store_support;
#[path = "../../orbit-core/tests/sync_support/mod.rs"]
mod sync_support;

use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;
use orbit_core::lang::TextBase;
use orbit_core::sync::*;
use orbit_store::*;
use store_support::*;

fn base(path: &str, text: &str, ids: &[u128], seq: u64) -> TextBase {
    TextBase { path: path.into(), text: text.into(), idmap: ids.iter().map(|id| r(*id)).collect(), seq }
}

/// The names of a body in order, as the column `pos` gives them.
fn places(path: &std::path::Path) -> String {
    table(path, "SELECT coalesce(name, '-') || pos FROM doc_records ORDER BY parent, pos").join(" ")
}

#[test]
fn create_edit_commit_reopen() {
    let path = new_path("first");
    let mut store = Store::create(&path, DOC).unwrap();
    assert_eq!((store.doc(), store.read_only()), (DOC, None));
    let state = store.replica().unwrap();
    assert_eq!(state, ReplicaState::new(DOC, state.id), "a document with no history");
    assert_eq!((state.id.0 >> 76) & 0xf, 7, "a replica id of its own, in UUIDv7 layout");

    let mut replica = Replica::from_parts(state, Box::new(RandomIds));
    replica.edit(
        "start",
        vec![group(1, None, None, "house"), with_fields(insert(2, Some(1), None, "south"), &[("w", "3m")])],
    );
    replica.edit("widen", vec![set(2, "w", "12'-6\"")]);
    let delta = replica.take_dirty();
    store.commit(&replica, &delta, None, &[]).unwrap();
    drop(store);

    let state = reopened(&path);
    assert_eq!(outline(&state.confirmed), "house[south{w=12'-6\"}]");
    assert_eq!((state.head, state.log.len(), state.hashes.len(), state.confirmed.seq), (2, 2, 3, 2));
    assert_stored(&path, &replica);
    // The log folds to the state and the hashes that stand beside it.
    let mut log = Log::new();
    state.log.iter().for_each(|pulled| {
        log.fold(pulled.change.clone());
    });
    assert_eq!((&log.doc, &log.hashes), (&state.confirmed, &state.hashes));
    // And it is a document to go on with: the undo stack came with it.
    let mut replica = Replica::from_parts(state, Box::new(RandomIds));
    replica.undo().unwrap();
    assert_eq!(outline(replica.confirmed()), "house[south{w=3m}]");
    remove(&path);
}

/// "Openable by plain sqlite3": the file says what it is and holds what 10.5 shows, in the forms 10.5 shows.
#[test]
fn the_file_can_be_read_without_this_program() {
    let mut peer = FilePeer::local("plain", 0xc1);
    peer.edit(vec![
        group(1, None, None, "g"),
        with_fields(insert(2, Some(1), None, "a"), &[("w", "3m")]),
        insert_kind(3, None, Some(1), RecordKind::Block(KindRef::Defined(r(1))), ""),
    ]);
    peer.edit(vec![reset(2, "w"), note(2, "a wall"), del(3)]);
    let path = &peer.path;
    for (pragma, value) in [
        ("application_id", "1330790962"), // 0x4F524232
        ("user_version", "2"),
        ("journal_mode", "delete"),
        ("integrity_check", "ok"),
        ("encoding", "UTF-8"),
    ] {
        assert_eq!(table(path, &format!("PRAGMA {pragma}")), [value], "{pragma}");
    }
    assert!(table(path, "PRAGMA foreign_key_check").is_empty());
    assert!(!path.with_extension("orb-journal").exists(), "one self-contained file");
    let id = |n: u128| format!("{n:032x}");
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(table(path, "SELECT * FROM orb_meta"), [format!("{}|1|local|orbit {version}", id(DOC.0))]);
    assert_eq!(
        table(path, "SELECT id, parent, pos, kind, name, note, deleted, note_by, live_at FROM doc_records"),
        [
            format!("{}|NULL|0|group|g|NULL|0|{}|{}", id(1), id(0xc1), id(0xc1)),
            format!("{}|{}|0|block:wall|a|a wall|0|{}|{}", id(2), id(1), id(0xc2), id(0xc1)),
            format!("{}|NULL|1|block:@00000000000000000000000001|NULL|NULL|1|{}|{}", id(3), id(0xc1), id(0xc2)),
        ]
    );
    assert_eq!(table(path, "SELECT * FROM doc_fields"), [format!("{}|w|NULL|{}|{}", id(2), id(0xc2), id(0xc2))]);
    let ops = format!(
        r#"[{{"SetField":{{"field":"w","id":"{0}","value":null}}}},{{"SetNote":{{"id":"{0}","note":"a wall"}}}},{{"Delete":{{"id":"{1}"}}}}]"#,
        id(2),
        id(3)
    );
    assert_eq!(
        table(path, "SELECT seq, change_id, prev, base_seq, format, apply_rev, label, CAST(ops AS TEXT), user_id FROM log_changes WHERE seq = 2"),
        [format!("2|{}|{}|1|1|1|edit|{ops}|NULL", id(0xc2), id(0xc1))]
    );
    assert_eq!(table(path, "SELECT remote, pulled, folded_rev FROM local_replica"), ["NULL|2|1"]);
    let when = &table(path, "SELECT version, applied_at FROM local_migrations")[0];
    assert!(when.starts_with("2|20") && when.ends_with('Z') && when.len() == "2|2026-12-25T12:00:00Z".len(), "{when}");
}

/// Every table holds something, and `FilePeer::commit` compares all of it with memory at every step.
#[test]
fn every_table_round_trips() {
    let mut hub = MemoryHub::new();
    let mut a = FilePeer::attached("a", 0xa000);
    let mut b = FilePeer::attached("b", 0xb000);
    let kinds = [
        "group",
        "let",
        "param",
        "define",
        "for",
        "if",
        "require",
        "defaults:wall",
        "block:wall",
        "block:@00000000000000000000000001",
    ];
    let kind = |text: &str| RecordKind::from_text(text).unwrap();
    let mut ops: Vec<Op> = (1..).zip(kinds).map(|(id, text)| insert_kind(id, None, None, kind(text), "")).collect();
    ops.push(insert_kind(20, Some(4), None, kind("section:symbol"), ""));
    ops.push(insert_kind(21, Some(6), None, kind("else"), ""));
    ops.push(with_fields(
        insert(22, Some(1), None, "x"),
        &[("w", "3m"), ("@00000000000000000000000001", "\"\u{0}\u{1F3E0}\n'\"")],
    ));
    a.edit(ops);
    a.edit(vec![del(22), note(1, "über\n\u{0}all")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    // Both write one field, unseen by the other; then something is refused, undone, held and waiting.
    a.edit(vec![set(9, "w", "1m")]);
    b.edit(vec![set(9, "w", "2m")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    a.sync(&mut hub);
    a.edit(vec![set(9, "w", &"9".repeat(MAX_FIELD_BYTES + 1))]);
    a.edit(vec![name(9, "in_flight")]);
    a.replica.next_request();
    a.commit();
    a.undo();
    a.edit(vec![name(8, "one"), set(8, "w", "1m")]);
    a.edit(vec![name(8, "two")]);
    a.undo();
    let asset = Blob::new("image/png", vec![1, 2, 3]);
    a.commit_with(Some(&base("house.oil", "group g {}\n", &[1, 2], 3)), std::slice::from_ref(&asset));

    let state = reopened(&a.path);
    assert!(state.log.iter().all(|pulled| pulled.user.is_some() && pulled.server_ms.is_some()));
    assert_eq!(state.confirmed.records.len(), 13);
    let queue: Vec<(bool, bool)> = state.pending.iter().map(|p| (p.sent, p.waits_for.is_some())).collect();
    assert_eq!(queue, [(true, false), (false, true), (false, false)]);
    assert!(state.undo.iter().any(|entry| entry.undone) && state.undo.iter().any(|entry| !entry.undone));
    assert_eq!(state.refused.len(), 1);
    assert!(state.refused[0].reason.starts_with("E-FIELD-TOO-LARGE"));
    assert!(state.notices.iter().any(|notice| matches!(notice, Notice::Overwritten { .. })), "{:?}", state.notices);
    assert_eq!(a.store.blob(asset.hash).unwrap(), Some(asset));
    assert_eq!(a.store.text_base("house.oil").unwrap().unwrap().text, "group g {}\n");
    let tables = table(&a.path, "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'");
    assert_eq!(tables.len(), 13);
    for name in tables {
        assert!(count(&a.path, &name) > 0, "{name} is empty");
    }
}

/// A change by a faulty peer can hold any number, and a label any text. All of it is hashed, so all of it comes back.
#[test]
fn numbers_and_texts_at_their_limits() {
    let mut peer = FilePeer::attached("limits", 0xa000);
    assert_eq!(peer.replica.next_request(), Some(Request::Create { title: String::new() }));
    peer.replica.handle(Response::Head(Head { seq: 3, format: OP_FORMAT }));
    peer.replica.next_request();
    let change = |id: u128, base_seq: u64, label: &str| Change {
        id: ChangeId(id),
        replica: ReplicaId(u128::MAX),
        prev: ChangeId(u128::MAX),
        base_seq,
        base_hash: [0xff; 32],
        format: 1,
        apply_rev: 0,
        label: label.into(),
        ops: vec![Op::Undecodable("{\"not\": ops".into())],
    };
    let pulled = |seq, change, server_ms| Pulled { seq, change, user: Some("\u{0}'".into()), server_ms };
    peer.replica.handle(Response::Pulled(vec![
        pulled(1, change(1, u64::MAX, "\u{0}a\u{0}"), Some(u64::MAX)),
        pulled(2, change(2, i64::MAX as u64 + 1, "\u{10FFFF}"), Some(0)),
        pulled(3, change(3, 0, ""), None),
    ]));
    assert_eq!(peer.replica.state().head, 3);
    peer.commit();
    assert_eq!(peer.store.log(0, u32::MAX).unwrap(), peer.replica.state().log);
}

/// The column `pos` is the index among all siblings, although a step names only the records around the place it changed.
#[test]
fn places_follow_the_siblings() {
    let mut peer = FilePeer::local("places", 0xc000);
    peer.edit(vec![
        insert(1, None, None, "a"),
        insert(2, None, Some(1), "b"),
        insert(3, None, Some(2), "c"),
        insert(4, None, Some(3), "d"),
    ]);
    assert_eq!(places(&peer.path), "a0 b1 c2 d3");
    for (what, ops, expected) in [
        ("first", vec![group(5, None, None, "e")], "e0 a1 b2 c3 d4"),
        ("in the middle", vec![insert(6, None, Some(2), "f")], "e0 a1 b2 f3 c4 d5"),
        ("to the end", vec![mv(5, None, Some(4))], "a0 b1 f2 c3 d4 e5"),
        ("to the front", vec![mv(4, None, None)], "d0 a1 b2 f3 c4 e5"),
        ("under another", vec![mv(2, Some(5), None)], "d0 a1 f2 c3 e4 b0"),
        ("a second one there, first", vec![mv(1, Some(5), None)], "d0 f1 c2 e3 a0 b1"),
        ("the last leaves", vec![mv(2, None, None)], "b0 d1 f2 c3 e4 a0"),
        (
            "one out and one in at a place",
            vec![mv(4, Some(5), Some(1)), insert(7, None, Some(2), "h")],
            "b0 h1 f2 c3 e4 a0 d1",
        ),
        ("a tombstone keeps its place", vec![del(6)], "b0 h1 f2 c3 e4 a0 d1"),
        ("a field", vec![set(3, "w", "1m")], "b0 h1 f2 c3 e4 a0 d1"),
    ] {
        peer.edit(ops);
        assert_eq!(places(&peer.path), expected, "{what}");
    }
}

/// A step that changed nothing does not touch the file. That one which names one record of a long body writes that record and
/// no other is tested in `save.rs`, which can count the rows.
#[test]
fn a_step_that_changed_nothing_leaves_the_file_alone() {
    let mut peer = FilePeer::local("little", 0xc000);
    peer.edit((1..=200).map(|id| insert(id, None, None, "")).collect());
    let viewer = Store::open(&peer.path).unwrap();
    viewer.replica().unwrap();
    let before = (viewer.data_version().unwrap(), std::fs::read(&peer.path).unwrap());
    peer.commit();
    assert_eq!((viewer.data_version().unwrap(), std::fs::read(&peer.path).unwrap()), before);

    peer.edit(vec![set(100, "w", "1m")]);
    assert_ne!(viewer.data_version().unwrap(), before.0, "another connection's commit moves it");
}

/// "A held change in local_pending can be larger than 256 KiB, or have no ops"; an undo entry can name no change; and an undo
/// that takes several changes is one step also after a restart.
#[test]
fn rows_that_look_wrong_and_are_not() {
    let mut hub = MemoryHub::new();
    let mut a = FilePeer::attached("a", 0xa000);
    let long = "7".repeat(60_000);
    a.edit((1..=8).map(|id| insert(id, None, None, "")).collect());
    for id in 1..=8 {
        a.edit(vec![set(id, "w", &long)]);
    }
    a.sync(&mut hub);
    a.edit((1..=8).map(|id| reset(id, "w")).collect());
    a.edit(vec![del(99)]);
    a.replica.next_request();
    a.commit();
    a.undo();
    a.undo();
    let sizes = table(&a.path, "SELECT length(ops) FROM local_pending WHERE waits_for IS NOT NULL ORDER BY n");
    assert_eq!(sizes[0], "2", "no ops: []");
    assert!(sizes[1].parse::<usize>().unwrap() > MAX_CHANGE_BYTES);
    a.edit(vec![name(1, "later")]);
    a.restart();
    // Released, the large undo is cut, and its parts stand in front of the later edit.
    a.replica = Replica::from_parts(a.store.replica().unwrap(), Box::new(a.ids.clone()));
    a.sync(&mut hub);
    assert!(a.replica.state().pending.is_empty());
    assert!(a.replica.confirmed().records.values().all(|record| record.fields["w"].value.is_some()));

    let mut local = FilePeer::local("local", 0xd000);
    local.edit(vec![insert(1, None, None, "")]);
    for id in 2..=9 {
        local.edit(vec![insert(id, None, None, ""), set(id, "w", &long)]);
    }
    local.edit((2..=9).map(|id| reset(id, "w")).collect());
    local.undo();
    assert!(table(&local.path, "SELECT joined FROM local_undo").contains(&"1".to_string()));
    local.restart();
    local.redo();
    assert!(local.replica.confirmed().records.values().all(|r| r.fields.get("w").is_none_or(|w| w.value.is_none())));
    local.edit(vec![del(99)]);
    local.undo();
    assert_eq!(local.replica.state().undo.last().unwrap().change, ChangeId::NIL);
    local.restart();
}

/// An edit may hold an op that its format cannot state. It has no effect, and the file still opens.
#[test]
fn ops_that_do_not_decode() {
    let odd = insert_kind(2, None, None, RecordKind::Section("not a word".into()), "");
    let mut local = FilePeer::local("local", 0xc000);
    local.edit(vec![insert(1, None, None, "a")]);
    local.edit(vec![odd.clone()]);
    local.undo();
    local.restart();
    assert_eq!(outline(local.replica.confirmed()), "a");

    let mut hub = MemoryHub::new();
    let mut a = FilePeer::attached("a", 0xa000);
    a.edit(vec![odd.clone()]);
    a.restart();
    a.sync(&mut hub);
    a.edit(vec![odd]);
    a.undo();
    a.restart();
    a.redo();
    a.sync(&mut hub);
    assert_eq!(hub.log(DOC).unwrap().len(), 2);
    assert!(a.replica.confirmed().records.is_empty());
}

#[test]
fn the_log_in_pages() {
    let mut peer = FilePeer::local("pages", 0xc000);
    for id in 1..=5 {
        peer.edit(vec![insert(id, None, None, "")]);
    }
    let all = peer.replica.state().log.clone();
    for (after, max_count, expected) in [
        (0, u32::MAX, &all[..]),
        (0, 2, &all[..2]),
        (2, 2, &all[2..4]),
        (4, 9, &all[4..]),
        (5, 9, &[][..]),
        (u64::MAX, 9, &[][..]),
        (0, 0, &[][..]),
    ] {
        assert_eq!(peer.store.log(after, max_count).unwrap(), expected, "{after}, {max_count}");
    }
}

#[test]
fn text_bases() {
    let mut peer = FilePeer::local("texts", 0xc000);
    assert_eq!(peer.store.text_base("a.oil").unwrap(), None);
    let first = base("a.oil", "wall a {}\r\n// ü\u{0}", &[1, 0, u128::MAX], 1);
    peer.replica.edit("import", vec![insert(1, None, None, "a")]);
    peer.commit_with(Some(&first), &[]);
    let other = base("sub/b.oil", "", &[], 0);
    peer.commit_with(Some(&other), &[]);
    assert_eq!(peer.store.text_base("a.oil").unwrap(), Some(first));
    // "A new export or import replaces the row."
    let second = base("a.oil", "wall a { w: 1m }", &[1], 2);
    peer.commit_with(Some(&second), &[]);
    assert_eq!(peer.store.text_base("a.oil").unwrap(), Some(second.clone()));
    assert_eq!(peer.store.text_base("sub/b.oil").unwrap(), Some(other));
    assert_eq!(count(&peer.path, "local_texts"), 2);

    // The server will number the changes anew, so the base claims nothing any more.
    peer.attach();
    assert_eq!(peer.store.text_base("a.oil").unwrap(), Some(TextBase { seq: 0, ..second }));

    for damage in ["idmap = x'00'", "text = x'ff'", "text = 'text'", "seq = 'one'"] {
        raw(&peer.path).execute(&format!("UPDATE local_texts SET {damage}"), []).unwrap();
        assert!(matches!(peer.store.text_base("a.oil"), Err(StoreError::Corrupt(_))), "{damage}");
        raw(&peer.path).execute("UPDATE local_texts SET idmap = x'', text = x'', seq = 0", []).unwrap();
    }
}

#[test]
fn blobs() {
    let mut hub = MemoryHub::new();
    let mut peer = FilePeer::attached("blobs", 0xc000);
    let oak = Blob::new("image/png", b"oak".to_vec());
    let ash = Blob::fetched(b"ash".to_vec());
    let names = |blob: &Blob| format!("asset(\"sha256:{}\")", hex(&blob.hash.0));
    // "A blob's row is written in the same transaction as the first change that names it."
    peer.replica.edit("oak", vec![with_fields(insert(1, None, None, "a"), &[("texture", &names(&oak))])]);
    peer.commit_with(None, std::slice::from_ref(&oak));
    assert_eq!(peer.store.blob(oak.hash).unwrap(), Some(oak.clone()));
    assert_eq!(peer.store.missing_blobs().unwrap(), []);
    // One that nobody has at hand is "referenced but not fetched yet".
    peer.edit(vec![set(1, "texture", &names(&ash))]);
    let empty = Blob { size: 0, bytes: None, ..ash.clone() };
    assert_eq!(peer.store.blob(ash.hash).unwrap(), Some(empty));
    assert_eq!(peer.store.missing_blobs().unwrap(), [ash.hash]);
    // The server has it.
    peer.sync(&mut hub);
    hub.put_blob(DOC, ash.hash, "image/png", b"ash").unwrap();
    peer.replica.fetch_blobs(&peer.store.missing_blobs().unwrap());
    peer.sync(&mut hub);
    assert_eq!(peer.store.blob(ash.hash).unwrap(), Some(ash.clone()));
    // Its type becomes known later; the bytes of a row never change.
    peer.commit_with(None, &[Blob::new("image/jpeg", b"ash".to_vec())]);
    peer.commit_with(None, &[Blob { bytes: None, size: 0, ..Blob::new("text/plain", b"ash".to_vec()) }]);
    assert_eq!(peer.store.blob(ash.hash).unwrap(), Some(Blob { mime: "image/jpeg".into(), ..ash.clone() }));
    // A change that is pulled names one as well.
    let mut other = FilePeer::attached("other", 0xd000);
    other.sync(&mut hub);
    assert_eq!(other.store.missing_blobs().unwrap(), [ash.hash]);

    assert_eq!(peer.store.blob(BlobHash([7; 32])).unwrap(), None);
    raw(&peer.path).execute("UPDATE doc_blobs SET bytes = x'00'", []).unwrap();
    assert!(matches!(peer.store.blob(oak.hash), Err(StoreError::Corrupt(_))));
}

/// The rows without bytes are the assets that `Replica::assets` holds and nobody has the bytes of, after every step: also
/// when a step names an asset without writing it, because what stood over it is gone.
#[test]
fn the_assets_to_fetch_are_those_a_field_names() {
    let (oak, ash, elm) =
        (Blob::fetched(b"oak".to_vec()), Blob::fetched(b"ash".to_vec()), Blob::fetched(b"elm".to_vec()));
    let names = |blob: &Blob| format!("asset(\"sha256:{}\")", hex(&blob.hash.0));
    let mut peer = FilePeer::attached("to-fetch", 0xc000);
    let expect = |peer: &FilePeer, expected: &[&Blob], what: &str| {
        let mut expected: Vec<BlobHash> = expected.iter().map(|blob| blob.hash).collect();
        expected.sort();
        assert_eq!(peer.store.missing_blobs().unwrap(), expected, "{what}");
    };
    // Both in one step, so that oak is never in a field when a commit looks.
    peer.replica.edit("oak", vec![with_fields(insert(1, None, None, "a"), &[("t", &names(&oak))])]);
    peer.edit(vec![reset(1, "t")]);
    expect(&peer, &[], "the later edit covers it");
    peer.restart();
    peer.undo();
    expect(&peer, &[&oak], "the later edit is dropped, and the field of the earlier one shows again");
    peer.edit(vec![set(1, "t", &names(&ash))]);
    expect(&peer, &[&ash], "another one is picked");
    peer.undo();
    expect(&peer, &[&oak], "and taken back");
    peer.redo();
    expect(&peer, &[&ash], "and picked again");

    // "While any field, live or tombstoned, names it."
    peer.edit(vec![set(1, "u", &names(&elm)), del(1)]);
    expect(&peer, &[&ash, &elm], "a deleted record");
    // Bytes stay, whoever names them.
    peer.commit_with(None, std::slice::from_ref(&ash));
    peer.edit(vec![set(1, "t", "1m"), set(1, "u", "1m")]);
    expect(&peer, &[], "nothing is named");
    assert_eq!(table(&peer.path, "SELECT bytes FROM doc_blobs"), ["617368"], "in hexadecimal");
    peer.edit(vec![set(1, "t", &names(&ash)), set(1, "u", &names(&oak))]);
    expect(&peer, &[&oak], "what is at hand is not fetched");

    // The confirmed document counts beside the one with the pending changes on it.
    let mut hub = MemoryHub::new();
    peer.sync(&mut hub);
    peer.edit(vec![set(1, "u", &names(&elm))]);
    expect(&peer, &[&oak, &elm], "confirmed and pending");
    peer.sync(&mut hub);
    expect(&peer, &[&elm], "confirmed");
}

/// Rows that a program before this one left behind go with the next commit, though it has nothing else to write.
#[test]
fn rows_nobody_names_are_cleared() {
    let mut peer = FilePeer::local("left-behind", 0xc000);
    raw(&peer.path).execute_batch("INSERT INTO doc_blobs VALUES (zeroblob(32), 0, 'a/b', NULL)").unwrap();
    assert_eq!(Store::open(&peer.path).unwrap().missing_blobs().unwrap(), [BlobHash([0; 32])]);
    peer.restart();
    assert_eq!(peer.store.missing_blobs().unwrap(), []);
    assert_eq!(count(&peer.path, "doc_blobs"), 0);
}

#[test]
fn a_blob_that_is_not_what_it_says_is_refused_with_its_step() {
    let good = Blob::new("image/png", vec![1, 2, 3]);
    for (bad, why) in [
        (Blob { hash: BlobHash([0; 32]), ..good.clone() }, "not those of its hash"),
        (Blob { size: 4, ..good.clone() }, "not those of its hash"),
        (
            Blob { size: MAX_BLOB_BYTES as u64 + 1, bytes: Some(vec![0; MAX_BLOB_BYTES + 1]), ..good.clone() },
            "E-ASSET-TOO-LARGE",
        ),
    ] {
        let mut peer = FilePeer::local("bad-blob", 0xc000);
        let before = std::fs::read(&peer.path).unwrap();
        peer.replica.edit("edit", vec![insert(1, None, None, "a")]);
        let delta = peer.replica.take_dirty();
        let blobs = [good.clone(), bad];
        let failed = peer.store.commit(&peer.replica, &delta, Some(&base("a", "", &[], 0)), &blobs);
        assert!(matches!(&failed, Err(StoreError::Refused(text)) if text.contains(why)), "{failed:?}");
        assert_eq!(std::fs::read(&peer.path).unwrap(), before, "nothing was written");
        // The delta is spent. Going on without it would leave a file that lacks a step.
        peer.replica.edit("edit", vec![insert(2, None, None, "b")]);
        let delta = peer.replica.take_dirty();
        assert!(matches!(peer.store.commit(&peer.replica, &delta, None, &[]), Err(StoreError::Refused(_))));
        peer.restart();
        peer.edit(vec![insert(1, None, None, "a")]);
    }
}

/// "A blob is at most 20 MiB."
#[test]
#[ignore = "hashes 20 MiB several times without optimisation"]
fn the_largest_blob() {
    let mut peer = FilePeer::local("large-blob", 0xc000);
    let largest = Blob::new("image/png", vec![0; MAX_BLOB_BYTES]);
    peer.commit_with(None, std::slice::from_ref(&largest));
    assert_eq!(peer.store.blob(largest.hash).unwrap(), Some(largest));
}

#[test]
fn notices_are_kept_until_acknowledged() {
    let mut peer = FilePeer::local("notices", 0xc000);
    for id in 1..=3 {
        peer.edit(vec![Op::Undecodable(format!("{id}"))]);
    }
    let all = peer.replica.notices().to_vec();
    assert_eq!(all.len(), 3);
    peer.restart();
    assert_eq!(peer.replica.notices(), all);
    peer.replica.acknowledge(2);
    peer.commit();
    assert_eq!(table(&peer.path, "SELECT seen FROM local_notices ORDER BY n"), ["1", "1", "0"]);
    // In one step: some are seen that are stored, and one that is not, and another comes.
    peer.edit(vec![Op::Undecodable("4".into())]);
    peer.replica.edit("edit", vec![Op::Undecodable("5".into())]);
    peer.replica.acknowledge(3);
    peer.replica.edit("edit", vec![Op::Undecodable("6".into())]);
    peer.commit();
    peer.restart();
    assert_eq!(peer.replica.notices().len(), 1);
    assert_eq!(table(&peer.path, "SELECT seen FROM local_notices ORDER BY n"), ["1", "1", "1", "1", "0"]);
}

/// Refused changes come back in the order they were refused in, whatever their ids are.
#[test]
fn refused_changes_keep_their_order() {
    let mut peer = FilePeer::local("refused", 0xc000);
    for id in [0xc000, 0xa000, 0xb000] {
        peer.ids = Ids::from(id);
        peer.restart();
        peer.edit(vec![Op::Undecodable("no".into())]);
    }
    let ids: Vec<u128> = reopened(&peer.path).refused.iter().map(|refused| refused.change.id.0).collect();
    assert_eq!(ids, [0xc000, 0xa000, 0xb000]);
}

#[test]
fn where_a_document_is_synced_to() {
    let mut peer = FilePeer::local("remote", 0xc000);
    assert_eq!(peer.store.remote().unwrap(), None);
    for (url, taken) in [
        ("https://example.convex.cloud", true),
        ("https://example.org/a@b?c=d@e", true),
        ("HTTP://127.0.0.1:3210/", true),
        ("wss://example.org?a=1", true),
        ("ws://[::1]:80#a@b", true),
        ("https://user@example.org", false),
        ("https://user:secret@example.org/doc", false),
        ("https://user:secret@example.org", false),
        ("https://user:secret@example.org?q", false),
        ("https://@example.org", false),
        ("https://a@b@example.org", false),
        // To many programs the user name begins behind the last of the slashes, and a tab is nothing.
        ("https:///user:secret@example.org", false),
        ("https://\tuser:secret@example.org", false),
        ("https://example.org\\user:secret@example.org", false),
        ("https://example.org/a b", false),
        ("https://example.org/\n", false),
        (" https://example.org", false),
        // No scheme, or one that a remote cannot have.
        ("", false),
        ("example.org", false),
        ("//example.org", false),
        ("https:example.org", false),
        ("://example.org", false),
        ("https://", false),
        ("https://?q", false),
        ("file://example.org/doc", false),
        ("javascript://example.org", false),
        ("user:secret@https://example.org", false),
    ] {
        let before = peer.store.remote().unwrap();
        let set = peer.store.set_remote(Some(url));
        assert_eq!(set.is_ok(), taken, "{url}");
        if let Err(refused) = set {
            assert!(matches!(refused, StoreError::Refused(_)), "{url}: {refused:?}");
            assert!(!refused.to_string().contains("secret"), "a password does not belong in a message either");
        }
        assert_eq!(peer.store.remote().unwrap(), if taken { Some(url.to_string()) } else { before });
    }
    // Neither an edit nor the attaching touches it, and it does not attach anything.
    peer.edit(vec![insert(1, None, None, "a")]);
    assert!(!reopened(&peer.path).remote);
    peer.attach();
    assert!(reopened(&peer.path).remote);
    assert_eq!(table(&peer.path, "SELECT sequencer FROM orb_meta"), ["remote"]);
    assert!(peer.store.remote().unwrap().is_some());
    peer.store.set_remote(None).unwrap();
    assert_eq!(peer.store.remote().unwrap(), None);
}

/// 10.5, "Offline-only documents": the local log becomes the pending queue, in order, and the server confirms it.
#[test]
fn attaching_moves_the_log_to_the_queue() {
    let mut hub = MemoryHub::new();
    let mut peer = FilePeer::local("attach", 0xc000);
    peer.edit(vec![insert(1, None, None, "a")]);
    for width in 1..40 {
        peer.edit(vec![set(1, "w", &format!("{width}m"))]);
    }
    let log: Vec<ChangeId> = peer.replica.state().log.iter().map(|pulled| pulled.change.id).collect();
    peer.attach();
    assert_eq!(
        [count(&peer.path, "log_changes"), count(&peer.path, "local_pending"), count(&peer.path, "doc_records")],
        [0, 40, 0]
    );
    peer.restart();
    peer.sync(&mut hub);
    let sequenced: Vec<ChangeId> = hub.log(DOC).unwrap().iter().map(|pulled| pulled.change.id).collect();
    assert_eq!(sequenced, log);
    assert_eq!(
        [count(&peer.path, "log_changes"), count(&peer.path, "local_pending"), count(&peer.path, "doc_records")],
        [40, 0, 1]
    );
}

/// "A change is marked `sent` and committed before the `Push` that carries it is handed to the transport."
#[test]
fn sent_is_written_before_the_push() {
    let mut hub = MemoryHub::new();
    let mut peer = FilePeer::attached("sent", 0xc000);
    peer.sync(&mut hub);
    peer.edit(vec![insert(1, None, None, "a")]);
    let n = table(&peer.path, "SELECT n FROM local_pending");
    assert!(matches!(peer.replica.next_request(), Some(Request::Push(_))));
    peer.commit();
    assert_eq!(table(&peer.path, "SELECT n, sent FROM local_pending"), [format!("{}|1", n[0])], "the row stays");
    peer.restart();
    peer.undo();
    assert_eq!(count(&peer.path, "local_pending"), 2, "an undo of what may be on the server waits for it");
    peer.sync(&mut hub);
    assert_eq!(hub.log(DOC).unwrap().len(), 2);
}

/// "Another program re-folds on open": the state in the file is another revision's work, and wrong.
#[test]
fn a_state_of_another_revision_is_folded_again() {
    let mut peer = FilePeer::local("refold", 0xc000);
    peer.edit(vec![group(1, None, None, "g"), insert(2, Some(1), None, "a")]);
    peer.edit(vec![set(2, "w", "1m")]);
    let right = peer.replica.state().clone();
    raw(&peer.path)
        .execute_batch(
            "UPDATE local_replica SET folded_rev = 0; UPDATE doc_fields SET expr = '2m';
             UPDATE log_changes SET hash = zeroblob(32) WHERE seq = 2; UPDATE doc_records SET note = 'old' WHERE name = 'g'",
        )
        .unwrap();
    assert_ne!(reopened(&peer.path).confirmed, right.confirmed);
    peer.restart();
    assert_eq!(reopened(&peer.path), right);
    assert_eq!(table(&peer.path, "SELECT folded_rev FROM local_replica"), [APPLY_REV.to_string()]);
}

/// 10.5, "Several processes on one file". Whatever the other one wrote, this one has not seen it.
#[test]
fn another_process_moves_the_file() {
    type Step = fn(&mut FilePeer);
    let steps: [(&str, Step); 5] = [
        ("an edit", |other| {
            other.edit(vec![insert(5, None, None, "b")]);
        }),
        ("an undo that drops a change", |other| drop(other.undo())),
        ("a text base", |other| other.commit_with(Some(&base("a.oil", "", &[], 0)), &[])),
        ("a queued change is marked as sent", |other| {
            assert!(matches!(other.replica.next_request(), Some(Request::Push(_))));
            other.commit();
        }),
        ("notices are acknowledged", |other| {
            other.replica.acknowledge(1);
            other.commit();
        }),
    ];
    for (what, step) in steps {
        let mut hub = MemoryHub::new();
        let mut one = FilePeer::attached("one", 0xc000);
        one.sync(&mut hub);
        one.edit(vec![Op::Undecodable(String::new())]);
        one.edit(vec![insert(1, None, None, "a")]);
        let mut other = FilePeer::open("one", one.path.clone(), Ids::from(0xe000));
        // The first request after an open is for the head. The next would be the push.
        assert!(other.step(&mut hub));
        step(&mut other);
        let there = reopened(&one.path);

        one.replica.undo();
        let delta = one.replica.take_dirty();
        let failed = one.store.commit(&one.replica, &delta, None, &[]);
        assert!(matches!(failed, Err(StoreError::Moved)), "{what}: {failed:?}");
        assert_eq!(reopened(&one.path), there, "{what}: nothing was written");
        // "Load the replica again, make the edit again, and commit."
        one.restart();
        one.edit(vec![insert(9, None, None, "c")]);
    }
}

/// A commit has to be of the replica that the file holds, and of all its steps.
#[test]
fn a_replica_that_is_not_the_one_in_the_file() {
    let refused = |result: Result<(), StoreError>| assert!(matches!(result, Err(StoreError::Refused(_))), "{result:?}");
    let mut peer = FilePeer::local("mine", 0xc000);
    let id = peer.replica.state().id;
    let ids = || Box::new(Ids::from(0xf000));

    let mut unloaded = Store::open(&peer.path).unwrap();
    refused(unloaded.commit(&peer.replica, &ReplicaDelta::default(), None, &[]));
    for (what, doc, id) in [("document", DocId(1), id), ("replica", DOC, ReplicaId(1))] {
        let mut stranger = Replica::new(doc, id, ids());
        stranger.edit(what, vec![insert(1, None, None, "a")]);
        let delta = stranger.take_dirty();
        refused(peer.store.commit(&stranger, &delta, None, &[]));
        peer.restart();
    }
    // A step whose delta was thrown away.
    peer.replica.edit("lost", vec![insert(1, None, None, "a")]);
    peer.replica.take_dirty();
    peer.replica.edit("next", vec![insert(2, None, None, "b")]);
    let delta = peer.replica.take_dirty();
    refused(peer.store.commit(&peer.replica, &delta, None, &[]));
    assert_eq!(count(&peer.path, "log_changes"), 0);
    peer.restart();
}

/// 10.6 with real files: two replicas and a copy converge.
#[test]
fn peers_on_files_converge() {
    let mut hub = MemoryHub::new();
    let mut a = FilePeer::local("a", 0xa000);
    a.edit(vec![group(1, None, None, "g"), insert(2, None, Some(1), "a")]);
    let mut copy = a.copy("copy", 0xb000);
    a.edit(vec![set(2, "w", "1m")]);
    copy.edit(vec![del(2)]);
    a.attach();
    copy.attach();
    let mut late = FilePeer::attached("late", 0xc000);
    for _ in 0..2 {
        for peer in [&mut a, &mut copy, &mut late] {
            peer.sync(&mut hub);
        }
    }
    let states = [&a, &copy, &late].map(|peer| reopened(&peer.path));
    assert!(states.iter().all(|state| state.confirmed == states[0].confirmed && state.hashes == states[0].hashes));
    assert_eq!((states[0].head, outline(&states[0].confirmed)), (3, "g -a{w=1m}".into()));
    assert_eq!(states.map(|state| state.notices.len()), [1, 1, 0], "both authors are told");
}
