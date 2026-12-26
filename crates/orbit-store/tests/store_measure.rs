//! How large a file gets and how long a commit takes, for a document of 10,000 records and a log of 10,000 changes. Run it by
//! hand, optimised:
//!
//! `cargo test --release -p orbit-store --test store_measure -- --ignored --nocapture`

#[path = "../../orbit-core/tests/doc_support/mod.rs"]
mod doc_support;
mod store_support;
#[path = "../../orbit-core/tests/sync_support/mod.rs"]
mod sync_support;

use std::path::Path;
use std::time::{Duration, Instant};

use orbit_core::doc::*;
use orbit_core::sync::*;
use orbit_store::{Blob, Store};
use store_support::*;

const COUNT: u128 = 10_000;
const PER_GROUP: u128 = 100;

/// A wall as one is written, in one of a hundred groups.
fn block(n: u128) -> Op {
    let parent = Some(1_000_000 + n / PER_GROUP);
    let after = (!n.is_multiple_of(PER_GROUP)).then_some(n - 1);
    let from = format!("({}cm, {}cm)", 13 * n, 7 * n);
    let to = format!("(@{:032x}.end.x, {}cm)", n / 2 + 1, 7 * n);
    let fields = [("from", from.as_str()), ("to", &to), ("height", "2.7m"), ("thickness", "11.5cm")];
    with_fields(insert(n, parent, after, &format!("wall_{n}")), &fields)
}

fn groups() -> Vec<Op> {
    (0..=COUNT / PER_GROUP).map(|n| group(1_000_000 + n, None, None, &format!("room_{n}"))).collect()
}

/// The middle one, the slowest twentieth and the slowest of some times.
fn spread(mut times: Vec<Duration>) -> String {
    times.sort();
    let at = |part: usize| times[(times.len() - 1) * part / 100].as_secs_f64() * 1e3;
    format!("{:.2} ms (95 of 100 below {:.2}, at most {:.2})", at(50), at(95), at(100))
}

fn mib(path: &Path) -> f64 {
    std::fs::metadata(path).unwrap().len() as f64 / (1 << 20) as f64
}

struct Timed {
    /// making the edit, and what is to be written
    edit: Vec<Duration>,
    commit: Vec<Duration>,
}

/// Does something `times` times, each with its commit.
fn time(peer: &mut FilePeer, times: u128, mut act: impl FnMut(&mut Replica, u128)) -> Timed {
    let mut timed = Timed { edit: Vec::new(), commit: Vec::new() };
    for n in 0..times {
        let start = Instant::now();
        act(&mut peer.replica, n);
        let delta = peer.replica.take_dirty();
        timed.edit.push(start.elapsed());
        let start = Instant::now();
        peer.store.commit(&peer.replica, &delta, None, &[]).unwrap();
        timed.commit.push(start.elapsed());
    }
    timed
}

fn report(what: &str, timed: Timed) {
    println!("  {what}: commit {}; edit {}", spread(timed.commit), spread(timed.edit));
}

