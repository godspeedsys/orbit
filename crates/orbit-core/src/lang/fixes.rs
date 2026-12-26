//! Work package: Language. Implements the fixes that diagnostics carry (2.8, 9.5).
//!
//! Most fixes are made where the mistake is found: a [`Fix`] is a list of ops, "an edit like any other" (10.2). Three things
//! are added here. A mistake in what makes a statement (a missing `let`, a `;`, an open brace) belongs to no record, so its
//! correction is an edit of the text and not an op: [`repairs`] offers both kinds for a bare file. [`fix_text`] applies
//! those that leave no choice, for `orbit fix`. And the fixes of diagnostics that only the engine can raise, where a wall ends or a box lands,
//! are made by functions here, so that the words of the language are written in one place.

use std::collections::{BTreeMap, BTreeSet};

use crate::diag::{codes, Diag, Fix, Severity};
use crate::doc::{Document, Op, RecordKind};
use crate::expr::{BinOp, ExprSrc, Node};
use crate::ids::{RecordId, Sym};
use crate::kinds::Catalog;
use crate::lang::bare::{bare_with, Bare};
use crate::lang::expr::lexer::{ByteSpan, Problem};
use crate::lang::expr::names::distance;
use crate::lang::expr::parse::parse_expr;
use crate::lang::expr::text::{expr_text, read_id, spell_id};
use crate::lang::parser::problems;
use crate::lang::patch::patch_all;

/// What a repair of a bare file changes.
#[derive(Clone, Debug, PartialEq)]
pub enum How {
    /// An edit of the document, which [`patch_all`] writes into the text.
    Ops(Vec<Op>),
    /// Pieces of the text, from byte to byte, and what replaces them.
    Text(Vec<((u32, u32), String)>),
}

/// One machine-applicable correction of a bare file.
#[derive(Clone, Debug, PartialEq)]
pub struct Repair {
    /// The diagnostic that it answers, by its place in `Bare.diags`.
    pub diag: usize,
    pub title: String,
    pub how: How,
}

impl Repair {
    /// The text with this correction in it, and nothing else changed. `bare` is the document of the text.
    pub fn apply(&self, text: &str, bare: &Bare, catalog: &Catalog) -> Result<String, Diag> {
        match &self.how {
            How::Ops(ops) => patch_all(text, &bare.doc, &bare.map, ops, catalog),
            How::Text(edits) => Ok(replaced(text, edits)),
        }
    }
}

fn replaced(text: &str, edits: &[((u32, u32), String)]) -> String {
    let mut all: Vec<&((u32, u32), String)> = edits.iter().collect();
    all.sort();
    let (mut out, mut from) = (String::new(), 0);
    for ((a, b), new) in all {
        let (a, b) = (*a as usize, *b as usize);
        if a >= from {
            out.push_str(ByteSpan::new(from, a).of(text));
            out.push_str(new);
            from = b;
        }
    }
    out.push_str(ByteSpan::new(from, text.len()).of(text));
    out
}

/// The corrections of a bare file, in the order of its diagnostics: for each its own fixes, or else the edit of the text
/// that the parser knows.
pub fn repairs(text: &str, bare: &Bare) -> Vec<Repair> {
    let known = problems(text);
    let mut out = Vec::new();
    for (n, d) in bare.diags.iter().enumerate() {
        out.extend(d.fixes.iter().map(|f| Repair {
            diag: n,
            title: f.title.clone(),
            how: How::Ops(f.ops.clone()),
        }));
        if !d.fixes.is_empty() {
            continue;
        }
        let more = written_twice(text, bare, d);
        let more = more.or_else(|| {
            let at = bare.map.locate(d.at.as_ref()?);
            let mut same = known
                .iter()
                .filter(|p| p.code == d.code && p.message == d.message);
            let p = match at {
                Some(at) => same.find(|p| p.span.start <= at.end && at.start <= p.span.end),
                None => same.next(),
            };
            in_text(text, p?)
        });
        out.extend(more.map(|(title, how)| Repair {
            diag: n,
            title,
            how,
        }));
    }
    out
}

