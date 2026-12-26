//! The fixed cases of 10.7 on real `.orb` files, numbered as there. Every step is committed, read back and compared
//! (`FilePeer::commit`), and the process ends and begins again wherever a case leaves room for it. Cases 1, 2, 7 and 8 are in
//! `store_converge.rs`, case 15 in `src/kills.rs` and `store_process.rs`; cases 5 and 12 need the text importer.

#[path = "../../orbit-core/tests/doc_support/mod.rs"]
mod doc_support;
mod store_support;
#[path = "../../orbit-core/tests/sync_support/mod.rs"]
mod sync_support;

use std::collections::{BTreeMap, BTreeSet};

use doc_support::pairs::{pairs, A, B};
use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::lang::TextBase;
use orbit_core::sync::*;
use orbit_store::{Blob, Store};
use serde_json::Value;
use store_support::*;
use sync_support::sorted;

/// Two files that have both seen `ops`, which the first made as one change.
fn pair(ops: Vec<Op>) -> (MemoryHub, FilePeer, FilePeer) {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (FilePeer::attached("a", 0xa1), FilePeer::attached("b", 0xb1));
    a.edit(ops);
    a.sync(&mut hub);
    b.sync(&mut hub);
    (hub, a, b)
}

fn one() -> Vec<Op> {
    vec![insert(1, None, None, "a")]
}

fn width(peer: &FilePeer) -> Option<String> {
    let field = peer.replica.optimistic().records[&r(1)].fields.get("w")?;
    Some(field.value.as_ref()?.0.to_string())
}

fn at(record: u128, field: &str) -> Loc {
    Loc { record: r(record), field: Some(field.into()), tokens: None }
}

/// Case 3: authors who write different slots of the same records at once.
#[test]
fn case_03_what_nobody_else_writes_is_in_effect() {
    let (mut hub, a, b) =
        pair(vec![group(1, None, None, "g"), insert(2, None, Some(1), "a"), insert(3, None, Some(2), "b")]);
    let mut peers = [a, b, FilePeer::attached("c", 0xc1)];
    peers[2].sync(&mut hub);
    peers[0].edit(vec![set(2, "w", "1m"), name(3, "z"), insert(4, Some(1), None, "p")]);
    peers[1].edit(vec![set(2, "h", "2m"), mv(3, Some(1), None), note(2, "n")]);
    peers[2].edit(vec![del(3), set(3, "w", "3m"), insert(5, None, Some(3), "q")]);
    peers.iter_mut().for_each(FilePeer::restart);
    quiesce(&mut hub, &mut peers);
    assert_converged(&hub, &peers);
    for peer in &peers {
        assert_eq!(outline(&reopened(&peer.path).confirmed), "g[-z{w=3m} p] a{h=2m,w=1m}\"n\" q");
    }
}

/// Case 4: "an export at sequence 10, a collaborator's `SetField` on `shell.thickness` at 12, and an import of the old text
/// with its own edit of that field. The import's change carries `base_seq` 10, both authors receive `Overwrote` and
/// `Overwritten`." The number comes from the base row in the file, which another process has written.
#[test]
fn case_04_an_import_of_a_stale_export() {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (FilePeer::attached("a", 0xa1), FilePeer::attached("b", 0xb1));
    a.edit(vec![insert(1, None, None, "shell"), set(1, "thickness", "20cm")]);
    for n in 2..=10 {
        a.edit(vec![insert(n, None, None, "")]);
    }
    a.sync(&mut hub);
    b.sync(&mut hub);
    let exported = TextBase {
        path: "house.oil".into(),
        text: "shell(thickness: 20cm)".into(),
        idmap: vec![r(1)],
        seq: a.replica.state().head,
    };
    a.commit_with(Some(&exported), &[]);
    b.edit(vec![insert(11, None, None, "")]);
    let theirs = b.edit(vec![set(1, "thickness", "30cm")]);
    b.sync(&mut hub);
    a.sync(&mut hub);
    assert_eq!(a.replica.state().head, 12);
    a.restart();

    let base = a.store.text_base("house.oil").unwrap().unwrap();
    assert_eq!((&base, base.seq), (&exported, 10));
    let mine = a.replica.edit_based("import", vec![set(1, "thickness", "25cm")], base.seq);
    a.commit_with(Some(&TextBase { text: "shell(thickness: 25cm)".into(), ..base }), &[]);
    let stored = reopened(&a.path);
    assert_eq!((stored.pending[0].change.base_seq, stored.pending[0].change.base_hash), (10, stored.hashes[10]));
    a.restart();
    a.sync(&mut hub);
    b.sync(&mut hub);
    assert_eq!(a.told(), sorted(&[Notice::Overwrote { change: mine, op: 0, theirs }]));
    assert_eq!(b.told(), sorted(&[Notice::Overwritten { mine: theirs, by: mine, at: at(1, "thickness") }]));
    assert_converged(&hub, &[a, b]);
}

