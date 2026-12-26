//! Work package: foundation (day-0 track "Documents", 15.2). Implements the canonical encoding, the state hash, the
//! state digest and the log hash of 10.2, and the decoders the store reads its JSON columns with (10.5).
//!
//! **The encoding, exactly.** One JSON value in UTF-8, with no whitespace between tokens.
//! - Object keys are sorted by their UTF-8 bytes.
//! - In strings `"` and `\` are escaped with a backslash, the control characters below U+0020 as `\b`, `\t`, `\n`, `\f`,
//!   `\r` or `\u00xx` with lowercase digits, and nothing else is escaped.
//! - Numbers are integers in decimal. There are no others.
//! - Ids are strings of 32 lowercase hexadecimal digits and hashes strings of 64. The one exception: a record id inside
//!   expression text, a field key or a record kind is spelled as in OIL (9.1).
//! - A record kind is the word of `RecordKind::to_text`; None is `null` and is always written.
//! - An op, an adjustment or a notice with contents is an object of one key, its name; one without is its name alone.
//!   Named contents are an object, a single unnamed one stands by itself, several are an array.
//!
//! The decoders accept exactly what the encoders write and nothing else: a second spelling of one change would give it a
//! second hash.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::doc::{Adjustment, Change, Document, Field, Op, Record, RecordKind, Writers, OP_FORMAT};
use crate::ids::{DocId, RecordId, Sym};
use crate::sync::Notice;

/// The canonical encoding of a change: "UTF-8 JSON, object keys sorted, no insignificant whitespace, ids as 32 lowercase
/// hex digits, and no floating-point numbers anywhere". Change payloads, hashes and test vectors all use it. Section 10.2.
///
/// Ops that are not in the format ([`are_in_format`]) are written as one string: the text they arrived as, or for ops made
/// here the text of the list. Author and reader then hash the same bytes.
pub fn encode_change(change: &Change) -> Vec<u8> {
    let mut value = to_value(change);
    if let (false, Value::Object(members)) = (are_in_format(&change.ops), &mut value) {
        members.insert("ops".into(), Value::String(text_of(encode_ops(&change.ops))));
    }
    canonical(&value)
}

/// Whether op format 1 can state these ops. It cannot state a `Guarded` over anything but one of the six ops that write a
/// single slot, nor an `Insert` of a kind that has no text form ([`RecordKind::from_text`]). A change that fails is
/// `Undecodable` as a whole, whether it was read or made in memory. Section 10.2.
pub fn are_in_format(ops: &[Op]) -> bool {
    ops.iter().all(|op| match op {
        Op::Insert { kind, .. } => RecordKind::from_text(&kind.to_text()).as_ref() == Some(kind),
        Op::Guarded { op, .. } => !matches!(**op, Op::Insert { .. } | Op::Guarded { .. } | Op::Undecodable(_)),
        Op::Undecodable(_) => false,
        _ => true,
    })
}

/// Why stored or received bytes are not a change, a list of ops or a notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The op format is one this program does not know: the replica stops applying and goes read-only
    /// (`E-FORMAT-NEWER`, 10.5).
    NewerFormat(u16),
    /// The bytes do not decode in their stated format (`Adjustment::Undecodable`, 10.2). The text says where.
    Undecodable(String),
}

/// Reads what `encode_change` writes. Section 10.2.
///
/// A change whose `ops` alone do not decode is not an error: it is in the log like any other and every replica has to
/// fold it as the same no-op, so it comes back with the single op [`Op::Undecodable`] holding their text. An error means
/// that there is no change here at all. Ops given as a string that does decode are an error: `encode_change` writes such ops
/// as a list, and [`decode_log_ops`] would read the same string as the ops it holds.
pub fn decode_change(bytes: &[u8]) -> Result<Change, DecodeError> {
    let mut value = parse_canonical(bytes)?;
    let format = value.get("format").and_then(Value::as_u64).and_then(|format| u16::try_from(format).ok());
    match format {
        Some(format) if format > OP_FORMAT => return Err(DecodeError::NewerFormat(format)),
        Some(_) => {}
        None => return Err(DecodeError::Undecodable("a change states its format".into())),
    }
    let Some(ops) = value.get_mut("ops").map(Value::take) else {
        return Err(DecodeError::Undecodable("a change has ops".into()));
    };
    if let Value::Object(members) = &mut value {
        members.insert("ops".into(), Value::Array(Vec::new()));
    }
    let mut change: Change = from_value(&value)?;
    change.ops = match (ops_from_value(&ops), ops) {
        (Ok(ops), _) if change.format == OP_FORMAT => ops,
        (_, Value::String(text)) => match decode_ops(change.format, text.as_bytes()) {
            Ok(_) => return Err(DecodeError::Undecodable("ops that decode are written as a list".into())),
            Err(_) => vec![Op::Undecodable(text)],
        },
        (_, other) => vec![Op::Undecodable(text_of(canonical(&other)))],
    };
    Ok(change)
}

