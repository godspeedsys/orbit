//! Work package: Roof. Implements the shape table: flat, shed, gable, hip, gambrel, mansard (6.2).

use std::collections::BTreeMap;

use super::part::{Remedy, RoofError};
use super::plan2::{ring_pairs, Line};
use super::text::{say_to, METRIC};
use crate::diag::codes;
use crate::ids::Sym;
use crate::kinds::{Catalog, EdgeKind};
use crate::num::{MIN_FEATURE, T_IN, V2};
use crate::units::UnitPolicy;

/// Adds what this file defines to the catalogue (15.2). A shape is a parameter of `roof`, so there is nothing to add.
pub fn register(cat: &mut Catalog) {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RoofShape {
    Flat,
    Shed,
    Gable,
    Hip,
    Gambrel,
    Mansard,
}

impl RoofShape {
    /// The word as it is written in OIL.
    pub fn name(self) -> &'static str {
        match self {
            RoofShape::Flat => "flat",
            RoofShape::Shed => "shed",
            RoofShape::Gable => "gable",
            RoofShape::Hip => "hip",
            RoofShape::Gambrel => "gambrel",
            RoofShape::Mansard => "mansard",
        }
    }

    /// The pitch when none is written, as rise over run. The table gives none for a hip, which takes the gable's.
    pub fn default_pitch(self) -> f64 {
        match self {
            RoofShape::Flat => 0.0,
            RoofShape::Shed => 3.0 / 12.0,
            RoofShape::Gable | RoofShape::Hip => 9.0 / 12.0,
            RoofShape::Gambrel => 20.0 / 12.0,
            RoofShape::Mansard => 36.0 / 12.0,
        }
    }

    /// The second pitch and where it takes over, for the shapes that have one.
    pub fn default_upper(self) -> Option<(f64, Break)> {
        match self {
            RoofShape::Gambrel => Some((7.0 / 12.0, Break::OfHalfSpan(0.35))),
            RoofShape::Mansard => Some((3.0 / 12.0, Break::OfHalfSpan(0.20))),
            _ => None,
        }
    }

    /// Whether the roof has one plane or none, over any simple outline (6.3).
    pub fn is_one_plane(self) -> bool {
        matches!(self, RoofShape::Flat | RoofShape::Shed)
    }

    /// Whether the ridge has a direction and the ends are gables.
    pub fn has_ridge_dir(self) -> bool {
        matches!(self, RoofShape::Gable | RoofShape::Gambrel)
    }
}

/// `pitch`: rise over run, or `auto` on a shed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pitch {
    Slope(f64),
    Auto,
}

/// `break`: the horizontal distance from the wall line at which the pitch changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Break {
    Length(f64),
    /// a fraction of the half-span of the main part: 35% is 0.35
    OfHalfSpan(f64),
}

/// The parameters of a roof that decide its planes. What is None takes the default of the shape.
#[derive(Clone, Debug, PartialEq)]
pub struct RoofSpec {
    pub shape: RoofShape,
    pub pitch: Option<Pitch>,
    pub upper_pitch: Option<f64>,
    pub break_at: Option<Break>,
    /// a plan direction in the roof's own frame
    pub ridge_dir: Option<V2>,
    /// the label of the edge a shed rises from
    pub low: Option<Sym>,
    /// one overhang for every edge that may have one
    pub overhang: Option<f64>,
    /// what an overhang is when none is written: 300 mm, or 12 in in an imperial document
    pub standard_overhang: f64,
    /// perpendicular to the slope
    pub thickness: f64,
    /// the document's, for messages
    pub units: UnitPolicy,
}

impl RoofSpec {
    /// A roof of this shape with every other parameter at its metric default.
    pub fn new(shape: RoofShape) -> RoofSpec {
        RoofSpec {
            shape,
            pitch: None,
            upper_pitch: None,
            break_at: None,
            ridge_dir: None,
            low: None,
            overhang: None,
            standard_overhang: 0.3,
            thickness: 0.25,
            units: METRIC,
        }
    }
}

/// What an author may say about one edge: `edges: { south: { pitch: 6:12, overhang: 60cm } }`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdgeSet {
    pub kind: Option<EdgeKind>,
    pub pitch: Option<f64>,
    pub plate: Option<f64>,
    pub overhang: Option<f64>,
}

