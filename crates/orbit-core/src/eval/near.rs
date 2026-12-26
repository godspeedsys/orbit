//! Work package: foundation. `W-NEAR-ALIGNED` (5.3): two blocks that cut one target and leave a step between `T_ON` and
//! `MIN_FEATURE` in it, which is almost always a conversion of units and never a design. The kernel finds the planes; which
//! blocks and which of their parameters put them there, and how to bring them into line, is found here.

use std::collections::{BTreeMap, BTreeSet};

use crate::diag::{codes, Fix};
use crate::doc::{Op, PathStep};
use crate::eval::cover::written;
use crate::eval::faces::rise;
use crate::eval::hull::hull;
use crate::eval::run::Run;
use crate::eval::Eval;
use crate::expr::{BinOp, Callee, Expr, ExprSrc, Node, UnOp};
use crate::ids::{InstId, Loc, RecordId};
use crate::kernel::{near_aligned, Cell, ConvexRegion};
use crate::kinds::Part;
use crate::lang::expr::checker::diag;
use crate::lang::expr::parse::parse_expr;
use crate::lang::expr::text::expr_text;
use crate::num::{Aabb, MIN_FEATURE, RES, T_ON, V3};
use crate::units::message_metres;
use crate::value::{FacePos, Value};

/// Tells the two sides of a plane apart: nothing that is built is square to it.
const ODD: V3 = V3 { x: 0.537_128, y: 0.612_953, z: 0.579_417 };
/// Normals that differ by less belong to parallel planes, for a first look. `near_aligned` has the last word.
const ALIKE: f64 = 1.0e-6;

/// One convex part of what a block took from a target.
pub(crate) struct Hole {
    pub by: InstId,
    /// the place of the block among the claimants, which stand in document order
    pub order: usize,
    pub region: ConvexRegion,
    /// The void of a guest, whose planes are where its numbers say. The planes of a block that passes come from its cells.
    pub exact: bool,
}

/// How far apart two planes have to be to be apart: `T_ON`. The planes of a cell go through corners that are rounded to the
/// lattice, so they are off by twice that, and turned by a step of the lattice over the width of the cell: which comes to
/// more the farther the two are from each other.
fn noise((a, p): (&Hole, &Cell), (b, q): (&Hole, &Cell)) -> f64 {
    if a.exact && b.exact {
        return T_ON;
    }
    let (p, q) = (p.aabb(), q.aabb());
    let least = |b: Aabb| (b.max.x - b.min.x).min(b.max.y - b.min.y).min(b.max.z - b.min.z).max(MIN_FEATURE);
    let apart = ((p.min + p.max) - (q.min + q.max)).length() / 2.0;
    2.0 * T_ON + 2.0 * RES / least(p).min(least(q)) * apart
}

/// A face of the later of two holes that all but lies in the plane of a face of the earlier.
#[derive(Clone, Copy, Debug)]
struct Step {
    /// outward from the later hole
    out: V3,
    /// what brings it into line
    shift: V3,
    /// The face on the other side of the later hole lies in the plane of a face of the earlier already.
    held: bool,
}

/// What a parameter does to a face of the block's hole.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    /// moves it in plan
    Move(V3),
    /// makes the hole wider on the side that looks this way, and leaves the other
    Widen(V3, f64),
    /// moves it up
    Raise(f64),
}

/// The pairs of holes of different blocks with parallel planes that are nearly in line: few, whatever the number of holes.
fn pairs(holes: &[Hole]) -> BTreeSet<(usize, usize)> {
    let mut planes: Vec<(f64, V3, usize)> = Vec::new();
    for (i, h) in holes.iter().enumerate() {
        for p in &h.region.planes {
            let side = if p.n.dot(ODD) < 0.0 { -1.0 } else { 1.0 };
            planes.push((p.d * side, p.n * side, i));
        }
    }
    planes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    let mut found = BTreeSet::new();
    for (i, (d, n, h)) in planes.iter().enumerate() {
        for (e, m, k) in planes.iter().skip(i + 1).take_while(|p| p.0 - d < MIN_FEATURE) {
            if e - d <= T_ON || (*n - *m).length() > ALIKE {
                continue;
            }
            let (Some(a), Some(b)) = (holes.get(*h), holes.get(*k)) else { continue };
            match a.order.cmp(&b.order) {
                std::cmp::Ordering::Less => found.insert((*h, *k)),
                std::cmp::Ordering::Greater => found.insert((*k, *h)),
                std::cmp::Ordering::Equal => false,
            };
        }
    }
    found
}