/// Case 6: set, set, undo, undo, redo, redo, with a foreign write after so many steps, and a new process for every step.
#[test]
fn case_06_a_stack_with_a_foreign_write_at_every_position() {
    let f = "9m";
    for (position, expected) in ["2m", "2m", f, f, f, f, f].into_iter().enumerate() {
        let (mut hub, mut a, mut b) = pair(one());
        for step in 0..=6 {
            if step == position {
                b.sync(&mut hub);
                b.edit(vec![set(1, "w", f)]);
                b.sync(&mut hub);
                a.sync(&mut hub);
            }
            a.restart();
            match step {
                0 | 1 => drop(a.edit(vec![set(1, "w", &format!("{}m", step + 1))])),
                2 | 3 => drop(a.undo()),
                4 | 5 => drop(a.redo()),
                _ => {}
            }
            a.sync(&mut hub);
        }
        b.sync(&mut hub);
        assert_eq!(width(&a).as_deref(), Some(expected), "foreign write at {position}");
        a.sync(&mut hub);
        assert_converged(&hub, &[a, b]);
    }
}

/// Case 6: insert, delete, undo, undo, redo, redo, and the same with two renames; synced after every step, and not at all;
/// and with a foreign write to the same slot at every position.
#[test]
fn case_06_insert_delete_and_rename_rename() {
    let renames = || (vec![name(1, "b")], vec![name(1, "c")]);
    let inserted = || (vec![insert(2, None, Some(1), "b")], vec![del(2)]);
    for ((first, second), middle, start) in [(inserted(), "a b", "a -b"), (renames(), "b", "a")] {
        for online in [true, false] {
            let (mut hub, mut a, b) = pair(one());
            a.edit(first.clone());
            if online {
                a.sync(&mut hub);
            }
            a.edit(second.clone());
            let end = a.optimistic();
            let mut seen = Vec::new();
            for step in 0..4 {
                if online {
                    a.sync(&mut hub);
                }
                a.restart();
                if step < 2 { a.undo() } else { a.redo() }.unwrap();
                seen.push(a.optimistic());
            }
            // An insert that was never sent leaves nothing at all.
            let start = if online { start } else { "a" };
            assert_eq!(seen, [middle, start, middle, &end], "online {online}");
            let mut peers = [a, b];
            quiesce(&mut hub, &mut peers);
            assert_eq!(peers[1].confirmed(), end);
            assert_converged(&hub, &peers);
        }
    }

    // The foreign write stands when it comes after both edits, and is covered by an edit that comes after it.
    let foreign = |(first, second): (Vec<Op>, Vec<Op>), theirs: Vec<Op>, position: usize| {
        let (mut hub, mut a, mut b) = pair(one());
        for step in 0..=4 {
            if step == position {
                b.sync(&mut hub);
                b.edit(theirs.clone());
                b.sync(&mut hub);
                a.sync(&mut hub);
            }
            a.restart();
            match step {
                0 => drop(a.edit(first.clone())),
                1 => drop(a.edit(second.clone())),
                2 | 3 => drop(a.undo()),
                _ => {}
            }
            a.sync(&mut hub);
        }
        b.sync(&mut hub);
        let end = a.confirmed();
        assert_converged(&hub, &[a, b]);
        end
    };
    // Before A's first rename the foreign one is what A's undos go back to; at any later time it is the last word.
    for position in 0..=4 {
        assert_eq!(foreign(renames(), vec![name(1, "f")], position), "f", "rename at {position}");
    }
    // The record is there from step 1 on. B's delete of it, at any of these times, is the last to write its flag, except
    // when A deletes it afterwards and takes that back: then the flag is as B left it.
    for position in 1..=4 {
        assert_eq!(foreign(inserted(), vec![del(2)], position), "a -b", "delete at {position}");
    }
}

