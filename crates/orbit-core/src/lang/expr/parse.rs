//! Work package: foundation. Implements the expression grammar of 9.2, from `expr` down.
//!
//! [`Parser`] holds the token stream for the statement parser too (`lang/parser.rs`). A mistake inside a value ends with
//! that value: it becomes a `Node::Invalid` that holds its text, and the parser goes on behind it.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::diag::{codes, Diag, Severity};
use crate::expr::{BinOp, Callee, Expr, Node, RefPath, RefRoot, Step, UnOp};
use crate::ids::{Loc, RecordId, Sym};
use crate::kinds::RelWord;
use crate::lang::expr::lexer::{lex, lex_value, ByteSpan, Comment, Lexed, Problem, Tok, Token, P};
use crate::value::{TextPart, Value};

/// The name of the method that stands for an index into a computed value: `f(x)[0]` is the method `[]` of `f(x)` with one
/// argument. The tree has steps only on references; `Expr::member` of the builder reads a member of a computed value as a
/// method without arguments, and this is the same convention for an index.
pub const INDEX_METHOD: &str = "[]";

/// How deep parentheses, brackets, conditions and calls may nest, so that no text can exhaust the stack.
const MAX_NEST: u32 = 64;
/// How many operators and method calls one value may chain: each adds one level to its tree.
const MAX_CHAIN: u32 = 400;
/// How many missing `{` of one file are put where they belong.
const MAX_MISSING: usize = 64;

/// The words that cannot be written as names (3.1 rule 6).
pub const RESERVED: &[&str] = &[
    "self", "host", "parent", "view", "true", "false", "if", "then", "else", "for", "in", "and",
    "or", "not", "auto", "none",
];

/// The relation words of 9.2, in the order of its `clause` production.
pub const RELATIONS: &[(&str, RelWord)] = &[
    ("from", RelWord::From),
    ("to", RelWord::To),
    ("on", RelWord::On),
    ("in", RelWord::In),
    ("against", RelWord::Against),
    ("at", RelWord::At),
    ("along", RelWord::Along),
    ("under", RelWord::Under),
    ("joins", RelWord::Joins),
    ("within", RelWord::Within),
    ("facing", RelWord::Facing),
    ("rotated", RelWord::Rotated),
    ("of", RelWord::Of),
    ("through", RelWord::Through),
];

/// The relation a word names.
pub fn relation(word: &str) -> Option<RelWord> {
    RELATIONS.iter().find(|(w, _)| *w == word).map(|(_, r)| *r)
}

/// The word of a relation, which is also the name of its field.
pub fn relation_word(rel: RelWord) -> &'static str {
    RELATIONS
        .iter()
        .find(|(_, r)| *r == rel)
        .map_or("", |(w, _)| *w)
}

/// An expression as it stands in a text.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// Its token ranges count from the first of `tokens`.
    pub expr: Expr,
    /// The text of the expression.
    pub span: ByteSpan,
    /// One span per token of the canonical form. The brackets that `through a, b` leaves out are tokens of its list
    /// `[a, b]` and have empty spans.
    pub tokens: Vec<ByteSpan>,
    pub marks: Marks,
}

/// The tokens of a canonical form that do not stand in the text as they should, by their place among the others: the
/// brackets of `through a, b`, and what the parser read a mistake as.
pub type Marks = BTreeMap<usize, P>;

/// What was read of a value, or its text when that does not parse; its whole span; and its tokens.
pub type Region<T> = (Result<T, Arc<str>>, ByteSpan, (Vec<ByteSpan>, Marks));

/// A correction the parser went on with, which its tokens take part in.
#[derive(Clone, Copy)]
enum Mend {
    /// The token stands there for nothing: `[1, 2,]`.
    Drop,
    /// This is missing before the token.
    Insert(P),
    /// The token should be this one: `=` for `==`.
    Write(P),
}

struct Mended {
    at: usize,
    mend: Mend,
    /// The first token whose place it moves, and how far it and the mends before it move that.
    from: usize,
    shift: i64,
}

/// Parses the text of one expression: source, or the stored canonical form in which references are `@<record id>`. Text
/// that does not parse becomes a `Node::Invalid` that holds it, with the diagnostic that says why. Names are left as
/// `RefRoot::Missing` for `resolve`. Sections 2.4 and 9.2; 15.2 item 7.
///
/// The text is not in a file, so a line end is white space, and a diagnostic points at tokens of the nil record: the
/// caller knows whose field it is.
pub fn parse_expr(text: &str) -> (Expr, Vec<Diag>) {
    let mut p = Parser::of_value(text);
    let source = p.value(Stops::default(), "a value");
    let diags = p.diags(&source.tokens);
    (source.expr, diags)
}

/// An error without a place or a fix.
pub(crate) fn error(code: &'static str, message: String) -> Diag {
    Diag {
        code,
        severity: Severity::Error,
        subject: None,
        at: None,
        message,
        notes: Vec::new(),
        fixes: Vec::new(),
    }
}

/// The tokens a span touches. A span between two tokens, or behind the last, gives the empty range at that place.
pub(crate) fn token_range(tokens: &[ByteSpan], span: ByteSpan) -> (u32, u32) {
    let index = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let start = tokens.partition_point(|t| t.end <= span.start);
    let end = tokens.partition_point(|t| t.start < span.end);
    (index(start), index(end.max(start)))
}

/// The parser gave up on what it was reading. The problem has been recorded.
#[derive(Debug)]
pub(crate) struct Fail;
pub(crate) type Parsed<T> = Result<T, Fail>;

/// What may follow a value, besides the end of its line and the `}` of the body it stands in.
#[derive(Clone, Copy, Default)]
pub(crate) struct Stops {
    pub comma: bool,
    /// the `{` of a body
    pub brace: bool,
    /// a relation word: the next clause
    pub relation: bool,
    /// the `=` of a default
    pub assign: bool,
}

