//! Doors, windows and openings in runs of glazing (4.4, 8.2), up to Model C's ribbon with its door through the sill wall.
//! `Glazed::host` checks the framed form of H1 (12.3) by points for every guest, and K1 to K6 of the run before and after.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::kernel::{check, Solid};
use orbit_core::kinds::opening::{
    DoorSpec, Host, OpeningSpec, Refusal, Span, Swing, Tall, Up, Void, WindowSpec,
};
use orbit_core::kinds::VoidRole;
use orbit_core::value::FacePos;
use orbit_core::V3;
use wall_util::frames::*;
use wall_util::openings::*;
use wall_util::solids::*;
use wall_util::*;

const EPS: f64 = 1e-6;

fn door<'a>(at: &'a FacePos) -> impl Fn(&Host) -> Result<Void, Refusal> + 'a {
    move |h| DoorSpec::at(at).fitted(h)?.void(h, guest_id(0))
}

/// A window of whole bays.
fn light<'a>(at: &'a FacePos, sill: f64, h: f64) -> impl Fn(&Host) -> Result<Void, Refusal> + 'a {
    move |host| {
        WindowSpec {
            tall: Tall::Height(h),
            sill: Some(Up::Length(sill)),
            ..WindowSpec::at(at)
        }
        .fitted(host)?
        .void(host, guest_id(1))
    }
}

fn wide<'a>(
    at: &'a FacePos,
    w: f64,
    sill: f64,
    h: Span,
) -> impl Fn(&Host) -> Result<Void, Refusal> + 'a {
    move |host| {
        OpeningSpec {
            at,
            width: Span::Length(w),
            height: h,
            sill: Some(Up::Length(sill)),
            profile: None,
            depth: None,
        }
        .void(host, guest_id(2))
    }
}

/// Five bays of 1.2 m, 2.7 m high.
fn five() -> Run {
    glass(&[(0.0, 0.0), (6.0, 0.0)])
}

#[track_caller]
fn refused(g: &Glazed, guests: &[Lay]) -> Refusal {
    match g.host(0, "right", 0.0, guests) {
        Err(e) => e,
        Ok(h) => panic!("admitted at {:?}", h.voids.last().map(|v| (v.u, v.v))),
    }
}

// ---- A door ----

#[test]
fn a_door_fills_its_bay_between_the_faces_of_two_mullions() {
    glazed_both_ways(&[five()], &[], |g| {
        for name in ["right", "left"] {
            let at = FacePos::Bay(2);
            let h = g.host(0, name, 0.0, &[&door(&at)]).unwrap();
            let void = &h.voids[0];
            // The middle bay is the middle of the run from either side: lines at 2.4 and 3.6, 25 mm of mullion on each.
            close(void.u[0], 2.425);
            close(void.u[1], 3.575);
            close(void.v[0], 0.0);
            close(void.v[1], 2.16);
            assert_eq!(void.margins, [0.0; 4]);
            assert_eq!(void.claim(inst(0), name.into()).role, VoidRole::Bay);
            // Out of the bay go the glass and the rail at the foot.
            let mut gone: Vec<&str> = h.removed[0].iter().map(|c| &*c.tag.role).collect();
            gone.sort();
            assert_eq!(gone, ["glass", "rail"]);
            within(
                volume(&h.removed[0]),
                1.15 * (0.05 * 0.1 + 2.11 * 0.024),
                1e-5,
            );

            let spec = g_door(&h, void, &at);
            close(spec.width, 1.15 - 0.12);
            let guest = spec.build(void, &materials()).unwrap();
            sits(void, &guest, &h.body);
            // The guest touches both mullions and the rail above over the whole of their length.
            fills(void, &guest, [1.0, 1.0, 0.0, 1.0]);
        }
    });
}

fn g_door<'a>(h: &Hosted, void: &Void, at: &'a FacePos) -> DoorSpec<'a> {
    let host = Host {
        face: &h.face,
        reversed: false,
        mirrored: false,
        floor: 0.0,
        built: &h.shell,
        voids: &[],
        joined: &[],
    };
    let spec = DoorSpec::at(at).fitted(&host).unwrap();
    let again = spec.void(&host, void.owner).unwrap();
    assert_eq!(again.u, void.u);
    spec
}

