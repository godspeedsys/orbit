//! Work package: Language. Implements the statements of 9.2 over the expression core.
//!
//! One mistake gives one diagnostic, and the rest of the file is still read. A mistake in a value costs that value, which
//! becomes a `Node::Invalid`; a mistake in the form of a statement costs that statement, which becomes a `Stmt::Invalid`.
//! Both hold the text as it is written. `locate.rs` then numbers the records, builds the source map and turns the
//! problems into diagnostics.

use crate::diag::{codes, Diag};
use crate::expr::Node;
use crate::ids::{RecordId, Sym};
use crate::kinds::RelWord;
use crate::lang::ast::{
    doc_id, Args, Body, Clause, Else, Entry, Field, Item, Name, Stmt, Trivia, TypeExpr, TypeSource,
};
use crate::lang::expr::lexer::{ByteSpan, Comment, Problem, Tok, P};
use crate::lang::expr::parse::{
    relation, statement_word, Fail, Parsed, Parser, Source, Stops, RESERVED,
};
use crate::lang::{locate, SourceMap};

pub use crate::lang::ast::Ast;

/// How deep bodies may nest, so that no text can exhaust the stack.
pub(crate) const MAX_BODIES: u32 = 48;

/// The section words of a `define` body (9.2).
pub(crate) const SECTIONS: &[&str] = &["void", "symbol", "data", "anchor", "clearance", "motion"];

/// Parses a file. "The parser and the printer each produce a `SourceMap` for the text they read or wrote", so that a
/// `Loc` maps to an exact line and column. Sections 2.8 and 9.2; 15.2 item 7.
///
/// The records in the map, in the diagnostics and in the ops of their fixes are numbered by their place in the text; see
/// [`SourceMap`].
pub fn parse(text: &str) -> (Ast, SourceMap, Vec<Diag>) {
    let mut p = Parser::new(text);
    let header = match p.comments.first() {
        Some((_, c)) if line_one(text, c) => doc_id(&c.text).map(|_| c.clone()),
        _ => None,
    };
    if header.is_some() {
        p.used = 1;
    }
    let (entries, rest) = p.entries(Place::File, None);
    let mut ast = Ast {
        header,
        body: Body {
            span: ByteSpan::new(0, text.len()),
            open: None,
            entries,
            end: rest,
        },
        records: 0,
    };
    let (map, diags) = locate::locate(text, &mut ast, &p);
    (ast, map, diags)
}

/// The mistakes of a text as the parser finds them, each with the correction of the text itself where it has one. The
/// diagnostics of [`parse`] have only those corrections that are an edit of a record.
pub(crate) fn problems(text: &str) -> Vec<Problem> {
    let mut p = Parser::new(text);
    p.entries(Place::File, None);
    let mut found = std::mem::take(&mut p.problems);
    found.sort_by_key(|p| p.span);
    found
}

/// Parses a `type` production by itself: the stored text of a parameter's `type` (2.6). As with [`parse_expr`], the
/// record in the place of a diagnostic is the nil id.
///
/// [`parse_expr`]: crate::lang::parse_expr
pub fn parse_type(text: &str) -> (TypeSource, Vec<Diag>) {
    let mut p = Parser::of_value(text);
    let mut source = p.type_source();
    if p.pos < p.toks.len() && p.problems.is_empty() {
        let _: Parsed<()> = p.expected("the end of the type");
    }
    let diags = p.diags(&source.tokens);
    if !diags.is_empty() {
        source.ty = TypeExpr::Invalid(text.into());
    }
    (source, diags)
}

fn line_one(text: &str, c: &Comment) -> bool {
    !ByteSpan::new(0, c.span.start as usize)
        .of(text)
        .contains('\n')
}

/// Where the entries being read stand: which of the forms of `body` may stand there (9.2).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    File,
    Define,
    /// The body of a `for`, an `if` or an `else`; `in_define` when a `define` is the next thing round it.
    Control {
        in_define: bool,
    },
    /// The body of a `group` or a section: fields and statements.
    Open,
    /// The body of any other block, of a `param` and of a `defaults`: fields.
    Fields,
}

impl Place {
    fn control(self) -> Place {
        Place::Control {
            in_define: matches!(self, Place::Define | Place::Control { in_define: true }),
        }
    }
}

