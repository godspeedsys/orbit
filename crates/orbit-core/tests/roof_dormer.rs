//! Case 11 of 6.11: the dormer sweep and model B's dormer (6.7, 9.7), and the refusals of 6.7.

#[path = "roof_model.rs"]
mod roof_model;
use roof_model::*;

use orbit_core::diag::codes;
use orbit_core::kinds::roof::assembly::{tiles, under_region};
use orbit_core::kinds::roof::dormer::{dormer_layout, DormerLayout, DormerSpec};
use orbit_core::kinds::roof::layout::{height, RoofMember};
use orbit_core::kinds::roof::part::{shell_at, steepness, RoofError};
use orbit_core::kinds::roof::shapes::{RoofShape, RoofSpec};
use orbit_core::kinds::{EdgeKind, RoofFace, RoofLayout};
use orbit_core::{Frame, InstId, V2, V3};

const D1: InstId = InstId(5);
const HOST_PITCH: f64 = 10.0 / 12.0;

fn face<'a>(l: &'a RoofLayout, label: &str) -> &'a RoofFace {
    l.faces
        .iter()
        .find(|f| f.label.as_deref() == Some(label))
        .expect("a face of that label")
}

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

#[track_caller]
fn refused(l: &RoofLayout, label: &str, s: &DormerSpec, code: &str) -> RoofError {
    match dormer_layout(l, face(l, label), s) {
        Ok(_) => panic!("a dormer where {code} was expected"),
        Err(e) => {
            assert_eq!(e.code, code, "{e}");
            e
        }
    }
}

#[test]
fn roof_6_11_case_11_model_b_dormer() {
    let host = cross_gable(&MODEL_B).layout;
    let d = dormer_layout(&host, face(&host, "south"), &d1()).unwrap();
    let near = |got: f64, want: f64| within(got / FT, want, 0.0051);
    near(d.roof.plate, 25.58);
    near(d.roof.ridge, 28.79);
    near(d.dies, 11.65);
    near(d.base, 22.0);
    near(d.attic_ends, 12.10);
    // The undersides meet at 28.08 ft, on both.
    let end = v(26.0 * FT, d.attic_ends);
    near(shell_at(&host.parts, end).unwrap().0, 28.08);
    close(
        shell_at(&host.parts, end).unwrap().0,
        d.roof.parts[0].surfaces().under(end),
    );
    // And the tops where the ridge dies.
    let end = v(26.0 * FT, d.dies);
    close(shell_at(&host.parts, end).unwrap().1, d.roof.ridge);
    // The walls start at the host's top at the front line: 21.58 ft.
    close(d.root, d.roof.plate - 4.0 * FT);
}

#[test]
fn roof_6_11_case_11_model_b_dormer_in_plan() {
    let host = cross_gable(&MODEL_B).layout;
    let d = dormer_layout(&host, face(&host, "south"), &d1()).unwrap();
    let ft = |x: f64, y: f64| v(x * FT, y * FT);
    let same = |a: (V2, V2), b: (V2, V2)| {
        assert!(
            (a.0 - b.0).length() + (a.1 - b.1).length() < 1e-9,
            "{a:?} {b:?}"
        )
    };
    // Three wall lines, the outside on the right of each, meeting at the front corners.
    let cheek = 3.0 + (4.0 + 0.5) / HOST_PITCH;
    same(d.front, (ft(23.5, 3.0), ft(28.5, 3.0)));
    same(d.right, (ft(28.5, 3.0), ft(28.5, cheek)));
    same(d.left, (ft(23.5, cheek), ft(23.5, 3.0)));
    // The attic polygon: the footprint less the walls, on to where the undersides meet.
    let a = d.roof.attic.clone().unwrap();
    let e = d.attic_ends / FT;
    assert!(same_polygon(
        &a,
        &[ft(24.0, 3.5), ft(28.0, 3.5), ft(28.0, e), ft(24.0, e)],
        1e-9
    ));
    // One part, a gable in front and eaves beside it, to the farther of the two meetings.
    let p = &d.roof.parts[0];
    let kinds: Vec<EdgeKind> = p.edges.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [
            EdgeKind::Gable,
            EdgeKind::Eave,
            EdgeKind::Open,
            EdgeKind::Eave
        ]
    );
    has_polygon(
        &d.roof
            .outline
            .pts
            .clone()
            .chunks(4)
            .map(<[V2]>::to_vec)
            .collect::<Vec<_>>(),
        &[(23.5, 3.0), (28.5, 3.0), (28.5, e), (23.5, e)].map(|p| (p.0 * FT, p.1 * FT)),
    );
    let labels: Vec<Option<&str>> = d.roof.faces.iter().map(|f| f.label.as_deref()).collect();
    assert_eq!(labels, [Some("right"), Some("left")]);
}