/// Whether the hole `b` has a face that looks along `out` in the plane of a face of `a`.
fn in_line(a: &Cell, b: &Cell, out: V3, by: f64) -> bool {
    b.planes.iter().filter(|q| (q.n - out).length() <= ALIKE).any(|q| {
        a.planes.iter().any(|p| {
            (p.n - q.n).length() <= ALIKE && (p.d - q.d).abs() <= by || (p.n + q.n).length() <= ALIKE && (p.d + q.d).abs() <= by
        })
    })
}

fn literal(e: &Expr) -> Option<f64> {
    match &e.node {
        Node::Len(l) => Some(l.metres()),
        Node::Unary(UnOp::Neg, inner) => literal(inner).map(|x| -x),
        _ => None,
    }
}

/// A length for the source. Faces lie on a lattice of about a thousandth of a millimetre, so what was measured between two of
/// them is rounded to as few decimals as say the same.
fn tidy(metres: f64) -> f64 {
    let rounded = [(1.0e3, T_ON), (1.0e4, T_ON), (1.0e5, T_ON / 2.0)].map(|(n, by)| (libm::round(metres * n) / n, by));
    rounded.into_iter().find(|(x, by)| (x - metres).abs() <= *by).map_or(metres, |(x, _)| x)
}

fn length(metres: f64) -> Expr {
    parse_expr(&written(tidy(metres))).0
}

/// An expression and `d` more: a length as a new length, and what is not one number with a term at its end.
fn plus(e: &Expr, d: f64) -> Expr {
    if let Some(x) = literal(e) {
        return length(x + d);
    }
    if let Node::Binary(op @ (BinOp::Add | BinOp::Sub), a, last) = &e.node {
        if let Some(x) = literal(last) {
            let sum = tidy(if *op == BinOp::Sub { d - x } else { d + x });
            return if sum == 0.0 { (**a).clone() } else { plus_term(a, sum) };
        }
    }
    plus_term(e, d)
}

fn plus_term(e: &Expr, d: f64) -> Expr {
    let op = if d < 0.0 { BinOp::Sub } else { BinOp::Add };
    Expr { node: Node::Binary(op, Box::new(e.clone()), Box::new(length(d.abs()))), tokens: e.tokens }
}

/// A position on a face, `d` further to the right.
fn along(e: &Expr, d: f64, from_right: bool) -> Expr {
    let node = match &e.node {
        Node::Call { callee: Callee::Builtin(f), args } => {
            let sign = match &**f {
                "left" => 1.0,
                "right" => -1.0,
                "start" => if from_right { -1.0 } else { 1.0 },
                "end" => if from_right { 1.0 } else { -1.0 },
                _ => return plus(e, d),
            };
            let args = args.iter().map(|(l, a)| (l.clone(), plus(a, d * sign))).collect();
            Node::Call { callee: Callee::Builtin(f.clone()), args }
        }
        Node::Tuple(v) => {
            let mut v = v.clone();
            if let Some(u) = v.first_mut() {
                *u = along(u, d, from_right);
            }
            Node::Tuple(v)
        }
        _ => return plus(e, d),
    };
    Expr { node, tokens: e.tokens }
}