/// Case 6: "an offline edit, its offline undo and a concurrent foreign write to the same field end with the foreign value",
/// whether the edit was dropped or had been sent, and on whichever side of it the foreign write lands.
#[test]
fn case_06_an_offline_edit_its_offline_undo_and_a_foreign_write() {
    for (sent, foreign_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut hub, mut a, mut b) = pair(vec![insert(1, None, None, "a"), set(1, "w", "1m")]);
        b.edit(vec![set(1, "w", "9m")]);
        a.edit(vec![set(1, "w", "2m")]);
        if sent {
            hub.inject("a", if foreign_first { Fault::LostRequest } else { Fault::LostResponse });
            a.step(&mut hub);
        }
        // "Reads the committed flag": the process that undoes is not the one that pushed.
        a.restart();
        assert_eq!(a.undo().unwrap().held, sent);
        a.restart();
        assert_eq!(width(&a).as_deref(), Some("1m"));
        let mut peers = if foreign_first { [b, a] } else { [a, b] };
        peers[0].sync(&mut hub);
        quiesce(&mut hub, &mut peers);
        assert_eq!(peers[0].confirmed(), "a{w=9m}", "sent {sent}, foreign first {foreign_first}");
        assert_converged(&hub, &peers);
    }
}

/// The notices that `tests/vectors/notices.json` has for each file of each case.
fn notice_vectors() -> BTreeMap<String, Value> {
    let text = std::fs::read_to_string(vector_path("notices.json")).unwrap();
    let vectors: Vec<Value> = serde_json::from_str(&text).unwrap();
    vectors.into_iter().map(|vector| (vector["name"].as_str().unwrap().to_string(), vector)).collect()
}

fn told_in(vector: &Value, file: usize) -> BTreeSet<String> {
    let notices = vector["told"][file]["notices"].as_array().unwrap().iter();
    notices.map(|notice| format!("{:?}", decode_notice(&serde_json::to_vec(notice).unwrap()).unwrap())).collect()
}

/// Case 9: "for every pair of concurrent changes of the conflict table, in both server orders, each author holds the notice,
/// including after a restart between pull and display".
#[test]
fn case_09_who_is_told() {
    let vectors = notice_vectors();
    for pair in pairs() {
        for a_first in [true, false] {
            let name = format!("{}/{}", pair.name, if a_first { "a_first" } else { "b_first" });
            let mut hub = MemoryHub::new();
            let mut author = FilePeer::attached("author", c(1).0);
            author.watched = false;
            for ops in &pair.base {
                author.edit(ops.clone());
            }
            author.sync(&mut hub);
            let (mut a, mut b) = (FilePeer::attached("a", A.0), FilePeer::attached("b", B.0));
            (a.watched, b.watched) = (false, false);
            a.sync(&mut hub);
            b.sync(&mut hub);
            assert_eq!((a.edit(pair.a.clone()), b.edit(pair.b.clone())), (A, B));
            let (first, second) = if a_first { (&mut a, &mut b) } else { (&mut b, &mut a) };
            first.sync(&mut hub);
            second.sync(&mut hub);
            first.sync(&mut hub);
            author.sync(&mut hub);
            let outcome = if a_first { pair.a_first.1 } else { pair.b_first.1 };
            assert_eq!(a.confirmed(), outcome, "{name}");
            for (at, peer) in [&mut author, &mut a, &mut b].into_iter().enumerate() {
                peer.restart();
                assert_eq!(sorted(peer.replica.notices()), told_in(&vectors[&name], at), "{name}: {}", peer.user);
                // Shown and acknowledged, they do not come back.
                peer.replica.acknowledge(usize::MAX);
                peer.commit();
                peer.restart();
                assert_eq!(peer.replica.notices(), [], "{name}: {}", peer.user);
            }
            assert_converged(&hub, &[author, a, b]);
        }
    }
}

