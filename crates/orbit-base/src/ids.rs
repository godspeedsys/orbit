//! Work package: foundation. Implements 2.1 (names, ids, `IdSource`, `Loc`) and `KindRef` of 2.4.

use std::fmt;

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};

pub type Sym = std::sync::Arc<str>;

/// random 128 bits (UUIDv7 layout); never reused. RecordId(0) is the nil id
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct RecordId(pub u128);

/// hash of the instantiation path (2.6)
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct InstId(pub u128);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct DocId(pub u128);

/// ChangeId(0) is the nil id: "never written" (10.2)
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ChangeId(pub u128);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ReplicaId(pub u128);

/// the InstId of a `material` block; a built-in material is the hash of its name
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct MaterialId(pub u128);

/// random in the store; deterministic in bare mode and tests
pub trait IdSource {
    fn next(&mut self) -> u128;
}

/// Where a diagnostic points: a record, optionally one field, optionally a token range inside that field (2.8).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Loc {
    pub record: RecordId,
    pub field: Option<Sym>,
    pub tokens: Option<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum KindRef {
    Builtin(Sym),
    Defined(RecordId),
}

/// Every id is written as 32 lowercase hexadecimal digits wherever it is serialised (10.2, canonical encoding), so it
/// can also be a JSON object key.
macro_rules! id_text {
    ($($t:ident),+) => {$(
        impl fmt::Debug for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({:032x})", stringify!($t), self.0)
            }
        }
        impl Serialize for $t {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(&format_args!("{:032x}", self.0))
            }
        }
        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<$t, D::Error> {
                let text = String::deserialize(d)?;
                let hex = text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
                if !hex {
                    return Err(de::Error::custom("an id is 32 lowercase hexadecimal digits"));
                }
                u128::from_str_radix(&text, 16).map($t).map_err(de::Error::custom)
            }
        }
    )+};
}
id_text!(RecordId, InstId, DocId, ChangeId, ReplicaId, MaterialId);

/// The digits of Crockford base 32, lower case (9.1).
const CROCKFORD: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

impl RecordId {
    /// The nil id: no record (2.1).
    pub const NIL: RecordId = RecordId(0);

    /// The id as OIL text and field keys spell it: `@` and 26 characters of lower-case Crockford base 32, most
    /// significant first. The 32 hexadecimal digits of the serialised form are for JSON only. Section 9.1.
    pub fn spelled(&self) -> String {
        let mut text = String::with_capacity(27);
        text.push('@');
        for place in (0..26u32).rev() {
            let digit = ((self.0 >> (5 * place)) & 31) as usize;
            text.push(CROCKFORD.get(digit).map_or('0', |b| char::from(*b)));
        }
        text
    }

    /// Reads what `spelled` writes, the `@` included. None for any other spelling: another length, a character outside
    /// `0`-`9` and `a`-`z` without `i`, `l`, `o`, `u`, or a first character above `7`. Section 9.1.
    pub fn parse_spelled(text: &str) -> Option<RecordId> {
        let digits = text.strip_prefix('@')?.as_bytes();
        if digits.len() != 26 || !matches!(digits.first(), Some(b'0'..=b'7')) {
            return None;
        }
        digits
            .iter()
            .try_fold(0u128, |value, b| Some((value << 5) | CROCKFORD.iter().position(|c| c == b)? as u128))
            .map(RecordId)
    }
}

impl ChangeId {
    /// The nil id: "never written" (2.1, 10.2).
    pub const NIL: ChangeId = ChangeId(0);
}