/// A pair of coordinates, or a point of the world, moved. None for a point that is given in another way.
fn moved(e: &Expr, local: V3, world: V3) -> Option<Expr> {
    // What is no move at all leaves the coordinate as it is written.
    let add = |e: &Expr, d: f64| if d.abs() < T_ON / 2.0 { e.clone() } else { plus(e, d) };
    let node = match &e.node {
        Node::Tuple(v) => {
            let by = [local.x, local.y];
            Node::Tuple(v.iter().enumerate().map(|(i, c)| add(c, by.get(i).copied().unwrap_or(0.0))).collect())
        }
        Node::Call { callee: Callee::Builtin(f), args } if &**f == "world" => {
            let by = [world.x, world.y];
            let args = args.iter().enumerate();
            let args = args.map(|(i, (l, c))| (l.clone(), add(c, by.get(i).copied().unwrap_or(0.0)))).collect();
            Node::Call { callee: Callee::Builtin(f.clone()), args }
        }
        _ => return None,
    };
    Some(Expr { node, tokens: e.tokens })
}

/// The side of the hole that a position on a face fixes, as a sign along the face; 0 for one that fixes its middle.
fn anchored(p: &FacePos, from_right: bool) -> f64 {
    let start = if from_right { 1.0 } else { -1.0 };
    match p {
        FacePos::Left(_) => -1.0,
        FacePos::Right(_) => 1.0,
        FacePos::Start(_) => start,
        FacePos::End(_) => -start,
        FacePos::Offset(p, _) | FacePos::Uv(p, ..) => anchored(p, from_right),
        _ => 0.0,
    }
}

