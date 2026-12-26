//! What is cut from the body of a roof and what stands in it: skylights (6.8, case 12), blocks that pass through (4.5,
//! case 13) and dormers (6.7, case 11), with K6 on every cut.

#[path = "roof_solid.rs"]
mod roof_solid;
use roof_solid::*;

use orbit_core::diag::codes;
use orbit_core::kernel::{check, Cell, ConvexRegion, Solid};
use orbit_core::kinds::roof::cells::{
    attic_room, host_yield, passage, skylight_void,
};
use orbit_core::kinds::roof::dormer::{dormer_layout, DormerLayout, DormerSpec};
use orbit_core::kinds::roof::layout::RoofMember;
use orbit_core::kinds::roof::part::{shell_at, steepness};
use orbit_core::kinds::roof::shapes::{RoofShape, RoofSpec};
use orbit_core::kinds::roof::skylight::{place_skylight, FaceRect, InTheWay};
use orbit_core::kinds::{RoofFace, RoofLayout, RoofPart};
use orbit_core::num::{Aabb, Plane};
use orbit_core::{Frame, InstId, V2, V3};

const D1: InstId = InstId(5);

fn face<'a>(l: &'a RoofLayout, label: &str) -> &'a RoofFace {
    l.faces
        .iter()
        .find(|f| f.label.as_deref() == Some(label))
        .expect("a face of that label")
}

fn roof(shape: RoofShape, pitch: f64) -> RoofLayout {
    built(&[RoofMember::new(
        MAIN,
        "r",
        rect(10.0, 8.0, 3.0),
        spec(shape, pitch),
    )])
    .layout
}

fn box_of(cells: &[Cell]) -> Aabb {
    Solid {
        cells: cells.to_vec(),
    }
    .aabb()
}

// ---- Skylights ----

#[test]
fn roof_6_11_case_12_the_volume_removed_is_the_rectangle_times_t() {
    for (pitch, up) in [
        (1.0, 4.0 * 2f64.sqrt() - 0.36 - 1.18),
        (0.25, 1.0),
        (0.75, 1.2),
    ] {
        let l = roof(RoofShape::Gable, pitch);
        let shell = body(&l);
        let r = FaceRect {
            u: 4.0,
            v: up,
            width: 0.78,
            height: 1.18,
        };
        let f = face(&l, "south");
        place_skylight(&l, f, &r, &InTheWay::default()).unwrap();
        let void = skylight_void(&l, f, &r).unwrap();
        assert_eq!(void.planes.len(), 6);
        assert!(void.is_bounded());
        let (kept, removed) = cut(&shell.cells, &[void]);
        within(total(&removed), 0.78 * 1.18 * 0.25, 1e-6);
        within(
            total(&kept.cells),
            total(&shell.cells) - 0.78 * 1.18 * 0.25,
            1e-5,
        );
        // The far slope is untouched, and the shaft is square to the plane: on top the hole is where the rectangle is, on
        // the underside T·s further up the slope.
        for q in samples(&[v(0.0, 4.0), v(10.0, 8.0)], 0.0, 20) {
            let (u, t) = shell_at(&l.parts, q).unwrap();
            let got = over(&kept.cells, q.x, q.y);
            within(got.0, u, 2e-6);
            within(got.1, t, 2e-6);
        }
        // Through the middle of the shaft along the normal there is nothing.
        let mid = f.frame.point(V3::new(4.39, up + 0.59, -0.125));
        let open = |cells: &[Cell]| {
            !cells
                .iter()
                .any(|c| c.planes.iter().all(|p| p.n.dot(mid) <= p.d))
        };
        assert!(open(&kept.cells) && !open(&shell.cells));
    }
}

