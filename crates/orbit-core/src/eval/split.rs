//! Work package: foundation. The fix that splits a run where a cover ends: "`E-UNDER-PARTIAL`, with the fixes `head:` and
//! splitting the run" (4.5 rule 2).

use std::collections::BTreeMap;

use crate::diag::Fix;
use crate::doc::{Op, PathStep, RecordKind};
use crate::eval::cover::{inside, written, Stretch};
use crate::eval::param::metres;
use crate::eval::run::Run;
use crate::eval::nodes::KindInput;
use crate::eval::{Eval, Query};
use crate::expr::{Callee, Expr, ExprSrc, Node};
use crate::ids::{InstId, RecordId, Sym};
use crate::kernel::Region2;
use crate::lang::expr::parse::parse_expr;
use crate::lang::expr::text::expr_text;
use crate::num::{A_MIN, MIN_FEATURE, TOL, T_ON, V2};
use crate::value::{Path2, Value};

fn source(text: &str) -> ExprSrc {
    ExprSrc(text.into())
}

/// Where a line runs in under a region and out again, as shares of its length. None when a part of the stretch that is not
/// under it would still reach under it: a cover that ends askew to the line leaves no clean cut.
fn cuts(s: &Stretch, above: &Region2) -> Option<Vec<f64>> {
    let (a, b) = s.line?;
    let (length, along) = ((b - a).length(), (b - a).normalized()?);
    // A run along the rim of a cover is under it, though its ends were rounded outside; but the margin that allows for that
    // moves the ends of the cover, so they are taken from what is under it without one.
    let exact: Vec<f64> = inside(above, a, b, 1e-8).into_iter().flat_map(|(from, to)| [from, to]).collect();
    let settle = |t: f64| exact.iter().copied().find(|e| (e - t).abs() * length <= TOL).unwrap_or(t);
    let under: Vec<(f64, f64)> =
        inside(above, a, b, T_ON).into_iter().map(|(from, to)| (settle(from), settle(to))).collect();
    // A cut that would leave less than a block may be long is none.
    let within = |t: &f64| *t * length > MIN_FEATURE && (1.0 - *t) * length > MIN_FEATURE;
    let at: Vec<f64> = under.iter().flat_map(|(from, to)| [*from, *to]).filter(within).collect();
    let ends: Vec<f64> = std::iter::once(0.0).chain(at.iter().copied()).chain([1.0]).collect();
    for part in ends.windows(2) {
        let [from, to] = part else { continue };
        let middle = (from + to) / 2.0;
        if under.iter().any(|(f, t)| *f < middle && middle < *t) {
            continue;
        }
        // What lies ahead of the first cut and behind the second: `clip` keeps what is on the left of a line.
        let (p, q) = (a + (b - a) * *from, a + (b - a) * *to);
        let mut open = s.region.clone();
        if *from > 0.0 {
            open = open.clip(p, p - along.perp());
        }
        if *to < 1.0 {
            open = open.clip(q, q + along.perp());
        }
        if open.intersect(above).area() > A_MIN {
            return None;
        }
    }
    (!at.is_empty()).then_some(at)
}

