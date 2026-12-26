//! Work package: Verification. Implements the expected set of obligations, E1, and the report (12.3, 12.6).
//!
//! The order of work is fixed: validate; derive what must be proved from the bundle's tables and never from its list of
//! evidence; decide each obligation; report. Whatever is expected and has no procedure here ends undecided, so a bundle
//! can only be accepted for reasons this crate has checked.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::V3;

use crate::bounds::Fail;
use crate::cells::{check_ball, check_cell, check_separation, least_overlap, mm};
use crate::clip::volume;
use crate::contacts::{relation_is_real, Table};
use crate::index::{Index, Pool};
use crate::planes::{floor_of, reach};
use crate::sweep::{pairs, Pair};
use crate::validate::validate;
use crate::{drawings, hosting, roofs, rules, skin, support, tiling, zones};

/// Which obligations a run decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Everything section 12 expects. The only scope a verdict on a model may use.
    Full,
    /// G1 to G5, C1 and E1 over those: for the fixture pairs of those classes, which are bodies without a building
    /// round them.
    #[cfg_attr(not(test), allow(dead_code))]
    Geometry,
}

impl Scope {
    fn covers(self, class: ObligationClass) -> bool {
        self == Scope::Full || is_geometry(class)
    }
}

fn is_geometry(class: ObligationClass) -> bool {
    use ObligationClass::*;
    matches!(class, G1 | G2 | G3 | G4 | G5 | C1 | E1)
}

const EVERY_CLASS: [ObligationClass; 16] = {
    use ObligationClass::*;
    [
        G1, G2, G3, G4, G5, C1, C2, H1, L1, S1, R1, F1, F2, F3, D1, E1,
    ]
};

/// A pair of cells that owes a separation; `true` when the sweep has already found an axis plane between them.
pub type Owed = (CellAddr, CellAddr, bool);

/// The cell pairs whose boxes overlap, by what they owe.
#[derive(Default)]
pub struct Meetings {
    /// by body: pairs of its final cells (G2)
    pub within: BTreeMap<usize, Vec<Owed>>,
    /// by pair of bodies, the lower index first (C1)
    pub between: BTreeMap<(usize, usize), Vec<Owed>>,
    /// by clearance row: solid cells and cells of the zone (L1)
    zones: BTreeMap<usize, Vec<Owed>>,
}

fn meetings(ix: &Index) -> Meetings {
    let mut at = Vec::new();
    let mut boxes = Vec::new();
    for (i, body) in ix.bodies.iter().enumerate() {
        for (k, cell) in body.cells.iter().enumerate() {
            at.push((i, CellAddr::Body(i as u32, k as u32)));
            boxes.push(cell.bounds);
        }
    }
    for (i, zone) in ix.zones.iter().enumerate() {
        for (k, cell) in zone.iter().enumerate() {
            at.push((i, CellAddr::Zone(i as u32, k as u32)));
            boxes.push(cell.bounds);
        }
    }
    let mut out = Meetings::default();
    for Pair { a, b, axis } in pairs(&boxes) {
        if let (Some((i, x)), Some((j, y))) = (at.get(a), at.get(b)) {
            // The zones come after every solid cell, so the first of a pair is solid unless both are zones.
            let list = if matches!(x, CellAddr::Zone(..)) {
                continue;
            } else if matches!(y, CellAddr::Zone(..)) {
                out.zones.entry(*j).or_default()
            } else if i == j {
                out.within.entry(*i).or_default()
            } else {
                out.between.entry((*i, *j)).or_default()
            };
            list.push((*x, *y, axis));
        }
    }
    out
}

