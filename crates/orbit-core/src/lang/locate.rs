//! Work package: Language. The last step of `parse`: numbers the records of a tree, builds its source map (2.8), makes the
//! checks that need a statement and what stands round it (`E-NEST`, a field given twice), and turns the problems of the
//! lexer and the parser into diagnostics with a `Loc` and, where one edit of a record mends them, a fix.

use crate::diag::{codes, Diag, Fix};
use crate::doc::keys;
use crate::doc::Op;
use crate::expr::{self, ExprSrc};
use crate::ids::{Loc, RecordId, Sym};
use crate::kinds::RelWord;
use crate::lang::ast::{Args, Ast, Body, Clause, Entry, Field, Item, Name, Stmt, Trivia};
use crate::lang::expr::lexer::{lex_value, ByteSpan, Problem, Tok};
use crate::lang::expr::parse::{error, parse_expr, relation_word, token_range, Parser, Source};
use crate::lang::sourcemap::Lines;
use crate::lang::{SourceMap, Span};

/// A field as it stands in the text.
struct Place {
    key: Sym,
    /// What a new text of the field replaces.
    span: ByteSpan,
    value: ByteSpan,
    tokens: Vec<ByteSpan>,
}

/// A statement: where it stands and what its diagnostics and fixes need to know of it.
struct Node {
    id: RecordId,
    /// Its comments included.
    span: ByteSpan,
    parent: Option<usize>,
    fields: Vec<Place>,
    /// The comments of its note.
    comments: Vec<ByteSpan>,
    note: Option<String>,
    /// A field that is given twice has been reported.
    twice: bool,
}

struct Walk<'t> {
    text: &'t str,
    lines: Lines<'t>,
    map: SourceMap,
    /// In source order, a statement before those in it; the first is the file.
    nodes: Vec<Node>,
    problems: Vec<(Problem, Vec<Fix>)>,
    count: u32,
}

/// What a statement in the body of a block needs to know to be moved out of it.
#[derive(Clone)]
struct Owner {
    id: RecordId,
    /// The record that holds the owner; None for the file.
    parent: Option<RecordId>,
    /// "the body of a `wall`"
    what: String,
    /// The owner's name, when it is a block and has one.
    name: Option<Sym>,
}

pub(crate) fn locate(text: &str, ast: &mut Ast, parser: &Parser) -> (SourceMap, Vec<Diag>) {
    let whole = ast.body.span;
    let mut walk = Walk {
        text,
        lines: Lines::new(text),
        map: SourceMap::default(),
        nodes: vec![Node {
            id: RecordId::NIL,
            span: whole,
            parent: None,
            fields: Vec::new(),
            comments: Vec::new(),
            note: None,
            twice: false,
        }],
        problems: Vec::new(),
        count: 0,
    };
    let file = walk.lines.span(whole);
    walk.map.statements.insert(RecordId::NIL, file);
    walk.fields(0, &ast.body);
    walk.items(0, &mut ast.body, None);
    ast.records = walk.count;
    let found = parser.problems.iter().map(|p| (p.clone(), Vec::new()));
    walk.problems.extend(found);
    walk.problems.sort_by_key(|(p, _)| p.span);
    let diags = walk.diagnostics(parser);
    (walk.map, diags)
}

