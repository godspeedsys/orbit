//! Work package: foundation. Implements the vocabulary of queries of 2.7 (`Eval`, `Blocked`, `QueryKey`, `Fingerprint`),
//! the queries of the table in 3.2 with the stage each belongs to, and the rule which of them may read which.

use std::fmt::{self, Write as _};

use serde::ser::{self, Serialize};
use sha2::{Digest, Sha256};

use crate::diag::{Diag, DiagId};
use crate::ids::{InstId, KindRef, RecordId, Sym};
use crate::kinds::ViewCx;

pub type Eval<T> = Result<T, Blocked>;

/// the value could not be computed; see 3.5
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub cause: DiagId,
}

/// canonical encoding, truncated SHA-256
pub trait Fingerprint {
    fn fingerprint(&self) -> u128;
}

/// (query name of the table in 3.2, subject, argument fingerprint)
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QueryKey(pub Sym, pub u128, pub u128);

impl Diag {
    /// The fingerprint of (code, location, subject instance): one mistake has one id, whichever query finds it (2.7).
    pub fn id(&self) -> DiagId {
        DiagId((self.code, &self.at, self.subject).fingerprint() as u64)
    }
}

// ---- Fingerprints ----

/// The first 128 bits of the SHA-256 of some bytes.
pub(crate) fn hash128(bytes: &[u8]) -> u128 {
    let digest = Sha256::digest(bytes);
    let first = digest.iter().take(16);
    first.fold(0, |n, b| (n << 8) | u128::from(*b))
}

/// Everything that serialises has a canonical encoding: its parts in the order they are declared, each with its length or
/// its variant before it, so that no two values have one encoding. Floats are written as their bits.
impl<T: Serialize + ?Sized> Fingerprint for T {
    fn fingerprint(&self) -> u128 {
        let mut out = Encoder(Vec::with_capacity(256));
        // The encoder refuses nothing; a value whose own `Serialize` fails is told apart from every other by its text.
        if let Err(e) = self.serialize(&mut out) {
            out.0.extend(e.0.as_bytes());
        }
        hash128(&out.0)
    }
}

struct Encoder(Vec<u8>);

#[derive(Debug)]
struct EncodeError(String);

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EncodeError {}

impl ser::Error for EncodeError {
    fn custom<T: fmt::Display>(message: T) -> EncodeError {
        EncodeError(message.to_string())
    }
}

impl Encoder {
    fn put(&mut self, bytes: &[u8]) -> Result<(), EncodeError> {
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    fn sized(&mut self, bytes: &[u8]) -> Result<(), EncodeError> {
        self.put(&(bytes.len() as u64).to_le_bytes())?;
        self.put(bytes)
    }
}

impl fmt::Write for Encoder {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

macro_rules! plain {
    ($($f:ident: $t:ty),+) => {$(
        fn $f(self, v: $t) -> Result<(), EncodeError> {
            self.put(&v.to_le_bytes())
        }
    )+};
}

/// A sequence, a map or the like: each item has a 1 before it, and a 0 ends it.
struct Items<'a>(&'a mut Encoder);

impl Items<'_> {
    fn item<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), EncodeError> {
        self.0.put(&[1])?;
        v.serialize(&mut *self.0)
    }

    fn done(self) -> Result<(), EncodeError> {
        self.0.put(&[0])
    }
}

impl<'a> ser::Serializer for &'a mut Encoder {
    type Ok = ();
    type Error = EncodeError;
    type SerializeSeq = Items<'a>;
    type SerializeTuple = Items<'a>;
    type SerializeTupleStruct = Items<'a>;
    type SerializeTupleVariant = Items<'a>;
    type SerializeMap = Items<'a>;
    type SerializeStruct = Items<'a>;
    type SerializeStructVariant = Items<'a>;

