//! Chimneys (8.2): the stack with its flue and cap, and its passage through floors and a roof (4.5, 6.8, test 13 of 6.11):
//! four contact faces and the volume cut at each. Every case is built in five poses, two of them turned 30 degrees.

mod structure_util;

use orbit_base::bundle::HostForm;
use orbit_core::diag::codes;
use orbit_core::ids::InstId;
use orbit_core::kernel::{Cell, ConvexRegion};
use orbit_core::kinds::roof::assembly::{tiles, top_region, under_region};
use orbit_core::kinds::roof::pieces::roof_parts;
use orbit_core::kinds::roof::shapes::{OutlineEdge, Pitch, RoofShape, RoofSpec};
use orbit_core::kinds::structure::{Chimney, Cover, Misfit};
use orbit_core::kinds::VoidRole;
use orbit_core::num::{Frame, Plane, V3};
use proptest::prelude::*;
use structure_util::*;

const STACK: InstId = InstId(1);

/// 1.2 m across and 0.8 m deep, from 0 to 8 m.
fn stack(f: &Frame, x: f64, y: f64) -> Chimney {
    Chimney {
        inst: STACK,
        frame: moved(f, x, y),
        width: 1.2,
        depth: 0.8,
        base: 0.0,
        top: 8.0,
        flue: 0.0,
        cap: 0.0,
    }
}

fn role(cells: &[Cell], role: &str) -> f64 {
    let own: Vec<Cell> = cells
        .iter()
        .filter(|c| &*c.tag.role == role)
        .cloned()
        .collect();
    volume(&own)
}

/// A shed roof over 0 to 8 by 0 to 6: its underside is `z0` high along y = 0 and rises by `s`; 300 mm thick plumb.
fn shed(f: &Frame, z0: f64, s: f64) -> (Vec<Cell>, Cover) {
    let plan = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)].map(|(x, y)| at(f, x, y));
    let mut plan = plan.to_vec();
    if f.is_reflection() {
        plan.reverse();
    }
    let (under, over) = (slope(f, z0, 0.0, s), slope(f, z0 + 0.3, 0.0, s));
    let cells = vec![Cell::between(&plan, &under.flipped(), &over).unwrap()];
    let cover = Cover::of_cells(InstId(12), &cells);
    (cells, cover)
}

#[test]
fn volumes_of_a_stack() {
    // The flue is a square shaft; the cap is the top course, the flue going on through it.
    for (flue, cap, of_stack, of_cap) in [
        (0.0, 0.0, 0.96 * 8.0, 0.0),
        (0.3, 0.0, (0.96 - 0.09) * 8.0, 0.0),
        (0.0, 0.2, 0.96 * 7.8, 0.96 * 0.2),
        (0.3, 0.2, (0.96 - 0.09) * 7.8, (0.96 - 0.09) * 0.2),
    ] {
        for f in poses() {
            let c = Chimney {
                flue,
                cap,
                ..stack(&f, 2.0, 3.0)
            };
            let cells = c.shell().unwrap();
            sound(&cells);
            close(role(&cells, "stack"), of_stack);
            close(role(&cells, "cap"), of_cap);
            close(volume(&cells), of_stack + of_cap);
            for (i, cell) in cells.iter().enumerate() {
                assert_eq!(
                    (cell.tag.inst, cell.tag.index, cell.parent),
                    (STACK, i as u32, i as u32)
                );
                assert_eq!(cell.tag.part, u16::from(&*cell.tag.role == "cap"));
            }
            // It passes as a full block, course by course, and all of the shell is in that.
            let passage = c.passage().unwrap();
            assert_eq!(passage.len(), if cap > 0.0 { 2 } else { 1 });
            close(volume(&passage), 0.96 * 8.0);
            for cell in &cells {
                let own = &passage[usize::from(cell.tag.part)];
                for p in &own.planes {
                    assert!(cell.extent(p.n).1 <= p.d + 1e-5);
                }
            }
        }
    }
}