#[test]
fn roof_6_11_case_12_beside_the_valley_both_members_are_cut_by_one_claim() {
    let l = cross_gable(&MODEL_B).layout;
    let shell = body(&l);
    let f = face(&l, "near");
    let (tw, tm, k) = (
        10.0 / 12.0 * steepness(1.0),
        10.0 / 12.0 * steepness(10.0 / 12.0),
        10.0 / 12.0,
    );
    // `gap` along the eave from the valley of the top, at the lower edge, as in `roof_skylight.rs`.
    let (w, h, low) = (1.5, 2.0, 4.0);
    let valley = |x: f64| (x + tw - tm) / k;
    let beside = |gap: f64| FaceRect {
        u: (gap - valley(low / 2f64.sqrt())) * FT,
        v: low * FT,
        width: w * FT,
        height: h * FT,
    };
    // The main part's cells reach under the wing's plane where the main top is above the wing's underside. The shaft goes
    // down at 45 degrees to the higher ground, so the foot of its lower edge is T/√2 further up, and the main top is that
    // much lower than the wing's at T/√2 / k = 0.707 ft from the valley. Case 12 says "within 1 ft"; nearer than that both
    // members are cut, and beyond it only the wing. The 100 mm of margin all round the rectangle leave 0.606 ft at least.
    let reach = 10.0 / 12.0 / 2f64.sqrt() / k;
    within(reach, 0.7071, 1e-4);
    for (gap, members) in [
        (0.62, vec![MAIN, WING]),
        (reach - 0.03, vec![MAIN, WING]),
        (reach + 0.03, vec![WING]),
        (0.9, vec![WING]),
    ] {
        let r = beside(gap);
        place_skylight(&l, f, &r, &InTheWay::default()).unwrap();
        let void = skylight_void(&l, f, &r).unwrap();
        let (_, removed) = cut(&shell.cells, &[void]);
        within(total(&removed), w * h * 10.0 / 12.0 * FT * FT * FT, 1e-6);
        let of = |m: &InstId| removed.iter().any(|c| c.tag.inst == *m);
        let cut: Vec<InstId> = [MAIN, WING].into_iter().filter(of).collect();
        assert_eq!(cut, members, "{gap} ft from the valley");
    }
    // Within 50 mm it is no skylight, and no void is asked for.
    let e = place_skylight(&l, f, &beside(50.0 / 304.8), &InTheWay::default()).unwrap_err();
    assert_eq!(e.code, codes::E_SKYLIGHT_OFF_FACE);
}

#[test]
fn a_skylight_on_every_plane_of_a_turned_roof() {
    let frame = Frame {
        origin: V3::new(17.0, -6.0, 1.0),
        x: V3::new(0.6, 0.8, 0.0),
        y: V3::new(-0.8, 0.6, 0.0),
        z: V3::Z,
    };
    let m = RoofMember::new(MAIN, "r", rect(10.0, 8.0, 3.0), spec(RoofShape::Hip, 0.6));
    let l = built(&[RoofMember { frame, ..m }]).layout;
    let shell = body(&l);
    assert_eq!(l.faces.len(), 4);
    let mut claims = Vec::new();
    for f in &l.faces {
        let extent = orbit_core::kinds::roof::skylight::face_extent(&l, f).unwrap();
        let r = FaceRect {
            u: extent.x / 2.0 - 0.3,
            v: 1.0,
            width: 0.6,
            height: 0.9,
        };
        place_skylight(&l, f, &r, &InTheWay::default()).unwrap();
        claims.push(skylight_void(&l, f, &r).unwrap());
    }
    let (_, removed) = cut(&shell.cells, &claims);
    within(total(&removed), 4.0 * 0.6 * 0.9 * 0.25, 1e-5);
}

// ---- What passes through ----

