//! Work package: foundation. The faces along a block's plan edges and the names they go by (4.3), the plan half of a face,
//! and `FacePos` resolution.
//!
//! A block that is placed against a face, or in one, needs to know where the face runs and how wide it is, and never how
//! high it reaches. [`FacePlan`] holds just that, in the own frame of the block that owns the face: so a block in a group
//! can stand against its neighbour before the group itself has a place.

use std::sync::Arc;

use crate::diag::{codes, Fix};
use crate::doc::Op;
use crate::eval::funcs::{compass_turn, edges, reversed, sin_cos};
use crate::eval::place::{turned_over, Anchor, AnchorRef, HostForm};
use crate::eval::run::Run;
use crate::eval::{Blocked, Eval, Query};
use crate::expr::{Callee, Expr, ExprSrc, Node};
use crate::ids::{InstId, Sym};
use crate::kinds::{AnchorClass, EdgeFaces};
use crate::lang::expr::names::text_of;
use crate::lang::expr::parse::parse_expr;
use crate::lang::expr::schema::COMPASS;
use crate::lang::expr::text::expr_text;
use crate::num::{Frame, Rect2, T_IN, V2, V3};
use crate::value::{Value, FacePos, Path2};

/// The four sides of a block with a rectangular extent (4.3).
pub(crate) const SIDES: [&str; 4] = ["front", "back", "left", "right"];
pub(crate) const CORNERS: [&str; 5] = ["sw", "se", "ne", "nw", "center"];

/// "The corner names, `center`, `start`, `end`, `inside`, `front`, `back`, `left`, `right` cannot be used as labels" (4.3).
pub(crate) fn is_taken(label: &str) -> bool {
    CORNERS.contains(&label) || SIDES.contains(&label) || matches!(label, "start" | "end" | "inside")
}

/// "The unique face whose outward normal lies within 22.5 degrees of that direction" (4.3), with room for the last bits of
/// a face that looks exactly halfway.
const COMPASS_REACH: f64 = std::f64::consts::FRAC_PI_8 + 1e-9;

/// What the name of an edge face or of a vertex means on a path.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum EdgeName {
    /// the face of an edge; `left` is the one on the left of travel
    Face { edge: usize, left: bool, index: bool },
    Vertex(usize),
    /// a compass word that these faces answer to: none, or more than one
    Unclear(Vec<Sym>),
    /// a label that several edges carry, by their index names: it names none of them
    Shared(Vec<Sym>),
    Unknown,
}

/// Where a face runs in plan, in the own frame of its owner.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FacePlan {
    /// the face frame, its origin at the owner's base
    pub own: Frame,
    pub width: f64,
    /// the path edge starts at the right end, as it does on an `.inside` face
    pub from_right: bool,
    pub host: HostForm,
    /// a side or an edge face, whose base line is the owner's base
    pub standard: bool,
}

/// Where on a face a guest comes to lie: its centre along x, and up the face when that is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spot {
    pub u: f64,
    pub v: Option<Rise>,
}

/// A distance up a face, or a share of its height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Rise {
    By(f64),
    Share(f64),
}

impl Rise {
    pub fn of(self, height: f64) -> f64 {
        match self {
            Rise::By(v) => v,
            Rise::Share(s) => s * height,
        }
    }
}

/// How far up the face a position is, when it says so.
pub(crate) fn rise(pos: &FacePos) -> Option<Rise> {
    match pos {
        FacePos::Uv(_, v, share) => Some(if *share { Rise::Share(*v) } else { Rise::By(*v) }),
        FacePos::Offset(p, _) => rise(p),
        _ => None,
    }
}

fn direction(a: V2, b: V2) -> V2 {
    (b - a).normalized().unwrap_or(V2::new(1.0, 0.0))
}

impl EdgeFaces {
    /// The faces of a closed outline: the edges themselves, with nothing inside.
    pub fn of_outline(path: Arc<Path2>) -> EdgeFaces {
        let n = edges(&path).len();
        EdgeFaces { path, left: vec![0.0; n], right: vec![0.0; n], host: Vec::new() }
    }

    fn label(&self, edge: usize) -> Option<&Sym> {
        self.path.labels.get(edge).and_then(|l| l.as_ref())
    }

    /// The edges with a label.
    fn labelled(&self, label: &str) -> Vec<usize> {
        (0..self.count()).filter(|i| self.label(*i).is_some_and(|l| &**l == label)).collect()
    }

    /// The label of an edge, or its index name when it has none of its own.
    pub(crate) fn name(&self, edge: usize) -> Sym {
        let own = self.label(edge).filter(|l| self.labelled(l).len() == 1);
        own.cloned().unwrap_or_else(|| format!("e{edge}").into())
    }

    fn count(&self) -> usize {
        edges(&self.path).len()
    }

    /// Whether the edge has a second face: a wall has, the rim of a slab has not.
    fn two_sided(&self, edge: usize) -> bool {
        let at = |v: &[f64]| v.get(edge).copied().unwrap_or(0.0);
        at(&self.left) + at(&self.right) > 0.0
    }

