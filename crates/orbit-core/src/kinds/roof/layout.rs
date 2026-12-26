//! Work package: Roof. Implements the roof solver: `RoofLayout` of an assembly or a dormer (2.7, 6.3, 6.4).
//!
//! [`assemble`] is the solver on plain values: the member roofs as outlines and parameters in, the layout and its notes
//! out. What reads those values from the model (`Cx`) is the `roof` kind's and is not here yet.

use std::sync::Arc;

use super::align::{aligned, out_of_line, OutOfLine};
use super::assembly::{
    combine, join_straight, outline, overlap, seams, tiles, trimmed_top, trimmed_under, Seam,
    Shells, Trim,
};
use super::cells::outside;
use super::part::{Remedy, RoofError, Slope, Surfaces};
use super::pieces::{roof_parts, PieceRole};
use super::plan2::{ring_pairs, signed_area, split_range, union, Line};
use super::profile::{Face, Profile};
use super::shapes::{edge_name, OutlineEdge, RoofSpec};
use super::text::{say, say_to, spot, METRIC};
use crate::diag::{codes, Diag, Severity};
use crate::ids::InstId;
use crate::kinds::{Catalog, EdgeKind, RoofEdge, RoofFace, RoofLayout, RoofPart};
use crate::num::{Frame, MIN_FEATURE, TOL, T_IN, T_ON, V2, WORLD_MAX};
use crate::units::UnitPolicy;
use crate::value::Path2;

/// Puts the roof solver in `cat.solvers.roofs`, in place of the stub (15.2). Nothing yet: a solver is handed a `Cx`, and
/// what turns one into `RoofMember`s waits for the parameters of the `roof` kind.
pub fn register(cat: &mut Catalog) {}

/// One roof of an assembly: a `roof` block, resolved to values.
#[derive(Clone, Debug, PartialEq)]
pub struct RoofMember {
    pub roof: InstId,
    /// what messages call it
    pub name: String,
    /// the wall line in the roof's own frame. The edge that closes an open path along the host's wall is `open` when the
    /// roof `joins` its host and `abut` when it does not (6.3).
    pub outline: Vec<OutlineEdge>,
    pub spec: RoofSpec,
    /// the own frame in the world: it moves plan positions only, elevations are absolute
    pub frame: Frame,
    /// the roof it `joins`
    pub joins: Option<InstId>,
    /// what stands under the outline's edges, or beside the `abut` ones
    pub beneath: Vec<Beneath>,
}

/// A wall, glazing run or mass along a stretch of an outline edge, measured from the start of the edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beneath {
    pub edge: usize,
    pub from: f64,
    pub to: f64,
    pub member: InstId,
    /// its resolved top, which on an `abut` edge has to reach the roof's
    pub top: f64,
}

impl RoofMember {
    pub fn new(
        roof: InstId,
        name: impl Into<String>,
        outline: Vec<OutlineEdge>,
        spec: RoofSpec,
    ) -> RoofMember {
        RoofMember {
            roof,
            name: name.into(),
            outline,
            spec,
            frame: Frame::WORLD,
            joins: None,
            beneath: Vec::new(),
        }
    }
}

/// The edges of a normalised closed path as a roof outline, all with one plate. A roof has no hole: a courtyard is
/// refused, since the parts of 6.3 know one contour.
pub fn outline_edges(path: &Path2, plate: f64) -> Result<Vec<OutlineEdge>, RoofError> {
    if !path.closed {
        return Err(RoofError::new(
            codes::E_ROOF_OPEN,
            "the outline of the roof is not closed",
        ));
    }
    if !path.holes.is_empty() {
        return Err(RoofError::new(
            codes::E_ROOF_COMPLEX,
            "the outline goes round a courtyard, and a roof is divided into parts by itself only over an outline without holes",
        )
        .offering([Remedy::ExplicitParts]));
    }
    Ok(path
        .pts
        .iter()
        .enumerate()
        .map(|(i, p)| OutlineEdge::new(path.labels.get(i).cloned().flatten(), *p, plate))
        .collect())
}

