//! Real processes on one `.orb` file: one that is killed at any moment, inside SQLite's own COMMIT too (10.7, case 15), and
//! two that edit at once (10.5, "Several processes on one file").
//!
//! A child process is this test program, asked for the one test `child`, which does the work that `ORBIT_CHILD` names.

#[path = "../../orbit-core/tests/doc_support/mod.rs"]
mod doc_support;
mod store_support;
#[path = "../../orbit-core/tests/sync_support/mod.rs"]
mod sync_support;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use orbit_core::ids::*;
use orbit_core::lang::TextBase;
use orbit_core::sync::*;
use orbit_store::{RandomIds, Store, StoreError};
use rusqlite::ErrorCode;
use store_support::*;

fn spawn(work: &str, path: &Path) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--nocapture", "--test-threads=1"])
        .env("ORBIT_CHILD", work)
        .env("ORBIT_FILE", path)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn child() {
    let Ok(work) = std::env::var("ORBIT_CHILD") else { return };
    let path = PathBuf::from(std::env::var_os("ORBIT_FILE").unwrap());
    match work.as_str() {
        "steps" => take_steps(&path),
        name => add_records(&path, name),
    }
}

/// The step that follows on `head` changes, all of them of this kind: an import of a few records with much in them, and every
/// fifth time an undo of the one before. The ids are made from the number, so that every process makes the same.
fn step(replica: &mut Replica) -> Option<TextBase> {
    let head = replica.state().head;
    if head % 5 == 4 {
        replica.undo();
        return None;
    }
    let first = u128::from(head) * 10 + 1;
    let ops = (first..first + 4).map(|id| {
        let text = id.to_string().repeat(6_000 / id.to_string().len());
        with_fields(insert(id, None, None, "a"), &[("w", &text)])
    });
    replica.edit_based("import", ops.collect(), head);
    Some(TextBase { path: "a.oil".into(), text: head.to_string(), idmap: vec![r(first)], seq: head })
}

/// An id that says which step it is of.
struct OfStep(Rc<Cell<u64>>);

impl IdSource for OfStep {
    fn next(&mut self) -> u128 {
        0x1_0000 + u128::from(self.0.get())
    }
}

/// Makes steps from a state on, and hands each to `each`.
fn steps(state: ReplicaState, mut each: impl FnMut(&mut Replica, Option<TextBase>) -> bool) -> ReplicaState {
    let number = Rc::new(Cell::new(state.head));
    let mut replica = Replica::from_parts(state, Box::new(OfStep(number.clone())));
    let mut go_on = true;
    while go_on {
        number.set(replica.state().head);
        let text = step(&mut replica);
        go_on = each(&mut replica, text);
    }
    replica.into_parts()
}

/// Makes one step after the other for ever, and says after each commit how many there are.
fn take_steps(path: &Path) {
    let mut store = Store::open(path).unwrap();
    steps(store.replica().unwrap(), |replica, text| {
        let delta = replica.take_dirty();
        store.commit(replica, &delta, text.as_ref(), &[]).unwrap();
        println!("step {}", replica.state().head);
        std::io::stdout().flush().unwrap();
        true
    });
}

const ROUNDS: u64 = 20;