/// The canonical encoding of a list of ops on its own: the columns `ops` and `inverse` of 10.5. For ops that did not
/// decode it is the text they arrived as.
pub fn encode_ops(ops: &[Op]) -> Vec<u8> {
    match ops {
        [Op::Undecodable(text)] => text.clone().into_bytes(),
        _ => canonical(&to_value(&ops)),
    }
}

/// Reads what `encode_ops` writes. `format` is the `Change.format` stored beside the ops; an undo's inverse is in the
/// format of this program, [`OP_FORMAT`](crate::doc::OP_FORMAT). Sections 10.2 and 10.5.
///
/// The ops of a change of the log are read with [`decode_log_ops`] instead.
pub fn decode_ops(format: u16, bytes: &[u8]) -> Result<Vec<Op>, DecodeError> {
    if format > OP_FORMAT {
        return Err(DecodeError::NewerFormat(format));
    }
    if format != OP_FORMAT {
        return Err(DecodeError::Undecodable(format!("there is no op format {format}")));
    }
    ops_from_value(&parse_canonical(bytes)?)
}

fn ops_from_value(value: &Value) -> Result<Vec<Op>, DecodeError> {
    let ops: Vec<Op> = from_value(value)?;
    if !are_in_format(&ops) {
        return Err(DecodeError::Undecodable("a guard over an op that cannot be guarded".into()));
    }
    Ok(ops)
}

/// `decode_ops` for a change that has a place in the log, where ops that do not decode are not an error but a no-op on
/// every replica alike: they come back as the single op [`Op::Undecodable`]. Bytes that are not UTF-8 are an error,
/// because no replica can have sent them. Section 10.2.
pub fn decode_log_ops(format: u16, bytes: &[u8]) -> Result<Vec<Op>, DecodeError> {
    match decode_ops(format, bytes) {
        Err(DecodeError::Undecodable(why)) => match std::str::from_utf8(bytes) {
            Ok(text) => Ok(vec![Op::Undecodable(text.into())]),
            Err(_) => Err(DecodeError::Undecodable(why)),
        },
        decoded => decoded,
    }
}

/// The canonical encoding of a notice: the column `local_notices.notice` of 10.5.
pub fn encode_notice(notice: &Notice) -> Vec<u8> {
    canonical(&to_value(notice))
}

/// Reads what `encode_notice` writes. Section 10.5.
pub fn decode_notice(bytes: &[u8]) -> Result<Notice, DecodeError> {
    from_value(&parse_canonical(bytes)?)
}

/// The canonical encoding of the adjustments of a change: pairs of an op's index and an adjustment. Section 10.2.
pub fn encode_adjusted(adjusted: &[(usize, Adjustment)]) -> Vec<u8> {
    canonical(&to_value(&adjusted))
}

/// A record as it is encoded: its own members and, for its place among its siblings, the one it stands behind.
#[derive(Serialize)]
struct RecordText<'a> {
    after: Option<RecordId>,
    by: &'a Writers,
    deleted: bool,
    fields: &'a BTreeMap<Sym, Field>,
    id: RecordId,
    kind: &'a RecordKind,
    name: &'a Option<Sym>,
    note: &'a Option<String>,
    parent: Option<RecordId>,
}

/// The canonical encoding of one record: its fields, slots, parent and preceding sibling (`after`). Section 10.2.
pub fn encode_record(record: &Record, after: Option<RecordId>) -> Vec<u8> {
    canonical(&record_value(record, after))
}

fn record_value(record: &Record, after: Option<RecordId>) -> Value {
    to_value(&RecordText {
        after,
        by: &record.by,
        deleted: record.deleted,
        fields: &record.fields,
        id: record.id,
        kind: &record.kind,
        name: &record.name,
        note: &record.note,
        parent: record.parent,
    })
}

pub(crate) fn record_hash(record: &Record, after: Option<RecordId>) -> [u8; 32] {
    sha256(&[&encode_record(record, after)])
}

/// Every record with the sibling it stands behind, in the order of the ids.
fn placed(doc: &Document) -> impl Iterator<Item = (&Record, Option<RecordId>)> + '_ {
    let mut after = BTreeMap::new();
    for siblings in doc.order.values() {
        after.extend(siblings.iter().skip(1).copied().zip(siblings.iter().copied()));
    }
    doc.records.values().map(move |record| (record, after.get(&record.id).copied()))
}

/// The canonical encoding of a document, tombstones included: its id, its `seq` and its records in the order of their
/// ids, each as `encode_record` writes it. Their `after` members hold the sibling order. Section 10.2.
pub fn encode_document(doc: &Document) -> Vec<u8> {
    let records = placed(doc).map(|(record, after)| record_value(record, after)).collect();
    let members = [("id", to_value(&doc.id)), ("records", Value::Array(records)), ("seq", to_value(&doc.seq))];
    canonical(&Value::Object(members.into_iter().map(|(key, value)| (key.to_string(), value)).collect()))
}

