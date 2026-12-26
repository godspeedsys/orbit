//! 10.7, case 15, to its end: "on reopening: no change is lost, none is pushed with different content, a text base row exists
//! exactly when the change it produced does, and convergence holds".
//!
//! One afternoon of one user is played over and over: edits, text imports, undos, attaching, pushes, one of which is never
//! answered, and pulls of what somebody else has done. Each time one thing goes wrong at another place, until every place has
//! had its turn:
//!
//! - The process is killed before the n-th statement of all that its commits run, or between two commits. The file and its
//!   journal are put back as they were on the disk at that moment, and a new process opens them.
//! - The n-th row that is written cannot be, and the commit returns an error to a process that lives on.
//! - The n-th COMMIT fails.
//!
//! The user then repeats the step if it was lost, and goes on. In the end everything is as if nothing had happened.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use orbit_core::doc::encode::state_hash;
use orbit_core::doc::{Change, Document, Op};
use orbit_core::ids::{ChangeId, IdSource, RecordId, ReplicaId};
use orbit_core::lang::TextBase;
use orbit_core::sync::{MemoryHub, Replica, ReplicaState, Request, Response, TransportError};
use rusqlite::Connection;

use crate::kills::{held, journal, new_path, set, wall, DOC};
use crate::{Blob, Store, StoreError};

/// What goes wrong at the n-th place.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Trouble {
    Kill,
    WriteFails,
    CommitFails,
}

/// Ids that count up, and go on counting in the next process.
#[derive(Clone)]
struct Count(Rc<Cell<u128>>);

impl IdSource for Count {
    fn next(&mut self) -> u128 {
        self.0.replace(self.0.get() + 1)
    }
}

/// The disk before the statement at which the process is killed.
struct Disk {
    file: Vec<u8>,
    journal: Option<Vec<u8>>,
}

thread_local! {
    /// how many places are still to pass before the trouble
    static LEFT: Cell<usize> = const { Cell::new(0) };
    static WATCHED: RefCell<(PathBuf, Option<Disk>)> = const { RefCell::new((PathBuf::new(), None)) };
}

/// Passes a place. True: it is the one.
fn pass() -> bool {
    let left = LEFT.get();
    LEFT.set(left.saturating_sub(1));
    left == 1
}

fn watch(_statement: &str) {
    if pass() {
        WATCHED.with_borrow_mut(|(path, disk)| {
            let (file, journal) = (std::fs::read(&*path).unwrap(), std::fs::read(journal(path)).ok());
            *disk = Some(Disk { file, journal });
        });
    }
}

const TABLES: [&str; 13] = [
    "orb_meta",
    "doc_records",
    "doc_fields",
    "doc_blobs",
    "log_changes",
    "local_replica",
    "local_pending",
    "local_mine",
    "local_refused",
    "local_undo",
    "local_notices",
    "local_texts",
    "local_migrations",
];

/// The hook that fails the n-th write: before every row that this connection writes, a number is counted down, and at 0 the
/// write is an error. All of it is in the connection's own temporary database.
fn count_writes(db: &Connection) {
    let mut sql = "CREATE TEMP TABLE countdown (n INTEGER); INSERT INTO countdown VALUES (0);".to_string();
    for table in TABLES {
        for what in ["INSERT", "UPDATE", "DELETE"] {
            sql += &format!(
                "CREATE TEMP TRIGGER {table}_{what} BEFORE {what} ON main.{table} BEGIN
                   UPDATE countdown SET n = n - 1;
                   SELECT RAISE(FAIL, 'no room on the disk') FROM countdown WHERE n = 0;
                 END;"
            );
        }
    }
    db.execute_batch(&sql).unwrap();
}

struct Run {
    trouble: Trouble,
    path: PathBuf,
    store: Store,
    replica: Replica,
    ids: Count,
    hub: MemoryHub,
    /// how many places were passed before each commit so far
    starts: Vec<usize>,
    /// The commit that the trouble falls in. The others are not watched, and do not wait for the disk.
    troubled: Option<usize>,
    asset: Blob,
    /// every change in the order it was made, as far as it was written
    made: Vec<ChangeId>,
    /// every change that ever left, as it was
    pushed: BTreeMap<ChangeId, Change>,
    hit: bool,
}

fn open(path: &Path, ids: &Count, trouble: Trouble) -> (Store, Replica) {
    let store = Store::open(path).unwrap();
    match trouble {
        Trouble::Kill => {}
        Trouble::WriteFails => count_writes(&store.db),
        Trouble::CommitFails => store.db.commit_hook(Some(pass)),
    }
    let replica = Replica::from_parts(store.replica().unwrap(), Box::new(ids.clone()));
    (store, replica)
}