/// Kills one process after the other, each at another time after its first commit.
fn killed_at_any_moment(file: u64) {
    let path = new_path("killed");
    drop(Store::create(&path, DOC).unwrap());
    let begun = Store::open(&path).unwrap().replica().unwrap();
    let mut journals = 0;
    let mut head = 0u64;
    for round in 0..ROUNDS {
        let mut child = spawn("steps", &path);
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map(Result::unwrap);
        assert!(lines.any(|line| line.contains("step ")), "it gets as far as one commit");
        std::thread::sleep(Duration::from_micros((round * 397 + file * 31) % 9_000));
        // SIGKILL
        child.kill().unwrap();
        child.wait().unwrap();
        let said = lines.filter_map(|line| line.strip_prefix("step ")?.parse::<u64>().ok()).last();
        journals += usize::from(std::fs::metadata(path.with_extension("orb-journal")).is_ok_and(|file| file.len() > 0));

        let state = reopened(&path);
        assert!(state.head > head, "round {round}");
        assert!(
            said.is_none_or(|said| (said..=said + 1).contains(&state.head)),
            "what it said it had written is there"
        );
        head = state.head;
        assert_eq!(table(&path, "PRAGMA integrity_check"), ["ok"]);
    }
    println!("{journals} of {ROUNDS} were killed in a commit; {head} steps");

    // The file is what the same steps make of an empty one, with nobody killed.
    let mut text = None;
    let expected = steps(begun, |replica, base| {
        text = base.or(text.take());
        replica.state().head < head
    });
    let state = reopened(&path);
    assert!(state == expected, "head {head}");
    assert_eq!(
        Store::open(&path).unwrap().text_base("a.oil").unwrap(),
        text,
        "the base of the last import, and no other"
    );

    // And from there it goes on.
    let mut hub = MemoryHub::new();
    let mut peers = [FilePeer::open("killed", path, Ids::from(0xffff_0000)), FilePeer::attached("other", 0xeeee_0000)];
    peers.iter_mut().for_each(|peer| peer.watched = false);
    peers[0].attach();
    quiesce(&mut hub, &mut peers);
    let log = assert_converged(&hub, &peers);
    assert_eq!(log.changes.len() as u64, head);
}

#[test]
fn case_15_a_process_is_killed_at_any_moment() {
    killed_at_any_moment(0);
}

#[test]
#[ignore = "the same for longer"]
fn case_15_many_processes_are_killed() {
    (1..=30).for_each(killed_at_any_moment);
}

const EDITS: usize = 40;

/// Edits the file in the way of 10.5: load, edit, commit, and all of it again when somebody else was faster.
fn add_records(path: &Path, name: &str) {
    let mut store = Store::open(path).unwrap();
    let mut again = 0;
    for _ in 0..EDITS {
        loop {
            let mut replica = Replica::from_parts(store.replica().unwrap(), Box::new(RandomIds));
            let id = RandomIds.next();
            replica.edit(name, vec![insert(id, None, None, ""), set(1, name, "1m")]);
            let delta = replica.take_dirty();
            match store.commit(&replica, &delta, None, &[]) {
                Ok(()) => break,
                Err(StoreError::Moved) => again += 1,
                Err(StoreError::Sqlite(e)) if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => again += 1,
                Err(e) => panic!("{e}"),
            }
        }
    }
    println!("{name}: {again} times again");
}

/// "Sequence numbers, the pending queue and the undo stack are assigned by one process at a time", with a window that looks on.
#[test]
fn three_processes_edit_one_file() {
    let mut peer = FilePeer::local("many", 0xa000);
    peer.edit(vec![insert(1, None, None, "a")]);
    let viewer = Store::open(&peer.path).unwrap();
    let mut children: Vec<Child> = ["one", "two", "three"].iter().map(|name| spawn(name, &peer.path)).collect();
    let (mut version, mut heads) = (viewer.data_version().unwrap(), vec![1]);
    let mut running = true;
    while running {
        running = children.iter_mut().any(|child| child.try_wait().unwrap().is_none());
        let now = viewer.data_version().unwrap();
        if now != version {
            // Every state that is seen is a whole one: `replica` checks it.
            version = now;
            let state = viewer.replica().unwrap();
            assert_eq!(state.undo.len() as u64, state.head);
            heads.push(state.head);
        }
    }
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    }
    assert!(heads.is_sorted() && heads.last() == Some(&(1 + 3 * EDITS as u64)), "{heads:?}");

    let state = reopened(&peer.path);
    for name in ["one", "two", "three"] {
        assert_eq!(state.log.iter().filter(|pulled| pulled.change.label == name).count(), EDITS);
    }
    // One history: each change follows on the one before it, whoever made it, and all are the file's own.
    let ids: Vec<ChangeId> = state.log.iter().map(|pulled| pulled.change.id).collect();
    assert!(state.log.iter().skip(1).zip(&ids).all(|(pulled, before)| pulled.change.prev == *before));
    assert_eq!(state.mine, ids.iter().copied().collect::<BTreeSet<_>>());
    assert_eq!(state.undo.iter().map(|entry| entry.change).collect::<Vec<_>>(), ids);
    assert_eq!(state.confirmed.children(None).len(), 1 + 3 * EDITS);
    assert_eq!(state.notices, [], "nobody has overwritten what they had not seen");
}
