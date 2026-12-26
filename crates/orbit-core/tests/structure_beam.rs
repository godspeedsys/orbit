//! Beams (8.2): spans between points and faces, bearing and pockets (4.5 rule 5), and beams between columns. Every case is
//! built in five poses, two of them turned 30 degrees.

mod structure_util;

use orbit_base::bundle::HostForm;
use orbit_core::diag::codes;
use orbit_core::ids::InstId;
use orbit_core::kernel::Cell;
use orbit_core::kinds::site::{yielding, Ground, InGround, Nature, SiteMass};
use orbit_core::kinds::structure::{level_top, Beam, BeamEnd, Column, Misfit, Section};
use orbit_core::kinds::{AnchorClass, VoidRole};
use orbit_core::num::{Frame, Plane, V3};
use orbit_core::units::UnitSystem::Metric;
use proptest::prelude::*;
use structure_util::*;

const BEAM: InstId = InstId(1);
const WALL: InstId = InstId(20);

/// 100 by 200 mm, its underside at 2 m.
fn beam(f: &Frame, from: BeamEnd, to: BeamEnd) -> Beam {
    Beam {
        inst: BEAM,
        from,
        to,
        section: (0.1, 0.2),
        base: 2.0,
        bear: 0.0,
        mirrored: f.is_reflection(),
    }
}

fn points(f: &Frame, a: (f64, f64), b: (f64, f64)) -> Beam {
    beam(
        f,
        BeamEnd::point(at(f, a.0, a.1)),
        BeamEnd::point(at(f, b.0, b.1)),
    )
}

/// The end at (x, y) on the plane through it whose normal, along the pose's axes, is `n`.
fn on_face(f: &Frame, owner: InstId, (x, y): (f64, f64), n: (f64, f64)) -> BeamEnd {
    let n = f.vector(V3::new(n.0, n.1, 0.0));
    BeamEnd {
        at: at(f, x, y),
        face: Some((
            owner,
            Plane::through(f.point(V3::new(x, y, 0.0)), n / n.length()),
        )),
    }
}

fn shell(b: &Beam) -> Vec<Cell> {
    let cells = b.shell().unwrap();
    sound(&cells);
    assert_eq!(cells.len(), 1);
    assert_eq!((cells[0].tag.inst, &*cells[0].tag.role), (BEAM, "beam"));
    cells
}

#[test]
fn from_point_to_point() {
    for f in poses() {
        for (bear, whole) in [(0.0, 5.0), (0.15, 5.3)] {
            let b = Beam {
                bear,
                ..points(&f, (1.0, 1.0), (4.0, 5.0))
            };
            let cells = shell(&b);
            close(volume(&cells), 0.1 * 0.2 * whole);
            within(b.length(), 5.0, 1e-9);
            within(b.top(), 2.2, 1e-12);
            let (low, high) = cells[0].extent(V3::Z);
            within(low, 2.0, 1e-6);
            within(high, 2.2, 1e-6);
            // The ends are square, `bear` past the points.
            let along = b.frame().unwrap().y;
            let (near, far) = cells[0].extent(along);
            let from = along.dot(f.point(V3::new(1.0, 1.0, 0.0)));
            within(near - from, -bear, 1e-5);
            within(far - from, 5.0 + bear, 1e-5);
        }
    }
}