#[test]
fn roof_6_11_case_13_chimney_through_the_ridge() {
    let l = roof(RoofShape::Gable, 0.75);
    let shell = body(&l);
    let thick = 0.25 * 1.25;
    let (w, d) = (0.9, 0.7);
    let stack = prism(&block(4.0, 4.0 - d / 2.0, 4.0 + w, 4.0 + d / 2.0), 0.0, 8.0);
    let claims = passage(&stack.cells, 0.0, &box_of(&shell.cells));
    assert_eq!(claims.len(), 1);
    let (kept, removed) = cut(&shell.cells, &claims);
    // Both slopes are cut, each by half.
    within(total(&removed), w * d * thick, 1e-6);
    for side in [-1.0, 1.0] {
        let beyond = Plane {
            n: V3::new(0.0, -side, 0.0),
            d: -side * 4.0,
        };
        let half = Solid {
            cells: removed.clone(),
        }
        .clip(&ConvexRegion {
            planes: vec![beyond],
        });
        within(half.volume(), w * d * thick / 2.0, 1e-6);
        // And a cell of that slope's own is among what is gone.
        assert!(removed.iter().flat_map(tops).any(|n| n.y * side > 0.5));
    }
    // Four contact faces, with no gap: each side of the stack over the whole thickness of the shell.
    let t = touching(&stack.cells, &kept.cells);
    assert_eq!(t.len(), 4, "{t:?}");
    for (n, area) in t {
        assert_eq!(n.z, 0.0);
        within(area, thick * if n.x.abs() > 0.5 { d } else { w }, 1e-5);
    }
    // The body and the stack do not overlap.
    let mut both = kept.cells.clone();
    both.extend(stack.cells.clone());
    check::k2(&both).unwrap();
    assert!(column(&kept.cells, v(4.4, 4.1)).is_empty());
}

#[test]
fn a_passage_is_grown_by_its_clearance_and_only_where_the_roof_is() {
    let l = roof(RoofShape::Gable, 0.75);
    let shell = body(&l);
    let reach = box_of(&shell.cells);
    let flue = prism(&block(3.0, 1.0, 3.2, 1.2), 0.0, 8.0);
    let (kept, removed) = cut(&shell.cells, &passage(&flue.cells, 0.05, &reach));
    within(total(&removed), 0.3 * 0.3 * 0.3125, 1e-6);
    assert!(touching(&flue.cells, &kept.cells).is_empty());
    // Storeys of the same block that stay below the roof make no claim.
    let mut cells = prism(&block(3.0, 1.0, 3.2, 1.2), 0.0, 2.0).cells;
    cells.extend(prism(&block(3.0, 1.0, 3.2, 1.2), 2.0, 8.0).cells);
    assert_eq!(passage(&cells, 0.05, &reach).len(), 1);
    assert!(passage(
        &prism(&block(30.0, 1.0, 31.0, 2.0), 0.0, 8.0).cells,
        0.0,
        &reach
    )
    .is_empty());
    // A round stack is one convex cell, and so is its passage.
    let round: Vec<V2> = (0..16)
        .map(|i| {
            let a = i as f64 * std::f64::consts::TAU / 16.0;
            v(6.0 + 0.3 * a.cos(), 3.9 + 0.3 * a.sin())
        })
        .collect();
    let stack = prism(&path(&round), 0.0, 8.0);
    let (kept, removed) = cut(&shell.cells, &passage(&stack.cells, 0.0, &reach));
    within(total(&removed), area(&round) * 0.3125, 1e-5);
    assert_eq!(touching(&stack.cells, &kept.cells).len(), 16);
}

// ---- Dormers ----

/// `dormer d1 in big.south at 26ft { width: 5ft, setback: 3ft, face: 4ft, pitch: 12:12 }`.
fn d1() -> DormerSpec {
    DormerSpec {
        width: 5.0 * FT,
        setback: 3.0 * FT,
        face: 4.0 * FT,
        pitch: Some(1.0),
        overhang: 0.5 * FT,
        thickness: 0.5 * FT,
        wall_thickness: 0.5 * FT,
        ..DormerSpec::new(D1, "d1", 26.0 * FT)
    }
}

/// The plan of a wall whose outer face runs from `a` to `b` with the outside on its right.
fn wall((a, b): (V2, V2), thickness: f64) -> Vec<V2> {
    let inward = ((b - a) / (b - a).length()).perp() * thickness;
    vec![a, b, b + inward, a + inward]
}