#[test]
fn over_a_door_there_are_a_rail_and_a_pane() {
    let run = five().rails(&[1.1, 2.4]);
    glazed_both_ways(&[run], &[], |g| {
        let at = FacePos::Bay(1);
        let h = g.host(0, "right", 0.0, &[&door(&at)]).unwrap();
        let up = |role: &str| -> Vec<[f64; 2]> {
            let of = g.boxes_of(0, 0, &h.body, role);
            of.iter()
                .filter(|b| b[0][0] > 1.2 && b[0][1] < 2.4)
                .map(|b| b[2])
                .collect()
        };
        let same = |got: Vec<[f64; 2]>, want: &[[f64; 2]]| {
            assert_eq!(got.len(), want.len(), "{got:?}");
            for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
                within(*g, *w, 1e-5);
            }
        };
        // The transom, the run's own rail at 2.4 and the head.
        same(up("rail"), &[[2.16, 2.21], [2.375, 2.425], [2.65, 2.7]]);
        same(up("glass"), &[[2.21, 2.375], [2.425, 2.65]]);
        // The other bays are as they were.
        let before = g.boxes(0, 0, "glass").len();
        assert_eq!((before, g.boxes_of(0, 0, &h.body, "glass").len()), (15, 14));
    });
}

#[test]
fn a_rail_too_near_to_the_transom_is_left_out() {
    // At 2.2 it would lie on the transom's place, 2.16 to 2.21.
    glazed_both_ways(&[five().rails(&[2.25])], &[], |g| {
        let at = FacePos::Bay(1);
        let h = g.host(0, "right", 0.0, &[&door(&at)]).unwrap();
        let rails = g.boxes_of(0, 0, &h.body, "rail");
        let here = rails.iter().filter(|b| b[0][0] > 1.2 && b[0][1] < 2.4);
        assert_eq!(here.count(), 2);
        let there = rails.iter().filter(|b| b[0][0] < 1.2);
        assert_eq!(there.count(), 3);
    });
}

// ---- Positions ----

#[test]
fn a_guest_goes_to_the_nearest_bays_it_fills() {
    use FacePos::*;
    // The bays, seen from the right of the path, and the edge of the void in each.
    let left = [0.05, 1.225, 2.425, 3.625, 4.825];
    let rows = [
        (Center, 2),
        (At(3.1), 2),
        (At(3.7), 3),
        (Left(0.3), 0),
        (Right(0.3), 4),
        (Start(1.3), 1),
        (End(1.3), 3),
        (Spread(1, 5), 1),
        (Offset(std::sync::Arc::new(Center), 1.2), 3),
        (Bay(4), 4),
        (Bay(0), 0),
    ];
    glazed_both_ways(&[five()], &[], |g| {
        for (at, bay) in &rows {
            let h = g.host(0, "right", 0.0, &[&door(at)]).unwrap();
            within(h.voids[0].u[0], left[*bay], EPS);
        }
        // From the other side the bays are counted from the other end, and `start` stays where the path starts.
        for (at, bay) in [(Bay(0), 0), (Bay(3), 3), (Start(0.3), 4), (Left(0.3), 0)] {
            let h = g.host(0, "left", 0.0, &[&door(&at)]).unwrap();
            within(h.voids[0].u[0], left[bay], EPS);
        }
    });
}

#[test]
fn an_opening_of_several_bays_takes_the_mullions_between() {
    glazed_both_ways(&[five()], &[], |g| {
        // From the face at 1.225 to that at 3.575; the rail over it goes under what is left of the mullion.
        let at = FacePos::Bay(1);
        let lay = wide(&at, 2.35, 0.0, Span::Length(2.0));
        let h = g.host(0, "right", 0.0, &[&lay]).unwrap();
        close(h.voids[0].u[0], 1.225);
        close(h.voids[0].u[1], 3.575);
        let gone = h.removed[0].iter().filter(|c| &*c.tag.role == "mullion");
        within(volume(gone), 0.05 * 0.1 * 2.0, 1e-7);
        let over = g.boxes_of(0, 0, &h.body, "mullion");
        let stub: Vec<_> = over.iter().filter(|b| b[2][0] > 1.0).collect();
        assert_eq!(stub.len(), 1);
        within(stub[0][2][0], 2.05, 1e-5);
    });
}

