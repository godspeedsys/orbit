//! Work package: Verification. Implements L1: the validity and emptiness of clearance zones (12.3).
//!
//! A zone is first held to the cells it stands on, so that an empty zone in the wrong place proves nothing; then every
//! solid cell of the model whose box meets it, the owner's included, owes a separation.

use libm::{atan2, hypot};
use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Plane, TOL, V2, V3};
use orbit_base::rules::{headroom, rule_registry, Measure};

use crate::bounds::{Fail, SIDE_MARGIN};
use crate::cells::{check_ball, check_cell, heights, mm, plan, Cell3};
use crate::clip::{extent, segment_inside, Convex};
use crate::index::Index;
use crate::planes::height_at;
use crate::report::{separated, Owed};
use crate::stairs::{Flight, Stair, Step};

fn no(why: String) -> Fail {
    Fail::Refuted(why)
}

/// One cell of a zone with its row.
type Piece<'a> = (&'a CellRow, &'a Cell3);

struct Zone<'a> {
    index: usize,
    row: &'a ClearanceRow,
    cells: Vec<Piece<'a>>,
}

impl Zone<'_> {
    fn bad(&self, why: &str) -> Fail {
        no(format!("the zone `{}` {why}", self.row.name))
    }

    fn plans(&self) -> Vec<Convex> {
        self.cells.iter().map(|(_, c)| plan(c)).collect()
    }

    /// The zone as one cell with one lower and one upper face.
    fn slab(&self) -> Result<(Convex, Plane, Plane), Fail> {
        let [(row, cell)] = self.cells.as_slice() else {
            return Err(self.bad("is not one cell"));
        };
        let of = |up: f64| -> Vec<Plane> {
            row.planes
                .iter()
                .filter(|p| p.n.z * up > 1.0e-6)
                .copied()
                .collect()
        };
        match (of(-1.0).as_slice(), of(1.0).as_slice()) {
            ([low], [high]) => Ok((plan(cell), *low, *high)),
            _ => Err(self.bad("has not one lower and one upper face")),
        }
    }

    /// Whether each cell is at least `required` high over the whole of its plan.
    fn is_high(&self, required: f64) -> Result<(), Fail> {
        for (row, cell) in &self.cells {
            for p in plan(cell).corners() {
                let (low, high) = heights(row, *p);
                if !(high - low >= required - TOL) {
                    return Err(self.bad(&format!(
                        "is {:.3} m high, and the headroom required is {required:.3} m",
                        high - low
                    )));
                }
            }
        }
        Ok(())
    }

    /// Whether the lower face lies at one height.
    fn stands_at(&self, z: f64, on: &str) -> Result<(), Fail> {
        for (row, cell) in &self.cells {
            for p in plan(cell).corners() {
                let (low, _) = heights(row, *p);
                if !((low - z).abs() <= TOL) {
                    return Err(
                        self.bad(&format!("does not lie on {on}: it is {} off", mm(low - z)))
                    );
                }
            }
        }
        Ok(())
    }
}

/// Whether a zone's plan has a side on the line `dir·p = at` that runs over the whole of `span`, measured across `dir`.
fn has_edge(plan: &Convex, dir: V2, at: f64, span: (f64, f64)) -> bool {
    let on: Vec<V2> = plan
        .corners()
        .iter()
        .filter(|p| (dir.dot(**p) - at).abs() <= TOL)
        .copied()
        .collect();
    let (a, b) = extent(dir.perp(), &on);
    a <= span.0 + TOL && b >= span.1 - TOL
}

fn zones_of<'a>(ix: &'a Index<'a>, owner: InstId) -> Vec<Zone<'a>> {
    let rows = ix.bundle.clearances.iter().enumerate();
    rows.filter(|(_, r)| r.owner == owner)
        .map(|(index, row)| Zone {
            index,
            row,
            cells: row
                .cells
                .iter()
                .zip(ix.zones.get(index).map_or(&[][..], |v| v))
                .collect(),
        })
        .collect()
}