#[test]
fn a_beam_between_two_columns() {
    // Columns 300 mm square at x = 0 and x = 4, 2.45 m high; the beam from face to face, its top level with theirs.
    for f in poses() {
        let columns: Vec<Column> = [0.0, 4.0]
            .iter()
            .zip(30..)
            .map(|(x, inst)| Column {
                inst: InstId(inst),
                frame: moved(&f, *x, 1.0),
                section: Section::Rect(0.3, 0.3),
                base: 0.0,
                top: Some(2.45),
            })
            .collect();
        let solids: Vec<Vec<Cell>> = columns
            .iter()
            .map(|c| c.raise(&[], Metric).unwrap().cells)
            .collect();
        let right = columns[0].anchor("right", 2.45).unwrap().unwrap();
        let left = columns[1].anchor("left", 2.45).unwrap().unwrap();
        let b = Beam {
            base: Beam::hung(2.45, (0.1, 0.2)),
            ..beam(
                &f,
                BeamEnd::on(&right, at(&f, 0.15, 1.0)),
                BeamEnd::on(&left, at(&f, 3.85, 1.0)),
            )
        };
        let cells = shell(&b);
        close(volume(&cells), 0.1 * 0.2 * 3.7);
        for s in &solids {
            apart(&cells, s);
            let t = touching(&cells, s);
            assert_eq!(t.len(), 1);
            within(t[0].1, 0.02, 1e-5);
        }
        assert_eq!(b.pockets(|_| false), Ok(Vec::new()));

        // The other way to say it: on their tops, from centre to centre, and out to their far sides.
        let b = Beam {
            base: 2.45,
            bear: 0.15,
            ..points(&f, (0.0, 1.0), (4.0, 1.0))
        };
        let cells = shell(&b);
        close(volume(&cells), 0.1 * 0.2 * 4.3);
        for s in &solids {
            apart(&cells, s);
            let t = touching(&cells, s);
            assert_eq!(t.len(), 1);
            assert!((t[0].0 + V3::Z).length() < 1e-9);
            within(t[0].1, 0.1 * 0.3, 1e-5);
        }
    }
}

#[test]
fn a_beam_carries_what_it_is_under() {
    for f in poses() {
        let (body, cover) = slab(10, &f, &rect(0.0, 0.0, 8.0, 6.0), (2.45, 2.7));
        let b = points(&f, (1.0, 1.0), (7.0, 1.0));
        let top = level_top(&b.outline().unwrap(), &cover).unwrap();
        assert_eq!(top, 2.45);
        let b = Beam {
            base: Beam::hung(top, b.section),
            ..b
        };
        let cells = shell(&b);
        apart(&cells, &body);
        close(touch_area(&cells, &body), 6.0 * 0.1);
    }
}

#[test]
fn an_end_on_an_oblique_face_is_cut_by_it() {
    // A wall that runs at 45 degrees across the beam's end, its near face through (4, 0).
    for f in poses() {
        let wall = upright(
            &f,
            &path(&[(6.0, -2.0), (7.0, -1.0), (3.0, 3.0), (2.0, 2.0)]),
            0.0,
            3.0,
        );
        let b = beam(
            &f,
            BeamEnd::point(at(&f, 0.0, 0.0)),
            on_face(&f, WALL, (4.0, 0.0), (-1.0, -1.0)),
        );
        let cells = shell(&b);
        // One side is longer by half a width and the other shorter.
        close(volume(&cells), 0.1 * 0.2 * 4.0);
        apart(&cells, &wall);
        let t = touching(&cells, &wall);
        assert_eq!(t.len(), 1);
        within(t[0].1, 0.1 * 2f64.sqrt() * 0.2, 1e-5);
        // Set in, it bears as far on either side: `bear` measured along the beam.
        let seated = Beam { bear: 0.12, ..b };
        let claims = seated.pockets(|_| false).unwrap();
        assert_eq!(claims.len(), 1);
        assert_eq!((claims[0].target, claims[0].role), (WALL, VoidRole::Pocket));
        let cut = cut_soundly(&wall, &claims[0].region);
        close(removed(&cut), 0.1 * 0.2 * 0.12);
        let cells = shell(&seated);
        close(volume(&cells), 0.1 * 0.2 * (4.0 + 0.12 + 0.12));
        apart(&cells, &cut.cells);
        // The bottom, the top, two sides and the end of the pocket.
        assert_eq!(touching(&cells, &cut.cells).len(), 5);
    }
}

#[test]
fn both_ends_in_one_block_are_one_claim() {
    // From side to side of a ring of walls, 200 mm thick, inside 4 m apart.
    for f in poses() {
        let mut ring = block(&f, (-0.2, 0.0), (0.0, 3.0), (0.0, 3.0));
        ring.extend(block(&f, (4.0, 4.2), (0.0, 3.0), (0.0, 3.0)));
        ring[1].parent = 1;
        let b = Beam {
            bear: 0.1,
            ..beam(
                &f,
                on_face(&f, WALL, (0.0, 1.5), (1.0, 0.0)),
                on_face(&f, WALL, (4.0, 1.5), (-1.0, 0.0)),
            )
        };
        let claims = b.pockets(|_| false).unwrap();
        assert_eq!(claims.len(), 1);
        let cut = cut_soundly(&ring, &claims[0].region);
        close(removed(&cut), 2.0 * 0.1 * 0.1 * 0.2);
        apart(&shell(&b), &cut.cells);
    }
}

