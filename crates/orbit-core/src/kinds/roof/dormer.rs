//! Work package: Roof. Implements `dormer` (6.7): the layout, as plan geometry on the host's planes. The three claims that
//! place it (the attic, the roof, the walls) are made in `cells.rs`.

use std::sync::Arc;

use super::assembly::{border, trimmed_top, trimmed_under, Border, Shells};
use super::layout::{height, in_world, lowest_plate, roof_face, walk};
use super::part::{shell_at, RoofError, Slope, Surfaces};
use super::plan2::{covered, ranges_inside, split_range, union, Line};
use super::profile::Face;
use super::text::{say, say_to, METRIC};
use crate::diag::codes;
use crate::ids::InstId;
use crate::kinds::{Catalog, EdgeKind, RoofEdge, RoofFace, RoofLayout, RoofPart};
use crate::num::{MIN_FEATURE, T_IN, T_ON, V2};
use crate::units::UnitPolicy;
use crate::value::Path2;

/// Adds what this file defines to the catalogue (15.2). Nothing yet: the kind needs `Cx` for its parameters.
pub fn register(cat: &mut Catalog) {}

/// A gable dormer in a roof face, resolved to values.
#[derive(Clone, Debug, PartialEq)]
pub struct DormerSpec {
    pub dormer: InstId,
    /// what messages call it
    pub name: String,
    /// its centre along the host's eave, measured as on any face
    pub at: f64,
    pub width: f64,
    /// from the host's wall line to the outer face of the front wall
    pub setback: f64,
    /// from the host's top surface at the front line to the dormer's plate
    pub face: f64,
    /// the host's when none is written
    pub pitch: Option<f64>,
    pub overhang: f64,
    pub thickness: f64,
    pub wall_thickness: f64,
    /// the document's, for messages
    pub units: UnitPolicy,
}

impl DormerSpec {
    /// A dormer of the metric default sizes (8.2).
    pub fn new(dormer: InstId, name: impl Into<String>, at: f64) -> DormerSpec {
        DormerSpec {
            dormer,
            name: name.into(),
            at,
            width: 1.5,
            setback: 0.6,
            face: 1.2,
            pitch: None,
            overhang: 0.15,
            thickness: 0.15,
            wall_thickness: 0.15,
            units: METRIC,
        }
    }
}

/// What the dormer kind reads: its roof, and where its three walls stand.
#[derive(Clone, Debug, PartialEq)]
pub struct DormerLayout {
    /// one part: a gable at the front, eaves on the sides, `open` where it dies into the host. Its `attic` is the polygon
    /// the dormer's `Room` claim is over, and its faces are what the host's top surface leaves visible.
    pub roof: RoofLayout,
    /// The outer faces of the walls, each as (`from`, `to`) with the outside on its right: `justify: outside`. The side
    /// walls end where the host's top surface has risen past the whole thickness of the wall.
    pub front: (V2, V2),
    pub left: (V2, V2),
    pub right: (V2, V2),
    /// the host's top surface at the front wall's inner face: the datum of a sill in any of the walls
    pub base: f64,
    /// the lowest point of the host's top surface under each of the walls: where their prisms start
    pub root: f64,
    /// where its ridge meets the host's top surface and its underside the host's underside, from the host's wall line
    pub dies: f64,
    pub attic_ends: f64,
}