#[test]
fn what_shows_of_a_dormer_is_what_lies_above_the_host() {
    let host = cross_gable(&MODEL_B).layout;
    let d = dormer_layout(&host, face(&host, "south"), &d1()).unwrap();
    let own = &d.roof.parts[0];
    let s = own.surfaces();
    let mut seen = 0;
    for q in samples(&own.footprint, 0.3, 60) {
        if d.roof
            .faces
            .iter()
            .flat_map(|f| &f.plan)
            .any(|p| to_boundary(p, q) < 1e-6)
        {
            continue;
        }
        let above = own.covers(q) && s.top(q) > shell_at(&host.parts, q).unwrap().1;
        let on: Vec<&RoofFace> = d
            .roof
            .faces
            .iter()
            .filter(|f| f.plan.iter().any(|p| in_polygon(p, q)))
            .collect();
        assert_eq!(on.len(), usize::from(above), "{q:?}");
        if above {
            close(height(on[0], q), s.top(q));
            seen += 1;
        }
    }
    assert!(seen > 500);
    assert!(d.roof.eave > d.root && d.roof.eave < d.roof.plate + 0.15 * steepness(1.0) * FT * 4.0);
}

/// The geometry a dormer has to have wherever it stands: its cheeks are triangles on the host's top surface, its ridge
/// lines end on the host's surfaces, and its attic is open to the host's and nowhere to the sky.
#[track_caller]
fn valid(host: &RoofLayout, f: &RoofFace, spec: &DormerSpec, d: &DormerLayout) {
    let own = &d.roof.parts[0];
    let s = own.surfaces();
    let at = |q: V2| shell_at(&host.parts, q).expect("over the host");
    let (along, inward) = (f.frame.x.xy(), f.frame.x.xy().perp());
    let origin = f.frame.origin.xy();
    let point = |u: f64, y: f64| origin + along * u + inward * y;
    // The front wall: a rectangle on the host, `face` high at its outer face.
    for q in [d.front.0, d.front.1] {
        close(at(q).1 + spec.face, d.roof.plate);
        close(s.under(q), d.roof.plate);
    }
    // Each cheek touches the host: it stands on it at the front, and at its far end the host has risen past its head.
    for ((a, b), front, side) in [(d.right, d.right.0, -1.0), (d.left, d.left.1, 1.0)] {
        assert!((b - a).length() > spec.face, "a cheek of {:?}", (a, b));
        let far = if front == a { b } else { a };
        let head = |q: V2| s.under(q + along * (side * spec.wall_thickness));
        assert!(at(front).1 < head(front));
        close(at(far).1, head(far));
        // Not before that: a little nearer the front there is still wall.
        let nearer = far + (front - far) * 0.01;
        assert!(at(nearer).1 < head(nearer));
    }
    // The ridge dies into the top and the ceiling into the soffit.
    close(at(point(spec.at, d.dies)).1, d.roof.ridge);
    close(
        at(point(spec.at, d.attic_ends)).0,
        s.under(point(spec.at, d.attic_ends)),
    );
    assert!(d.roof.ridge < host.ridge);
    // Beyond the end nothing of the dormer is above the host, in or under the shell.
    let end = d.dies.max(d.attic_ends);
    for k in 0..=20 {
        let q = point(spec.at + spec.width * (k as f64 / 20.0 - 0.5), end);
        assert!(s.top(q) <= at(q).1 + 1e-9 && s.under(q) <= at(q).0 + 1e-9);
    }
    // The attic polygon has area, lies in the footprint and is as wide as the room between the walls.
    let attic = d.roof.attic.as_ref().unwrap();
    within(
        area(attic),
        (spec.width - 2.0 * spec.wall_thickness)
            * (d.attic_ends - spec.setback - spec.wall_thickness),
        1e-9,
    );
    assert!(attic.iter().all(|q| own.covers(*q)));
}