/// One edge of the outline: from `at` to the start of the next edge, counter-clockwise, in the roof's own frame.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineEdge {
    pub label: Option<Sym>,
    pub at: V2,
    /// the top of what stands beneath: the plate unless `set` states one
    pub plate: f64,
    pub set: EdgeSet,
}

impl OutlineEdge {
    pub fn new(label: Option<Sym>, at: V2, plate: f64) -> OutlineEdge {
        OutlineEdge {
            label,
            at,
            plate,
            set: EdgeSet::default(),
        }
    }

    pub(super) fn plate(&self) -> f64 {
        self.set.plate.unwrap_or(self.plate)
    }
}

/// The name of an outline edge in a message: its label, or its index name (4.3).
pub(super) fn edge_name(outline: &[OutlineEdge], i: usize) -> String {
    match outline.get(i).and_then(|e| e.label.as_ref()) {
        Some(label) => format!("`{label}`"),
        None => format!("`e{i}`"),
    }
}

/// Puts the per-edge overrides of `edges: { … }` on the outline. A label the outline does not have is `E-ANCHOR`.
pub fn override_edges(
    outline: &mut [OutlineEdge],
    sets: &BTreeMap<Sym, EdgeSet>,
) -> Result<(), RoofError> {
    for (label, set) in sets {
        let mut found = false;
        for e in outline
            .iter_mut()
            .filter(|e| e.label.as_ref() == Some(label))
        {
            e.set = EdgeSet {
                kind: set.kind.or(e.set.kind),
                pitch: set.pitch.or(e.set.pitch),
                plate: set.plate.or(e.set.plate),
                overhang: set.overhang.or(e.set.overhang),
            };
            found = true;
        }
        if !found {
            return Err(no_such_edge(outline, label));
        }
    }
    Ok(())
}

fn no_such_edge(outline: &[OutlineEdge], label: &str) -> RoofError {
    let names: Vec<String> = (0..outline.len()).map(|i| edge_name(outline, i)).collect();
    RoofError::new(
        codes::E_ANCHOR,
        format!(
            "the outline has no edge `{label}`; it has {}",
            names.join(", ")
        ),
    )
}

/// The lines of the outline's edges, in order.
pub(super) fn edge_lines(outline: &[OutlineEdge]) -> Vec<(Line, f64)> {
    ring_pairs(outline)
        .filter_map(|(e, f)| Line::through(e.at, f.at).map(|l| (l, (f.at - e.at).length())))
        .collect()
}

const COS_30: f64 = 0.866_025_403_784_438_6;

/// "Within 30 degrees (inclusive)": the angle between two unit vectors, with room for the rounding of an exact 30.
fn within_30(a: V2, b: V2) -> bool {
    a.dot(b) >= COS_30 - 1e-9
}

/// What the ends and sides of a gable or gambrel are: an edge that runs within 30 degrees of the ridge, either way, is
/// an eave.
pub(super) fn gable_kind(edge_dir: V2, ridge: V2) -> EdgeKind {
    if within_30(edge_dir, ridge) || within_30(edge_dir, -ridge) {
        EdgeKind::Eave
    } else {
        EdgeKind::Gable
    }
}

/// The ridge direction when none is stated: along the longest of the given sides (direction and length). Of sides
/// equally long, the one nearest to local x, which on a square is local x itself.
pub(super) fn default_ridge_dir(sides: &[(V2, f64)]) -> V2 {
    let longest = sides.iter().fold(0.0, |k: f64, s| k.max(s.1));
    let mut best = V2::new(1.0, 0.0);
    let mut alignment = -1.0;
    for (d, _) in sides.iter().filter(|s| s.1 >= longest - T_IN) {
        if d.x.abs() > alignment + 1e-9 {
            alignment = d.x.abs();
            best = *d;
        }
    }
    best
}

/// The edge a shed rises from: the one labelled `low`, or the longest, the first in path order on a tie.
pub(super) fn low_edge(outline: &[OutlineEdge], low: Option<&Sym>) -> Result<usize, RoofError> {
    if let Some(label) = low {
        return outline
            .iter()
            .position(|e| e.label.as_ref() == Some(label))
            .ok_or_else(|| no_such_edge(outline, label));
    }
    let mut best = (0, 0.0);
    for (i, (_, len)) in edge_lines(outline).iter().enumerate() {
        if *len > best.1 + T_IN {
            best = (i, *len);
        }
    }
    Ok(best.0)
}