/// L1 for one instance. `meetings` gives, for a zone by its position, the solid cells whose boxes meet it.
pub fn are_free<'a>(
    ix: &'a Index<'a>,
    owner: InstId,
    meetings: impl Fn(usize) -> &'a [Owed],
) -> Result<String, Fail> {
    let zones = zones_of(ix, owner);
    for z in &zones {
        if z.cells.is_empty() {
            return Err(z.bad("has no cells"));
        }
        for (row, _) in &z.cells {
            check_cell(row, false).map_err(|why| z.bad(&format!("is not a cell: {why}")))?;
        }
    }
    // What the class needs comes first; then every zone, whoever asked for it, is held to its kind.
    match ix.class(owner) {
        "stair" => of_stair(ix, owner, &zones)?,
        "door" if ix.fact(owner, "motion") != Some("none") => of_door(ix, owner, &zones)?,
        _ => {
            if let Some(z) = zones
                .iter()
                .find(|z| !matches!(z.row.kind, ClearanceKind::Declared))
            {
                return Err(z.bad("is of a kind only a stair or a hinged door has"));
            }
            if zones.is_empty() {
                return Err(no(format!("{} has no clearance zone", ix.name(owner))));
            }
        }
    }
    let pool = ix.pool(ObligationClass::L1, &[owner]);
    let mut met = 0usize;
    // A witness decides, wherever it is; only then does a pair without evidence matter.
    for z in &zones {
        for ball in &pool.balls {
            let pair = (ball.a.min(ball.b), ball.a.max(ball.b));
            if !meetings(z.index).iter().any(|(a, b, _)| (*a, *b) == pair) {
                continue;
            }
            let (Some(a), Some(b)) = (ix.row(pair.0), ix.row(pair.1)) else {
                continue;
            };
            if check_ball(ball.centre, ball.radius, a, b).is_ok() {
                return Err(no(obstructed(ix, z, pair.0, ball.centre, ball.radius)));
            }
        }
    }
    for z in &zones {
        let owed = meetings(z.index);
        separated(ix, &pool, owed)?;
        met += owed.len();
    }
    Ok(format!(
        "{} zones valid, {met} neighbouring cells outside them",
        zones.len()
    ))
}

/// What stands in a zone: which zone, which block, and for a height what is left of it.
fn obstructed(ix: &Index, z: &Zone, solid: CellAddr, centre: V3, radius: f64) -> String {
    let Some((row, cell)) = ix.row(solid).zip(ix.cell(solid)) else {
        return String::new();
    };
    let mut out = format!(
        "the zone `{}` meets {} ({} {})",
        z.row.name,
        ix.name(row.inst),
        row.role,
        row.index
    );
    if !matches!(z.row.kind, ClearanceKind::Swing { .. }) {
        // The least height left over the zone's floor, over the corners of what the two share in plan.
        let shadow = plan(cell);
        let mut left = f64::INFINITY;
        for (zone, geometry) in &z.cells {
            for p in plan(geometry).intersect(&shadow).corners() {
                let (floor, ceiling) = heights(zone, *p);
                let (low, high) = heights(row, *p);
                if high > floor + TOL && low < ceiling - TOL {
                    left = left.min((low - floor).max(0.0));
                }
            }
        }
        if left.is_finite() {
            out.push_str(&format!(
                "; available {left:.3} m, required {:.3} m",
                z.row.required
            ));
        }
    }
    let V3 { x, y, z: up } = centre;
    out.push_str(&format!(
        "; witness ({x:.4}, {y:.4}, {up:.4}) r {}",
        mm(radius)
    ));
    let fixed: Vec<V3> = z
        .cells
        .iter()
        .flat_map(|(_, c)| c.pts.iter().copied())
        .collect();
    let axes = z.cells.iter().map(|(r, _)| *r).chain([row]);
    if let Some((distance, n)) = crate::report::least_move(axes, &fixed, &cell.pts) {
        out.push_str(&format!(
            "; hint: move {} by {} toward ({:.3}, {:.3})",
            ix.name(row.inst),
            mm(distance),
            n.x,
            n.y
        ));
    }
    out
}