impl Walk<'_> {
    fn spans(&self, tokens: &[ByteSpan]) -> Vec<Span> {
        tokens.iter().map(|t| self.lines.span(*t)).collect()
    }

    fn node(&mut self, parent: usize, span: ByteSpan, trivia: &Trivia) -> (usize, RecordId) {
        self.count = self.count.saturating_add(1);
        let id = RecordId(u128::from(self.count));
        let comments = trivia
            .attached()
            .iter()
            .chain(&trivia.inner)
            .chain(&trivia.trailing);
        let comments: Vec<ByteSpan> = comments.map(|c| c.span).collect();
        let span = comments.iter().fold(span, |s, c| s.to(*c));
        self.map.statements.insert(id, self.lines.span(span));
        self.nodes.push(Node {
            id,
            span,
            parent: Some(parent),
            fields: Vec::new(),
            comments,
            note: trivia.note(),
            twice: false,
        });
        (self.nodes.len() - 1, id)
    }

    /// Records a field. One given twice is a mistake; the first is the one the map knows.
    fn place(
        &mut self,
        node: usize,
        key: &str,
        span: ByteSpan,
        value: ByteSpan,
        tokens: &[ByteSpan],
    ) {
        let spans = self.spans(tokens);
        let whole = self.lines.span(span);
        let Some(n) = self.nodes.get_mut(node) else {
            return;
        };
        if n.fields.iter().any(|f| &*f.key == key) {
            // A line that was meant to begin a statement and continues one gives several fields again: one mistake.
            if std::mem::replace(&mut n.twice, true) {
                return;
            }
            let key_span = ByteSpan::new(span.start as usize, span.start as usize + key.len());
            let problem = Problem {
                code: codes::E_PARAM_BOTH,
                span: key_span,
                message: format!("`{key}` is given twice"),
                edit: None,
                hard: false,
            };
            self.problems.push((problem, Vec::new()));
            return;
        }
        let odd = tokens.iter().filter_map(|t| self.lines.odd_end(*t));
        self.map.ends.extend(odd);
        n.fields.push(Place {
            key: key.into(),
            span,
            value,
            tokens: tokens.to_vec(),
        });
        self.map.fields.insert((n.id, key.into()), (whole, spans));
    }

    fn source(&mut self, node: usize, key: &str, source: &Source) {
        self.place(node, key, source.span, source.span, &source.tokens);
    }

    fn word(&mut self, node: usize, key: &str, name: &Name) {
        self.place(node, key, name.span, name.span, &[name.span]);
    }

    fn fields(&mut self, node: usize, body: &Body) {
        for f in body.fields() {
            self.place(node, &f.key.text, f.span, f.value.span, &f.value.tokens);
        }
    }

    fn items(&mut self, parent: usize, body: &mut Body, owner: Option<&Owner>) {
        let holder = self
            .nodes
            .get(parent)
            .map(|n| n.id)
            .filter(|id| *id != RecordId::NIL);
        for entry in &mut body.entries {
            let Entry::Item(item) = entry else {
                continue;
            };
            let (node, id) = self.node(parent, item.span, &item.trivia);
            item.id = id;
            if let Some(owner) = owner {
                self.nested(item, owner);
            }
            if let Some(name) = item.stmt.name() {
                self.map.names.insert(id, self.lines.span(name.span));
            }
            self.item(node, item, holder);
        }
    }

    fn item(&mut self, node: usize, item: &mut Item, parent: Option<RecordId>) {
        let id = item.id;
        let nests = item.stmt.nests();
        match &mut item.stmt {
            Stmt::Let { args, value, .. } => {
                if let Some(Args { span, tokens, .. }) = args {
                    let inside = ByteSpan::new(
                        span.start as usize + 1,
                        (span.end as usize).saturating_sub(1),
                    );
                    self.place(node, keys::ARGS, inside, inside, tokens);
                }
                self.source(node, keys::VALUE, value);
            }
            Stmt::Param {
                ty, default, body, ..
            } => {
                self.place(node, keys::TYPE, ty.span, ty.span, &ty.tokens);
                if let Some(default) = default {
                    self.source(node, keys::DEFAULT, default);
                }
                if let Some(body) = body {
                    self.fields(node, body);
                    self.items(node, body, Some(&owner(id, parent, "a `param`", None)));
                }
            }
            Stmt::Define {
                name,
                host,
                class,
                body,
            } => {
                let mut from = name.span.end as usize;
                for (key, word) in [(keys::HOST, host), (keys::CLASS, class)] {
                    if let Some(word) = word {
                        // The word `in` or `as` before it is part of the field.
                        let gap = ByteSpan::new(from, word.span.start as usize).of(self.text);
                        let start = from + (gap.len() - gap.trim_start().len());
                        let span = ByteSpan::new(start, word.span.end as usize);
                        self.place(node, key, span, word.span, &[word.span]);
                        from = word.span.end as usize;
                    }
                }
                self.fields(node, body);
                self.items(node, body, None);
            }
            Stmt::For { var, over, body } => {
                self.word(node, keys::VAR, var);
                self.source(node, keys::IN, over);
                self.items(node, body, None);
            }
            Stmt::If {
                cond,
                then,
                otherwise,
            } => {
                self.source(node, keys::COND, cond);
                self.items(node, then, None);
                if let Some(other) = otherwise {
                    let (arm, id) = self.node(node, other.span, &other.trivia);
                    other.id = id;
                    self.items(arm, &mut other.body, None);
                }
            }
            Stmt::Require { cond, message } => {
                self.source(node, keys::COND, cond);
                if let Some(message) = message {
                    self.source(node, keys::MESSAGE, message);
                }
            }
            Stmt::Defaults { kind, body } => {
                let what = format!("a `defaults {}`", kind.text);
                self.fields(node, body);
                self.items(node, body, Some(&owner(id, parent, &what, None)));
            }
            Stmt::Block {
                kind,
                name,
                clauses,
                body,
            } => {
                // What follows a value that did not parse may be the clauses of another statement.
                let broken = clauses
                    .iter()
                    .any(|c| matches!(c.value.expr.node, expr::Node::Invalid(_)));
                if let Some(n) = self.nodes.get_mut(node) {
                    n.twice = broken;
                }
                for Clause { word, value, span } in clauses {
                    self.place(node, relation_word(*word), *span, value.span, &value.tokens);
                }
                if let Some(body) = body {
                    self.fields(node, body);
                    let what = format!("a `{}`", kind.text);
                    let owner = owner(id, parent, &what, name.as_ref().map(|n| n.text.clone()));
                    self.items(node, body, (!nests).then_some(&owner));
                }
            }
            Stmt::Section { body, .. } => {
                self.fields(node, body);
                self.items(node, body, None);
            }
            Stmt::Invalid(_) => {}
        }
    }

    /// "In the body of any other block a statement is `E-NEST`, with the fix that moves it out beside the block and gives
    /// it `in` or `on` that block" (9.2).
    fn nested(&mut self, item: &Item, owner: &Owner) {
        // What does not parse has its diagnostic already.
        if let Stmt::Invalid(_) = item.stmt {
            return;
        }
        // Each goes directly behind the block, so that a fix is right by itself. Whoever applies those of several
        // statements of one body begins with the last, and they keep their order.
        let mut ops = vec![Op::Move {
            id: item.id,
            parent: owner.parent,
            after: Some(owner.id),
        }];
        let mut title = "move it out beside the block".to_string();
        let head = match &item.stmt {
            Stmt::Block {
                kind,
                clauses,
                body,
                ..
            } => {
                if let Some(name) = owner
                    .name
                    .as_ref()
                    .filter(|_| !placed(clauses, body.as_ref()))
                {
                    let word = if hosted(&kind.text) { "in" } else { "on" };
                    title = format!("move it out and write `{word} {name}`");
                    ops.push(Op::SetField {
                        id: item.id,
                        field: word.into(),
                        value: Some(ExprSrc(name.clone())),
                    });
                }
                kind.span
            }
            _ => ByteSpan::new(item.span.start as usize, item.span.start as usize + 1),
        };
        let problem = Problem {
            code: codes::E_NEST,
            span: head,
            message: format!(
                "a statement cannot stand in the body of {}: only the file, a `group`, a `define`, a `for` and an `if` hold statements",
                owner.what
            ),
            edit: None,
            hard: false,
        };
        self.problems.push((problem, vec![Fix { title, ops }]));
    }

    // ---- Diagnostics ----

    fn diagnostics(&mut self, parser: &Parser) -> Vec<Diag> {
        let problems = std::mem::take(&mut self.problems);
        let edits: Vec<(ByteSpan, String)> = problems
            .iter()
            .filter_map(|(p, _)| p.edit.clone())
            .collect();
        let mut out = Vec::new();
        // Those of the statement the last problem was in: the next is often in it too.
        let mut tokens: (Option<usize>, Vec<ByteSpan>) = (None, Vec::new());
        for (problem, mut fixes) in problems {
            let at = self.innermost(problem.span);
            let Some(node) = self.nodes.get(at) else {
                continue;
            };
            let inside =
                |p: &&Place| p.span.contains(problem.span) && problem.code != codes::E_NEST;
            let field = node.fields.iter().find(inside);
            let loc = match field {
                // Before the value is the key or the colon: the field as a whole.
                Some(f) if problem.span.start < f.value.start => Loc {
                    record: node.id,
                    field: Some(f.key.clone()),
                    tokens: None,
                },
                Some(f) => Loc {
                    record: node.id,
                    field: Some(f.key.clone()),
                    tokens: Some(token_range(&f.tokens, problem.span)),
                },
                None => {
                    if tokens.0 != Some(at) {
                        tokens = (Some(at), lexemes(parser, node.span));
                    }
                    let key = (node.id, "".into());
                    if !self.map.fields.contains_key(&key) {
                        let whole = self.lines.span(node.span);
                        let spans = self.spans(&tokens.1);
                        let odd = tokens.1.iter().filter_map(|t| self.lines.odd_end(*t));
                        self.map.ends.extend(odd);
                        self.map.fields.insert(key, (whole, spans));
                    }
                    Loc {
                        record: node.id,
                        field: None,
                        tokens: Some(token_range(&tokens.1, problem.span)),
                    }
                }
            };
            if fixes.is_empty() {
                fixes.extend(match field {
                    // The note holds the comments inside a field too.
                    _ if problem.code == codes::E_COMMENT => comment(node, &problem),
                    Some(f) if problem.edit.is_some() => rewrite(self.text, node.id, f, &edits),
                    _ => None,
                });
            }
            let mut diag = error(problem.code, problem.message);
            diag.at = Some(loc);
            diag.fixes = fixes;
            out.push(diag);
        }
        out
    }

    /// The statement a span lies in: the last to begin at or before it, or the nearest round that one that reaches it.
    fn innermost(&self, span: ByteSpan) -> usize {
        let mut at = self
            .nodes
            .partition_point(|n| n.span.start <= span.start)
            .saturating_sub(1);
        while let Some(n) = self.nodes.get(at) {
            match n.parent {
                Some(parent) if !n.span.contains(span) => at = parent,
                _ => break,
            }
        }
        at
    }
}

