//! Adversarial tests for the lang3 track: the merging import of 10.4, the in-place patch of 2.8, fixes, card and builder.
//! Expected values are worked out from the specification, not from the code.

mod doc_support;
mod lang_common;
mod lang_import_support;
mod lang_patch_support;

use doc_support::{del, name};
use lang_common::catalog::catalog;
use lang_import_support::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::lang::{import_with, rebase_with, TextBase};

fn body(text: &str) -> &str {
    text.split_once("\n\n").map_or("", |(_, rest)| rest)
}

fn header(text: &str) -> String {
    format!("//! orbit doc={:032x}\n\n{text}", 0xd0c)
}

fn short(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('@') {
        let id = (1..0x400)
            .map(RecordId)
            .find(|id| tail.starts_with(&id.spelled()[1..]));
        out.push_str(before);
        out.push('@');
        rest = tail;
        if let Some(id) = id {
            out.push_str(&format!("{:x}", id.0));
            rest = &tail[26..];
        }
    }
    out + rest
}

fn said(op: &Op) -> String {
    let at = |p: &Option<RecordId>, a: &Option<RecordId>| {
        let under = p.map(|p| format!(" in {:x}", p.0)).unwrap_or_default();
        under + &a.map(|a| format!(" after {:x}", a.0)).unwrap_or_default()
    };
    match op {
        Op::Insert {
            id,
            parent,
            after,
            kind,
            name,
            fields,
            note,
        } => {
            let kind = short(&kind.to_text());
            let name = name.as_ref().map(|n| format!(" {n}")).unwrap_or_default();
            let mut fields: String = fields
                .iter()
                .map(|(k, v)| format!(" {}={}", short(k), short(&v.0)))
                .collect();
            if let Some(n) = note {
                fields.push_str(&format!(" // {n}"));
            }
            format!(
                "insert {:x}{}: {kind}{name}{fields}",
                id.0,
                at(parent, after)
            )
        }
        Op::SetField { id, field, value } => {
            let value = value.as_ref().map(|v| format!("= {}", short(&v.0)));
            format!(
                "set {:x}.{} {}",
                id.0,
                short(field),
                value.unwrap_or("reset".into())
            )
        }
        Op::SetName { id, name } => format!("name {:x} {}", id.0, name.as_deref().unwrap_or("-")),
        Op::SetNote { id, note } => format!("note {:x} {}", id.0, note.as_deref().unwrap_or("-")),
        Op::Move { id, parent, after } => format!("move {:x}{}", id.0, at(parent, after)),
        Op::Delete { id } => format!("delete {:x}", id.0),
        other => format!("{other:?}"),
    }
}

fn place(l: &Loc) -> String {
    let field = l.field.as_ref().map(|f| format!(".{}", short(f)));
    format!("{:x}{}", l.record.0, field.unwrap_or_default())
}

/// A document made by importing `start` into an empty one: its records get the ids 1, 2, 3 in the order of the text.
fn started(start: &str) -> (Document, TextBase) {
    let mut doc = Document::new(DocId(0xd0c));
    let empty = exported(&doc);
    let out = import_with(&doc, &empty, start, &mut Ids(1), catalog())
        .unwrap_or_else(|d| panic!("{start}\n{d:#?}"));
    doc.apply(&change(0xc1, out.ops));
    doc.check().unwrap();
    let base = exported(&doc);
    (doc, base)
}


// ---- A differential fuzz: texts edited as an author edits them, against the bare reading of the same text ----

use lang_patch_support::{bare, shape};
use orbit_core::diag::Severity;