#[test]
fn an_opening_of_full_size_leaves_the_outer_frame() {
    glazed_both_ways(&[five()], &[], |g| {
        let at = FacePos::Center;
        let lay = |host: &Host| {
            OpeningSpec {
                at: &at,
                width: Span::Full,
                height: Span::Full,
                sill: None,
                profile: None,
                depth: None,
            }
            .void(host, guest_id(0))
        };
        let h = g.host(0, "right", 0.0, &[&lay]).unwrap();
        close(h.voids[0].u[0], 0.05);
        close(h.voids[0].u[1], 5.95);
        close(h.voids[0].v[1], 2.65);
        // Two posts and the rail at the head.
        within(volume(&h.body), 0.1 * (2.0 * 0.05 * 2.7 + 5.9 * 0.05), 1e-6);
    });
}

#[test]
fn an_opening_light_has_a_rail_on_each_side_of_it() {
    glazed_both_ways(&[five()], &[], |g| {
        let at = FacePos::Bay(3);
        let h = g.host(0, "right", 0.0, &[&light(&at, 1.0, 1.0)]).unwrap();
        let rails = g.boxes_of(0, 0, &h.body, "rail");
        let up: Vec<[f64; 2]> = rails
            .iter()
            .filter(|b| b[0][0] > 3.6 && b[0][1] < 4.8)
            .map(|b| b[2])
            .collect();
        let want = [[0.0, 0.05], [0.95, 1.0], [2.0, 2.05], [2.65, 2.7]];
        assert_eq!(up.len(), 4);
        for (g, w) in up.iter().flatten().zip(want.iter().flatten()) {
            within(*g, *w, 1e-5);
        }
        let guest = WindowSpec::at(&at)
            .build(&h.voids[0], &materials())
            .unwrap();
        sits(&h.voids[0], &guest, &h.body);
        fills(&h.voids[0], &guest, [1.0; 4]);
    });
}

#[test]
fn guests_share_a_run() {
    glazed_both_ways(&[five()], &[], |g| {
        // A door, a light over it with a rail between, and a light in the next bay.
        let (one, two) = (FacePos::Bay(1), FacePos::Bay(2));
        let guests: [Lay; 3] = [&door(&one), &light(&one, 2.21, 0.3), &light(&two, 0.5, 1.0)];
        let h = g.host(0, "right", 0.0, &guests).unwrap();
        assert!(h.removed.iter().all(|r| !r.is_empty()));
        for (i, a) in h.removed.iter().enumerate() {
            for b in &h.removed[i + 1..] {
                let both: Vec<_> = a.iter().chain(b).cloned().collect();
                check::k2(&both).unwrap();
            }
        }
    });
}

// ---- What is refused ----