struct Placed {
    host: Vec<Cell>,
    attic: Vec<Cell>,
    roof: Vec<Cell>,
    /// front, left, right
    walls: [Vec<Cell>; 3],
}

/// A dormer placed by its three claims. The cheeks run on to the front line, over the ends of the front wall: how the
/// corner is shared is the wall's business.
#[track_caller]
fn placed(host: &RoofLayout, shell: &[Cell], d: &DormerLayout, s: &DormerSpec) -> Placed {
    // The attic.
    let room = attic_room(&d.roof, &host.parts).unwrap();
    assert!(room.is_bounded());
    let (kept, attic) = cut(shell, &[room]);
    // The roof.
    let own = assembly_cells(&d.roof.parts);
    sound(&own);
    let (roof, _) = cut(&own.cells, &host_yield(&host.parts, &box_of(&own.cells)));
    assert_eq!(roof.dropped_volume(), 0.0);
    // The walls.
    let walls = [d.front, d.left, d.right].map(|line| {
        let c = capped(
            &path(&wall(line, s.wall_thickness)),
            d.root,
            d.roof.plate,
            &d.roof.parts,
        );
        assert_eq!(c.beyond, 0.0);
        let cells = &c.shell.cells;
        cut(cells, &host_yield(&host.parts, &box_of(cells))).0.cells
    });
    Placed {
        host: kept.cells,
        attic,
        roof: roof.cells,
        walls,
    }
}

/// The closed forms of a dormer on a plane of pitch `m`, wherever on it.
#[track_caller]
fn stands_on_its_host(host: &RoofLayout, d: &DormerLayout, s: &DormerSpec, p: &Placed, m: f64) {
    let pitch = s.pitch.unwrap_or(m);
    let (w, t, h) = (s.width, s.wall_thickness, s.face);
    let head = h + pitch * t;
    // A cheek: over the line at depth k in the wall it is a triangle h + pitch·k high at the front, and slopes at m.
    let cheek = (head.powi(3) - h.powi(3)) / (6.0 * m * pitch);
    let foot = (h * t + pitch * t * t / 2.0) / m * steepness(m);
    for side in &p.walls[1..] {
        invariants(side);
        within(total(side), cheek, 1e-5);
        let on_top: Vec<(V3, f64)> = touching(side, &p.host)
            .into_iter()
            .filter(|(n, _)| n.z < -1e-6)
            .collect();
        assert_eq!(on_top.len(), 1, "one bearing on the host: {on_top:?}");
        within(on_top[0].1, foot, 1e-4);
    }
    // The front: up to its own two slopes, standing on the host over its whole foot.
    let front = t * (w * h + w * w * pitch / 4.0) - w * m * t * t / 2.0;
    within(total(&p.walls[0]), front, 1e-5);
    let bearing: f64 = touching(&p.walls[0], &p.host)
        .iter()
        .filter(|(n, _)| n.z < -1e-6)
        .map(|t| t.1)
        .sum();
    within(bearing, w * t * steepness(m), 1e-4);

    // Host, dormer roof and walls do not overlap.
    let mut all = p.host.clone();
    all.extend(p.roof.iter().cloned());
    check::k2(&all).unwrap();
    for w in &p.walls {
        let mut with = all.clone();
        with.extend(w.iter().cloned());
        check::k2(&with).unwrap();
    }

    // On vertical lines: over the attic the two roofs are one shell from the higher underside to the higher top, with
    // the way into the attic open beneath; beside it the host is as it was and the dormer's roof stands on it.
    let own = &d.roof.parts;
    let attic = d.roof.attic.as_deref().unwrap();
    let mut open = 0;
    for q in samples(&own[0].footprint, 0.4, 24) {
        let near = std::iter::once(attic)
            .chain(own[0].beyond().map(Vec::as_slice))
            .chain([own[0].footprint.as_slice()])
            .any(|p| to_boundary(p, q) < 1e-3);
        if near {
            continue;
        }
        let (hu, ht) = shell_at(&host.parts, q).expect("over the host");
        let mut joint: Vec<(f64, f64)> = column(&p.host, q);
        joint.extend(column(&p.roof, q));
        joint.sort_by(|a, b| a.0.total_cmp(&b.0));
        let expect = match shell_at(own, q) {
            Some((u, t)) if in_polygon(attic, q) => {
                open += usize::from(u > ht);
                vec![(u.max(hu), t.max(ht))]
            }
            Some((u, t)) if t > ht => vec![(hu, ht), (u.max(ht), t)],
            _ => vec![(hu, ht)],
        };
        // Pieces that meet count as one.
        let mut got: Vec<(f64, f64)> = Vec::new();
        for j in joint {
            match got.last_mut() {
                Some(g) if j.0 <= g.1 + 2e-6 && in_polygon(attic, q) => g.1 = g.1.max(j.1),
                _ => got.push(j),
            }
        }
        // What is thinner than a millimetre may have been taken for a sliver's place.
        if expect.iter().any(|e| e.1 - e.0 < 2e-3)
            || (shell_at(own, q)
                .is_some_and(|o| (o.1 - ht).abs() < 2e-3 || (o.0 - hu).abs() < 2e-3))
        {
            continue;
        }
        assert_eq!(got.len(), expect.len(), "{q:?}: {got:?}, not {expect:?}");
        for (g, e) in got.iter().zip(&expect) {
            within(g.0, e.0, 3e-6);
            within(g.1, e.1, 3e-6);
        }
    }
    assert!(open > 10, "{open} lines through the open attic");
}

