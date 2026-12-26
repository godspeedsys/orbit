//! 10.7, case 15: "the process is killed between every pair of store writes during an edit, a push, a pull and a text import".
//!
//! SQLite tells of every statement before it runs. At each one the file and its journal are copied as they are on the disk at
//! that moment, which is what a killed process leaves, and the copies are opened. The page cache is made so small that pages
//! are written to the file long before the transaction ends. What happens after such a kill is in `crash.rs`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use orbit_core::doc::{Op, RecordKind, OP_FORMAT};
use orbit_core::expr::{ExprSrc, KindRef};
use orbit_core::ids::{DocId, RecordId};
use orbit_core::lang::TextBase;
use orbit_core::sync::{Head, MemoryHub, Replica, ReplicaState, Response};

use crate::{Blob, RandomIds, Store};

pub const DOC: DocId = DocId(0xd0c);

pub fn new_path(name: &str) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/store");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}-{}-{}.orb", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    std::fs::remove_file(&path).ok();
    path
}

pub fn wall(id: u128, text: &str) -> Op {
    Op::Insert {
        id: RecordId(id),
        parent: None,
        after: None,
        kind: RecordKind::Block(KindRef::Builtin("wall".into())),
        name: Some(format!("w{id}").as_str().into()),
        fields: BTreeMap::from([("w".into(), ExprSrc(text.into()))]),
        note: None,
    }
}

pub fn set(id: u128, text: &str) -> Op {
    Op::SetField { id: RecordId(id), field: "w".into(), value: Some(ExprSrc(text.into())) }
}

/// Loads the replica of a file, makes one change and commits it.
pub fn edited(store: &mut Store) -> Replica {
    let mut replica = Replica::from_parts(store.replica().unwrap(), Box::new(RandomIds));
    let id = replica.state().head + 1;
    replica.edit("edit", vec![wall(id.into(), "1m")]);
    let delta = replica.take_dirty();
    store.commit(&replica, &delta, None, &[]).unwrap();
    replica
}

/// What the disk held before one statement.
struct Moment {
    statement: String,
    file: Vec<u8>,
    journal: Option<Vec<u8>>,
}

thread_local! {
    static WATCHED: RefCell<(PathBuf, Vec<Moment>)> = RefCell::default();
}

pub fn journal(path: &Path) -> PathBuf {
    path.with_extension("orb-journal")
}

fn watch(statement: &str) {
    WATCHED.with_borrow_mut(|(path, moments)| {
        let (file, journal) = (std::fs::read(&*path).unwrap(), std::fs::read(journal(path)).ok());
        moments.push(Moment { statement: statement.chars().take(60).collect(), file, journal });
    });
}

/// What is in a file: the replica, a text base and whether an asset is there.
pub type Held = (ReplicaState, Option<TextBase>, Option<Blob>);

pub fn held(path: &Path, asset: &Blob) -> Held {
    let store = Store::open(path).unwrap();
    (store.replica().unwrap(), store.text_base("a.oil").unwrap(), store.blob(asset.hash).unwrap())
}

/// Commits what `replica` has done and kills it at every statement. A killed commit has not happened: the file holds all of
/// what it held before, and a finished one all of the new. The answer is how many statements wrote something.
fn kill_everywhere(
    what: &str,
    path: &Path,
    store: &mut Store,
    replica: &mut Replica,
    text: Option<&TextBase>,
    asset: &Blob,
    give: bool,
) -> usize {
    let before = held(path, asset);
    let on_disk = std::fs::read(path).unwrap();
    let blobs = if give { std::slice::from_ref(asset) } else { &[] };
    store.db.execute_batch("PRAGMA cache_size = 1").unwrap();
    WATCHED.set((path.into(), Vec::new()));
    store.db.trace(Some(watch));
    let delta = replica.take_dirty();
    store.commit(replica, &delta, text, blobs).unwrap();
    store.db.trace(None);
    let (_, moments) = WATCHED.take();

    assert!(moments[0].statement.starts_with("BEGIN IMMEDIATE"), "{what}: {}", moments[0].statement);
    assert_eq!(moments.last().unwrap().statement, "COMMIT", "{what}");
    let writes =
        |moment: &&Moment| ["INSERT", "UPDATE", "DELETE"].iter().any(|word| moment.statement.starts_with(word));
    let writes = moments.iter().filter(writes).count();
    let copy = new_path("killed");
    let mut torn = 0;
    for moment in &moments {
        std::fs::write(&copy, &moment.file).unwrap();
        match &moment.journal {
            Some(bytes) => std::fs::write(journal(&copy), bytes).unwrap(),
            None => drop(std::fs::remove_file(journal(&copy))),
        }
        torn += usize::from(moment.file != on_disk);
        assert!(held(&copy, asset) == before, "{what}, killed before {}", moment.statement);
    }
    std::fs::remove_file(&copy).unwrap();
    std::fs::remove_file(journal(&copy)).ok();
    if give {
        assert!(torn > 0, "{what}: no page was written before the end, so this shows little");
    }

    let after = held(path, asset);
    assert!(after.0 == *replica.state(), "{what}");
    if let Some(text) = text {
        assert_eq!(after.1.as_ref(), Some(text), "{what}");
    }
    assert!(!give || after.2.as_ref() == Some(asset), "{what}");
    writes
}