#[test]
fn roof_6_11_case_11_dormer_sweep() {
    // The main roof of model B alone, and every setback from 300 mm to the ridge.
    for (spec, fit) in [
        (d1(), 9),
        (
            DormerSpec {
                pitch: None,
                ..DormerSpec::new(D1, "d1", 3.0)
            },
            11,
        ),
        (
            DormerSpec {
                face: 0.9,
                pitch: Some(0.25),
                ..DormerSpec::new(D1, "d1", 8.0)
            },
            20,
        ),
    ] {
        let host = built(&[big()]).layout;
        let ridge_at = 13.0 * FT;
        let (mut fits, mut above, mut last) = (0, 0, true);
        let mut setback = 0.3;
        while setback <= ridge_at + 1e-9 {
            let s = DormerSpec {
                setback,
                ..spec.clone()
            };
            match dormer_layout(&host, face(&host, "south"), &s) {
                Ok(d) => {
                    assert!(last, "a dormer fits behind one that does not");
                    valid(&host, face(&host, "south"), &s, &d);
                    fits += 1;
                }
                Err(e) => {
                    assert_eq!(e.code, codes::E_DORMER_ABOVE_RIDGE, "{setback}: {e}");
                    let own = shell_at(&host.parts, v(s.at, setback)).unwrap().1
                        + s.face
                        + s.width / 2.0 * s.pitch.unwrap_or(HOST_PITCH)
                        + s.thickness * steepness(s.pitch.unwrap_or(HOST_PITCH));
                    // Too high on the top, or with a thinner shell than the host's, on the underside alone: then the
                    // ceiling passes over the host's soffit and there is no line to end the attic at.
                    let rise = |t: f64, k: f64| t * steepness(k);
                    let own_under = own - rise(s.thickness, s.pitch.unwrap_or(HOST_PITCH));
                    let host_under = host.ridge - rise(HOST_PITCH * FT, HOST_PITCH);
                    let (mine, theirs) = if own >= host.ridge - 1e-6 {
                        (own, host.ridge)
                    } else {
                        (own_under, host_under)
                    };
                    assert!(mine >= theirs - 1e-6);
                    assert!(e.message.contains(&format!("{mine:.3}")), "{e}");
                    if own < host.ridge || setback < ridge_at - 1e-3 {
                        assert!(e.message.contains(&format!("{theirs:.3}")), "{e}");
                    }
                    (above, last) = (above + 1, false);
                }
            }
            setback += 0.1;
        }
        // By hand: the greatest setback at which the underside of the ridge is still below the host's.
        let k = spec.pitch.unwrap_or(HOST_PITCH);
        let room = 13.0 * FT - HOST_PITCH * FT * steepness(HOST_PITCH) / HOST_PITCH;
        let most = room - (spec.face + k * spec.width / 2.0) / HOST_PITCH;
        assert_eq!(
            (fits, ((most - 0.3) / 0.1).floor() as i32 + 1),
            (fit, fit),
            "{above} do not fit"
        );
    }
}