fn owner(id: RecordId, parent: Option<RecordId>, what: &str, name: Option<Sym>) -> Owner {
    Owner {
        id,
        parent,
        what: what.into(),
        name,
    }
}

/// The block says where it stands.
fn placed(clauses: &[Clause], body: Option<&Body>) -> bool {
    let stands = |w: RelWord| {
        matches!(
            w,
            RelWord::On | RelWord::In | RelWord::Against | RelWord::From
        )
    };
    let field = |f: &Field| matches!(&*f.key.text, "on" | "in" | "against" | "from");
    clauses.iter().any(|c| stands(c.word)) || body.is_some_and(|b| b.fields().any(field))
}

/// The built-in and prelude kinds that are placed `in` a face. The parser has no catalogue, and this only chooses the
/// word a fix proposes.
fn hosted(kind: &str) -> bool {
    matches!(
        kind,
        "window"
            | "door"
            | "skylight"
            | "opening"
            | "dormer"
            | "casement"
            | "sliding_door"
            | "double_door"
    )
}

/// The tokens and comments of a statement in source order: what a range means when it lies in none of its fields.
fn lexemes(parser: &Parser, span: ByteSpan) -> Vec<ByteSpan> {
    let from = parser.toks.partition_point(|t| t.span.start < span.start);
    let tokens = parser.toks.iter().skip(from).map(|t| t.span);
    let first = parser
        .comments
        .partition_point(|(_, c)| c.span.start < span.start);
    let comments = parser.comments.iter().skip(first).map(|(_, c)| c.span);
    let within = |s: &ByteSpan| s.end <= span.end;
    let mut all: Vec<ByteSpan> = tokens
        .take_while(within)
        .chain(comments.take_while(within))
        .collect();
    all.sort();
    all
}