#[test]
fn the_trellis_of_model_c() {
    // `beam trellis on drive_wall from drive_wall.west to cliff.west at spread(i, 5)`, `bear: 40cm`. The wall is from
    // x = 10.75 to 11.25 and y = 11 to 16, its top at 3.1 m; the cliff starts at x = 16 and rises to 4.3 m.
    for f in poses() {
        let wall = block(&f, (10.75, 11.25), (11.0, 16.0), (-0.4, 3.1));
        let cliff = SiteMass::new(
            InstId(40),
            Ground::Terrain,
            moved(&f, 16.0, 6.0),
            &rect(0.0, 0.0, 8.0, 12.0),
            (-6.7, 4.3),
        )
        .unwrap();
        let rock = cliff.shell().unwrap();
        let mut blocks = vec![InGround {
            inst: cliff.inst,
            nature: Nature::Site(Ground::Terrain),
            cells: rock.clone(),
            through: Vec::new(),
        }];
        for i in 0..5 {
            let y = 11.0 + (f64::from(i) + 0.5) / 5.0 * 5.0;
            let b = Beam {
                inst: InstId(50 + i as u128),
                section: (0.25, 0.5),
                base: 3.1,
                bear: 0.4,
                ..beam(
                    &f,
                    // The face looks away from the span: the beam runs across the wall and out beyond it.
                    on_face(&f, WALL, (10.75, y), (-1.0, 0.0)),
                    on_face(&f, cliff.inst, (16.0, y), (-1.0, 0.0)),
                )
            };
            within(b.length(), 5.25, 1e-9);
            // No pocket is cut in either.
            assert_eq!(b.pockets(|i| i == cliff.inst), Ok(Vec::new()));
            let cells = b.shell().unwrap();
            sound(&cells);
            close(volume(&cells), 0.25 * 0.5 * (5.25 + 0.8));
            let (near, far) = cells[0].extent(f.x);
            let o = f.x.dot(f.origin);
            within(
                if near - o > 0.0 { near - o } else { -(far - o) },
                10.35,
                1e-5,
            );
            // It rests on the whole width of the wall.
            apart(&cells, &wall);
            close(touch_area(&cells, &wall), 0.25 * 0.5);
            blocks.push(InGround {
                inst: b.inst,
                nature: Nature::Building,
                cells,
                through: Vec::new(),
            });
        }
        let seats = yielding(&blocks);
        assert_eq!(seats.len(), 5);
        let voids: Vec<_> = seats.iter().flat_map(|s| s.claim.region.clone()).collect();
        let cut = cut_soundly(&rock, &voids);
        for (seat, taken) in seats.iter().zip(&cut.removed) {
            assert_eq!(
                (seat.claim.target, seat.claim.role),
                (cliff.inst, VoidRole::Seat)
            );
            close(taken.volume(), 0.4 * 0.25 * 0.5);
        }
        for b in &blocks[1..] {
            apart(&b.cells, &cut.cells);
            assert_eq!(touching(&b.cells, &cut.cells).len(), 5);
        }
    }
}

#[test]
fn what_is_no_beam() {
    let f = Frame::WORLD;
    let b = points(&f, (0.0, 0.0), (3.0, 0.0));
    for (b, code) in [
        (points(&f, (1.0, 1.0), (1.0, 1.0)), codes::E_SPAN_MISS),
        (points(&f, (1.0, 1.0), (1.0, 1.0005)), codes::E_SPAN_MISS),
        // It runs along the face.
        (
            Beam {
                to: on_face(&f, WALL, (3.0, 0.0), (0.0, 1.0)),
                ..b.clone()
            },
            codes::E_SPAN_MISS,
        ),
        // The face crosses the beam before its other end.
        (
            Beam {
                to: on_face(&f, WALL, (0.02, 0.0), (-1.0, 1.0)),
                ..b.clone()
            },
            codes::E_SPAN_MISS,
        ),
        (
            Beam {
                section: (0.0, 0.2),
                ..b.clone()
            },
            codes::E_THIN,
        ),
        (
            Beam {
                section: (0.1, 0.0),
                ..b.clone()
            },
            codes::E_THIN,
        ),
    ] {
        let e: Misfit = b.shell().unwrap_err();
        assert_eq!(e.diag(BEAM, "b").code, code, "{b:?}");
    }
}