fn of_stair(ix: &Index, owner: InstId, zones: &[Zone]) -> Result<(), Fail> {
    let stair = Stair::read(ix, owner)?;
    let shape = if stair.is_spiral() {
        "spiral"
    } else {
        ix.fact(owner, "shape").unwrap_or("")
    };
    let required = headroom(ix.profile(owner), shape).metres();
    for z in zones {
        match z.row.kind {
            ClearanceKind::Swing { .. } => return Err(z.bad("is a door's, and its owner a stair")),
            ClearanceKind::Declared => {}
            _ => z.is_high(required)?,
        }
    }
    if stair.is_spiral() {
        return of_spiral(ix, &stair, zones);
    }
    // The flight zones, by flight: every other zone is joined to them.
    let mut lanes: Vec<(f64, f64)> = Vec::new();
    for f in &stair.flights {
        let mine: Vec<&Zone> = zones
            .iter()
            .filter(|z| matches!(z.row.kind, ClearanceKind::Headroom { flight } if flight as usize == f.index))
            .collect();
        let [z] = mine.as_slice() else {
            return Err(no(format!(
                "flight {} has {} headroom zones, and owes one",
                f.index + 1,
                mine.len()
            )));
        };
        lanes.push(flight_zone(f, z)?);
    }
    if let Some(z) = zones
        .iter()
        .find(|z| matches!(z.row.kind, ClearanceKind::Headroom { flight } if flight as usize >= lanes.len()))
    {
        return Err(z.bad("is of a flight the stair does not have"));
    }
    let landing_zones: Vec<&Zone> = zones
        .iter()
        .filter(|z| z.row.kind == ClearanceKind::Landing)
        .collect();
    for l in &stair.landings {
        let mut why = None;
        let held = landing_zones.iter().any(|z| {
            landing_zone(&stair, l, z, &lanes)
                .map_err(|e| why.get_or_insert(e))
                .is_ok()
        });
        if !held {
            return Err(why.unwrap_or_else(|| no(format!("landing {} has no zone", l.index))));
        }
    }
    if landing_zones.len() != stair.landings.len() {
        return Err(no(format!(
            "the stair has {} landings and {} landing zones",
            stair.landings.len(),
            landing_zones.len()
        )));
    }
    for top in [false, true] {
        let mine: Vec<&Zone> = zones
            .iter()
            .filter(|z| z.row.kind == ClearanceKind::Approach { top })
            .collect();
        let end = if top { "arrival" } else { "foot" };
        let [z] = mine.as_slice() else {
            return Err(no(format!(
                "the stair has {} approach zones at its {end}, and owes one",
                mine.len()
            )));
        };
        let at = if top {
            stair.flights.last().zip(lanes.last())
        } else {
            stair.flights.first().zip(lanes.first())
        };
        if let Some((f, lane)) = at {
            approach_zone(ix, owner, f, *lane, top, z)?;
        }
    }
    Ok(())
}

/// A flight zone stands on the pitch line and covers the treads; returns its extent across the flight.
fn flight_zone(f: &Flight, z: &Zone) -> Result<(f64, f64), Fail> {
    let (plan, low, _) = z.slab()?;
    let (Some(t0), Some(first), Some(t1), Some(last)) = (
        f.noses.first(),
        f.steps.first(),
        f.noses.last(),
        f.steps.last(),
    ) else {
        return Err(z.bad("stands on no treads"));
    };
    let height = |s: f64, w: f64| height_at(&low, f.point(s, w)).unwrap_or(f64::NAN);
    for w in [f.across.0, f.across.1] {
        for (t, step) in [(t0, first), (t1, last)] {
            let off = height(*t, w) - step.z;
            if !(off.abs() <= TOL) {
                return Err(z.bad(&format!(
                    "does not stand on the nosing line of tread {}: it is {} off",
                    step.index,
                    mm(off)
                )));
            }
        }
        if f.steps.len() == 1 {
            let (end, to) = (height(f.arrival, w), f.to.clone()?);
            if !(end >= to - TOL && end <= to + (to - first.z) + TOL) {
                return Err(z.bad("does not rise to the surface its one tread leads to"));
            }
        }
    }
    let inner = (f.across.0 + SIDE_MARGIN, f.across.1 - SIDE_MARGIN);
    if inner.0 >= inner.1 {
        return Err(z.bad("is of a flight with no room between its side margins"));
    }
    let treads = Convex::hull([
        f.point(*t0, inner.0),
        f.point(*t0, inner.1),
        f.point(f.arrival, inner.0),
        f.point(f.arrival, inner.1),
    ]);
    if !treads.is_covered(std::slice::from_ref(&plan)) {
        return Err(z.bad("does not cover the flight's treads between its side margins"));
    }
    Ok(plan.extent(f.left()))
}

