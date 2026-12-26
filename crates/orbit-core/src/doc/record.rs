//! Work package: foundation. Implements 2.6: records, slots, the document, and the steps of an instantiation path.

use std::collections::{BTreeMap, BTreeSet};

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};

use crate::expr::ExprSrc;
use crate::ids::{ChangeId, DocId, KindRef, RecordId, Sym};

/// In the canonical encoding a kind is its `to_text`, the word the column `doc_records.kind` holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordKind {
    Block(KindRef),
    Group,
    Let,
    Param,
    Define,
    For,
    If,
    Else,
    Require,
    Defaults(KindRef),
    Section(Sym),
}

impl RecordKind {
    /// The kind as one word: `block:wall`, `block:@<id>` for a defined kind, `group`, `let`, `defaults:wall`,
    /// `section:symbol`. This is the column `doc_records.kind`. Section 10.5.
    ///
    /// Two kinds never have one text. A kind made in memory with a malformed word has a text that nothing reads; where the
    /// word of a built-in kind is spelled like a record id, a `?` before it sees to that.
    pub fn to_text(&self) -> String {
        let of = |word: &str, kind: &KindRef| match kind {
            KindRef::Builtin(name) if RecordId::parse_spelled(name).is_some() => format!("{word}:?{name}"),
            KindRef::Builtin(name) => format!("{word}:{name}"),
            KindRef::Defined(id) => format!("{word}:{}", id.spelled()),
        };
        match self {
            RecordKind::Block(kind) => of("block", kind),
            RecordKind::Group => "group".into(),
            RecordKind::Let => "let".into(),
            RecordKind::Param => "param".into(),
            RecordKind::Define => "define".into(),
            RecordKind::For => "for".into(),
            RecordKind::If => "if".into(),
            RecordKind::Else => "else".into(),
            RecordKind::Require => "require".into(),
            RecordKind::Defaults(kind) => of("defaults", kind),
            RecordKind::Section(word) => format!("section:{word}"),
        }
    }

    /// Reads what `to_text` writes; None for anything else. The word of a built-in kind or of a section is a name by
    /// the lexical rule of 10.2; whether the catalogue knows it is not asked. Section 10.5.
    pub fn from_text(text: &str) -> Option<RecordKind> {
        let kind_ref = |rest: &str| match RecordId::parse_spelled(rest) {
            Some(id) => Some(KindRef::Defined(id)),
            None => is_name(rest).then(|| KindRef::Builtin(rest.into())),
        };
        match text.split_once(':') {
            Some(("block", rest)) => kind_ref(rest).map(RecordKind::Block),
            Some(("defaults", rest)) => kind_ref(rest).map(RecordKind::Defaults),
            Some(("section", rest)) => is_name(rest).then(|| RecordKind::Section(rest.into())),
            Some(_) => None,
            None => match text {
                "group" => Some(RecordKind::Group),
                "let" => Some(RecordKind::Let),
                "param" => Some(RecordKind::Param),
                "define" => Some(RecordKind::Define),
                "for" => Some(RecordKind::For),
                "if" => Some(RecordKind::If),
                "else" => Some(RecordKind::Else),
                "require" => Some(RecordKind::Require),
                _ => None,
            },
        }
    }

    /// Whether a record of this kind opens a body scope, which the root does too. Section 10.2.
    pub fn opens_scope(&self) -> bool {
        matches!(self, RecordKind::Group | RecordKind::Define | RecordKind::Section(_))
    }

    /// `For`, `If` and `Else`: "transparent to the names of blocks, groups and definitions, and scopes for the `Let`
    /// records directly inside them". Section 10.2.
    pub fn is_control(&self) -> bool {
        matches!(self, RecordKind::For | RecordKind::If | RecordKind::Else)
    }

    /// Whether a record of this kind may stand under `parent`, the kind of an existing record or None for the root: the
    /// rows of `BadParent` in 10.2.
    pub fn may_stand_under(&self, parent: Option<&RecordKind>) -> bool {
        match (self, parent) {
            (
                _,
                Some(RecordKind::Let | RecordKind::Param | RecordKind::Require | RecordKind::Defaults(_)),
            ) => false,
            (RecordKind::Else, parent) => matches!(parent, Some(RecordKind::If)),
            (RecordKind::Section(_), parent) => matches!(parent, Some(RecordKind::Define)),
            _ => true,
        }
    }
}