/// What must be proved: class and subjects, each once, in a fixed order.
fn expected(ix: &Index, meet: &Meetings) -> BTreeSet<(ObligationClass, Vec<InstId>)> {
    use ObligationClass::*;
    let b = ix.bundle;
    let mut out = BTreeSet::new();
    let mut owe = |class: ObligationClass, subjects: &[InstId]| {
        let mut s = subjects.to_vec();
        s.sort_unstable();
        out.insert((class, s));
    };
    for body in &b.bodies {
        for class in [G1, G2, G3, G4, G5] {
            owe(class, &[body.id]);
        }
        if support::owes(ix, body) {
            owe(S1, &[body.id]);
        }
    }
    // Two bodies no cell pair of which needs a certificate are separated by the sweep alone; they owe no row.
    for ((i, j), list) in &meet.between {
        if let (true, Some(x), Some(y)) = (
            list.iter().any(|(_, _, axis)| !axis),
            b.bodies.get(*i),
            b.bodies.get(*j),
        ) {
            owe(C1, &[x.id, y.id]);
        }
    }
    for r in &b.relations {
        if ix.has_cells(r.subject) {
            owe(C2, &[r.subject, r.object]);
        }
    }
    for c in &b.claims {
        owe(G5, &[c.claimant, c.target]);
        if c.face.is_some() {
            owe(H1, &[c.claimant, c.target]);
        }
    }
    for c in &b.clearances {
        owe(L1, &[c.owner]);
    }
    for r in &b.roofs {
        let Some(main) = r.members.first() else {
            continue;
        };
        owe(F1, &[*main]);
        // The row's flag cannot waive what the fact of a member asks for.
        if r.enclosed
            || r.members
                .iter()
                .any(|m| ix.has_fact(*m, "enclosed", "true"))
        {
            owe(F2, &[*main]);
        }
        for (_, _, under) in r.edges.iter().flat_map(|e| &e.over) {
            owe(F3, &[*under, *main]);
        }
    }
    for row in &b.instances {
        let class = ix.class_spec(row.inst).map_or(&[][..], |c| &c.expects);
        let kind = ix.kind(row.inst).map_or(&[][..], |k| &k.expects);
        for e in class.iter().chain(kind) {
            if !e.when.iter().all(|(k, v)| ix.has_fact(row.inst, k, v)) {
                continue;
            }
            match e.class {
                // Filed by claim. A hosted block without a claim that names a face owes one all the same.
                H1 => {
                    let hosted = |c: &ClaimRow| c.claimant == row.inst && c.face.is_some();
                    if !b.claims.iter().any(hosted) {
                        owe(H1, &[row.inst]);
                    }
                }
                // Filed by roof row, under its first member.
                F1 | F2 | F3 => {
                    if !b.roofs.iter().any(|r| r.members.contains(&row.inst)) {
                        owe(e.class, &[row.inst]);
                    }
                }
                // Filed by body.
                S1 => {
                    if !ix.has_cells(row.inst) && !may_be_empty(ix, row.inst) {
                        owe(S1, &[row.inst]);
                    }
                }
                R1 => {
                    if &*row.facts.rules != "none" {
                        owe(R1, &[row.inst]);
                    }
                }
                other => owe(other, &[row.inst]),
            }
        }
        // "Fact `motion` is not `none`" (12.3): a door that states none is taken to swing.
        if ix.class(row.inst) == "door" && ix.fact(row.inst, "motion") != Some("none") {
            owe(L1, &[row.inst]);
            if &*row.facts.rules != "none" {
                owe(R1, &[row.inst]);
            }
        }
    }
    if !b.issued.is_empty() {
        owe(D1, &[]);
    }
    out
}

/// The bundle's word, which validation has held to the built-in table and to the row of a defined kind's class.
fn may_be_empty(ix: &Index, inst: InstId) -> bool {
    ix.kind(inst).is_some_and(|k| k.may_be_empty)
}

type Row = (ObligationClass, Vec<InstId>, Verdict, String);

fn row(class: ObligationClass, subjects: &[InstId], result: Result<String, Fail>) -> Row {
    let (verdict, message) = match result {
        Ok(m) => (Verdict::Proven, m),
        Err(Fail::Refuted(m)) => (Verdict::Refuted, m),
        Err(Fail::Undecided(m)) => (Verdict::Undecided, m),
    };
    (class, subjects.to_vec(), verdict, message)
}

