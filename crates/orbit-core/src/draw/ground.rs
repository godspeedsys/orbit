//! Work package: Drawings. What a drawing shows of the ground that is no solid: the lot with its setback on a site plan (8.4,
//! 13.2), and the line at `document.ground` where the model has no site (13.5).
//!
//! A `Feature::Line` names a lot by its row in the bundle's `lines`: those of the lots follow the levels, in the order of
//! `DrawModel.lots`.

use orbit_base::draw::{Feature, Pen, Prim2};
use orbit_base::units::UnitPolicy;

use crate::draw::dims::{printed, TIER_MM};
use crate::draw::source::DrawModel;
use crate::draw::view::{View, ViewDef, ViewKind};
use crate::kernel::poly::pairs;
use crate::num::{Rect2, MIN_FEATURE, V2, V3};
use crate::value::Path2;

/// "The `lot` boundary and setback with their dimensions" of a site plan (13.2): the boundary as a chain line with the
/// length of each side outside it, the setback dashed, with its width in the middle of the longest side.
pub(crate) fn lots(
    model: &DrawModel,
    def: &ViewDef,
    view: &View,
    units: &UnitPolicy,
) -> Vec<Prim2> {
    if def.kind != ViewKind::SitePlan {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (i, (inst, outline)) in model.lots.iter().enumerate() {
        if model.is_hidden(*inst) || !model.selects(&def.show, *inst) {
            continue;
        }
        let path = Path2 {
            pts: outline.clone(),
            closed: true,
            ..Path2::default()
        };
        // One that is no outline has been reported where it was evaluated.
        let Ok(inside) = path.normalise() else {
            continue;
        };
        let line = |pts: &[V2], pen: Pen| {
            let clipped = view.extent.clip_line(pts, true).into_iter();
            let src = *inst;
            clipped.map(move |(pts, closed)| Prim2::Polyline {
                pts,
                closed,
                pen,
                src,
            })
        };
        out.extend(line(&inside.pts, Pen::Center));
        let formats = || [Some(units.primary), units.secondary].into_iter().flatten();
        let dim = |a: V2, b: V2, ends: (Feature, Feature), line: f64| {
            let length = (b - a).length();
            let is_in = view.extent.holds(a) && view.extent.holds(b);
            let axis = (b - a).normalized().filter(|_| is_in)?;
            Some(Prim2::Dim {
                a,
                b,
                ends,
                axis: axis.with_z(0.0),
                line,
                values: formats()
                    .map(|by| printed(by.quanta(length), &by))
                    .collect(),
                chain: None,
                src: *inst,
            })
        };
        // The corners are counted as they were written, whichever way round that is.
        let clockwise = pairs(outline)
            .map(|(a, b)| a.cross(b))
            .sum::<f64>()
            .is_sign_negative();
        let away = if clockwise { TIER_MM } else { -TIER_MM };
        let row = (model.levels.len() + i) as u32;
        let count = outline.len().max(1);
        for (k, (a, b)) in pairs(outline).enumerate() {
            let corner = |k: usize| Feature::Line(row, (k % count) as u32);
            if (b - a).length() > MIN_FEATURE {
                out.extend(dim(a, b, (corner(k), corner(k + 1)), away));
            }
        }

        let Some(setback) = model.setbacks.get(inst).copied().filter(|d| *d > 0.0) else {
            continue;
        };
        // A setback that leaves nothing has no line.
        let Ok(line_in) = inside.offset(setback) else {
            continue;
        };
        out.extend(line(&line_in.pts, Pen::Hidden));
        let length = |(a, b): &(V2, V2)| (*b - *a).length();
        let longest = pairs(&inside.pts).fold(None, |best: Option<(V2, V2)>, s| {
            let is_longer = best.is_none_or(|b| length(&s) > length(&b) + MIN_FEATURE);
            if is_longer {
                Some(s)
            } else {
                best
            }
        });
        if let Some((a, b)) = longest {
            let from = (a + b) * 0.5;
            let to = from + (b - a).perp() * (setback / (b - a).length().max(MIN_FEATURE));
            let stated = |p: V2| Feature::Nominal(p.with_z(0.0), *inst);
            out.extend(dim(from, to, (stated(from), stated(to)), 0.0));
        }
    }
    out
}

/// "Elevations and sections carry a ground line (13.2, or a line at `document.ground` when there is no site)" (13.5). In a
/// section it runs on either side of what is cut.
pub(crate) fn line(model: &DrawModel, def: &ViewDef, view: &View, drawn: &[Prim2]) -> Vec<Prim2> {
    let is_cut = match def.kind {
        ViewKind::Elevation { .. } => false,
        ViewKind::Section { .. } => true,
        _ => return Vec::new(),
    };
    let mut cells = model.bodies.iter().flat_map(|b| &b.cells);
    if cells.any(|c| model.is_site(c.tag.inst)) || view.extent.path.is_empty() {
        return Vec::new();
    }
    let y = view.project(V3::new(0.0, 0.0, model.document.ground)).y;
    if !y.is_finite() {
        return Vec::new();
    }
    let frame = Rect2::from_points(view.extent.path.iter().copied());
    let cut = drawn.iter().filter_map(|p| match p {
        Prim2::Region {
            outer,
            poche: Some(_),
            ..
        } => Some(Rect2::from_points(outer.iter().copied())),
        _ => None,
    });
    let cut = cut.fold(Rect2::EMPTY, |all, r| all.union(&r));
    let spans = if is_cut && !cut.is_empty() {
        vec![(frame.min.x, cut.min.x), (cut.max.x, frame.max.x)]
    } else {
        vec![(frame.min.x, frame.max.x)]
    };
    let lines = spans.into_iter().filter(|(a, b)| b - a > MIN_FEATURE);
    let lines = lines.flat_map(|(a, b)| {
        view.extent
            .clip_line(&[V2::new(a, y), V2::new(b, y)], false)
    });
    lines
        .map(|(pts, closed)| Prim2::Polyline {
            pts,
            closed,
            pen: Pen::Cut,
            src: def.inst,
        })
        .collect()
}