/// Something worth saying about a roof that was built.
#[derive(Clone, Debug, PartialEq)]
pub struct RoofNote {
    /// one of `diag::codes`
    pub code: &'static str,
    pub message: String,
    pub at: (V2, V2),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Assembled {
    pub layout: RoofLayout,
    pub notes: Vec<RoofNote>,
}

impl RoofNote {
    pub fn diag(&self, subject: InstId) -> Diag {
        diag(self.code, subject, self.message.clone(), Vec::new())
    }
}

impl RoofError {
    /// The diagnostic of the roof instance. The remedies are notes; a `Fix` needs the ops of the records they change.
    pub fn diag(&self, subject: InstId) -> Diag {
        let notes = self.remedies.iter().map(|r| (None, r.text(&self.units)));
        diag(self.code, subject, self.message.clone(), notes.collect())
    }
}

fn diag(
    code: &'static str,
    subject: InstId,
    message: String,
    notes: Vec<(Option<crate::ids::Loc>, String)>,
) -> Diag {
    Diag {
        code,
        severity: match code.as_bytes().first() {
            Some(b'N') => Severity::Note,
            Some(b'W') => Severity::Warning,
            _ => Severity::Error,
        },
        subject: Some(subject),
        at: None,
        message,
        notes,
        fixes: Vec::new(),
    }
}

impl Remedy {
    /// What to do, as a note of a diagnostic.
    pub fn text(&self, units: &UnitPolicy) -> String {
        let what = match self {
            Remedy::Hip => "use `shape: hip`",
            Remedy::RidgeDir(d) => return format!("turn the ridge to ({:.3}, {:.3})", d.x, d.y),
            Remedy::ExplicitParts => "write one `roof` for each part, each with its own outline",
            Remedy::DropJoins => "drop `joins`, so that the roof stops against the host's wall",
            Remedy::MainPart => "make it the main part, and let the other roof join it",
            Remedy::Dormer => "make it a `dormer`",
            Remedy::RaisePlate(z) => return format!("raise its eaves to {}", say(*z, units)),
            Remedy::LowerPlate => "lower the part",
            Remedy::LowerPitch => "lower its pitch",
        };
        what.into()
    }
}

// ---- The solver ----

/// The layout of the assembly made of these roofs: the main roof first, then the joined ones in document order. A roof
/// may join any other of them, so they are built hosts first; the order of the parts stays the document's.
///
/// Walls of one roof that are out of line by less than the kernel can tell are one wall to it ([`aligned`]), so the outline
/// of the layout may differ from the one given by a few hundredths of a millimetre. Those that are out of line by more, but
/// by less than a solid can show, are told of in a note of `W-NEAR-ALIGNED`.
pub fn assemble(members: &[RoofMember]) -> Result<Assembled, RoofError> {
    let in_line: Vec<RoofMember> = members
        .iter()
        .map(|m| RoofMember {
            outline: aligned(&m.outline),
            ..m.clone()
        })
        .collect();
    let mut done = assembled(&in_line)?;
    let hairs = members
        .iter()
        .flat_map(|m| out_of_line(&m.outline).into_iter().map(move |g| (m, g)))
        .map(|(m, g)| near_aligned(m, &g));
    done.notes.extend(hairs);
    Ok(done)
}

/// W-NEAR-ALIGNED of 5.3, for the walls of a roof.
fn near_aligned(m: &RoofMember, g: &OutOfLine) -> RoofNote {
    let names: Vec<String> = g.edges.iter().map(|i| edge_name(&m.outline, *i)).collect();
    let (last, first) = names.split_last().map_or(("", &[][..]), |(l, f)| (l, f));
    let to = |i: usize| {
        let e = m.outline.get(i).or(m.outline.first());
        e.map_or(V2::ZERO, |e| m.frame.point(e.at.with_z(0.0)).xy())
    };
    let moved = g.edges.get(1).copied().unwrap_or(0);
    RoofNote {
        code: codes::W_NEAR_ALIGNED,
        message: format!(
            "{} and {last} of `{}` are out of one line by {}, less than a solid can show; draw them in line",
            first.join(", "),
            m.name,
            say_to(g.off, 6, &m.spec.units)
        ),
        at: (to(moved), to(moved + 1)),
    }
}

fn assembled(members: &[RoofMember]) -> Result<Assembled, RoofError> {
    let mut built: Vec<Option<Vec<RoofPart>>> = vec![None; members.len()];
    while let Some(i) = next_to_build(members, &built)? {
        let Some(m) = members.get(i) else { break };
        let host = m
            .joins
            .and_then(|h| members.iter().position(|o| o.roof == h));
        let done: Vec<&RoofPart> = built.iter().flatten().flatten().collect();
        let own = member_parts(m)?;
        let own = match host.and_then(|h| members.get(h).zip(built.get(h)?.as_ref())) {
            Some((h, parts)) => join(m, own, h, parts, &done)?,
            None => own,
        };
        if let Some(slot) = built.get_mut(i) {
            *slot = Some(own);
        }
    }
    let owner: Vec<usize> = built
        .iter()
        .enumerate()
        .flat_map(|(i, b)| b.iter().flatten().map(move |_| i))
        .collect();
    let parts = combine(built.into_iter().flatten().flatten().collect());
    finish(members, &owner, parts)
}

/// The first roof in document order that is not built while what it joins is. None when all are.
fn next_to_build(
    members: &[RoofMember],
    built: &[Option<Vec<RoofPart>>],
) -> Result<Option<usize>, RoofError> {
    let is_built = |roof: InstId| {
        members
            .iter()
            .zip(built)
            .any(|(m, b)| m.roof == roof && b.is_some())
    };
    let mut waiting = members
        .iter()
        .zip(built)
        .enumerate()
        .filter(|(_, (_, b))| b.is_none());
    let Some((_, (first, _))) = waiting.clone().next() else {
        return Ok(None);
    };
    match waiting.find(|(_, (m, _))| m.joins.is_none_or(is_built)) {
        Some((i, _)) => Ok(Some(i)),
        None => Err(RoofError::new(
            codes::E_CYCLE,
            format!(
                "`{}` joins a roof that in the end joins it, or one outside its assembly",
                first.name
            ),
        )),
    }
}

/// The parts of one roof in the world, its wings extended into its main part (6.3), before it meets any other roof.
fn member_parts(m: &RoofMember) -> Result<Vec<RoofPart>, RoofError> {
    let pieces = roof_parts(m.roof, &m.outline, &m.spec)?;
    let mut parts: Vec<RoofPart> = pieces.iter().map(|p| p.part.placed(&m.frame)).collect();
    if let Some(main) = parts.first().cloned() {
        let host = std::slice::from_ref(&main);
        let names = Names {
            part: &format!("a wing of `{}`", m.name),
            host: &format!("the main part of `{}`", m.name),
            units: &m.spec.units,
        };
        for (part, piece) in parts.iter_mut().zip(&pieces) {
            if !matches!(piece.role, PieceRole::Wing { .. }) {
                continue;
            }
            let Some(closing) = closing_edge(part, host) else {
                continue;
            };
            same_plate(part, closing, host, &names)?;
            *part = extend(part, closing, &[&main], &names)?.part;
        }
    }
    for b in &m.beneath {
        put_beneath(m, b, &mut parts);
    }
    Ok(parts)
}

/// Writes what stands beneath an outline edge on every part edge along that stretch.
fn put_beneath(m: &RoofMember, b: &Beneath, parts: &mut [RoofPart]) {
    let to = |q: V2| m.frame.point(q.with_z(0.0)).xy();
    let start = m.outline.get(b.edge).map(|e| to(e.at));
    let end = m
        .outline
        .get(b.edge + 1)
        .or(m.outline.first())
        .map(|e| to(e.at));
    let Some((start, along)) = start
        .zip(end)
        .and_then(|(s, e)| Some((s, (e - s).normalized()?)))
    else {
        return;
    };
    let (from, until) = (start + along * b.from, start + along * b.to);
    for e in parts.iter_mut().flat_map(|p| &mut p.edges) {
        let Some(line) = Line::through(e.a, e.b) else {
            continue;
        };
        if line.dist(from).abs() > T_IN || line.dist(until).abs() > T_IN {
            continue;
        }
        let (p, q) = (line.along(from), line.along(until));
        let (p, q) = (p.min(q).max(0.0), p.max(q).min((e.b - e.a).length()));
        if q - p > T_IN {
            e.over.push((p, q, b.member));
            e.over
                .sort_by(|x, y| x.0.total_cmp(&y.0).then(x.2.cmp(&y.2)));
        }
    }
}

// ---- Joined parts (6.4) ----

pub(super) struct Names<'a> {
    pub part: &'a str,
    pub host: &'a str,
    pub units: &'a UnitPolicy,
}