/// Decides a list of cell pairs from the certificates and witnesses offered. A verified witness refutes; every pair must
/// otherwise have a certificate, and every certificate stated for a pair must hold.
pub fn separated(ix: &Index, pool: &Pool, owed: &[Owed]) -> Result<String, Fail> {
    let describe = |a: CellAddr, b: CellAddr| {
        let name = |c| {
            ix.row(c).map_or(String::new(), |r| {
                format!("{} ({} {}, {c:?})", ix.name(r.inst), r.role, r.index)
            })
        };
        format!("{} and {}", name(a), name(b))
    };
    let mut rejected = None;
    for ball in &pool.balls {
        let pair = (ball.a.min(ball.b), ball.a.max(ball.b));
        if !owed.iter().any(|(a, b, _)| (*a, *b) == pair) {
            continue;
        }
        if let (Some(a), Some(b)) = (ix.row(ball.a), ix.row(ball.b)) {
            match check_ball(ball.centre, ball.radius, a, b) {
                Ok(()) => {
                    let V3 { x, y, z } = ball.centre;
                    return Err(Fail::Refuted(format!(
                        "{} interpenetrate: witness ({x:.4}, {y:.4}, {z:.4}) r {}",
                        describe(ball.a, ball.b),
                        mm(ball.radius)
                    )));
                }
                Err(why) => {
                    rejected.get_or_insert(format!(
                        "witness rejected for {}: {why}",
                        describe(ball.a, ball.b)
                    ));
                }
            }
        }
    }
    let mut missing = None;
    let mut certified = 0usize;
    for (a, b, axis) in owed {
        let (Some(p), Some(q)) = (ix.cell(*a), ix.cell(*b)) else {
            return Err(Fail::Undecided(format!("{a:?} or {b:?} does not exist")));
        };
        match pool.planes.get(&(*a, *b)).map(Vec::as_slice) {
            Some(planes @ [_, ..]) => {
                for plane in planes {
                    if let Err(why) = check_separation(plane, p, q) {
                        rejected.get_or_insert(format!(
                            "certificate rejected for {}: {why}",
                            describe(*a, *b)
                        ));
                    }
                }
                certified += 1;
            }
            _ if *axis => {}
            _ => {
                missing.get_or_insert((*a, *b));
            }
        }
    }
    if let Some(why) = rejected {
        return Err(Fail::Undecided(why));
    }
    if let Some((a, b)) = missing {
        let depth = match (ix.row(a), ix.cell(a), ix.row(b), ix.cell(b)) {
            (Some(p), Some(pg), Some(q), Some(qg)) => least_overlap((p, pg), (q, qg)).0,
            _ => f64::NAN,
        };
        return Err(Fail::Undecided(format!(
            "no certificate for {}: measured overlap {}",
            describe(a, b),
            mm(depth)
        )));
    }
    Ok(format!("{certified} pairs separated by a certified plane"))
}

/// The least plan translation, over the horizontal face normals of the cells, that takes `moved` clear of `fixed`.
pub fn least_move<'a>(
    cells: impl Iterator<Item = &'a CellRow>,
    fixed: &[V3],
    moved: &[V3],
) -> Option<(f64, V3)> {
    let mut axes: Vec<V3> = Vec::new();
    for p in cells.flat_map(|c| &c.planes) {
        for n in [p.n, -p.n] {
            if n.z.abs() < 1.0e-9 && !axes.iter().any(|m| (*m - n).length() < 1.0e-6) {
                axes.push(n);
            }
        }
    }
    axes.iter()
        .map(|n| (reach(*n, fixed) - floor_of(*n, moved), *n))
        .min_by(|p, q| p.0.total_cmp(&q.0))
}

/// The smallest plan translation of the later body that clears the earlier, over the horizontal face normals of both
/// (12.4), as a hint in words.
fn hint(ix: &Index, i: usize, j: usize) -> Option<String> {
    let id = |k: usize| ix.bundle.bodies.get(k).map(|b| b.id);
    let (a, b) = (id(i)?, id(j)?);
    let (early, late) = if ix.order(a) <= ix.order(b) {
        (i, j)
    } else {
        (j, i)
    };
    let points = |k: usize| -> Option<Vec<V3>> {
        let cells = &ix.bodies.get(k)?.cells;
        Some(cells.iter().flat_map(|c| c.pts.iter().copied()).collect())
    };
    let (fixed, moved) = (points(early)?, points(late)?);
    let cells = |k: usize| ix.bundle.bodies.get(k).map(|b| &b.cells);
    let axes = cells(early)?.iter().chain(cells(late)?);
    let (distance, n) = least_move(axes, &fixed, &moved)?;
    Some(format!(
        "hint: declare `through`, `cut_by` or `fuse`, or move {} by {} toward ({:.3}, {:.3})",
        ix.name(id(late)?),
        mm(distance),
        n.x,
        n.y
    ))
}