#[test]
fn a_chimney_through_two_floors_and_a_roof() {
    for f in poses() {
        for (flue, cap) in [(0.0, 0.0), (0.3, 0.2)] {
            let c = Chimney {
                flue,
                cap,
                ..stack(&f, 3.0, 4.0)
            };
            let plan = rect(0.0, 0.0, 8.0, 6.0);
            let (first, over_first) = slab(10, &f, &plan, (2.45, 2.7));
            let (second, over_second) = slab(11, &f, &plan, (4.9, 5.2));
            // The underside is 6 + 0.5 · 4 = 7 m high over its middle, and the top 7.5 m at its far side.
            let (roof, over_roof) = shed(&f, 5.0, 0.5);
            let ground = slab(9, &f, &plan, (-0.25, 0.0)).1;
            let covers = [ground, over_first, over_second, over_roof];
            let claims = c.through(&covers).unwrap();
            let targets: Vec<InstId> = claims.iter().map(|c| c.target).collect();
            assert_eq!(targets, [InstId(10), InstId(11), InstId(12)]);
            let shell = c.shell().unwrap();
            for (claim, body, thick, whole) in [
                (&claims[0], &first, 0.25, 48.0 * 0.25),
                (&claims[1], &second, 0.3, 48.0 * 0.3),
                (&claims[2], &roof, 0.3, 48.0 * 0.3),
            ] {
                assert_eq!((claim.role, claim.face.clone()), (VoidRole::Passage, None));
                // One region, bounded to the chimney's own extent: the cap is above all three.
                assert_eq!(claim.region.len(), 1);
                let cut = cut_soundly(body, &claim.region);
                assert_eq!(cut.dropped, []);
                // The flue goes with it, or the floor would close it.
                close(removed(&cut), 0.96 * thick);
                close(volume(&cut.cells), whole - 0.96 * thick);
                apart(&shell, &cut.cells);
                let t = touching(&shell, &cut.cells);
                assert_eq!(t.len(), 4);
                for (n, area) in t {
                    // Across the slope each side is a parallelogram, as high as the roof is thick.
                    let wide = if n.dot(f.y).abs() > 0.5 { 1.2 } else { 0.8 };
                    within(n.z, 0.0, 1e-9);
                    close(area, wide * thick);
                }
            }
        }
    }
}

#[test]
fn a_chimney_through_the_ridge() {
    // Test 13 of 6.11, on a roof as the roof solver makes it: 8 by 6 m, 9 in 12 on a plate at 3 m, 250 mm thick.
    let edges: Vec<OutlineEdge> = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)]
        .map(|(x, y)| OutlineEdge::new(None, v(x, y), 3.0))
        .to_vec();
    let spec = RoofSpec {
        pitch: Some(Pitch::Slope(0.75)),
        ..RoofSpec::new(RoofShape::Gable)
    };
    let own = roof_parts(InstId(12), &edges, &spec)
        .unwrap()
        .remove(0)
        .part;
    // Plumb, 250 mm across a slope of 3 in 4 is 312.5 mm.
    let plumb = 0.25 * 1.25;
    for f in poses() {
        let part = own.placed(&f);
        let mut body: Vec<Cell> = Vec::new();
        for t in tiles(&part) {
            let surfaces = part.surfaces();
            for (i, piece) in surfaces.under_regions(&t) {
                let s = &surfaces.slopes[i];
                let cell =
                    Cell::between(&piece, &s.under_plane().flipped(), &s.top_plane()).unwrap();
                body.push(Cell {
                    parent: body.len() as u32,
                    ..cell
                });
            }
        }
        let cover = Cover {
            inst: InstId(12),
            under: tiles(&part)
                .iter()
                .map(|t| under_region(&part, t))
                .collect(),
            upto: tiles(&part).iter().map(|t| top_region(&part, t)).collect(),
        };
        let c = stack(&f, 4.0, 3.0);
        let plan = c.outline().unwrap();
        // The ridge is over its middle, at 3 + 0.75 · 3 m.
        let h = cover.underside(&plan).unwrap().unwrap();
        within(h.high, 5.25, 1e-5);
        within(h.low, 5.25 - 0.4 * 0.75, 1e-5);
        let claims = c.through(&[cover]).unwrap();
        assert_eq!(claims.len(), 1);
        let cut = cut_soundly(&body, &claims[0].region);
        close(removed(&cut), 0.96 * plumb);
        close(volume(&body) - volume(&cut.cells), 0.96 * plumb);
        // Cells of both slopes are cut.
        assert_eq!(cut.removed[0].cells.len(), 2);
        let shell = c.shell().unwrap();
        apart(&shell, &cut.cells);
        let t = touching(&shell, &cut.cells);
        assert_eq!(t.len(), 4);
        for (n, area) in t {
            let wide = if n.dot(f.y).abs() > 0.5 { 1.2 } else { 0.8 };
            close(area, wide * plumb);
        }
    }
}