#[test]
fn roof_6_11_case_11_model_b_dormer_as_solids() {
    let host = cross_gable(&MODEL_B).layout;
    let shell = body(&host);
    let s = d1();
    let d = dormer_layout(&host, face(&host, "south"), &s).unwrap();
    let p = placed(&host, &shell.cells, &d, &s);
    stands_on_its_host(&host, &d, &s, &p, 10.0 / 12.0);
    // In feet: the plate at 25.58, and the top ridge at 28.79, dying 11.65 ft from the wall line.
    let near = |got: f64, want: f64| within(got / FT, want, 0.0051);
    near(over(&p.roof, 26.0 * FT, 4.0 * FT).1, 28.79);
    assert_eq!(column(&p.roof, v(26.0 * FT, 11.6 * FT)).len(), 1);
    assert!(column(&p.roof, v(26.0 * FT, 11.7 * FT)).is_empty());
    // The attic void runs on to 12.10 ft: before that the host's shell is thinner than it was, behind it whole.
    let left = |y: f64| {
        let (lo, hi) = over(&p.host, 26.0 * FT, y * FT);
        (hi - lo) / FT
    };
    let whole = 10.0 / 12.0 * steepness(10.0 / 12.0);
    within(left(12.11), whole, 1e-5);
    assert!(left(12.0) < whole - 0.05);
    near(over(&p.host, 26.0 * FT, d.attic_ends + 1e-6).0, 28.08);
    // The front wall's sides show the datum of its sills: 22.00 ft at the inner face.
    near(d.base, 22.0);
    near(over(&p.walls[0], 26.0 * FT, 3.4999 * FT).0, 22.0);
    // Of the host only cells of the main part are gone: the dormer stands clear of the wing.
    assert!(p.attic.iter().all(|c| c.tag.inst == MAIN));
}