/// G1 for a body: its shell, final and dropped cells, and every cell a claim took out of it.
fn valid_cells(ix: &Index, body: usize) -> Result<String, Fail> {
    let Some(b) = ix.bundle.bodies.get(body) else {
        return Err(Fail::Undecided("no such body".into()));
    };
    let bad = |at: CellAddr, why: String| Fail::Refuted(format!("{at:?}: {why}"));
    for (k, c) in b.shell.iter().enumerate() {
        let at = CellAddr::Shell(body as u32, k as u32);
        check_cell(c, false).map_err(|why| bad(at, why))?;
    }
    let children = tiling::children(ix, body);
    for (at, _) in &children {
        if let Some(c) = ix.row(*at) {
            check_cell(c, matches!(at, CellAddr::Body(..))).map_err(|why| bad(*at, why))?;
        }
    }
    Ok(format!("{} cells", b.shell.len() + children.len()))
}

fn body_obligations(ix: &Index, meet: &Meetings, out: &mut Vec<Row>) {
    use ObligationClass::*;
    let none = Vec::new();
    for (i, body) in ix.bundle.bodies.iter().enumerate() {
        let id = [body.id];
        let g1 = valid_cells(ix, i);
        // Areas, volumes and boundaries are those of valid cells; without G1 they mean nothing.
        let sound = g1.is_ok();
        let rests = |r: &dyn Fn() -> Result<String, Fail>| {
            if sound {
                r()
            } else {
                Err(Fail::Undecided(
                    "rests on G1 of this body, which fails".into(),
                ))
            }
        };
        out.push(row(G1, &id, g1));
        let owed = meet.within.get(&i).unwrap_or(&none);
        out.push(row(G2, &id, separated(ix, &ix.pool(G2, &id), owed)));
        let closed = skin::closed(body).map(|()| format!("{} pieces", body.skin.len()));
        out.push(row(G3, &id, closed.map_err(Fail::Refuted)));
        let boundary = || {
            let geometry = ix.bodies.get(i).map_or(&[][..], |g| &g.cells);
            skin::is_boundary(body, geometry)
                .map(|()| "the skin is the boundary".into())
                .map_err(Fail::Refuted)
        };
        out.push(row(G4, &id, rests(&boundary)));
        let tiled = || {
            let children = tiling::children(ix, i);
            tiling::balanced(ix, i, &children).map_err(Fail::Refuted)?;
            separated(ix, &ix.pool(G5, &id), &tiling::sibling_pairs(ix, &children))?;
            Ok(format!(
                "{} shell cells tiled by {} pieces",
                body.shell.len(),
                children.len()
            ))
        };
        out.push(row(G5, &id, rests(&tiled)));
    }
}

fn claim_obligations(ix: &Index, out: &mut Vec<Row>) {
    for (i, claim) in ix.bundle.claims.iter().enumerate() {
        let result = tiling::claim_is_local(ix, i, claim)
            .and_then(|m| tiling::guest_fills(ix, claim).map(|()| m));
        out.push(row(
            ObligationClass::G5,
            &[claim.claimant, claim.target],
            result,
        ));
    }
}

fn collisions(ix: &Index, meet: &Meetings, out: &mut Vec<Row>) {
    let bodies = &ix.bundle.bodies;
    let mut met = 0usize;
    for ((i, j), owed) in &meet.between {
        let (Some(a), Some(b)) = (bodies.get(*i), bodies.get(*j)) else {
            continue;
        };
        met += 1;
        let ids = [a.id, b.id];
        let mut result = separated(ix, &ix.pool(ObligationClass::C1, &ids), owed);
        if let Err(Fail::Refuted(why)) = &mut result {
            if let Some(h) = hint(ix, *i, *j) {
                why.push_str("; ");
                why.push_str(&h);
            }
        }
        out.push(row(ObligationClass::C1, &ids, result));
    }
    let apart = bodies.len() * bodies.len().saturating_sub(1) / 2 - met;
    if apart > 0 {
        let message = format!("{apart} other pairs of bodies: no two boxes meet");
        out.push(row(ObligationClass::C1, &[], Ok(message)));
    }
}

/// One result for several statements filed under one obligation: a refutation first, then what is undecided.
fn all(results: impl Iterator<Item = Result<String, Fail>>) -> Result<String, Fail> {
    let (mut held, mut undecided) = (Vec::new(), None);
    for r in results {
        match r {
            Ok(m) => held.push(m),
            Err(Fail::Refuted(why)) => return Err(Fail::Refuted(why)),
            Err(Fail::Undecided(why)) => {
                undecided.get_or_insert(why);
            }
        }
    }
    match undecided {
        Some(why) => Err(Fail::Undecided(why)),
        None if held.is_empty() => Err(Fail::Refuted("the bundle states nothing to prove".into())),
        None => Ok(held.join("; ")),
    }
}