/// The edges at which the zones of the flights that meet a landing end, with the direction of each flight.
fn joined<'s>(
    stair: &'s Stair,
    landing: u32,
    lanes: &'s [(f64, f64)],
) -> impl Iterator<Item = (V2, f64, (f64, f64))> + 's {
    stair.flights.iter().zip(lanes).flat_map(move |(f, lane)| {
        let arriving = (f.row.to == Some(landing)).then_some(f.arrival);
        let leaving = f
            .noses
            .first()
            .copied()
            .filter(|_| f.row.from == Some(landing));
        arriving
            .into_iter()
            .chain(leaving)
            .map(move |s| (f.row.dir, s, *lane))
    })
}

/// A landing zone may be several cells: on a U the strip a nosing deep that belongs to the departing flight lies along
/// half of the near edge only (7.5), and what is left of the box is not convex. So the end edge of each flight's zone must
/// lie in the zone, whether or not it is one side of it.
fn landing_zone(stair: &Stair, l: &Step, z: &Zone, lanes: &[(f64, f64)]) -> Result<(), Fail> {
    z.stands_at(l.z, &format!("landing {}", l.index))?;
    let plans = z.plans();
    let whole = Convex::hull(l.plans().iter().flat_map(|p| p.corners().to_vec()));
    if !whole.offset(|_| -SIDE_MARGIN).is_covered(&plans) {
        return Err(z.bad(&format!(
            "does not cover landing {} between its side margins",
            l.index
        )));
    }
    for (dir, s, lane) in joined(stair, l.index, lanes) {
        let end = |w: f64| dir * s + dir.perp() * w;
        if !segment_inside(&plans, end(lane.0), end(lane.1), TOL) {
            return Err(z.bad("does not meet the end edge of the zone of a flight it joins"));
        }
    }
    Ok(())
}

fn approach_zone(
    ix: &Index,
    owner: InstId,
    f: &Flight,
    lane: (f64, f64),
    top: bool,
    z: &Zone,
) -> Result<(), Fail> {
    let (floor, edge) = if top {
        (f.to.clone()?, f.arrival)
    } else {
        (
            f.from.clone()?,
            f.noses.first().copied().unwrap_or(f.arrival),
        )
    };
    z.stands_at(floor, "the floor there")?;
    let (plan, _, _) = z.slab()?;
    if !has_edge(&plan, f.row.dir, edge, lane) {
        return Err(z.bad("does not share an end edge with the zone of its flight"));
    }
    let (a, b) = plan.extent(f.row.dir);
    let long = if top { b - edge } else { edge - a };
    let needed = landing_depth(ix, owner).max(f.across.1 - f.across.0);
    if !(long >= needed - TOL) {
        return Err(z.bad(&format!(
            "is {long:.3} m long, and the landing depth is {needed:.3} m"
        )));
    }
    let strip = Convex::hull([
        f.point(edge, lane.0),
        f.point(edge, lane.1),
        f.point(if top { edge + needed } else { edge - needed }, lane.0),
        f.point(if top { edge + needed } else { edge - needed }, lane.1),
    ]);
    if !strip.is_covered(std::slice::from_ref(&plan)) {
        return Err(z.bad("does not cover the approach over the width of its flight"));
    }
    Ok(())
}

/// The profile's least landing depth; under `none`, that of `irc` (7.2).
fn landing_depth(ix: &Index, stair: InstId) -> f64 {
    let profile = match ix.profile(stair) {
        "none" => "irc",
        p => p,
    };
    rule_registry()
        .iter()
        .filter(|r| &*r.profile == profile && r.measure == Measure::LandingDepth)
        .fold(0.0, |m: f64, r| m.max(r.limit.metres()))
}

