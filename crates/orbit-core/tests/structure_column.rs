//! Columns (8.2): sections and volumes, the automatic top and the trimming under a cover (4.5 rules 1 to 3), and what a
//! column with a stated top takes out of a floor. Every case is built in five poses, two of them turned 30 degrees.

mod structure_util;

use std::f64::consts::PI;

use orbit_core::diag::codes;
use orbit_core::ids::InstId;
use orbit_core::kernel::{ConvexRegion, PathError};
use orbit_core::kinds::structure::{level_top, Column, Cover, Meets, Misfit, Raised, Section, Top};
use orbit_core::kinds::{AnchorClass, VoidRole};
use orbit_core::num::{Frame, Plane, V3};
use orbit_core::units::UnitSystem::{Imperial, Metric};
use proptest::prelude::*;
use structure_util::*;

const COLUMN: InstId = InstId(1);

/// `column c at (x, y)`, 300 mm square, on a floor at 0.
fn column(f: &Frame, x: f64, y: f64) -> Column {
    Column {
        inst: COLUMN,
        frame: moved(f, x, y),
        section: Section::Rect(0.3, 0.3),
        base: 0.0,
        top: None,
    }
}

fn raise(c: &Column, covers: &[Cover]) -> Raised {
    let r = c.raise(covers, Metric).unwrap();
    sound(&r.cells);
    assert_eq!(r.dropped, []);
    for (i, cell) in r.cells.iter().enumerate() {
        assert_eq!((cell.tag.inst, &*cell.tag.role), (COLUMN, "shaft"));
        assert_eq!((cell.tag.index, cell.parent), (i as u32, i as u32));
    }
    r
}

/// Model A's loft floor: 250 mm thick, its top at 2.7 m.
fn deck(f: &Frame) -> (Vec<orbit_core::kernel::Cell>, Cover) {
    slab(10, f, &rect(0.0, 0.0, 8.0, 6.0), (2.45, 2.7))
}

// ---- Sections ----

#[test]
fn volumes_of_the_sections() {
    // A regular polygon of n sides in a circle of radius r has the area n r² sin(2π/n) / 2.
    let polygon = |n: f64, d: f64| n * d * d / 8.0 * (2.0 * PI / n).sin();
    let round = |diameter, facets| Section::Round { diameter, facets };
    for (section, area, sides) in [
        (Section::Rect(0.3, 0.3), 0.09, 4),
        (Section::Rect(0.4, 0.25), 0.1, 4),
        (round(0.4, 16), polygon(16.0, 0.4), 16),
        (round(0.4, 4), 0.08, 4),
        (round(1.0, 3), polygon(3.0, 1.0), 3),
        (round(0.6, 64), polygon(64.0, 0.6), 64),
    ] {
        for f in poses() {
            let c = Column {
                section,
                ..column(&f, 2.0, 1.0)
            };
            let cells = c.envelope(3.0).unwrap();
            sound(&cells);
            within(volume(&cells), area * 3.0, 3e-5);
            assert_eq!(c.outline().unwrap().pts.len(), sides);
            // The facets of a round one are one smooth group, and its ends are not of it.
            let smooth = cells.iter().flat_map(|c| c.sides());
            for (face, plane) in smooth {
                let facet = plane.n.z.abs() < 0.5 && matches!(section, Section::Round { .. });
                assert_eq!(face.origin.smooth.is_some(), facet);
            }
        }
    }
}

#[test]
fn a_section_reads_across_and_deep_in_its_own_frame() {
    for f in poses() {
        let c = Column {
            section: Section::Rect(0.4, 0.2),
            ..column(&f, 2.0, 1.0)
        };
        for p in c.outline().unwrap().pts {
            let own = f.local_point(p.with_z(0.0));
            within((own.x - 2.0).abs(), 0.2, 1e-9);
            within((own.y - 1.0).abs(), 0.1, 1e-9);
        }
    }
}