#[test]
fn case_15_a_kill_between_any_two_writes() {
    let path = new_path("kills");
    let mut store = Store::create(&path, DOC).unwrap();
    let mut replica = Replica::from_parts(store.replica().unwrap(), Box::new(RandomIds));
    let asset = Blob::new("image/png", vec![7; 30_000]);
    let base = |text: &str, seq| TextBase { path: "a.oil".into(), text: text.into(), idmap: vec![RecordId(1)], seq };
    let long = "1".repeat(3_000);

    // An edit, with an asset it names.
    let name = format!("asset(\"sha256:{}\")", orbit_core::doc::hex(&asset.hash.0));
    replica.edit("edit", (1..=20).map(|id| wall(id, &long)).chain([set(3, &name)]).collect());
    let writes = kill_everywhere("an edit", &path, &mut store, &mut replica, None, &asset, true);
    assert!(writes > 0);
    // A text import: "a text base row exists exactly when the change it produced does".
    replica.edit("import", vec![wall(21, "2m"), Op::Delete { id: RecordId(4) }]);
    let writes = kill_everywhere("an import", &path, &mut store, &mut replica, Some(&base("one", 1)), &asset, false);
    assert!(writes > 0);
    replica.edit("import", vec![set(21, "3m")]);
    let writes =
        kill_everywhere("another import", &path, &mut store, &mut replica, Some(&base("two", 2)), &asset, false);
    assert!(writes > 0);
    replica.undo();
    let writes = kill_everywhere("an undo", &path, &mut store, &mut replica, None, &asset, false);
    assert!(writes > 0);
    replica.attach();
    let writes = kill_everywhere("attaching", &path, &mut store, &mut replica, None, &asset, false);
    assert!(writes > 0);

    // Syncing, with somebody else at work.
    let mut hub = MemoryHub::new();
    let mut other = Replica::new(DOC, orbit_core::ids::ReplicaId(9), Box::new(RandomIds));
    other.attach();
    other.edit("theirs", (31..=50).map(|id| wall(id, &long)).chain([wall(1, "0m")]).collect());
    while other.sync_step(&mut hub.link("other")).more {}
    let (mut pushed, mut pulled) = (Vec::new(), Vec::new());
    for step in 0.. {
        if step == 3 {
            replica.edit("mine", vec![Op::Undecodable("x".into())]);
            replica.edit("mine", vec![set(2, "4m")]);
            kill_everywhere("a refused edit and another", &path, &mut store, &mut replica, None, &asset, false);
        }
        let Some(request) = replica.next_request() else { break };
        let kind = format!("{request:?}").split(['(', ' ']).next().unwrap().to_string();
        if kind == "Push" {
            let writes =
                kill_everywhere("a push, before it leaves", &path, &mut store, &mut replica, None, &asset, false);
            pushed.push(writes);
        }
        let response = request.send(&mut hub.link("me"), DOC).unwrap();
        replica.handle(response);
        if kind == "Pull" {
            let writes = kill_everywhere("a pull", &path, &mut store, &mut replica, None, &asset, false);
            pulled.push(writes);
        }
    }
    // What was attached counts as sent already; the later edit is marked now.
    assert_eq!(pushed, [0, 1]);
    assert!(pulled.iter().all(|writes| *writes > 0) && !pulled.is_empty(), "{pulled:?}");
    let head = Head { seq: hub.log(DOC).unwrap().len() as u64, format: OP_FORMAT };
    replica.handle(Response::Head(head));
    assert!(replica.next_request().is_none() && replica.state().pending.is_empty());
    assert_eq!(replica.state().head, head.seq);

    // Another program folds the whole log again.
    let mut state = replica.into_parts();
    state.folded_rev = 0;
    let mut replica = Replica::from_parts(state, Box::new(RandomIds));
    let writes = kill_everywhere("a re-fold", &path, &mut store, &mut replica, None, &asset, false);
    assert!(writes > 0);
    std::fs::remove_file(&path).unwrap();
}