impl Run<'_> {
    /// "Where two blocks leave such a step …, `W-NEAR-ALIGNED` names both blocks, both parameters and the offset, with a fix
    /// that aligns the later to the earlier" (5.3). One for each later block, whatever it is nearly in line with.
    pub fn tell_near(&self, target: InstId, shell: &[Part], holes: &[Hole]) -> Eval<()> {
        let pairs = pairs(holes);
        if pairs.is_empty() {
            return Ok(());
        }
        // The bands of one run are one piece of the block: a door may stand in one and the window over it in another.
        let mut pieces: BTreeMap<u16, Vec<&Cell>> = BTreeMap::new();
        for p in shell {
            pieces.entry(p.piece).or_default().extend(&p.solid.cells);
        }
        let whole = |cells: &Vec<&Cell>| match cells.as_slice() {
            [one] => Some((*one).clone()),
            several => Cell::from_planes(&hull(several, 0.0)?.planes),
        };
        let whole: Vec<Cell> = pieces.values().filter_map(whole).collect();
        // By the later block, then by the earlier.
        let mut found: BTreeMap<(usize, usize), (InstId, InstId, Vec<Step>)> = BTreeMap::new();
        for (a, b) in pairs {
            let (Some(a), Some(b)) = (holes.get(a), holes.get(b)) else { continue };
            let (Some(p), Some(q)) = (Cell::from_planes(&a.region.planes), Cell::from_planes(&b.region.planes)) else { continue };
            let least = noise((a, &p), (b, &q));
            for n in whole.iter().flat_map(|t| near_aligned(t, &p, &q)).filter(|n| n.offset.abs() > least) {
                let (Some(mine), Some(its)) = (q.planes.get(n.planes.1), p.planes.get(n.planes.0)) else { continue };
                let step = Step { out: mine.n, shift: its.n * -n.offset, held: in_line(&p, &q, -mine.n, least) };
                let steps = &mut found.entry((b.order, a.order)).or_insert((b.by, a.by, Vec::new())).2;
                if !steps.iter().any(|s| (s.out - step.out).length() <= ALIKE && (s.shift - step.shift).length() <= T_ON) {
                    steps.push(step);
                }
            }
        }
        let mut later: BTreeMap<usize, (InstId, Vec<(InstId, Vec<Step>)>)> = BTreeMap::new();
        for ((order, _), (by, earlier, steps)) in found {
            later.entry(order).or_insert((by, Vec::new())).1.push((earlier, steps));
        }
        for (by, near) in later.into_values() {
            self.near_step(target, by, &near)?;
        }
        Ok(())
    }

    fn near_step(&self, target: InstId, by: InstId, near: &[(InstId, Vec<Step>)]) -> Eval<()> {
        // For each parameter of this block the first that it is off from, how far, and how many more there are.
        let mut said: Vec<(&'static str, String, usize)> = Vec::new();
        let mut changes: Vec<(&'static str, Change)> = Vec::new();
        for (earlier, steps) in near {
            let mut keys: BTreeSet<&'static str> = BTreeSet::new();
            for (i, s) in steps.iter().enumerate() {
                let level = s.out.z.abs() > 1.0 - ALIKE;
                let same = |o: &&Step| (o.out + s.out).length() <= ALIKE && (o.shift - s.shift).length() <= T_ON;
                // Two sides that are off by the same are one block that is off: its lower one tells of it, or the first.
                let other = steps.iter().position(|o| same(&o));
                if other.is_some_and(|o| if level { s.out.z > 0.0 } else { o < i }) {
                    continue;
                }
                let key = self.placed_by(by, s)?;
                let its = self.placed_by(*earlier, &Step { held: false, ..*s })?;
                let fresh = keys.insert(key);
                match said.iter_mut().find(|(k, ..)| *k == key) {
                    Some((.., more)) if fresh => *more += 1,
                    Some(_) => {}
                    None => {
                        let off = message_metres(s.shift.length(), 6);
                        said.push((key, format!("its `{key}` is {off} off the `{its}` of `{}`", self.path_of(*earlier)), 0));
                        changes.push((key, match (level, s.held) {
                            (true, _) => Change::Raise(s.shift.z),
                            (false, true) => Change::Widen(s.out, s.shift.dot(s.out)),
                            (false, false) => Change::Move(s.shift),
                        }));
                        let up = Step { out: V3::Z, ..*s };
                        if level && s.out.z < 0.0 && s.held && key == "sill" && self.placed_by(by, &up)? == "height" {
                            // Its top is in line already and has to stay.
                            changes.push(("height", Change::Raise(-s.shift.z)));
                        }
                    }
                }
                // Along and across: one position gives both.
                if let Some((_, Change::Move(all))) = changes.iter_mut().find(|(k, _)| *k == key && !level && !s.held) {
                    if all.dot(s.shift).abs() <= T_ON * T_ON {
                        *all = *all + s.shift;
                    }
                }
            }
        }
        let Some((first, ..)) = said.first() else { return Ok(()) };
        let more = |n: usize| match n {
            0 => String::new(),
            1 => ", and off one more block".into(),
            n => format!(", and off {n} more blocks"),
        };
        let each: Vec<String> = said.iter().map(|(_, one, n)| format!("{one}{}", more(*n))).collect();
        let message = format!("`{}` leaves a step in `{}` that is too small to build: {}", self.path_of(by), self.path_of(target), each.join("; "));
        let mut d = diag(codes::W_NEAR_ALIGNED, message);
        d.subject = Some(by);
        d.at = Some(Loc { record: self.record_of(by).unwrap_or(RecordId::NIL), field: Some((*first).into()), tokens: None });
        d.fixes.extend(self.aligned(by, near, &changes)?);
        self.emit(d);
        Ok(())
    }

    /// The parameter that puts a face of a block's hole where it is.
    fn placed_by(&self, inst: InstId, s: &Step) -> Eval<&'static str> {
        let given = |names: &[&'static str], or: &'static str| -> Eval<&'static str> {
            for name in names {
                if self.is_given(inst, name)? {
                    return Ok(name);
                }
            }
            Ok(or)
        };
        if s.out.z < ALIKE - 1.0 {
            let hosted = self.param_if(inst, "in")?.is_some() && self.has_param(inst, "sill")?;
            // A position with a height on the face takes the place of the sill.
            let up = matches!(self.param_if(inst, "at")?, Some(Value::Pos(p)) if rise(&p).is_some());
            return if hosted { Ok(if up { "at" } else { "sill" }) } else { given(&["base", "on"], "base") };
        }
        if s.out.z > 1.0 - ALIKE {
            return given(&["head", "top", "height", "size"], "height");
        }
        if s.held {
            return given(&["width", "size"], "width");
        }
        given(&["at", "from", "along", "outline", "profile"], "at")
    }

    /// The fix that makes the changes to a block's own fields; None when one of them cannot be written there.
    fn aligned(&self, by: InstId, near: &[(InstId, Vec<Step>)], changes: &[(&'static str, Change)]) -> Eval<Option<Fix>> {
        let (Some(record), Some((to, _))) = (self.own_record(by), near.first()) else { return Ok(None) };
        // The record of a block in a loop or in a definition is that of its fellows too, which are where they should be.
        if self.at(by)?.outward().any(|n| matches!(n.step(), Some(PathStep::Iter(..)))) {
            return Ok(None);
        }
        let mut above = self.parent_of(by);
        while let Some(p) = above {
            if self.defined_by(p)?.is_some() {
                return Ok(None);
            }
            above = self.parent_of(p);
        }
        let mut ops = Vec::new();
        let mut texts = Vec::new();
        for (key, change) in changes {
            let Some(new) = self.changed(by, record, key, *change)? else { continue };
            for (field, e) in new {
                let text = expr_text(&e);
                texts.push(format!("`{field}: {text}`"));
                ops.push(Op::SetField { id: record, field: field.into(), value: Some(ExprSrc(text.as_str().into())) });
            }
        }
        if ops.is_empty() {
            return Ok(None);
        }
        Ok(Some(Fix { title: format!("line it up with `{}`: {}", self.path_of(*to), texts.join(", ")), ops }))
    }

    /// The fields that make a change, with what they say then.
    fn changed(&self, by: InstId, r: RecordId, key: &'static str, change: Change) -> Eval<Option<Vec<(&'static str, Expr)>>> {
        let read = |key: &str| -> Eval<Option<Expr>> {
            let Some(text) = self.field(r, key)? else { return Ok(None) };
            let (e, problems) = parse_expr(&text);
            Ok(problems.is_empty().then_some(e))
        };
        // The face that the block is placed on, as the block reads it.
        let face = || -> Eval<_> {
            for name in ["in", "against"] {
                if let Some(face) = self.face_named(by, name)? {
                    let plan = self.face_plan(&face)?;
                    return Ok(Some((self.face_for(by, &face, &plan)?, plan.from_right)));
                }
            }
            Ok(None)
        };
        let one = |e: Expr| Ok(Some(vec![(key, e)]));
        match change {
            Change::Raise(_) if matches!(key, "at" | "on" | "size") => Ok(None),
            Change::Raise(d) => match (read(key)?, self.param_if(by, key)?) {
                (Some(e), Some(Value::Length(_) | Value::Elev(_))) => one(plus(&e, d)),
                // One that has its size from its kind is given one of its own.
                (None, Some(Value::Length(x))) => one(length(x + d)),
                _ => Ok(None),
            },
            Change::Widen(out, d) => {
                let (Some((frame, from_right)), Some(Value::Pos(p)), Some(Value::Length(w))) =
                    (face()?, self.param_if(by, "at")?, self.param_if(by, key)?)
                else {
                    return Ok(None);
                };
                // It grows away from the side that its position gives.
                if anchored(&p, from_right) * out.dot(frame.x) >= 0.0 {
                    return Ok(None);
                }
                one(read(key)?.map_or_else(|| length(w + d), |e| plus(&e, d)))
            }
            Change::Move(by_world) => {
                if let (Some(Value::Pos(_)), Some(e)) = (self.param_if(by, "at")?, read("at")?) {
                    let Some((frame, from_right)) = face()? else { return Ok(None) };
                    let d = by_world.dot(frame.x);
                    // Off the face, or up it, is not for a position along it.
                    if (by_world - frame.x * d).length() > T_ON {
                        return Ok(None);
                    }
                    return one(along(&e, d, from_right));
                }
                let local = self.context_frame(by)?.local_vector(by_world);
                let mut all = Vec::new();
                for key in if key == "from" { &["from", "to"][..] } else { &["at"][..] } {
                    match read(key)?.and_then(|e| moved(&e, local, by_world)) {
                        Some(e) => all.push((*key, e)),
                        None => return Ok(None),
                    }
                }
                Ok((matches!(key, "from" | "at")).then_some(all))
            }
        }
    }
}