const CLAUSE: Stops = Stops {
    comma: false,
    brace: true,
    relation: true,
    assign: false,
};
const FIELD: Stops = Stops {
    comma: true,
    brace: false,
    relation: false,
    assign: false,
};
const HEAD: Stops = Stops {
    comma: false,
    brace: true,
    relation: false,
    assign: false,
};
const TYPE: Stops = Stops {
    comma: false,
    brace: true,
    relation: false,
    assign: true,
};
const LINE: Stops = Stops {
    comma: false,
    brace: false,
    relation: false,
    assign: false,
};

fn invalid(value: &Source) -> bool {
    matches!(value.expr.node, Node::Invalid(_))
}

impl Parser<'_> {
    // ---- Comments ----

    /// The next comment, when it stands before the next token.
    fn next_comment(&self) -> Option<&Comment> {
        match self.comments.get(self.used) {
            Some((before, c)) if *before as usize <= self.pos => Some(c),
            _ => None,
        }
    }

    fn take_comments(&mut self) -> Vec<Comment> {
        let mut out = Vec::new();
        while let Some(c) = self.next_comment().cloned() {
            out.push(c);
            self.used += 1;
        }
        out
    }

    /// The comment that follows the last token on its line.
    fn take_trailing(&mut self) -> Option<Comment> {
        let c = self.next_comment().filter(|c| !c.own_line).cloned()?;
        self.used += 1;
        Some(c)
    }

    /// Keeps the comments between the tokens read so far.
    fn sweep(&mut self) {
        while let Some((before, c)) = self.comments.get(self.used) {
            if *before as usize >= self.pos {
                break;
            }
            self.inner.push(c.clone());
            self.used += 1;
        }
    }

    /// Drops the comments between the tokens read so far: they are part of text that is kept as it is written.
    fn skip_comments(&mut self) {
        while matches!(self.comments.get(self.used), Some((before, _)) if (*before as usize) < self.pos)
        {
            self.used += 1;
        }
    }

    // ---- Bodies ----

    /// The entries up to the end of the body that `opener` opens, and the comments behind the last.
    fn entries(&mut self, place: Place, opener: Option<usize>) -> (Vec<Entry>, Vec<Comment>) {
        let mut entries = Vec::new();
        loop {
            let close = opener
                .and_then(|o| self.braces.get(&o))
                .map_or(self.toks.len(), |b| b.0);
            let from = self.used;
            let leading = self.take_comments();
            let done = self.pos >= self.toks.len()
                || (place != Place::File && (self.pos >= close || self.is_raw(0, P::RBrace)));
            if done {
                return (entries, leading);
            }
            if self.is_raw(0, P::Comma) {
                let span = self.span_at(self.pos);
                self.report(
                    codes::E_PARSE,
                    span,
                    "nothing stands before this comma".into(),
                    None,
                );
                self.pos += 1;
                self.used = from;
                continue;
            }
            let blank = self.toks.get(self.pos).map_or(0, |t| t.blank);
            let start = self.pos;
            let outer = std::mem::take(&mut self.inner);
            self.first = start;
            self.unit = start;
            let mut entry = self.entry(place);
            if self.pos == start {
                self.pos += 1;
            }
            self.separator(&entry, place);
            let trivia = Trivia {
                leading,
                blank,
                inner: std::mem::replace(&mut self.inner, outer),
                trailing: self.take_trailing(),
            };
            match &mut entry {
                Entry::Field(f) => f.trivia = trivia,
                Entry::Item(i) => i.trivia = trivia,
            }
            entries.push(entry);
        }
    }

    /// "Statements end at a newline. Fields in a body are separated by newlines or commas" (9.1).
    fn separator(&mut self, entry: &Entry, place: Place) {
        self.sweep();
        let line = self.toks.get(self.pos).is_none_or(|t| t.first);
        if self.is_raw(0, P::Comma) && !line {
            // In the body of a block the statement itself is the mistake.
            let known = place == Place::Fields || self.line_is_broken();
            if matches!(entry, Entry::Item(_)) && !known {
                let span = self.span_at(self.pos);
                let message =
                    "a statement ends at the end of its line; only fields are separated by commas";
                self.report(
                    codes::E_PARSE,
                    span,
                    message.into(),
                    Some((span, "\n".into())),
                );
            }
            self.pos += 1;
        } else if self.raw_word(0).is_some_and(|w| &**w == "else") && !self.is_raw(1, P::Colon) {
            // It is a mistake wherever it stands, and is reported as one.
        } else if !line && !self.is_raw(0, P::RBrace) && !self.line_is_broken() {
            let span = self.span_at(self.pos);
            let found = span.of(self.text).to_string();
            let message = format!(
                "a statement ends at the end of its line: `{found}` begins on a line of its own"
            );
            self.report(codes::E_PARSE, span, message, None);
        }
    }

    fn entry(&mut self, place: Place) -> Entry {
        let start = self.pos;
        let named = matches!(self.raw(0), Some(Tok::Ident(_) | Tok::Id(_)));
        let word = self.raw_word(0).cloned();
        if named && self.is_raw(1, P::Colon) {
            return self.field(place, false);
        }
        if named && self.is_raw(1, P::Assign) {
            if !matches!(place, Place::File | Place::Control { .. }) {
                return self.field(place, true);
            }
            if !word.as_ref().is_some_and(|w| statement_word(w)) {
                return self.unnamed_let();
            }
        }
        if let Some(word) = word.as_ref().filter(|w| relation(w).is_some()) {
            let fits = matches!(place, Place::Fields | Place::Open | Place::Define);
            if fits && start.checked_sub(1).is_some_and(|i| self.opens_or_field(i)) {
                return self.clause_as_field();
            }
            let message = format!(
                "`{word}` continues the statement above it, which cannot take a clause here"
            );
            let failed: Parsed<Stmt> = self.fail(message);
            return Entry::Item(self.item(start, failed, place));
        }
        if place == Place::Fields && word.as_ref().is_some_and(|w| self.lacks_colon(w)) {
            return self.uncoloned();
        }
        if place == Place::Fields && word.is_some() && !self.goes_on() {
            self.pos += 1;
            let failed = self.expected("a colon and a value: a field is written `name: value`");
            return Entry::Item(self.item(start, failed, place));
        }
        self.depth += 1;
        let stmt = self.statement(place, word.as_deref());
        self.depth -= 1;
        Entry::Item(self.item(start, stmt, place))
    }

    /// Token `i` opens a body, or ends a field of one: what follows it is not the rest of a statement.
    fn opens_or_field(&self, i: usize) -> bool {
        !matches!(
            self.toks.get(i).map(|t| &t.tok),
            Some(Tok::Punct(P::RBrace))
        )
    }

    /// Something that may belong to a statement follows the next word on its line.
    fn goes_on(&self) -> bool {
        self.toks.get(self.pos + 1).is_some_and(|t| {
            !t.first
                && !matches!(
                    t.tok,
                    Tok::Punct(P::Comma | P::RBrace | P::RBracket | P::RParen)
                )
        })
    }

    /// In a body that holds fields only, `top stream` or `bays 1.1m` is a field without its colon. A nested block goes on
    /// with a clause or a body.
    fn lacks_colon(&self, word: &str) -> bool {
        if statement_word(word) {
            return false;
        }
        let ends = |i: usize| {
            self.toks.get(self.pos + i).is_none_or(|t| {
                t.first
                    || match &t.tok {
                        Tok::Punct(p) => !matches!(p, P::LBrace | P::Colon | P::Assign),
                        Tok::Ident(w) => matches!(&**w, "and" | "or" | "then" | "else"),
                        _ => false,
                    }
            })
        };
        match self.toks.get(self.pos + 1) {
            Some(t) if !t.first => match &t.tok {
                Tok::Ident(w) if relation(w).is_some() => false,
                Tok::Ident(w) => ends(2) || &**w == "if",
                Tok::Punct(p) => matches!(p, P::LParen | P::LBracket | P::Minus),
                Tok::Id(_) | Tok::Bad | Tok::Str(_) => ends(2),
                _ => true,
            },
            _ => false,
        }
    }

    fn uncoloned(&mut self) -> Entry {
        let start = self.pos;
        let key = self.key();
        let end = key.span.end as usize;
        let message = format!("a field is written with a colon: `{}: …`", key.text);
        let edit = (ByteSpan::new(end, end), ":".to_string());
        self.report(codes::E_PARSE_FIELD, key.span, message, Some(edit));
        self.value_of(start, key, FIELD)
    }

    /// The item that starts at `start`, whether or not it could be read.
    fn item(&mut self, start: usize, stmt: Parsed<Stmt>, place: Place) -> Item {
        let stmt = stmt.unwrap_or_else(|Fail| {
            self.first = start;
            let span = self.recover(start, if place == Place::Fields { FIELD } else { LINE });
            self.skip_comments();
            Stmt::Invalid(span.of(self.text).into())
        });

        Item {
            id: RecordId::NIL,
            span: self.span_of(start, self.pos),
            trivia: Trivia::default(),
            stmt,
        }
    }

    fn statement(&mut self, place: Place, word: Option<&str>) -> Parsed<Stmt> {
        if self.depth > MAX_BODIES {
            return self.fail(format!("statements are nested more than {MAX_BODIES} deep"));
        }
        match word {
            Some("let") => self.let_(),
            Some("param") => self.param(),
            Some("define") => self.define(),
            Some("for") => self.for_(place),
            Some("if") => self.if_(place),
            Some("require") => self.require(),
            Some("defaults") => self.defaults(),
            Some("else") => self.fail("this `else` has no `if` before it".into()),
            Some(w)
                if SECTIONS.contains(&w)
                    && place.control() == (Place::Control { in_define: true }) =>
            {
                if place != Place::Define {
                    let span = self.here();
                    let message = format!("the `{w}` section stands in the body of the `define`, not under an `if` or a `for`: put those inside it");
                    self.report(codes::E_PARSE, span, message, None);
                }
                self.section(w.into())
            }
            Some(w) if RESERVED.contains(&w) => self.fail(format!(
                "a statement cannot begin with the reserved word `{w}`"
            )),
            Some(_) => {
                self.astray = false;
                self.block()
            }
            None if matches!(self.raw(0), Some(Tok::Id(_))) => self.block(),
            None if self.is_raw(0, P::RBrace) => {
                let known = std::mem::take(&mut self.astray);
                let failed = if known {
                    Err(Fail)
                } else {
                    self.fail("this `}` closes nothing".into())
                };
                self.pos += 1;
                failed
            }
            None => self.expected("a statement"),
        }
    }

    /// A body, with its braces. The next token is its `{`, unless `missing` says that there is none.
    fn body(&mut self, place: Place, missing: Option<usize>) -> Body {
        let mut start = self.pos;
        // `{ {`: the second is one too many, and with it perhaps a `}` at the end.
        let mut extra = Vec::new();
        while missing.is_none() && self.is_raw(1, P::LBrace) {
            if extra.is_empty() {
                let span = self.span_at(start + 1);
                self.report(codes::E_PARSE, span, "a body has one `{`".into(), None);
            }
            extra.push(start);
            start += 1;
            self.pos = start;
        }
        if missing.is_none() {
            self.pos += 1;
        }
        self.sweep();
        let (first, unit) = (self.first, self.unit);
        let open = self.take_trailing();
        let (entries, end) = self.entries(place, Some(missing.unwrap_or(start)));
        if self.is_raw(0, P::RBrace) {
            self.pos += 1;
        } else if missing.is_none() {
            self.report(
                codes::E_PARSE,
                self.span_at(start),
                "this `{` is never closed".into(),
                None,
            );
        }
        while let Some(outer) = extra.pop() {
            if self.braces.get(&outer) == Some(&(self.pos, true)) {
                self.pos += 1;
            }
            start = outer;
        }
        (self.first, self.unit) = (first, unit);
        Body {
            span: self.span_of(start, self.pos),
            open,
            entries,
            end,
        }
    }

    /// The body a statement must have.
    fn needs_body(&mut self, place: Place) -> Parsed<Body> {
        match self.may_have_body(place) {
            Some(body) => Ok(body),
            None => self.expected("`{`"),
        }
    }

    /// The body of the statement, when one follows.
    fn may_have_body(&mut self, place: Place) -> Option<Body> {
        if self.finds_body() {
            return Some(self.body(place, None));
        }
        let end = self.here();
        let missing = self.missing_brace()?;
        if !self.line_is_broken() {
            self.report(
                codes::E_PARSE,
                end,
                "the `{` of the body is missing".into(),
                Some((end, " {".into())),
            );
        }
        Some(self.body(place, Some(missing)))
    }

    /// The next token opens a body. A `{` on the next line is a mistake that is read past.
    fn finds_body(&mut self) -> bool {
        if self.is(P::LBrace) {
            return true;
        }
        let below = self.at_end() && self.is_raw(0, P::LBrace);
        if below {
            let span = self.span_at(self.pos);
            let message = "the `{` of a body stands on the last line of its statement";
            let end = self.here().start as usize;
            let between = self.text.get(end..span.start as usize).unwrap_or("x");
            let up = ByteSpan::new(end, span.end as usize);
            let edit = between.trim().is_empty().then(|| (up, " {".into()));
            self.report(codes::E_PARSE, span, message.into(), edit);
        }
        below
    }

    // ---- Fields ----

    fn field(&mut self, place: Place, assigned: bool) -> Entry {
        let start = self.pos;
        let key = self.key();
        if assigned {
            let span = self.span_at(self.pos);
            let message = format!("a field is written with a colon: `{}: …`", key.text);
            self.report(
                codes::E_PARSE_FIELD,
                span,
                message,
                Some((span, ":".into())),
            );
        }
        self.pos += 1;
        let misplaced = match place {
            Place::File => Some(format!(
                "`{}: …` is a field, and a field stands in the body of a block",
                key.text
            )),
            Place::Control { .. } => Some(format!(
                "a field does not depend on an `if` or a `for`: write it in the body of its block, as `{}: if … then … else …`",
                key.text
            )),
            Place::Define | Place::Open | Place::Fields => None,
        };
        if let Some(message) = misplaced {
            if !self.astray && !self.line_is_broken() {
                self.report(codes::E_PARSE, key.span, message, None);
            }
            self.astray = true;
        }
        self.value_of(start, key, FIELD)
    }

    fn value_of(&mut self, start: usize, key: Name, stops: Stops) -> Entry {
        let what = format!("the value of `{}`", key.text);
        let value = self.read_value(stops, &what);
        Entry::Field(Field {
            key,
            value,
            span: self.span_of(start, self.pos),
            trivia: Trivia::default(),
        })
    }

    /// A value, without the comments inside text that could not be read: that text holds them.
    fn read_value(&mut self, stops: Stops, what: &str) -> Source {
        self.sweep();
        let value = self.value(stops, what);
        if invalid(&value) {
            self.skip_comments();
        }
        value
    }

    /// The name or id at the next token, which is one.
    fn key(&mut self) -> Name {
        let span = self.span_at(self.pos);
        let id = match self.raw(0) {
            Some(Tok::Id(id)) => Some(*id),
            _ => None,
        };
        self.pos += 1;
        Name {
            text: span.of(self.text).into(),
            id,
            span,
        }
    }

    /// `at (1m, 2m)` where a field belongs.
    fn clause_as_field(&mut self) -> Entry {
        let start = self.pos;
        let mut key = self.key();
        let end = key.span.end as usize;
        let place = ByteSpan::new(end, end);
        let message = format!("in a body a relation is a field: `{}: …`", key.text);
        self.report(
            codes::E_PARSE_FIELD,
            key.span,
            message,
            Some((place, ":".into())),
        );
        let stops = Stops {
            relation: true,
            ..FIELD
        };
        let mut entry = self.value_of(start, key, stops);
        // `from a to b` is two fields and one mistake: the second is kept as text with the first.
        while !self.at_end() && self.raw_word(0).is_some_and(|w| relation(w).is_some()) {
            key = self.key();
            let known = self.problems.len();
            self.value_of(start, key, stops);
            self.problems.truncate(known);
            if let Entry::Field(f) = &mut entry {
                f.value.expr.node =
                    Node::Invalid(self.span_of(start + 1, self.pos).of(self.text).into());
                f.value.span = self.span_of(start + 1, self.pos);
                f.value.tokens = self.spans(start + 1, self.pos);
                f.value.marks.clear();
                f.span = self.span_of(start, self.pos);
            }
        }
        entry
    }

    /// `x = 3m` outside a body: a `let` without its keyword.
    fn unnamed_let(&mut self) -> Entry {
        let start = self.pos;
        let name = self.key();
        let place = ByteSpan::new(name.span.start as usize, name.span.start as usize);
        let message = format!("a value is named with `let`: `let {} = …`", name.text);
        self.report(
            codes::E_PARSE,
            name.span,
            message,
            Some((place, "let ".into())),
        );
        self.pos += 1;
        let value = self.read_value(LINE, "the value");
        let args = None;
        Entry::Item(self.item(start, Ok(Stmt::Let { name, args, value }), Place::File))
    }

    // ---- Statements ----

    fn declared(&mut self, what: &str) -> Parsed<Name> {
        if let Some(Tok::Id(_)) = self.peek() {
            return Ok(self.key());
        }
        let (text, span) = self.name(what)?;
        Ok(Name {
            text,
            id: None,
            span,
        })
    }

    /// A word of a place that holds no expression, or the `invalid("…")` that the printer writes there for stored text that
    /// is none (2.4). The flag says that it is such text.
    fn word_or_text(&mut self, what: &str) -> Parsed<(Name, bool)> {
        let opens = self.is_word("invalid") && self.is_raw(1, P::LParen);
        let lines = opens.then(|| self.raw_lines(2)).flatten();
        let Some((text, count)) = lines.filter(|(_, n)| self.is_raw(2 + n, P::RParen)) else {
            return Ok((self.declared(what)?, false));
        };
        let from = self.pos;
        self.pos += count + 3;
        let name = Name {
            text: text.into(),
            id: None,
            span: self.span_of(from, self.pos),
        };
        Ok((name, true))
    }

    fn let_(&mut self) -> Parsed<Stmt> {
        self.pos += 1;
        let name = self.declared("a name after `let`")?;
        let from = self.pos;
        let args = if self.is(P::LParen) {
            self.enter();
            self.unmended();
            let (first, kept) = self.word_or_text("the name of an argument")?;
            let whole = first.span;
            let mut names = vec![first];
            while !kept && self.another(P::RParen) {
                names.push(self.declared("the name of an argument")?);
            }
            self.leave(P::RParen, if kept { "`)`" } else { "`,` or `)`" })?;
            let tokens = if kept {
                vec![whole]
            } else {
                self.mended(from + 1, self.pos - 1).0
            };
            Some(Args {
                names,
                span: self.span_of(from, self.pos),
                tokens,
            })
        } else {
            None
        };
        self.expect(P::Assign, "`=`")?;
        let value = self.read_value(LINE, "the value");
        Ok(Stmt::Let { name, args, value })
    }

    fn param(&mut self) -> Parsed<Stmt> {
        self.pos += 1;
        let name = self.declared("a name after `param`")?;
        self.expect(P::Colon, "`:` and the type of the parameter")?;
        let ty = self.type_source();
        let default = if self.eat(P::Assign) {
            Some(self.read_value(HEAD, "the default"))
        } else {
            None
        };
        let body = self.may_have_body(Place::Fields);
        Ok(Stmt::Param {
            name,
            ty,
            default,
            body,
        })
    }

    fn define(&mut self) -> Parsed<Stmt> {
        self.pos += 1;
        let name = self.declared("a name after `define`")?;
        let host = if self.goes_on_in() {
            let (word, kept) = self.word_or_text("`wall`, `roof` or `floor`")?;
            if !kept && !matches!(&*word.text, "wall" | "roof" | "floor") {
                let message = format!(
                    "a kind is hosted in `wall`, `roof` or `floor`, not in `{}`",
                    word.text
                );
                self.report(codes::E_PARSE, word.span, message, None);
            }
            Some(word)
        } else {
            None
        };
        let class = if self.eat_word("as") {
            Some(self.word_or_text("a class after `as`")?.0)
        } else {
            None
        };
        let body = self.needs_body(Place::Define)?;
        Ok(Stmt::Define {
            name,
            host,
            class,
            body,
        })
    }

    fn for_(&mut self, place: Place) -> Parsed<Stmt> {
        self.pos += 1;
        if self.is_word("in") || self.is_word("for") {
            return self.expected("the name of the loop variable");
        }
        let var = self.word_or_text("the name of the loop variable")?.0;
        if !self.goes_on_in() {
            return self.expected("`in`");
        }
        let over = self.read_value(HEAD, "the range or list");
        let body = self.needs_body(place.control())?;
        Ok(Stmt::For { var, over, body })
    }

    fn if_(&mut self, place: Place) -> Parsed<Stmt> {
        self.unit = self.pos;
        self.pos += 1;
        let cond = self.read_value(HEAD, "the condition");
        let then = self.needs_body(place.control())?;
        let otherwise = self.else_(place)?.map(Box::new);
        Ok(Stmt::If {
            cond,
            then,
            otherwise,
        })
    }

    /// The `else` behind an arm. It may stand on a line of its own: no statement begins with it.
    fn else_(&mut self, place: Place) -> Parsed<Option<Else>> {
        if self.raw_word(0).is_none_or(|w| &**w != "else") || self.is_raw(1, P::Colon) {
            return Ok(None);
        }
        let start = self.pos;
        let trivia = Trivia {
            leading: self.take_comments(),
            blank: self.toks.get(start).map_or(0, |t| t.blank),
            ..Trivia::default()
        };
        self.first = start;
        self.pos += 1;
        let chained = self.is_word("if");
        let body = if chained {
            let from = self.pos;
            let outer = std::mem::take(&mut self.inner);
            self.depth += 1;
            let stmt = self.statement(place, Some("if"));
            self.depth -= 1;
            let mut item = self.item(from, stmt, place);
            self.sweep();
            item.trivia.inner = std::mem::replace(&mut self.inner, outer);
            Body {
                span: item.span,
                entries: vec![Entry::Item(item)],
                ..Body::default()
            }
        } else {
            self.needs_body(place.control())?
        };
        Ok(Some(Else {
            id: RecordId::NIL,
            span: self.span_of(start, self.pos),
            trivia,
            body,
            chained,
        }))
    }

    fn require(&mut self) -> Parsed<Stmt> {
        self.pos += 1;
        let cond = self.read_value(FIELD, "the condition");
        let message = if self.eat(P::Comma) {
            Some(self.read_value(LINE, "the message"))
        } else {
            None
        };
        Ok(Stmt::Require { cond, message })
    }

    fn defaults(&mut self) -> Parsed<Stmt> {
        self.pos += 1;
        let kind = self.declared("a kind after `defaults`")?;
        let body = self.needs_body(Place::Fields)?;
        Ok(Stmt::Defaults { kind, body })
    }

    fn section(&mut self, word: Sym) -> Parsed<Stmt> {
        self.pos += 1;
        let name = if self.is(P::LBrace) || self.at_end() {
            None
        } else {
            Some(self.declared("a name or `{`")?)
        };
        let body = self.needs_body(Place::Open)?;
        Ok(Stmt::Section { word, name, body })
    }

    fn block(&mut self) -> Parsed<Stmt> {
        let start = self.pos;
        let kind = self.key();
        let name = match self.peek() {
            Some(Tok::Id(_)) => Some(self.key()),
            Some(Tok::Ident(w)) if relation(w).is_none() => Some(self.declared("a name")?),
            Some(Tok::Str(_)) => {
                let message = "a name is a word without quotes, of letters, digits and `_`";
                self.report(codes::E_PARSE, self.here(), message.into(), None);
                self.pos += 1;
                None
            }
            _ => None,
        };
        let mut clauses: Vec<Clause> = Vec::new();
        let mut unpaired = false;
        while let Some(word) = self.clause_word() {
            let from = self.pos;
            self.first = from;
            self.unit = from;
            let text = self.span_at(from).of(self.text).to_string();
            self.pos += 1;
            let what = format!("the value of `{text}`");
            self.sweep();
            let value = if word == RelWord::Through {
                self.listed(CLAUSE, &what)
            } else {
                self.value(CLAUSE, &what)
            };
            if invalid(&value) {
                self.skip_comments();
            }
            let span = self.span_of(from, self.pos);
            let open = clauses.last().is_some_and(|c| c.word == RelWord::From);
            if (word == RelWord::To) != open
                && !unpaired
                && !clauses.iter().any(|c| invalid(&c.value))
            {
                unpaired = true;
                self.unpaired(
                    if open {
                        clauses.last().map(|c| c.span)
                    } else {
                        None
                    },
                    span,
                );
            }
            clauses.push(Clause { word, value, span });
        }
        if let Some(last) = clauses
            .last()
            .filter(|c| c.word == RelWord::From && !unpaired && !invalid(&c.value))
        {
            self.unpaired(Some(last.span), last.span);
        }
        self.unit = start;
        let place = if &*kind.text == "group" {
            Place::Open
        } else {
            Place::Fields
        };
        let body = self.may_have_body(place);
        let ends = self.at_end() || matches!(self.raw(0), Some(Tok::Punct(P::RBrace | P::Comma)));
        if body.is_none() && !ends {
            return self.expected(if clauses.is_empty() && name.is_none() {
                "a name, a clause, a body or the end of the line"
            } else {
                "a clause, a body or the end of the line"
            });
        }
        Ok(Stmt::Block {
            kind,
            name,
            clauses,
            body,
        })
    }

    /// The relation word at the next token, on this line or the next: "a line that begins with a relation word not
    /// followed by a colon continues the previous statement" (9.1).
    fn clause_word(&self) -> Option<RelWord> {
        let word = relation(self.raw_word(0)?)?;
        (!self.is_raw(1, P::Colon)).then_some(word)
    }

    /// Takes the `in` of a `for` or a `define`, on this line or the next: it is a relation word, and the rule of
    /// `clause_word` holds for it too. What follows it belongs to its line.
    fn goes_on_in(&mut self) -> bool {
        let found = self.clause_word() == Some(RelWord::In);
        if found {
            self.first = self.pos;
            self.pos += 1;
        }
        found
    }

    /// `from` and `to` are one clause.
    fn unpaired(&mut self, from: Option<ByteSpan>, to: ByteSpan) {
        let (span, message) = match from {
            Some(span) => (span, "`from` is followed by `to`: `from a to b`"),
            None => (to, "`to` needs a `from` before it: `from a to b`"),
        };
        self.report(codes::E_PARSE, span, message.into(), None);
    }

    // ---- Types ----

    fn type_source(&mut self) -> TypeSource {
        self.sweep();
        let (ty, span, (tokens, marks)) = self.region(TYPE, |p| {
            let ty = p.type_()?;
            if p.at_end()
                || matches!(
                    p.peek(),
                    Some(Tok::Punct(P::Assign | P::LBrace | P::RBrace))
                )
            {
                return Ok(ty);
            }
            p.expected("`|`, `=`, `{` or the end of the line")
        });
        if ty.is_err() {
            self.skip_comments();
        }
        TypeSource {
            ty: ty.unwrap_or_else(TypeExpr::Invalid),
            span,
            tokens,
            marks,
        }
    }

    fn type_(&mut self) -> Parsed<TypeExpr> {
        let first = self.type_atom()?;
        if !self.is(P::Pipe) {
            return Ok(first);
        }
        let mut any = vec![first];
        while self.eat(P::Pipe) {
            any.push(self.type_atom()?);
        }
        Ok(TypeExpr::Either(any))
    }

    fn type_atom(&mut self) -> Parsed<TypeExpr> {
        self.deeper()?;
        let atom = self.type_atom_inner()?;
        self.shallower();
        Ok(atom)
    }

    fn type_atom_inner(&mut self) -> Parsed<TypeExpr> {
        if self.is(P::LParen) {
            self.enter();
            let mut items = vec![self.type_()?];
            while self.another(P::RParen) {
                items.push(self.type_()?);
            }
            self.leave(P::RParen, "`,` or `)`")?;
            return Ok(TypeExpr::Tuple(items));
        }
        let Some(Tok::Ident(name)) = self.peek().cloned() else {
            return self.expected("a type");
        };
        if statement_word(&name) {
            return self.expected("a type");
        }
        self.pos += 1;
        if &*name == "List" {
            self.expect(P::Lt, "`<` and the type of the items")?;
            let item = self.type_()?;
            self.expect(P::Gt, "`>`")?;
            return Ok(TypeExpr::List(Box::new(item)));
        }
        if !self.is(P::LParen) {
            return Ok(TypeExpr::Name(name, None));
        }
        self.enter();
        // The printer's spelling of a stored type that cannot be read (2.4).
        if &*name == "invalid" {
            if let Some((text, count)) = self.raw_lines(0) {
                self.pos += count;
                self.leave(P::RParen, "`)`")?;
                return Ok(TypeExpr::Invalid(text.into()));
            }
        }
        let low = self.bound()?;
        let high = if self.eat(P::DotDot) {
            Some(self.bound()?)
        } else {
            None
        };
        self.leave(P::RParen, "`..` or `)`")?;
        Ok(TypeExpr::Name(name, Some((low, high))))
    }
}