/// A spiral owes a zone on every tread and on the platform, and two approaches. The rows do not say which tread a zone is
/// for, so each step looks for one that stands on it.
fn of_spiral(ix: &Index, stair: &Stair, zones: &[Zone]) -> Result<(), Fail> {
    let Some((centre, _, _)) = stair.row.axis else {
        return Err(no("the stair is no spiral".into()));
    };
    let over: Vec<&Zone> = zones
        .iter()
        .filter(|z| matches!(z.row.kind, ClearanceKind::Headroom { .. }))
        .collect();
    let steps = stair.flights.iter().flat_map(|f| &f.steps);
    for step in steps.chain(&stair.platform) {
        let covered = over
            .iter()
            .filter(|z| z.stands_at(step.z, "a tread").is_ok())
            .any(|z| {
                let covers = z.plans();
                step.plans().iter().all(|p| {
                    p.offset(|s| {
                        // The one side margin is at the outer edge (7.8).
                        let middle = p.middle() - centre;
                        let outer = s.n.dot(middle) > 0.7 * middle.length();
                        if outer {
                            -SIDE_MARGIN
                        } else {
                            0.0
                        }
                    })
                    .is_covered(&covers)
                })
            });
        if !covered {
            return Err(no(format!(
                "no headroom zone stands on step {} at {:.3} m and covers it",
                step.index, step.z
            )));
        }
    }
    let (Some(first), Some(last)) = (stair.flights.first(), stair.flights.last()) else {
        return Err(no("the stair's row has no flights".into()));
    };
    for (top, floor) in [(false, first.from.clone()?), (true, last.to.clone()?)] {
        let mine: Vec<&Zone> = zones
            .iter()
            .filter(|z| z.row.kind == ClearanceKind::Approach { top })
            .collect();
        let [z] = mine.as_slice() else {
            return Err(no(format!(
                "the stair has {} approach zones at one end, and owes one",
                mine.len()
            )));
        };
        z.stands_at(floor, "the floor there")?;
        let (plan, _, _) = z.slab()?;
        let owed = stair.spiral_approach(top, landing_depth(ix, stair.inst))?;
        if !owed.is_covered(std::slice::from_ref(&plan)) {
            let end = if top { "arrival" } else { "foot" };
            return Err(z.bad(&format!(
                "does not cover the approach at the {end} over the clear width and the landing depth"
            )));
        }
    }
    Ok(())
}

/// The leaf cells of a door by the hinge nearest to them, and the swing zone of each (12.3, "a door swing").
fn of_door(ix: &Index, owner: InstId, zones: &[Zone]) -> Result<(), Fail> {
    let face = ix
        .bundle
        .claims
        .iter()
        .filter(|c| c.claimant == owner)
        .find_map(|c| c.face.as_ref())
        .ok_or_else(|| no("the door stands in no face, so its swing cannot be placed".into()))?;
    let local = |p: V3| face.frame.local_point(p);
    let swings: Vec<(&Zone, V2, f64)> = zones
        .iter()
        .filter_map(|z| match z.row.kind {
            ClearanceKind::Swing { hinge, angle } => Some((z, hinge, angle)),
            _ => None,
        })
        .collect();
    if let Some(z) = zones.iter().find(|z| {
        !matches!(
            z.row.kind,
            ClearanceKind::Swing { .. } | ClearanceKind::Declared
        )
    }) {
        return Err(z.bad("is a stair's, and its owner a door"));
    }
    if swings.is_empty() {
        return Err(no(format!("{} is hinged and has no swing", ix.name(owner))));
    }
    let cells = ix.cells_of(owner);
    let mut leaves: Vec<Vec<Piece>> = vec![Vec::new(); swings.len()];
    for (_, row, cell) in cells.iter().filter(|(_, r, _)| &*r.role == "leaf") {
        let middle = plan(cell).middle();
        let nearest = (0..swings.len()).min_by(|i, j| {
            let d = |k: &usize| {
                swings
                    .get(*k)
                    .map_or(f64::INFINITY, |(_, h, _)| (*h - middle).length())
            };
            d(i).total_cmp(&d(j))
        });
        if let Some(list) = nearest.and_then(|i| leaves.get_mut(i)) {
            list.push((row, cell));
        }
    }
    for ((z, hinge, angle), leaf) in swings.iter().zip(&leaves) {
        swing_zone(z, *hinge, *angle, leaf, &local)?;
    }
    Ok(())
}

