//! Work package: Language. The syntax tree of 9.2: one node per production, with source spans and the comments of 9.1.

use std::sync::Arc;

use crate::expr::Expr;
use crate::ids::{RecordId, Sym};
use crate::kinds::RelWord;
use crate::lang::expr::lexer::{ByteSpan, Comment};
use crate::lang::expr::parse::{Marks, Source};

/// The syntax tree of one file: the statements of 9.2 in source order. Its contents are the Language package's own; every
/// other crate and package reads a `Document`.
#[derive(Clone, Debug, PartialEq)]
pub struct Ast {
    /// The first line of an exported text, `//! orbit doc=…` (10.4). It is no statement's comment.
    pub header: Option<Comment>,
    /// The items of the file. Its span is the whole text.
    pub body: Body,
    /// How many records the text describes: their provisional ids are `1..=records` (see `SourceMap`).
    pub records: u32,
}

impl Ast {
    /// The document id of the header line, as it is written there.
    pub fn doc_id(&self) -> Option<&str> {
        self.header.as_ref().and_then(|c| doc_id(&c.text))
    }

    /// Every item, an item before those in its body: the order of the provisional ids, in which the `else` of an `if`
    /// has one too.
    pub fn items(&self) -> Vec<&Item> {
        let mut out = Vec::new();
        collect(&self.body, &mut out);
        out
    }
}

fn collect<'a>(body: &'a Body, out: &mut Vec<&'a Item>) {
    for item in body.items() {
        out.push(item);
        for body in item.stmt.bodies() {
            collect(body, out);
        }
    }
}

/// The id in the text of a `//! orbit doc=…` comment.
pub(crate) fn doc_id(comment: &str) -> Option<&str> {
    comment.strip_prefix("! orbit doc=").map(str::trim)
}

/// What stands between two braces, or in the file.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Body {
    /// The braces included.
    pub span: ByteSpan,
    /// A comment behind the `{`, on its line.
    pub open: Option<Comment>,
    pub entries: Vec<Entry>,
    /// The comments behind the last entry. They belong to the body's owner.
    pub end: Vec<Comment>,
}

impl Body {
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.entries.iter().filter_map(|e| match e {
            Entry::Item(item) => Some(item),
            Entry::Field(_) => None,
        })
    }

    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        self.entries.iter().filter_map(|e| match e {
            Entry::Field(field) => Some(field),
            Entry::Item(_) => None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Field(Field),
    Item(Item),
}

/// The comments and blank lines round a statement or a field.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Trivia {
    /// The comments above it, back to the entry before it. Each knows how many blank lines stand above it.
    pub leading: Vec<Comment>,
    /// Blank lines between the last leading comment, or the entry before, and the statement.
    pub blank: u32,
    /// Comments between its tokens.
    pub inner: Vec<Comment>,
    /// A comment behind it on its last line.
    pub trailing: Option<Comment>,
}

impl Trivia {
    /// The leading comments that stand directly above: no blank line separates them from the statement or each other.
    pub fn attached(&self) -> &[Comment] {
        if self.blank > 0 {
            return &[];
        }
        let from = self.leading.iter().rposition(|c| c.blank > 0).unwrap_or(0);
        self.leading.get(from..).unwrap_or(&[])
    }

    /// The leading comments above those: they stand free, between two statements.
    pub fn detached(&self) -> &[Comment] {
        let rest = self.leading.len() - self.attached().len();
        self.leading.get(..rest).unwrap_or(&[])
    }

    /// The text of `Record.note`: the comments directly above, inside and behind the statement, a line each (9.1).
    pub fn note(&self) -> Option<String> {
        let lines: Vec<&str> = self
            .attached()
            .iter()
            .chain(&self.inner)
            .chain(&self.trailing)
            .map(|c| c.text.strip_prefix(' ').unwrap_or(&c.text))
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// A statement or a section: one record.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Its place in the text, not the id of a record of any document (see `SourceMap`).
    pub id: RecordId,
    /// From its first word to its last token.
    pub span: ByteSpan,
    pub trivia: Trivia,
    pub stmt: Stmt,
}

/// `key: value` in a body.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub key: Name,
    pub value: Source,
    pub span: ByteSpan,
    pub trivia: Trivia,
}