/// What each edge of a `flat` or `shed` outline is, before any override (6.2).
pub(super) fn one_plane_kinds(
    outline: &[OutlineEdge],
    shape: RoofShape,
    low: usize,
) -> Vec<EdgeKind> {
    let lines = edge_lines(outline);
    let rise = lines.get(low).map(|(l, _)| -l.right());
    lines
        .iter()
        .enumerate()
        .map(|(i, (l, _))| match rise {
            Some(_) if shape == RoofShape::Shed && i == low => EdgeKind::Eave,
            Some(up) if shape == RoofShape::Shed && within_30(l.right(), up) => EdgeKind::High,
            _ => EdgeKind::Gable,
        })
        .collect()
}

/// `pitch: auto` on a shed: the slope from the plate of the low edge to the top of the wall under the high edge. Of
/// several high edges the farthest counts, measured to its middle.
pub(super) fn auto_pitch(
    outline: &[OutlineEdge],
    kinds: &[EdgeKind],
    low: usize,
) -> Result<f64, RoofError> {
    let refuse = |why: &str| {
        Err(RoofError::new(
            codes::E_RANGE,
            format!("`pitch: auto` takes the pitch from the low and the high wall, and {why}; state the pitch"),
        )
        .at([low]))
    };
    let lines = edge_lines(outline);
    let (Some((rise_from, _)), Some(low_plate)) =
        (lines.get(low), outline.get(low).map(OutlineEdge::plate))
    else {
        return refuse("there is no low edge");
    };
    let mut far: Option<(f64, f64)> = None;
    for ((e, (l, len)), _) in outline
        .iter()
        .zip(&lines)
        .zip(kinds)
        .filter(|(_, k)| **k == EdgeKind::High)
    {
        let run = rise_from.dist(l.p + l.d * (len / 2.0));
        if far.is_none_or(|f| run > f.0 + T_IN) {
            far = Some((run, e.plate()));
        }
    }
    match far {
        None => refuse("no edge lies opposite the low one"),
        Some((run, top)) if run > MIN_FEATURE && top - low_plate > MIN_FEATURE => {
            Ok((top - low_plate) / run)
        }
        Some(_) => refuse("the high wall is not higher than the low one"),
    }
}

/// The overhang of an edge when none is written: `min(standard, standard / s)`, so the eave of a steep roof does not hang
/// far down the wall (6.1). An edge without a pitch has the standard overhang.
pub(super) fn default_overhang(standard: f64, pitch: f64) -> f64 {
    if pitch > 1.0 {
        standard / pitch
    } else {
        standard
    }
}

/// The pitch, as rise over run, of an edge without one of its own. `auto` is a shed's alone.
pub(super) fn plain_pitch(spec: &RoofSpec) -> Result<f64, RoofError> {
    match spec.pitch {
        None => Ok(spec.shape.default_pitch()),
        Some(Pitch::Slope(s)) => Ok(s),
        Some(Pitch::Auto) => Err(RoofError::new(
            codes::E_RANGE,
            format!(
                "`pitch: auto` is for a shed, whose walls give it; state the pitch of a {} roof",
                spec.shape.name()
            ),
        )),
    }
}

/// The second pitch and the distance from the wall line at which it takes over, for a gambrel or a mansard. A
/// percentage is of `half_span`, the main part's, so that every part breaks at the same height (6.2).
pub(super) fn resolve_upper(
    spec: &RoofSpec,
    half_span: f64,
) -> Result<Option<(f64, f64)>, RoofError> {
    let Some((pitch, at)) = spec.shape.default_upper() else {
        return Ok(None);
    };
    let pitch = spec.upper_pitch.unwrap_or(pitch);
    let at = match spec.break_at.unwrap_or(at) {
        Break::Length(b) => b,
        Break::OfHalfSpan(k) => k * half_span,
    };
    if !(pitch.is_finite() && pitch >= 0.0) {
        return Err(RoofError::new(
            codes::E_RANGE,
            format!("`upper_pitch` is {pitch:.4}; it must be zero or more"),
        ));
    }
    if !(at.is_finite() && at >= MIN_FEATURE) {
        return Err(RoofError::new(
            codes::E_RANGE,
            format!(
                "`break` is {} from the wall line; it must be inside it",
                say_to(at, 4, &spec.units)
            ),
        ));
    }
    Ok(Some((pitch, at)))
}