#[test]
fn a_dormer_level_with_the_ridge_is_not_below_it() {
    let host = built(&[big()]).layout;
    // As thick a shell as the host's, so that the undersides are no higher than the tops.
    let mut s = DormerSpec {
        thickness: 0.9 * FT,
        ..d1()
    };
    let own = |s: &DormerSpec| {
        let d = dormer_layout(&host, face(&host, "south"), s).unwrap();
        d.roof.ridge
    };
    s.face += host.ridge - own(&s);
    refused(&host, "south", &s, codes::E_DORMER_ABOVE_RIDGE);
    s.face -= 0.002;
    assert!(dormer_layout(&host, face(&host, "south"), &s).is_ok());
}

#[test]
fn a_dormer_whose_attic_would_pass_over_the_ridge_is_refused() {
    // A thin host and a thick dormer: the tops meet and the undersides do not.
    let mut thin = big();
    thin.spec.thickness = 0.06;
    let host = built(&[thin]).layout;
    let mut s = DormerSpec {
        thickness: 0.06,
        ..d1()
    };
    let d = dormer_layout(&host, face(&host, "south"), &s).unwrap();
    // Raised until its top ridge is 5 mm below the host's, with 12:12 against 10:12 the underside is still below.
    s.face += host.ridge - d.roof.ridge - 0.005;
    assert!(dormer_layout(&host, face(&host, "south"), &s).is_ok());
    // A shell of 20 mm of the same height has its underside above the host's.
    let lost = (s.thickness - 0.02) * steepness(1.0);
    let thinner = DormerSpec {
        thickness: 0.02,
        face: s.face + lost,
        ..s
    };
    let e = refused(&host, "south", &thinner, codes::E_DORMER_ABOVE_RIDGE);
    assert!(e.message.contains("underside"), "{e}");
}

#[test]
fn a_dormer_stays_on_its_plane() {
    let host = cross_gable(&MODEL_B).layout;
    // Into the valley of the wing, over the rake, and along the eave until it is clear of both.
    let e = refused(
        &host,
        "south",
        &DormerSpec {
            at: 20.0 * FT,
            ..d1()
        },
        codes::E_DORMER_OFF_FACE,
    );
    assert!(
        e.message.contains("valley") || e.message.contains("step"),
        "{e}"
    );
    let e = refused(
        &host,
        "south",
        &DormerSpec {
            at: 34.0 * FT,
            ..d1()
        },
        codes::E_DORMER_OFF_FACE,
    );
    assert!(e.message.contains("edge of the roof"), "{e}");
    for at in [24.0, 26.0, 31.0] {
        assert!(dormer_layout(
            &host,
            face(&host, "south"),
            &DormerSpec {
                at: at * FT,
                ..d1()
            }
        )
        .is_ok());
    }
    // The north slope has room everywhere, measured from its own left end.
    let d = dormer_layout(&host, face(&host, "north"), &d1()).unwrap();
    assert!((d.front.0 - v((34.0 - 23.5) * FT, 23.0 * FT)).length() < 1e-9);
    valid(&host, face(&host, "north"), &d1(), &d);

    // On a hip roof the plane ends at the hips.
    let hip = RoofMember::new(
        MAIN,
        "h",
        rect(12.0, 9.0, 3.0),
        spec(RoofShape::Hip, HOST_PITCH),
    );
    let hip = built(&[hip]).layout;
    let small = DormerSpec {
        width: 1.2,
        face: 0.8,
        ..DormerSpec::new(D1, "d1", 6.0)
    };
    let d = dormer_layout(&hip, face(&hip, "south"), &small).unwrap();
    valid(&hip, face(&hip, "south"), &small, &d);
    let e = refused(
        &hip,
        "south",
        &DormerSpec {
            at: 1.5,
            ..small.clone()
        },
        codes::E_DORMER_OFF_FACE,
    );
    assert!(e.message.contains("hip"), "{e}");
}