#[test]
fn at_the_edge_of_a_floor_it_leaves_a_notch() {
    for f in poses() {
        let (body, cover) = slab(10, &f, &rect(0.0, 0.0, 8.0, 6.0), (2.45, 2.7));
        // Centred on the slab's south edge: half of its depth is in.
        let c = stack(&f, 4.0, 0.0);
        let claims = c.through(&[cover]).unwrap();
        let cut = cut_soundly(&body, &claims[0].region);
        close(removed(&cut), 1.2 * 0.4 * 0.25);
        let t = touching(&c.shell().unwrap(), &cut.cells);
        assert_eq!(t.len(), 3);
        close(t.iter().map(|t| t.1).sum(), (1.2 + 0.4 + 0.4) * 0.25);
    }
}

#[test]
fn a_chimney_that_misses_a_cover_claims_nothing() {
    let f = Frame::WORLD;
    let plan = rect(0.0, 0.0, 8.0, 6.0);
    let over = |z: (f64, f64)| slab(10, &f, &plan, z).1;
    // Beside it, below its top, and ending in it: a chimney keeps its stated top, and C1 refutes what it runs into.
    for (c, z) in [
        (stack(&f, 20.0, 3.0), (2.45, 2.7)),
        (stack(&f, 4.0, 3.0), (8.0, 8.3)),
        (stack(&f, 4.0, 3.0), (7.8, 8.1)),
        (stack(&f, 4.0, 3.0), (-0.3, 0.0)),
    ] {
        assert_eq!(c.through(&[over(z)]), Ok(Vec::new()));
        close(volume(&c.shell().unwrap()), 0.96 * 8.0);
    }
}

#[test]
fn a_cap_in_the_roof_is_claimed_apart_from_the_stack() {
    // The checker bounds a removed cell by one shell cell, so a cut across the joint must be two regions.
    let f = Frame::WORLD;
    let (body, cover) = slab(10, &f, &rect(0.0, 0.0, 8.0, 6.0), (7.0, 7.5));
    let c = Chimney {
        cap: 0.7,
        ..stack(&f, 4.0, 3.0)
    };
    let claims = c.through(&[cover]).unwrap();
    assert_eq!(claims[0].region.len(), 2);
    let cut = cut_soundly(&body, &claims[0].region);
    let taken: Vec<f64> = cut.removed.iter().map(|r| r.volume()).collect();
    close(taken[0], 0.96 * 0.3);
    close(taken[1], 0.96 * 0.2);
}

#[test]
fn what_is_no_chimney() {
    let c = stack(&Frame::WORLD, 0.0, 0.0);
    for (c, code) in [
        (
            Chimney {
                top: 0.0,
                ..c.clone()
            },
            codes::E_RANGE,
        ),
        (
            Chimney {
                cap: 8.0,
                ..c.clone()
            },
            codes::E_RANGE,
        ),
        (
            Chimney {
                flue: 0.8,
                ..c.clone()
            },
            codes::E_RANGE,
        ),
        (
            Chimney {
                flue: 0.0005,
                ..c.clone()
            },
            codes::E_THIN,
        ),
        (
            Chimney {
                width: 0.0,
                ..c.clone()
            },
            codes::E_THIN,
        ),
        (
            Chimney {
                cap: 0.0001,
                ..c.clone()
            },
            codes::E_THIN,
        ),
    ] {
        let e = c.shell().unwrap_err();
        assert_eq!(e.diag(STACK, "stack").code, code, "{e:?}");
    }
    let wide = Chimney { flue: 0.8, ..c }.shell().unwrap_err();
    assert!(matches!(wide, Misfit::Flue { most, .. } if most < 0.8));
}