    plain!(
        serialize_i8: i8, serialize_i16: i16, serialize_i32: i32, serialize_i64: i64, serialize_i128: i128,
        serialize_u8: u8, serialize_u16: u16, serialize_u32: u32, serialize_u64: u64, serialize_u128: u128
    );

    fn serialize_bool(self, v: bool) -> Result<(), EncodeError> {
        self.put(&[u8::from(v)])
    }
    fn serialize_f32(self, v: f32) -> Result<(), EncodeError> {
        self.put(&v.to_bits().to_le_bytes())
    }
    fn serialize_f64(self, v: f64) -> Result<(), EncodeError> {
        self.put(&v.to_bits().to_le_bytes())
    }
    fn serialize_char(self, v: char) -> Result<(), EncodeError> {
        self.put(&u32::from(v).to_le_bytes())
    }
    fn serialize_str(self, v: &str) -> Result<(), EncodeError> {
        self.sized(v.as_bytes())
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<(), EncodeError> {
        self.sized(v)
    }
    fn collect_str<T: fmt::Display + ?Sized>(self, v: &T) -> Result<(), EncodeError> {
        let from = self.0.len();
        self.put(&[0; 8])?;
        write!(self, "{v}").map_err(|e| EncodeError(e.to_string()))?;
        let length = (self.0.len() - from - 8) as u64;
        if let Some(head) = self.0.get_mut(from..from + 8) {
            head.copy_from_slice(&length.to_le_bytes());
        }
        Ok(())
    }
    fn serialize_none(self) -> Result<(), EncodeError> {
        self.put(&[0])
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<(), EncodeError> {
        self.put(&[1])?;
        v.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), EncodeError> {
        Ok(())
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), EncodeError> {
        Ok(())
    }
    fn serialize_unit_variant(self, _: &'static str, i: u32, _: &'static str) -> Result<(), EncodeError> {
        self.serialize_u32(i)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, v: &T) -> Result<(), EncodeError> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        i: u32,
        _: &'static str,
        v: &T,
    ) -> Result<(), EncodeError> {
        self.put(&i.to_le_bytes())?;
        v.serialize(self)
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Items<'a>, EncodeError> {
        Ok(Items(self))
    }
    fn serialize_tuple(self, _: usize) -> Result<Items<'a>, EncodeError> {
        Ok(Items(self))
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Items<'a>, EncodeError> {
        Ok(Items(self))
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        i: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Items<'a>, EncodeError> {
        self.put(&i.to_le_bytes())?;
        Ok(Items(self))
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Items<'a>, EncodeError> {
        Ok(Items(self))
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Items<'a>, EncodeError> {
        Ok(Items(self))
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        i: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Items<'a>, EncodeError> {
        self.put(&i.to_le_bytes())?;
        Ok(Items(self))
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}

macro_rules! items {
    ($($trait:ident $f:ident),+) => {$(
        impl ser::$trait for Items<'_> {
            type Ok = ();
            type Error = EncodeError;
            fn $f<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), EncodeError> {
                self.item(v)
            }
            fn end(self) -> Result<(), EncodeError> {
                self.done()
            }
        }
    )+};
}
items!(
    SerializeSeq serialize_element,
    SerializeTuple serialize_element,
    SerializeTupleStruct serialize_field,
    SerializeTupleVariant serialize_field
);

impl ser::SerializeMap for Items<'_> {
    type Ok = ();
    type Error = EncodeError;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, k: &T) -> Result<(), EncodeError> {
        self.item(k)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), EncodeError> {
        v.serialize(&mut *self.0)
    }
    fn end(self) -> Result<(), EncodeError> {
        self.done()
    }
}

macro_rules! fields {
    ($($trait:ident),+) => {$(
        impl ser::$trait for Items<'_> {
            type Ok = ();
            type Error = EncodeError;
            fn serialize_field<T: Serialize + ?Sized>(&mut self, _: &'static str, v: &T) -> Result<(), EncodeError> {
                self.item(v)
            }
            fn skip_field(&mut self, _: &'static str) -> Result<(), EncodeError> {
                self.0.put(&[2])
            }
            fn end(self) -> Result<(), EncodeError> {
                self.done()
            }
        }
    )+};
}
fields!(SerializeStruct, SerializeStructVariant);