/// A joined roof's parts, extended into the assembly built so far unless they overlap their host already.
fn join(
    m: &RoofMember,
    mut parts: Vec<RoofPart>,
    host_member: &RoofMember,
    host: &[RoofPart],
    built: &[&RoofPart],
) -> Result<Vec<RoofPart>, RoofError> {
    if parts.iter().any(|p| host.iter().any(|h| overlap(p, h))) {
        return Ok(parts);
    }
    let names = Names {
        part: &format!("`{}`", m.name),
        host: &format!("`{}`", host_member.name),
        units: &m.spec.units,
    };
    let mut joined = false;
    for p in &mut parts {
        let Some(closing) = closing_edge(p, host) else {
            continue;
        };
        same_plate(p, closing, host, &names)?;
        *p = extend(p, closing, built, &names)?.part;
        joined = true;
    }
    if joined {
        return Ok(parts);
    }
    Err(RoofError::new(
        codes::E_ROOF_JOIN_PLATE,
        format!(
            "{} does not leave {} across one of its eaves, so there is no slope for it to die into",
            names.part, names.host
        ),
    )
    .offering([Remedy::DropJoins, Remedy::MainPart]))
}

/// The edge of a part that lies along a side of its host and bears no plane: the one it is extended across.
fn closing_edge(part: &RoofPart, host: &[RoofPart]) -> Option<usize> {
    let length = |i: &usize| {
        part.edges.get(*i).map_or(0.0, |e| {
            shared(e, host).iter().map(|(_, f, t)| t - f).sum::<f64>()
        })
    };
    let candidates = (0..part.edges.len()).filter(|i| {
        part.edges
            .get(*i)
            .is_some_and(|e| !e.bears_plane() && e.kind != EdgeKind::Abut)
    });
    // The longest contact; of equals the first.
    candidates.fold(None, |best, i| {
        let len = length(&i);
        let better = len > MIN_FEATURE && best.as_ref().is_none_or(|b| len > length(b) + T_IN);
        if better {
            Some(i)
        } else {
            best
        }
    })
}

/// The edges of the host that lie against an edge, looking the other way, each with the stretch of the edge it covers.
fn shared<'h>(e: &RoofEdge, host: &'h [RoofPart]) -> Vec<(&'h RoofEdge, f64, f64)> {
    let Some(line) = Line::through(e.a, e.b) else {
        return Vec::new();
    };
    let length = (e.b - e.a).length();
    host.iter()
        .flat_map(|h| &h.edges)
        .filter(|h| line.dist(h.a).abs() <= T_IN && line.dist(h.b).abs() <= T_IN)
        .map(|h| (h, line.along(h.b).max(0.0), line.along(h.a).min(length)))
        .filter(|(_, f, t)| t - f > T_IN)
        .collect()
}