impl Serialize for RecordKind {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_text())
    }
}

impl<'de> Deserialize<'de> for RecordKind {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<RecordKind, D::Error> {
        let text = String::deserialize(d)?;
        RecordKind::from_text(&text).ok_or_else(|| de::Error::custom("not a record kind"))
    }
}

/// The longest name, in characters (10.2). Names are ASCII, so these are bytes too.
pub const MAX_NAME: usize = 64;

/// The lexical rule for names: "1 to 64 characters matching `[A-Za-z_][A-Za-z0-9_]*`". Section 10.2.
pub fn is_name(text: &str) -> bool {
    text.len() <= MAX_NAME
        && text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The rule for field keys: an identifier or a record id as spelled in 9.1, at most 64 bytes. Section 10.2.
pub fn is_field_key(text: &str) -> bool {
    is_name(text) || RecordId::parse_spelled(text).is_some()
}

/// The fixed field keys of the table of 2.6, for the records whose fields are not the parameters of a kind. The parser,
/// the printer, the importer, the builder and the engine all spell them from here.
pub mod keys {
    /// `Let`: the value.
    pub const VALUE: &str = "value";
    /// `Let`, a function: the argument names (syntax).
    pub const ARGS: &str = "args";
    /// `Param`: a `type` production (syntax).
    pub const TYPE: &str = "type";
    /// `Param`.
    pub const DEFAULT: &str = "default";
    /// `Param`.
    pub const STEP: &str = "step";
    /// `Param`.
    pub const SOFT: &str = "soft";
    /// `Param`.
    pub const CHOICES: &str = "choices";
    /// `Param`.
    pub const ANY: &str = "any";
    /// `Param`.
    pub const DOC: &str = "doc";
    /// `Param`. The table of 2.6 leaves it out; 9.2 gives it with the others.
    pub const HANDED: &str = "handed";
    /// `Define`: a word.
    pub const CLASS: &str = "class";
    /// `Define`: a word.
    pub const HOST: &str = "host";
    /// `For`: the loop variable's name (syntax).
    pub const VAR: &str = "var";
    /// `For`: the range or the list.
    pub const IN: &str = "in";
    /// `If` and `Require`.
    pub const COND: &str = "cond";
    /// `Require`.
    pub const MESSAGE: &str = "message";
}

/// `by`: the writer guards compare and undo puts back. `touched`: the change that last really wrote it; never put
/// back (10.2)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub by: ChangeId,
    pub touched: ChangeId,
}

impl Slot {
    /// A slot as an ordinary write of `change` leaves it.
    pub fn written(change: ChangeId) -> Slot {
        Slot { by: change, touched: change }
    }
}