#[test]
fn what_is_no_column() {
    let c = column(&Frame::WORLD, 0.0, 0.0);
    let with = |section| Column {
        section,
        ..c.clone()
    };
    let round = |diameter, facets| Section::Round { diameter, facets };
    let up = |c: &Column, top| c.envelope(top).unwrap_err();
    let below = up(&c, -1.0);
    assert_eq!(
        below,
        Misfit::Upside {
            base: 0.0,
            top: -1.0
        }
    );
    for (found, code) in [
        (below, codes::E_RANGE),
        (up(&c, 0.0), codes::E_RANGE),
        (up(&c, 0.0005), codes::E_THIN),
        (up(&with(Section::Rect(0.0, 0.3)), 3.0), codes::E_THIN),
        (up(&with(Section::Rect(0.3, -0.3)), 3.0), codes::E_THIN),
        (up(&with(round(0.3, 2)), 3.0), codes::E_RANGE),
        (up(&with(round(0.3, 100_000)), 3.0), codes::E_RANGE),
        (up(&with(round(0.0, 16)), 3.0), codes::E_THIN),
        (up(&with(Section::Rect(f64::NAN, 0.3)), 3.0), codes::E_THIN),
        (Misfit::Path(PathError::Open), codes::E_PATH),
        (Misfit::Span, codes::E_SPAN_MISS),
        (Misfit::Partial, codes::E_UNDER_PARTIAL),
        (
            Misfit::Sloped {
                low: 2.0,
                high: 2.5,
            },
            codes::E_UNDER_SLOPED,
        ),
    ] {
        let d = found.diag(COLUMN, "c");
        assert_eq!(d.code, code, "{found:?}");
        assert!(d.message.contains("`c`"), "{}", d.message);
        assert_eq!(d.subject, Some(COLUMN));
    }
}

// ---- The automatic top ----

#[test]
fn a_column_under_a_slab_touches_it() {
    for f in poses() {
        let (body, cover) = deck(&f);
        let r = raise(&column(&f, 6.4, 2.0), &[cover]);
        assert_eq!(
            r.top,
            Top {
                z: 2.45,
                under: Some(InstId(10))
            }
        );
        assert_eq!((r.cells.len(), r.through.len()), (1, 0));
        close(volume(&r.cells), 0.09 * 2.45);
        apart(&r.cells, &body);
        let t = touching(&r.cells, &body);
        assert_eq!(t.len(), 1);
        assert!((t[0].0 - V3::Z).length() < 1e-9);
        within(t[0].1, 0.09, 1e-5);
    }
}

#[test]
fn with_nothing_over_it_a_column_has_the_nominal_height() {
    let f = Frame::WORLD;
    let c = Column {
        base: 1.0,
        ..column(&f, 0.0, 0.0)
    };
    assert_eq!(
        c.resolve(&[], Metric).unwrap(),
        Top {
            z: 3.7,
            under: None
        }
    );
    // 9 ft is 2.7432 m.
    within(c.resolve(&[], Imperial).unwrap().z, 3.7432, 1e-12);
    let stated = Column {
        top: Some(5.0),
        ..c
    };
    let top = stated.resolve(&[deck(&f).1], Metric).unwrap();
    assert_eq!(
        top,
        Top {
            z: 5.0,
            under: None
        }
    );
}

#[test]
fn the_lowest_cover_over_the_whole_of_it_gives_the_top() {
    for f in poses() {
        let over =
            |inst, x: f64, top: f64| slab(inst, &f, &rect(x, 0.0, 8.0, 6.0), (top - 0.25, top));
        let high = over(11, 0.0, 5.4).1;
        let low = over(10, 0.0, 2.7).1;
        let beside = over(12, 20.0, 1.5).1;
        let stands_on = over(13, 0.0, 0.0).1;
        let c = column(&f, 6.4, 2.0);
        for covers in [
            vec![high.clone(), low.clone(), beside.clone(), stands_on.clone()],
            vec![stands_on, beside, low, high.clone()],
        ] {
            let r = raise(&c, &covers);
            assert_eq!(
                r.top,
                Top {
                    z: 2.45,
                    under: Some(InstId(10))
                }
            );
            assert_eq!(r.through, []);
        }
        // From the upper floor it carries what is over that.
        let upper = Column { base: 2.7, ..c };
        let r = raise(&upper, &[over(10, 0.0, 2.7).1, high]);
        assert_eq!(r.top.under, Some(InstId(11)));
        close(volume(&r.cells), 0.09 * (5.15 - 2.7));
    }
}