/// Case 9 with every vector, those for the writer and the toucher of a slot included: a file that knows which changes are its
/// own pulls the log a change at a time, each in a new process.
#[test]
fn case_09_every_vector_from_the_log_alone() {
    let vectors = notice_vectors();
    assert_eq!(vectors.len(), 50);
    for (name, vector) in vectors {
        let steps = vector["steps"].as_array().unwrap().iter();
        let changes: Vec<Change> =
            steps.map(|step| decode_change(&serde_json::to_vec(&step["change"]).unwrap()).unwrap()).collect();
        for file in 0..vector["told"].as_array().unwrap().len() {
            let mut hub = MemoryHub::new();
            let mut peer = FilePeer::attached("told", 1);
            peer.watched = false;
            for id in vector["told"][file]["mine"].as_array().unwrap() {
                let id = u128::from_str_radix(id.as_str().unwrap(), 16).unwrap();
                raw(&peer.path).execute("INSERT INTO local_mine VALUES (?1)", [id.to_be_bytes()]).unwrap();
            }
            peer.restart();
            peer.sync(&mut hub);
            for change in &changes {
                hub.push(DOC, std::slice::from_ref(change)).unwrap();
                peer.sync(&mut hub);
                peer.restart();
            }
            assert_eq!(peer.told(), told_in(&vector, file), "{name}");
            assert_eq!(hex(&state_hash(&reopened(&peer.path).confirmed)), vector["state_hash"], "{name}");
            assert_converged(&hub, &[peer]);
        }
    }
}

/// Case 10: "a replica that is 10,000 one-op changes behind catches up in pages and converges; so does a new replica pulling
/// from 1", here with a process that is killed after every page.
#[test]
fn case_10_ten_thousand_changes_behind() {
    let mut hub = MemoryHub::new();
    let mut behind = FilePeer::attached("behind", 0xb0000);
    behind.edit(one());
    behind.sync(&mut hub);
    let mut author = Replica::new(DOC, ReplicaId(7), Box::new(Ids::from(0xa0000)));
    author.attach();
    while author.sync_step(&mut hub).more {}
    for n in 0..10_000 {
        author.edit(
            "edit",
            vec![if n % 10 == 0 { insert(n + 2, None, None, "") } else { set(1, "w", &format!("{n}mm")) }],
        );
    }
    while author.sync_step(&mut hub).more {}
    let late = behind.edit(vec![set(1, "w", "1m")]);

    let new = FilePeer::attached("new", 0xc0000);
    let mut peers = [behind, new];
    for peer in &mut peers {
        peer.watched = false;
        let mut heads = vec![peer.replica.state().head];
        // A head, a page, a head, a page: each process asks where the server is.
        while peer.step(&mut hub) {
            if *heads.last().unwrap() != peer.replica.state().head {
                heads.push(peer.replica.state().head);
                peer.restart();
            }
        }
        assert!(heads.len() >= 6, "in pages of at most 2,000: {heads:?}");
        assert!(heads.windows(2).all(|two| two[1] - two[0] <= 2_000), "{heads:?}");
    }
    peers[1].sync(&mut hub);
    let log = hub.log(DOC).unwrap();
    assert_eq!((log.len(), log.last().unwrap().change.id), (10_002, late));
    for peer in &peers {
        let state = reopened(&peer.path);
        assert!(state == *peer.replica.state());
        assert_eq!((state.head, count(&peer.path, "doc_records")), (10_002, 1_001));
        assert_eq!(state.hashes.last(), peers[0].replica.state().hashes.last());
        // The columns `pos`, which every page has shifted, are those of the last to be inserted, first.
        let first = table(&peer.path, "SELECT hex(id) FROM doc_records ORDER BY pos LIMIT 2");
        assert_eq!(first, [format!("{:032X}", 9_992), format!("{:032X}", 9_982)]);
    }
    assert_eq!(peers[0].told().len(), 1, "it has overwritten what it had not seen");
}

/// One row of the table of 10.2 changed: a `SetField` on a deleted record is not applied.
fn faulty(doc: &mut Document, change: &Change, digest: &mut StateDigest) -> Tracked {
    let on_tombstone = |op: &Op| match op {
        Op::SetField { id, .. } => doc.records.get(id).is_some_and(|record| record.deleted),
        _ => false,
    };
    let ops = change.ops.iter().filter(|op| !on_tombstone(op)).cloned().collect();
    doc.apply_tracked(&Change { ops, ..change.clone() }, digest)
}

