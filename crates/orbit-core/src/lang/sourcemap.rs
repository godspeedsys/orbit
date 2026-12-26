//! Work package: Language. Implements `Span` and `SourceMap` of 2.8.

use std::collections::BTreeMap;

use crate::ids::{Loc, RecordId, Sym};
use crate::lang::expr::lexer::ByteSpan;

/// bytes in the file
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub file: Sym,
    /// from 1
    pub line: u32,
    /// from 1, in characters
    pub col: u32,
    pub start: u32,
    pub end: u32,
}

/// Where the records of a text stand in it.
///
/// `lang::parse` knows neither the file's name nor the records' ids. Its map has an empty `file`, and it names each
/// record by its place: `RecordId(n)` is the n-th record of the text from 1, a record before its children, which is the
/// order of `TextBase.idmap`. `RecordId::NIL` stands for the file itself. [`SourceMap::rekey`] puts in the real ones.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SourceMap {
    /// the whole statement, comment included
    pub statements: BTreeMap<RecordId, Span>,
    /// the field, and one span per token of its canonical form
    ///
    /// The span is what a new text of the field replaces: `key: value` in a body, `word value` for a clause and for the
    /// `in` and `as` of a definition, and the value alone where the grammar gives the field a place of its own (the value
    /// of a `let`, the type and the default of a `param`, a condition). The canonical form keeps the author's tokens and
    /// changes only names and white space; the brackets that `through a, b` leaves out have empty spans.
    ///
    /// The empty field name holds the tokens and the comments of the whole statement. It is there only for a statement
    /// that a diagnostic points into outside its fields; see [`SourceMap::locate`].
    pub fields: BTreeMap<(RecordId, Sym), (Span, Vec<Span>)>,
    /// the name token of each named statement
    pub names: BTreeMap<RecordId, Span>,
    /// every token that resolved to that record (3.1)
    pub refs: BTreeMap<RecordId, Vec<Span>>,
    /// The line and column behind a token, by the byte it ends at, where they are not those of its start and its length
    /// in bytes: it has letters outside ASCII, or is a path that goes over a line end.
    pub(crate) ends: BTreeMap<u32, (u32, u32)>,
}

impl SourceMap {
    /// The place a `Loc` means in the text: its tokens, else its field, else its statement. An empty token range is the
    /// place behind the token before it. Section 2.8.
    pub fn locate(&self, at: &Loc) -> Option<Span> {
        let statement = self.statements.get(&at.record);
        let field = at.field.clone().unwrap_or_else(|| "".into());
        let Some((whole, tokens)) = self.fields.get(&(at.record, field)) else {
            return statement.cloned();
        };
        let Some((from, to)) = at.tokens else {
            return Some(whole.clone());
        };
        let (from, to) = (from as usize, to as usize);
        if from < to {
            let first = tokens.get(from)?;
            let last = tokens.get(to - 1).or(tokens.last())?;
            let mut span = first.clone();
            span.end = last.end.max(first.end);
            return Some(span);
        }
        match from.checked_sub(1).and_then(|i| tokens.get(i)) {
            Some(before) => {
                let plain = (before.line, before.col + (before.end - before.start));
                // The end of nothing is where it begins.
                let odd = self
                    .ends
                    .get(&before.end)
                    .filter(|_| before.end > before.start);
                let (line, col) = odd.copied().unwrap_or(plain);
                Some(Span {
                    line,
                    col,
                    start: before.end,
                    ..before.clone()
                })
            }
            None => Some(Span {
                end: whole.start,
                ..whole.clone()
            }),
        }
    }

    /// The same map for a file of that name whose records have the ids `ids` gives. An entry whose record `ids` does not
    /// know is left out. References are ids already and stay as they are.
    pub fn rekey(&self, file: &str, ids: &dyn Fn(RecordId) -> Option<RecordId>) -> SourceMap {
        let file: Sym = file.into();
        let span = |s: &Span| Span {
            file: file.clone(),
            ..s.clone()
        };
        let spans = |v: &[Span]| v.iter().map(span).collect::<Vec<_>>();
        let by_id = |m: &BTreeMap<RecordId, Span>| {
            m.iter()
                .filter_map(|(id, s)| Some((ids(*id)?, span(s))))
                .collect()
        };
        SourceMap {
            statements: by_id(&self.statements),
            names: by_id(&self.names),
            fields: self
                .fields
                .iter()
                .filter_map(|((id, key), (s, t))| {
                    Some(((ids(*id)?, key.clone()), (span(s), spans(t))))
                })
                .collect(),
            refs: self.refs.iter().map(|(id, v)| (*id, spans(v))).collect(),
            ends: self.ends.clone(),
        }
    }
}

/// Finds lines and columns.
pub(crate) struct Lines<'t> {
    text: &'t str,
    starts: Vec<u32>,
    ascii: bool,
}

impl<'t> Lines<'t> {
    pub fn new(text: &'t str) -> Lines<'t> {
        let after = |(i, _): (usize, &str)| u32::try_from(i + 1).unwrap_or(u32::MAX);
        Lines {
            text,
            starts: std::iter::once(0)
                .chain(text.match_indices('\n').map(after))
                .collect(),
            ascii: text.is_ascii(),
        }
    }

    /// The entry of `SourceMap::ends` for a token, when it needs one.
    pub fn odd_end(&self, at: ByteSpan) -> Option<(u32, (u32, u32))> {
        // Most tokens need no more than this look.
        let text = at.of(self.text);
        if text.is_ascii() && !text.contains('\n') {
            return None;
        }
        let end = self.span(ByteSpan {
            start: at.end,
            end: at.end,
        });
        Some((at.end, (end.line, end.col)))
    }

    pub fn span(&self, at: ByteSpan) -> Span {
        let line = self.starts.partition_point(|s| *s <= at.start);
        let start = line
            .checked_sub(1)
            .and_then(|l| self.starts.get(l))
            .copied()
            .unwrap_or(0);
        let col = if self.ascii {
            (at.start - start) as usize
        } else {
            let before = self.text.get(start as usize..at.start as usize);
            before
                .unwrap_or("")
                .chars()
                .filter(|c| *c != '\u{feff}')
                .count()
        };
        Span {
            file: "".into(),
            line: u32::try_from(line).unwrap_or(u32::MAX),
            col: u32::try_from(col + 1).unwrap_or(u32::MAX),
            start: at.start,
            end: at.end,
        }
    }
}