#[test]
fn a_column_under_the_joint_of_two_cells_touches_both() {
    // An L-shaped floor is at least two cells, and a column under its inside corner is under more than one.
    let l = path(&[
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 4.0),
        (5.0, 4.0),
        (5.0, 9.0),
        (0.0, 9.0),
    ]);
    for f in poses() {
        let (body, cover) = slab(10, &f, &l, (2.45, 2.7));
        assert!(body.len() > 1);
        for (x, y) in [(4.8, 3.8), (4.0, 4.0), (5.0, 3.0)] {
            let r = raise(&column(&f, x, y), &[cover.clone()]);
            assert_eq!(r.top.z, 2.45);
            close(volume(&r.cells), 0.09 * 2.45);
            apart(&r.cells, &body);
            within(touch_area(&r.cells, &body), 0.09, 1e-5);
        }
    }
}

#[test]
fn a_cover_over_a_part_sets_no_height_but_still_trims() {
    // The slab's edge is over the middle of the column. The nominal 2.7 m end is at the slab's own top, so the covered
    // half stops under it and the other goes on.
    for f in poses() {
        let (body, cover) = slab(10, &f, &rect(0.0, 0.0, 8.0, 6.0), (2.45, 2.7));
        let r = raise(&column(&f, 8.0, 2.0), &[cover]);
        assert_eq!(
            r.top,
            Top {
                z: 2.7,
                under: None
            }
        );
        assert_eq!(r.through, []);
        close(volume(&r.cells), 0.045 * 2.45 + 0.045 * 2.7);
        apart(&r.cells, &body);
        // Under the slab, and against its edge.
        close(touch_area(&r.cells, &body), 0.045 + 0.3 * 0.25);
    }
}

#[test]
fn a_part_too_narrow_to_keep_does_not_uncover_a_column() {
    // 0.3 mm of it is beyond the slab's edge.
    for f in poses() {
        let (body, cover) = slab(10, &f, &rect(0.0, 0.0, 8.0, 6.0), (2.45, 2.7));
        let r = raise(&column(&f, 7.8503, 2.0), &[cover]);
        assert_eq!(
            r.top,
            Top {
                z: 2.45,
                under: Some(InstId(10))
            }
        );
        close(volume(&r.cells), 0.09 * 2.45);
        apart(&r.cells, &body);
    }
}

#[test]
fn a_column_under_a_slope_follows_it() {
    // An underside that rises 9 in 12 along x from 2 m, over a column whose middle is at x = 1: 2.75 m there, and half a
    // width more or less at its sides.
    for f in poses() {
        let under = slope(&f, 2.0, 0.75, 0.0);
        let tile = |lid: Plane| ConvexRegion {
            planes: [(-V3::X, 0.0), (V3::X, 4.0), (-V3::Y, 0.0), (V3::Y, 4.0)]
                .iter()
                .map(|(n, d)| Plane::through(f.point(*n * *d), f.vector(*n)))
                .chain([lid])
                .collect(),
        };
        let cover = Cover {
            inst: InstId(10),
            under: vec![tile(under)],
            upto: vec![tile(slope(&f, 2.3, 0.75, 0.0))],
        };
        let c = column(&f, 1.0, 1.0);
        let h = cover.underside(&c.outline().unwrap()).unwrap().unwrap();
        within(h.low, 2.75 - 0.15 * 0.75, 1e-5);
        within(h.high, 2.75 + 0.15 * 0.75, 1e-5);
        assert!(h.whole);
        let r = raise(&c, &[cover.clone()]);
        assert_eq!(r.top.z, h.high);
        close(volume(&r.cells), 0.09 * 2.75);
        // Its head is a face in the underside: 1.25 long for each 1 along.
        let head = r.cells[0].sides().find(|(_, p)| p.n.z > 0.1).unwrap().1;
        assert!((head.n - under.n).length() < 1e-9 && (head.d - under.d).abs() < 1e-9);
        // What must be level cannot end here.
        let level = level_top(&c.outline().unwrap(), &cover);
        assert!(matches!(level, Err(Misfit::Sloped { .. })));
    }
}

#[test]
fn a_column_under_a_ridge_has_two_slopes() {
    // The ridge is over its middle at 3 m, and the slopes fall 6 in 12: 150 mm out it is 75 mm lower, 37.5 on average.
    for f in poses() {
        let sides = [(-V3::X, 4.0), (V3::X, 4.0), (-V3::Y, 4.0), (V3::Y, 4.0)]
            .map(|(n, d)| Plane::through(f.point(n * d), f.vector(n)));
        let roof = |z: f64| {
            let lids = [slope(&f, z, 0.5, 0.0), slope(&f, z, -0.5, 0.0)];
            vec![ConvexRegion {
                planes: sides.into_iter().chain(lids).collect(),
            }]
        };
        let cover = Cover {
            inst: InstId(10),
            under: roof(3.0),
            upto: roof(3.3),
        };
        let r = raise(&column(&f, 0.0, 0.0), &[cover]);
        within(r.top.z, 3.0, 1e-5);
        close(volume(&r.cells), 0.09 * (3.0 - 0.0375));
    }
}