/// Two true files and one of a faulty program, which has just folded the first change it folds wrongly.
fn with_a_faulty_one(rev: u16) -> (MemoryHub, [FilePeer; 2], FilePeer) {
    let (mut hub, mut a, mut b) = pair(one());
    let mut bad = FilePeer::attached("bad", 0xbad1);
    bad.restart_with(Program { rev, apply: faulty });
    bad.sync(&mut hub);
    a.edit(vec![del(1)]);
    a.edit(vec![set(1, "w", "1m")]);
    for peer in [&mut a, &mut b, &mut bad] {
        peer.sync(&mut hub);
    }
    assert_ne!(bad.log_hash(), a.log_hash());
    assert_eq!(table(&bad.path, "SELECT folded_rev FROM local_replica"), [rev.to_string()]);
    (hub, [a, b], bad)
}

/// Case 11: "every change it makes after the difference folds as a no-op on the others, which stay converged with the hub and
/// keep editing; the altered replica raises `Diverged` at the first foreign change and goes read-only. Rebuilt with the true
/// `apply`, it re-folds from 1, converges, and finds its own lost edits in `local_refused`."
#[test]
fn case_11_a_faulty_older_program_is_contained() {
    let (mut hub, mut good, mut bad) = with_a_faulty_one(APPLY_REV - 1);
    let lost = [bad.edit(vec![insert(2, None, None, "lost")]), bad.edit(vec![insert(3, None, None, "too")])];
    bad.sync(&mut hub);
    assert_eq!(bad.confirmed(), "too lost -a", "it believes in them");
    for (peer, new) in good.iter_mut().zip([4, 5]) {
        peer.sync(&mut hub);
        assert_eq!(peer.confirmed().matches("lost").count(), 0);
        peer.edit(vec![insert(new, None, None, "")]);
        peer.sync(&mut hub);
    }
    good[0].sync(&mut hub);
    assert_converged(&hub, &good);

    // The faulty one takes its own log from its file, folds it again, and stops. So does every process after it.
    bad.sync(&mut hub);
    let diverged = |peer: &FilePeer| peer.told().iter().filter(|notice| notice.starts_with("Diverged")).count();
    assert_eq!((bad.replica.read_only().is_some(), diverged(&bad)), (true, 1));
    bad.restart();
    bad.sync(&mut hub);
    assert_eq!((bad.replica.read_only().is_some(), diverged(&bad)), (true, 1), "told once");
    let refused = bad.edit(vec![del(2)]);
    good[0].edit(vec![set(1, "w", "2m")]);
    good[0].sync(&mut hub);
    bad.sync(&mut hub);
    assert_eq!(bad.replica.state().head, hub.log(DOC).unwrap().len() as u64, "it goes on pulling");

    // The program is updated. It finds the revision in the file.
    bad.restart_with(Program::RUNNING);
    assert_eq!(table(&bad.path, "SELECT folded_rev FROM local_replica"), [APPLY_REV.to_string()]);
    let kept: Vec<ChangeId> = reopened(&bad.path).refused.iter().map(|refused| refused.change.id).collect();
    assert_eq!(kept, [refused, lost[0], lost[1]]);
    // Its author can make them again.
    let again = reopened(&bad.path).refused[1].change.ops.clone();
    bad.edit(again);
    let [a, b] = good;
    let mut peers = [a, b, bad];
    quiesce(&mut hub, &mut peers);
    assert!(peers[0].confirmed().contains("lost"));
    assert_converged(&hub, &peers);
}

/// "With equal revisions on the two sides, both stop", and are still stopped when they are opened again.
#[test]
fn case_11_with_equal_revisions_both_sides_stop() {
    let (mut hub, mut good, mut bad) = with_a_faulty_one(APPLY_REV);
    bad.edit(vec![insert(2, None, None, "lost")]);
    bad.sync(&mut hub);
    good[0].edit(vec![insert(3, None, None, "")]);
    for peer in good.iter_mut().chain([&mut bad]) {
        peer.sync(&mut hub);
    }
    assert_eq!(good[0].log_hash(), good[1].log_hash(), "the two that agree still do");
    for peer in good.iter_mut().chain([&mut bad]) {
        peer.restart();
        assert!(peer.replica.read_only().is_some(), "{}", peer.user);
        assert!(peer.told().iter().any(|notice| notice.starts_with("Diverged")), "{}", peer.user);
    }
}