impl Run {
    fn new(trouble: Trouble, place: usize, troubled: Option<usize>) -> Run {
        let path = new_path("crash");
        drop(Store::create(&path, DOC).unwrap());
        LEFT.set(0);
        let ids = Count(Rc::new(Cell::new(0xa000)));
        let (store, replica) = open(&path, &ids, trouble);
        let asset = Blob::new("image/png", vec![7; 9_000]);
        LEFT.set(place);
        let hub = MemoryHub::new();
        let (made, pushed) = (Vec::new(), BTreeMap::new());
        let starts = Vec::new();
        Run { trouble, path, store, replica, ids, hub, starts, troubled, asset, made, pushed, hit: false }
    }

    /// A new process.
    fn reopen(&mut self) {
        (self.store, self.replica) = open(&self.path, &self.ids, self.trouble);
    }

    /// Writes a step. False: something went wrong, the file is as it was before the step, and so is the replica.
    fn commit(&mut self, text: Option<&TextBase>, blobs: &[Blob]) -> bool {
        let left = LEFT.get();
        let here = self.troubled == Some(self.starts.len());
        self.starts.push(left);
        // Where it matters everything is as it is for a user, but that pages are written to the file long before the
        // transaction ends.
        let settings = if here { "synchronous = FULL; PRAGMA cache_size = 1" } else { "synchronous = OFF" };
        self.store.db.execute_batch(&format!("PRAGMA {settings}")).unwrap();
        let before = here.then(|| held(&self.path, &self.asset));
        let delta = self.replica.take_dirty();
        match self.trouble {
            Trouble::Kill => {
                WATCHED.set((self.path.clone(), None));
                self.store.db.trace(Some(watch));
            }
            Trouble::WriteFails => {
                self.store.db.execute("UPDATE countdown SET n = ?1", [left as i64]).unwrap();
            }
            Trouble::CommitFails => {}
        }
        let result = self.store.commit(&self.replica, &delta, text, blobs);
        self.store.db.trace(None);
        if self.trouble == Trouble::WriteFails {
            let left: i64 = self.store.db.query_row("SELECT n FROM countdown", [], |row| row.get(0)).unwrap();
            // The transaction that failed has taken its counting back with it.
            LEFT.set(if result.is_err() { 0 } else { left.max(0) as usize });
        }

        if let (_, Some(disk)) = WATCHED.take() {
            result.unwrap();
            // The process is gone, and with it what it did after that moment. The first thing that is run is replaced, so
            // that the file is closed before it is written.
            let gone = new_path("gone");
            self.store = Store::create(&gone, DOC).unwrap();
            std::fs::write(&self.path, disk.file).unwrap();
            match disk.journal {
                Some(bytes) => std::fs::write(journal(&self.path), bytes).unwrap(),
                None => drop(std::fs::remove_file(journal(&self.path))),
            }
            self.hit = true;
            self.reopen();
            std::fs::remove_file(gone).unwrap();
            assert!(before == Some(held(&self.path, &self.asset)), "a killed commit has not happened");
            return false;
        }
        if let Err(e) = result {
            assert!(matches!(e, StoreError::Sqlite(_)), "{e:?}");
            self.hit = true;
            assert!(before == Some(held(&self.path, &self.asset)), "a failed commit has not happened");
            // The delta is spent, so the process has to load the file again before it can go on.
            let delta = self.replica.take_dirty();
            let next = self.store.commit(&self.replica, &delta, None, &[]);
            assert!(matches!(next, Err(StoreError::Refused(_))), "{next:?}");
            self.replica = Replica::from_parts(self.store.replica().unwrap(), Box::new(self.ids.clone()));
            return false;
        }

        if here {
            let after = held(&self.path, &self.asset);
            assert!(after.0 == *self.replica.state(), "a finished commit has happened, all of it");
        }
        if self.trouble == Trouble::Kill && pass() {
            // Killed before it does anything else.
            self.hit = true;
            self.reopen();
        }
        true
    }

    /// Something the user does. They do it again if it is not in the file.
    fn act(&mut self, text: Option<&TextBase>, blobs: &[Blob], act: impl Fn(&mut Replica) -> Option<ChangeId>) {
        loop {
            let made = act(&mut self.replica);
            if self.commit(text, blobs) {
                self.made.extend(made);
                return;
            }
        }
    }