    /// The names of the faces, for a list of candidates.
    pub(crate) fn face_names(&self) -> Vec<Sym> {
        let mut all = Vec::new();
        for i in 0..self.count() {
            let name = self.name(i);
            if self.two_sided(i) {
                all.push(name.clone());
                all.push(format!("{name}.inside").into());
            } else {
                all.push(name);
            }
        }
        all
    }

    /// Every anchor that the edges give (4.3).
    pub(crate) fn anchor_names(&self) -> Vec<Sym> {
        let mut all = self.face_names();
        for i in 0..self.count() {
            let name = self.name(i);
            all.push(format!("{name}.start").into());
            all.push(format!("{name}.end").into());
        }
        if !self.path.closed {
            all.extend(["start", "end"].map(Sym::from));
            if self.count() == 1 {
                all.extend(["left", "right"].map(Sym::from));
            }
        }
        all
    }

    /// What a name means: a label, a compass word, an index name, with `.inside`, `.start` or `.end` after it.
    pub(crate) fn read(&self, name: &str) -> EdgeName {
        let n = self.path.pts.len();
        if !self.path.closed && n > 0 {
            match name {
                "start" => return EdgeName::Vertex(0),
                "end" => return EdgeName::Vertex(n - 1),
                _ => {}
            }
        }
        for (part, step) in [(".start", 0), (".end", 1)] {
            if let Some(edge) = name.strip_suffix(part) {
                return match self.read(edge) {
                    EdgeName::Face { edge, .. } => EdgeName::Vertex((edge + step) % n.max(1)),
                    other => other,
                };
            }
        }
        if let Some(outer) = name.strip_suffix(".inside") {
            return match self.read(outer) {
                EdgeName::Face { edge, left, index } if self.two_sided(edge) => {
                    EdgeName::Face { edge, left: !left, index }
                }
                EdgeName::Face { .. } => EdgeName::Unknown,
                other => other,
            };
        }
        let all = edges(&self.path);
        match self.labelled(name).as_slice() {
            [] => {}
            [edge] => return EdgeName::Face { edge: *edge, left: false, index: false },
            several => return EdgeName::Shared(several.iter().map(|i| self.name(*i)).collect()),
        }
        if !self.path.closed && all.len() == 1 && matches!(name, "left" | "right") {
            return EdgeName::Face { edge: 0, left: name == "left", index: false };
        }
        if COMPASS.contains(&name) {
            return self.looking(name);
        }
        match name.strip_prefix('e').and_then(|d| d.parse::<usize>().ok()) {
            Some(edge) if edge < all.len() => EdgeName::Face { edge, left: false, index: true },
            _ => EdgeName::Unknown,
        }
    }

    /// "On a closed outline the candidates are the outside faces. On an open path they are both faces of every segment."
    fn looking(&self, word: &str) -> EdgeName {
        let (s, c) = sin_cos(compass_turn(word).unwrap_or(0.0));
        let toward = V2::new(-s, c);
        let mut found = Vec::new();
        for (a, b, edge) in edges(&self.path) {
            let out = -direction(a, b).perp();
            for left in [false, true] {
                if left && (self.path.closed || !self.two_sided(edge)) {
                    continue;
                }
                let normal = if left { -out } else { out };
                if libm::atan2(normal.cross(toward).abs(), normal.dot(toward)) <= COMPASS_REACH {
                    found.push((edge, left));
                }
            }
        }
        if let [(edge, left)] = found.as_slice() {
            return EdgeName::Face { edge: *edge, left: *left, index: false };
        }
        let name = |(edge, left): &(usize, bool)| {
            let name = self.name(*edge);
            if *left { format!("{name}.inside").into() } else { name }
        };
        EdgeName::Unclear(found.iter().map(name).collect())
    }

    /// Where the faces on one side of two consecutive edges meet: the corner of the lines moved off the path.
    fn corner(&self, vertex: usize, before: Option<usize>, after: Option<usize>, left: bool) -> V2 {
        let all = edges(&self.path);
        let at = self.path.pts.get(vertex).copied().unwrap_or(V2::ZERO);
        let line = |edge: Option<usize>| {
            let (a, b, i) = all.get(edge?)?;
            let d = direction(*a, *b);
            let off = |v: &[f64]| v.get(*i).copied().unwrap_or(0.0);
            let side = if left { off(&self.left) } else { -off(&self.right) };
            Some((d, side))
        };
        match (line(before), line(after)) {
            (Some((d, s)), Some((e, t))) if d.cross(e).abs() > 1e-6 => {
                let (p, q) = (at + d.perp() * s, at + e.perp() * t);
                p + d * ((q - p).cross(e) / d.cross(e))
            }
            // The same line, or as good as: each edge has its own end there.
            (_, Some((e, t))) if before.is_none() || after.is_some() => at + e.perp() * t,
            (Some((d, s)), _) => at + d.perp() * s,
            _ => at,
        }
    }