/// None: reset to the default
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub value: Option<ExprSrc>,
    pub slot: Slot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Writers {
    pub name: Slot,
    pub place: Slot,
    pub live: Slot,
    pub note: Slot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: RecordId,
    pub parent: Option<RecordId>,
    pub kind: RecordKind,
    pub name: Option<Sym>,
    /// parameters and relation clauses alike
    pub fields: BTreeMap<Sym, Field>,
    /// the comment attached to the statement
    pub note: Option<String>,
    /// tombstone
    pub deleted: bool,
    /// who last set the name, the position, the deleted flag, the note
    pub by: Writers,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub id: DocId,
    pub seq: u64,
    pub records: BTreeMap<RecordId, Record>,
    /// the children of each parent, in order, tombstones included
    pub order: BTreeMap<Option<RecordId>, Vec<RecordId>>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PathStep {
    Record(RecordId),
    Iter(RecordId, i64),
    Arm(RecordId, bool),
    Child(Sym),
}

impl Document {
    /// A document with no records, which no change has been applied to.
    pub fn new(id: DocId) -> Document {
        Document {
            id,
            seq: 0,
            records: BTreeMap::new(),
            order: BTreeMap::new(),
        }
    }

    /// The children of a record, or of the root for None, in order, tombstones included.
    pub fn children(&self, parent: Option<RecordId>) -> &[RecordId] {
        self.order.get(&parent).map_or(&[], Vec::as_slice)
    }

    /// The records above this one, nearest first. It ends at the root, and at the latest after as many steps as there
    /// are records, whatever a damaged file holds.
    pub fn ancestors(&self, id: RecordId) -> impl Iterator<Item = &Record> + '_ {
        let parent = |record: &Record| record.parent.and_then(|p| self.records.get(&p));
        std::iter::successors(self.records.get(&id).and_then(parent), move |record| parent(record))
            .take(self.records.len())
    }

    /// Whether some record above this one is deleted, which hides this one whatever its own flag says. Section 10.2.
    pub fn is_hidden(&self, id: RecordId) -> bool {
        self.ancestors(id).any(|record| record.deleted)
    }

    /// "A record is live when its own flag and every ancestor's flag are clear." Section 10.2.
    pub fn is_live(&self, id: RecordId) -> bool {
        self.records.get(&id).is_some_and(|record| !record.deleted) && !self.is_hidden(id)
    }

    /// The scope a record's name lives in: the record that opens it, or None for the root's. For a `Let` directly inside
    /// a `For`, `If` or `Else` that is the control record, which holds nothing but such `Let`s; for everything else it is
    /// the nearest `Group`, `Define` or `Section` above. Section 10.2.
    pub fn scope_of(&self, id: RecordId) -> Option<RecordId> {
        let is_let = self.records.get(&id).is_some_and(|record| record.kind == RecordKind::Let);
        if let Some(parent) = self.ancestors(id).next().filter(|parent| is_let && parent.kind.is_control()) {
            return Some(parent.id);
        }
        self.ancestors(id).find(|above| above.kind.opens_scope()).map(|above| above.id)
    }

    /// A record and everything under it that its own flag and the flags between do not hide, in document order. The
    /// record itself counts whatever hides it from above; a deleted one yields nothing.
    pub fn visible_subtree(&self, id: RecordId) -> Vec<RecordId> {
        let mut found = Vec::new();
        let mut stack = vec![id];
        while let Some(next) = stack.pop() {
            if found.len() < self.records.len() && self.records.get(&next).is_some_and(|record| !record.deleted) {
                found.push(next);
                stack.extend(self.children(Some(next)).iter().rev());
            }
        }
        found
    }

    /// Checks what every `apply` keeps true: `order` and `records` agree, the tree has no cycle, names and field keys
    /// are well formed, and no two live records of one scope share a name. The text of the error names the first
    /// breach. A document read from a file is checked with this before anything trusts it. Section 10.7, case 8.
    pub fn check(&self) -> Result<(), String> {
        let mut placed = BTreeSet::new();
        for (parent, children) in &self.order {
            if children.is_empty() {
                return Err(format!("{parent:?} has an empty list of children"));
            }
            for child in children {
                if self.records.get(child).is_none_or(|record| record.parent != *parent) {
                    return Err(format!("{child:?} is listed under {parent:?}, which is not its parent"));
                }
                if !placed.insert(*child) {
                    return Err(format!("{child:?} is listed twice"));
                }
            }
        }
        let mut names = BTreeSet::new();
        for (id, record) in &self.records {
            if *id != record.id || !placed.contains(id) {
                return Err(format!("{id:?} is not in the order"));
            }
            let parent = match record.parent {
                Some(parent) => match self.records.get(&parent) {
                    Some(above) => Some(&above.kind),
                    None => return Err(format!("{id:?} has a parent that does not exist")),
                },
                None => None,
            };
            if !record.kind.may_stand_under(parent) {
                return Err(format!("{id:?} may not stand under its parent"));
            }
            if self.ancestors(*id).any(|above| above.id == *id) {
                return Err(format!("{id:?} is its own ancestor"));
            }
            if let Some(key) = record.fields.keys().find(|key| !is_field_key(key)) {
                return Err(format!("{id:?} has the malformed field key {key:?}"));
            }
            if let Some(name) = &record.name {
                if !is_name(name) {
                    return Err(format!("{id:?} has the malformed name {name:?}"));
                }
                if self.is_live(*id) && !names.insert((self.scope_of(*id), name)) {
                    return Err(format!("{id:?} shares the name {name:?} with another live record of its scope"));
                }
            }
        }
        Ok(())
    }
}