// ---- Queries ----

/// What a symbol query depends on besides its block: `ViewCx` with its numbers as their bits, so that it can be a key.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ViewKey {
    pub kind: Sym,
    pub scale: u64,
    pub detail: Sym,
    pub state: Sym,
    pub level: Option<InstId>,
    pub cut: Option<u64>,
}

impl ViewKey {
    pub fn of(v: &ViewCx) -> ViewKey {
        ViewKey {
            kind: v.kind.clone(),
            scale: v.scale.to_bits(),
            detail: v.detail.clone(),
            state: v.state.clone(),
            level: v.level,
            cut: v.cut.map(f64::to_bits),
        }
    }

    pub fn view(&self) -> ViewCx {
        ViewCx {
            kind: self.kind.clone(),
            scale: f64::from_bits(self.scale),
            detail: self.detail.clone(),
            state: self.state.clone(),
            level: self.level,
            cut: self.cut.map(f64::from_bits),
        }
    }
}

/// What `Cx::instances` looks for, without the region.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Sought {
    pub kind: Option<KindRef>,
    pub class: Option<Sym>,
    pub flag: Option<Sym>,
}

/// A body that holds statements: the file, a record, or the `else` arm of an `if`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum BodyRef {
    File,
    Of(RecordId),
    Else(RecordId),
}

/// Every query of the table in 3.2. Those marked "engine" are not in the table: they divide a query of it, so that an edit
/// reaches less.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Query {
    // input
    Field(RecordId, Sym),
    Children(BodyRef),
    Name(RecordId),
    KindOf(RecordId),
    /// engine: which fields of a record are set
    FieldNames(RecordId),
    /// engine: the names declared in one scope, which is `Children` and `Name` of the statements in it at once
    Scope(Option<RecordId>),
    /// engine: the `defaults` for a kind in one body
    Defaults(BodyRef, KindRef),
    /// engine: the kinds of the statements in and under a record
    Contains(RecordId),
    /// engine: a `defaults` block has all blocks of its kind behind the boundary of a definition (4.8)
    DefaultsReach(RecordId),
    /// engine: every length literal of the document is in feet and inches (4.8)
    Imperial,
    /// the `units` of the `document` block as written: what the checker proposes for a number without a unit
    Units,
    /// engine: the whole document, for the few messages that search all of it
    Document,
    /// engine: whether there is or ever was a record of an id, for a fix that makes a new one
    Known(RecordId),
    // 0
    Check(RecordId),
    /// engine: what a definition says of its blocks (9.4)
    Definition(RecordId),
    /// engine: the checked expression of one field, out of `Check`
    Source(RecordId, Sym),
    Instances(InstId),
    /// engine: the range of a `for` or the condition of an `if`, at one place
    Control(InstId, RecordId),
    /// engine: what the kind's `expand` gave
    Expand(InstId),
    /// engine: the answer to `Cx::instances`
    Find(Sought),
    // 1
    Param(InstId, Sym),
    /// engine: one component of a tuple parameter
    ParamPart(InstId, Sym, u8),
    /// engine: a `let` or a `param` at one place, and the settings of the `document` block
    Let(InstId, RecordId),
    Settings,
    Output(InstId, u8, u8),
    PlanExtent(InstId),
    // 2
    Layout(InstId),
    Vertical(InstId),
    /// engine: the frame a block's position is read in, in plan and in the world
    Context(InstId),
    PlanLocal(InstId),
    /// engine: the plan half of `Placed`
    PlanPlaced(InstId),
    Local(InstId),
    Placed(InstId),
    Anchor(InstId, Sym),
    Anchors(InstId),
    /// engine: the plan edges of a block and the faces along them, in its own frame
    Edges(InstId),
    Footprint(InstId),
    Member(InstId),
    Soffit(InstId, InstId),
    /// engine: `Soffit` over one segment of a path kind
    SoffitSeg(InstId, InstId, u32),
    /// engine: the rectangle round a footprint
    PlanBounds(InstId),
    /// engine: what a cover stands on, and what else decides whether it counts for a block (4.5 rule 2)
    Resting(InstId),
    /// engine: the covers that count for a block and lie over it by their bounds
    Overhead(InstId),
    /// engine: the covers that a block may rise into (4.5 rule 3)
    Crossed(InstId),
    /// engine: the covers that a block is cut to, each with the rest of its assembly (4.5 rules 2 and 4)
    Caps(InstId),
    Top(InstId),
    /// engine: what `Top` is for one segment of a path kind, and what it follows
    TopSeg(InstId, u32),
    LevelPlan(InstId),
    Rooms(InstId),
    RoofLayout(InstId),
    Targets(InstId),
    BodyOf(InstId),
    /// engine: what every block says in `fuse`, `joins` and `cut_by`
    Bonds,
    /// engine: `Targets` of every block, turned round
    Claimants,
    /// engine: one entry of `Claimants`
    ClaimantsOf(InstId),
    // 3
    Joints(InstId),
    Envelope(InstId),
    Cover(InstId),
    Shell(InstId),
    Claims(InstId),
    // 4
    Solid(InstId),
    Body(InstId),
    // 5
    Present(InstId),
    Symbol(InstId, ViewKey),
    Require(InstId, RecordId),
    /// engine: the touches that a block owes because of its section, for the verifier
    Owed(InstId),
}

