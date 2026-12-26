//! What the store tests share: files to work on, and a peer whose every step goes through a real `.orb` file and is read
//! back from it by a second connection.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::lang::TextBase;
use orbit_core::sync::*;
use orbit_store::*;
use rusqlite::types::Value;
use rusqlite::Connection;

pub use crate::doc_support::*;
pub use crate::sync_support::Ids;
use crate::sync_support::{sorted, Kill};

/// A path for a file that does not exist yet. The name says which test left it, should one be looked at.
pub fn new_path(name: &str) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("store");
    std::fs::create_dir_all(&dir).unwrap();
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("{name}-{}-{count}.orb", std::process::id()));
    remove(&path);
    path
}

pub fn remove(path: &Path) {
    std::fs::remove_file(path).ok();
    std::fs::remove_file(path.with_extension("orb-journal")).ok();
}

/// The file as anybody with `sqlite3` sees it.
pub fn raw(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

/// All rows of a query, each value as `sqlite3` would print it, blobs in hexadecimal.
pub fn table(path: &Path, sql: &str) -> Vec<String> {
    let db = raw(path);
    let mut select = db.prepare(sql).unwrap();
    let count = select.column_count();
    let one = |value: Value| match value {
        Value::Null => "NULL".to_string(),
        Value::Integer(n) => n.to_string(),
        Value::Real(x) => x.to_string(),
        Value::Text(text) => text,
        Value::Blob(bytes) => bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
    };
    let rows =
        select.query_map([], |row| Ok((0..count).map(|at| one(row.get(at).unwrap())).collect::<Vec<_>>().join("|")));
    rows.unwrap().map(Result::unwrap).collect()
}

pub fn count(path: &Path, name: &str) -> u64 {
    table(path, &format!("SELECT count(*) FROM {name}"))[0].parse().unwrap()
}

/// What a process that starts now reads from the file.
pub fn reopened(path: &Path) -> ReplicaState {
    Store::open(path).unwrap().replica().unwrap()
}

/// A state with its ops as their own text gives them back: ops that no format can state come back as `Op::Undecodable`.
pub fn as_read(state: &ReplicaState) -> ReplicaState {
    let read = |ops: &mut Vec<Op>| *ops = decode_log_ops(OP_FORMAT, &encode_ops(ops)).unwrap();
    let mut state = state.clone();
    state.log.iter_mut().for_each(|pulled| read(&mut pulled.change.ops));
    state.pending.iter_mut().for_each(|pending| read(&mut pending.change.ops));
    state.refused.iter_mut().for_each(|refused| read(&mut refused.change.ops));
    state.undo.iter_mut().for_each(|entry| read(&mut entry.inverse));
    state
}

/// The file holds what the replica holds, all of it.
pub fn assert_stored(path: &Path, replica: &Replica) {
    let (file, memory) = (reopened(path), as_read(replica.state()));
    assert_eq!(hex(&state_digest(&file.confirmed)), hex(&state_digest(&memory.confirmed)), "state digest");
    assert_eq!(hex(&state_hash(&file.confirmed)), hex(&state_hash(&memory.confirmed)), "state hash");
    assert_eq!(file.hashes.last().map(hex), memory.hashes.last().map(hex), "log hash");
    assert!(file == memory, "file: {file:#?}\nmemory: {memory:#?}");
}

/// A user, their `.orb` file and the process that has it open.
pub struct FilePeer {
    pub user: String,
    pub path: PathBuf,
    pub store: Store,
    pub replica: Replica,
    pub ids: Ids,
    pub program: Program,
    /// Whether every commit is followed by reading the whole file back. The long random runs do that only now and then.
    pub watched: bool,
}

impl Drop for FilePeer {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            remove(&self.path);
        }
    }
}

impl FilePeer {
    /// A new file, not attached to anything. `first_id` is the id of the first change it makes.
    pub fn local(user: &str, first_id: u128) -> FilePeer {
        let path = new_path(user);
        drop(Store::create(&path, DOC).unwrap());
        FilePeer::open(user, path, Ids::from(first_id))
    }

    pub fn attached(user: &str, first_id: u128) -> FilePeer {
        let mut peer = FilePeer::local(user, first_id);
        peer.attach();
        peer
    }

    pub fn open(user: &str, path: PathBuf, ids: Ids) -> FilePeer {
        FilePeer::open_with(user, path, ids, Program::RUNNING)
    }

    /// The file opened by a program with an `apply` of its own.
    pub fn open_with(user: &str, path: PathBuf, ids: Ids, program: Program) -> FilePeer {
        let store = Store::open(&path).unwrap();
        let replica = Replica::with_program(store.replica().unwrap(), Box::new(ids.clone()), program);
        let mut peer = FilePeer { user: user.into(), path, store, replica, ids, program, watched: true };
        peer.commit();
        peer
    }

    /// The file is copied, and the copy opened by someone else.
    pub fn copy(&self, user: &str, first_id: u128) -> FilePeer {
        let path = new_path(user);
        std::fs::copy(&self.path, &path).unwrap();
        let mut copy = FilePeer::open_with(user, path, Ids::from(first_id), self.program);
        copy.watched = self.watched;
        copy
    }

    pub fn commit(&mut self) {
        self.commit_with(None, &[]);
    }