/// The one case that joins without cheek walls: across an eave of the host, with the plate of that eave.
fn same_plate(
    part: &RoofPart,
    closing: usize,
    host: &[RoofPart],
    names: &Names,
) -> Result<(), RoofError> {
    let Some(edge) = part.edges.get(closing) else {
        return Ok(());
    };
    let eaves: Vec<(&RoofEdge, f64, f64)> = shared(edge, host)
        .into_iter()
        .filter(|(h, ..)| h.bears_plane())
        .collect();
    let across = union(eaves.iter().map(|(_, f, t)| (*f, *t)).collect());
    let whole = (0.0, (edge.b - edge.a).length());
    if split_range(whole, &across).iter().any(|s| !s.2) {
        return Err(RoofError::new(
            codes::E_ROOF_JOIN_PLATE,
            format!(
                "{} leaves {} where that has no eave for the whole width of the opening; a part joins its host across an eave",
                names.part, names.host
            ),
        )
        .offering([Remedy::DropJoins, Remedy::MainPart]));
    }
    let surfaces = part.surfaces();
    let own: Vec<f64> = {
        let eaves: Vec<f64> = part
            .edges
            .iter()
            .filter(|e| e.bears_plane())
            .map(|e| e.plate)
            .collect();
        if eaves.is_empty() {
            vec![surfaces.under(edge.a)]
        } else {
            eaves
        }
    };
    for (h, ..) in &eaves {
        let Some(p) = own.iter().find(|p| (**p - h.plate).abs() > TOL) else {
            continue;
        };
        let ridge = tiles(part)
            .iter()
            .flat_map(|t| surfaces.top_regions(t))
            .flat_map(|(_, r)| r)
            .map(|q| surfaces.top(q))
            .fold(f64::NEG_INFINITY, f64::max);
        let (what, remedies) = if *p > h.plate {
            (
                "make it a dormer or the main part",
                vec![Remedy::Dormer, Remedy::MainPart],
            )
        } else if ridge <= h.plate + TOL {
            (
                "without `joins` it stops against the wall under that eave",
                vec![Remedy::DropJoins],
            )
        } else {
            (
                "raise its walls, or lower its pitch until it stays below that eave and drop `joins`",
                vec![Remedy::RaisePlate(h.plate), Remedy::LowerPitch],
            )
        };
        return Err(RoofError::new(
            codes::E_ROOF_JOIN_PLATE,
            format!(
                "the eaves of {} are at {} and the eave of {} it leaves across is at {}; they have to be level: {what}",
                names.part, say(*p, names.units), names.host, say(h.plate, names.units)
            ),
        )
        .offering(remedies)
        .told_in(names.units));
    }
    Ok(())
}

/// A part extended into its host (6.4).
#[derive(Clone, Debug, PartialEq)]
pub struct Extended {
    pub part: RoofPart,
    /// how far beyond the closing edge its ridge lines meet the host's top and its underside
    pub top: f64,
    pub under: f64,
}

/// Extends `part` across its edge `closing` into the roof made of `host`, without asking whether their plates agree.
/// [`assemble`] asks first; this is the rule by itself.
pub fn extend_into(
    part: &RoofPart,
    closing: usize,
    host: &[RoofPart],
) -> Result<Extended, RoofError> {
    let names = Names {
        part: "the part",
        host: "its host",
        units: &METRIC,
    };
    extend(part, closing, &host.iter().collect::<Vec<_>>(), &names)
}

/// A line of the part that has to meet the host.
struct Ridge {
    start: V2,
    dir: V2,
    faces: &'static [Face],
}

fn extend(
    part: &RoofPart,
    closing: usize,
    host: &[&RoofPart],
    names: &Names,
) -> Result<Extended, RoofError> {
    let n = part.edges.len();
    let around = |i: usize| part.edges.get(i % n.max(1));
    let line_of = |e: &RoofEdge| Line::through(e.a, e.b);
    let sides = around(closing).zip(around(closing + n.saturating_sub(1)).zip(around(closing + 1)));
    let Some((c, (prev, next))) = sides.filter(|_| n >= 3) else {
        return Err(RoofError::new(
            codes::E_INTERNAL,
            "a roof part without sides",
        ));
    };
    let (Some(cl), Some(pl), Some(nl)) = (line_of(c), line_of(prev), line_of(next)) else {
        return Err(RoofError::new(
            codes::E_INTERNAL,
            "a roof part with an edge of no length",
        ));
    };
    let surfaces = part.surfaces();
    let ridges = ridges(part, &surfaces, (c, &cl), (prev, &pl), (next, &nl)).ok_or_else(|| {
        RoofError::new(
            codes::E_ROOF_NEVER_MEETS,
            format!("{} does not rise towards {}", names.part, names.host),
        )
        .offering([Remedy::ExplicitParts])
    })?;
    let host: Vec<RoofPart> = host.iter().map(|p| (*p).clone()).collect();
    let shells = Shells::new(&host);
    let (mut top, mut under) = (0.0f64, 0.0f64);
    let mut reach: Option<f64> = None;
    let dir = ridges.first().map_or(cl.right(), |r| r.dir);
    for r in &ridges {
        let line = Line {
            p: r.start,
            d: r.dir,
        };
        for face in r.faces {
            let d = walk(&line, *face, &surfaces, &shells).map_err(|w| w.error(names, *face))?;
            match face {
                Face::Top => top = top.max(d),
                Face::Under => under = under.max(d),
            }
            let at = dir.dot(line.p + line.d * d);
            reach = Some(reach.map_or(at, |m| m.max(at)));
        }
    }
    let done = |part| Extended { part, top, under };
    let Some(reach) = reach.filter(|_| top.max(under) > T_IN) else {
        return Ok(done(part.clone()));
    };
    let end = Line {
        p: dir * reach,
        d: dir.perp(),
    };
    // A closing edge that is not square to the ridge may already lie beyond the end at one of its corners.
    let far = |l: &Line, corner: V2, forward: f64| {
        l.meet(&end)
            .filter(|q| l.d.dot(*q - corner) * forward > T_IN)
            .unwrap_or(corner)
    };
    let (a, b) = (far(&pl, c.a, 1.0), far(&nl, c.b, -1.0));
    if cl.d.dot(b - a) <= MIN_FEATURE {
        return Err(RoofError::new(
            codes::E_ROOF_COMPLEX,
            format!(
                "the sides of {} run together before its ridge has met {}",
                names.part, names.host
            ),
        )
        .offering([Remedy::ExplicitParts]));
    }
    let mut edges = Vec::with_capacity(n + 2);
    for (i, e) in part.edges.iter().enumerate() {
        if i != closing {
            edges.push(e.clone());
            continue;
        }
        let open = |of: &RoofEdge, a: V2, b: V2| RoofEdge {
            kind: EdgeKind::Open,
            a,
            b,
            pitch: if of.bears_plane() { of.pitch } else { 0.0 },
            over: Vec::new(),
            ..of.clone()
        };
        let new = [
            open(prev, c.a, a),
            RoofEdge {
                label: None,
                upper: None,
                overhang: 0.0,
                ..open(c, a, b)
            },
            open(next, b, c.b),
        ];
        edges.extend(new.into_iter().filter(|e| (e.b - e.a).length() > T_IN));
    }
    Ok(done(RoofPart::from_edges(part.roof, edges, part.thickness)))
}