/// Case 11, "stale state is the cheap explanation": a file whose tables are not the fold of its log heals itself from the log.
#[test]
fn case_11_stale_tables_are_folded_again() {
    let (mut hub, [mut a, _b], mut stale) = with_a_faulty_one(APPLY_REV - 1);
    raw(&stale.path).execute("UPDATE local_replica SET folded_rev = ?1", [APPLY_REV]).unwrap();
    stale.restart_with(Program::RUNNING);
    assert_eq!((stale.confirmed().as_str(), stale.replica.read_only()), ("-a", None), "nothing says so yet");
    a.edit(vec![insert(5, None, None, "")]);
    a.sync(&mut hub);
    stale.sync(&mut hub);
    assert_eq!((stale.replica.read_only(), stale.told().len()), (None, 0));
    assert_converged(&hub, &[a, stale]);
}

/// Case 13, the part of the file and the hub: a row without bytes until they are fetched, whoever is killed on the way, and
/// "a blob with the wrong hash is rejected, by the hub when it is recorded and by the replica when it is downloaded".
#[test]
fn case_13_blobs() {
    let (mut hub, mut a, mut b) = pair(one());
    let hash = BlobHash::of(b"pixels");
    a.edit(vec![set(1, "map", &format!("asset(\"sha256:{}\")", hex(&hash.0)))]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    b.restart();
    assert_eq!(b.store.missing_blobs().unwrap(), [hash]);
    assert_eq!(hub.put_blob(DOC, hash, "image/png", b"others"), Err(TransportError::BadBlob));

    let ask = |b: &mut FilePeer| {
        b.replica.fetch_blobs(&b.store.missing_blobs().unwrap());
        while !matches!(b.replica.next_request().unwrap(), Request::GetBlob(asked) if asked == hash) {
            b.replica.handle(Response::Head(Head { seq: 2, format: OP_FORMAT }));
        }
    };
    // The server has nothing, then something else.
    ask(&mut b);
    assert_eq!(b.replica.handle(Response::Failed(TransportError::NoSuchBlob)).blobs, []);
    ask(&mut b);
    let out = b.replica.handle(Response::Blob(hash, b"others".to_vec()));
    assert_eq!((out.failed, out.blobs), (Some(TransportError::BadBlob), vec![]));
    b.commit();
    assert_eq!(b.store.missing_blobs().unwrap(), [hash]);
    // It arrives, and the process is killed before it is written. The next one asks again.
    hub.put_blob(DOC, hash, "image/png", b"pixels").unwrap();
    ask(&mut b);
    assert_eq!(b.replica.handle(Response::Blob(hash, b"pixels".to_vec())).blobs.len(), 1);
    b.restart();
    assert_eq!(b.store.missing_blobs().unwrap(), [hash]);
    b.replica.fetch_blobs(&b.store.missing_blobs().unwrap());
    b.sync(&mut hub);
    b.restart();
    assert_eq!(b.store.missing_blobs().unwrap(), []);
    assert_eq!(b.store.blob(hash).unwrap(), Some(Blob::fetched(b"pixels".to_vec())));
    assert_converged(&hub, &[a, b]);
}

/// Case 14: "both copies edit offline, the same record and different ones; both attach to one server. The shared prefix is
/// sequenced once, both tails are sequenced, the states converge, each copy holds exactly the notices that name its own
/// changes, and an undo in one copy never undoes an edit made in the other."
#[test]
fn case_14_copies() {
    let mut hub = MemoryHub::new();
    let mut a = FilePeer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "a"), insert(2, None, Some(1), "b")]);
    a.edit(vec![set(1, "w", "1m")]);
    let mut b = a.copy("b", 0xb1);
    assert_eq!(a.replica.state().id, b.replica.state().id, "it carries the same replica id");
    let of_a = a.edit(vec![set(1, "w", "2m")]);
    let of_b = b.edit(vec![set(1, "w", "3m")]);
    a.edit(vec![insert(3, None, None, "c")]);
    b.edit(vec![insert(4, None, None, "d")]);
    a.attach();
    b.attach();
    a.restart();
    a.sync(&mut hub);
    b.restart();
    b.sync(&mut hub);
    a.sync(&mut hub);
    assert_eq!(hub.log(DOC).unwrap().len(), 2 + 2 + 2, "the shared changes are sequenced once");
    assert_eq!(b.told(), sorted(&[Notice::Overwrote { change: of_b, op: 0, theirs: of_a }]));
    assert_eq!(a.told(), sorted(&[Notice::Overwritten { mine: of_a, by: of_b, at: at(1, "w") }]));
    // An undo in one copy leaves what the other made alone.
    a.undo().unwrap();
    assert_eq!(a.optimistic(), "d -c a{w=3m} b");
    a.restart();
    let report = a.undo().unwrap();
    assert_eq!((report.not_undone, a.optimistic()), (vec![at(1, "w")], "d -c a{w=3m} b".into()));
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    peers[1].undo().unwrap();
    assert_eq!(peers[1].optimistic(), "-d -c a{w=3m} b");
    peers[1].undo().unwrap();
    assert_eq!(peers[1].optimistic(), "-d -c a{w=2m} b");
    quiesce(&mut hub, &mut peers);
    assert_converged(&hub, &peers);
}