/// A name, or the `@id` that stands for one: the printer writes ids where a name would not be read back (2.4).
#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    /// The word as it is written; for an id, with its `@`.
    pub text: Sym,
    pub id: Option<RecordId>,
    pub span: ByteSpan,
}

/// A relation clause: the field of the same name.
#[derive(Clone, Debug, PartialEq)]
pub struct Clause {
    pub word: RelWord,
    pub value: Source,
    pub span: ByteSpan,
}

/// The `type` production.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeSource {
    pub ty: TypeExpr,
    pub span: ByteSpan,
    /// The token ranges in its bounds count from the first of these.
    pub tokens: Vec<ByteSpan>,
    pub marks: Marks,
}

/// The arguments of a function.
#[derive(Clone, Debug, PartialEq)]
pub struct Args {
    pub names: Vec<Name>,
    /// The parentheses included.
    pub span: ByteSpan,
    /// One span per token of the canonical form: the names and the commas between them.
    pub tokens: Vec<ByteSpan>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeExpr {
    /// `Length`, `Length(40cm..2.4m)`, `Block(wall)`, or a word of an enum. The second bound is there for a range.
    Name(Sym, Option<(Expr, Option<Expr>)>),
    List(Box<TypeExpr>),
    Tuple(Vec<TypeExpr>),
    /// `left | right`, `Path | auto`: two or more
    Either(Vec<TypeExpr>),
    /// Text that is no type.
    Invalid(Arc<str>),
}

/// The `else` of an `if`: a record of its own (2.6).
#[derive(Clone, Debug, PartialEq)]
pub struct Else {
    pub id: RecordId,
    pub span: ByteSpan,
    pub trivia: Trivia,
    /// For `else if`, the body holds that `if` alone and has no braces.
    pub body: Body,
    pub chained: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Let {
        name: Name,
        /// The arguments of a function.
        args: Option<Args>,
        value: Source,
    },
    Param {
        name: Name,
        ty: TypeSource,
        default: Option<Source>,
        body: Option<Body>,
    },
    Define {
        name: Name,
        /// The word after `in`.
        host: Option<Name>,
        /// The word after `as`.
        class: Option<Name>,
        body: Body,
    },
    For {
        var: Name,
        over: Source,
        body: Body,
    },
    If {
        cond: Source,
        then: Body,
        otherwise: Option<Box<Else>>,
    },
    Require {
        cond: Source,
        message: Option<Source>,
    },
    Defaults {
        kind: Name,
        body: Body,
    },
    /// `group` is written as a block too.
    Block {
        kind: Name,
        name: Option<Name>,
        clauses: Vec<Clause>,
        body: Option<Body>,
    },
    Section {
        word: Sym,
        name: Option<Name>,
        body: Body,
    },
    /// A statement that does not parse, kept as it is written (10.4).
    Invalid(Arc<str>),
}

impl Stmt {
    /// The bodies of the statement in source order, that of an `else` last.
    pub fn bodies(&self) -> Vec<&Body> {
        match self {
            Stmt::Param { body, .. } | Stmt::Block { body, .. } => body.iter().collect(),
            Stmt::Define { body, .. }
            | Stmt::For { body, .. }
            | Stmt::Defaults { body, .. }
            | Stmt::Section { body, .. } => vec![body],
            Stmt::If {
                then, otherwise, ..
            } => std::iter::once(then)
                .chain(otherwise.iter().map(|e| &e.body))
                .collect(),
            Stmt::Let { .. } | Stmt::Require { .. } | Stmt::Invalid(_) => Vec::new(),
        }
    }

    /// The name the statement declares.
    pub fn name(&self) -> Option<&Name> {
        match self {
            Stmt::Let { name, .. } | Stmt::Param { name, .. } | Stmt::Define { name, .. } => {
                Some(name)
            }
            Stmt::Block { name, .. } | Stmt::Section { name, .. } => name.as_ref(),
            _ => None,
        }
    }

    /// Statements may stand in the body of this one: that of a `group`, a `define`, a `for`, an `if` or a section (9.2).
    pub(crate) fn nests(&self) -> bool {
        match self {
            Stmt::Block { kind, .. } => &*kind.text == "group",
            Stmt::Param { .. } | Stmt::Defaults { .. } => false,
            _ => true,
        }
    }
}