/// Lays a dormer out in one face of a finished roof (6.7).
pub fn dormer_layout(
    host: &RoofLayout,
    face: &RoofFace,
    spec: &DormerSpec,
) -> Result<DormerLayout, RoofError> {
    let host_part = host.parts.get(face.part as usize);
    let surfaces = host_part.map(RoofPart::surfaces);
    let plane = surfaces
        .as_ref()
        .and_then(|s| {
            s.slopes
                .iter()
                .find(|s| s.top_plane() == face.plane && s.edge.is_some())
        })
        .filter(|p| p.pitch > 0.0);
    let Some(plane) = plane else {
        return Err(RoofError::new(
            codes::E_RANGE,
            format!("`{}` needs a sloping roof plane to stand in", spec.name),
        ));
    };
    check(spec)?;
    let pitch = spec.pitch.unwrap_or(plane.pitch);

    // The host's plane in plan: along the eave, and in from the wall line.
    let along = face.frame.x.xy();
    let inward = along.perp();
    let point = |u: f64, d: f64| face.frame.origin.xy() + along * u + inward * d;
    let half = spec.width / 2.0;
    let (l, r) = (spec.at - half, spec.at + half);
    let top_at = |d: f64| height(face, point(spec.at, d));
    let root = top_at(spec.setback);
    let base = top_at(spec.setback + spec.wall_thickness);
    let plate = root + spec.face;

    // The ridge, walked into the host from the front line (6.4). The part does not reach the host's wall line, so its
    // planes are those of its two side lines.
    let front = (point(l, spec.setback), point(r, spec.setback));
    let edge = |kind, a, b, pitch| RoofEdge {
        kind,
        label: None,
        a,
        b,
        plate,
        pitch,
        upper: None,
        overhang: if kind == EdgeKind::Open {
            0.0
        } else {
            spec.overhang
        },
        over: Vec::new(),
    };
    let part_to = |d: f64| {
        let (fr, fl) = (point(r, d), point(l, d));
        let edges = vec![
            RoofEdge {
                label: Some("front".into()),
                ..edge(EdgeKind::Gable, front.0, front.1, 0.0)
            },
            RoofEdge {
                label: Some("right".into()),
                ..edge(EdgeKind::Eave, front.1, fr, pitch)
            },
            edge(EdgeKind::Open, fr, fl, 0.0),
            RoofEdge {
                label: Some("left".into()),
                ..edge(EdgeKind::Eave, fl, front.0, pitch)
            },
        ];
        RoofPart::from_edges(spec.dormer, edges, spec.thickness)
    };
    let own = part_to(spec.setback + 1.0).surfaces();
    let shells = Shells::new(&host.parts);
    let ridge = Line {
        p: point(spec.at, spec.setback),
        d: inward,
    };
    let meet = |face_of: Face| {
        walk(&ridge, face_of, &own, &shells).map_err(|_| {
            let own_height = match face_of {
                Face::Top => own.top(ridge.p),
                Face::Under => own.under(ridge.p),
            };
            missed(spec, host, plane, &ridge, face_of, own_height)
        })
    };
    let dies = spec.setback + meet(Face::Top)?;
    let attic_ends = spec.setback + meet(Face::Under)?;
    // Level with the host's ridge is not below it: there the host does not rise any further.
    let own_ridge = own.top(ridge.p);
    let past = shell_at(&host.parts, point(spec.at, dies + MIN_FEATURE)).map_or(own_ridge, |s| s.1);
    if past <= own_ridge + T_ON {
        return Err(above_ridge(spec, Face::Top, own_ridge, top_at(dies)));
    }

    let part = part_to(dies.max(attic_ends));
    on_one_plane(spec, host, plane, &part)?;

    // The side walls run in until the host stands above the inner edge of their heads, the higher one.
    let cheeks_end = spec.setback + (spec.face + pitch * spec.wall_thickness) / plane.pitch;
    let cheeks_end = cheeks_end.min(dies.max(attic_ends));
    let w = spec.wall_thickness;
    let attic = vec![
        point(l + w, spec.setback + w),
        point(r - w, spec.setback + w),
        point(r - w, attic_ends),
        point(l + w, attic_ends),
    ];

    // What shows of it: the host is the earlier part and has the surface wherever it is as high.
    let mut all = host.parts.clone();
    let mine = all.len();
    all.push(part);
    let faces: Vec<RoofFace> = trimmed_top(&all)
        .into_iter()
        .filter(|t| t.part == mine)
        .filter_map(|t| roof_face(&all, t))
        .map(|f| RoofFace { part: 0, ..f })
        .collect();
    let parts: Vec<RoofPart> = all.pop().into_iter().collect();
    in_world(&parts)?;
    let heights = || {
        faces
            .iter()
            .flat_map(|f| f.plan.iter().flatten().map(|q| height(f, *q)))
    };
    let outline = Path2 {
        pts: parts
            .iter()
            .flat_map(|p| p.edges.iter().map(|e| e.a))
            .collect(),
        closed: true,
        fixed: vec![true; 4],
        labels: parts
            .iter()
            .flat_map(|p| p.edges.iter().map(|e| e.label.clone()))
            .collect(),
        ..Path2::default()
    };
    Ok(DormerLayout {
        roof: RoofLayout {
            main: spec.dormer,
            members: vec![spec.dormer],
            outline: Arc::new(outline),
            plate: lowest_plate(&parts),
            ridge: heights().fold(f64::NEG_INFINITY, f64::max),
            eave: heights().fold(f64::INFINITY, f64::min),
            faces,
            parts,
            attic: Some(attic),
        },
        front,
        right: (front.1, point(r, cheeks_end)),
        left: (point(l, cheeks_end), front.0),
        base,
        root,
        dies,
        attic_ends,
    })
}

fn check(spec: &DormerSpec) -> Result<(), RoofError> {
    let refuse = |what: String| {
        Err(RoofError::new(
            codes::E_RANGE,
            format!("`{}`: {what}", spec.name),
        ))
    };
    for (what, v, least) in [
        ("width", spec.width, MIN_FEATURE),
        ("face", spec.face, MIN_FEATURE),
        ("thickness", spec.thickness, MIN_FEATURE),
        ("wall_thickness", spec.wall_thickness, MIN_FEATURE),
        ("setback", spec.setback, 0.0),
        ("overhang", spec.overhang, 0.0),
    ] {
        // Written so that a NaN is refused.
        if !(v.is_finite() && v >= least) {
            return refuse(format!(
                "`{what}` is {}, less than it can be",
                say_to(v, 4, &spec.units)
            ));
        }
    }
    if !spec.at.is_finite() || spec.pitch.is_some_and(|p| !(p.is_finite() && p > 0.0)) {
        return refuse(
            "its place and its pitch have to be numbers, and the pitch above zero".into(),
        );
    }
    if spec.width < 2.0 * spec.wall_thickness + MIN_FEATURE {
        return refuse(format!(
            "it is {} wide, and its two side walls leave nothing between them",
            say(spec.width, &spec.units)
        ));
    }
    Ok(())
}

