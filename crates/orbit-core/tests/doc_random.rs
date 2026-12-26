//! "The same op sequences with their expected state hashes are kept as JSON vectors, the conformance suite for any future
//! second implementation" (10.7): logs of random changes, malformed ones, stale ones and undos among them.

mod doc_support;

use std::collections::BTreeSet;

use doc_support::*;
use orbit_core::doc::encode::encode_ops;
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;

/// A generator that this file owns, so that no release of a library makes other vectors. The numbers are xorshift64's.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn pick<T: Clone>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize].clone()
    }

    /// One of the ids that most logs use, and that they use again and again.
    fn id(&mut self) -> u128 {
        1 + u128::from(self.below(9))
    }

    fn maybe_id(&mut self) -> Option<u128> {
        (self.below(3) > 0).then(|| self.id())
    }

    fn name(&mut self) -> Option<Sym> {
        let long = "n".repeat(64);
        let name = self.pick(&["", "a", "a", "a", "a_2", "b", "b", "two words", long.as_str()]);
        (!name.is_empty()).then(|| name.into())
    }

    fn kind(&mut self) -> RecordKind {
        let wall = || KindRef::Builtin("wall".into());
        match self.below(16) {
            0..=5 => RecordKind::Block(wall()),
            6..=8 => RecordKind::Group,
            9 => RecordKind::Let,
            10 => RecordKind::For,
            11 => RecordKind::If,
            12 => RecordKind::Else,
            13 => RecordKind::Define,
            14 => RecordKind::Block(KindRef::Defined(r(self.id()))),
            _ => RecordKind::Defaults(wall()),
        }
    }

    fn write(&mut self) -> Op {
        let id = r(self.id());
        match self.below(12) {
            0..=3 => {
                let field = self.pick(&["w", "w", "h", "@00000000000000000000000002", "not a key"]).into();
                let value = (self.below(5) > 0).then(|| src(&format!("{}m", self.below(9))));
                Op::SetField { id, field, value }
            }
            4..=5 => Op::SetName { id, name: self.name() },
            6 => Op::SetNote { id, note: self.pick(&[None, Some("é \"\n".to_string())]) },
            7..=8 => Op::Move { id, parent: self.maybe_id().map(r), after: self.maybe_id().map(r) },
            9..=10 => Op::Delete { id },
            _ => Op::Restore { id },
        }
    }

    fn op(&mut self, made: u64) -> Op {
        match self.below(20) {
            0..=6 => {
                let id = r(self.id());
                let (parent, after) = (self.maybe_id().map(r), self.maybe_id().map(r));
                let fields = (0..self.below(3)).map(|at| (["w", "h"][at as usize].into(), src("1m"))).collect();
                Op::Insert { id, parent, after, kind: self.kind(), name: self.name(), fields, note: None }
            }
            7..=8 => {
                let mut change = || c(u128::from(self.below(made + 1)));
                let (expect, stamp) = (change(), change());
                guard(expect, self.write(), stamp)
            }
            _ => self.write(),
        }
    }
}

/// Twelve changes. The first gives most ids a record.
fn log(seed: u64) -> Log {
    let mut numbers = Numbers(seed);
    let mut log = Log::new();
    let mut first = Vec::new();
    for id in 1..=6 {
        let parent = (id > 1 && numbers.below(2) > 0).then(|| 1 + u128::from(numbers.below(id as u64 - 1)));
        let kind = if id <= 3 { RecordKind::Group } else { numbers.kind() };
        first.push(Op::Insert {
            id: r(id),
            parent: parent.map(r),
            after: None,
            kind,
            name: numbers.name(),
            fields: Default::default(),
            note: None,
        });
    }
    log.commit(first);
    while log.head() < 12 {
        let head = log.head();
        let id = c(u128::from(head) + 1);
        // Most authors have seen everything, some not.
        let base = if numbers.below(3) == 0 { numbers.below(head + 1) } else { head };
        let ops = match numbers.below(12) {
            // The undo of a late change, or the redo of one, whatever has happened since.
            0..=2 => log.folded[(head - 1 - numbers.below(head.min(3))) as usize].applied.inverse.clone(),
            3 if numbers.below(3) == 0 => vec![del(1), guard(id, insert(9, None, None, "a"), id)],
            _ => (0..3 + numbers.below(4)).map(|_| numbers.op(head)).collect(),
        };
        let mut change = log.change(id, base, ops);
        if numbers.below(24) == 0 {
            change.base_hash[0] ^= 1;
        }
        log.fold(change);
    }
    log
}

fn logs() -> Vec<(String, Log)> {
    (1..=30).map(|n| (format!("random_{n:02}"), log(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(n)))).collect()
}

#[test]
fn random_vectors() {
    let spec = "10.7: arbitrary op sequences, including malformed ones";
    check_vectors("random.json", logs().iter().map(|(name, log)| vector(name, spec, log)).collect());
}

/// They are worth keeping: each row of the table of 10.2 that records something is met, and most changes do something.
#[test]
fn the_random_logs_meet_every_adjustment() {
    let mut met = BTreeSet::new();
    let (mut changes, mut idle) = (0, 0);
    for (_, log) in logs() {
        for (change, tracked) in log.changes.iter().zip(&log.folded) {
            changes += 1;
            idle += usize::from(encode_ops(&tracked.applied.inverse) == b"[]");
            assert!(tracked.applied.adjusted.iter().all(|(op, _)| *op < change.ops.len().max(1)));
            met.extend(
                tracked
                    .applied
                    .adjusted
                    .iter()
                    .map(|(_, how)| format!("{how:?}").split('(').next().unwrap().to_string()),
            );
        }
    }
    assert_eq!(met.len(), 13, "{met:?}");
    assert!(idle * 5 < changes, "{idle} of {changes} changes do nothing");
}