fn measure(what: &str, mut peer: FilePeer) {
    let state = peer.replica.state();
    println!("{what}: {} records, {} changes, {:.1} MiB", state.confirmed.records.len(), state.head, mib(&peer.path));
    for name in ["log_changes", "doc_records", "doc_fields", "local_undo", "local_mine", "local_pending"] {
        let sql = format!("SELECT sum(pgsize) FROM dbstat WHERE name = '{name}'");
        if let Ok(Some(bytes)) = raw(&peer.path).query_row(&sql, [], |row| row.get::<_, Option<i64>>(0)) {
            println!("  {name}: {:.1} MiB", bytes as f64 / (1 << 20) as f64);
        }
    }
    let set_one = |replica: &mut Replica, n: u128| {
        replica.edit("edit", vec![set(n * 37 % COUNT + 1, "height", &format!("{n}cm"))]);
    };
    report("one field", time(&mut peer, 200, set_one));
    report(
        "a block first in a body of 100",
        time(&mut peer, 50, |replica, n| {
            replica.edit("edit", vec![insert(2_000_000 + n, Some(1_000_050), None, "new")]);
        }),
    );
    report("undo", time(&mut peer, 50, |replica, _| drop(replica.undo())));

    // From here on every commit looks for the assets that the fields name.
    let large = Blob::new("image/png", vec![7; MAX_BLOB_BYTES]);
    let name = format!("asset(\"sha256:{}\")", hex(&large.hash.0));
    peer.replica.edit("paint", vec![set(1, "texture", &name)]);
    let delta = peer.replica.take_dirty();
    peer.store.commit(&peer.replica, &delta, None, std::slice::from_ref(&large)).unwrap();
    report("one field, with an asset of 20 MiB in the file", time(&mut peer, 100, set_one));
    let start = Instant::now();
    peer.store.verify().unwrap();
    println!("  verifying: {:.0} ms", start.elapsed().as_secs_f64() * 1e3);

    let start = Instant::now();
    let state = Store::open(&peer.path).unwrap().replica().unwrap();
    let read = start.elapsed();
    drop(Replica::from_parts(state, Box::new(Ids::from(1))));
    println!(
        "  opening: {:.0} ms to read, {:.0} ms with the replica",
        read.as_secs_f64() * 1e3,
        start.elapsed().as_secs_f64() * 1e3
    );

    let mut hub = MemoryHub::new();
    report("attaching", time(&mut peer, 1, |replica, _| replica.attach()));
    println!("  the file is then {:.1} MiB", mib(&peer.path));
    let sync = |peer: &mut FilePeer, hub: &mut MemoryHub| {
        let (start, mut longest) = (Instant::now(), Duration::ZERO);
        while let Some(request) = peer.replica.next_request() {
            let response = request.send(&mut hub.link(&peer.user), DOC).unwrap();
            for step in [None, Some(response)] {
                if let Some(response) = step {
                    peer.replica.handle(response);
                }
                let delta = peer.replica.take_dirty();
                let start = Instant::now();
                peer.store.commit(&peer.replica, &delta, None, &[]).unwrap();
                longest = longest.max(start.elapsed());
            }
        }
        (start.elapsed(), longest)
    };
    let (all, longest) = sync(&mut peer, &mut hub);
    println!(
        "  pushing all of it: {:.1} s, the longest commit {:.0} ms",
        all.as_secs_f64(),
        longest.as_secs_f64() * 1e3
    );
    report("one field, attached", time(&mut peer, 100, set_one));
    let mut new = FilePeer::attached("new", 0xff_0000_0000);
    new.watched = false;
    let (all, longest) = sync(&mut new, &mut hub);
    println!(
        "  a new file pulls {} changes: {:.1} s, the longest commit {:.0} ms, {:.1} MiB",
        new.replica.state().head,
        all.as_secs_f64(),
        longest.as_secs_f64() * 1e3,
        mib(&new.path)
    );
    assert_stored(&new.path, &new.replica);
}

#[test]
#[ignore = "a measurement"]
fn ten_thousand_records_and_changes() {
    let mut peer = FilePeer::local("one-by-one", 0x1000_0000);
    time(&mut peer, 1, |replica, _| {
        replica.edit("rooms", groups());
    });
    let mut timed = time(&mut peer, COUNT, |replica, n| {
        replica.edit("wall", vec![block(n + 1)]);
    });
    println!("drawing block by block, the first and the last thousand");
    let last = Timed { edit: timed.edit.split_off(9_000), commit: timed.commit.split_off(9_000) };
    timed.edit.truncate(1_000);
    timed.commit.truncate(1_000);
    report("first", timed);
    report("last", last);
    measure("block by block", peer);

    let mut peer = FilePeer::local("imported", 0x1000_0000);
    time(&mut peer, 1, |replica, _| {
        replica.edit("import", groups().into_iter().chain((1..=COUNT).map(block)).collect());
    });
    let state = peer.replica.state();
    println!("an import: {} changes, {:.1} MiB", state.head, mib(&peer.path));
    time(&mut peer, COUNT, |replica, n| {
        replica.edit("edit", vec![set(n * 37 % COUNT + 1, "height", &format!("{n}mm"))]);
    });
    measure("an import and 10,000 edits", peer);
}