/// The obligations that are about a building and not about its bodies alone.
fn building(
    ix: &Index,
    meet: &Meetings,
    expected: &BTreeSet<(ObligationClass, Vec<InstId>)>,
    out: &mut Vec<Row>,
) {
    use ObligationClass::*;
    let table = Table::new(ix);
    let none: &[Owed] = &[];
    let supported = support::supported(ix, meet, &table);
    for (i, result) in supported {
        if let Some(b) = ix.bundle.bodies.get(i) {
            out.push(row(S1, &[b.id], result));
        }
    }
    let has_body = |inst: InstId| ix.bundle.bodies.iter().any(|b| b.id == inst);
    for (class, subjects) in expected {
        let result = match (class, subjects.as_slice()) {
            (C2, [a, b]) => {
                let of = |r: &&RelationRow| {
                    let pair = (r.subject, r.object);
                    (pair == (*a, *b) || pair == (*b, *a)) && ix.has_cells(r.subject)
                };
                let rows = ix.bundle.relations.iter().filter(of);
                all(rows.map(|r| relation_is_real(ix, &table, r)))
            }
            (H1, [a, b]) => {
                let claims = ix.bundle.claims.iter().enumerate().filter(|(_, c)| {
                    let pair = (c.claimant, c.target);
                    pair == (*a, *b) || pair == (*b, *a)
                });
                all(claims.filter_map(|(i, c)| {
                    let face = c.face.as_ref()?;
                    Some(hosting::hosted(ix, i, c, face))
                }))
            }
            (H1, [guest]) => Err(Fail::Refuted(format!(
                "{} is hosted in nothing: no claim of its own names a face",
                ix.name(*guest)
            ))),
            (L1, [owner]) => zones::are_free(ix, *owner, |z| {
                meet.zones.get(&z).map_or(none, Vec::as_slice)
            }),
            (R1, [subject]) => rules::hold(ix, *subject),
            (F1, [main]) => roofs::cover(ix, *main),
            (F2, [main]) => roofs::closed(ix, &table, *main),
            (F3, [a, b]) => {
                let lists = |under: InstId, main: InstId| {
                    ix.bundle.roofs.iter().any(|r| {
                        let mut over = r.edges.iter().flat_map(|e| &e.over);
                        r.members.first() == Some(&main) && over.any(|(_, _, m)| *m == under)
                    })
                };
                // The subjects are sorted: either may be the roof.
                all([(*a, *b), (*b, *a)]
                    .into_iter()
                    .filter(|(under, main)| lists(*under, *main))
                    .map(|(under, main)| roofs::bears(ix, &table, under, main)))
            }
            (D1, _) => drawings::agree(ix),
            // Filed by body, and decided above.
            (S1, [body]) if has_body(*body) => continue,
            (class, _) if is_geometry(*class) => continue,
            (class, _) => Err(Fail::Refuted(format!(
                "there is nothing of it to decide {class:?} on"
            ))),
        };
        out.push(row(*class, subjects, result));
    }
}

/// E1: one row per instance, and one per expected obligation the bundle does not carry.
fn nothing_skipped(
    ix: &Index,
    scope: Scope,
    expected: &BTreeSet<(ObligationClass, Vec<InstId>)>,
    out: &mut Vec<Row>,
) {
    for r in &ix.bundle.instances {
        let cells = ix.has_cells(r.inst);
        let physical = ix.kind(r.inst).is_some_and(|k| k.physical);
        let refuse = |why: &str| Err(Fail::Refuted(format!("{} {why}", ix.name(r.inst))));
        let result = if r.state == InstState::Blocked {
            refuse("is blocked: it was not evaluated")
        } else if ix.class(r.inst) == "symbol" && cells {
            refuse("is a symbol and has cells")
        } else if !physical && ix.has_own_cells(r.inst) {
            refuse("is of a kind that is not physical and has cells")
        } else if physical && !cells && !may_be_empty(ix, r.inst) {
            refuse("has no cells")
        } else if r.state == InstState::Empty && cells {
            refuse("is stated empty and has cells")
        } else if physical && r.state == InstState::Evaluated && !cells {
            refuse("is stated evaluated and has no cells")
        } else {
            Ok("evaluated".into())
        };
        out.push(row(ObligationClass::E1, &[r.inst], result));
    }
    for (class, subjects) in expected {
        if scope.covers(*class) && !ix.is_filed(*class, subjects) {
            let names: Vec<String> = subjects.iter().map(|s| ix.name(*s)).collect();
            let why = format!("missing obligation: {class:?} of {}", names.join(" and "));
            out.push(row(ObligationClass::E1, subjects, Err(Fail::Refuted(why))));
        }
    }
}