type Side<'a> = (&'a RoofEdge, &'a Line);

/// The lines that are walked into the host, all in one direction: the crease between the planes of the two sides that run
/// on into the host, on the top and on the underside. A part with no such crease (a shed, a flat roof) has the lines along
/// its two sides, in the direction of rise. None when that direction does not lead out of the part.
fn ridges(
    part: &RoofPart,
    surfaces: &Surfaces,
    (c, cl): Side,
    (prev, pl): Side,
    (next, nl): Side,
) -> Option<Vec<Ridge>> {
    const BOTH: &[Face] = &[Face::Top, Face::Under];
    let out = cl.right();
    let length = (c.b - c.a).length();
    let outward = |d: V2| (d.dot(out) > 0.1).then_some(d);
    let of_side = |l: &Line| -> Vec<Slope> {
        let on = |s: &&Slope| {
            s.edge.and_then(|i| part.edges.get(i)).is_some_and(|e| {
                l.dist(e.a).abs() <= T_ON && l.dist(e.b).abs() <= T_ON && l.d.dot(e.b - e.a) > 0.0
            })
        };
        surfaces.slopes.iter().filter(on).copied().collect()
    };
    if prev.bears_plane() && next.bears_plane() {
        // The hip over the far end of a short part hides the ridge at the closing edge, so only the sides are asked.
        let both = Surfaces {
            slopes: of_side(pl).into_iter().chain(of_side(nl)).collect(),
        };
        let fallback = (pl.d.perp() - nl.d.perp()).perp().normalized().map(|d| -d);
        let mut found = Vec::new();
        for face in [Face::Top, Face::Under] {
            let p = Profile::of(&both, face, 0, cl, (0.0, length));
            let (at, _) = p.highest()?;
            let gradient = |i: usize| both.slopes.get(i).map(Slope::gradient);
            let crease = p
                .runs
                .iter()
                .zip(p.runs.iter().skip(1))
                .find(|(r, _)| (r.to - at).abs() <= T_ON)
                .and_then(|(r, s)| {
                    (gradient(r.slope)? - gradient(s.slope)?)
                        .perp()
                        .normalized()
                });
            let d = crease.or(fallback)?;
            let d = if d.dot(out) < 0.0 { -d } else { d };
            found.push(Ridge {
                start: cl.p + cl.d * at,
                dir: outward(d)?,
                faces: match face {
                    Face::Top => &[Face::Top],
                    Face::Under => &[Face::Under],
                },
            });
        }
        return Some(found);
    }
    // A shed goes in its direction of rise, a level roof straight out, and a part with one eave beside the opening along that
    // eave.
    let up = surfaces.slopes.iter().map(Slope::gradient);
    let first = up.clone().find_map(V2::normalized);
    let rising = match first {
        None => out,
        Some(d)
            if up
                .clone()
                .all(|g| g.cross(d).abs() <= 1e-9 && g.dot(d) >= 0.0) =>
        {
            d
        }
        Some(_) if prev.bears_plane() => pl.d,
        Some(_) if next.bears_plane() => -nl.d,
        Some(_) => out,
    };
    let dir = outward(rising)?;
    let inset = (2.0 * T_IN).min(length / 4.0);
    Some(
        [inset, length - inset]
            .into_iter()
            .map(|at| Ridge {
                start: cl.p + cl.d * at,
                dir,
                faces: BOTH,
            })
            .collect(),
    )
}

/// Why a ridge line does not meet its host.
pub(super) struct Miss {
    /// the ridge at the far end of the walk, and the host's highest point on the way: distance and height
    ridge: f64,
    peak: Option<(f64, f64)>,
    /// the part rises along the line at least as steeply as the host does
    steeper: bool,
}

