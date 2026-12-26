//! Walls under the roofs the roof package builds (6.6, 6.11), and a skylight in one of them (6.8).

#[path = "roof_model.rs"]
mod roof_model;
mod wall_util;

use std::sync::Arc;

use orbit_core::diag::codes;
use orbit_core::eval::{Anchor, HostForm};
use orbit_core::kernel::{Cell, ConvexRegion};
use orbit_core::kinds::opening::{SkylightSpec, Tall, Up, WindowSpec};
use orbit_core::kinds::roof::assembly::{tiles, under_region};
use orbit_core::kinds::roof::layout::RoofMember;
use orbit_core::kinds::roof::shapes::RoofShape;
use orbit_core::kinds::roof::skylight::{face_extent, InTheWay};
use orbit_core::kinds::{AnchorClass, RoofPart};
use orbit_core::value::FacePos;
use orbit_core::{Frame, Plane, RES, V2, V3};
use roof_model::{cross_gable, FT, MAIN, MODEL_B};
use wall_util::openings::*;
use wall_util::solids::*;
use wall_util::*;

fn turn(degrees: f64) -> Frame {
    let x = turned(v(1.0, 0.0), degrees);
    Frame {
        origin: V3::ZERO,
        x: x.with_z(0.0),
        y: x.perp().with_z(0.0),
        z: V3::Z,
    }
}

fn covers(parts: &[RoofPart], degrees: f64) -> Vec<ConvexRegion> {
    let placed: Vec<RoofPart> = parts.iter().map(|p| p.placed(&turn(degrees))).collect();
    let of = |p: &RoofPart| -> Vec<ConvexRegion> {
        tiles(p).iter().map(|t| under_region(p, t)).collect()
    };
    placed.iter().flat_map(of).collect()
}

/// How high some cells stand over a place in the plan as written.
fn stands(cells: &[Cell], q: V2, degrees: f64) -> f64 {
    let q = turned(q, degrees);
    let mut out = f64::NEG_INFINITY;
    for c in cells {
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        for p in &c.planes {
            let off = p.d - p.n.xy().dot(q);
            if p.n.z.abs() < 1e-9 {
                high = if off < 0.0 { f64::NEG_INFINITY } else { high };
            } else if p.n.z > 0.0 {
                high = high.min(off / p.n.z);
            } else {
                low = low.max(off / p.n.z);
            }
        }
        if high > low {
            out = out.max(high);
        }
    }
    out
}

/// Every wall is as high as the underside over it, at points all over its plan.
#[track_caller]
fn follow(b: &Built, wall: usize, parts: &[RoofPart]) {
    let cells = b.cells(wall);
    let mut tried = 0;
    for strip in &plan(&b.walls).walls[wall].member.segs {
        let [ra, rb, lb, la] = strip.strip[..] else {
            panic!()
        };
        for i in 1..24 {
            for t in [0.1, 0.5, 0.9] {
                let along = f64::from(i) / 24.0;
                let q = (ra + (rb - ra) * along) * (1.0 - t) + (la + (lb - la) * along) * t;
                within(
                    stands(&cells, q, b.plan.degrees),
                    roof_model::under(parts, q.x, q.y),
                    8.0 * RES,
                );
                tried += 1;
            }
        }
    }
    assert!(tried > 200);
}

/// 6.11 case 1, and Model A with its west window.
#[test]
fn the_shell_of_model_a() {
    let roof = roof_model::part(
        &roof_model::rect(8.0, 6.0, 3.6),
        &roof_model::spec(RoofShape::Gable, 0.75),
    );
    let parts = [roof];
    for degrees in [0.0, 30.0] {
        let house = along(rect(8.0, 6.0), 0.2).from_to(0.0, 3.6);
        let b = build_under(&[house], &covers(&parts, degrees), degrees);
        follow(&b, 0, &parts);
        for i in 0..4 {
            b.one(0, i);
        }
        within(b.solids[0].volume(), 2.0 * (5.732 + 5.524), 1e-4);
        assert!(b.solids[0].partial.is_empty());
        // All of the windows and the door of the model, laid one after the other.
        let mut voids = Vec::new();
        let (l, r, c) = (FacePos::Left(1.0), FacePos::Right(1.0), FacePos::Center);
        let usual = |at| WindowSpec::at(at);
        let windows = [
            ("south", usual(&l)),
            ("south", usual(&r)),
            (
                "north",
                WindowSpec {
                    width: 1.8,
                    ..usual(&c)
                },
            ),
            ("east", usual(&c)),
            (
                "west",
                WindowSpec {
                    sill: Some(Up::Elev(3.6)),
                    width: 0.9,
                    tall: Tall::Height(1.1),
                    ..usual(&c)
                },
            ),
        ];
        let door = orbit_core::kinds::opening::DoorSpec::at(&c);
        let south = Wallside::new(&b, 0, "south");
        let laid = south
            .lay(&voids, "door", |h| door.void(h, guest_id(9)))
            .unwrap();
        let guest = door.build(&laid, &materials()).unwrap();
        let mut guests = vec![(laid.clone(), guest)];
        voids.push(laid);
        for (i, (face, w)) in windows.iter().enumerate() {
            let side = Wallside::new(&b, 0, face);
            let laid = side
                .lay(&voids, "window", |h| w.void(h, guest_id(i)))
                .unwrap();
            guests.push((laid.clone(), w.build(&laid, &materials()).unwrap()));
            voids.push(laid);
        }
        let body = cut(&b.cells(0), &voids).body;
        let gone = 1.02 * 2.16 + 3.0 * 1.44 + 1.8 * 1.2 + 0.9 * 1.1;
        within(volume(&body), 2.0 * (5.732 + 5.524) - 0.2 * gone, 2e-4);
        for (void, guest) in &guests {
            sits(void, guest, &body);
            fills(void, guest, void.margins);
            surrounded(void, &body, void.margins);
        }
    }
}