    fn edit(&mut self, ops: Vec<Op>) {
        self.act(None, &[], |replica| Some(replica.edit("edit", ops.clone())));
    }

    fn import(&mut self, text: &str, base_seq: u64, ops: Vec<Op>) {
        let base = TextBase { path: "a.oil".into(), text: text.into(), idmap: vec![RecordId(1)], seq: base_seq };
        self.act(Some(&base), &[], |replica| Some(replica.edit_based("import", ops.clone(), base_seq)));
    }

    /// Requests and answers, each written, until there is nothing to ask for; or until a push has left, whose answer never
    /// comes.
    fn sync(&mut self, lose_a_push: bool) {
        self.replica.handle(Response::Head(self.head()));
        while let Some(request) = self.replica.next_request() {
            if !self.commit(None, &[]) {
                continue;
            }
            // Killed after the commit, before the request left: the next process asks for itself.
            let Some(request) = self.still_wanted(request) else { continue };
            if let Request::Push(changes) = &request {
                for change in changes {
                    let first = self.pushed.entry(change.id).or_insert_with(|| change.clone());
                    assert_eq!(first, change, "no change is pushed with different content");
                }
            }
            let response = request.send(&mut self.hub.link("me"), DOC).unwrap();
            if lose_a_push && matches!(request, Request::Push(_)) {
                self.replica.handle(Response::Failed(TransportError::Offline));
                return;
            }
            self.replica.handle(response);
            self.commit(None, &[]);
        }
    }

    fn head(&self) -> orbit_core::sync::Head {
        let seq = self.hub.log(DOC).map_or(0, |log| log.len() as u64);
        orbit_core::sync::Head { seq, format: orbit_core::doc::OP_FORMAT }
    }

    /// A replica that was just loaded has asked for nothing yet.
    fn still_wanted(&mut self, request: Request) -> Option<Request> {
        match self.replica.next_request() {
            None => Some(request),
            Some(_) => {
                // It has, now. Forget that: this process begins again.
                self.replica = Replica::from_parts(self.store.replica().unwrap(), Box::new(self.ids.clone()));
                None
            }
        }
    }
}

/// The names of a body in order, `-` before a deleted one, with the first letters of `w`.
fn outline(doc: &Document) -> String {
    let one = |id: &RecordId| {
        let record = &doc.records[id];
        let w =
            record.fields.get("w").and_then(|field| Some(field.value.as_ref()?.0.chars().take(2).collect::<String>()));
        let name = record.name.as_deref().unwrap_or("?");
        format!("{}{name}={}", if record.deleted { "-" } else { "" }, w.unwrap_or_default())
    };
    doc.children(None).iter().map(one).collect::<Vec<_>>().join(" ")
}