impl Miss {
    fn error(&self, names: &Names, face: Face) -> RoofError {
        let Some((_, peak)) = self.peak else {
            return RoofError::new(
                codes::E_ROOF_JOIN_PLATE,
                format!("{} does not lead into {}", names.part, names.host),
            )
            .offering([Remedy::DropJoins]);
        };
        if self.steeper {
            return RoofError::new(
                codes::E_ROOF_NEVER_MEETS,
                format!(
                    "{} rises at least as steeply as {}, so it never meets it",
                    names.part, names.host
                ),
            )
            .offering([Remedy::LowerPitch]);
        }
        let what = match face {
            Face::Top => ("ridge", "above"),
            Face::Under => ("underside at the ridge", "above the underside of"),
        };
        RoofError::new(
            codes::E_ROOF_JOIN_HIGHER,
            format!(
                "the {} of {} at {} is {} {} along this line, which reaches {}; make it the main part, narrow it or lower its pitch",
                what.0, names.part, say(self.ridge, names.units), what.1, names.host, say(peak, names.units)
            ),
        )
        .offering([Remedy::MainPart, Remedy::LowerPitch])
    }
}

/// Walks a line of the part into the host's footprint and returns the first distance at which one surface of the part is
/// no higher than the same surface of the host.
pub(super) fn walk(line: &Line, face: Face, part: &Surfaces, host: &Shells) -> Result<f64, Miss> {
    // The line may run along the side of a footprint, so the host is what lies on either side of it.
    let [left, right] = [T_IN, -T_IN].map(|by| {
        let [under, top] = host.beside(line, by, false);
        match face {
            Face::Under => under,
            Face::Top => top,
        }
    });
    let all = left.higher(&right);
    let mut ahead = Profile::default();
    let mut end = 0.0;
    for r in all.runs.iter().filter(|r| r.to > T_IN) {
        if r.from > end + 4.0 * T_IN {
            break;
        }
        end = r.to;
        ahead.runs.push(*r);
    }
    let mine = Profile::of(part, face, 0, line, (0.0, end.max(T_IN)));
    // The first run may start a rounding error after the walk does.
    if let Some(first) = ahead.runs.first_mut() {
        (first.z0, first.from) = (first.at(0.0), 0.0);
    }
    if let Some(d) = mine.first_not_above(&ahead) {
        return Ok(d);
    }
    let rates = mine.runs.last().zip(ahead.runs.first());
    Err(Miss {
        ridge: mine.runs.last().map_or(f64::NAN, |r| r.z1),
        peak: ahead.highest(),
        steeper: rates.is_some_and(|(m, h)| m.rate() > 1e-9 && m.rate() >= h.rate() - 1e-9),
    })
}

// ---- What is asked of the whole, and what it gives ----

fn finish(
    members: &[RoofMember],
    owner: &[usize],
    parts: Vec<RoofPart>,
) -> Result<Assembled, RoofError> {
    let name = |k: usize| {
        owner
            .get(k)
            .and_then(|i| members.get(*i))
            .map_or("", |m| m.name.as_str())
    };
    // An assembly speaks as its main roof does; all are of one document.
    let units = members.first().map_or(&METRIC, |m| &m.spec.units);
    in_world(&parts)?;
    check_abutments(members, &parts)?;
    let seams = seams(&parts);
    if let Some(e) = cliff_error(&seams.cliffs, name, units) {
        return Err(e);
    }
    let mut notes: Vec<RoofNote> = seams
        .steps
        .iter()
        .map(|s| RoofNote {
            code: codes::N_ROOF_STEP,
            message: format!(
                "the top of `{}` steps down {} to that of `{}` {}; the shells still overlap there",
                name(s.upper),
                say(s.gap, units),
                name(s.lower),
                stretch(s.a, s.b, units)
            ),
            at: (s.a, s.b),
        })
        .collect();
    let loops = outline(&parts)?;
    notes.extend(loops.iter().flat_map(|l| eave_steps(l, units)));
    let mut loops: Vec<Vec<RoofEdge>> = loops.into_iter().map(join_straight).collect();
    if let Some(outer) = loops.first_mut() {
        start_at(outer, members.first());
    }
    let faces: Vec<RoofFace> = trimmed_top(&parts)
        .into_iter()
        .filter_map(|t| roof_face(&parts, t))
        .collect();
    let heights = || {
        faces
            .iter()
            .flat_map(|f| f.plan.iter().flatten().map(|q| height(f, *q)))
    };
    let Some(main) = members.first() else {
        return Err(RoofError::new(
            codes::E_ROOF_OPEN,
            "a roof assembly without a roof",
        ));
    };
    let layout = RoofLayout {
        main: main.roof,
        members: members.iter().map(|m| m.roof).collect(),
        outline: Arc::new(path(&loops)),
        plate: lowest_plate(&parts),
        ridge: heights().fold(f64::NEG_INFINITY, f64::max),
        eave: heights().fold(f64::INFINITY, f64::min),
        faces,
        parts,
        attic: None,
    };
    Ok(Assembled { layout, notes })
}