/// A field that is given twice keeps the value that the document has.
fn written_twice(text: &str, bare: &Bare, d: &Diag) -> Option<(String, How)> {
    let at = d.at.as_ref().filter(|_| d.code == codes::E_PARAM_BOTH)?;
    let span = bare.map.locate(at)?;
    let word = text.get(span.start as usize..span.end as usize)?;
    let record = bare.doc.records.get(&at.record)?;
    // The key of a parameter of a definition is its id.
    let (field, f) = record.fields.iter().find(|(key, _)| {
        let param = read_id(key).and_then(|id| bare.doc.records.get(&id)?.name.as_ref());
        &***key == word || param.is_some_and(|n| &**n == word)
    })?;
    let (id, field, value) = (at.record, field.clone(), Some(f.value.clone()?));
    let title = format!("keep one `{word}`");
    Some((title, How::Ops(vec![Op::SetField { id, field, value }])))
}

fn in_text(text: &str, p: &Problem) -> Option<(String, How)> {
    let span = p.span.of(text);
    if p.code == codes::E_COMMENT && span.starts_with("/*") {
        return Some(line_comments(text, p.span, span));
    }
    let (at, mut new) = p.edit.clone()?;
    let rest = text.get(at.end as usize..).unwrap_or("");
    let rest = rest.lines().next().unwrap_or("").trim_start();
    if new == "\n" && (rest.is_empty() || rest.starts_with("//")) {
        // The line ends there already.
        new.clear();
    }
    let old = at.of(text);
    let title = match (&*old.replace(char::is_whitespace, ""), new.trim()) {
        (_, "") if new.contains('\n') => "start a new line".to_string(),
        (old, "") => format!("leave out `{old}`"),
        ("", new) => format!("write `{new}`"),
        (_, new) => format!("write `{new}` for `{}`", old.trim()),
    };
    Some((title, How::Text(vec![((at.start, at.end), new)])))
}

/// `/* … */` as comments that run to the end of their lines.
fn line_comments(text: &str, at: ByteSpan, span: &str) -> (String, How) {
    let inner = span.strip_prefix("/*").unwrap_or(span);
    let inner = inner.strip_suffix("*/").unwrap_or(inner);
    let before = text.get(..at.start as usize).unwrap_or("");
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = before.get(start..).unwrap_or("");
    let by: String = line
        .chars()
        .take_while(|c| [' ', '\t'].contains(c))
        .collect();
    let lines = inner
        .lines()
        .map(|l| l.trim().trim_start_matches('*').trim());
    let lines = lines.filter(|l| !l.is_empty()).map(|l| format!("// {l}"));
    let mut new = lines.collect::<Vec<_>>().join(&format!("\n{by}"));
    let rest = text.get(at.end as usize..).unwrap_or("");
    if !rest.lines().next().unwrap_or("").trim().is_empty() {
        new += &format!("\n{by}");
    }
    let title = "write it with `//`".to_string();
    (title, How::Text(vec![((at.start, at.end), new)]))
}

/// What [`fix_text`] has done.
#[derive(Debug)]
pub struct Fixed {
    pub text: String,
    /// The mistakes that were corrected, in order, and what was done.
    pub done: Vec<(Diag, String)>,
    /// The document of the text, with the diagnostics that are left.
    pub bare: Bare,
}