#[test]
fn roof_6_11_case_11_dormer_sweep_as_solids() {
    // Every setback from 300 mm in 100 mm steps, until the dormer no longer fits.
    let host = built(&[big()]).layout;
    let shell = body(&host);
    let shallow = DormerSpec {
        face: 0.9,
        pitch: Some(0.25),
        ..DormerSpec::new(D1, "d1", 5.0)
    };
    for (spec, fits) in [(d1(), 9), (shallow, 20)] {
        for k in 0..fits {
            let s = DormerSpec {
                setback: 0.3 + 0.1 * k as f64,
                ..spec.clone()
            };
            let d = dormer_layout(&host, face(&host, "south"), &s).unwrap();
            let p = placed(&host, &shell.cells, &d, &s);
            stands_on_its_host(&host, &d, &s, &p, 10.0 / 12.0);
        }
        let past = DormerSpec {
            setback: 0.3 + 0.1 * fits as f64,
            ..spec.clone()
        };
        let e = dormer_layout(&host, face(&host, "south"), &past).unwrap_err();
        assert_eq!(e.code, codes::E_DORMER_ABOVE_RIDGE);
    }
}

#[test]
fn two_dormers_on_a_turned_roof() {
    let frame = Frame {
        origin: V3::new(-40.0, 12.0, 0.0),
        x: V3::new(0.8, 0.6, 0.0),
        y: V3::new(-0.6, 0.8, 0.0),
        z: V3::Z,
    };
    let host = built(&[RoofMember { frame, ..big() }]).layout;
    let mut shell = body(&host).cells;
    for at in [8.0, 26.0] {
        let s = DormerSpec {
            at: at * FT,
            ..d1()
        };
        let d = dormer_layout(&host, face(&host, "south"), &s).unwrap();
        let p = placed(&host, &shell, &d, &s);
        stands_on_its_host(&host, &d, &s, &p, 10.0 / 12.0);
        // The second dormer cuts what the first has left.
        shell = p.host;
        for (i, c) in shell.iter_mut().enumerate() {
            c.parent = i as u32;
        }
    }
}

#[test]
fn claims_that_need_a_host_say_when_there_is_none() {
    let host = built(&[big()]).layout;
    let d = dormer_layout(&host, face(&host, "south"), &d1()).unwrap();
    // A roof that is no dormer has no attic to open, and a dormer opens none where no roof is.
    assert_eq!(attic_room(&host, &host.parts), None);
    assert_eq!(attic_room(&d.roof, &[]), None);
    let away = Aabb {
        min: V3::new(90.0, 90.0, 0.0),
        max: V3::new(91.0, 91.0, 9.0),
    };
    assert!(host_yield(&host.parts, &away).is_empty());
    // Every claim is bounded, as 5.1 asks of a region that is stored.
    let own = assembly_cells(&d.roof.parts);
    let claims: Vec<ConvexRegion> = host_yield(&host.parts, &box_of(&own.cells));
    assert!(!claims.is_empty() && claims.iter().all(ConvexRegion::is_bounded));
    // A face of another roof has no void here.
    let mut stray = face(&host, "south").clone();
    stray.part = 7;
    let r = FaceRect {
        u: 1.0,
        v: 1.0,
        width: 0.5,
        height: 0.5,
    };
    assert_eq!(skylight_void(&host, &stray, &r), None);
    let none: &[RoofPart] = &[];
    assert!(host_yield(none, &away).is_empty());
}

#[test]
fn a_skylight_and_a_flue_in_a_flat_roof() {
    let l = built(&[RoofMember::new(
        MAIN,
        "f",
        rect(9.0, 7.0, 3.0),
        RoofSpec::new(RoofShape::Flat),
    )])
    .layout;
    let shell = body(&l);
    let r = FaceRect {
        u: 2.0,
        v: 2.0,
        width: 1.0,
        height: 1.5,
    };
    let mut claims = vec![skylight_void(&l, &l.faces[0], &r).unwrap()];
    let flue = prism(&block(6.0, 3.0, 6.2, 3.2), 0.0, 5.0);
    claims.extend(passage(&flue.cells, 0.0, &box_of(&shell.cells)));
    let (_, removed) = cut(&shell.cells, &claims);
    let t = l.parts[0].thickness;
    within(total(&removed), (1.5 + 0.04) * t, 1e-6);
}