#[test]
fn a_level_top_under_a_level_cover() {
    for f in poses() {
        let (_, cover) = deck(&f);
        let plan = |x| column(&f, x, 2.0).outline().unwrap();
        assert_eq!(level_top(&plan(4.0), &cover), Ok(2.45));
        assert_eq!(level_top(&plan(8.0), &cover), Err(Misfit::Partial));
        assert_eq!(level_top(&plan(12.0), &cover), Err(Misfit::Partial));
    }
}

// ---- A stated top ----

#[test]
fn a_stated_top_and_a_slab() {
    // Rule 3: above the top surface it passes; at or below that it stops; short of the underside nothing happens.
    for f in poses() {
        let (body, cover) = deck(&f);
        for (top, meets, height) in [
            (2.0, Meets::Clear, 2.0),
            (2.45, Meets::Clear, 2.45),
            (2.5, Meets::Stops, 2.45),
            (2.7, Meets::Stops, 2.45),
            (2.71, Meets::Passes, 2.71),
            (4.0, Meets::Passes, 4.0),
        ] {
            let c = Column {
                top: Some(top),
                ..column(&f, 4.0, 3.0)
            };
            assert_eq!(cover.meets(&c.outline().unwrap(), 0.0, top), Ok(meets));
            let r = raise(&c, &[cover.clone()]);
            close(volume(&r.cells), 0.09 * height);
            assert_eq!(r.through.len(), usize::from(meets == Meets::Passes));
            let voids: Vec<ConvexRegion> =
                r.through.iter().flat_map(|c| c.region.clone()).collect();
            let cut = cut_soundly(&body, &voids);
            apart(&r.cells, &cut.cells);
            if let [claim] = &r.through[..] {
                assert_eq!((claim.target, claim.role), (InstId(10), VoidRole::Passage));
                assert_eq!(claim.face, None);
                close(removed(&cut), 0.09 * 0.25);
                close(volume(&cut.cells), 48.0 * 0.25 - 0.09 * 0.25);
                let t = touching(&r.cells, &cut.cells);
                assert_eq!(t.len(), 4);
                for (n, area) in t {
                    assert!(n.z.abs() < 1e-9);
                    within(area, 0.3 * 0.25, 1e-5);
                }
            }
        }
        // One that stands on the slab has nothing to do with it.
        assert_eq!(
            cover.meets(&column(&f, 4.0, 3.0).outline().unwrap(), 2.7, 5.0),
            Ok(Meets::Clear)
        );
    }
}

#[test]
fn a_round_column_through_a_slab_touches_it_all_round() {
    for f in poses() {
        let (body, cover) = deck(&f);
        let c = Column {
            section: Section::Round {
                diameter: 0.4,
                facets: 16,
            },
            top: Some(3.5),
            ..column(&f, 4.0, 3.0)
        };
        let r = raise(&c, &[cover]);
        let cut = cut_soundly(&body, &r.through[0].region);
        apart(&r.cells, &cut.cells);
        let t = touching(&r.cells, &cut.cells);
        assert_eq!(t.len(), 16);
        let side = 0.4 * (PI / 16.0).sin();
        for (_, area) in t {
            within(area, side * 0.25, 1e-5);
        }
    }
}

#[test]
fn a_pier_of_model_c_rises_from_the_bed_to_the_tray() {
    // `column pier on bed at tray1.at(3.5m, 1.2m)`: the bed is at -4.7 m and the tray's underside at -0.4 m.
    let f = Frame::WORLD;
    let (_, tray) = slab(10, &f, &rect(-1.0, -5.0, 15.0, 10.0), (-0.4, 0.0));
    let (_, tray2) = slab(11, &f, &rect(2.0, -4.2, 9.0, 13.0), (2.7, 3.1));
    let pier = Column {
        base: -4.7,
        ..column(&f, 2.5, -3.8)
    };
    let r = raise(&pier, &[tray2, tray]);
    assert_eq!(
        r.top,
        Top {
            z: -0.4,
            under: Some(InstId(10))
        }
    );
    close(volume(&r.cells), 0.09 * 4.3);
}

// ---- Anchors ----