pub(crate) struct Parser<'t> {
    pub text: &'t str,
    pub toks: Vec<Token>,
    pub comments: Vec<(u32, Comment)>,
    pub problems: Vec<Problem>,
    /// How many of `problems` the lexer found.
    lexed: usize,
    pub pos: usize,
    /// Line ends separate statements. Off for the text of one expression.
    pub lines: bool,
    /// The line end before this token does not count: the statement or value began there.
    pub first: usize,
    /// Where the statement, field or clause being read begins: a lexical problem since then explains a parse error.
    pub unit: usize,
    /// The open parentheses, brackets and record braces of the value being read.
    open: Vec<usize>,
    /// The token the ranges of the value being read count from. For the list of a `through` clause it is the bracket
    /// that is not written: one less than the first token, and it may be -1.
    base: i64,
    /// The corrections in the value being read, in the order of the text.
    mends: Vec<Mended>,
    nest: u32,
    chain: u32,
    /// A value that runs over a line end has been reported.
    split: bool,
    /// The value being read stands before a body: a `{` outside brackets begins that body and not a record.
    head: bool,
    /// Where the parser last gave up: what follows on that line may be a consequence.
    broken: Option<usize>,
    /// The last entry was a field outside the body of a block, and has been reported: so are the ones that follow it.
    pub astray: bool,
    /// For each `{`, where its body ends and whether a `}` stands there. The key of a `{` that is missing before token
    /// `i` is `toks.len() + i`.
    pub braces: BTreeMap<usize, (usize, bool)>,
    /// The `}` that close nothing.
    strays: Vec<usize>,
    /// Where a `{` is missing.
    missing: Vec<usize>,
    /// How many of `comments` have a place in the tree.
    pub used: usize,
    /// The comments inside the statement or field being read.
    pub inner: Vec<Comment>,
    /// How deep the statement being read is nested.
    pub depth: u32,
}