/// The word that a correction replaces and the word it writes, when it does just that.
fn words<'t>(old: &'t str, new: &'t str) -> Option<(&'t str, &'t str)> {
    let of_word = |c: char| c.is_alphanumeric() || c == '_';
    let same = |(a, b): &((usize, char), char)| a.1 == *b;
    let from = old.char_indices().zip(new.chars()).take_while(same).last();
    let mut from = from.map_or(0, |((at, c), _)| at + c.len_utf8());
    let ends = (old.get(from..)?, new.get(from..)?);
    let back = ends.0.chars().rev().zip(ends.1.chars().rev());
    let mut back: usize = back
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    // The word goes on as far as letters stand on both sides of the difference.
    let word = old.get(..from)?.chars().rev().take_while(|c| of_word(*c));
    from -= word.map(char::len_utf8).sum::<usize>();
    let word = old.get(old.len() - back..)?.chars();
    back -= word
        .take_while(|c| of_word(*c))
        .map(char::len_utf8)
        .sum::<usize>();
    let part = |text: &'t str| text.get(from..text.len().checked_sub(back)?);
    let whole = |w: &&str| !w.is_empty() && w.chars().all(of_word);
    Some((part(old).filter(whole)?, part(new).filter(whole)?))
}

/// A state of the text while [`fix_text`] works on it.
#[derive(Clone)]
struct State {
    text: String,
    bare: Bare,
    done: Vec<(Diag, String)>,
}

/// How often each error stands in a file.
fn errors(bare: &Bare) -> BTreeMap<(&'static str, &str), usize> {
    let mut out = BTreeMap::new();
    for d in bare.diags.iter().filter(|d| d.severity == Severity::Error) {
        *out.entry((d.code, &*d.message)).or_default() += 1;
    }
    out
}

impl State {
    fn new(name: &str, text: String, catalog: &Catalog) -> State {
        State {
            bare: bare_with(name, &text, catalog),
            text,
            done: Vec::new(),
        }
    }

    fn count(&self, d: &Diag) -> usize {
        let same = |e: &&Diag| e.code == d.code && e.message == d.message;
        self.bare.diags.iter().filter(same).count()
    }

    /// The errors that another state did not have.
    fn added<'s>(&'s self, before: &State) -> Vec<(&'static str, &'s str)> {
        let known = errors(&before.bare);
        let new = errors(&self.bare).into_iter();
        new.filter(|(e, n)| known.get(e).is_none_or(|k| n > k))
            .map(|(e, _)| e)
            .collect()
    }

    /// The states that one correction leads to, each with what kind it is. Only what leaves no choice counts: the one fix
    /// of a diagnostic, or the one name that is nearer than all others. A name that shadows another is no mistake in what
    /// the text says, and the name its warning offers is made up.
    fn next<'s>(
        &'s self,
        name: &'s str,
        catalog: &'s Catalog,
        only: impl Fn(&Diag) -> bool + 's,
    ) -> impl Iterator<Item = (bool, State)> + 's {
        let mut of: BTreeMap<usize, Vec<Repair>> = BTreeMap::new();
        for r in repairs(&self.text, &self.bare) {
            of.entry(r.diag).or_default().push(r);
        }
        // Each statement moved out of a body goes directly behind the block (`E-NEST`), so the last one goes first.
        let nest = |n: &usize| {
            let d = self.bare.diags.get(*n);
            d.is_some_and(|d| d.code == codes::E_NEST)
        };
        let mut order: Vec<usize> = of.keys().copied().collect();
        let mut nested: Vec<usize> = order.iter().copied().filter(nest).collect();
        for n in order.iter_mut().filter(|n| nest(n)) {
            *n = nested.pop().unwrap_or(*n);
        }
        order.into_iter().filter_map(move |n| {
            let all = of.remove(&n)?;
            let d = self.bare.diags.get(n).filter(|d| only(d))?;
            if matches!(d.code, codes::W_SHADOW | codes::W_SHADOW_BUILTIN) {
                return None;
            }
            let (r, text) = self.without_doubt(d, all, catalog)?;
            let mut next = State::new(name, text, catalog);
            if next.count(d) >= self.count(d) {
                return None;
            }
            next.done = self.done.clone();
            next.done.push((d.clone(), r.title));
            Some((matches!(r.how, How::Text(_)), next))
        })
    }

    /// The correction of a diagnostic that needs nobody to choose it, and the text after it.
    fn without_doubt(
        &self,
        d: &Diag,
        all: Vec<Repair>,
        catalog: &Catalog,
    ) -> Option<(Repair, String)> {
        let apply = |r: Repair| {
            let new = r.apply(&self.text, &self.bare, catalog).ok()?;
            let far = words(&self.text, &new).map(|(a, b)| {
                let len = a.chars().count().max(b.chars().count());
                (distance(&a.to_lowercase(), &b.to_lowercase()), len)
            });
            Some((far, r, new))
        };
        let several = all.len() > 1;
        let all: Option<Vec<_>> = all.into_iter().map(apply).collect();
        let mut all = all?;
        let guess = matches!(
            d.code,
            codes::E_NAME_UNKNOWN
                | codes::E_KIND_UNKNOWN
                | codes::W_PARAM_UNKNOWN
                | codes::E_ANCHOR
        );
        if several {
            if all.iter().any(|(far, ..)| far.is_none()) {
                return None;
            }
            all.sort_by_key(|(far, ..)| *far);
            let far = |n: usize| all.get(n).and_then(|(far, ..)| *far).map(|(d, _)| d);
            if !guess || far(0) == far(1) {
                return None;
            }
        }
        let (far, r, new) = all.into_iter().next()?;
        // Two names of which more than half is different have nothing to do with each other.
        let alike = far.is_none_or(|(d, len)| 2 * d <= len);
        (alike || !guess).then_some((r, new))
    }

    /// The state in which no error is left that `before` did not have, by correcting those that a fix has brought to
    /// light: what is wrong in a `rof` can be seen only once it is a `roof`.
    fn settled(mut self, before: &State, name: &str, catalog: &Catalog) -> Option<State> {
        let mut seen = BTreeSet::from([before.text.clone(), self.text.clone()]);
        loop {
            let added = self.added(before);
            if added.is_empty() {
                return Some(self);
            }
            let is_new = |d: &Diag| added.contains(&(d.code, &*d.message));
            let next = self.next(name, catalog, is_new);
            let next = next.map(|(_, s)| s).find(|s| !seen.contains(&s.text));
            let next = next?;
            seen.insert(next.text.clone());
            self = next;
        }
    }
}