/// `E-PATH` when any point of the shell is outside the world (5.5 K5), overhang and ridge included.
pub(super) fn in_world(parts: &[RoofPart]) -> Result<(), RoofError> {
    let surfaces: Vec<Surfaces> = parts.iter().map(RoofPart::surfaces).collect();
    let within = |trims: Vec<Trim>, z: fn(&Slope, V2) -> f64| {
        trims.iter().all(|t| {
            let slope = surfaces.get(t.part).and_then(|s| s.slopes.get(t.slope));
            let points = t.plan.iter().flatten();
            slope.is_none_or(|s| {
                points
                    .flat_map(|q| [q.x, q.y, z(s, *q)])
                    .all(|c| c.abs() <= WORLD_MAX)
            })
        })
    };
    if within(trimmed_top(parts), Slope::top) && within(trimmed_under(parts), Slope::under) {
        Ok(())
    } else {
        Err(outside())
    }
}

fn stretch(a: V2, b: V2, units: &UnitPolicy) -> String {
    format!(
        "from {} to {}, {}",
        spot(a, units),
        spot(b, units),
        say((b - a).length(), units)
    )
}

/// 6.3: what a roof abuts must rise at least to the roof's top surface all along the edge.
fn check_abutments(members: &[RoofMember], parts: &[RoofPart]) -> Result<(), RoofError> {
    let shells = Shells::new(parts);
    for m in members {
        for b in &m.beneath {
            let to = |i: usize| {
                m.outline
                    .get(i)
                    .map(|e| m.frame.point(e.at.with_z(0.0)).xy())
            };
            let Some(edge) = m.outline.get(b.edge) else {
                continue;
            };
            if edge.set.kind != Some(EdgeKind::Abut) {
                continue;
            }
            let Some((start, end)) = to(b.edge).zip(to(b.edge + 1).or(to(0))) else {
                continue;
            };
            let Some(line) = Line::through(start, end) else {
                continue;
            };
            let inner = if m.frame.is_reflection() { -T_IN } else { T_IN };
            let [_, top] = shells.beside(&line, inner, false);
            let highest = top
                .runs
                .iter()
                .filter(|r| r.to > b.from + T_IN && r.from < b.to - T_IN)
                .flat_map(|r| [r.at(r.from.max(b.from)), r.at(r.to.min(b.to))])
                .fold(f64::NEG_INFINITY, f64::max);
            if highest > b.top + TOL {
                return Err(RoofError::new(
                    codes::E_ROOF_ABUT_LOW,
                    format!(
                        "`{}` rises to {} where it stops against a member whose top is at {}; that has to be at least as high",
                        m.name, say(highest, &m.spec.units), say(b.top, &m.spec.units)
                    ),
                )
                .at([b.edge])
                .offering([Remedy::LowerPitch, Remedy::LowerPlate]));
            }
        }
    }
    Ok(())
}

fn cliff_error<'a>(
    cliffs: &[Seam],
    name: impl Fn(usize) -> &'a str,
    units: &UnitPolicy,
) -> Option<RoofError> {
    let worst = cliffs
        .iter()
        .reduce(|a, b| if b.gap > a.gap + TOL { b } else { a })?;
    let mut e = RoofError::new(
        codes::E_ROOF_CLIFF,
        format!(
            "the underside of `{}` is up to {} above the top of `{}` {}, which leaves a way into the attic",
            name(worst.upper),
            say(worst.gap, units),
            name(worst.lower),
            stretch(worst.a, worst.b, units)
        ),
    )
    .offering([Remedy::LowerPlate, Remedy::MainPart, Remedy::Dormer]);
    e.piece = vec![worst.a, worst.b];
    Some(e)
}

/// Where two eaves meet on the outline and their lower edges are not at one height, the carpenter has a step to resolve
/// (6.1, 6.11 case 8).
fn eave_steps(outline: &[RoofEdge], units: &UnitPolicy) -> Vec<RoofNote> {
    let hangs = |e: &RoofEdge| e.plate - e.pitch * e.overhang;
    ring_pairs(outline)
        .filter(|(e, f)| e.kind == EdgeKind::Eave && f.kind == EdgeKind::Eave)
        .filter(|(e, f)| (hangs(e) - hangs(f)).abs() > TOL)
        .map(|(e, f)| RoofNote {
            code: codes::N_ROOF_EAVE_STEP,
            message: format!(
                "two eaves meet at the corner {}, one at {} and the other at {}: a step of {}",
                spot(f.a, units),
                say(hangs(e), units),
                say(hangs(f), units),
                say((hangs(e) - hangs(f)).abs(), units)
            ),
            at: (f.a, f.a),
        })
        .collect()
}

/// Turns a loop to start where the main roof's outline does, or else at its first corner in the order of the parts.
fn start_at(outer: &mut Vec<RoofEdge>, main: Option<&RoofMember>) {
    let corners = main
        .iter()
        .flat_map(|m| {
            m.outline
                .iter()
                .map(|e| m.frame.point(e.at.with_z(0.0)).xy())
        })
        .collect::<Vec<_>>();
    let first = corners
        .iter()
        .find_map(|q| outer.iter().position(|e| (e.a - *q).length() <= T_IN));
    outer.rotate_left(first.unwrap_or(0));
}

fn path(loops: &[Vec<RoofEdge>]) -> Path2 {
    let points = |l: &Vec<RoofEdge>| l.iter().map(|e| e.a).collect::<Vec<_>>();
    let outer = loops.first().map(points).unwrap_or_default();
    Path2 {
        closed: true,
        fixed: vec![true; outer.len()],
        labels: loops
            .first()
            .map(|l| l.iter().map(|e| e.label.clone()).collect())
            .unwrap_or_default(),
        holes: loops
            .iter()
            .skip(1)
            .map(points)
            .filter(|l| signed_area(l) < 0.0)
            .collect(),
        pts: outer,
        ends: [None, None],
    }
}