/// The afternoon with trouble at one place, which is in the commit `troubled`. The answer is how many places had been passed
/// before each commit.
fn afternoon(trouble: Trouble, place: usize, troubled: Option<usize>) -> Vec<usize> {
    let mut run = Run::new(trouble, place, troubled);
    // Somebody else has been at work on the same document: a wall `w1` of theirs, and one of their own.
    let mut other = Replica::new(DOC, ReplicaId(9), Box::new(Count(Rc::new(Cell::new(0xb000)))));
    other.attach();
    let long = |digit: &str| digit.repeat(2_500);
    other.edit("theirs", vec![wall(31, &long("3")), wall(32, "3m")]);
    while other.sync_step(&mut run.hub.link("other")).more {}

    // Alone.
    run.edit((1..=4).map(|id| wall(id, &long("1"))).collect());
    let asset = run.asset.clone();
    let name = format!("asset(\"sha256:{}\")", orbit_core::doc::hex(&asset.hash.0));
    run.act(None, std::slice::from_ref(&asset), |replica| Some(replica.edit("paint", vec![set(4, &name)])));
    run.import("one", 1, vec![wall(5, "5m"), Op::Delete { id: RecordId(2) }]);
    run.edit(vec![set(1, "6m")]);
    run.act(None, &[], |replica| replica.undo().unwrap().change);
    // Together.
    run.act(None, &[], |replica| {
        replica.attach();
        None
    });
    run.sync(false);
    other.edit("theirs", vec![set(1, "7m"), set(31, "7m")]);
    while other.sync_step(&mut run.hub.link("other")).more {}
    // An edit that they have not seen, a push nobody answers, and an undo of what may be on the server.
    run.edit(vec![set(1, "8m"), set(3, "8m")]);
    run.sync(true);
    run.act(None, &[], |replica| {
        let report = replica.undo().unwrap();
        assert!(report.held, "it was marked as sent before it left");
        report.change
    });
    run.sync(false);
    // The text of the first import comes back with an edit of its own.
    run.import("two", 1, vec![set(5, "9m")]);
    run.edit(vec![wall(6, "9m")]);
    run.act(None, &[], |replica| {
        assert_eq!(replica.undo().unwrap().change, None, "never sent, so it is taken back");
        None
    });
    let dropped = run.made.pop().unwrap();
    run.sync(false);

    let what = format!("{trouble:?} at {place}");
    let log = run.hub.log(DOC).unwrap();
    let mine: Vec<ChangeId> = log.iter().map(|pulled| pulled.change.id).filter(|id| id.0 < 0xb000).collect();
    assert_eq!(mine, run.made, "{what}: every change once, in the order they were made");
    assert_eq!(run.made.len(), 9 - 1, "{what}");
    assert!(!mine.contains(&dropped), "{what}");
    let mut new = Replica::new(DOC, ReplicaId(8), Box::new(Count(Rc::new(Cell::new(0xc000)))));
    new.attach();
    while new.sync_step(&mut run.hub).more {}
    let (state, text, blob): (ReplicaState, _, _) = held(&run.path, &run.asset);
    assert_eq!(state_hash(&state.confirmed), state_hash(new.confirmed()), "{what}");
    assert_eq!(state.hashes, new.state().hashes, "{what}");
    assert!(state.pending.is_empty() && state.refused.is_empty(), "{what}");
    // Their `7m` was sequenced before my `8m`, which I took back.
    assert_eq!(outline(&state.confirmed), "w5=9m w4=as w3=11 -w2=11 w1=7m w32=3m w31=7m", "{what}");
    assert_eq!(text.unwrap().text, "two", "{what}");
    assert_eq!(blob, Some(run.asset.clone()), "{what}");
    assert_eq!(run.hit, troubled.is_some(), "{what}");
    drop(run.store);
    std::fs::remove_file(&run.path).unwrap();
    run.starts.push(LEFT.get());
    run.starts.into_iter().map(|left| place - left).collect()
}

/// Every place there is. The answer is how many.
fn everywhere(trouble: Trouble) -> usize {
    const THREADS: usize = 2;
    let starts = &afternoon(trouble, usize::MAX >> 1, None);
    let places = *starts.last().unwrap();
    println!("{trouble:?}: {places} places in {starts:?}");
    let from = |first: usize| {
        for place in (first..=places).step_by(THREADS) {
            let commit = starts.iter().rposition(|start| *start < place).unwrap();
            afternoon(trouble, place, Some(commit));
        }
    };
    std::thread::scope(|scope| (1..=THREADS).for_each(|first| drop(scope.spawn(move || from(first)))));
    places
}

/// `Store::create` is killed while pages of the new file are on the disk already. The path is as good as new.
#[test]
fn case_15_killed_while_the_file_is_made() {
    let path = new_path("half-made");
    let mut db = Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA cache_size = 1; BEGIN IMMEDIATE").unwrap();
    db.execute_batch(crate::schema::SCHEMA).unwrap();
    WATCHED.set((path.clone(), None));
    LEFT.set(1);
    db.trace(Some(watch));
    db.execute_batch("COMMIT").unwrap();
    db.close().unwrap();
    let disk = WATCHED.take().1.unwrap();
    assert!(!disk.file.is_empty() && disk.journal.as_ref().is_some_and(|journal| !journal.is_empty()));
    let kill = || {
        std::fs::write(&path, &disk.file).unwrap();
        std::fs::write(journal(&path), disk.journal.as_ref().unwrap()).unwrap();
    };
    kill();
    assert!(matches!(Store::open(&path), Err(StoreError::NotOrb(_))));
    for opened_before in [true, false] {
        if !opened_before {
            kill();
        }
        let store = Store::create(&path, DOC).unwrap();
        assert_eq!(store.replica().unwrap().head, 0);
        drop(store);
        std::fs::remove_file(&path).unwrap();
    }
}

#[test]
fn case_15_killed_before_every_statement() {
    let places = everywhere(Trouble::Kill);
    assert!(places > 200, "{places}");
}

#[test]
fn case_15_every_write_fails_once() {
    let places = everywhere(Trouble::WriteFails);
    assert!(places > 80, "{places}");
}

#[test]
fn case_15_every_commit_fails_once() {
    let places = everywhere(Trouble::CommitFails);
    assert!(places > 15, "{places}");
}