#[test]
fn its_sides_host_a_hearth() {
    for f in poses() {
        let c = Chimney {
            base: 0.5,
            ..stack(&f, 2.0, 1.0)
        };
        for (name, n, out, wide) in [
            ("front", V3::Y, 0.4, 1.2),
            ("back", -V3::Y, 0.4, 1.2),
            ("right", V3::X, 0.6, 0.8),
            ("left", -V3::X, 0.6, 0.8),
        ] {
            let a = c.anchor(name).unwrap().unwrap();
            assert!((a.frame.z - f.vector(n)).length() < 1e-9, "{name}");
            let from = a.frame.origin - f.point(V3::new(2.0, 1.0, 0.5));
            within(from.dot(a.frame.z), out, 1e-9);
            within(a.extent.x, wide, 1e-9);
            within(a.extent.y, 7.5, 1e-9);
            // The opposite side is parallel, this far behind.
            assert_eq!(
                a.host,
                HostForm::Slab {
                    thickness: 2.0 * out
                }
            );
        }
        for n in c.anchor_names().unwrap() {
            let a = c.anchor(&n).unwrap().unwrap();
            assert_eq!(
                a.host == HostForm::None,
                !["front", "back", "left", "right"].contains(&&*n)
            );
        }
        assert_eq!(c.anchor("south"), Ok(None));
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 150, failure_persistence: None, ..ProptestConfig::default() })]

    /// Through a sloping roof the hole is the plan of the stack times the roof's plumb thickness, whatever the slope and
    /// however the stack is turned on it.
    #[test]
    fn the_hole_in_a_roof(
        turn in 0.0f64..6.3, by in 0.0f64..6.3, s in 0.0f64..1.5, w in 0.2f64..1.5, d in 0.2f64..1.5, flue in prop_oneof![Just(0.0), 0.01f64..0.15],
    ) {
        let f = frame(5.0, -3.0, turn, false);
        let (roof, cover) = shed(&f, 2.0, s);
        let c = Chimney {
            frame: f.compose(&frame(4.0, 3.0, by, false)),
            width: w,
            depth: d,
            top: 14.0,
            flue,
            ..stack(&f, 0.0, 0.0)
        };
        let claims = c.through(&[cover]).unwrap();
        let cut = cut_soundly(&roof, &claims[0].region);
        within(removed(&cut), w * d * 0.3, 1e-4);
        let shell = c.shell().unwrap();
        apart(&shell, &cut.cells);
        let t = touching(&shell, &cut.cells);
        prop_assert_eq!(t.len(), 4);
        within(t.iter().map(|t| t.1).sum(), 2.0 * (w + d) * 0.3, 1e-3);
    }
}

#[test]
fn a_cover_of_cells_closes_under_every_underside() {
    // A cell with two undersides, a gable upside down: what is below either is under it.
    let f = Frame::WORLD;
    let sides = [
        (V3::X, 1.0),
        (-V3::X, 1.0),
        (V3::Y, 1.0),
        (-V3::Y, 1.0),
        (V3::Z, 3.0),
    ];
    let mut planes: Vec<Plane> = sides.iter().map(|(n, d)| Plane { n: *n, d: *d }).collect();
    planes.push(slope(&f, 1.0, 0.5, 0.0).flipped());
    planes.push(slope(&f, 1.0, -0.5, 0.0).flipped());
    let cell = Cell::from_planes(&planes).unwrap();
    let cover = Cover::of_cells(InstId(10), &[cell]);
    assert_eq!((cover.under.len(), cover.upto.len()), (2, 1));
    let h = cover
        .underside(&rect(-1.0, -1.0, 2.0, 2.0))
        .unwrap()
        .unwrap();
    assert_eq!((h.high, h.whole), (1.5, true));
    // Lowest where the two meet, over the middle.
    within(h.low, 1.0, 1e-6);
    let top = cover.surface(&rect(-0.5, -0.5, 1.0, 1.0)).unwrap().unwrap();
    assert_eq!((top.low, top.high), (3.0, 3.0));
    let _: &ConvexRegion = &cover.upto[0];
}