/// The lowest plate an eave has, or the underside of a flat roof.
pub(super) fn lowest_plate(parts: &[RoofPart]) -> f64 {
    let eaves = parts
        .iter()
        .flat_map(|p| &p.edges)
        .filter(|e| e.bears_plane())
        .map(|e| e.plate);
    let flat = parts
        .iter()
        .flat_map(|p| p.surfaces().slopes)
        .filter(|s| s.edge.is_none())
        .map(|s| s.under(V2::ZERO));
    eaves.chain(flat).fold(f64::INFINITY, f64::min)
}

/// The elevation of a face's plane over a plan point.
pub fn height(face: &RoofFace, q: V2) -> f64 {
    let n = face.plane.n;
    (face.plane.d - n.x * q.x - n.y * q.y) / n.z
}

/// `area`: the sloped area of the top surface, as trimmed (6.9).
pub fn sloped_area(layout: &RoofLayout) -> f64 {
    layout
        .faces
        .iter()
        .map(|f| f.plan.iter().map(|p| signed_area(p)).sum::<f64>() / f.plane.n.z)
        .sum()
}

/// The edges of a part that lie on the line of the edge a slope rises from and face its way, with their indices.
fn edges_of_slope<'p>(part: &'p RoofPart, slope: &Slope) -> Vec<(usize, &'p RoofEdge)> {
    let line = slope
        .edge
        .and_then(|i| part.edges.get(i))
        .and_then(|e| Line::through(e.a, e.b));
    let Some(line) = line else { return Vec::new() };
    part.edges
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            line.dist(e.a).abs() <= T_ON
                && line.dist(e.b).abs() <= T_ON
                && line.d.dot(e.b - e.a) > 0.0
        })
        .collect()
}

/// The wall line of a plane: the edges, of whichever part, that lie on the line of `edge`, look its way, have its label
/// and bear its plane, and are not `open`. The pieces of one roof cut a side of the outline into stretches, and a face of
/// that name is measured along the whole of it (6.8). When there is none, the edge itself.
pub(super) fn wall_line<'p>(parts: &'p [RoofPart], edge: &'p RoofEdge) -> Vec<&'p RoofEdge> {
    let Some(line) = Line::through(edge.a, edge.b) else {
        return vec![edge];
    };
    let mut out: Vec<&RoofEdge> = parts
        .iter()
        .flat_map(|p| &p.edges)
        .filter(|e| {
            e.kind != EdgeKind::Open
                && e.bears_plane()
                && e.label == edge.label
                && (e.plate - edge.plate).abs() <= T_ON
                && (e.pitch - edge.pitch).abs() <= 1e-9
                && line.dist(e.a).abs() <= T_ON
                && line.dist(e.b).abs() <= T_ON
                && line.d.dot(e.b - e.a) > 0.0
        })
        .collect();
    out.sort_by(|e, f| line.along(e.a).total_cmp(&line.along(f.a)));
    if out.is_empty() {
        out.push(edge);
    }
    out
}

/// A trimmed plane as a face (6.8): its frame has the origin at the left end of the wall line seen from outside, `x` along
/// the eave, `y` up the slope on the top surface. The upper plane of a gambrel or mansard starts at the break of the top
/// surface; the deck of a flat roof has the frame of its first edge.
pub(super) fn roof_face(parts: &[RoofPart], t: Trim) -> Option<RoofFace> {
    let part = parts.get(t.part)?;
    let surfaces = part.surfaces();
    let slope = surfaces.slopes.get(t.slope)?;
    let plane = slope.top_plane();
    let on_line = edges_of_slope(part, slope);
    // The wall line is where walls are; a plane that rises from an open edge alone has only that. Its left end is the start
    // of the first edge along it.
    let walls = on_line.iter().any(|(_, e)| e.kind != EdgeKind::Open);
    let wall = on_line
        .iter()
        .filter(|(_, e)| !walls || e.kind != EdgeKind::Open)
        .min_by(|(_, e), (_, f)| {
            let along = |q: V2| (e.b - e.a).dot(q);
            along(e.a).total_cmp(&along(f.a))
        })
        .copied();
    let (at, along) = match wall {
        Some((_, e)) => (
            wall_line(parts, e).first().map_or(e.a, |f| f.a),
            (e.b - e.a).normalized()?,
        ),
        None => {
            let e = part.edges.first()?;
            (e.a, (e.b - e.a).normalized()?)
        }
    };
    let below = surfaces
        .slopes
        .iter()
        .find(|s| slope.upper && !s.upper && s.edge == slope.edge);
    let start = match below {
        Some(b) => {
            let (gap, closing) = (slope.top(at) - b.top(at), b.pitch - slope.pitch);
            at + along.perp() * (gap / closing)
        }
        None => at,
    };
    let x = along.with_z(0.0);
    Some(RoofFace {
        part: t.part as u32,
        edge: wall.map(|(i, _)| i as u32),
        label: wall.and_then(|(_, e)| e.label.clone()),
        plane,
        frame: Frame {
            origin: start.with_z(slope.top(start)),
            x,
            y: plane.n.cross(x),
            z: plane.n,
        },
        plan: t.plan,
    })
}