#[test]
fn the_faces_of_a_column() {
    for f in poses() {
        for round in [false, true] {
            let c = Column {
                section: match round {
                    false => Section::Rect(0.4, 0.2),
                    true => Section::Round {
                        diameter: 0.4,
                        facets: 16,
                    },
                },
                base: 0.5,
                ..column(&f, 2.0, 1.0)
            };
            let deep = if round { 0.4 } else { 0.2 };
            for (name, n, out, wide) in [
                ("front", V3::Y, deep / 2.0, 0.4),
                ("back", -V3::Y, deep / 2.0, 0.4),
                ("right", V3::X, 0.2, deep),
                ("left", -V3::X, 0.2, deep),
            ] {
                let a = c.anchor(name, 3.0).unwrap().unwrap();
                assert_eq!((a.class, &*a.name), (AnchorClass::Face, name));
                assert!((a.frame.z - f.vector(n)).length() < 1e-9, "{name}");
                assert!(!a.frame.is_reflection());
                let from = a.frame.origin - f.point(V3::new(2.0, 1.0, 0.5));
                within(from.dot(a.frame.z), out, 1e-9);
                within(a.extent.x, wide, 1e-9);
                within(a.extent.y, 2.5, 1e-9);
                assert_eq!(a.host, orbit_base::bundle::HostForm::None);
            }
            let top = c.anchor("top_face", 3.0).unwrap().unwrap();
            assert_eq!(top.frame.origin.z, 3.0);
            let centre = c.anchor("center", 3.0).unwrap().unwrap().frame.origin;
            assert!((centre - f.point(V3::new(2.0, 1.0, 0.5))).length() < 1e-9);
            assert_eq!(c.anchor("f3", 3.0).unwrap().is_some(), round);
            for n in c.anchor_names().unwrap() {
                assert!(c.anchor(&n, 3.0).unwrap().is_some(), "{n}");
            }
        }
    }
}

// ---- Any column ----

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, failure_persistence: None, ..ProptestConfig::default() })]

    /// Under a sloping underside a column is as high on average as the underside over its middle, and it shares nothing
    /// with what lies above.
    #[test]
    fn a_column_fills_the_space_under_a_slope(
        turn in 0.0f64..6.3, x in -20.0f64..20.0, y in -20.0f64..20.0,
        w in 0.05f64..1.0, d in 0.05f64..1.0, sx in -1.2f64..1.2, sy in -1.2f64..1.2, high in 2.5f64..5.0,
    ) {
        let f = frame(x, y, turn, false);
        let c = Column { section: Section::Rect(w, d), ..column(&f, 0.0, 0.0) };
        let square = rect(-2.0, -2.0, 4.0, 4.0);
        let shaft = upright(&f, &square, 0.0, 1.0).remove(0);
        let sides = |lid| ConvexRegion {
            planes: shaft.planes.iter().filter(|p| p.n.z.abs() < 0.5).copied().chain([lid]).collect(),
        };
        let cover = Cover {
            inst: InstId(10),
            under: vec![sides(slope(&f, high, sx, sy))],
            upto: vec![sides(slope(&f, high + 0.3, sx, sy))],
        };
        let r = raise(&c, &[cover.clone()]);
        within(volume(&r.cells), w * d * high, 1e-4);
        let under = slope(&f, high, sx, sy);
        for cell in &r.cells {
            prop_assert!(cell.extent(under.n).1 <= under.d + 1e-4);
        }
    }

    /// Beside the edge of a slab, whatever part of the column is under it: the covered part ends at the underside, and the
    /// rest at 2.7 m.
    #[test]
    fn a_column_at_an_edge_is_trimmed_where_it_is_covered(
        turn in 0.0f64..6.3, mm in 2i32..298, thick in 0.1f64..0.4,
    ) {
        let f = frame(3.0, 5.0, turn, false);
        let covered = f64::from(mm) / 1000.0;
        // The slab's top is at 2.7 m, so its underside sets no height and the column does not pass.
        let (body, cover) = slab(10, &f, &rect(0.15 - covered, -2.0, 4.0, 4.0), (2.7 - thick, 2.7));
        let r = raise(&column(&f, 0.0, 0.0), &[cover]);
        prop_assert_eq!(r.top, Top { z: 2.7, under: None });
        within(volume(&r.cells), 0.09 * 2.7 - 0.3 * covered * thick, 1e-4);
        apart(&r.cells, &body);
    }
}