    /// One step, and what belongs to it. The file then holds what the replica does.
    pub fn commit_with(&mut self, text: Option<&TextBase>, blobs: &[Blob]) {
        let delta = self.replica.take_dirty();
        self.store.commit(&self.replica, &delta, text, blobs).unwrap();
        if self.watched {
            assert_stored(&self.path, &self.replica);
        }
    }

    /// The process ends, whatever it had not written is gone, and another one opens the file.
    pub fn restart(&mut self) {
        self.store = Store::open(&self.path).unwrap();
        let state = self.store.replica().unwrap();
        self.replica = Replica::with_program(state, Box::new(self.ids.clone()), self.program);
        self.commit();
    }

    /// The same by a program with another `apply`.
    pub fn restart_with(&mut self, program: Program) {
        self.program = program;
        self.restart();
    }

    pub fn confirmed(&self) -> String {
        outline(self.replica.confirmed())
    }

    pub fn optimistic(&self) -> String {
        outline(self.replica.optimistic())
    }

    /// The notices that are in the file, sorted.
    pub fn told(&self) -> BTreeSet<String> {
        sorted(&reopened(&self.path).notices)
    }

    pub fn log_hash(&self) -> [u8; 32] {
        *self.replica.state().hashes.last().unwrap()
    }

    pub fn edit(&mut self, ops: Vec<Op>) -> ChangeId {
        let id = self.replica.edit("edit", ops);
        self.commit();
        id
    }

    pub fn undo(&mut self) -> Option<UndoReport> {
        let report = self.replica.undo();
        self.commit();
        report
    }

    pub fn redo(&mut self) -> Option<UndoReport> {
        let report = self.replica.redo();
        self.commit();
        report
    }

    pub fn attach(&mut self) {
        self.replica.attach();
        self.commit();
    }

    /// One request and its answer, with the commits of 10.5. False: there is nothing to ask for.
    pub fn step(&mut self, hub: &mut MemoryHub) -> bool {
        self.step_until(hub, None)
    }

    /// `step` by a process that is killed on the way; the next one opens what is in the file.
    pub fn step_until(&mut self, hub: &mut MemoryHub, kill: Option<Kill>) -> bool {
        let Some(request) = self.replica.next_request() else { return false };
        if kill != Some(Kill::BeforeCommit) {
            self.commit();
        }
        if matches!(kill, Some(Kill::BeforeCommit | Kill::BeforeSend)) {
            self.restart();
            return true;
        }
        let response = match &request {
            Request::LocalLog { after, max_count } => {
                Response::Pulled(self.store.log(*after, (*max_count).min(7)).unwrap())
            }
            request => request.send(&mut hub.link(&self.user), DOC).expect("a request for the server"),
        };
        if kill == Some(Kill::BeforeHandle) {
            self.restart();
            return true;
        }
        let outcome = self.replica.handle(response);
        if kill == Some(Kill::AfterHandle) {
            self.restart();
            return true;
        }
        let blobs: Vec<Blob> = outcome.blobs.into_iter().map(|(_, bytes)| Blob::fetched(bytes)).collect();
        self.commit_with(None, &blobs);
        true
    }

    /// Hears where the server is, as from a subscription, and syncs until there is nothing to do.
    pub fn sync(&mut self, hub: &mut MemoryHub) {
        if let Some(log) = hub.log(DOC) {
            self.replica.handle(Response::Head(Head { seq: log.len() as u64, format: OP_FORMAT }));
        }
        for _ in 0..1000 {
            if !self.step(hub) {
                return;
            }
        }
        panic!("{} never comes to rest", self.user);
    }
}

/// Ends all trouble and syncs everybody until nobody has anything to do.
pub fn quiesce(hub: &mut MemoryHub, peers: &mut [FilePeer]) {
    hub.heal();
    for _ in 0..3 {
        peers.iter_mut().for_each(|peer| peer.sync(hub));
    }
}

/// 10.7, case 1, on what the files hold: "every replica's confirmed state hash and log hash equal the hub's fold; with nothing
/// pending, optimistic equals confirmed". SQLite finds nothing wrong with any of them.
pub fn assert_converged(hub: &MemoryHub, peers: &[FilePeer]) -> Log {
    let mut log = Log::new();
    let changes = hub.log(DOC).unwrap();
    for pulled in &changes {
        log.fold(pulled.change.clone());
    }
    for peer in peers {
        let (user, state) = (&peer.user, reopened(&peer.path));
        assert_stored(&peer.path, &peer.replica);
        assert_eq!(outline(&state.confirmed), outline(&log.doc), "{user}");
        assert_eq!(hex(&state_hash(&state.confirmed)), hex(&state_hash(&log.doc)), "{user}");
        assert_eq!(state.hashes, log.hashes, "{user}");
        assert_eq!(state.log, changes, "{user}: the log is the server's, with its record of who and when");
        assert!(state.pending.is_empty(), "{user}");
        let replica = Replica::from_parts(state, Box::new(Ids::from(1)));
        assert_eq!(replica.optimistic(), replica.confirmed(), "{user}");
        assert_eq!(replica.read_only(), None, "{user}");
        Store::open(&peer.path).unwrap().verify().unwrap_or_else(|e| panic!("{user}: {e}"));
        assert_eq!(table(&peer.path, "PRAGMA integrity_check"), ["ok"], "{user}");
        assert!(table(&peer.path, "PRAGMA foreign_key_check").is_empty(), "{user}");
    }
    log
}
