//! Work package: foundation (day-0 track "Documents", 15.2). Implements the operations of 10.2: `Op`, `Change`,
//! `Adjustment`, `Applied`. What each op does is in `apply.rs`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::doc::RecordKind;
use crate::expr::ExprSrc;
use crate::ids::{ChangeId, RecordId, ReplicaId, Sym};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    Insert {
        id: RecordId,
        parent: Option<RecordId>,
        after: Option<RecordId>,
        kind: RecordKind,
        name: Option<Sym>,
        fields: BTreeMap<Sym, ExprSrc>,
        note: Option<String>,
    },
    /// None: back to the default
    SetField {
        id: RecordId,
        field: Sym,
        value: Option<ExprSrc>,
    },
    SetName {
        id: RecordId,
        name: Option<Sym>,
    },
    SetNote {
        id: RecordId,
        note: Option<String>,
    },
    Move {
        id: RecordId,
        parent: Option<RecordId>,
        after: Option<RecordId>,
    },
    Delete {
        id: RecordId,
    },
    Restore {
        id: RecordId,
    },
    /// Apply `op` only if the slot it overwrites was last written by `expect`; then record `stamp`,
    /// not this change, as the slot's writer. `op` is a SetField, SetName, SetNote, Move, Delete or Restore.
    Guarded {
        expect: ChangeId,
        op: Box<Op>,
        stamp: ChangeId,
    },
    /// Not an operation: the text of a whole `ops` list that does not decode in its stated format, kept so that every
    /// replica folds the change as the same no-op (`Adjustment::Undecodable`) and hashes the same bytes. It is only
    /// ever the single op of a change, and is never read back as one: `Op` does not deserialise to it.
    #[serde(skip_deserializing)]
    Undecodable(String),
}

/// The op format this program writes in `Change.format`: "there is one format, 1". Section 10.5.
pub const OP_FORMAT: u16 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub id: ChangeId,
    pub replica: ReplicaId,
    /// the previous change made in the same file, confirmed or not; nil for the first
    pub prev: ChangeId,
    /// the confirmed sequence number its author had seen
    pub base_seq: u64,
    /// the author's log hash at base_seq (below)
    #[serde(with = "hash_text")]
    pub base_hash: [u8; 32],
    pub format: u16,
    /// the revision of the `apply` implementation that made it: read only when log hashes disagree, to say which
    /// side should update (10.6)
    pub apply_rev: u16,
    pub label: String,
    pub ops: Vec<Op>,
}

/// A hash in the canonical encoding: 64 lowercase hexadecimal digits, as ids are 32.
mod hash_text {
    use serde::{de, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(hash: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::doc::hex(hash))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let text = String::deserialize(d)?;
        crate::doc::unhex(&text).ok_or_else(|| de::Error::custom("a hash is 64 lowercase hexadecimal digits"))
    }
}

/// What an op did beside its plain effect, or why it did nothing. The number beside it in `Applied.adjusted` is the op's
/// index in the change; `Undecodable` and `BaseMismatch` speak of the whole change and carry 0. When one op has several,
/// they stand in this order: `BadName` (the name, then each dropped field in key order), `UnderDeleted`, `AnchorMissing`,
/// `OnTombstone`, `Replaced`, `Renamed` (in document order). An op that does nothing has exactly one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Adjustment {
    NoSuchRecord,
    Exists,
    BadParent,
    BadName,
    Cycle,
    AnchorMissing,
    Renamed(RecordId, Sym),
    OnTombstone,
    UnderDeleted,
    GuardFailed,
    Undecodable,
    /// the op overwrote something written by that other change: the slot's writer or, when an undo has handed the slot
    /// back to "never written", the change that last touched it
    Replaced(ChangeId),
    /// the whole change was folded as a no-op: its base_hash is not this log's (10.6)
    BaseMismatch,
}

impl Adjustment {
    /// The op did nothing at all, as opposed to having its effect with a remark.
    pub fn is_no_op(&self) -> bool {
        match self {
            Adjustment::NoSuchRecord
            | Adjustment::Exists
            | Adjustment::BadParent
            | Adjustment::Cycle
            | Adjustment::GuardFailed
            | Adjustment::Undecodable
            | Adjustment::BaseMismatch => true,
            // An `Insert` with a bad name or field key still inserts.
            Adjustment::BadName
            | Adjustment::AnchorMissing
            | Adjustment::Renamed(..)
            | Adjustment::OnTombstone
            | Adjustment::UnderDeleted
            | Adjustment::Replaced(_) => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Applied {
    /// The ops that undo the change, in the order to apply them: the inverse of the last op first (10.3).
    pub inverse: Vec<Op>,
    pub adjusted: Vec<(usize, Adjustment)>,
}