fn off_face(spec: &DormerSpec, border: Border) -> RoofError {
    RoofError::new(
        codes::E_DORMER_OFF_FACE,
        format!(
            "`{}` crosses {border}; it has to stay on the roof plane it is placed in",
            spec.name
        ),
    )
}

/// The ridge line did not meet the host. When the plane ends at a ridge on the way, the dormer is too high; when it ends at
/// anything else, the dormer is in the wrong place.
fn missed(
    spec: &DormerSpec,
    host: &RoofLayout,
    plane: &Slope,
    ridge: &Line,
    face: Face,
    own: f64,
) -> RoofError {
    let region = trimmed_plane(&host.parts, plane, face);
    let far = host
        .outline
        .pts
        .iter()
        .map(|q| ridge.along(*q))
        .fold(1.0, f64::max);
    let end = crossing(&host.parts, plane, face, &region, *ridge, far);
    let (crossed, height) = match end {
        Some((b, q)) => (b, face.of(plane, q)),
        None => (Border::Edge, host.ridge),
    };
    if crossed == Border::Ridge {
        above_ridge(spec, face, own, height)
    } else if face == Face::Top && own >= host.ridge - T_ON {
        above_ridge(spec, face, own, host.ridge)
    } else {
        off_face(spec, crossed)
    }
}

fn above_ridge(spec: &DormerSpec, face: Face, own: f64, host: f64) -> RoofError {
    let what = match face {
        Face::Top => "ridge",
        Face::Under => "underside at the ridge",
    };
    RoofError::new(
        codes::E_DORMER_ABOVE_RIDGE,
        format!(
            "the {what} of `{}` is at {} and that of the roof it stands in at {}; it has to be lower",
            spec.name, say(own, &spec.units), say(host, &spec.units)
        ),
    )
}

/// `E-DORMER-OFF-FACE`: the footprint has to lie on the host's plane, on the top surface and on the underside, as the
/// assembly trims them.
fn on_one_plane(
    spec: &DormerSpec,
    host: &RoofLayout,
    plane: &Slope,
    part: &RoofPart,
) -> Result<(), RoofError> {
    for face in [Face::Top, Face::Under] {
        let region = trimmed_plane(&host.parts, plane, face);
        if covered(&part.footprint, &region) {
            continue;
        }
        // Name what is crossed first, going round from the front.
        let crossed = part.edges.iter().find_map(|e| {
            let line = Line::through(e.a, e.b)?;
            let length = (e.b - e.a).length();
            crossing(&host.parts, plane, face, &region, line, length)
        });
        return Err(off_face(spec, crossed.map_or(Border::Edge, |c| c.0)));
    }
    Ok(())
}

/// The plan of one plane as the assembly trims it: every piece that lies on it, whichever part it belongs to.
pub(super) fn trimmed_plane(parts: &[RoofPart], plane: &Slope, face: Face) -> Vec<Vec<V2>> {
    let trims = match face {
        Face::Top => trimmed_top(parts),
        Face::Under => trimmed_under(parts),
    };
    let surfaces: Vec<Surfaces> = parts.iter().map(RoofPart::surfaces).collect();
    trims
        .into_iter()
        .filter(|t| {
            let slope = surfaces.get(t.part).and_then(|s| s.slopes.get(t.slope));
            slope.is_some_and(|s| {
                t.plan
                    .iter()
                    .flatten()
                    .all(|q| (face.of(s, *q) - face.of(plane, *q)).abs() <= T_ON)
            })
        })
        .flat_map(|t| t.plan)
        .collect()
}

/// The first place where a stretch of a line, just to its left, enters or leaves a region of one plane: what bounds the
/// plane there, and the point.
fn crossing(
    parts: &[RoofPart],
    plane: &Slope,
    face: Face,
    region: &[Vec<V2>],
    line: Line,
    length: f64,
) -> Option<(Border, V2)> {
    let on = union(
        region
            .iter()
            .flat_map(|p| ranges_inside(p, &line, T_IN))
            .collect(),
    );
    match split_range((0.0, length), &on).as_slice() {
        [first, next, ..] => {
            let out = if first.2 { line.d } else { -line.d };
            let q = line.p + line.d * next.0;
            Some((border(parts, face, plane, q, out), q))
        }
        _ => None,
    }
}