#[test]
fn what_has_no_place_in_a_run_is_refused() {
    glazed_both_ways(&[five()], &[], |g| {
        let (at, center) = (FacePos::Bay(1), FacePos::Center);
        let code = |guests: &[Lay]| refused(g, guests).code;
        let no_bay = FacePos::Bay(5);
        assert_eq!(code(&[&door(&no_bay)]), codes::E_RANGE);
        // One metre is no whole number of bays.
        let one = wide(&at, 1.0, 0.0, Span::Length(2.0));
        let e = refused(g, &[&one]);
        assert_eq!(e.code, codes::E_RANGE);
        assert!(e.message.contains("1.150 m"), "{}", e.message);
        // Under the rail at the head there are 2.65 m.
        assert_eq!(code(&[&light(&at, 1.0, 1.651)]), codes::E_OPENING_OFF_FACE);
        assert!(g.host(0, "right", 0.0, &[&light(&at, 1.0, 1.65)]).is_ok());
        assert_eq!(code(&[&light(&at, 0.01, 1.0)]), codes::E_RANGE);
        assert_eq!(code(&[&light(&at, -1.0, 0.9)]), codes::E_OPENING_OFF_FACE);
        // Twice the same bay, and two lights with less than a rail between them.
        let twice: [Lay; 2] = [&door(&at), &door(&at)];
        assert_eq!(code(&twice), codes::E_OPENING_OVERLAP);
        let near: [Lay; 2] = [&light(&at, 0.5, 1.0), &light(&at, 1.549, 0.5)];
        assert_eq!(code(&near), codes::E_OPENING_OVERLAP);
        let niche = |h: &Host| {
            OpeningSpec {
                at: &center,
                width: Span::Length(1.15),
                height: Span::Length(1.0),
                sill: None,
                profile: None,
                depth: Some(0.05),
            }
            .void(h, guest_id(0))
        };
        assert_eq!(code(&[&niche]), codes::E_ANCHOR);
        // Not only the code: each of them says what is wrong in lengths.
        let e = refused(g, &twice);
        assert!(e.message.contains("50.0 mm"), "{}", e.message);
    });
}

#[test]
fn a_guest_needs_the_two_mullions_beside_it() {
    // At a glass corner there is no post, and a run that a wall shortens has its end mullion further in.
    let corner = glass(&[(0.0, 0.0), (3.6, 0.0), (3.6, 2.4)]).no_posts();
    glazed_both_ways(&[corner], &[], |g| {
        let (last, middle) = (FacePos::Bay(2), FacePos::Bay(1));
        let e = g.host(0, "e0", 0.0, &[&door(&last)]);
        assert_eq!(e.err().unwrap().code, codes::E_OPENING_OFF_FACE);
        assert!(g.host(0, "e0", 0.0, &[&door(&middle)]).is_ok());
    });
    let w = wall(&[(6.0, -2.0), (6.0, 2.0)], 0.4);
    glazed_both_ways(&[five()], &[w], |g| {
        let (last, first) = (FacePos::Bay(4), FacePos::Bay(0));
        assert_eq!(refused(g, &[&door(&last)]).code, codes::E_OPENING_OFF_FACE);
        assert!(g.host(0, "right", 0.0, &[&door(&first)]).is_ok());
    });
}

// ---- Model C ----

/// The ribbon of Model C over its sill wall: 8.2 m along the south and 5.4 m along the east.
fn ribbon() -> (Run, Wall) {
    let line = [(3.4, 1.4), (11.6, 1.4), (11.6, 6.8)];
    let run = Run {
        rails: vec![1.1],
        ..glass_along(path(&line, false, &["south", "east"]))
    };
    let run = run.bays(1.1).no_posts().from_to(0.95, 2.7);
    let sill = along(path(&line, false, &["south", "east"]), 0.3).from_to(0.0, 0.95);
    (run, sill)
}