#[test]
fn the_anchors_of_a_beam() {
    for f in poses() {
        let b = Beam {
            bear: 0.1,
            ..points(&f, (1.0, 1.0), (1.0, 5.0))
        };
        // It runs along the pose's own +y, so its axes are the pose's: `right` is the +x side, mirrored or not.
        for (name, n, out, wide) in [
            ("front", V3::Y, 4.1, 0.1),
            ("back", -V3::Y, 0.1, 0.1),
            ("right", V3::X, 0.05, 4.2),
            ("left", -V3::X, 0.05, 4.2),
        ] {
            let a = b.anchor(name).unwrap().unwrap();
            assert!((a.frame.z - f.vector(n)).length() < 1e-9, "{name}");
            assert!(!a.frame.is_reflection());
            let from = a.frame.origin - f.point(V3::new(1.0, 1.0, 2.0));
            within(from.dot(a.frame.z), out, 1e-9);
            within(a.extent.x, wide, 1e-9);
            within(a.extent.y, 0.2, 1e-9);
        }
        for (name, y) in [("start", 1.0), ("end", 5.0)] {
            let a = b.anchor(name).unwrap().unwrap();
            assert_eq!(
                (a.class, &*a.name, &a.host),
                (AnchorClass::Point, name, &HostForm::None)
            );
            assert!((a.frame.origin - f.point(V3::new(1.0, y, 2.0))).length() < 1e-9);
        }
        for n in b.anchor_names().unwrap() {
            assert!(b.anchor(&n).unwrap().is_some(), "{n}");
        }
        assert_eq!(b.anchor("middle"), Ok(None));
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, failure_persistence: None, ..ProptestConfig::default() })]

    /// Between two faces at any angle to it: the volume is the section times the length of the centre line, `bear` more at
    /// each end, and with none it touches both and enters neither.
    #[test]
    fn between_any_two_faces(
        turn in 0.0f64..6.3, a in -1.0f64..1.0, b in -1.0f64..1.0, length in 1.0f64..8.0,
        w in 0.05f64..0.3, h in 0.05f64..0.6, bear in 0.02f64..0.2,
    ) {
        let f = frame(-7.0, 11.0, turn, false);
        let (near, far) = (InstId(20), InstId(21));
        // Blocks behind faces turned by `a` and `b` from square, 2 m wide and 1 m deep.
        let start = f.compose(&frame(0.0, 0.0, a, false));
        let end = f.compose(&frame(length, 0.0, b, false));
        let first = block(&start, (-1.0, 0.0), (-1.0, 1.0), (0.0, 3.0));
        let last = block(&end, (0.0, 1.0), (-1.0, 1.0), (0.0, 3.0));
        let face = |g: &Frame, owner, out: V3| BeamEnd {
            at: g.origin.xy(),
            face: Some((owner, Plane::through(g.origin, g.vector(out)))),
        };
        let butted = Beam {
            section: (w, h),
            ..beam(&f, face(&start, near, V3::X), face(&end, far, -V3::X))
        };
        let cells = shell(&butted);
        within(volume(&cells), w * h * length, 1e-4);
        for (block, slant) in [(&first, a), (&last, b)] {
            apart(&cells, block);
            within(touch_area(&cells, block), w * h / slant.cos(), 1e-4);
        }
        let seated = Beam { bear, ..butted };
        let cells = shell(&seated);
        within(volume(&cells), w * h * (length + 2.0 * bear), 1e-4);
        let claims = seated.pockets(|_| false).unwrap();
        prop_assert_eq!(claims.len(), 2);
        for (block, claim) in [(&first, &claims[0]), (&last, &claims[1])] {
            let cut = cut_soundly(block, &claim.region);
            within(removed(&cut), w * h * bear, 1e-4);
            apart(&cells, &cut.cells);
        }
    }
}