#[test]
fn a_dormer_in_the_wing_of_a_house() {
    // The ridge of the wing counts, not that of the house: 28.7 ft of dormer fits under neither, 25 ft only under the wing.
    let host = cross_gable(&Wing {
        proud: 12.0,
        ..MODEL_B
    })
    .layout;
    let small = DormerSpec {
        at: 5.0 * FT,
        width: 3.0 * FT,
        setback: 1.0 * FT,
        face: 2.0 * FT,
        ..d1()
    };
    let d = dormer_layout(&host, face(&host, "near"), &small).unwrap();
    valid(&host, face(&host, "near"), &small, &d);
    let tall = DormerSpec {
        face: 5.0 * FT,
        ..small
    };
    let e = refused(&host, "near", &tall, codes::E_DORMER_ABOVE_RIDGE);
    assert!(
        e.message.contains(&format!(
            "{:.3}",
            (25.0 + 10.0 / 12.0 * steepness(1.0)) * FT
        )),
        "{e}"
    );
}

#[test]
fn a_dormer_on_a_turned_and_mirrored_roof() {
    let (sin, cos) = (0.6, 0.8);
    let plain = built(&[big()]).layout;
    let a = dormer_layout(&plain, face(&plain, "south"), &d1()).unwrap();
    for mirror in [1.0, -1.0] {
        let frame = Frame {
            origin: V3::new(-40.0, 12.0, 0.0),
            x: V3::new(cos, sin, 0.0),
            y: V3::new(-sin, cos, 0.0) * mirror,
            z: V3::Z,
        };
        let host = built(&[RoofMember { frame, ..big() }]).layout;
        let d = dormer_layout(&host, face(&host, "south"), &d1()).unwrap();
        valid(&host, face(&host, "south"), &d1(), &d);
        for (x, y) in [
            (a.roof.ridge, d.roof.ridge),
            (a.roof.eave, d.roof.eave),
            (a.dies, d.dies),
            (a.attic_ends, d.attic_ends),
        ] {
            close(x, y);
        }
    }
}

#[test]
fn a_dormer_refuses_what_is_no_dormer() {
    let host = built(&[big()]).layout;
    let changes: [fn(&mut DormerSpec); 7] = [
        |s| s.width = 0.3,
        |s| s.width = f64::NAN,
        |s| s.face = 0.0,
        |s| s.setback = -0.1,
        |s| s.thickness = 0.0,
        |s| s.pitch = Some(0.0),
        |s| s.at = f64::INFINITY,
    ];
    for c in changes {
        let mut s = d1();
        c(&mut s);
        refused(&host, "south", &s, codes::E_RANGE);
    }
    let flat = RoofMember::new(
        MAIN,
        "f",
        rect(9.0, 9.0, 3.0),
        RoofSpec::new(RoofShape::Flat),
    );
    let flat = built(&[flat]).layout;
    assert_eq!(flat.faces.len(), 1);
    let e = dormer_layout(&flat, &flat.faces[0], &d1()).unwrap_err();
    assert_eq!(e.code, codes::E_RANGE);
}

#[test]
fn the_room_claim_is_bounded_by_the_attic_polygon() {
    // 12.3 G5: below the underside planes, over the polygon. Inside the claim there is host shell, and at its end none.
    let host = cross_gable(&MODEL_B).layout;
    let d = dormer_layout(&host, face(&host, "south"), &d1()).unwrap();
    let attic = d.roof.attic.clone().unwrap();
    let claim = under_region(&d.roof.parts[0], &attic);
    let holds = |p: V3| claim.planes.iter().all(|h| h.n.dot(p) <= h.d + 1e-9);
    let inside = |x: f64, y: f64| {
        let (u, t) = shell_at(&host.parts, v(x * FT, y * FT)).unwrap();
        holds(V3::new(x * FT, y * FT, (u + t) / 2.0))
    };
    assert!(inside(26.0, 5.0) && inside(24.1, 7.0));
    assert!(!inside(23.9, 5.0) && !inside(26.0, 3.4) && !inside(26.0, 12.2));
    let (u, _) = shell_at(&host.parts, v(26.0 * FT, d.attic_ends - 0.01)).unwrap();
    assert!(holds(V3::new(26.0 * FT, d.attic_ends - 0.01, u + 1e-4)));
    assert_eq!(tiles(&d.roof.parts[0])[0], d.roof.parts[0].footprint);
}