    /// One face: its frame in the frame of the path, its width, and what it hosts.
    pub(crate) fn face(&self, edge: usize, left: bool) -> Option<(Frame, f64, HostForm)> {
        let all = edges(&self.path);
        let n = all.len();
        let (a, b, _) = *all.get(edge)?;
        let d = direction(a, b);
        let before = if edge > 0 { Some(edge - 1) } else { self.path.closed.then(|| n - 1) };
        let after = if edge + 1 < n { Some(edge + 1) } else { self.path.closed.then_some(0) };
        let next = (edge + 1) % self.path.pts.len().max(1);
        let from = self.corner(edge, before, Some(edge), left);
        let mut to = self.corner(next, Some(edge), after, left);
        // On a straight run the corner lies on the line of the edge that follows; this face ends on its own.
        let own = from + d * (to - from).dot(d);
        if (to - own).length() > T_IN {
            to = own;
        }
        let width = (to - from).dot(d);
        let out = if left { d.perp() } else { -d.perp() };
        let (origin, x) = if left { (to, -d) } else { (from, d) };
        let frame = Frame { origin: origin.with_z(0.0), x: x.with_z(0.0), y: V3::Z, z: out.with_z(0.0) };
        let host = match self.host.get(edge) {
            Some(h) => h.clone(),
            None => self.slab(edge),
        };
        Some((frame, width.max(0.0), host))
    }

    /// What bounds a void in a face that says nothing of it: the other face of a two-sided edge, or the nearest edge of the
    /// outline that runs back along this one.
    fn slab(&self, edge: usize) -> HostForm {
        let at = |v: &[f64]| v.get(edge).copied().unwrap_or(0.0);
        if self.two_sided(edge) {
            return HostForm::Slab { thickness: at(&self.left) + at(&self.right) };
        }
        let all = edges(&self.path);
        let Some((a, b, _)) = all.get(edge).copied() else { return HostForm::None };
        let d = direction(a, b);
        let mut depth: Option<f64> = None;
        for (p, q, j) in &all {
            let behind = (*p - a).dot(d.perp());
            let (s, t) = ((*q - a).dot(d), (*p - a).dot(d));
            let faces = *j != edge && direction(*p, *q).dot(d) < -1.0 + 1e-12 && behind > T_IN;
            if faces && t.min((b - a).length()) - s.max(0.0) > T_IN {
                depth = Some(depth.map_or(behind, |x| x.min(behind)));
            }
        }
        match depth.filter(|_| self.path.closed) {
            Some(thickness) => HostForm::Slab { thickness },
            None => HostForm::None,
        }
    }
}

/// `e3`: the number of an edge.
pub(crate) fn is_index(name: &str) -> bool {
    name.strip_prefix('e').is_some_and(|d| d.parse::<usize>().is_ok())
}

/// Names in a message: `` `south`, `east` ``.
pub(crate) fn listed(names: &[Sym]) -> String {
    names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
}

/// Labels for the edges of an outline that has none: the way each looks, told apart where two look the same way.
pub(crate) fn labels_for(path: &Path2) -> Vec<Sym> {
    let words: Vec<&str> = edges(path)
        .iter()
        .map(|(a, b, _)| {
            let out = -direction(*a, *b).perp();
            // `COMPASS` goes round counter-clockwise by eighths, with north where the turn is 0.
            let turn = libm::atan2(-out.x, out.y);
            let near = |w: &&&str| {
                let off = (compass_turn(w).unwrap_or(0.0) - turn).rem_euclid(std::f64::consts::TAU);
                off.min(std::f64::consts::TAU - off)
            };
            COMPASS.iter().min_by(|x, y| near(x).total_cmp(&near(y))).copied().unwrap_or("north")
        })
        .collect();
    let several = |w: &str| words.iter().filter(|x| **x == w).count() > 1;
    let mut all = Vec::with_capacity(words.len());
    for (i, w) in words.iter().enumerate() {
        let before = words.iter().take(i).filter(|x| *x == w).count();
        // `west_1` is the name of a part of an edge.
        all.push(if several(w) { format!("{w}_{}", letters(before)).into() } else { Sym::from(*w) });
    }
    all
}

/// a, b, …, z, aa, ab, …
fn letters(mut n: usize) -> String {
    let mut out = String::new();
    loop {
        out.insert(0, char::from(b'a' + (n % 26) as u8));
        if n < 26 {
            return out;
        }
        n = n / 26 - 1;
    }
}