/// The state hash: "the SHA-256 of a document's canonical encoding with tombstones included". Section 10.2.
pub fn state_hash(doc: &Document) -> [u8; 32] {
    sha256(&[&encode_document(doc)])
}

/// The digest `d_s` of the whole state: "the sum modulo 2^256 of SHA-256(canonical record) over all records, tombstones
/// included, where a record's encoding holds its fields, slots, parent and preceding sibling". Section 10.2.
pub fn state_digest(doc: &Document) -> [u8; 32] {
    StateDigest::of(doc).bytes()
}

/// The state digest as a running sum, which `Document::apply_tracked` keeps up to date. The hashes and the sum are read
/// and written as big-endian integers. Section 10.2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateDigest([u8; 32]);

impl StateDigest {
    /// The digest of a document computed from nothing. That of a document with no records is zero.
    pub fn of(doc: &Document) -> StateDigest {
        let mut digest = StateDigest::default();
        for (record, after) in placed(doc) {
            digest.add(&record_hash(record, after));
        }
        digest
    }

    pub fn bytes(&self) -> [u8; 32] {
        self.0
    }

    pub fn add(&mut self, hash: &[u8; 32]) {
        let mut carry = 0u16;
        for (sum, byte) in self.0.iter_mut().zip(hash).rev() {
            let total = u16::from(*sum) + u16::from(*byte) + carry;
            *sum = (total & 0xff) as u8;
            carry = total >> 8;
        }
    }

    pub fn remove(&mut self, hash: &[u8; 32]) {
        let mut borrow = false;
        for (sum, byte) in self.0.iter_mut().zip(hash).rev() {
            let (rest, under) = sum.overflowing_sub(*byte);
            let (rest, under_again) = rest.overflowing_sub(u8::from(borrow));
            *sum = rest;
            borrow = under || under_again;
        }
    }
}

/// The log hash before any change: `h_0 = SHA-256(doc id)`, the id as its 32 hexadecimal digits. Section 10.2.
pub fn log_hash_start(doc: DocId) -> [u8; 32] {
    sha256(&[format!("{:032x}", doc.0).as_bytes()])
}

/// One step of the log hash: `h_s = SHA-256(h_(s−1), canonical change s, canonical adjustments of s, d_s)`, where `digest`
/// is the state digest after the change. Section 10.2.
///
/// The four are simply concatenated: two are 32 bytes long and two are JSON arrays or objects, which end where they end.
pub fn log_hash(
    previous: &[u8; 32],
    change: &Change,
    adjusted: &[(usize, Adjustment)],
    digest: &[u8; 32],
) -> [u8; 32] {
    sha256(&[previous, &encode_change(change), &encode_adjusted(adjusted), digest])
}

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// A hash as 64 lowercase hexadecimal digits.
pub fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Reads what `hex` writes; None for anything else.
pub fn unhex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut hash = [0; 32];
    for (at, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * at..2 * at + 2)?, 16).ok()?;
    }
    Some(hash)
}

/// The types encoded here have string keys and no other way to fail, so there is always a value.
fn to_value<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

fn undecodable(error: impl std::fmt::Display) -> DecodeError {
    DecodeError::Undecodable(error.to_string())
}

/// Parses bytes that have to be the canonical encoding of the value they hold.
fn parse_canonical(bytes: &[u8]) -> Result<Value, DecodeError> {
    let value: Value = serde_json::from_slice(bytes).map_err(undecodable)?;
    if canonical(&value) != bytes {
        return Err(DecodeError::Undecodable("the bytes are not in the canonical encoding".into()));
    }
    Ok(value)
}

/// Reads a value that has to be all there and nothing more: a missing or an unknown member, which serde would pass
/// over, shows when the result is written again.
fn from_value<T: DeserializeOwned + Serialize>(value: &Value) -> Result<T, DecodeError> {
    let read = T::deserialize(value).map_err(undecodable)?;
    if to_value(&read) != *value {
        return Err(DecodeError::Undecodable("a member is missing or unknown".into()));
    }
    Ok(read)
}

fn canonical(value: &Value) -> Vec<u8> {
    let mut out = String::new();
    write_value(&mut out, value);
    out.into_bytes()
}

fn write_value(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::String(text) => write_string(out, text),
        Value::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                write_value(out, item);
            }
            out.push(']');
        }
        Value::Object(members) => {
            // Sorted here and not left to the map, whose order depends on a feature another crate may switch on.
            let mut members: Vec<(&String, &Value)> = members.iter().collect();
            members.sort_by_key(|(key, _)| *key);
            out.push('{');
            for (at, (key, item)) in members.into_iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                write_string(out, key);
                out.push(':');
                write_value(out, item);
            }
            out.push('}');
        }
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}