#[test]
fn model_c_the_terrace_door_goes_through_the_ribbon_and_the_sill_wall() {
    let (run, sill) = ribbon();
    glazed_both_ways(&[run], &[sill], |g| {
        // 8.2 / 1.1 = 7.45: 7 bays of 1.171 m; 5.4 / 1.1 = 4.9: 5 of 1.08 m.
        let [south, east] = g.glazing[0].bays.as_slice() else {
            panic!()
        };
        assert_eq!((south.count, east.count), (7, 5));
        within(south.width, 1.171, 0.0005);
        within(east.width, 1.08, EPS);

        let at = FacePos::Bay(2);
        let lay = |h: &Host| {
            DoorSpec {
                swing: Swing::Out,
                ..DoorSpec::at(&at)
            }
            .fitted(h)?
            .void(h, guest_id(0))
        };
        let h = g.host(0, "south", 0.0, &[&lay]).unwrap();
        let void = &h.voids[0];
        within(void.rough_width(), 1.121, 0.0005);
        // The door stands on the floor, 950 mm below the foot of the ribbon.
        close(void.v[0], -0.95);
        close(void.v[1], 2.16 - 0.95);
        let spec = DoorSpec {
            swing: Swing::Out,
            ..g_door(&h, void, &at)
        };
        within(spec.width, 1.001, 0.0005);
        close(spec.width, void.rough_width() - 0.12);

        // The claim on the sill wall: through all of its 300 mm, though the ribbon is 100 mm deep.
        let (face, _) = g.walls.face(0, "south");
        let claim = void.claim_below(inst(1), &face, 0.95).expect("a claim");
        assert_eq!((claim.role, claim.face.clone()), (VoidRole::Support, None));
        assert!(claim.region.iter().all(|r| r.is_bounded()));
        let shell = g.walls.cells(0);
        let (body, removed) = Solid { cells: shell }.subtract_region(&claim.region[0]);
        check_cells(&body.cells);
        within(removed.volume(), void.rough_width() * 0.95 * 0.3, 1e-5);

        // The door in both.
        let guest = spec.build(void, &materials()).unwrap();
        let both: Vec<_> = h.body.iter().chain(&body.cells).cloned().collect();
        check::k2(&both).unwrap();
        sits(void, &guest, &both);
        let leaf = local(void, &role(&guest, "leaf")[0]);
        within(leaf[1][1] - leaf[1][0], 2.1, 1e-5);
        // Its transom: a rail at 2.16 and a pane up to the rail at the head.
        let panes = g.boxes_of(0, 0, &h.body, "glass");
        let over: Vec<_> = panes.iter().filter(|b| b[2][0] > 2.2).collect();
        assert_eq!(over.len(), 1);
        within(over[0][2][0], 2.21, 1e-5);
        within(over[0][2][1], 2.65, 1e-5);
    });
}

#[test]
fn a_guest_that_stays_in_the_run_claims_nothing_below_it() {
    let (run, sill) = ribbon();
    glazed_both_ways(&[run], &[sill], |g| {
        let at = FacePos::Bay(2);
        let h = g.host(0, "south", 0.0, &[&light(&at, 0.0, 1.0)]).unwrap();
        let (south, _) = g.walls.face(0, "south");
        assert!(h.voids[0].claim_below(inst(1), &south, 0.95).is_none());
        // Nor from the other leg of the sill wall, whichever height it has.
        let d = g.host(0, "south", 0.0, &[&door(&at)]).unwrap();
        let (east, _) = g.walls.face(0, "east");
        assert!(d.voids[0].claim_below(inst(1), &east, 0.95).is_none());
        assert!(d.voids[0].claim_below(inst(1), &south, 0.95).is_some());
    });
}

#[test]
fn model_c_the_shaft_closes_the_open_side_of_the_tower() {
    // Stone 400 mm thick round three sides up to 6 m, and glass across the fourth from end to start, up to 8.3 m.
    let tower = wall(&[(0.0, 0.0), (0.0, 3.0), (4.0, 3.0), (4.0, 0.0)], 0.4).from_to(0.0, 6.0);
    let shaft = glass(&[(4.0, 0.0), (0.0, 0.0)]).from_to(0.0, 8.3);
    glazed_both_ways(&[shaft], &[tower], |g| {
        // 4 / 1.2 = 3.33: three bays. Below 6 m the stone takes 200 mm of the first and the last.
        let m = g.boxes(0, 0, "mullion");
        let low: Vec<f64> = m
            .iter()
            .filter(|b| b[2][0] < 1.0)
            .map(|b| b[0][0])
            .collect();
        let high: Vec<f64> = m
            .iter()
            .filter(|b| b[2][1] > 8.0)
            .map(|b| b[0][0])
            .collect();
        for (got, want) in low.iter().zip([0.2, 1.3083, 2.6417, 3.75]) {
            within(*got, want, 1e-4);
        }
        for (got, want) in high.iter().zip([0.0, 1.3083, 2.6417, 3.95]) {
            within(*got, want, 1e-4);
        }
        assert_eq!((low.len(), high.len()), (4, 4));
        // A level head from end to end, all of it frame.
        let top = V3::Z * 8.29;
        let cells = g.solids[0].cells.clone();
        let cut = orbit_core::Plane::through(top, V3::Z);
        within(Solid { cells }.section(&cut).area(), 0.4, 1e-5);
    });
}