/// Applies the machine-applicable fixes of a bare file in place, as far as nobody has to choose: of several names only one
/// that is nearer than the others is written, and no face or field is picked. The rest stay with their diagnostics, whose
/// fixes [`repairs`] lists.
///
/// A fix is taken back when its diagnostic stays, or when the file then has an error that it did not have before and that
/// no fix mends. What corrects the syntax is certain, and lets the statement be checked for the first time, so there it is
/// enough that the errors do not grow in number.
pub fn fix_text(name: &str, text: &str, catalog: &Catalog) -> Fixed {
    let mut now = State::new(name, text.into(), catalog);
    let mut seen: BTreeSet<String> = BTreeSet::from([text.to_string()]);
    loop {
        let count = |s: &State| errors(&s.bare).values().sum::<usize>();
        let kept = |(syntax, new): (bool, State)| {
            let settled = new.clone().settled(&now, name, catalog);
            let kept = settled.or_else(|| (syntax && count(&new) <= count(&now)).then_some(new));
            kept.filter(|s| !seen.contains(&s.text))
        };
        let next = now.next(name, catalog, |_| true).find_map(kept);
        let Some(next) = next else {
            return Fixed {
                text: now.text,
                done: now.done,
                bare: now.bare,
            };
        };
        seen.insert(next.text.clone());
        now = next;
    }
}

// ---- The fixes of what the engine finds ----

fn text_of<'d>(doc: &'d Document, id: RecordId, field: &str) -> Option<&'d str> {
    let f = doc.records.get(&id)?.fields.get(field)?;
    f.value.as_ref().map(|v| &*v.0)
}