/// The fix that writes the field again with every correction in it.
fn rewrite(text: &str, id: RecordId, field: &Place, edits: &[(ByteSpan, String)]) -> Option<Fix> {
    let mut value = String::new();
    let mut from = field.value.start;
    for (span, new) in edits
        .iter()
        .filter(|(s, _)| field.value.contains(*s) && s.start >= field.value.start)
    {
        if span.start < from {
            continue;
        }
        value.push_str(
            ByteSpan {
                start: from,
                end: span.start,
            }
            .of(text),
        );
        value.push_str(new);
        from = span.end;
    }
    value.push_str(
        ByteSpan {
            start: from,
            end: field.value.end,
        }
        .of(text),
    );
    let mut value = one_line(&value)?;
    // `through a, b`: its value is a list whose brackets are not written.
    let list = field.tokens.first().is_some_and(|t| t.start == t.end);
    if list {
        value = format!("[{value}]");
    }
    let syntax = matches!(&*field.key, keys::TYPE | keys::ARGS | keys::VAR);
    if value.is_empty() || (!syntax && !parse_expr(&value).1.is_empty()) {
        return None;
    }
    let shown = if field.span.start == field.value.start {
        value.clone()
    } else {
        let between = ByteSpan {
            start: field.span.start,
            end: field.value.start,
        }
        .of(text);
        let colon = between.contains([':', '='])
            || edits
                .iter()
                .any(|(s, new)| new == ":" && field.span.contains(*s));
        format!("{}{} {value}", field.key, if colon { ":" } else { "" })
    };
    Some(Fix {
        title: format!("write `{shown}`"),
        ops: vec![Op::SetField {
            id,
            field: field.key.clone(),
            value: Some(ExprSrc(value.into())),
        }],
    })
}

/// The text on one line, without comments; None when it has a lexical problem.
fn one_line(text: &str) -> Option<String> {
    let lexed = lex_value(text);
    if !lexed.problems.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut end = 0;
    for t in &lexed.tokens {
        if t.span.start > end && !out.is_empty() {
            out.push(' ');
        }
        out.push_str(t.span.of(text));
        end = t.span.end;
    }
    let bad = lexed.tokens.iter().any(|t| t.tok == Tok::Bad);
    (!bad).then_some(out)
}

/// The fix for a comment of the statement that does not start with `//`: it is the note already, written again.
fn comment(node: &Node, problem: &Problem) -> Option<Fix> {
    // A `/* */` over several lines is a comment for each.
    let ours = node
        .comments
        .iter()
        .any(|c| c.contains(problem.span) || problem.span.contains(*c));
    let note = node.note.clone().filter(|_| ours)?;
    Some(Fix {
        title: "start the comment with `//`".into(),
        ops: vec![Op::SetNote {
            id: node.id,
            note: Some(note),
        }],
    })
}