impl Run<'_> {
    /// Splits the run of a block at the ends of a cover over one of its segments: a span becomes several blocks, and a path
    /// that is written vertex by vertex gets vertices there. Each part then has a top of its own. None when the path is
    /// written in another way, or when a cut would not help.
    pub fn split_run(&self, inst: InstId, seg: u32, s: &Stretch, above: &Region2) -> Eval<Option<Fix>> {
        let (Some((a, b)), Some(at)) = (s.line, cuts(s, above)) else { return Ok(None) };
        let Some(record) = self.own_record(inst) else { return Ok(None) };
        // The positions are numbers, which would be the same at every turn of a loop.
        let node = self.at(inst)?;
        if node.outward().any(|n| matches!(n.step(), Some(PathStep::Iter(..)))) {
            return Ok(None);
        }
        // On the path, and not on the middle of the thickness.
        let points: Vec<V2> = at.iter().map(|t| a - s.off + (b - a) * *t).collect();
        let ops = match self.param_if(inst, "along")? {
            Some(Value::Path(p)) => self.with_vertices(inst, record, &p, &points)?,
            _ => self.in_blocks(inst, record, seg, &points)?,
        };
        let places: Vec<String> = at.iter().map(|t| metres(t * (b - a).length())).collect();
        let title = format!("split the run {} from its start", places.join(" and "));
        Ok(ops.map(|ops| Fix { title, ops }))
    }

    /// A position in the world as it can be written in a field of the block: like its neighbours, a pair of coordinates in
    /// the block's context, or a point of the world.
    fn place_text(&self, inst: InstId, p: V2, as_pair: bool) -> Eval<String> {
        // What is a rounding error away from zero is zero.
        let number = |x: f64| written(if x.abs() < 5e-7 { 0.0 } else { x });
        let (p, word) = match as_pair {
            true => (self.context_frame(inst)?.local_point(p.with_z(0.0)).xy(), ""),
            false => (p, "world"),
        };
        Ok(format!("{word}({}, {})", number(p.x), number(p.y)))
    }

    /// `from A to B` as `from A to P`, and a new block of the same kind `from P to B`.
    fn in_blocks(&self, inst: InstId, r: RecordId, seg: u32, points: &[V2]) -> Eval<Option<Vec<Op>>> {
        // The new block has the fields of this one, so all of them are read.
        let input = self.get::<Option<KindInput>>(Query::KindOf(r))?;
        let Some(KindInput { kind: kind @ RecordKind::Block(_), parent }) = &*input else { return Ok(None) };
        let mut fields: BTreeMap<Sym, ExprSrc> = BTreeMap::new();
        for key in self.get::<Vec<Sym>>(Query::FieldNames(r))?.iter() {
            if let Some(text) = self.field(r, key)? {
                fields.insert(key.clone(), source(&text));
            }
        }
        let Some(end) = fields.get("to").cloned().filter(|_| seg == 0 && fields.contains_key("from")) else {
            return Ok(None);
        };
        let name = (*self.get::<Option<Sym>>(Query::Name(r))?).clone();
        let mut as_pair = false;
        for key in ["from", "to"] {
            as_pair |= matches!(self.param_if(inst, key)?, Some(Value::Vec(..)));
        }
        let mut texts = Vec::new();
        for p in points {
            texts.push(source(&self.place_text(inst, *p, as_pair)?));
        }
        let mut ops = Vec::new();
        let set = |field: &str, value| Op::SetField { id: r, field: field.into(), value };
        ops.push(set("to", texts.first().cloned()));
        if fields.remove("at").is_some() {
            // It said where on the first face the whole run starts; the point at the other end says so now.
            ops.push(set("at", None));
        }
        let mut after = r;
        for (i, from) in texts.iter().enumerate() {
            let to = texts.get(i + 1).unwrap_or(&end);
            let mut own = fields.clone();
            own.insert("from".into(), from.clone());
            own.insert("to".into(), to.clone());
            let id = self.new_id(&[b"split", &r.0.to_be_bytes(), from.0.as_bytes()])?;
            ops.push(Op::Insert {
                id,
                parent: *parent,
                after: Some(after),
                kind: kind.clone(),
                // One that is taken is counted on (10.2).
                name: name.as_ref().map(|n| format!("{n}_{}", i + 2).as_str().into()),
                fields: own,
                note: None,
            });
            after = id;
        }
        Ok(Some(ops))
    }

    /// `polyline(A, B)` as `polyline(A, P, B)`.
    fn with_vertices(&self, inst: InstId, r: RecordId, p: &Path2, points: &[V2]) -> Eval<Option<Vec<Op>>> {
        let Some((written, problems)) = self.field(r, "along")?.map(|t| parse_expr(&t)) else { return Ok(None) };
        let Node::Call { callee: Callee::Builtin(f), args } = &written.node else { return Ok(None) };
        if !problems.is_empty() || !matches!(&**f, "poly" | "polyline") || args.len() != p.pts.len() {
            return Ok(None);
        }
        let frame = self.context_frame(inst)?;
        let fixed = |i: usize| p.fixed.get(i).copied().unwrap_or(false);
        let as_pair = !(0..p.pts.len()).all(fixed);
        let world = |(i, v): (usize, &V2)| if fixed(i) { *v } else { frame.point(v.with_z(0.0)).xy() };
        let pts: Vec<V2> = p.pts.iter().enumerate().map(world).collect();
        let taken: Vec<Sym> = args.iter().filter_map(|(l, _)| l.clone()).collect();
        let mut added = 0;
        let mut new = Vec::new();
        for (i, (label, vertex)) in args.iter().enumerate() {
            new.push((label.clone(), vertex.clone()));
            let next = if p.closed { pts.get((i + 1) % pts.len()) } else { pts.get(i + 1) };
            let (Some(from), Some(to)) = (pts.get(i), next) else { continue };
            let Some(along) = (*to - *from).normalized() else { continue };
            let length = (*to - *from).length();
            let mut here: Vec<(f64, V2)> = points
                .iter()
                .map(|q| ((*q - *from).dot(along), *q))
                .filter(|(t, q)| *t > 0.0 && *t < length && (*from + along * *t - *q).length() <= TOL)
                .collect();
            here.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut n = 2;
            for (_, q) in here {
                let label = label.as_ref().map(|l| loop {
                    let name = Sym::from(format!("{l}_{n}").as_str());
                    n += 1;
                    if !taken.contains(&name) {
                        break name;
                    }
                });
                let (vertex, _) = parse_expr(&self.place_text(inst, q, as_pair)?);
                new.push((label, vertex));
                added += 1;
            }
        }
        if added != points.len() {
            return Ok(None);
        }
        let node = Node::Call { callee: Callee::Builtin(f.clone()), args: new };
        let text = expr_text(&Expr { node, tokens: written.tokens });
        Ok(Some(vec![Op::SetField { id: r, field: "along".into(), value: Some(source(&text)) }]))
    }
}