impl<'t> Parser<'t> {
    pub fn new(text: &'t str) -> Parser<'t> {
        Parser::read(text, lex(text))
    }

    /// A parser for the text of one field, in which line ends mean nothing.
    pub fn of_value(text: &'t str) -> Parser<'t> {
        let mut p = Parser::read(text, lex_value(text));
        p.lines = false;
        p
    }

    /// The problems of a text that is one value of these tokens.
    pub fn diags(&mut self, tokens: &[ByteSpan]) -> Vec<Diag> {
        self.problems.sort_by_key(|q| q.span);
        let one = |q: &Problem| {
            let mut diag = error(q.code, q.message.clone());
            diag.at = Some(Loc {
                record: RecordId::NIL,
                field: None,
                tokens: Some(token_range(tokens, q.span)),
            });
            diag
        };
        self.problems.iter().map(one).collect()
    }

    fn read(text: &'t str, lexed: Lexed) -> Parser<'t> {
        let Lexed {
            tokens,
            comments,
            problems,
        } = lexed;
        let (braces, strays) = match_braces(&tokens, &[]);
        Parser {
            text,
            toks: tokens,
            comments,
            lexed: problems.len(),
            problems,
            pos: 0,
            lines: true,
            first: 0,
            unit: 0,
            open: Vec::new(),
            base: 0,
            mends: Vec::new(),
            nest: 0,
            chain: 0,
            split: false,
            head: false,
            broken: None,
            astray: false,
            braces,
            strays,
            missing: Vec::new(),
            used: 0,
            inner: Vec::new(),
            depth: 0,
        }
    }

    // ---- Tokens ----

    /// The token `ahead` of the next one, whatever line it is on.
    pub fn raw(&self, ahead: usize) -> Option<&Tok> {
        self.toks.get(self.pos + ahead).map(|t| &t.tok)
    }

    /// The token `ahead` of the next one, when it is on the same line.
    fn beside(&self, ahead: usize) -> Option<&Tok> {
        let t = self.toks.get(self.pos + ahead)?;
        (!t.first).then_some(&t.tok)
    }

    pub fn is_raw(&self, ahead: usize, p: P) -> bool {
        self.raw(ahead) == Some(&Tok::Punct(p))
    }

    pub fn raw_word(&self, ahead: usize) -> Option<&Sym> {
        match self.raw(ahead) {
            Some(Tok::Ident(w)) => Some(w),
            _ => None,
        }
    }

    /// The statement or value ends here: at the end of the text, or of a line outside brackets.
    pub fn at_end(&self) -> bool {
        match self.toks.get(self.pos) {
            None => true,
            Some(t) => self.lines && t.first && self.open.is_empty() && self.pos > self.first,
        }
    }

    /// The next token of this line.
    pub fn peek(&self) -> Option<&Tok> {
        if self.at_end() {
            None
        } else {
            self.raw(0)
        }
    }

    pub fn is(&self, p: P) -> bool {
        self.peek() == Some(&Tok::Punct(p))
    }

    pub fn is_word(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(w)) if &**w == word)
    }

    pub fn eat(&mut self, p: P) -> bool {
        let found = self.is(p);
        if found {
            self.pos += 1;
        }
        found
    }

    pub fn eat_word(&mut self, word: &str) -> bool {
        let found = self.is_word(word);
        if found {
            self.pos += 1;
        }
        found
    }

    pub fn span_at(&self, i: usize) -> ByteSpan {
        match self.toks.get(i) {
            Some(t) => t.span,
            None => ByteSpan::new(self.text.len(), self.text.len()),
        }
    }

    /// The span of the tokens `from..to`; when there are none, the empty span behind the token before them.
    pub fn span_of(&self, from: usize, to: usize) -> ByteSpan {
        if to > from {
            self.span_at(from).to(self.span_at(to - 1))
        } else {
            let end = match from.checked_sub(1).and_then(|i| self.toks.get(i)) {
                Some(t) => t.span.end as usize,
                None => 0,
            };
            ByteSpan::new(end, end)
        }
    }

    pub fn spans(&self, from: usize, to: usize) -> Vec<ByteSpan> {
        let toks = self.toks.get(from..to).unwrap_or(&[]);
        toks.iter().map(|t| t.span).collect()
    }

    fn mend(&mut self, at: usize, mend: Mend) {
        let (from, by) = match mend {
            Mend::Drop => (at + 1, -1),
            Mend::Insert(_) => (at, 1),
            Mend::Write(_) => (at, 0),
        };
        let shift = self.mends.last().map_or(0, |m| m.shift) + by;
        self.mends.push(Mended {
            at,
            mend,
            from,
            shift,
        });
    }

    /// The parser begins to read another field: what it mended before is none of its business.
    pub fn unmended(&mut self) {
        self.mends.clear();
    }

    /// The tokens `from..to` as the canonical form has them.
    pub fn mended(&self, from: usize, to: usize) -> (Vec<ByteSpan>, Marks) {
        let mut spans = Vec::with_capacity(to.saturating_sub(from));
        let mut marks = Marks::new();
        let first = self.mends.partition_point(|m| m.at < from);
        let mut mends = self.mends.iter().skip(first).peekable();
        for i in from..to {
            let mut kept = true;
            while let Some(m) = mends.next_if(|m| m.at == i) {
                match m.mend {
                    Mend::Drop => kept = false,
                    Mend::Write(p) => {
                        marks.insert(spans.len(), p);
                    }
                    Mend::Insert(p) => {
                        marks.insert(spans.len(), p);
                        spans.push(self.span_of(i, i));
                    }
                }
            }
            if kept {
                spans.push(self.span_at(i));
            }
        }
        (spans, marks)
    }

    /// The place of the next token; behind the last token when the line ends here.
    pub fn here(&self) -> ByteSpan {
        if !self.at_end() {
            return self.span_at(self.pos);
        }
        self.span_of(self.pos, self.pos)
    }

    /// What stands at the next token, for a message.
    pub fn found(&self) -> String {
        if self.pos >= self.toks.len() {
            return "the end of the text".into();
        }
        if self.at_end() {
            return "the end of the line".into();
        }
        let text = self.span_at(self.pos).of(self.text);
        match text.char_indices().nth(40) {
            Some((cut, _)) => format!("`{}…`", text.get(..cut).unwrap_or("")),
            None => format!("`{text}`"),
        }
    }

    // ---- Problems ----

    /// Reports a mistake at the next token and gives up, unless a lexical problem in the same place explains it.
    pub fn fail<T>(&mut self, message: String) -> Parsed<T> {
        let span = self.here();
        let from = self.span_at(self.unit).start;
        // The lexer's problems come first and are in order.
        let known = self.problems.get(..self.lexed).unwrap_or(&[]);
        let known = known
            .iter()
            .skip(known.partition_point(|q| q.span.start < from));
        let explained = known
            .take_while(|q| q.span.start <= span.end)
            .any(|q| q.hard);
        if !explained && !self.line_is_broken() {
            self.report(codes::E_PARSE, span, message, None);
        }
        self.broken = Some(self.pos);
        Err(Fail)
    }

    /// The parser gave up on this line already: a mistake found here now is taken for a consequence.
    pub fn line_is_broken(&self) -> bool {
        let Some(broken) = self.broken.filter(|b| *b <= self.pos) else {
            return false;
        };
        let since = self.toks.get(broken + 1..=self.pos).unwrap_or(&[]);
        !since.iter().any(|t| t.first)
    }

    /// A body begins here whose `{` is missing: what follows is a field on this line, or lines that are indented deeper
    /// than the statement and end at a `}` that closes nothing. Pairs the braces again as if it were there, and returns
    /// its key.
    pub fn missing_brace(&mut self) -> Option<usize> {
        let field =
            matches!(self.raw(0), Some(Tok::Ident(_) | Tok::Id(_))) && self.is_raw(1, P::Colon);
        let stray = self.strays.iter().any(|s| *s > self.pos);
        let indent = |i: usize| self.toks.get(i).map(|t| t.indent);
        let below = self.at_end() && stray && indent(self.pos) > indent(self.first);
        // Each costs a look at the whole file, and a file without any of its braces is not worth it.
        if self.missing.len() >= MAX_MISSING || !below && (self.at_end() || !field) {
            return None;
        }
        self.missing.push(self.pos);
        (self.braces, self.strays) = match_braces(&self.toks, &self.missing);
        Some(self.toks.len() + self.pos)
    }

    pub fn expected<T>(&mut self, what: &str) -> Parsed<T> {
        let found = self.found();
        self.fail(format!("expected {what}, found {found}"))
    }

    pub fn expect(&mut self, p: P, what: &str) -> Parsed<()> {
        if self.eat(p) {
            Ok(())
        } else {
            self.expected(what)
        }
    }

    /// Reports a mistake the parser reads past.
    pub fn report(
        &mut self,
        code: &'static str,
        span: ByteSpan,
        message: String,
        edit: Option<(ByteSpan, String)>,
    ) {
        self.problems.push(Problem {
            code,
            span,
            message,
            edit,
            hard: false,
        });
    }

    /// Gives up at the first token that is not part of the value, statement or clause that began at `start`, and says
    /// what text that was. The parser stands behind it.
    pub fn recover(&mut self, start: usize, stops: Stops) -> ByteSpan {
        let open = std::mem::take(&mut self.open);
        self.nest = 0;
        let mut from = self.pos;
        let mut unclosed = None;
        if let Some(opener) = open.first() {
            match self.closed(&open) {
                Some(after) => from = after,
                // Nothing closes it, so the lines below are not inside it.
                None => unclosed = Some(*opener),
            }
        }
        if let Some(opener) = unclosed {
            from = opener + 1;
        }
        // `on along …`: the value failed on the word that begins the next clause.
        let empty = self.pos == start;
        let mut i = from.max(start);
        let indent = self.toks.get(self.first).map_or(0, |t| t.indent);
        while let Some(t) = self.toks.get(i) {
            // Behind a bracket that nothing closes, the lines that are indented deeper were meant to be inside it.
            let inside = unclosed.is_some() && t.indent > indent;
            if self.lines && t.first && i > self.first && !inside && !self.continues(i, stops) {
                break;
            }
            match &t.tok {
                Tok::Punct(P::RBrace) => break,
                Tok::Punct(P::Comma)
                    if stops.comma && unclosed.is_none() && self.field_after(i) =>
                {
                    break
                }
                Tok::Punct(P::Assign) if stops.assign => break,
                Tok::Punct(P::LBrace) if stops.brace => break,
                Tok::Ident(_)
                    if stops.relation && (i > start || empty) && self.starts_clause(i) =>
                {
                    break
                }
                _ => {}
            }
            i = self.after(i, unclosed.is_some());
        }
        self.pos = i.max(start);
        self.span_of(start, self.pos)
    }

    /// The line that starts at `i` begins with a relation word and so belongs to the statement above, when that is what
    /// is being skipped.
    fn continues(&self, i: usize, stops: Stops) -> bool {
        self.starts_clause(i) && !stops.comma && !stops.relation
    }

    /// Behind the comma at `i` begins a field, or a line: it is not a comma inside the value that failed.
    fn field_after(&self, i: usize) -> bool {
        let next = self.toks.get(i + 1);
        next.is_none_or(|t| match t.tok {
            Tok::Ident(_) | Tok::Id(_) => {
                t.first
                    || matches!(
                        self.toks.get(i + 2).map(|t| &t.tok),
                        Some(Tok::Punct(P::Colon | P::Assign))
                    )
            }
            Tok::Punct(P::RBrace) => true,
            _ => t.first,
        })
    }

    /// The word at `i` begins a clause: it is a relation word, and neither a member (`tray1.at`) nor a label (`at: p`).
    fn starts_clause(&self, i: usize) -> bool {
        let is = |i: usize, p: P| self.toks.get(i).is_some_and(|t| t.tok == Tok::Punct(p));
        let word = matches!(self.toks.get(i).map(|t| &t.tok), Some(Tok::Ident(w)) if relation(w).is_some());
        word && !is(i + 1, P::Colon) && !i.checked_sub(1).is_some_and(|i| is(i, P::Dot))
    }

    /// The token behind `i`, or behind the bracket pair that `i` opens.
    fn after(&self, i: usize, flat: bool) -> usize {
        match self.toks.get(i).map(|t| &t.tok) {
            Some(Tok::Punct(P::LBrace)) => match self.braces.get(&i) {
                Some((end, closed)) => end + usize::from(*closed),
                None => i + 1,
            },
            Some(Tok::Punct(P::LParen | P::LBracket)) if !flat => {
                self.close_of(vec![i], i + 1).unwrap_or(i + 1)
            }
            _ => i + 1,
        }
    }

    /// Where the brackets in `open` have all been closed, looking on from the next token.
    fn closed(&self, open: &[usize]) -> Option<usize> {
        self.close_of(open.to_vec(), self.pos)
    }

    fn close_of(&self, mut open: Vec<usize>, from: usize) -> Option<usize> {
        for (i, t) in self.toks.iter().enumerate().skip(from) {
            let opener = match t.tok {
                Tok::Punct(P::LParen | P::LBracket | P::LBrace) => {
                    open.push(i);
                    continue;
                }
                Tok::Punct(P::RParen) => P::LParen,
                Tok::Punct(P::RBracket) => P::LBracket,
                Tok::Punct(P::RBrace) => P::LBrace,
                _ => continue,
            };
            let top = open.pop().and_then(|o| self.toks.get(o))?;
            if top.tok != Tok::Punct(opener) {
                return None;
            }
            if open.is_empty() {
                return Some(i + 1);
            }
        }
        None
    }

    // ---- Values ----

    /// Reads one expression and what may follow it. It never fails: text that is no expression becomes
    /// `Node::Invalid`, and the parser stands at the next stop.
    pub fn value(&mut self, stops: Stops, what: &str) -> Source {
        let start = self.pos;
        let (expr, span, (tokens, marks)) = self.region(stops, |p| match p.stored_invalid(stops) {
            Some(expr) => Ok(expr),
            None => p.stopped(stops, what),
        });
        Source {
            expr: expr.unwrap_or_else(|text| self.node(start, Node::Invalid(text))),
            span,
            tokens,
            marks,
        }
    }

    /// Reads one field's worth of text with `read`. When that fails the parser goes on at the next stop, and the text it
    /// passed over is returned instead.
    pub fn region<T>(
        &mut self,
        stops: Stops,
        read: impl FnOnce(&mut Self) -> Parsed<T>,
    ) -> Region<T> {
        let start = self.pos;
        self.base = start as i64;
        self.unmended();
        self.chain = 0;
        self.split = false;
        self.head = stops.brace;
        let read = read(self).map_err(|Fail| {
            let span = self.recover(start, stops);
            if stops.comma && self.is_raw(0, P::Comma) {
                // The next field has its own mistakes.
                self.broken = None;
            }
            self.base = start as i64;
            // The text is kept as it is written.
            self.unmended();
            Arc::from(span.of(self.text))
        });
        self.open.clear();
        self.nest = 0;
        (
            read,
            self.span_of(start, self.pos),
            self.mended(start, self.pos),
        )
    }

    /// `a, b, c` of a `through` clause: the list `[a, b, c]`. One expression alone is itself, which may be a list.
    pub fn listed(&mut self, stops: Stops, what: &str) -> Source {
        if !self.lists(stops) {
            return self.value(stops, what);
        }
        let start = self.pos;
        let mut item = stops;
        item.comma = true;
        let (list, span, (mut tokens, mut marks)) = self.region(stops, |p| {
            p.base = start as i64 - 1;
            let mut items = vec![p.stopped(item, what)?];
            while p.eat(P::Comma) {
                items.push(p.stopped(item, what)?);
            }
            Ok(items)
        });
        let expr = match list {
            Ok(items) => {
                let end = |n: u32| ByteSpan { start: n, end: n };
                tokens.insert(0, end(span.start));
                tokens.push(end(span.end));
                marks = marks.into_iter().map(|(i, p)| (i + 1, p)).collect();
                marks.insert(0, P::LBracket);
                marks.insert(tokens.len() - 1, P::RBracket);
                Expr {
                    node: Node::List(items),
                    tokens: (0, u32::try_from(tokens.len()).unwrap_or(u32::MAX)),
                }
            }
            Err(text) => self.node(start, Node::Invalid(text)),
        };
        Source {
            expr,
            span,
            tokens,
            marks,
        }
    }

    /// A comma stands outside brackets before the next stop.
    fn lists(&self, stops: Stops) -> bool {
        let mut i = self.pos;
        while let Some(t) = self.toks.get(i) {
            let stop = match &t.tok {
                Tok::Punct(P::Comma) => return true,
                Tok::Punct(P::RBrace) => true,
                Tok::Punct(P::LBrace) => stops.brace,
                Tok::Ident(_) => stops.relation && i > self.pos && self.starts_clause(i),
                _ => false,
            };
            if stop || (t.first && i > self.first) {
                return false;
            }
            i = self.after(i, false);
        }
        false
    }

    /// `invalid("…")` is how text that did not parse is printed: the value is that text again (2.4). A string ends on its
    /// line, so a text of several lines is written with a string for each: `invalid("1 +", "  2 +")`.
    fn stored_invalid(&mut self, stops: Stops) -> Option<Expr> {
        let start = self.pos;
        if self.raw_word(0).is_none_or(|w| &**w != "invalid") || !self.is_raw(1, P::LParen) {
            return None;
        }
        let (text, count) = self.raw_lines(2)?;
        if !self.is_raw(2 + count, P::RParen) {
            return None;
        }
        self.pos += 3 + count;
        if self.stop(stops) {
            return Some(self.node(start, Node::Invalid(text.into())));
        }
        self.pos = start;
        None
    }

    /// The text of the strings, separated by commas, that begin `ahead` of the next token, each of them one line of it,
    /// and how many tokens that is.
    pub fn raw_lines(&self, ahead: usize) -> Option<(String, usize)> {
        let line = |n: usize| match self.raw(ahead + n) {
            Some(Tok::Str(line)) => Some(line.as_str()),
            _ => None,
        };
        let mut text = line(0)?.to_string();
        let mut count = 1;
        while self.is_raw(ahead + count, P::Comma) {
            text.push('\n');
            text.push_str(line(count + 1)?);
            count += 2;
        }
        Some((text, count))
    }

    /// An expression with one of `stops` behind it.
    fn stopped(&mut self, stops: Stops, what: &str) -> Parsed<Expr> {
        if self.at_end() && !self.joined() {
            return self.expected(what);
        }
        if stops.relation {
            self.not_a_clause(what)?;
        }
        let expr = self.expr()?;
        if self.stop(stops) {
            return Ok(expr);
        }
        let found = self.found();
        self.fail(format!("expected the end of {what}, found {found}"))
    }

    /// `on along rect(…)`: a relation word where the value of the clause before it belongs.
    fn not_a_clause(&mut self, what: &str) -> Parsed<()> {
        let word = self.raw_word(0).is_some_and(|w| relation(w).is_some());
        let value = matches!(
            self.beside(1),
            Some(
                Tok::Ident(_)
                    | Tok::Id(_)
                    | Tok::Int(_)
                    | Tok::Number(_)
                    | Tok::Len(_)
                    | Tok::Str(_)
            )
        );
        let operator = self
            .raw_word(1)
            .is_some_and(|w| matches!(&**w, "and" | "or") || relation(w).is_some());
        if word && value && !operator {
            return self.expected(what);
        }
        Ok(())
    }

    fn stop(&self, stops: Stops) -> bool {
        match self.peek() {
            None => true,
            Some(Tok::Punct(P::RBrace)) => self.lines,
            Some(Tok::Punct(P::Comma)) => stops.comma,
            Some(Tok::Punct(P::LBrace)) => stops.brace,
            Some(Tok::Punct(P::Assign)) => stops.assign,
            // `box b on slab size: …`: a field where the body should begin.
            Some(Tok::Ident(_)) if stops.brace && self.is_raw(1, P::Colon) => true,
            Some(Tok::Ident(w)) => stops.relation && relation(w).is_some(),
            _ => false,
        }
    }

    /// The line ends where the expression goes on, and the next line does go on with it.
    fn joined(&mut self) -> bool {
        let next = match self.raw(0) {
            Some(Tok::Ident(w)) => {
                let starts = !statement_word(w) && relation(w).is_none();
                let more = self.beside(1);
                starts
                    && !matches!(
                        more,
                        Some(
                            Tok::Punct(P::Colon | P::Assign | P::LBrace)
                                | Tok::Ident(_)
                                | Tok::Id(_)
                        )
                    )
            }
            Some(Tok::Id(_)) => {
                !matches!(self.beside(1), Some(Tok::Punct(P::Colon) | Tok::Ident(_)))
            }
            Some(Tok::Punct(p)) => matches!(p, P::LParen | P::LBracket | P::Minus),
            Some(Tok::Bad) | None => false,
            Some(_) => true,
        };
        if next && self.lines {
            self.join();
        }
        next && self.lines
    }

    /// Reads on as if the next line belonged to this one. That is a mistake, since a line end counts outside brackets; it
    /// is reported once for each value.
    fn join(&mut self) {
        if !self.split {
            let message =
                "an expression goes on over a line end only inside parentheses or brackets";
            self.report(codes::E_PARSE, self.here(), message.into(), None);
        }
        self.split = true;
        self.first = self.pos;
    }

    fn node(&self, start: usize, node: Node) -> Expr {
        let index = |i: usize| {
            let moved = self.mends.partition_point(|m| m.from <= i).checked_sub(1);
            let shift = moved.and_then(|n| self.mends.get(n)).map_or(0, |m| m.shift);
            u32::try_from(i as i64 - self.base + shift).unwrap_or(0)
        };
        Expr {
            node,
            tokens: (index(start), index(self.pos)),
        }
    }

    pub fn shallower(&mut self) {
        self.nest = self.nest.saturating_sub(1);
    }

    pub fn deeper(&mut self) -> Parsed<()> {
        self.nest += 1;
        if self.nest > MAX_NEST {
            return self.fail(format!("this is nested more than {MAX_NEST} deep"));
        }
        Ok(())
    }

    fn longer(&mut self) -> Parsed<()> {
        self.chain += 1;
        if self.chain > MAX_CHAIN {
            return self.fail(format!(
                "more than {MAX_CHAIN} operators in one value; name parts of it with `let`"
            ));
        }
        Ok(())
    }

    fn expr(&mut self) -> Parsed<Expr> {
        self.deeper()?;
        let expr = self.binary(1)?;
        self.shallower();
        Ok(expr)
    }

    /// The expression of the grammar's `add`: a bound of a type (9.2).
    pub fn bound(&mut self) -> Parsed<Expr> {
        self.deeper()?;
        let expr = self.binary(ADD)?;
        self.shallower();
        Ok(expr)
    }

    /// The operator at the next token, how tightly it binds, and whether it is the `=` that stands for `==`.
    fn operator(&self) -> Option<(Operator, u8)> {
        let raw = self.peek()?;
        Some(match raw {
            Tok::Ident(w) => match &**w {
                "or" => (Operator::Binary(BinOp::Or), 1),
                "and" => (Operator::Binary(BinOp::And), 2),
                _ => return None,
            },
            Tok::Punct(p) => match p {
                P::EqEq => (Operator::Binary(BinOp::Eq), CMP),
                P::NotEq => (Operator::Binary(BinOp::Ne), CMP),
                P::Lt => (Operator::Binary(BinOp::Lt), CMP),
                P::Le => (Operator::Binary(BinOp::Le), CMP),
                P::Gt => (Operator::Binary(BinOp::Gt), CMP),
                P::Ge => (Operator::Binary(BinOp::Ge), CMP),
                P::DotDot => (Operator::Range, RANGE),
                P::Plus => (Operator::Binary(BinOp::Add), ADD),
                P::Minus => (Operator::Binary(BinOp::Sub), ADD),
                P::Amp => (Operator::Binary(BinOp::Inter), ADD),
                P::Star => (Operator::Binary(BinOp::Mul), MUL),
                P::Slash => (Operator::Binary(BinOp::Div), MUL),
                _ => return None,
            },
            _ => return None,
        })
    }

    /// The line ends, and the next one begins with an operator: read on, with a problem.
    fn operator_below(&mut self) {
        let below = match self.raw(0) {
            Some(Tok::Ident(w)) => matches!(&**w, "and" | "or"),
            Some(Tok::Punct(p)) => matches!(
                p,
                P::Plus
                    | P::Minus
                    | P::Star
                    | P::Slash
                    | P::Amp
                    | P::EqEq
                    | P::NotEq
                    | P::Lt
                    | P::Le
                    | P::Gt
                    | P::Ge
                    | P::Dot
                    | P::DotDot
            ),
            _ => false,
        };
        if below && self.at_end() {
            self.join();
        }
    }

    /// Takes `then` or `else` inside a conditional expression, from the next line too, with a problem.
    fn arm(&mut self, word: &str, what: &str) -> Parsed<()> {
        if self.at_end() && self.raw_word(0).is_some_and(|w| &**w == word) {
            self.join();
        }
        if self.eat_word(word) {
            Ok(())
        } else {
            self.expected(what)
        }
    }

    fn binary(&mut self, min: u8) -> Parsed<Expr> {
        let start = self.pos;
        let mut left = if min <= NOT && self.is_word("not") {
            self.pos += 1;
            let operand = self.binary(CMP)?;
            self.node(start, Node::Unary(UnOp::Not, Box::new(operand)))
        } else {
            self.unary()?
        };
        loop {
            self.operator_below();
            let Some((op, level)) = self.operator() else {
                // `if a = b`: a comparison written as an assignment.
                if min <= CMP && self.is(P::Assign) && self.nest > 0 && self.compares() {
                    let span = self.here();
                    let message = "a comparison is written `==`".into();
                    self.report(codes::E_PARSE, span, message, Some((span, "==".into())));
                    self.mend(self.pos, Mend::Write(P::EqEq));
                    if let Some(t) = self.toks.get_mut(self.pos) {
                        t.tok = Tok::Punct(P::EqEq);
                    }
                    continue;
                }
                return Ok(left);
            };
            if level < min {
                return Ok(left);
            }
            self.longer()?;
            self.pos += 1;
            let right = self.binary(level + 1)?;
            left = self.node(
                start,
                match op {
                    Operator::Binary(op) => Node::Binary(op, Box::new(left), Box::new(right)),
                    Operator::Range => Node::Range(Box::new(left), Box::new(right)),
                },
            );
            if (level == CMP || level == RANGE) && self.operator().is_some_and(|(_, l)| l == level)
            {
                return self.fail(if level == CMP {
                    "comparisons do not chain: write `a < b and b < c`".into()
                } else {
                    "a range has two ends".into()
                });
            }
        }
    }

    /// An `=` inside a condition or brackets is a comparison; behind the type of a parameter it is its default.
    fn compares(&self) -> bool {
        !self.open.is_empty() || self.unit_word("if") || self.unit_word("require")
    }

    fn unit_word(&self, word: &str) -> bool {
        matches!(self.toks.get(self.unit).map(|t| &t.tok), Some(Tok::Ident(w)) if &**w == word)
    }

    fn unary(&mut self) -> Parsed<Expr> {
        let start = self.pos;
        if self.at_end() {
            self.joined();
        }
        if self.eat(P::Minus) {
            let operand = self.postfix()?;
            return Ok(self.node(start, Node::Unary(UnOp::Neg, Box::new(operand))));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Parsed<Expr> {
        let start = self.pos;
        let mut left = self.primary()?;
        loop {
            self.operator_below();
            if self.eat(P::Dot) {
                left = self.member(start, left)?;
            } else if self.is(P::LBracket) {
                self.enter();
                let index = self.expr()?;
                self.leave(P::RBracket, "`]`")?;
                left = match left.node {
                    Node::Ref(mut path) => {
                        path.steps.push(Step::Index(Box::new(index)));
                        self.node(start, Node::Ref(path))
                    }
                    _ => {
                        self.longer()?;
                        let method = Node::Method {
                            recv: Box::new(left),
                            name: INDEX_METHOD.into(),
                            args: vec![(None, index)],
                        };
                        self.node(start, method)
                    }
                };
            } else if self.is(P::LParen) {
                let callee = match &left.node {
                    Node::Ref(RefPath { root, steps }) if steps.is_empty() => match root {
                        RefRoot::Missing(name) => Some(Callee::Builtin(name.clone())),
                        RefRoot::Record(id) => Some(Callee::Let(*id)),
                        _ => None,
                    },
                    _ => None,
                };
                let Some(callee) = callee else {
                    return self.fail("only a function or a method is called with `(`".into());
                };
                let args = self.args()?;
                left = self.node(start, Node::Call { callee, args });
            } else {
                return Ok(left);
            }
        }
    }

    /// What follows a `.`: a member, a method call, or a record of a definition by its id.
    fn member(&mut self, start: usize, left: Expr) -> Parsed<Expr> {
        let step = match self.peek() {
            Some(Tok::Ident(name)) => Step::Member(name.clone()),
            Some(Tok::Id(id)) => Step::Child(*id),
            _ => return self.expected("a name after `.`"),
        };
        self.pos += 1;
        let call = self.is(P::LParen);
        match (step, left.node) {
            (Step::Member(name), node) if call => {
                self.longer()?;
                let args = self.args()?;
                let recv = Box::new(Expr {
                    node,
                    tokens: left.tokens,
                });
                Ok(self.node(start, Node::Method { recv, name, args }))
            }
            (step, Node::Ref(mut path)) => {
                path.steps.push(step);
                Ok(self.node(start, Node::Ref(path)))
            }
            (Step::Member(name), node) => {
                self.longer()?;
                let recv = Box::new(Expr {
                    node,
                    tokens: left.tokens,
                });
                let args = Vec::new();
                Ok(self.node(start, Node::Method { recv, name, args }))
            }
            _ => self.fail("only a block has members that are records".into()),
        }
    }

    /// Opens a bracket: line ends do not count until it is closed.
    pub fn enter(&mut self) {
        self.open.push(self.pos);
        self.pos += 1;
    }

    pub fn leave(&mut self, p: P, what: &str) -> Parsed<()> {
        if !self.is(p) {
            return self.expected(what);
        }
        self.open.pop();
        self.pos += 1;
        Ok(())
    }

    /// After an item of a list: true when another follows. A comma before the closing bracket is a mistake that is read
    /// past.
    pub fn another(&mut self, close: P) -> bool {
        let comma = self.here();
        if !self.eat(P::Comma) {
            return false;
        }
        if self.is(close) {
            let message = "a list does not end with a comma".into();
            self.report(codes::E_PARSE, comma, message, Some((comma, String::new())));
            self.mend(self.pos - 1, Mend::Drop);
            return false;
        }
        true
    }

    fn args(&mut self) -> Parsed<Vec<(Option<Sym>, Expr)>> {
        self.enter();
        let mut args = Vec::new();
        if !self.is(P::RParen) {
            loop {
                let label = self.label();
                args.push((label, self.expr()?));
                if !self.another(P::RParen) {
                    break;
                }
            }
        }
        self.leave(P::RParen, "`,` or `)`")?;
        Ok(args)
    }

    /// `name:` before an argument or a value of a record; `name =` is the same with a mistake in it.
    fn label(&mut self) -> Option<Sym> {
        let name = match self.peek() {
            Some(Tok::Ident(name)) => name.clone(),
            _ => return None,
        };
        if self.is_raw(1, P::Colon) {
            self.pos += 2;
            return Some(name);
        }
        if self.is_raw(1, P::Assign) {
            let span = self.span_at(self.pos + 1);
            let message = format!("a label ends with a colon: `{name}: …`");
            self.report(
                codes::E_PARSE_FIELD,
                span,
                message,
                Some((span, ":".into())),
            );
            self.mend(self.pos + 1, Mend::Write(P::Colon));
            self.pos += 2;
            return Some(name);
        }
        None
    }

    fn primary(&mut self) -> Parsed<Expr> {
        let start = self.pos;
        let what = "a value";
        let Some(tok) = self.peek().cloned() else {
            return self.expected(what);
        };
        let node = match tok {
            Tok::Int(n) => Node::Lit(Value::Int(n)),
            Tok::Number(x) => Node::Lit(Value::Number(x)),
            Tok::Len(l) => Node::Len(l),
            Tok::Angle(x) => Node::Lit(Value::Angle(x)),
            Tok::Percent(x) => Node::Lit(Value::Percent(x)),
            Tok::Ratio(a, b) => Node::Lit(Value::Ratio(a, b)),
            Tok::Color(c) => Node::Lit(Value::Color(c)),
            Tok::Str(s) => Node::Lit(Value::Text([TextPart::Lit(s)].into())),
            Tok::Id(id) => root(RefRoot::Record(id)),
            Tok::Ident(w) => match &*w {
                "self" => root(RefRoot::SelfBlock),
                "host" => root(RefRoot::Host),
                "parent" => root(RefRoot::Parent),
                "view" => root(RefRoot::View),
                "true" => Node::Lit(Value::Bool(true)),
                "false" => Node::Lit(Value::Bool(false)),
                // `in` is the value of a door's `swing` (8.2). No other form of the grammar puts it where a value begins.
                "auto" | "none" | "in" => Node::Lit(Value::Word(w)),
                "if" => return self.condition(),
                "not" => {
                    return self
                        .fail("`not` binds less tightly than this: put it in parentheses".into())
                }
                "then" | "else" | "for" | "and" | "or" => return self.expected(what),
                _ => root(RefRoot::Missing(w)),
            },
            Tok::Punct(P::LParen) => return self.parens(),
            Tok::Punct(P::LBracket) => return self.brackets(),
            // A record as the value of a clause or a condition would be its body: no parameter written so takes one.
            Tok::Punct(P::LBrace) if self.head && self.open.is_empty() => {
                return self.expected(what)
            }
            Tok::Punct(P::LBrace) => return self.record(),
            Tok::Punct(P::Minus) => {
                return self.fail("a second `-` needs parentheses: `-(-x)`".into())
            }
            Tok::Punct(_) | Tok::Bad => return self.expected(what),
        };
        self.pos += 1;
        Ok(self.node(start, node))
    }

    fn condition(&mut self) -> Parsed<Expr> {
        let start = self.pos;
        self.pos += 1;
        let cond = self.expr()?;
        self.arm("then", "`then`")?;
        let yes = self.expr()?;
        self.arm("else", "`else`")?;
        let no = self.expr()?;
        Ok(self.node(start, Node::If(Box::new(cond), Box::new(yes), Box::new(no))))
    }

    fn parens(&mut self) -> Parsed<Expr> {
        let start = self.pos;
        self.enter();
        if self.is(P::RParen) {
            return self.fail("a tuple has two values or more".into());
        }
        let first = self.expr()?;
        let mut items = vec![first];
        while self.another(P::RParen) {
            items.push(self.expr()?);
        }
        self.leave(P::RParen, "`,` or `)`")?;
        match items.pop() {
            Some(mut only) if items.is_empty() => {
                // The range covers the parentheses, which have no node of their own.
                only.tokens = self.node(start, Node::List(Vec::new())).tokens;
                Ok(only)
            }
            Some(last) => {
                items.push(last);
                Ok(self.node(start, Node::Tuple(items)))
            }
            None => self.expected("a value"),
        }
    }

    fn brackets(&mut self) -> Parsed<Expr> {
        let start = self.pos;
        self.enter();
        let mut items = Vec::new();
        if !self.is(P::RBracket) {
            let first = self.expr()?;
            if self.eat_word("for") {
                return self.comprehension(start, first);
            }
            items.push(first);
            while self.another(P::RBracket) {
                items.push(self.expr()?);
            }
        }
        self.leave(P::RBracket, "`,` or `]`")?;
        Ok(self.node(start, Node::List(items)))
    }

    fn comprehension(&mut self, start: usize, body: Expr) -> Parsed<Expr> {
        if self.is_word("in") {
            return self.expected("the name of the variable");
        }
        let var = self.name("the name of the variable")?.0;
        if !self.eat_word("in") {
            return self.expected("`in`");
        }
        let over = Box::new(self.expr()?);
        let filter = if self.eat_word("if") {
            Some(Box::new(self.expr()?))
        } else {
            None
        };
        self.leave(P::RBracket, "`if` or `]`")?;
        let body = Box::new(body);
        Ok(self.node(
            start,
            Node::Comp {
                body,
                var,
                over,
                filter,
            },
        ))
    }

    fn record(&mut self) -> Parsed<Expr> {
        let start = self.pos;
        self.enter();
        let mut items: Vec<(Sym, Expr)> = Vec::new();
        loop {
            let at = self.here();
            let Some(key) = self.label() else {
                return self.expected("a name and a colon");
            };
            if items.iter().any(|(k, _)| *k == key) {
                self.report(
                    codes::E_PARAM_BOTH,
                    at,
                    format!("`{key}` is given twice"),
                    None,
                );
            }
            items.push((key, self.expr()?));
            if self.another(P::RBrace) {
                continue;
            }
            // The fields of a body may be separated by line ends; the entries of a record take commas.
            let line = self.toks.get(self.pos).is_some_and(|t| t.first);
            if line && self.raw_word(0).is_some() && self.is_raw(1, P::Colon) {
                let end = self.span_at(self.pos.saturating_sub(1)).end as usize;
                let place = ByteSpan::new(end, end);
                let message = "the entries of a record are separated by commas".into();
                self.report(codes::E_PARSE, place, message, Some((place, ",".into())));
                self.mend(self.pos, Mend::Insert(P::Comma));
                continue;
            }
            break;
        }
        self.leave(P::RBrace, "`,` or `}`")?;
        Ok(self.node(start, Node::Record(items)))
    }

    /// A name being declared. A reserved word is a mistake that is read past (3.1 rule 6).
    pub fn name(&mut self, what: &str) -> Parsed<(Sym, ByteSpan)> {
        let Some(Tok::Ident(name)) = self.peek().cloned() else {
            return self.expected(what);
        };
        let span = self.here();
        if RESERVED.contains(&&*name) {
            let message = format!("`{name}` is a reserved word and cannot be a name");
            self.report(codes::E_PARSE, span, message, None);
        }
        self.pos += 1;
        Ok((name, span))
    }
}

enum Operator {
    Binary(BinOp),
    Range,
}

// How tightly the levels of 9.2 bind; `or` is 1 and `and` is 2.
const NOT: u8 = 3;
const CMP: u8 = 4;
const RANGE: u8 = 5;
const ADD: u8 = 6;
const MUL: u8 = 7;

fn root(root: RefRoot) -> Node {
    let steps = Vec::new();
    Node::Ref(RefPath { root, steps })
}

/// The words that begin a statement other than a block (9.2).
pub(crate) fn statement_word(word: &str) -> bool {
    matches!(
        word,
        "let" | "param" | "define" | "for" | "if" | "else" | "require" | "defaults"
    )
}

/// For each `{` the token its body ends at and whether that is a `}`, and the `}` without a partner.
type Pairs = (BTreeMap<usize, (usize, bool)>, Vec<usize>);

/// Pairs the braces. When they do not pair up, the lines' indentation says which `{` was left open: its body ends at the
/// first line that is indented no further than the line it opens on. `missing` are the tokens a `{` is missing before.
fn match_braces(toks: &[Token], missing: &[usize]) -> Pairs {
    let (plain, faults) = pair_braces(toks, missing, false);
    if faults == 0 {
        return plain;
    }
    let (indented, others) = pair_braces(toks, missing, true);
    if others <= faults {
        indented
    } else {
        plain
    }
}

/// The pairs, and how many braces have no partner.
fn pair_braces(toks: &[Token], missing: &[usize], by_indent: bool) -> (Pairs, usize) {
    let mut pairs = BTreeMap::new();
    let mut strays = Vec::new();
    let mut stack: Vec<(usize, u32)> = Vec::new();
    let mut faults = 0;
    let mut indent = 0;
    for (i, t) in toks.iter().enumerate() {
        let closes = t.tok == Tok::Punct(P::RBrace);
        if missing.contains(&i) {
            // On a line of its own the body belongs to the line above.
            stack.push((toks.len() + i, if t.first { indent } else { t.indent }));
        }
        indent = t.indent;
        let ends_bodies = by_indent && t.first;
        while let Some((opener, indent)) = stack.last().copied().filter(|_| ends_bodies) {
            let outside = if closes {
                t.indent < indent
            } else {
                t.indent <= indent
            };
            if !outside {
                break;
            }
            pairs.insert(opener, (i, false));
            stack.pop();
            faults += 1;
        }
        if t.tok == Tok::Punct(P::LBrace) {
            stack.push((i, t.indent));
        } else if closes {
            match stack.pop() {
                Some((opener, _)) => {
                    pairs.insert(opener, (i, true));
                }
                None => strays.push(i),
            }
        }
    }
    faults += stack.len() + strays.len();
    for (opener, _) in stack {
        pairs.insert(opener, (toks.len(), false));
    }
    ((pairs, strays), faults)
}