/// Case 14 for a file that has been synced all along: it is copied with a change on its way and one not sent, and both the
/// file and the copy go on, on two machines, with the same queue.
#[test]
fn case_14_a_copy_of_an_attached_file() {
    // Who comes first, and whether the original has taken back what it had not sent.
    for (copy_first, undone) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("copy first {copy_first}, undone {undone}");
        let (mut hub, mut a, b) = pair(one());
        let sent = a.edit(vec![set(1, "w", "1m")]);
        hub.inject("a", Fault::LostResponse);
        a.step(&mut hub);
        let queued = a.edit(vec![set(1, "h", "1m")]);
        let mut copy = a.copy("copy", 0xc1);
        assert_eq!(copy.replica.state(), a.replica.state());
        if undone {
            assert_eq!(a.undo(), Some(UndoReport::default()), "{what}: taken back unsent");
        }
        let of_a = a.edit(vec![set(1, "d", "1m")]);
        let of_copy = copy.edit(vec![set(1, "d", "2m")]);
        let mut peers = if copy_first { [copy, a, b] } else { [a, copy, b] };
        quiesce(&mut hub, &mut peers);
        let log = assert_converged(&hub, &peers);
        let changes: BTreeSet<ChangeId> = log.changes.iter().skip(1).map(|change| change.id).collect();
        assert_eq!(
            (log.changes.len(), changes),
            (5, BTreeSet::from([sent, queued, of_a, of_copy])),
            "{what}: each once"
        );

        // Two edits of one field that did not see each other, by files with one replica id. Both are told, nobody else is.
        let (over, under) = if copy_first { (of_a, of_copy) } else { (of_copy, of_a) };
        assert_eq!(peers[1].told(), sorted(&[Notice::Overwrote { change: over, op: 0, theirs: under }]), "{what}");
        let overwritten = Notice::Overwritten { mine: under, by: over, at: at(1, "d") };
        assert_eq!(peers[0].told(), sorted(&[overwritten]), "{what}");
        assert_eq!(peers[2].told(), BTreeSet::new(), "{what}");
        // Each has its own edit on top of its stack, and the loser finds the slot written since.
        let report = peers[0].undo().unwrap();
        assert_eq!(report.not_undone, [at(1, "d")], "{what}");
        assert_eq!(peers[1].undo().unwrap().not_undone, [], "{what}");
        quiesce(&mut hub, &mut peers);
        assert_converged(&hub, &peers);
        // What stood in the field before the later of the two edits was the other's value.
        let left = if copy_first { "2m" } else { "1m" };
        assert_eq!(peers[2].confirmed(), format!("a{{d={left},h=1m,w=1m}}"), "{what}");
    }
}

/// Two copies of one file on one machine: nothing they write mixes, and `Store::create` never gives an id twice.
#[test]
fn case_14_a_copy_shares_nothing_with_its_original() {
    let mut a = FilePeer::local("a", 0xa1);
    a.edit(one());
    let before = std::fs::read(&a.path).unwrap();
    let mut copy = a.copy("copy", 0xc1);
    copy.edit(vec![del(1)]);
    copy.undo();
    copy.edit(vec![insert(2, None, None, "b")]);
    assert_eq!(std::fs::read(&a.path).unwrap(), before);
    a.edit(vec![insert(3, None, None, "c")]);
    assert_eq!((a.confirmed().as_str(), copy.confirmed().as_str()), ("c a", "b a"));
    let ids: BTreeSet<ReplicaId> = (0..20)
        .map(|_| {
            let path = new_path("ids");
            let id = Store::create(&path, DOC).unwrap().replica().unwrap().id;
            remove(&path);
            id
        })
        .collect();
    assert_eq!(ids.len(), 20);
}