/// `E-ROOF-NO-EAVE`. `ridge` is the ridge direction, when that is what left the roof without one.
pub(super) fn no_eave(ridge: Option<V2>) -> RoofError {
    match ridge {
        Some(d) => RoofError::new(
            codes::E_ROOF_NO_EAVE,
            format!(
                "no edge that may be an eave runs within 30 degrees of the ridge direction ({:.3}, {:.3})",
                d.x, d.y
            ),
        )
        .offering([Remedy::Hip]),
        None => RoofError::new(
            codes::E_ROOF_NO_EAVE,
            "no edge is an eave, so there is nothing for the roof to rise from",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(points: &[(f64, f64, f64)]) -> Vec<OutlineEdge> {
        points
            .iter()
            .map(|(x, y, plate)| OutlineEdge::new(None, V2::new(*x, *y), *plate))
            .collect()
    }

    #[test]
    fn the_defaults_of_the_table() {
        let twelfths = |s: RoofShape| (s.default_pitch() * 12.0).round();
        assert_eq!(twelfths(RoofShape::Shed), 3.0);
        assert_eq!(twelfths(RoofShape::Gable), 9.0);
        assert_eq!(twelfths(RoofShape::Gambrel), 20.0);
        assert_eq!(twelfths(RoofShape::Mansard), 36.0);
        assert_eq!(
            RoofShape::Gambrel.default_upper(),
            Some((7.0 / 12.0, Break::OfHalfSpan(0.35)))
        );
        assert_eq!(
            RoofShape::Mansard.default_upper(),
            Some((3.0 / 12.0, Break::OfHalfSpan(0.20)))
        );
        assert_eq!(RoofShape::Hip.default_upper(), None);
    }

    #[test]
    fn auto_pitch_reads_the_farthest_high_wall() {
        // An L open to the north-east: the high walls are 5 m and 10 m from the low one.
        let o = outline(&[
            (0.0, 0.0, 2.0),
            (12.0, 0.0, 0.0),
            (12.0, 5.0, 9.0),
            (4.0, 5.0, 0.0),
            (4.0, 10.0, 4.0),
            (0.0, 10.0, 0.0),
        ]);
        let low = low_edge(&o, None).unwrap();
        let kinds = one_plane_kinds(&o, RoofShape::Shed, low);
        assert_eq!(
            (low, kinds[2], kinds[4]),
            (0, EdgeKind::High, EdgeKind::High)
        );
        assert!((auto_pitch(&o, &kinds, low).unwrap() - 0.2).abs() < 1e-12);
        // No high edge: a triangle that comes to a point opposite the low side.
        let o = outline(&[(0.0, 0.0, 2.0), (4.0, 0.0, 3.0), (2.0, 6.0, 3.0)]);
        let e = auto_pitch(&o, &one_plane_kinds(&o, RoofShape::Shed, 0), 0).unwrap_err();
        assert_eq!(e.code, codes::E_RANGE);
        assert!(e.message.contains("opposite"), "{e}");
    }

    #[test]
    fn a_ridge_takes_the_longest_side_nearest_to_x() {
        let (e, n) = (V2::new(1.0, 0.0), V2::new(0.0, 1.0));
        assert_eq!(default_ridge_dir(&[(n, 5.0), (e, 5.0)]), e);
        assert_eq!(default_ridge_dir(&[(e, 5.0), (n, 5.1)]), n);
        // Shorter by less than the tolerance is as long.
        assert_eq!(default_ridge_dir(&[(n, 5.0), (e, 5.0 - T_IN / 2.0)]), e);
    }

    #[test]
    fn a_percentage_break_is_of_the_half_span() {
        let spec = RoofSpec::new(RoofShape::Gambrel);
        let (s, b) = resolve_upper(&spec, 4.0).unwrap().unwrap();
        assert!((s - 7.0 / 12.0).abs() < 1e-15 && (b - 1.4).abs() < 1e-15);
        assert_eq!(
            resolve_upper(&RoofSpec::new(RoofShape::Gable), 4.0),
            Ok(None)
        );
    }
}