impl Query {
    /// The name in the table of 3.2.
    pub fn name(&self) -> &'static str {
        use Query::*;
        match self {
            Field(..) => "Field",
            Children(_) => "Children",
            Name(_) => "Name",
            KindOf(_) => "KindOf",
            FieldNames(_) => "FieldNames",
            Scope(_) => "Scope",
            Defaults(..) => "Defaults",
            Contains(_) => "Contains",
            DefaultsReach(_) => "DefaultsReach",
            Imperial => "Imperial",
            Units => "Units",
            Document => "Document",
            Known(_) => "Known",
            Check(_) => "Check",
            Definition(_) => "Definition",
            Source(..) => "Source",
            Instances(_) => "Instances",
            Control(..) => "Control",
            Expand(_) => "Expand",
            Find(_) => "Find",
            Param(..) => "Param",
            ParamPart(..) => "ParamPart",
            Let(..) => "Let",
            Settings => "Settings",
            Output(..) => "Output",
            PlanExtent(_) => "PlanExtent",
            Layout(_) => "Layout",
            Vertical(_) => "Vertical",
            Context(_) => "Context",
            PlanLocal(_) => "PlanLocal",
            PlanPlaced(_) => "PlanPlaced",
            Local(_) => "Local",
            Placed(_) => "Placed",
            Anchor(..) => "Anchor",
            Anchors(_) => "Anchors",
            Edges(_) => "Edges",
            Footprint(_) => "Footprint",
            Member(_) => "Member",
            Soffit(..) => "Soffit",
            SoffitSeg(..) => "SoffitSeg",
            PlanBounds(_) => "PlanBounds",
            Resting(_) => "Resting",
            Overhead(_) => "Overhead",
            Crossed(_) => "Crossed",
            Caps(_) => "Caps",
            Top(_) => "Top",
            TopSeg(..) => "TopSeg",
            LevelPlan(_) => "LevelPlan",
            Rooms(_) => "Rooms",
            RoofLayout(_) => "RoofLayout",
            Targets(_) => "Targets",
            BodyOf(_) => "BodyOf",
            Bonds => "Bonds",
            Claimants => "Claimants",
            ClaimantsOf(_) => "ClaimantsOf",
            Joints(_) => "Joints",
            Envelope(_) => "Envelope",
            Cover(_) => "Cover",
            Shell(_) => "Shell",
            Claims(_) => "Claims",
            Solid(_) => "Solid",
            Body(_) => "Body",
            Present(_) => "Present",
            Symbol(..) => "Symbol",
            Require(..) => "Require",
            Owed(_) => "Owed",
        }
    }

    /// The instance the query is about.
    pub fn inst(&self) -> Option<InstId> {
        use Query::*;
        match self {
            Instances(i) | Control(i, _) | Expand(i) | Param(i, _) | ParamPart(i, ..) | Let(i, _)
            | Output(i, ..) | PlanExtent(i) | Layout(i) | Vertical(i) | Context(i) | PlanLocal(i)
            | PlanPlaced(i) | Local(i) | Placed(i) | Anchor(i, _) | Anchors(i) | Edges(i) | Footprint(i)
            | Member(i) | Soffit(i, _) | SoffitSeg(i, ..) | PlanBounds(i) | Resting(i) | Overhead(i) | Crossed(i)
            | Caps(i) | Top(i) | TopSeg(i, _) | LevelPlan(i) | Rooms(i) | RoofLayout(i)
            | Targets(i) | BodyOf(i) | ClaimantsOf(i) | Joints(i) | Envelope(i) | Cover(i) | Shell(i) | Claims(i)
            | Solid(i) | Body(i) | Present(i) | Symbol(i, _) | Require(i, _) | Owed(i) => Some(*i),
            _ => None,
        }
    }

    /// The record the query is about, when it is not about an instance or is about a statement at a place.
    pub fn record(&self) -> Option<RecordId> {
        use Query::*;
        match self {
            Field(r, _) | FieldNames(r) | Name(r) | KindOf(r) | Contains(r) | DefaultsReach(r) | Known(r) | Check(r) | Definition(r) | Source(r, _) | Control(_, r)
            | Let(_, r) | Require(_, r) => Some(*r),
            Children(BodyRef::Of(r) | BodyRef::Else(r)) => Some(*r),
            Defaults(BodyRef::Of(r) | BodyRef::Else(r), _) => Some(*r),
            Scope(r) => *r,
            _ => None,
        }
    }

    pub fn key(&self) -> QueryKey {
        use Query::*;
        let arg = match self {
            Field(_, k) | Source(_, k) | Param(_, k) | Anchor(_, k) => k.fingerprint(),
            ParamPart(_, k, i) => (k, i).fingerprint(),
            Output(_, g, _) => u128::from(*g),
            Soffit(_, under) => under.0,
            SoffitSeg(_, under, i) => (under, i).fingerprint(),
            TopSeg(_, i) => u128::from(*i),
            Control(_, r) | Let(_, r) | Require(_, r) => r.0,
            Children(BodyRef::Else(_)) => 1,
            Defaults(b, k) => (matches!(b, BodyRef::Else(_)), k).fingerprint(),
            Find(s) => (&s.kind, &s.class, &s.flag).fingerprint(),
            Symbol(_, v) => (&v.kind, v.scale, &v.detail, &v.state, v.level, v.cut).fingerprint(),
            _ => 0,
        };
        let subject = self.inst().map(|i| i.0).or(self.record().map(|r| r.0));
        QueryKey(self.name().into(), subject.unwrap_or(0), arg)
    }

    /// An input: read from the document, never from another query.
    pub fn is_input(&self) -> bool {
        use Query::*;
        matches!(
            self,
            Field(..) | FieldNames(_) | Children(_) | Name(_) | KindOf(_) | Scope(_) | Defaults(..) | Contains(_) | DefaultsReach(_) | Imperial | Units
                | Document | Known(_)
        )
    }

    /// The stage of the table in 3.2.
    pub fn stage(&self) -> u8 {
        use Query::*;
        match self {
            q if q.is_input() => 0,
            Check(_) | Definition(_) | Source(..) | Instances(_) | Control(..) | Expand(_) | Find(_) => 0,
            Param(..) | ParamPart(..) | Let(..) | Settings | PlanExtent(_) => 1,
            Output(_, _, stage) => *stage,
            Joints(_) | Envelope(_) | Cover(_) | Shell(_) | Claims(_) => 3,
            Solid(_) | Body(_) => 4,
            Present(_) | Symbol(..) | Require(..) | Owed(_) => 5,
            _ => 2,
        }
    }

    /// Whether this query may read `other`: the rule of 3.2. "Queries of stages 0 to 2 may read any query of stages 0 to 2
    /// of any block. From stage 3 on the reads are fixed."
    pub fn may_read(&self, other: &Query) -> bool {
        use Query::*;
        if self.stage() == 5 || other.stage() <= 2 {
            return true;
        }
        match (self, other) {
            (Envelope(a), Joints(b)) | (Cover(a), Envelope(b)) | (Shell(a), Envelope(b)) => a == b,
            (Shell(a), Cover(b)) => a != b,
            (Claims(a), Shell(b)) | (Solid(a), Shell(b)) => a == b,
            (Solid(_), Claims(_)) => true,
            (Body(_), Shell(_) | Solid(_) | Claims(_)) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num::V3;
    use crate::value::Value;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    #[test]
    fn a_fingerprint_is_the_truncated_sha_256_of_the_encoding() {
        // A u8 is its one byte. SHA-256 of the byte 0x61 begins ca978112ca1bbdcafac231b39a23dc4d.
        assert_eq!(0x61u8.fingerprint(), 0xca978112ca1bbdcafac231b39a23dc4d);
    }

    #[test]
    fn values_that_run_together_have_different_fingerprints() {
        // A tuple and a list may agree: a query always gives the same type.
        assert_ne!(("ab", "c").fingerprint(), ("a", "bc").fingerprint());
        let all = [
            vec!["ab", "c"].fingerprint(),
            vec!["a", "bc"].fingerprint(),
            vec![vec!["ab"], vec!["c"]].fingerprint(),
            vec![vec!["ab", "c"]].fingerprint(),
            vec![vec!["ab", "c"], vec![]].fingerprint(),
            Some("abc").fingerprint(),
            "abc".fingerprint(),
            BTreeMap::from([("ab", "c")]).fingerprint(),
            BTreeMap::from([("a", "bc")]).fingerprint(),
        ];
        assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), all.len());
    }

    #[test]
    fn every_bit_of_a_float_counts() {
        let next = f64::from_bits(1.0f64.to_bits() + 1);
        assert_ne!(Value::Length(1.0).fingerprint(), Value::Length(next).fingerprint());
        assert_ne!(Value::Length(1.0).fingerprint(), Value::Elev(1.0).fingerprint());
        assert_ne!(
            Value::Point(V3::new(1.0, 2.0, 3.0)).fingerprint(),
            Value::Point(V3::new(1.0, 3.0, 2.0)).fingerprint()
        );
    }

    #[test]
    fn a_shared_value_has_the_fingerprint_of_what_it_holds() {
        let v = Value::List(Arc::new([Value::Int(1), Value::Int(2)]));
        assert_eq!(Arc::new(v.clone()).fingerprint(), v.fingerprint());
        let text: Sym = "abc".into();
        assert_eq!(text.fingerprint(), "abc".fingerprint());
    }

    const A: InstId = InstId(1);
    const B: InstId = InstId(2);

    /// One query of each row of the table in 3.2 that is about a block, with its stage there.
    fn table(i: InstId) -> Vec<(Query, u8)> {
        let view = ViewKey {
            kind: "plan".into(),
            scale: 0,
            detail: "fine".into(),
            state: "cut".into(),
            level: None,
            cut: None,
        };
        vec![
            (Query::Instances(i), 0),
            (Query::Param(i, "at".into()), 1),
            (Query::Output(i, 0, 1), 1),
            (Query::PlanExtent(i), 1),
            (Query::Layout(i), 2),
            (Query::Vertical(i), 2),
            (Query::PlanLocal(i), 2),
            (Query::Local(i), 2),
            (Query::Placed(i), 2),
            (Query::Anchor(i, "sw".into()), 2),
            (Query::Anchors(i), 2),
            (Query::Edges(i), 2),
            (Query::Footprint(i), 2),
            (Query::Member(i), 2),
            (Query::Soffit(i, InstId(9)), 2),
            (Query::SoffitSeg(i, InstId(9), 0), 2),
            (Query::SoffitSeg(i, InstId(9), 1), 2),
            (Query::PlanBounds(i), 2),
            (Query::Resting(i), 2),
            (Query::Overhead(i), 2),
            (Query::Crossed(i), 2),
            (Query::Caps(i), 2),
            (Query::Top(i), 2),
            (Query::TopSeg(i, 0), 2),
            (Query::TopSeg(i, 1), 2),
            (Query::LevelPlan(i), 2),
            (Query::Rooms(i), 2),
            (Query::RoofLayout(i), 2),
            (Query::Output(i, 1, 2), 2),
            (Query::Targets(i), 2),
            (Query::BodyOf(i), 2),
            (Query::Joints(i), 3),
            (Query::Envelope(i), 3),
            (Query::Cover(i), 3),
            (Query::Shell(i), 3),
            (Query::Claims(i), 3),
            (Query::Solid(i), 4),
            (Query::Body(i), 4),
            (Query::Present(i), 5),
            (Query::Symbol(i, view), 5),
            (Query::Output(i, 2, 5), 5),
        ]
    }

    #[test]
    fn every_row_of_the_table_has_its_stage_and_a_key_of_its_own() {
        let mut keys = BTreeSet::new();
        for (q, stage) in table(A).into_iter().chain(table(B)) {
            assert_eq!(q.stage(), stage, "{q:?}");
            assert!(!q.is_input());
            assert!(keys.insert(q.key()), "{q:?} shares a key");
        }
        for q in [
            Query::Field(RecordId(1), "at".into()),
            Query::Children(BodyRef::Of(RecordId(1))),
            Query::Name(RecordId(1)),
            Query::KindOf(RecordId(1)),
        ] {
            assert!(q.is_input() && q.stage() == 0 && keys.insert(q.key()), "{q:?}");
        }
        assert!(keys.insert(Query::Check(RecordId(1)).key()));
    }

    /// The rule of 3.2, written out: what each query of stage 3 and 4 may read beyond stages 0 to 2, of its own block and of
    /// another.
    #[test]
    fn who_may_read_what_from_stage_three_on() {
        let allowed: &[(&str, &[&str], &[&str])] = &[
            ("Joints", &[], &[]),
            ("Envelope", &["Joints"], &[]),
            ("Cover", &["Envelope"], &[]),
            ("Shell", &["Envelope"], &["Cover"]),
            ("Claims", &["Shell"], &[]),
            ("Solid", &["Shell", "Claims"], &["Claims"]),
            ("Body", &["Shell", "Solid", "Claims"], &["Shell", "Solid", "Claims"]),
        ];
        for (reader, stage) in table(A) {
            for (other, same) in table(A).into_iter().map(|q| (q, true)).chain(table(B).into_iter().map(|q| (q, false))) {
                let (read, its) = other;
                let want = match stage {
                    5 => true,
                    _ if its <= 2 => true,
                    0..=2 => false,
                    _ => {
                        let row = allowed.iter().find(|r| r.0 == reader.name()).unwrap();
                        let list = if same { row.1 } else { row.2 };
                        list.contains(&read.name())
                    }
                };
                assert_eq!(reader.may_read(&read), want, "{} reads {}", reader.name(), read.name());
            }
        }
    }
}