/// 6.11, model B: a wing as tall as its host joins it. "The host's wall beneath the wing roof rises to the higher of the two
/// undersides."
#[test]
fn the_walls_of_a_cross_gable_rise_to_the_higher_underside() {
    let layout = cross_gable(&MODEL_B).layout;
    let ft = |x: f64| x * FT;
    let main = along(rect(ft(34.0), ft(26.0)), ft(8.0 / 12.0)).from_to(0.0, ft(18.0));
    let bay = wall(
        &[
            (ft(6.0), 0.0),
            (ft(6.0), ft(-4.0)),
            (ft(20.0), ft(-4.0)),
            (ft(20.0), 0.0),
        ],
        ft(8.0 / 12.0),
    )
    .just(orbit_core::kinds::wall::members::Justify::Outside)
    .from_to(0.0, ft(18.0));
    for degrees in [0.0, 30.0] {
        let cover = covers(&layout.parts, degrees);
        assert!(cover.len() > 1);
        let b = build_under(&[main.clone(), bay.clone()], &cover, degrees);
        for i in 0..2 {
            follow(&b, i, &layout.parts);
            assert!(b.solids[i].partial.is_empty());
        }
        // The wing's ridge is 7 ft in at 12:12 over its plate, and its front wall a pentagon under it.
        let front = b.one(1, 1);
        assert_eq!(front.verts.len(), 10);
        within(front.aabb().max.z, ft(25.0), 1e-5);
    }
}

/// A plate as thick as the roof, in the plane of one of its slopes.
fn slope(plane: &Plane, thickness: f64, frame: &Frame) -> Cell {
    let side = |a: V3, d: f64| Plane::through(frame.point(a * d), frame.vector(a));
    let back = Plane {
        n: -plane.n,
        d: thickness - plane.d,
    };
    let u = [side(V3::X, 12.0), side(-V3::X, 2.0)];
    let v = [side(V3::Y, 5.0), side(-V3::Y, 0.5)];
    Cell::from_planes(&[[*plane, back], u, v].concat()).unwrap()
}

#[test]
fn a_skylight_goes_through_the_roof_along_its_normal() {
    let layout = roof_model::built(&[RoofMember::new(
        MAIN,
        "r",
        roof_model::rect(10.0, 8.0, 3.0),
        roof_model::spec(RoofShape::Gable, 0.75),
    )])
    .layout;
    let thickness = layout.parts[0].thickness;
    for label in ["south", "north"] {
        let plane = layout
            .faces
            .iter()
            .find(|f| f.label.as_deref() == Some(label))
            .unwrap();
        let side = Wallside {
            face: Anchor {
                name: label.into(),
                class: AnchorClass::Face,
                owner: MAIN,
                frame: plane.frame,
                extent: face_extent(&layout, plane).unwrap(),
                host: HostForm::Sloped {
                    thickness,
                    lean: thickness * 0.75,
                },
            },
            reversed: false,
            mirrored: false,
            cells: vec![slope(&plane.plane, thickness, &plane.frame)],
            joined: Vec::new(),
        };
        let lay = |at: &FacePos, curb| {
            let spec = SkylightSpec {
                curb,
                ..SkylightSpec::at(at)
            };
            let void = side.lay(&[], "skylight", |h| {
                spec.void(h, guest_id(0), &layout, plane, &InTheWay::default())
            })?;
            let guest = spec.build(&void, &materials())?;
            Ok::<_, orbit_core::kinds::opening::Refusal>((void, guest))
        };
        let up = |v, percent| FacePos::Uv(Arc::new(FacePos::Center), v, percent);
        for curb in [0.0, 0.15] {
            let (void, guest) = lay(&up(0.5, true), curb).unwrap();
            // In the middle of a slope that is 4 m deep in plan, at 9:12.
            close((void.v[0] + void.v[1]) / 2.0, 4.0 * 1.25 / 2.0);
            close(void.rough_width(), 0.78);
            close(void.rough_height(), 1.18);
            let done = cut(&side.cells, &[void.clone()]);
            within(volume(&done.removed[0]), 0.78 * 1.18 * thickness, 1e-5);
            surrounded(&void, &done.body, [0.1; 4]);
            fills(&void, &guest, [0.1; 4]);
            sits(&void, &guest, &done.body);
            let [u, v, z] = local(&void, &role(&guest, "glass")[0]);
            within(u[1] - u[0], 0.68, 1e-5);
            within(v[1] - v[0], 1.08, 1e-5);
            within(z[1], curb - 0.01, 1e-5);
        }
        // Across the ridge, and without a height.
        let e = lay(&up(4.8, false), 0.0).unwrap_err();
        assert_eq!(e.code, codes::E_SKYLIGHT_OFF_FACE);
        assert_eq!(lay(&FacePos::Center, 0.0).unwrap_err().code, codes::E_RANGE);
    }
}