impl Run<'_> {
    // ---- Edges ----

    /// The plan edges of a block and the faces along them, in its own frame; None for a block that has none. "A tilted or
    /// rolled solid has no edge-face anchors beyond `front`, `back`, `left`, `right`" (8.3).
    pub fn edges_of(&self, inst: InstId) -> Eval<Option<Arc<EdgeFaces>>> {
        Ok((*self.get::<Option<Arc<EdgeFaces>>>(Query::Edges(inst))?).clone())
    }

    /// The names of the standard anchors of an instance (4.3).
    pub fn standard_anchor_names(&self, inst: InstId) -> Eval<Vec<Sym>> {
        let found = self.edges_of(inst)?;
        let open = found.as_ref().is_some_and(|e| !e.path.closed);
        let mut all: Vec<Sym> = ["top_face", "bottom_face"].map(Sym::from).to_vec();
        // "The four sides of a kind with a rectangular extent": a path has the faces of its segments.
        all.extend(SIDES.iter().filter(|_| !open).map(|n| Sym::from(*n)));
        all.extend(CORNERS.map(Sym::from));
        all.extend(found.iter().flat_map(|e| e.anchor_names()));
        Ok(all)
    }

    /// A name that the list of anchors does not hold and that may still mean one: a compass word or an index name. A name
    /// that fits none or several is `E-ANCHOR`.
    pub fn implied_anchor(
        &self,
        b: InstId,
        name: &str,
        fail: &dyn Fn(&'static str, String) -> Blocked,
    ) -> Eval<bool> {
        let Some(e) = self.edges_of(b)? else { return Ok(false) };
        match e.read(name) {
            EdgeName::Face { index, .. } if index || COMPASS.contains(&name) => {
                if index {
                    let message = format!("`{name}` counts edges, and changes when a point is added: name the edge");
                    fail(codes::W_EDGE_INDEX, message);
                }
                Ok(true)
            }
            EdgeName::Unclear(found) => Err(self.unclear(b, &e, name, &found, fail)),
            EdgeName::Shared(found) => Err(self.shared(b, &e, name, &found, fail)?),
            _ => Ok(false),
        }
    }

    /// A label that several edges carry.
    fn shared(
        &self,
        b: InstId,
        e: &EdgeFaces,
        name: &str,
        found: &[Sym],
        fail: &dyn Fn(&'static str, String) -> Blocked,
    ) -> Eval<Blocked> {
        let (n, what) = (found.len(), self.path_of(b));
        let message = format!("`{name}` names {n} edges of `{what}`: {}. Each needs a label of its own", listed(found));
        let blocked = fail(codes::E_ANCHOR, message);
        if let Some(fix) = self.label_fix(b, e)? {
            self.amend(blocked, |d| d.fixes.push(fix));
        }
        Ok(blocked)
    }

    fn unclear(
        &self,
        b: InstId,
        e: &EdgeFaces,
        name: &str,
        found: &[Sym],
        fail: &dyn Fn(&'static str, String) -> Blocked,
    ) -> Blocked {
        let what = self.path_of(b);
        let message = if found.is_empty() {
            format!("no face of `{what}` looks {name}: it has {}", listed(&e.face_names()))
        } else {
            format!("more than one face of `{what}` looks {name}: {}", listed(found))
        };
        let blocked = fail(codes::E_ANCHOR, message);
        // "On an outline that carries no labels its fix writes labels into the path."
        if e.path.labels.iter().all(|l| l.is_none()) {
            if let Ok(Some(fix)) = self.label_fix(b, e) {
                self.amend(blocked, |d| d.fixes.push(fix));
            }
        }
        blocked
    }

    /// Writes labels into the `poly` or `polyline` that a block's edges come from: for each edge that has none of its own.
    fn label_fix(&self, b: InstId, e: &EdgeFaces) -> Eval<Option<Fix>> {
        let Some((id, r)) = self.own_record(b).and_then(|id| Some((id, self.doc.records.get(&id)?))) else {
            return Ok(None);
        };
        let Some((key, text)) = ["along", "outline", "profile"].into_iter().find_map(|k| Some((k, text_of(r, k)?))) else {
            return Ok(None);
        };
        let (source, problems) = parse_expr(text);
        let Node::Call { callee: Callee::Builtin(f), args } = &source.node else { return Ok(None) };
        let open = f.as_ref() == "polyline";
        if !problems.is_empty() || !(open || &**f == "poly") || args.len() != e.path.pts.len() || args.len() < 2 {
            return Ok(None);
        }
        let edges = if open { args.len() - 1 } else { args.len() };
        let written = self.written_edges(b, key, args.len())?;
        // The labels that stay, and a new one for each edge that has none or shares it.
        let own = |i: usize| e.label(i).filter(|l| e.labelled(l).len() == 1).cloned();
        let mut taken: Vec<Sym> = (0..edges).filter_map(own).collect();
        let looks = labels_for(&e.path);
        let mut labels: Vec<Option<Sym>> = vec![None; args.len()];
        let mut slots: Vec<(usize, usize)> = written.into_iter().take(edges).enumerate().map(|(edge, at)| (at, edge)).collect();
        slots.sort();
        for (slot, edge) in slots {
            let label = match own(edge) {
                Some(l) => l,
                None => {
                    let stem = e.label(edge).or(looks.get(edge)).cloned().unwrap_or_else(|| "side".into());
                    // One that several share is told apart by a letter, as two that look the same way are.
                    let plain = Some(stem.clone()).filter(|_| e.label(edge).is_none());
                    let mut tries = plain.into_iter().chain((0..).map(|k| format!("{stem}_{}", letters(k)).into()));
                    let Some(new) = tries.find(|l| !taken.contains(l)) else { return Ok(None) };
                    taken.push(new.clone());
                    new
                }
            };
            match labels.get_mut(slot) {
                Some(l) => *l = Some(label),
                None => return Ok(None),
            }
        }
        let titled: Vec<Sym> = labels.iter().flatten().cloned().collect();
        let named = labels.into_iter().zip(args).map(|(l, (_, a))| (l, a.clone())).collect();
        let node = Node::Call { callee: Callee::Builtin(f.clone()), args: named };
        let text = expr_text(&Expr { node, tokens: source.tokens });
        Ok(Some(Fix {
            title: format!("name the edges {}", listed(&titled)),
            ops: vec![Op::SetField { id, field: key.into(), value: Some(ExprSrc(text.as_str().into())) }],
        }))
    }

    /// For each edge of a block, the argument of its `poly` or `polyline` that the edge starts at or, when the path is
    /// walked the other way than it is written, ends at: where its label stands.
    fn written_edges(&self, b: InstId, key: &str, n: usize) -> Eval<Vec<usize>> {
        let Some(Value::Path(raw)) = self.param_if(b, key)? else { return Ok(Vec::new()) };
        let numbered = Path2 { labels: (0..n).map(|i| Some(i.to_string().into())).collect(), ..(*raw).clone() };
        // `Ev::in_world` has turned it round already under an odd number of mirrors.
        let world = !raw.fixed.is_empty() && raw.fixed.iter().all(|f| *f);
        let turned = world && self.mirrors_from(self.parent_of(b))?.len() % 2 == 1;
        let labels = if turned { reversed(&numbered).labels } else { numbered.labels };
        let numbered = Path2 { labels, ..(*raw).clone() };
        let frame = || if key == "along" { self.context_frame(b) } else { self.plan_frame(b) };
        let q = self.localised(&numbered, &frame)?;
        Ok(q.labels.iter().map(|l| l.as_ref().and_then(|l| l.parse().ok()).unwrap_or(usize::MAX)).collect())
    }

    /// `E-ANCHOR` for a block named where one of its faces is wanted, "listing the faces".
    pub fn wants_face(&self, inst: InstId, key: &str, b: InstId) -> Eval<Blocked> {
        let names = match self.edges_of(b)? {
            Some(e) => e.face_names(),
            None => {
                let has = self.anchor_names(b)?;
                has.iter().filter(|n| SIDES.contains(&&***n)).cloned().collect()
            }
        };
        let what = self.path_of(b);
        let message = if names.is_empty() {
            format!("`{what}` has no faces")
        } else {
            format!("name a face of `{what}`: it has {}", listed(&names))
        };
        Ok(self.field_diag(inst, key, codes::E_ANCHOR, message))
    }

    // ---- The plan half of a face ----

    /// The members of a face of an outline that say nothing of its height; None for any other member.
    pub fn flat_member(&self, r: &AnchorRef, name: &str) -> Eval<Option<Value>> {
        if !matches!(name, "inside" | "start" | "end" | "width") {
            return Ok(None);
        }
        let Some(e) = self.edges_of(r.owner)?.filter(|e| matches!(e.read(&r.name), EdgeName::Face { .. })) else {
            return Ok(None);
        };
        if name == "width" {
            return Ok(self.flat_face(r)?.map(|f| Value::Length(f.width)));
        }
        let part: Sym = format!("{}.{name}", r.name).into();
        let known = matches!(e.read(&part), EdgeName::Face { .. } | EdgeName::Vertex(_));
        Ok(known.then(|| Value::Anchor(AnchorRef { owner: r.owner, name: part })))
    }

    pub fn face_plan(&self, r: &AnchorRef) -> Eval<FacePlan> {
        if let Some(found) = self.flat_face(r)? {
            return Ok(found);
        }
        // A face that only its kind knows, such as a roof plane. Its frame is taken back into the owner's.
        let a = self.anchor(r.owner, &r.name)?;
        if a.class != AnchorClass::Face {
            let what = format!("{}.{}", self.path_of(r.owner), r.name);
            return Err(self.fail(codes::E_ANCHOR, format!("`{what}` is not a face")));
        }
        let owner = self.plan_frame(r.owner)?;
        let f = if owner.is_reflection() { turned_over(a.frame, a.extent.x) } else { a.frame };
        let own = Frame {
            origin: owner.local_point(f.origin),
            x: owner.local_vector(f.x),
            y: owner.local_vector(f.y),
            z: owner.local_vector(f.z),
        };
        let from_right = r.name.ends_with(".inside");
        Ok(FacePlan { own, width: a.extent.x, from_right, host: a.host.clone(), standard: false })
    }

    /// A side or an edge face, for which no elevation and no place has to be known; None for another.
    pub fn flat_face(&self, r: &AnchorRef) -> Eval<Option<FacePlan>> {
        if self.lean(r.owner)?.is_some() {
            return Ok(None);
        }
        let found = self.edges_of(r.owner)?;
        if let Some(e) = &found {
            if let EdgeName::Face { edge, left, .. } = e.read(&r.name) {
                let face = e.face(edge, left);
                return Ok(face.map(|(own, width, host)| FacePlan { own, width, from_right: left, host, standard: true }));
            }
        }
        if SIDES.contains(&&*r.name) && found.is_none_or(|e| e.path.closed) {
            let extent = self.extent(r.owner)?;
            if !extent.is_empty() {
                let (own, width, deep) = side_face(&extent, &r.name);
                let host = HostForm::Slab { thickness: deep };
                return Ok(Some(FacePlan { own, width, from_right: false, host, standard: true }));
            }
        }
        Ok(None)
    }

    // ---- Positions on a face ----

    /// The centre of a guest of width `w` along the face, seen from outside. `world` gives the face frame in the world, which
    /// only `from(P, d)` needs.
    pub fn spot(
        &self,
        pos: &FacePos,
        face: &FacePlan,
        w: f64,
        world: &dyn Fn() -> Eval<Frame>,
        fail: &dyn Fn(&'static str, String) -> Blocked,
    ) -> Eval<Spot> {
        let wide = face.width;
        let along = |u: f64| Ok(Spot { u, v: None });
        let from_left = |d: f64| along(d + w / 2.0);
        let from_right = |d: f64| along(wide - d - w / 2.0);
        match pos {
            FacePos::Center => along(wide / 2.0),
            FacePos::At(d) => along(*d),
            FacePos::Left(d) => from_left(*d),
            FacePos::Right(d) => from_right(*d),
            FacePos::Start(d) if face.from_right => from_right(*d),
            FacePos::Start(d) => from_left(*d),
            FacePos::End(d) if face.from_right => from_left(*d),
            FacePos::End(d) => from_right(*d),
            FacePos::From(p, d) => along(world()?.local_point(*p).x + d),
            FacePos::Spread(i, n) => along((f64::from(*i) + 0.5) * wide / f64::from((*n).max(1))),
            FacePos::Bay(i) => {
                let HostForm::Framed { bays, .. } = &face.host else {
                    let message = "only a face of glazing has bays to count".into();
                    return Err(fail(codes::E_RELATION, message));
                };
                let i = *i as usize;
                match (bays.get(i), bays.get(i + 1)) {
                    (Some(a), Some(b)) => along((a + b) / 2.0),
                    _ => {
                        let n = bays.len().saturating_sub(1);
                        let message = format!("there is no bay {i}: this run has {n}, counted from 0");
                        Err(fail(codes::E_RANGE, message))
                    }
                }
            }
            FacePos::Offset(p, d) => {
                let s = self.spot(p, face, w, world, fail)?;
                Ok(Spot { u: s.u + d, ..s })
            }
            FacePos::Uv(p, ..) => Ok(Spot { v: rise(pos), ..self.spot(p, face, w, world, fail)? }),
        }
    }

    // ---- Anchors along the edges ----

    /// The anchor of an edge or of a vertex; None for a name that is neither.
    pub fn edge_anchor(&self, inst: InstId, name: &str) -> Eval<Option<Anchor>> {
        let Some(e) = self.edges_of(inst)? else { return Ok(None) };
        match e.read(name) {
            EdgeName::Face { edge, left, .. } => {
                let Some((local, width, host)) = e.face(edge, left) else { return Ok(None) };
                let own = self.world_frame(inst)?;
                let segment = u32::try_from(edge).unwrap_or(u32::MAX);
                let height = self.top_of_seg(inst, segment)? - self.base(inst)?;
                let mut frame = own.compose(&local);
                if frame.is_reflection() {
                    frame = turned_over(frame, width);
                }
                let extent = V2::new(width, height);
                Ok(Some(Anchor { name: name.into(), class: AnchorClass::Face, owner: inst, frame, extent, host }))
            }
            EdgeName::Vertex(i) => {
                let own = self.world_frame(inst)?;
                // "A path that passed through a mirror is also reversed" (4.2): what was its start is its end.
                let i = if own.is_reflection() { self.other_end(&e, name).unwrap_or(i) } else { i };
                let Some(p) = e.path.pts.get(i) else { return Ok(None) };
                let mut frame = Frame { origin: own.point(p.with_z(0.0)), ..own };
                if frame.is_reflection() {
                    frame.x = -frame.x;
                }
                let class = AnchorClass::Point;
                let host = HostForm::None;
                Ok(Some(Anchor { name: name.into(), class, owner: inst, frame, extent: V2::ZERO, host }))
            }
            EdgeName::Unclear(found) => {
                Err(self.unclear(inst, &e, name, &found, &|code, message| self.fail(code, message)))
            }
            EdgeName::Shared(found) => {
                Err(self.shared(inst, &e, name, &found, &|code, message| self.fail(code, message))?)
            }
            EdgeName::Unknown => Ok(None),
        }
    }

    fn other_end(&self, e: &EdgeFaces, name: &str) -> Option<usize> {
        let swapped = match name.strip_suffix("start") {
            Some(edge) => format!("{edge}end"),
            None => format!("{}start", name.strip_suffix("end")?),
        };
        match e.read(&swapped) {
            EdgeName::Vertex(i) => Some(i),
            _ => None,
        }
    }
}

/// A side of a rectangular extent: its frame, its width, and how far behind it the opposite side is. "`front` is the +y side,
/// `right` the +x side" (4.3); seen from outside, x runs from left to right.
pub(crate) fn side_face(r: &Rect2, name: &str) -> (Frame, f64, f64) {
    let size = r.size();
    let make = |origin: V2, x: V3, z: V3| Frame { origin: origin.with_z(0.0), x, y: V3::Z, z };
    match name {
        "front" => (make(r.max, -V3::X, V3::Y), size.x, size.y),
        "back" => (make(r.min, V3::X, -V3::Y), size.x, size.y),
        "right" => (make(V2::new(r.max.x, r.min.y), V3::Y, V3::X), size.y, size.x),
        _ => (make(V2::new(r.min.x, r.max.y), -V3::Y, -V3::X), size.y, size.x),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(closed: bool, pts: &[(f64, f64, &str)]) -> Arc<Path2> {
        Arc::new(Path2 {
            pts: pts.iter().map(|(x, y, _)| V2::new(*x, *y)).collect(),
            closed,
            labels: pts.iter().map(|(_, _, l)| (!l.is_empty()).then(|| Sym::from(*l))).collect(),
            fixed: vec![false; pts.len()],
            ..Path2::default()
        })
    }

    fn ring(left: f64, right: f64) -> EdgeFaces {
        let p = path(true, &[(0., 0., "south"), (8., 0., "east"), (8., 6., "north"), (0., 6., "west")]);
        EdgeFaces { path: p, left: vec![left; 4], right: vec![right; 4], host: vec![] }
    }

    fn face(edge: usize, left: bool) -> EdgeName {
        EdgeName::Face { edge, left, index: false }
    }

    fn close(a: V3, b: (f64, f64, f64)) -> bool {
        (a - V3::new(b.0, b.1, b.2)).length() < 1e-9
    }

    #[test]
    fn names_on_a_closed_outline() {
        let e = ring(0.2, 0.0);
        for (name, want) in [
            ("south", face(0, false)),
            ("west", face(3, false)),
            ("south.inside", face(0, true)),
            ("east.start", EdgeName::Vertex(1)),
            ("west.end", EdgeName::Vertex(0)),
            ("north.inside.end", EdgeName::Vertex(3)),
            ("northwest", EdgeName::Unclear(vec![])),
            ("e2", EdgeName::Face { edge: 2, left: false, index: true }),
            ("e4", EdgeName::Unknown),
            ("start", EdgeName::Unknown),
            ("left", EdgeName::Unknown),
            ("roof", EdgeName::Unknown),
        ] {
            assert_eq!(e.read(name), want, "{name}");
        }
        assert_eq!(ring(0.0, 0.0).read("south.inside"), EdgeName::Unknown, "a rim has no inside");
    }

    /// On an open path they are both faces of every segment, so `drive_wall.west` is the face that looks west whichever way
    /// the path was drawn, and its `.inside` is the other.
    #[test]
    fn compass_words_on_an_open_path() {
        let up = path(false, &[(0., 0., ""), (0., 5., "")]);
        let down = path(false, &[(0., 5., ""), (0., 0., "")]);
        let wall = |p: &Arc<Path2>| EdgeFaces { path: p.clone(), left: vec![0.1], right: vec![0.1], host: vec![] };
        // Going north the right of travel is east.
        assert_eq!(wall(&up).read("west"), face(0, true));
        assert_eq!(wall(&up).read("west.inside"), face(0, false));
        assert_eq!(wall(&down).read("west"), face(0, false));
        assert_eq!(wall(&down).read("east"), face(0, true));
        assert_eq!(wall(&up).read("north"), EdgeName::Unclear(vec![]));
        assert_eq!(wall(&up).read("right"), face(0, false));
        assert_eq!(wall(&up).read("left"), face(0, true));
        assert_eq!(wall(&up).read("start"), EdgeName::Vertex(0));
        assert_eq!(wall(&up).read("end"), EdgeName::Vertex(1));
        // Two segments look west: the word fits both.
        let step = path(false, &[(0., 0., "a"), (0., 5., "b"), (3., 5., "c"), (3., 9., "")]);
        let e = EdgeFaces { path: step, left: vec![0.1; 3], right: vec![0.1; 3], host: vec![] };
        assert_eq!(e.read("west"), EdgeName::Unclear(vec!["a.inside".into(), "c.inside".into()]));
    }

    #[test]
    fn a_compass_word_reaches_22_5_degrees() {
        for (degrees, fits) in [(0.0, true), (22.4, true), (22.5, true), (22.6, false), (-22.5, true), (-23.0, false)] {
            let (s, c) = (f64::to_radians(degrees).sin(), f64::to_radians(degrees).cos());
            // An edge that looks north when it runs west, turned.
            let p = path(false, &[(0., 0., ""), (-c, -s, "")]);
            let e = EdgeFaces { path: p, left: vec![0.0], right: vec![0.0], host: vec![] };
            assert_eq!(e.read("north") == face(0, false), fits, "{degrees}");
        }
    }

    /// "An inside face runs between the inside corners of the path's own vertices."
    #[test]
    fn faces_of_a_ring_of_walls() {
        let e = ring(0.2, 0.0);
        let (f, w, host) = e.face(0, false).unwrap();
        assert!(close(f.origin, (0., 0., 0.)) && close(f.x, (1., 0., 0.)) && close(f.z, (0., -1., 0.)));
        assert!((w - 8.0).abs() < 1e-9);
        assert_eq!(host, HostForm::Slab { thickness: 0.2 });
        // Seen from the room, the left end of the south wall is its east end.
        let (f, w, _) = e.face(0, true).unwrap();
        assert!(close(f.origin, (7.8, 0.2, 0.)) && close(f.x, (-1., 0., 0.)) && close(f.z, (0., 1., 0.)), "{f:?}");
        assert!((w - 7.6).abs() < 1e-9);
        // Centred on its path, the outer face is longer than the path.
        let (f, w, _) = ring(0.1, 0.1).face(1, false).unwrap();
        assert!(close(f.origin, (8.1, -0.1, 0.)) && (w - 6.2).abs() < 1e-9, "{f:?} {w}");
        for i in 0..4 {
            for left in [false, true] {
                let (f, _, _) = e.face(i, left).unwrap();
                assert!(close(f.x.cross(f.y), (f.z.x, f.z.y, f.z.z)), "right-handed");
            }
        }
    }

    #[test]
    fn the_ends_of_an_open_path_are_square() {
        let p = path(false, &[(0., 0., "a"), (4., 0., "b"), (4., 3., "")]);
        let e = EdgeFaces { path: p, left: vec![0.1; 2], right: vec![0.1; 2], host: vec![] };
        let (f, w, _) = e.face(0, false).unwrap();
        assert!(close(f.origin, (0., -0.1, 0.)) && (w - 4.1).abs() < 1e-9);
        let (f, w, _) = e.face(0, true).unwrap();
        assert!(close(f.origin, (3.9, 0.1, 0.)) && (w - 3.9).abs() < 1e-9);
        let (f, w, _) = e.face(1, false).unwrap();
        assert!(close(f.origin, (4.1, -0.1, 0.)) && (w - 3.1).abs() < 1e-9);
    }

    #[test]
    fn a_straight_run_keeps_the_length_of_its_edges() {
        let p = path(false, &[(0., 0., "a"), (4., 0., "b"), (9., 0., "")]);
        let e = EdgeFaces { path: p, left: vec![0.1, 0.3], right: vec![0.0; 2], host: vec![] };
        for (edge, from, wide) in [(0, 4.0, 4.0), (1, 9.0, 5.0)] {
            let (f, w, _) = e.face(edge, true).unwrap();
            assert!((f.origin.x - from).abs() < 1e-9 && (w - wide).abs() < 1e-9, "{edge}: {f:?} {w}");
        }
    }

    #[test]
    fn an_outline_hosts_where_an_edge_runs_back() {
        let l = path(
            true,
            &[(0., 0., "s"), (6., 0., "e"), (6., 2., "n1"), (2., 2., "in"), (2., 5., "n2"), (0., 5., "w")],
        );
        let e = EdgeFaces::of_outline(l);
        let deep = |i| e.face(i, false).unwrap().2;
        assert_eq!(deep(0), HostForm::Slab { thickness: 2.0 }, "the nearer of two");
        assert_eq!(deep(1), HostForm::Slab { thickness: 6.0 });
        assert_eq!(deep(4), HostForm::Slab { thickness: 5.0 });
        let t = path(true, &[(0., 0., ""), (4., 0., ""), (0., 4., "")]);
        assert_eq!(EdgeFaces::of_outline(t).face(0, false).unwrap().2, HostForm::None);
    }

    #[test]
    fn labels_that_a_fix_proposes() {
        let names = |p: Arc<Path2>| labels_for(&p).iter().map(|l| l.to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!(names(path(true, &[(0., 0., ""), (8., 0., ""), (8., 6., ""), (0., 6., "")])), "south east north west");
        let step = [(0., 0., ""), (6., 0., ""), (6., 2., ""), (2., 2., ""), (2., 5., ""), (0., 5., "")];
        assert_eq!(names(path(true, &step)), "south east_a north_a east_b north_b west");
        assert_eq!([0, 25, 26, 27, 701, 702].map(letters), ["a", "z", "aa", "ab", "zz", "aaa"]);
    }
}