fn swing_zone(
    z: &Zone,
    hinge: V2,
    angle: f64,
    leaf: &[Piece],
    local: &impl Fn(V3) -> V3,
) -> Result<(), Fail> {
    let points: Vec<V3> = leaf
        .iter()
        .flat_map(|(_, c)| c.pts.iter().map(|p| local(*p)))
        .collect();
    if points.is_empty() {
        return Err(z.bad("swings no leaf"));
    }
    let range = |v: V3| {
        points
            .iter()
            .map(|p| v.dot(*p))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| {
                (a.min(t), b.max(t))
            })
    };
    let ((x0, x1), (y0, y1), (z0, z1)) = (range(V3::X), range(V3::Y), range(V3::Z));
    let at = local(hinge.with_z(0.0));
    let near = |a: f64, b: f64| (a - b).abs() <= TOL;
    // A vertical edge of a leaf cell stands on the axis: two of its corners, one over the other.
    let is_edge = leaf.iter().any(|(_, c)| {
        let on: Vec<f64> = c
            .pts
            .iter()
            .filter(|p| (p.xy() - hinge).length() <= TOL)
            .map(|p| p.z)
            .collect();
        let low = on.iter().copied().fold(f64::INFINITY, f64::min);
        let high = on.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        high - low > TOL
    });
    let along = if near(at.x, x0) {
        1.0
    } else if near(at.x, x1) {
        -1.0
    } else {
        0.0
    };
    let side = if near(at.z, z1) {
        1.0
    } else if near(at.z, z0) {
        -1.0
    } else {
        0.0
    };
    if !is_edge || along == 0.0 || side == 0.0 {
        return Err(z.bad("does not turn about a vertical edge of the leaf"));
    }
    let (width, thickness) = (x1 - x0, z1 - z0);
    let radius = hypot(width, thickness);
    let quarter = std::f64::consts::FRAC_PI_2;
    // An angle is right to within what the snap moves the end of an arm of that length.
    let slack = TOL / width.max(TOL);
    if !(angle >= quarter - slack) {
        return Err(z.bad(&format!(
            "turns through {:.1} degrees, and a door opens at least 90",
            angle.to_degrees()
        )));
    }
    // Plan points about the axis: `x` away from the hinge along the closed leaf, `y` to the side it swings to.
    let plan_of = |c: &Cell3| {
        Convex::hull(c.pts.iter().map(|p| {
            let q = local(*p);
            V2::new((q.x - at.x) * along, (q.z - at.z) * side)
        }))
    };
    let mut turns: Vec<(f64, f64)> = Vec::new();
    for (_, cell) in &z.cells {
        let heights = cell.pts.iter().map(|p| local(*p).y);
        let level = heights.clone().all(|y| y <= y0 + TOL || y >= y1 - TOL);
        let low = heights.clone().fold(f64::INFINITY, f64::min);
        let high = heights.fold(f64::NEG_INFINITY, f64::max);
        let shape = plan_of(cell);
        let upright = cell.pts.iter().all(|p| {
            let same = cell
                .pts
                .iter()
                .filter(|q| (p.xy() - q.xy()).length() <= TOL)
                .count();
            same == 2
        });
        if !level || low > y0 + TOL || high < y1 - TOL || !upright {
            return Err(z.bad("has a wedge that is not as high as the leaf"));
        }
        if shape.is_flat() || !shape.corners().iter().any(|p| p.length() <= TOL) {
            return Err(z.bad("has a wedge that does not reach the hinge axis"));
        }
        if !shape.corners().iter().all(|p| p.y >= -TOL) {
            return Err(z.bad("reaches behind the face the door swings from"));
        }
        for s in shape.sides().filter(|s| s.d > TOL) {
            if s.d < radius - TOL {
                return Err(z.bad(&format!(
                    "reaches {:.3} m from the hinge, and the leaf sweeps {radius:.3} m",
                    s.d
                )));
            }
        }
        let arms = shape.corners().iter().filter(|p| p.length() > TOL);
        // A corner on the face plane may lie a hair behind it, and is on it: beyond the hinge that is half a turn, which
        // `atan2` would call minus half a turn.
        turns.push(
            arms.map(|p| atan2(if p.y > 0.0 { p.y } else { 0.0 }, p.x))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| {
                    (a.min(t), b.max(t))
                }),
        );
    }
    turns.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut reached = 0.0f64;
    for (a, b) in turns {
        if a > reached + slack {
            break;
        }
        reached = reached.max(b);
    }
    if !(reached >= angle - slack) {
        return Err(z.bad(&format!(
            "covers {:.1} degrees of the {:.1} it states",
            reached.to_degrees(),
            angle.to_degrees()
        )));
    }
    Ok(())
}