/// The seeds of a fuzz run: few by default, and as many as `ATTACK_SEEDS` says for a long run in a release build.
fn seeds(few: u64) -> std::ops::Range<u64> {
    let many = std::env::var("ATTACK_SEEDS").ok().and_then(|n| n.parse().ok());
    1..many.unwrap_or(few)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// The statements of a text: (start, end) in bytes with their comments, their record and whether it has a name token.
fn statements(text: &str) -> Vec<(usize, usize, RecordId)> {
    let b = bare(text);
    let mut out: Vec<(usize, usize, RecordId)> = b
        .map
        .statements
        .iter()
        .filter(|(id, _)| **id != RecordId::NIL)
        .filter(|(id, _)| b.doc.records.get(id).is_some_and(|r| r.kind != RecordKind::Else))
        .map(|(id, s)| (s.start as usize, s.end as usize, *id))
        .collect();
    out.sort();
    out
}

/// Grows a span to whole lines.
fn lines(text: &str, a: usize, b: usize) -> (usize, usize) {
    let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
    let end = text[b..].find('\n').map_or(text.len(), |i| b + i + 1);
    (start, end)
}

fn word_replace(text: &str, from: &str, to: &str) -> String {
    let mut out = String::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    let is_word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    while i < text.len() {
        if text[i..].starts_with(from)
            && (i == 0 || !is_word(bytes[i - 1]))
            && (i + from.len() == text.len() || !is_word(bytes[i + from.len()]))
        {
            out.push_str(to);
            i += from.len();
        } else {
            let c = text[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

thread_local! { static PICKED: std::cell::Cell<RecordId> = const { std::cell::Cell::new(RecordId::NIL) }; }

fn mutate(text: &str, rng: &mut Rng, n: usize) -> Option<(String, String)> {
    let b = bare(text);
    let st = statements(text);
    if st.is_empty() {
        return None;
    }
    let (a, e, id) = st[rng.below(st.len())];
    PICKED.with(|p| p.set(id));
    let (la, le) = lines(text, a, e);
    let whole_lines = text[la..a].trim().is_empty() && text[e..le].trim().is_empty();
    let name_span = b.map.names.get(&id).map(|s| (s.start as usize, s.end as usize));
    let pick = rng.below(13);
    let out = match pick {
        0 if whole_lines => (format!("{}{}", &text[..la], &text[le..]), "delete".to_string()),
        1 if whole_lines => {
            let mut copy = text[la..le].to_string();
            if !copy.ends_with('\n') {
                copy.push('\n');
            }
            if let Some((s, t)) = name_span {
                // The copy gets a name of its own, where the name stands in the statement.
                if s >= la && t <= le {
                    copy.replace_range(s - la..t - la, &format!("copy{n}"));
                }
            }
            let mut head = text[..le].to_string();
            if !head.ends_with('\n') {
                head.push('\n');
            }
            (format!("{head}{copy}{}", &text[le..]), "duplicate".to_string())
        }
        2 if whole_lines => {
            // To before another statement, wherever it stands.
            let (b2, _, _) = st[rng.below(st.len())];
            let (lb, _) = lines(text, b2, b2);
            if lb >= la && lb < le {
                return None;
            }
            let mut piece = text[la..le].to_string();
            if !piece.ends_with('\n') {
                piece.push('\n');
            }
            let out = if lb < la {
                format!("{}{}{}{}", &text[..lb], piece, &text[lb..la], &text[le..])
            } else {
                format!("{}{}{}{}", &text[..la], &text[le..lb], piece, &text[lb..])
            };
            (out, "move".to_string())
        }
        3 if whole_lines => {
            let head = if rng.below(2) == 0 { format!("for q{n} in 0..2 {{") } else { "if true {".to_string() };
            let mut piece = text[la..le].to_string();
            if !piece.ends_with('\n') {
                piece.push('\n');
            }
            (format!("{}{head}\n{piece}}}\n{}", &text[..la], &text[le..]), "wrap".to_string())
        }
        4 => {
            let (s, t) = name_span?;
            let old = &text[s..t];
            if !old.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
                return None;
            }
            (word_replace(text, old, &format!("rn{n}")), format!("rename {old} everywhere"))
        }
        5 => {
            let (s, t) = name_span?;
            let old = &text[s..t];
            (format!("{}only{n}{}", &text[..s], &text[t..]), format!("rename {old} at its declaration"))
        }
        6 => {
            let at = text[a..e].find(|c: char| c.is_ascii_digit() && c != '0')? + a;
            let d = text.as_bytes()[at];
            let new = if d == b'9' { b'1' } else { d + 1 } as char;
            (format!("{}{new}{}", &text[..at], &text[at + 1..]), "digit".to_string())
        }
        7 if whole_lines => (format!("{}// note {n}\n{}", &text[..la], &text[la..]), "comment".to_string()),
        8 => {
            let (s, t) = name_span?;
            let r = b.doc.records.get(&id)?;
            if !matches!(r.kind, RecordKind::Block(_)) {
                return None;
            }
            let t = if text[t..].starts_with(' ') { t + 1 } else { t };
            (format!("{}{}", &text[..s], &text[t..]), "unname".to_string())
        }
        9 if whole_lines => (format!("{}box nb{n} at ({n}m, 2m)\n{}", &text[..la], &text[la..]), "insert".to_string()),
        10 if whole_lines => {
            // Change places with the statement behind it.
            let next = st.iter().find(|(s, _, _)| *s >= le)?;
            let (na, ne) = lines(text, next.0, next.1);
            if !text[le..na].trim().is_empty() {
                return None;
            }
            let mut first = text[la..le].to_string();
            let mut second = text[na..ne].to_string();
            for p in [&mut first, &mut second] {
                if !p.ends_with('\n') {
                    p.push('\n');
                }
            }
            (format!("{}{second}{}{first}{}", &text[..la], &text[le..na], &text[ne..]), "swap".to_string())
        }
        11 => {
            let r = b.doc.records.get(&id)?;
            if !matches!(r.kind, RecordKind::Block(_)) {
                return None;
            }
            let word = text[a..e].split(|c: char| !c.is_ascii_alphanumeric() && c != '_').find(|w| !w.is_empty() && !w.starts_with("//"))?;
            let at = text[a..e].find(word)? + a;
            if text[a..at].contains("//") {
                return None;
            }
            let other = if word == "box" { "column" } else { "box" };
            (format!("{}{other}{}", &text[..at], &text[at + word.len()..]), format!("kind {word}"))
        }
        12 => {
            // A field more, in a body of its own.
            if text[a..e].contains('{') || text[a..e].contains("//") {
                return None;
            }
            (format!("{} {{ tags: [\"t{n}\"] }}{}", &text[..e], &text[e..]), "field".to_string())
        }
        _ => return None,
    };
    Some(out)
}

fn syntax_free(text: &str) -> bool {
    let b = bare(text);
    !b.diags.iter().any(|d| d.severity == Severity::Error && (d.code.starts_with("E-PARSE") || d.code == "E-NEST" || d.code == "E-COMMENT" || d.code == "E-UNIT-SPACE"))
}

fn has(text: &str, code: &str) -> bool {
    bare(text).diags.iter().any(|d| d.code == code)
}

fn fuzz_model(model: &str, seeds: std::ops::Range<u64>, steps: usize) -> Vec<String> {
    let source = lang_common::model(model);
    let mut failures = Vec::new();
    for seed in seeds {
        let mut rng = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
        let mut doc = Document::new(DocId(0xd0c));
        let empty = exported(&doc);
        let first = match import_with(&doc, &empty, &source, &mut Ids(1), catalog()) {
            Ok(f) => f,
            Err(d) => {
                failures.push(format!("{model}: the model itself is refused: {d:?}"));
                return failures;
            }
        };
        doc.apply(&change(0xc1, first.ops.clone()));
        let mut base = first.base;
        let mut text = source.clone();
        let mut trail = Vec::new();
        for n in 0..steps {
            let Some((new, what)) = mutate(&text, &mut rng, n) else {
                continue;
            };
            if !syntax_free(&new) || has(&new, "E-NAME-DUP") {
                continue;
            }
            trail.push(what.clone());
            let out = match import_with(&doc, &base, &new, &mut Ids(0x1000 * (n as u128 + 1)), catalog()) {
                Ok(o) => o,
                Err(d) => {
                    failures.push(format!("{model} seed {seed} step {n} {trail:?}: refused {:?}\n--- from\n{text}\n--- to\n{new}", d.iter().map(|d| (d.code, d.message.clone())).collect::<Vec<_>>()));
                    break;
                }
            };
            let mut after = doc.clone();
            let applied = after.apply(&change(0xc100 + n as u128, out.ops.clone()));
            after.check().unwrap();
            let dup = has(&new, "E-NAME-DUP");
            let ops: Vec<String> = out.ops.iter().map(said).collect();
            let mut bad = Vec::new();
            if !dup {
                if !applied.adjusted.iter().all(|(_, how)| matches!(how, Adjustment::Replaced(_))) {
                    bad.push(format!("adjusted {:?}", applied.adjusted));
                }
                let (got, want) = (shape(&after), shape(&bare(&new).doc));
                if got != want {
                    let diff: Vec<_> = got.iter().zip(&want).filter(|(g, w)| g != w).take(3).collect();
                    bad.push(format!("the document is not the text: {} against {} records; {diff:#?}", got.len(), want.len()));
                }
                let fresh = exported(&after);
                if fresh.idmap != out.base.idmap {
                    bad.push("the id map of the new row is not that of the document".to_string());
                }
            }
            if !out.both_changed.is_empty() || !out.left_alone.is_empty() {
                bad.push(format!("nobody else wrote: {:?} {:?}", out.both_changed, out.left_alone));
            }
            match import_with(&after, &out.base, &new, &mut Ids(0x9000), catalog()) {
                Ok(again) if !again.ops.is_empty() => bad.push(format!("a second import is not empty: {:?}", again.ops.iter().map(said).collect::<Vec<_>>())),
                Err(d) => bad.push(format!("a second import is refused: {d:?}")),
                _ => {}
            }
            if !bad.is_empty() {
                failures.push(format!("{model} seed {seed} step {n} {trail:?}\n{bad:#?}\nops {ops:#?}\n--- from\n{text}\n--- to\n{new}"));
                break;
            }
            doc = after;
            base = out.base;
            text = new;
        }
    }
    failures
}

#[test]
fn fuzz_authors_edits_of_the_models() {
    let mut all = Vec::new();
    for model in ["starter", "tudor", "fallingwater"] {
        all.extend(fuzz_model(model, seeds(30), 12));
    }
    for f in all.iter() {
        println!("{f}\n=====================");
    }
    assert!(all.is_empty(), "{} failures", all.len());
}


// ---- The same with a collaborator who writes into the document between the author's saves ----

fn their_op(doc: &Document, rng: &mut Rng, n: usize, prefer: Option<RecordId>) -> Option<Op> {
    let live: Vec<&Record> = doc.records.values().filter(|r| doc.is_live(r.id)).collect();
    if live.is_empty() {
        return None;
    }
    let mut r = live[rng.below(live.len())];
    if let Some(p) = prefer.and_then(|p| doc.records.get(&p)).filter(|p| doc.is_live(p.id)) {
        if rng.below(3) != 0 {
            r = p;
        }
    }
    let id = r.id;
    let block = matches!(r.kind, RecordKind::Block(_));
    Some(match rng.below(8) {
        0 | 1 => {
            let keys: Vec<&Sym> = r.fields.iter().filter(|(_, f)| f.value.is_some()).map(|(k, _)| k).collect();
            if keys.is_empty() || !block {
                return None;
            }
            let key = keys[rng.below(keys.len())].clone();
            Op::SetField { id, field: key, value: Some(orbit_core::expr::ExprSrc(format!("{}m", 70 + n).into())) }
        }
        2 if block => Op::SetField { id, field: "tags".into(), value: Some(orbit_core::expr::ExprSrc(format!("[\"c{n}\"]").into())) },
        3 if block && r.name.is_some() => Op::SetName { id, name: Some(format!("cn{n}").as_str().into()) },
        4 => Op::SetNote { id, note: Some(format!("theirs {n}")) },
        5 if block => Op::Delete { id },
        6 => Op::Insert {
            id: RecordId(0x7000_0000 + n as u128),
            parent: r.parent,
            after: Some(id),
            kind: RecordKind::Block(orbit_core::expr::KindRef::Builtin("box".into())),
            name: Some(format!("cb{n}").as_str().into()),
            fields: [("size".into(), orbit_core::expr::ExprSrc("(1m, 1m, 1m)".into()))].into_iter().collect(),
            note: None,
        },
        7 if block => {
            let other = live[rng.below(live.len())];
            if other.id == id || other.parent.is_some() {
                return None;
            }
            Op::Move { id, parent: None, after: Some(other.id) }
        }
        _ => return None,
    })
}

fn target_of(op: &Op) -> RecordId {
    match op {
        Op::Insert { id, .. } | Op::SetField { id, .. } | Op::SetName { id, .. } | Op::SetNote { id, .. } | Op::Move { id, .. } | Op::Delete { id } | Op::Restore { id } => *id,
        _ => RecordId::NIL,
    }
}

thread_local! { static BOTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

fn fuzz_stale(model: &str, seeds: std::ops::Range<u64>, steps: usize, differ: &mut Vec<String>) -> Vec<String> {
    let source = lang_common::model(model);
    let mut failures = Vec::new();
    for seed in seeds {
        let mut rng = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
        let mut doc = Document::new(DocId(0xd0c));
        let empty = exported(&doc);
        let first = import_with(&doc, &empty, &source, &mut Ids(1), catalog()).unwrap();
        doc.apply(&change(0xc1, first.ops.clone()));
        let mut base = first.base;
        let mut text = source.clone();
        let mut trail = Vec::new();
        for n in 0..steps {
            let Some((new, what)) = mutate(&text, &mut rng, n) else {
                continue;
            };
            if !syntax_free(&new) || has(&new, "E-NAME-DUP") {
                continue;
            }
            // What the author's edit is by itself.
            let Ok(alone) = import_with(&doc, &base, &new, &mut Ids(0x1000 * (n as u128 + 1)), catalog()) else {
                continue;
            };
            let mut now = doc.clone();
            let mut theirs = Vec::new();
            for k in 0..1 + rng.below(3) {
                // The record that the author has just edited, as the ids of the base text have it.
                let picked = PICKED.with(|p| p.get());
                let at = bare(&text).ids.iter().position(|i| *i == picked);
                let prefer = at.and_then(|at| {
                    let live: Vec<RecordId> = base.idmap.iter().copied().filter(|i| *i != RecordId::NIL).collect();
                    live.get(at).copied()
                });
                if let Some(op) = their_op(&now, &mut rng, n * 10 + k, prefer) {
                    let id = ChangeId(0xc200 + (n * 10 + k) as u128);
                    let done = now.apply(&change(id.0, vec![op.clone()]));
                    if done.adjusted.iter().any(|(_, how)| how.is_no_op() || matches!(how, Adjustment::Renamed(..))) {
                        // Not an edit that says anything.
                        now = doc.clone();
                        theirs.clear();
                        break;
                    }
                    theirs.push((op, id));
                }
            }
            now.check().unwrap();
            trail.push(format!("{what} / {:?}", theirs.iter().map(|(o, _)| said(o)).collect::<Vec<_>>()));
            let out = match import_with(&now, &base, &new, &mut Ids(0x1000 * (n as u128 + 1)), catalog()) {
                Ok(o) => o,
                Err(d) => {
                    failures.push(format!("{model} seed {seed} step {n} {trail:#?}: refused {:?}\n--- from\n{text}\n--- to\n{new}", d.iter().map(|d| (d.code, d.message.clone())).collect::<Vec<_>>()));
                    break;
                }
            };
            let mut after = now.clone();
            after.apply(&change(0xc100 + n as u128, out.ops.clone()));
            after.check().unwrap();
            let told = |id: RecordId, field: Option<&Sym>| {
                let mut ids = vec![id];
                ids.extend(now.ancestors(id).map(|r| r.id));
                out.both_changed.iter().any(|(l, _)| l.record == id && (l.field.as_ref() == field || l.field.is_none()))
                    || out.both_changed.iter().any(|(l, _)| l.field.is_none() && ids.contains(&l.record))
            };
            let mut bad = Vec::new();
            for (op, _) in &theirs {
                let id = target_of(op);
                let (Some(mine), Some(got)) = (now.records.get(&id), after.records.get(&id)) else {
                    bad.push(format!("{} is gone", said(op)));
                    continue;
                };
                // The last word of theirs on each slot is what `now` holds.
                match op {
                    Op::SetField { field, .. } => {
                        let (a, b) = (mine.fields.get(field).and_then(|f| f.value.clone()), got.fields.get(field).and_then(|f| f.value.clone()));
                        if a != b && !told(id, Some(field)) {
                            bad.push(format!("{} was overwritten with {b:?} and nobody is told", said(op)));
                        }
                    }
                    Op::SetName { .. } => {
                        if mine.name != got.name && !told(id, None) {
                            bad.push(format!("{} was overwritten with {:?} and nobody is told", said(op), got.name));
                        }
                    }
                    Op::SetNote { .. } => {
                        if mine.note != got.note && !told(id, None) {
                            bad.push(format!("{} was overwritten with {:?} and nobody is told", said(op), got.note));
                        }
                    }
                    Op::Delete { .. } => {
                        if after.is_live(id) {
                            bad.push(format!("{} was brought back", said(op)));
                        }
                    }
                    Op::Insert { .. } => {
                        if now.is_live(id) && !after.is_live(id) && !told(id, None) {
                            bad.push(format!("{} was hidden and nobody is told", said(op)));
                        }
                    }
                    Op::Move { .. } => {
                        let mine_too = alone.ops.iter().any(|o| matches!(o, Op::Move { id: m, .. } if *m == id));
                        if mine.parent != got.parent && !mine_too && !told(id, None) {
                            bad.push(format!("{} was moved again and nobody is told", said(op)));
                        }
                    }
                    _ => {}
                }
            }
            // More inserts than the edit has by itself would be copies of what others deleted.
            let inserts = |ops: &[Op]| ops.iter().filter(|o| matches!(o, Op::Insert { .. })).count();
            if inserts(&out.ops) != inserts(&alone.ops) {
                bad.push(format!("{} inserts where the edit alone has {}", inserts(&out.ops), inserts(&alone.ops)));
            }
            match import_with(&after, &out.base, &new, &mut Ids(0x9000), catalog()) {
                Ok(again) if !again.ops.is_empty() => bad.push(format!("a second import is not empty: {:?}", again.ops.iter().map(said).collect::<Vec<_>>())),
                Err(d) => bad.push(format!("a second import is refused: {d:?}")),
                _ => {}
            }
            let (a, b): (Vec<String>, Vec<String>) = (alone.ops.iter().map(said).collect(), out.ops.iter().map(said).collect());
            if !out.both_changed.is_empty() {
                BOTH.with(|c| c.set(c.get() + 1));
            }
            if a != b {
                differ.push(format!("{model} seed {seed} step {n}: {}\n  alone {a:?}\n  stale {b:?}\n  both {:?} left {:?}", trail.last().unwrap(), out.both_changed.iter().map(|(l, c)| format!("{} by {:x}", place(l), c.0)).collect::<Vec<_>>(), out.left_alone.iter().map(place).collect::<Vec<_>>()));
            }
            if !bad.is_empty() {
                failures.push(format!("{model} seed {seed} step {n} {trail:#?}\n{bad:#?}\nalone {a:#?}\nstale {b:#?}\nboth {:?}\nleft {:?}\n--- from\n{text}\n--- to\n{new}", out.both_changed.iter().map(|(l, c)| format!("{} by {:x}", place(l), c.0)).collect::<Vec<_>>(), out.left_alone.iter().map(place).collect::<Vec<_>>()));
                break;
            }
            doc = after;
            base = out.base;
            text = new;
        }
    }
    failures
}

#[test]
fn fuzz_stale_imports_of_the_models() {
    let mut all = Vec::new();
    let mut differ = Vec::new();
    for model in ["starter", "tudor", "fallingwater"] {
        all.extend(fuzz_stale(model, seeds(30), 10, &mut differ));
    }
    println!("{} runs in which the ops are not those of the edit alone; {} with something changed on both sides", differ.len(), BOTH.with(|c| c.get()));
    for f in all.iter() {
        println!("{f}\n=====================");
    }
    assert!(all.is_empty(), "{} failures", all.len());
}

fn fresh_ops(start: &str, text_with_header: &str) -> Result<(Vec<String>, Vec<String>, String), String> {
    let (doc, base) = started(start);
    match import_with(&doc, &base, text_with_header, &mut Ids(0x100), catalog()) {
        Ok(out) => {
            let mut after = doc.clone();
            let applied = after.apply(&change(0xc3, out.ops.clone()));
            let adj: Vec<String> = applied.adjusted.iter().filter(|(_, h)| !matches!(h, Adjustment::Replaced(_))).map(|(i, h)| format!("{i} {h:?}")).collect();
            Ok((out.ops.iter().map(said).collect(), adj, body(&exported(&after).text).to_string()))
        }
        Err(d) => Err(format!("{:?}", d.iter().map(|d| (d.code, d.message.clone())).collect::<Vec<_>>())),
    }
}


// ---- `--base`: the row that is rebuilt must be the row that was lost, or the text must be refused ----

fn fuzz_rebase(model: &str, seeds: std::ops::Range<u64>, wrong: &mut Vec<String>, stats: &mut (usize, usize, usize)) {
    let source = lang_common::model(model);
    for seed in seeds {
        let mut rng = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
        let mut doc = Document::new(DocId(0xd0c));
        let empty = exported(&doc);
        let first = import_with(&doc, &empty, &source, &mut Ids(1), catalog()).unwrap();
        doc.apply(&change(0xc1, first.ops.clone()));
        // The text as it was exported, and the row that the store would hold.
        let row = exported(&doc);
        let mut theirs = Vec::new();
        for k in 0..1 + rng.below(4) {
            if let Some(op) = their_op(&doc, &mut rng, k, None) {
                let mut next = doc.clone();
                let done = next.apply(&change(0xc200 + k as u128, vec![op.clone()]));
                if done.adjusted.iter().all(|(_, how)| matches!(how, Adjustment::Replaced(_))) {
                    doc = next;
                    theirs.push(said(&op));
                }
            }
        }
        stats.0 += 1;
        match rebase_with(&doc, &row.text, "model.oil", catalog()) {
            Ok(found) => {
                stats.1 += 1;
                let differ: Vec<String> = found
                    .idmap
                    .iter()
                    .zip(&row.idmap)
                    .enumerate()
                    .filter(|(_, (a, b))| a != b)
                    .map(|(i, (a, b))| format!("node {i}: found {:x}, was {:x}", a.0, b.0))
                    .collect();
                if !differ.is_empty() || found.idmap.len() != row.idmap.len() {
                    wrong.push(format!("{model} seed {seed} {theirs:?}\n  {differ:?}"));
                }
            }
            Err(d) => {
                stats.2 += 1;
                let _ = d;
            }
        }
    }
}

#[test]
fn fuzz_a_lost_row_is_found_again() {
    let mut wrong = Vec::new();
    let mut stats = (0, 0, 0);
    for model in ["starter", "tudor", "fallingwater"] {
        fuzz_rebase(model, seeds(80), &mut wrong, &mut stats);
    }
    println!("{stats:?} runs, found, refused");
    for w in wrong.iter().take(30) {
        println!("{w}");
    }
    assert!(wrong.is_empty(), "{} rows are not the ones that were lost", wrong.len());
    // 194 of 1197 were refused when this was found; what is left is a statement that lost its name and its content.
    assert!(stats.2 * 20 <= stats.0, "{} of {} are refused", stats.2, stats.0);
}


// ---- patch (2.8) ----

use orbit_core::lang::patch_all;

fn rec(text: &str, what: &str) -> RecordId {
    let b = bare(text);
    if let Some(n) = what.strip_prefix('#') {
        return b.ids[n.parse::<usize>().unwrap()];
    }
    // The first of that name in the text.
    let found = b.ids.iter().find(|id| b.doc.records.get(id).is_some_and(|r| r.name.as_deref() == Some(what)));
    *found.unwrap_or_else(|| panic!("no {what}"))
}

fn try_patch(text: &str, ops: &[Op]) -> Result<String, String> {
    let b = bare(text);
    match patch_all(text, &b.doc, &b.map, ops, catalog()) {
        Ok(new) => {
            let (got, want) = (shape(&bare(&new).doc), shape(&lang_patch_support::after(&b.doc, ops)));
            if got != want {
                return Err(format!("READS WRONG: {new:?}"));
            }
            Ok(new)
        }
        Err(d) => Err(format!("{} {}", d.code, d.message)),
    }
}

fn rename(text: &str, what: &str, to: &str) -> Result<String, String> {
    try_patch(text, &[Op::SetName { id: rec(text, what), name: Some(to.into()) }])
}

fn setf(text: &str, what: &str, key: &str, value: Option<&str>) -> Result<String, String> {
    try_patch(text, &[Op::SetField { id: rec(text, what), field: key.into(), value: value.map(|v| orbit_core::expr::ExprSrc(v.into())) }])
}


// ---- fixes (9.5) ----

use orbit_core::lang::{fix_text, repairs};





// ---- The builder (9.9) ----

mod spec_builder {
    use orbit_core::build::*;

    pub fn example() -> Builder {
        let mut b = Builder::new();
        b.block("document").set("units", "metric").set("rules", "irc").set("catalog", 1);
        let ground = b.block("level").name("ground").at(m(0.0)).id();
        let loft = b.block("level").name("loft").at(m(2.7)).id();
        let shell = b.block("wall").name("shell").on(ground).along(rect(m(8.0), m(6.0))).set("top", elev(loft) + cm(90.0)).id();
        b.block("floor").name("slab").on(ground);
        b.block("floor").name("deck").on(loft);
        let attic = b.block("roof").name("attic").on(shell)
            .set("shape", word("gable")).set("pitch", ratio(9, 12)).set("overhang", cm(45.0)).id();
        b.block("door").name("front").in_(face(shell, "south")).at(center());
        b.block("window").in_(face(shell, "west")).at(center()).set("sill", elev(loft) + cm(90.0)).set("width", cm(90.0));
        b.block("skylight").in_(face(attic, "south")).at(tuple([m(5.5).into(), pct(55.0)]));
        b.block("stair").name("up").from_to(ground, loft).at(vec2(m(2.0), m(3.0))).facing(word("east"));
        // Any expression can also be given as source text:
        b.block("window").in_(face(shell, "north")).at(center()).set("width", "1.8m");
        b
    }

    pub const TEXT: &str = "document { units: metric, rules: irc, catalog: 1 }\nlevel ground at 0m\nlevel loft at 2.7m\nwall shell on ground along rect(8m, 6m) { top: loft + 90cm }\nfloor slab on ground\nfloor deck on loft\nroof attic on shell { shape: gable, pitch: 9:12, overhang: 45cm }\ndoor front in shell.south at center\nwindow in shell.west at center { sill: loft + 90cm, width: 90cm }\nskylight in attic.south at (5.5m, 55%)\nstair up from ground to loft at (2m, 3m) facing east\nwindow in shell.north at center { width: 1.8m }\n";
}



// ---- Cost ----

fn timed(what: &str, start: &str, text: &str) -> std::time::Duration {
    let mut doc = Document::new(DocId(0xd0c));
    let empty = exported(&doc);
    let t0 = std::time::Instant::now();
    let out = import_with(&doc, &empty, start, &mut Ids(1), catalog()).unwrap();
    let first = t0.elapsed();
    doc.apply(&change(0xc1, out.ops));
    let base = out.base;
    let t1 = std::time::Instant::now();
    let out = import_with(&doc, &base, text, &mut Ids(0x100000), catalog()).unwrap_or_else(|d| panic!("{:?}", d.first().map(|d| (d.code, d.message.clone()))));
    let second = t1.elapsed();
    println!("{what}: first import {first:?}, the edit {second:?}, {} ops", out.ops.len());
    second
}



// ---- patch on texts that are laid out in other ways ----

fn patch_op(doc: &Document, rng: &mut Rng, n: usize) -> Option<Op> {
    let live: Vec<&Record> = doc.records.values().filter(|r| doc.is_live(r.id)).collect();
    let r = live[rng.below(live.len())];
    let id = r.id;
    let block = matches!(r.kind, RecordKind::Block(_));
    let src = |t: &str| Some(orbit_core::expr::ExprSrc(t.into()));
    Some(match rng.below(9) {
        0 if block => {
            let keys: Vec<&Sym> = r.fields.iter().filter(|(_, f)| f.value.is_some()).map(|(k, _)| k).collect();
            if keys.is_empty() {
                return None;
            }
            let field = keys[rng.below(keys.len())].clone();
            let value = [src("1.5m"), src("[1m, 2m]"), src("2 * 3m + 10cm"), None][rng.below(4)].clone();
            Op::SetField { id, field, value }
        }
        1 if block => Op::SetField { id, field: ["height", "material", "tags", "at", "on", "facing"][rng.below(6)].into(), value: src("auto") },
        2 if block || r.kind == RecordKind::Group => Op::SetName { id, name: Some(format!("fresh{n}").as_str().into()) },
        3 if block && r.name.is_some() => Op::SetName { id, name: None },
        4 => Op::SetNote { id, note: [Some("One line.".to_string()), Some("Two\nlines.".to_string()), None][rng.below(3)].clone() },
        5 => Op::Delete { id },
        6 => Op::Insert {
            id: RecordId(0x7000),
            parent: r.parent,
            after: Some(id),
            kind: RecordKind::Block(orbit_core::expr::KindRef::Builtin("box".into())),
            name: Some("added".into()),
            fields: [("height".into(), orbit_core::expr::ExprSrc("2m".into()))].into_iter().collect(),
            note: Some("Added.".into()),
        },
        7 => {
            let other = live[rng.below(live.len())];
            Op::Move { id, parent: other.parent, after: Some(other.id) }
        }
        8 if matches!(r.kind, RecordKind::Group | RecordKind::For | RecordKind::If) => Op::Insert {
            id: RecordId(0x7000),
            parent: Some(id),
            after: None,
            kind: RecordKind::Block(orbit_core::expr::KindRef::Builtin("box".into())),
            name: None,
            fields: Default::default(),
            note: None,
        },
        _ => return None,
    })
}

#[test]
fn fuzz_patch_on_other_layouts() {
    let mut odd: std::collections::BTreeMap<String, (usize, String)> = Default::default();
    let mut total = 0;
    for model in ["starter", "tudor", "fallingwater"] {
        let source = lang_common::model(model);
        let tabs: String = source.lines().map(|l| {
            let lead = l.len() - l.trim_start_matches(' ').len();
            format!("{}{}\n", "\t".repeat(lead / 2), l.trim_start_matches(' '))
        }).collect();
        let layouts = vec![
            ("as it is", source.clone()),
            ("crlf", source.replace('\n', "\r\n")),
            ("tabs", tabs),
            ("no blank lines", source.lines().filter(|l| !l.trim().is_empty()).map(|l| format!("{l}\n")).collect()),
            ("no last line end", source.trim_end().to_string()),
            ("bom", format!("\u{feff}{source}")),
        ];
        for (layout, text) in layouts {
            if !syntax_free(&text) {
                println!("{model} {layout}: does not parse");
                continue;
            }
            for seed in seeds(16) {
                let mut rng = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
                let mut text = text.clone();
                for n in 0..6 {
                    let b = bare(&text);
                    if b.diags.iter().any(|d| d.code.starts_with('E')) {
                        break;
                    }
                    let Some(op) = patch_op(&b.doc, &mut rng, n) else { continue };
                    total += 1;
                    match try_patch(&text, std::slice::from_ref(&op)) {
                        Ok(new) => {
                            // The line ends of the author stay.
                            let crlf = text.contains("\r\n");
                            let lone = new.replace("\r\n", "").contains('\n') || new.replace("\r\n", "").contains('\r');
                            if crlf && lone {
                                let e = odd.entry(format!("{layout}: line ends are mixed after {}", said(&op).split(' ').next().unwrap())).or_default();
                                e.0 += 1;
                                e.1 = format!("{model} {:?}\n{new:?}", said(&op));
                            }
                            if layout == "tabs" && new.lines().any(|l| l.starts_with("  ")) && !matches!(op, Op::Insert { .. } | Op::Move { .. }) {
                                let e = odd.entry(format!("{layout}: spaces where the author has tabs after {}", said(&op).split(' ').next().unwrap())).or_default();
                                e.0 += 1;
                                e.1 = format!("{model} {:?}\n{new:?}", said(&op));
                            }
                            if text.starts_with('\u{feff}') && !new.starts_with('\u{feff}') && !new.is_empty() {
                                odd.entry("bom: lost".into()).or_default().0 += 1;
                            }
                            text = new;
                        }
                        Err(why) => {
                            let allowed = match &op {
                                Op::Move { .. } => ["itself", "cannot stand there", "cannot be named from there"].iter().any(|w| why.contains(w)),
                                Op::SetName { .. } => why.starts_with("E-RENAME-CAPTURE"),
                                _ => false,
                            };
                            if !allowed {
                                let key: String = why.chars().take(70).collect();
                                let e = odd.entry(format!("{layout}: {} refused: {key}", said(&op).split(' ').next().unwrap())).or_default();
                                e.0 += 1;
                                e.1 = format!("{model} {:?}\n{why}\n{text}", said(&op));
                            }
                        }
                    }
                }
            }
        }
    }
    println!("{total} edits");
    for (what, (count, sample)) in &odd {
        println!("### {count} x {what}\n{}\n", sample.chars().take(1500).collect::<String>());
    }
    assert!(odd.is_empty());
}


// ---- 10.1: the ids of a bare file ----

fn ids_of(text: &str) -> Vec<(String, RecordId)> {
    let b = bare(text);
    b.ids
        .iter()
        .map(|id| {
            let r = b.doc.records.get(id);
            let what = r.map(|r| format!("{} {:?} {:?}", r.kind.to_text(), r.name.as_deref().unwrap_or(""), lang_import_support::exported(&b.doc).text.len() * 0)).unwrap_or_default();
            (what, *id)
        })
        .collect()
}

fn id_by(text: &str, kind: &str, key: &str) -> Vec<RecordId> {
    let b = bare(text);
    b.ids
        .iter()
        .filter(|id| {
            b.doc.records.get(id).is_some_and(|r| {
                r.kind.to_text().ends_with(kind) && (key.is_empty() || r.name.as_deref() == Some(key) || r.fields.values().any(|f| f.value.as_ref().is_some_and(|v| v.0.contains(key))))
            })
        })
        .copied()
        .collect()
}


// ---- No text makes the import, the rebase, the repairs or the card of a file fall over ----

#[test]
fn fuzz_garbled_texts() {
    let chars: Vec<&str> = vec!["{", "}", "(", ")", "[", "]", "\"", "'", "@", "#", "/", "//", "\\", "\n", "\r\n", "\t", ":", ",", ".", "..", "-", "%", " ", "0", "9", "m", "in", "on", "for", "if", "else", "let", "define", "\u{feff}", "\u{e9}", "\u{2192}", "\u{0}", "@00000000000000000000000001", "//! orbit doc=00000000000000000000000000000d0c\n", "invalid(\"", "/*", "*/", "=", "<", ">", "|", "&", "group g {", "self", "none"];
    let mut ok = 0;
    let mut refused = 0;
    for model in ["starter", "tudor", "fallingwater"] {
        let source = lang_common::model(model);
        let mut doc = Document::new(DocId(0xd0c));
        let empty = exported(&doc);
        let first = import_with(&doc, &empty, &source, &mut Ids(1), catalog()).unwrap();
        doc.apply(&change(0xc1, first.ops.clone()));
        let base = first.base;
        for seed in seeds(60) {
            let mut rng = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
            let mut text = source.clone();
            for _ in 0..1 + rng.below(4) {
                let mut at = rng.below(text.len() + 1);
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                match rng.below(3) {
                    0 => text.insert_str(at, chars[rng.below(chars.len())]),
                    1 => {
                        let mut end = (at + 1 + rng.below(12)).min(text.len());
                        while !text.is_char_boundary(end) {
                            end += 1;
                        }
                        text.replace_range(at..end, "");
                    }
                    _ => {
                        let mut end = (at + rng.below(4)).min(text.len());
                        while !text.is_char_boundary(end) {
                            end += 1;
                        }
                        text.replace_range(at..end, chars[rng.below(chars.len())]);
                    }
                }
            }
            match import_with(&doc, &base, &text, &mut Ids(0x1000), catalog()) {
                Ok(out) => {
                    ok += 1;
                    let mut after = doc.clone();
                    after.apply(&change(0xc2, out.ops.clone()));
                    after.check().unwrap();
                    let again = import_with(&after, &out.base, &text, &mut Ids(0x2000), catalog()).unwrap();
                    assert!(again.ops.is_empty(), "{seed}: {:?}\n{text}", again.ops.iter().map(said).collect::<Vec<_>>());
                }
                Err(d) => {
                    refused += 1;
                    assert!(!d.is_empty());
                }
            }
            let _ = rebase_with(&doc, &text, "model.oil", catalog());
            let f = fix_text("model", &text, catalog());
            // What `orbit fix` leaves has no more mistakes than it found.
            let count = |b: &orbit_core::lang::Bare| b.diags.iter().filter(|d| d.severity == Severity::Error).count();
            let before = count(&bare(&text));
            if count(&f.bare) > before {
                let diff: Vec<String> = text.lines().zip(f.text.lines()).filter(|(a, b)| a != b).map(|(a, b)| format!("\n    {a}\n -> {b}")).collect();
                let errors: Vec<String> = f.bare.diags.iter().filter(|d| d.severity == Severity::Error).map(|d| format!("{} {}", d.code, d.message)).collect();
                WORSE.with(|w| w.borrow_mut().push(format!("{model} {seed}: {} errors became {}: {:?}{}\n    now {errors:?}", before, count(&f.bare), f.done.iter().map(|(d, t)| format!("{} {t}", d.code)).collect::<Vec<_>>(), diff.join(""))));
            }
        }
    }
    println!("{ok} imported, {refused} refused");
    WORSE.with(|w| {
        for line in w.borrow().iter() {
            println!("WORSE {line}");
        }
        println!("{} texts that `fix_text` left with more errors than it found", w.borrow().len());
        assert!(w.borrow().is_empty());
    });
}

thread_local! { static WORSE: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) }; }


// =====================================================================================================================
// Findings of the review. Each test below states what the specification asks for, and failed when it was written.
// =====================================================================================================================

use doc_support::{insert_kind, vector_path, with_fields};
use orbit_core::expr::KindRef;

fn ids(list: &[u128]) -> Vec<RecordId> {
    list.iter().copied().map(RecordId).collect()
}

/// What `--base` makes of a base text, or the messages of its refusal.
fn found_again(doc: &Document, base_text: &str) -> Result<Vec<RecordId>, Vec<String>> {
    rebase_with(doc, base_text, "model.oil", catalog())
        .map(|row| row.idmap)
        .map_err(|d| d.iter().map(|d| format!("{} {}", d.code, d.message)).collect())
}

fn errors(text: &str) -> Vec<String> {
    let all = bare(text).diags;
    let errors = all.iter().filter(|d| d.severity == Severity::Error);
    errors.map(|d| format!("{} {}", d.code, d.message)).collect()
}

/// 10.4 step 2: "`--base <file>` supplies the base text; its id map is rebuilt by matching that text against a fresh
/// export of the current document by resolved content, and a node that matches more than one record is refused by name."
///
/// Others have done one thing since the export: they renamed the wall `a`. Kind, place and every field of the three
/// statements are still what the base text says, and each statement has one record of its kind and content. The row
/// that was lost is 1, 2, 3.
#[test]
fn finding_rebase_refuses_a_renamed_block_that_mentions_another() {
    // The control, which holds: the same rename where the wall mentions nothing.
    let (mut doc, base) = started("level g at 0\nwall a { height: 1m }\nwall z\n");
    doc.apply(&change(0xc2, vec![name(2, "theirs")]));
    assert_eq!(found_again(&doc, &base.text), Ok(ids(&[1, 2, 3])));

    let (mut doc, base) = started("level g at 0\nwall a on g { height: 1m }\nwall z\n");
    assert_eq!(base.idmap, ids(&[1, 2, 3]));
    doc.apply(&change(0xc2, vec![name(2, "theirs")]));
    doc.check().unwrap();
    assert_eq!(found_again(&doc, &base.text), Ok(ids(&[1, 2, 3])));
}

/// The same where the wall is the only one of its kind: nothing else in the document could be meant.
#[test]
fn finding_rebase_refuses_the_only_wall_once_it_is_renamed() {
    let (mut doc, base) = started("level g at 0\nwall a on g { height: 1m }\n");
    doc.apply(&change(0xc2, vec![name(2, "theirs")]));
    assert_eq!(found_again(&doc, &base.text), Ok(ids(&[1, 2])));
}

/// Others deleted the wall. The two windows are untouched, and they differ in content (`shell.south`, `shell.north`),
/// so each "matches" one record "by resolved content"; the wall is found "among the tombstones", as the engineer's
/// resolution of 10.4 step 2 says. The row that was lost is 1, 2, 3.
#[test]
fn finding_rebase_refuses_blocks_whose_host_others_deleted() {
    let (mut doc, base) =
        started("wall shell\nwindow in shell.south at center\nwindow in shell.north at center\n");
    doc.apply(&change(0xc2, vec![del(1)]));
    doc.check().unwrap();
    assert_eq!(found_again(&doc, &base.text), Ok(ids(&[1, 2, 3])));
}

/// A document in which others deleted the one window of the base text (record 2) and made another (record 9) that the
/// author of the text has never seen.
fn another_window() -> (Document, TextBase) {
    let (mut doc, base) = started("wall shell\nwindow in shell.south { width: 1m }\n");
    assert_eq!(base.idmap, ids(&[1, 2]));
    let window = RecordKind::Block(KindRef::Builtin("window".into()));
    let north = format!("{}.north", RecordId(1).spelled());
    let new = with_fields(insert_kind(9, None, Some(1), window, ""), &[("in", &north), ("width", "2m")]);
    doc.apply(&change(0xc2, vec![del(2), new]));
    doc.check().unwrap();
    assert!(!doc.is_live(RecordId(2)) && doc.is_live(RecordId(9)));
    (doc, base)
}

/// 10.4 step 2 matches "by resolved content". The window of the base text is `in shell.south { width: 1m }`: record 2,
/// now a tombstone, has exactly that content, and record 9 (`in shell.north { width: 2m }`) shares no field with it.
/// The row is 1, 2; a refusal by name would be the other answer the section allows.
#[test]
fn finding_rebase_takes_a_block_its_author_never_saw_for_a_deleted_one() {
    let (doc, base) = another_window();
    match found_again(&doc, &base.text) {
        Ok(row) => assert_eq!(row, ids(&[1, 2])),
        Err(_) => {}
    }
}

/// And what follows from it. 10.4: "A stale file therefore cannot revert an edit it did not touch or delete a block it
/// never saw". The author takes the window out of the text. With the row that was lost, that is `Delete 2`, which
/// changes nothing; with the rebuilt row the window that others made is deleted.
#[test]
fn finding_an_import_after_rebase_deletes_a_block_its_author_never_saw() {
    let (doc, base) = another_window();
    let text = header("wall shell\n");
    // With the row that was lost.
    let out = import_with(&doc, &base, &text, &mut Ids(0x100), catalog()).unwrap();
    assert_eq!(out.ops, vec![Op::Delete { id: RecordId(2) }]);
    // With the row that `--base` rebuilds.
    let Ok(row) = rebase_with(&doc, &base.text, "model.oil", catalog()) else {
        return;
    };
    let out = import_with(&doc, &row, &text, &mut Ids(0x100), catalog()).unwrap();
    let mut after = doc.clone();
    after.apply(&change(0xc3, out.ops.clone()));
    assert!(
        after.is_live(RecordId(9)),
        "the window that others made is gone: {:?}",
        out.ops.iter().map(said).collect::<Vec<_>>()
    );
}

/// 3.1 rule 6: "An unknown name is `E-NAME-UNKNOWN` with the nearest candidates as fixes." Candidates, in the plural:
/// here `a`, `b` and `c` are all one letter from `d`, and nothing says which level the author meant. `orbit fix` "is
/// the centre of the correct-from-diagnostics loop" (2.8); a file it has made valid by a guess leaves nothing to correct.
/// It must leave the choice to the author, as it does for the renames of W-SHADOW.
#[test]
fn finding_fix_text_picks_one_of_several_names() {
    let text = "level a at 0\nlevel b at 3m\nbox c on d\n";
    let b = bare(text);
    let unknown = b.diags.iter().position(|d| d.code == "E-NAME-UNKNOWN").unwrap();
    let offered = repairs(text, &b).iter().filter(|r| r.diag == unknown).count();
    assert!(offered > 1, "{offered} fixes are offered");
    let f = fix_text("model", text, catalog());
    assert_eq!(f.text, text, "done: {:?}", f.done.iter().map(|(d, t)| format!("{} {t}", d.code)).collect::<Vec<_>>());
}

/// The same for a name in a value: the nearest "candidate" that is taken is the block itself, and the file has an
/// error after the fix that it did not have before.
#[test]
fn finding_fix_text_writes_the_block_itself_for_an_unknown_name() {
    let text = "level ground at 0\nbox b on ground at (x, 1m)\n";
    let before = errors(text);
    let f = fix_text("model", text, catalog());
    assert_ne!(f.text, "level ground at 0\nbox b on ground at (b, 1m)\n");
    let after = errors(&f.text);
    let new: Vec<&String> = after.iter().filter(|e| !before.contains(e)).collect();
    assert!(new.is_empty(), "new errors: {new:?}");
}

/// 9.5: "`door in partition`, where `partition` has three segments | `E-ANCHOR` listing its faces" and "`shell.front`
/// on a rectangle | `E-ANCHOR` listing `south, east, north, west`". The row has a list and no fix, because no face is
/// more likely than another. `orbit fix` puts the window in the south face.
#[test]
fn finding_fix_text_picks_a_face() {
    let text = "level ground at 0\nwall shell on ground along rect(8m, 6m)\nwindow in shell at center\n";
    assert!(bare(text).diags.iter().any(|d| d.code == "E-ANCHOR"));
    let f = fix_text("model", text, catalog());
    assert_eq!(f.text, text, "done: {:?}", f.done.iter().map(|(d, t)| format!("{} {t}", d.code)).collect::<Vec<_>>());
}

/// A fix that leaves more errors than it found is not kept. Each of these has one error and one suggestion.
#[test]
fn finding_fix_text_leaves_more_errors_than_it_found() {
    let cases = [
        // `loft` is a level of this file; the function nearest to it is `left`.
        "level ground at 0\nlevel loft at 2.7m\nstair up from ground to loft(2m, 3m) facing east\n",
        "level first at 0\nlevel second at 3m\nhall from first to second within rect(2m, 3m) facing north\n",
        "level ground at 0\nwall w on ground along ct(8m, 6m)\n",
    ];
    let mut worse = Vec::new();
    for text in cases {
        let before = errors(text);
        assert_eq!(before.len(), 1, "{before:?}");
        let f = fix_text("model", text, catalog());
        let after = errors(&f.text);
        if after.len() > before.len() {
            worse.push(format!("{:?} became {:?}: {after:#?}", text.lines().last(), f.text.lines().last()));
        }
    }
    assert!(worse.is_empty(), "{worse:#?}");
}

/// 9.5: "`E-NEST`; the fix moves it out beside the wall" (9.2: "moves it out beside the block"). Two statements moved
/// out of one body keep the order in which their author wrote them.
#[test]
fn finding_the_fix_of_e_nest_turns_the_statements_round() {
    let text = "level ground at 0\nwall shell on ground along rect(8m, 6m) {\n  window w1 in shell.south at center\n  door d1 in shell.north at center\n}\n";
    let f = fix_text("model", text, catalog());
    assert!(errors(&f.text).is_empty(), "{:?}", errors(&f.text));
    let at = |word: &str| f.text.find(word).unwrap_or_else(|| panic!("{word} is lost: {}", f.text));
    assert!(at("wall shell") < at("window w1") && at("window w1") < at("door d1"), "{}", f.text);
}

// =====================================================================================================================
// What held. These pass and stay as regression tests.
// =====================================================================================================================

/// `tests/vectors/import/README.md`: "`both_changed`: the record, the field or `null`, and the change ...
/// `left_alone`: the same without the change". `the_stored_vectors_hold` compares only how many there are.
#[test]
fn the_vectors_hold_entry_by_entry() {
    use serde_json::Value;
    let number = |v: &Value| u128::from_str_radix(v.as_str().unwrap(), 16).unwrap();
    let mut count = 0;
    for file in ["import/edits.json", "import/merges.json"] {
        let text = std::fs::read_to_string(vector_path(file)).unwrap();
        for v in serde_json::from_str::<Vec<Value>>(&text).unwrap() {
            let name = &v["name"];
            let mut doc = Document::new(DocId(0xd0c));
            for c in v["changes"].as_array().unwrap() {
                doc.apply(&orbit_core::doc::encode::decode_change(c.to_string().as_bytes()).unwrap());
            }
            let list = |v: &Value| v.as_array().unwrap().iter().map(|n| RecordId(number(n))).collect::<Vec<_>>();
            let base = TextBase {
                path: "model.oil".into(),
                text: v["base"]["text"].as_str().unwrap().into(),
                idmap: list(&v["base"]["ids"]),
                seq: v["base"]["seq"].as_u64().unwrap(),
            };
            let out = import_with(&doc, &base, v["text"].as_str().unwrap(), &mut Ids(number(&v["first_id"])), catalog()).unwrap();
            let field = |l: &Loc| l.field.as_ref().map(|f| f.to_string());
            let both: Vec<(u128, Option<String>, u128)> = out.both_changed.iter().map(|(l, c)| (l.record.0, field(l), c.0)).collect();
            let left: Vec<(u128, Option<String>)> = out.left_alone.iter().map(|l| (l.record.0, field(l))).collect();
            let word = |v: &Value| v.as_str().map(str::to_string);
            let want_both: Vec<(u128, Option<String>, u128)> = v["both_changed"].as_array().unwrap().iter().map(|e| (number(&e[0]), word(&e[1]), number(&e[2]))).collect();
            let want_left: Vec<(u128, Option<String>)> = v["left_alone"].as_array().unwrap().iter().map(|e| (number(&e[0]), word(&e[1]))).collect();
            assert_eq!(both, want_both, "{name}");
            assert_eq!(left, want_left, "{name}");
            assert_eq!(out.base.text, v["new_base"]["text"].as_str().unwrap_or(v["text"].as_str().unwrap()), "{name}");
            count += 1;
        }
    }
    assert!(count > 20, "{count}");
}

/// 10.4: the ops are those "a direct edit would have produced". A text that says the same in another spelling says
/// nothing new.
#[test]
fn another_spelling_of_the_same_text_imports_nothing() {
    let start = "// roof over all\nwall a on g { height: 3m, size: 1m }\nlevel g at 0\n\nfor i in 0..3 {\n  // each\n  box at (i * 1m, 0) { size: (1m, 1m, 1m) }\n}\n";
    let (_, base) = started(start);
    let same = base.text.clone();
    let cases: Vec<(&str, String)> = vec![
        ("as exported", same.clone()),
        ("crlf", same.replace('\n', "\r\n")),
        ("bom", format!("\u{feff}{same}")),
        ("no header", body(&same).to_string()),
        ("no trailing newline", same.trim_end().to_string()),
        ("tabs", same.replace("  box", "\tbox").replace("  //", "\t//")),
        ("trailing spaces", same.replace('\n', "  \n")),
        ("clause as field", same.replace("wall a on g { height: 3m, size: 1m }", "wall a { on: g, height: 3m, size: 1m }")),
        ("fields in another order, on lines", same.replace("{ height: 3m, size: 1m }", "{\n  size: 1m\n  height: 3m\n}")),
        ("spaces in a value", same.replace("i * 1m", "i*1m")),
    ];
    for (what, text) in cases {
        let (ops, adjusted, _) = fresh_ops(start, &text).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(ops.is_empty() && adjusted.is_empty(), "{what}: {ops:?} {adjusted:?}");
    }
}

/// 10.4: after the import of an up-to-date text the document is the text, whatever statement was edited.
#[test]
fn the_document_becomes_the_text_for_every_statement_form() {
    let cases: Vec<(&str, &str, &str)> = vec![
        ("unknown kind", "wall a\n", "wall a\nrof top on a\n"),
        ("else if chain: middle arm goes", "let n = 1\nif n == 1 {\n  wall a\n} else if n == 2 {\n  wall b\n} else {\n  wall c\n}\n", "let n = 1\nif n == 1 {\n  wall a\n} else {\n  wall c\n}\n"),
        ("else becomes else if", "let n = 1\nif n == 1 {\n  wall a\n} else {\n  wall c\n}\n", "let n = 1\nif n == 1 {\n  wall a\n} else if n == 2 {\n  wall c\n}\n"),
        ("arms change places", "let n = 1\nif n == 1 {\n  wall a\n} else {\n  wall c\n}\n", "let n = 1\nif n == 1 {\n  wall c\n} else {\n  wall a\n}\n"),
        ("if becomes for", "let n = 1\nif n == 1 {\n  wall a\n  wall b\n}\n", "let n = 1\nfor i in 0..n {\n  wall a\n  wall b\n}\n"),
        ("define gains host and class", "define d {\n  param w: Length = 1m\n  box frame { size: (w, w, w) }\n}\n", "define d in wall as opening {\n  param w: Length = 1m\n  box frame { size: (w, w, w) }\n}\n"),
        ("param type and default and body", "define d {\n  param w: Length = 1m\n}\n", "define d {\n  param w: Length(10cm..2m) = 50cm { step: 5cm }\n}\n"),
        ("sections", "define d as fixture {\n  param w: Length = 1m\n  box body { size: (w, w, w) }\n  anchor flue { at: (w / 2, 0, 0) }\n}\n", "define d as fixture {\n  param w: Length = 1m\n  box body { size: (w, w, w) }\n  anchor flue { at: (w / 3, 0, 0) }\n  clearance apron { shape: box(w, 1m, 2m) }\n  symbol {\n    line from (0, 0) to (w, 0) { pen: cut }\n  }\n}\n"),
        ("function gets an argument", "let area(w) = w * 1m\n", "let area(w, d) = w * d\n"),
        ("let becomes param", "let w = 1m\nwall a { height: w }\n", "param w: Length = 1m\nwall a { height: w }\n"),
        ("require message", "let w = 1m\nrequire w < 2m, \"too wide\"\n", "let w = 1m\nrequire w < 3m, \"much too wide\"\n"),
        ("defaults of another kind", "defaults wall { thickness: 20cm }\n", "defaults roof { thickness: 20cm }\n"),
        ("two requires alike, one goes", "let w = 1m\nrequire w < 2m\nrequire w < 2m\nwall a\n", "let w = 1m\nrequire w < 2m\nwall a\n"),
        ("group nested deeper", "group g {\n  wall a\n}\n", "group outer {\n  group g {\n    wall a\n  }\n}\n"),
        ("loop variable shadows a block", "wall i\nbox b on i.top\n", "wall i\nfor i in 0..2 {\n  box b on i.top\n}\n"),
        ("member path changes with a move", "group g {\n  wall a\n}\n\nbox b on g.a.top\n", "group g {}\nwall a\nbox b on a.top\n"),
        ("empty text", "wall a\nwall b\n", ""),
        ("only a comment", "wall a\nwall b\n", "// nothing left\n"),
    ];
    for (what, start, text) in cases {
        let (_, adjusted, after) = fresh_ops(start, &header(text)).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(adjusted.is_empty(), "{what}: {adjusted:?}");
        assert_eq!(shape(&bare(&after).doc), shape(&bare(text).doc), "{what}");
    }
}

/// 9.9: "a model built in Rust and one parsed from text are the same document". The example of the section, word for
/// word, against the text it stands for.
#[test]
fn the_builder_example_of_the_section_is_its_text() {
    let built = spec_builder::example().for_file("model").finish_with(catalog());
    let built = built.unwrap_or_else(|d| panic!("{:?}", d.iter().map(|d| (d.code, d.message.clone())).collect::<Vec<_>>()));
    assert_eq!(shape(&built), shape(&bare(spec_builder::TEXT).doc));
}

/// 2.8: a rename patches the declaration and every token that resolves to the record, and nothing else.
#[test]
fn a_rename_in_a_bare_file_touches_what_resolves_and_nothing_else() {
    let ok = |text: &str, from: &str, to: &str, want: &str| assert_eq!(rename(text, from, to).as_deref(), Ok(want));
    // A parameter of a function that has the name of the let is another name.
    ok("let w = 1m\nlet area(w) = w * w\nbox b { height: w }\n", "w", "v", "let v = 1m\nlet area(w) = w * w\nbox b { height: v }\n");
    // A key of a record and the words of comments are no references.
    ok("wall a\nbox b on a.top { data: { a: a.height } }\n", "a", "z", "wall z\nbox b on z.top { data: { a: z.height } }\n");
    ok("wall a // a is the main wall\nbox b on a.top // on a\n", "a", "z", "wall z // a is the main wall\nbox b on z.top // on a\n");
    // A name that an outer statement has would be shadowed at the site of a reference.
    let refused = rename("wall x\ngroup g {\n  wall a\n  box b on x.top\n}\n", "a", "x");
    assert!(refused.as_ref().is_err_and(|e| e.starts_with("E-RENAME-CAPTURE")), "{refused:?}");
    let refused = rename("wall a\nwall b\nbox c on a.top\n", "a", "b");
    assert!(refused.as_ref().is_err_and(|e| e.starts_with("E-RENAME-CAPTURE")), "{refused:?}");
    for word in ["self", "none", "9a", "a b"] {
        let refused = rename("wall a\nwall b\nbox c on a.top\n", "a", word);
        assert!(refused.is_err(), "{word}: {refused:?}");
    }
    let _ = setf;
}

/// 10.1: the ids of a bare file do not move when a statement is put above the others, when a loop's range is edited or
/// when a named block's fields are.
#[test]
fn the_ids_of_a_bare_file_stay_under_edits() {
    let five = "wall shell\nwindow in shell.south { width: 1m }\nwindow in shell.south { width: 2m }\nwindow in shell.south { width: 3m }\nwindow in shell.south { width: 4m }\nwindow in shell.south { width: 5m }\n";
    let six = five.replace("wall shell\n", "wall shell\nwindow in shell.south { width: 9m }\n");
    let (a, b) = (id_by(five, "window", ""), id_by(&six, "window", ""));
    assert!(a.len() == 5 && b.len() == 6 && a.iter().all(|id| b.contains(id)));
    let ids = |t: &str| ids_of(t).into_iter().map(|x| x.1).collect::<Vec<_>>();
    let l1 = "for i in 0..3 {\n  box b at (i * 1m, 0)\n  box at (i * 2m, 0)\n}\n";
    assert_eq!(ids(l1), ids("for i in 0..7 {\n  box b at (i * 1m, 0)\n  box at (i * 2m, 0)\n}\n"));
    assert_eq!(id_by("wall a { height: 1m }\n", "wall", "a"), id_by("wall a { height: 2m }\nwall b\n", "wall", "a"));
    assert_eq!(id_by("wall a\nwall b\n", "wall", "a"), id_by("wall b\nwall a\n", "wall", "a"));
    let all = bare(&lang_common::model("fallingwater")).ids;
    let set: std::collections::BTreeSet<_> = all.iter().collect();
    assert_eq!(set.len(), all.len());
}

/// No hidden quadratic cost in the import of a long text: 3000 statements, every one of them edited or moved.
#[test]
fn a_long_text_imports_in_time() {
    let n = 3000;
    let named: Vec<String> = (0..n).map(|i| format!("wall w{i} {{ height: {}cm }}", 200 + i)).collect();
    let start = named.join("\n") + "\n";
    let reversed = named.iter().rev().cloned().collect::<Vec<_>>().join("\n") + "\n";
    let unnamed: Vec<String> = (0..n).map(|i| format!("wall {{ height: {}cm, thickness: 20cm }}", 200 + i)).collect();
    let plain = unnamed.join("\n") + "\n";
    let same = "wall { height: 2m }\n".repeat(n);
    let took = [
        timed("3000 named, reversed", &start, &reversed),
        timed("3000 unnamed, a field replaced in all", &plain, &plain.replace("thickness: 20cm", "thickness: 25cm")),
        timed("3000 equal, one more in front", &same, &format!("wall {{ height: 3m }}\n{same}")),
    ];
    // A debug build takes about ten times what a release build does; a quadratic step would take minutes.
    assert!(took.iter().all(|t| t.as_secs() < 60), "{took:?}");
}

/// `--replace` "makes the document equal the text, matching against a fresh export": one model replaced by another.
#[test]
fn replace_makes_one_model_of_another() {
    for (from, to) in [("starter", "tudor"), ("fallingwater", "starter"), ("tudor", "fallingwater")] {
        let (doc, base) = started(&lang_common::model(from));
        let text = lang_common::model(to);
        let out = import_with(&doc, &base, &text, &mut Ids(0x10000), catalog()).unwrap();
        let mut after = doc.clone();
        let applied = after.apply(&change(0xc3, out.ops.clone()));
        after.check().unwrap();
        assert!(applied.adjusted.iter().all(|(_, how)| matches!(how, Adjustment::Replaced(_))), "{from} to {to}: {:?}", applied.adjusted);
        assert_eq!(shape(&after), shape(&bare(&text).doc), "{from} to {to}");
        assert!(out.both_changed.is_empty() && out.left_alone.is_empty(), "{from} to {to}");
        let again = import_with(&after, &out.base, &text, &mut Ids(0x20000), catalog()).unwrap();
        assert!(again.ops.is_empty(), "{from} to {to}: {:?}", again.ops.iter().map(said).collect::<Vec<_>>());
    }
}

/// A row that does not fit its document is refused or merged, and never makes the import fall over (the store is a
/// file that another program version or a restored backup may have written).
#[test]
fn a_row_that_does_not_fit_is_no_panic() {
    let start = "level g at 0\nwall a on g { height: 3m }\ngroup k {\n  box b on a.top\n  box on a.top\n}\n";
    let (doc, base) = started(start);
    let n = base.idmap.len();
    let mut rows: Vec<(&str, TextBase)> = Vec::new();
    let with = |idmap: Vec<RecordId>, text: &str, seq: u64| TextBase { path: base.path.clone(), text: text.into(), idmap, seq };
    rows.push(("short", with(base.idmap[..n - 2].to_vec(), &base.text, base.seq)));
    rows.push(("empty", with(Vec::new(), &base.text, base.seq)));
    rows.push(("long", with(base.idmap.iter().copied().chain([RecordId(77), RecordId(78)]).collect(), &base.text, base.seq)));
    rows.push(("unknown ids", with((0..n as u128).map(|i| RecordId(500 + i)).collect(), &base.text, base.seq)));
    rows.push(("one id for all", with(vec![base.idmap[1]; n], &base.text, base.seq)));
    rows.push(("turned round", with(base.idmap.iter().rev().copied().collect(), &base.text, base.seq)));
    rows.push(("nil", with(vec![RecordId::NIL; n], &base.text, base.seq)));
    rows.push(("a later seq", with(base.idmap.clone(), &base.text, base.seq + 1000)));
    rows.push(("a text with a mistake", with(base.idmap.clone(), &base.text.replace("{ height: 3m }", "{ height: 3m"), base.seq)));
    rows.push(("no text", with(base.idmap.clone(), "", base.seq)));
    rows.push(("another text", with(base.idmap.clone(), &header("wall q\n"), base.seq)));
    let texts = [header(start), header(&start.replace("3m", "4m")), header("wall a\n"), String::new()];
    for (what, row) in &rows {
        for text in &texts {
            if let Ok(out) = import_with(&doc, row, text, &mut Ids(0x100), catalog()) {
                let mut after = doc.clone();
                after.apply(&change(0xc3, out.ops.clone()));
                after.check().unwrap_or_else(|e| panic!("{what}: {e:?}"));
            }
            let _ = rebase_with(&doc, &row.text, "model.oil", catalog());
        }
    }
}

/// What a stale import says of one slot. 10.4: "those where base, document and text hold three different values (the
/// text's edit is applied, and the value it replaces is shown, with the change that wrote it), and those where the
/// text still holds the base value while the document has moved on (left alone)".
fn stale(start: &str, theirs: Vec<(u128, Vec<Op>)>, text: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (mut doc, base) = started(start);
    for (id, ops) in theirs {
        let done = doc.apply(&change(id, ops));
        assert!(done.adjusted.iter().all(|(_, how)| matches!(how, Adjustment::Replaced(_))), "{:?}", done.adjusted);
    }
    let out = import_with(&doc, &base, &header(text), &mut Ids(0x100), catalog()).unwrap();
    assert_eq!(out.base_seq, base.seq);
    let both = out.both_changed.iter().map(|(l, c)| format!("{} by {:x}", place(l), c.0));
    (out.ops.iter().map(said).collect(), both.collect(), out.left_alone.iter().map(place).collect())
}

#[test]
fn the_two_lists_of_a_stale_import() {
    use doc_support::{mv, note, set};
    let none: Vec<String> = Vec::new();
    let list = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let start = "wall a { height: 3m, size: 1m }\nwall b\n";
    // Three values: the edit is applied, and the change named is the one that wrote what it replaces, the last one.
    let got = stale(start, vec![(0xc2, vec![set(1, "height", "4m")]), (0xc4, vec![set(1, "height", "5m")])], "wall a { height: 6m, size: 1m }\nwall b\n");
    assert_eq!(got, (list(&["set 1.height = 6m"]), list(&["1.height by c4"]), none.clone()));
    // The text has the base value: left alone, and nothing is written.
    let got = stale(start, vec![(0xc2, vec![set(1, "height", "4m")])], start);
    assert_eq!(got, (none.clone(), none.clone(), list(&["1.height"])));
    let got = stale(start, vec![(0xc2, vec![set(1, "height", "4m")])], "wall a { height: 3m, size: 2m }\nwall b\n");
    assert_eq!(got, (list(&["set 1.size = 2m"]), none.clone(), list(&["1.height"])));
    // Others wrote and wrote the base value back: the document has not moved on.
    let got = stale(start, vec![(0xc2, vec![set(1, "height", "4m")]), (0xc4, vec![set(1, "height", "3m")])], "wall a { height: 6m, size: 1m }\nwall b\n");
    assert_eq!(got, (list(&["set 1.height = 6m"]), none.clone(), none.clone()));
    // Both wrote the same: two values, not three.
    let got = stale(start, vec![(0xc2, vec![set(1, "height", "6m")])], "wall a { height: 6m, size: 1m }\nwall b\n");
    assert_eq!(got.1, none);
    assert_eq!(got.2, none);
    // The text takes a field away that others have edited: three values, of which one is none.
    let got = stale(start, vec![(0xc2, vec![set(1, "height", "4m")])], "wall a { size: 1m }\nwall b\n");
    assert_eq!(got, (list(&["set 1.height reset"]), list(&["1.height by c2"]), none.clone()));
    // Names, notes and places.
    let got = stale(start, vec![(0xc2, vec![name(1, "theirs")])], "wall mine { height: 3m, size: 1m }\nwall b\n");
    assert_eq!(got, (list(&["name 1 mine"]), list(&["1 by c2"]), none.clone()));
    let got = stale(start, vec![(0xc2, vec![name(1, "theirs")])], start);
    assert_eq!(got, (none.clone(), none.clone(), list(&["1"])));
    let got = stale(start, vec![(0xc2, vec![note(1, "theirs")])], "// mine\nwall a { height: 3m, size: 1m }\nwall b\n");
    assert_eq!(got, (list(&["note 1 mine"]), list(&["1 by c2"]), none.clone()));
    let got = stale("wall a\nwall b\nwall c\n", vec![(0xc2, vec![mv(1, None, Some(3))])], "wall a\nwall b\nwall c\n");
    assert_eq!(got.0, none);
    assert_eq!(got.1, none);
    // "A stale file therefore cannot ... delete a block it never saw", nor bring back one that others deleted.
    let got = stale("wall a\nwall b\n", vec![(0xc2, vec![doc_support::insert(9, None, Some(1), "new")])], "wall b\n");
    assert_eq!(got.0, list(&["delete 1"]));
    let got = stale("wall a\nwall b\n", vec![(0xc2, vec![del(1)])], "wall a { height: 9m }\nwall b\n");
    assert!(got.0.iter().all(|op| !op.starts_with("insert")), "{got:?}");
}

/// 9.9: "The builder produces the same edit operations as the text importer" and "References are record ids, exactly as
/// in the stored document." `Builder::with_ids` and `ops_with` are documented as the way to make blocks "that go into a
/// document which has others". The first thing such a block does is stand on a level or in a wall of that document.
#[test]
fn finding_builder_ops_cannot_mention_the_document_they_go_into() {
    use orbit_core::build::*;
    let mut doc = orbit_core::lang::bare_with("model", "level l at 0\nwall old on l along rect(4m, 3m)\n", catalog()).doc;
    let (level, old) = (doc.children(None)[0], doc.children(None)[1]);
    let mut b = Builder::new().with_ids(Ids(0x700));
    b.block("wall").name("w").on(level).along(rect(m(4.0), m(3.0)));
    b.block("window").in_(face(old, "south")).at(center());
    let ops = b.ops_with(catalog(), &doc, None, Some(old));
    let ops = ops.unwrap_or_else(|d| panic!("{:#?}", d.iter().map(|d| (d.code, d.message.clone())).collect::<Vec<_>>()));
    assert_eq!(ops.len(), 2);
    let done = doc.apply(&change(0xc9, ops));
    assert!(done.adjusted.is_empty(), "{:?}", done.adjusted);
    let field = |id: u128, key: &str| doc.records[&RecordId(id)].fields[&Sym::from(key)].value.clone().map(|v| v.0.to_string());
    assert_eq!(field(0x700, "on"), Some(level.spelled()));
    assert_eq!(field(0x701, "in"), Some(format!("{}.south", old.spelled())));
}
