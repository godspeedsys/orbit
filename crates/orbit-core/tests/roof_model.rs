//! The assemblies the joined-roof tests share: model B's cross gable (9.7) and its variants, in feet.
#![allow(dead_code)]

#[path = "roof_util.rs"]
pub mod roof_util;
pub use roof_util::*;

use orbit_core::diag::codes;
use orbit_core::kinds::roof::assembly::{seams, trimmed_under};
use orbit_core::kinds::roof::layout::{assemble, height, Assembled, RoofMember};
use orbit_core::kinds::roof::part::{shell_at, RoofError};
use orbit_core::kinds::roof::shapes::{OutlineEdge, Pitch, RoofShape, RoofSpec};
use orbit_core::kinds::{EdgeKind, RoofFace, RoofLayout, RoofPart};
use orbit_core::num::T_IN;
use orbit_core::{InstId, V2};

pub const FT: f64 = 0.3048;
pub const MAIN: InstId = InstId(1);
pub const WING: InstId = InstId(2);

/// The wing of model B with everything the cases vary, lengths in feet.
#[derive(Clone, Copy, Debug)]
pub struct Wing {
    pub pitch: f64,
    pub thickness: f64,
    pub plate: f64,
    pub west: f64,
    pub width: f64,
    pub proud: f64,
}

pub const MODEL_B: Wing = Wing {
    pitch: 1.0,
    thickness: 10.0 / 12.0,
    plate: 18.0,
    west: 6.0,
    width: 14.0,
    proud: 4.0,
};

fn gable(pitch: f64, thickness: f64, ridge: V2) -> RoofSpec {
    RoofSpec {
        pitch: Some(Pitch::Slope(pitch)),
        ridge_dir: Some(ridge),
        overhang: Some(FT),
        thickness: thickness * FT,
        ..RoofSpec::new(RoofShape::Gable)
    }
}

/// `roof big on main { shape: gable, pitch: 10:12, ridge_dir: east }` over 34 ft by 26 ft, plate 18 ft.
pub fn big() -> RoofMember {
    RoofMember::new(
        MAIN,
        "big",
        rect(34.0 * FT, 26.0 * FT, 18.0 * FT),
        gable(10.0 / 12.0, 10.0 / 12.0, v(1.0, 0.0)),
    )
}

/// The wing's walls: three sides, closed along the main wall by an edge of the given kind.
pub fn bay(w: &Wing, closing: EdgeKind) -> Vec<OutlineEdge> {
    let (x0, x1, y) = (w.west * FT, (w.west + w.width) * FT, -w.proud * FT);
    let mut o = labelled(
        &[(x0, 0.0), (x0, y), (x1, y), (x1, 0.0)],
        &["near", "outer", "far", "closing"],
        w.plate * FT,
    );
    o[3].label = None;
    o[3].set.kind = Some(closing);
    o
}

/// `roof front on bay joins big { shape: gable, ridge_dir: north }`.
pub fn front(w: &Wing) -> RoofMember {
    RoofMember {
        joins: Some(MAIN),
        ..RoofMember::new(
            WING,
            "front",
            bay(w, EdgeKind::Open),
            gable(w.pitch, w.thickness, v(0.0, 1.0)),
        )
    }
}

pub fn cross_gable(w: &Wing) -> Assembled {
    built(&[big(), front(w)])
}

#[track_caller]
pub fn built(members: &[RoofMember]) -> Assembled {
    match assemble(members) {
        Ok(a) => a,
        Err(e) => panic!("{e}"),
    }
}

#[track_caller]
pub fn refused_as(members: &[RoofMember], code: &str) -> RoofError {
    match assemble(members) {
        Ok(_) => panic!("a layout where {code} was expected"),
        Err(e) => {
            assert_eq!(e.code, code, "{e}");
            assert!(codes::ALL.contains(&e.code));
            e
        }
    }
}

/// `[U, Tt]` over a plan point, all in feet.
#[track_caller]
pub fn at_ft(parts: &[RoofPart], x: f64, y: f64) -> (f64, f64) {
    let (u, t) = shell_at(parts, v(x * FT, y * FT)).expect("the point is under the roof");
    (u / FT, t / FT)
}

/// How far the footprint of the wing runs into the main one, in feet.
pub fn extension_ft(l: &RoofLayout) -> f64 {
    let wing = l.parts.iter().find(|p| p.roof == WING).expect("the wing");
    wing.footprint.iter().map(|q| q.y).fold(f64::MIN, f64::max) / FT
}

pub fn footprints(parts: &[RoofPart]) -> Vec<Vec<V2>> {
    parts.iter().map(|p| p.footprint.clone()).collect()
}

/// What every finished assembly has to satisfy, whatever it is made of:
/// the trimmed faces cover the extended footprints once and are the surface `Tt`; the undersides likewise are `U`; the
/// outputs are the extremes of the surface; the outline holds the footprints and nothing else.
#[track_caller]
pub fn consistent(l: &RoofLayout) {
    let all: Vec<V2> = l.outline.pts.clone();
    assert!(area(&all) > 0.0);
    let unders = trimmed_under(&l.parts);
    let on = |plan: &[Vec<V2>], q: V2| plan.iter().filter(|p| in_polygon(p, q)).count();
    // A part covers what lies within T_IN of it, so that near the edge there may be a roof and no face.
    let edge = |plan: &[Vec<V2>], q: V2| plan.iter().any(|p| to_boundary(p, q) < 2.0 * T_IN);
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for q in samples(&all, 0.7, 45) {
        let shell = shell_at(&l.parts, q);
        let holds = l.parts.iter().any(|p| in_polygon(&p.footprint, q));
        if to_boundary(&all, q) > 1e-6 {
            assert_eq!(in_polygon(&all, q), holds, "the outline at {q:?}");
        }
        if l.faces.iter().any(|f| edge(&f.plan, q)) || unders.iter().any(|t| edge(&t.plan, q)) {
            continue;
        }
        if let Some((_, t)) = shell {
            (lo, hi) = (lo.min(t), hi.max(t));
        }
        let tops: Vec<&RoofFace> = l.faces.iter().filter(|f| on(&f.plan, q) > 0).collect();
        let under: Vec<_> = unders.iter().filter(|t| on(&t.plan, q) > 0).collect();
        match shell {
            None => assert!(tops.is_empty() && under.is_empty(), "roof at {q:?}"),
            Some((u, t)) => {
                assert_eq!((tops.len(), under.len()), (1, 1), "faces at {q:?}");
                close(height(tops[0], q), t);
                let s = l.parts[under[0].part].surfaces();
                close(s.slopes[under[0].slope].under(q), u);
                assert_eq!(on(&tops[0].plan, q), 1, "a face covers {q:?} twice");
            }
        }
    }
    assert!(
        l.ridge >= hi - 1e-9 && l.eave <= lo + 1e-9,
        "{lo} to {hi} is seen, {} to {} is given",
        l.eave,
        l.ridge
    );
    for f in &l.faces {
        for q in f.plan.iter().flatten() {
            let z = height(f, *q);
            assert!(z <= l.ridge + 1e-9 && z >= l.eave - 1e-9);
        }
    }
}

/// No way into the attic and no step in the top: every seam between parts is a crease.
#[track_caller]
pub fn creased(parts: &[RoofPart]) {
    let s = seams(parts);
    assert!(s.cliffs.is_empty() && s.steps.is_empty(), "{s:?}");
}