/// States one field: `text` is in the stored form, with ids for names. For the rows whose fix is a value that the engine
/// knows: the height of `E-CYCLE` (3.2), the top of `W-CAP-PARTIAL` (4.5), the `at` of `E-FLOOR-DUP` (4.7).
pub fn state(title: &str, id: RecordId, field: &str, text: &str) -> Fix {
    let (field, value) = (Sym::from(field), Some(ExprSrc(text.into())));
    Fix {
        title: title.into(),
        ops: vec![Op::SetField { id, field, value }],
    }
}

/// `E-REF-DANGLING` (3.5): brings a deleted record back, with everything it stands in.
pub fn restore(doc: &Document, id: RecordId) -> Option<Fix> {
    let own = doc.records.get(&id)?;
    let up = std::iter::once(own).chain(doc.ancestors(id));
    let gone = up.filter(|r| r.deleted).map(|r| Op::Restore { id: r.id });
    let mut ops: Vec<Op> = gone.collect();
    ops.reverse();
    let title = "bring it back".into();
    (!ops.is_empty()).then_some(Fix { title, ops })
}

/// `W-ON-OUTSIDE` (4.2, 9.5): `box b on yard at (1m, 4m)` measured from the corner of `yard` and not from its origin, `at
/// yard.sw + (1m, 4m)`. None for a block that is not `on` one block, or has no `at`.
pub fn from_corner(doc: &Document, block: RecordId) -> Option<Fix> {
    let host = text_of(doc, block, "on")?;
    if !matches!(parse_expr(host).0.node, Node::Ref(_)) {
        return None;
    }
    let at = text_of(doc, block, "at")?;
    // What binds less than `+` stands in parentheses. A sum needs none: the corner and its terms are added in turn.
    let loose = match parse_expr(at).0.node {
        Node::If(..) | Node::Range(..) => true,
        Node::Binary(op, ..) => !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div),
        _ => false,
    };
    let whole = match loose {
        true => format!("{host}.sw + ({at})"),
        false => format!("{host}.sw + {at}"),
    };
    Some(state("measure it from the corner", block, "at", &whole))
}

/// `W-WALL-NEAR` (4.6, 9.5): the wall ends at the face, `to <face>`. `end` is `from` or `to`, and `face` is the name of the
/// face at the block, as in `south`. None for a wall that is drawn `along` a path.
pub fn end_at_face(
    doc: &Document,
    wall: RecordId,
    end: &str,
    block: RecordId,
    face: &str,
) -> Option<Fix> {
    text_of(doc, wall, end)?;
    let title = "end it at the face";
    Some(state(
        title,
        wall,
        end,
        &format!("{}.{face}", spell_id(block)),
    ))
}

/// `W-WALL-NEAR` where the gap is the thickness of the wall itself: it lies on the other side of its line. `side` is `left`,
/// `right`, `inside` or `outside`.
pub fn justify(wall: RecordId, side: &str) -> Fix {
    let title = "lay it on the other side of its line";
    state(title, wall, "justify", side)
}

/// Writes out targets that a block has by itself (4.5: `orbit fix` writes them), behind those that its clause has.
/// `field` is `through`, `cut_by`, `under` or `fuse`. None when the clause has all of them, or is no list of names.
pub fn write_targets(
    doc: &Document,
    block: RecordId,
    field: &str,
    targets: &[RecordId],
) -> Option<Fix> {
    if doc.records.get(&block)?.kind == RecordKind::Group {
        return None;
    }
    let mut all: Vec<String> = match text_of(doc, block, field) {
        None => Vec::new(),
        Some(text) => match parse_expr(text).0.node {
            Node::List(items) => items.iter().map(expr_text).collect(),
            Node::Ref(_) => vec![text.into()],
            _ => return None,
        },
    };
    let before = all.len();
    for t in targets.iter().map(|t| spell_id(*t)) {
        if !all.contains(&t) {
            all.push(t);
        }
    }
    let text = format!("[{}]", all.join(", "));
    let title = format!("write out what it goes `{field}`");
    let title = match field {
        "through" | "under" => title,
        _ => format!("write out its `{field}`"),
    };
    (all.len() > before).then(|| state(&title, block, field, &text))
}