/// Every place where a guarantee was narrowed (12.2). The checker's own rows first: automatic claims and automatic caps,
/// fused overlaps, dropped slivers, opt-outs; then the evaluator's, marked `reported`.
fn narrowings(ix: &Index) -> Vec<NarrowRow> {
    let b = ix.bundle;
    let own = |what: &str, subject: InstId, object: Option<InstId>, volume: f64| NarrowRow {
        what: what.into(),
        subject,
        object,
        volume,
        reported: false,
    };
    let mut out = Vec::new();
    for c in &b.claims {
        if c.auto || c.role == VoidRole::Fuse {
            let what = format!("{:?}", c.role).to_lowercase();
            let volume = c.removed.iter().map(volume).sum();
            out.push(own(&what, c.claimant, Some(c.target), volume));
        }
    }
    for r in &b.relations {
        if r.auto && r.kind == RelationKind::Under {
            out.push(own("under", r.subject, Some(r.object), 0.0));
        }
    }
    for body in &b.bodies {
        if !body.dropped.is_empty() {
            out.push(own(
                "sliver",
                body.id,
                None,
                body.dropped.iter().map(volume).sum(),
            ));
        }
    }
    for r in &b.instances {
        // A block under `rules: none` hands it to its children: only the outermost is an opt-out.
        let above = r.parent.and_then(|p| ix.inst(p));
        if &*r.facts.rules == "none" && !above.is_some_and(|p| &*p.facts.rules == "none") {
            out.push(own("rules: none", r.inst, None, 0.0));
        }
        for (k, v) in &r.facts.facts {
            let opt_out = match &**k {
                "enclosed" => &**v == "false",
                "railing" | "well_guard" | "motion" => &**v == "none",
                "automatic" => &**v != "all",
                _ => false,
            };
            if opt_out {
                out.push(own(&format!("{k}: {v}"), r.inst, None, 0.0));
            }
        }
    }
    for r in b.roofs.iter().filter(|r| !r.enclosed) {
        if let Some(main) = r.members.first() {
            if !ix.has_fact(*main, "enclosed", "false") {
                out.push(own("enclosed: false", *main, None, 0.0));
            }
        }
    }
    out.extend(b.narrowed.iter().map(|n| NarrowRow {
        reported: true,
        ..n.clone()
    }));
    out
}

pub fn decide(bundle: &ProofBundle, scope: Scope) -> Report {
    let defects = validate(bundle);
    if !defects.is_empty() {
        let mut verdicts: Vec<Row> = defects
            .into_iter()
            .map(|d| {
                row(
                    ObligationClass::E1,
                    &[],
                    Err(Fail::Refuted(format!("malformed bundle: {d}"))),
                )
            })
            .collect();
        for class in EVERY_CLASS {
            let why = "the bundle is malformed: nothing in it is decided";
            verdicts.push(row(class, &[], Err(Fail::Undecided(why.into()))));
        }
        return Report {
            verdicts,
            attested: 0,
            narrowed: Vec::new(),
            accepted: false,
        };
    }
    let ix = Index::new(bundle);
    let meet = meetings(&ix);
    let expected = expected(&ix, &meet);
    let mut verdicts = Vec::new();
    body_obligations(&ix, &meet, &mut verdicts);
    claim_obligations(&ix, &mut verdicts);
    collisions(&ix, &meet, &mut verdicts);
    nothing_skipped(&ix, scope, &expected, &mut verdicts);
    for a in bundle.attested.iter().filter(|a| !a.holds) {
        let why = format!("{} does not hold: {}", a.rule, a.message);
        verdicts.push(row(
            ObligationClass::R1,
            &[a.subject],
            Err(Fail::Refuted(why)),
        ));
    }
    if scope == Scope::Full {
        building(&ix, &meet, &expected, &mut verdicts);
    }
    Report {
        accepted: verdicts.iter().all(|(_, _, v, _)| *v == Verdict::Proven),
        verdicts,
        attested: u32::try_from(bundle.attested.iter().filter(|a| a.holds).count())
            .unwrap_or(u32::MAX),
        narrowed: narrowings(&ix),
    }
}
