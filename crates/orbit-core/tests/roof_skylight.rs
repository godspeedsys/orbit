//! Case 12 of 6.11: where a skylight may lie (6.8), as a rule on the trimmed planes, and the extent of a face (6.9).

#[path = "roof_model.rs"]
mod roof_model;
use roof_model::*;

use orbit_core::diag::codes;
use orbit_core::kinds::roof::layout::RoofMember;
use orbit_core::kinds::roof::part::steepness;
use orbit_core::kinds::roof::shapes::{RoofShape, RoofSpec};
use orbit_core::kinds::roof::skylight::{face_extent, place_skylight, FaceRect, InTheWay, MARGIN};
use orbit_core::kinds::{RoofFace, RoofLayout};
use orbit_core::V2;

fn face<'a>(l: &'a RoofLayout, label: &str) -> &'a RoofFace {
    l.faces
        .iter()
        .find(|f| f.label.as_deref() == Some(label))
        .unwrap()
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

fn at(u: f64, v: f64) -> FaceRect {
    FaceRect {
        u,
        v,
        width: 0.78,
        height: 1.18,
    }
}

fn try_at(l: &RoofLayout, label: &str, r: &FaceRect) -> Result<(), String> {
    place_skylight(l, face(l, label), r, &InTheWay::default()).map_err(|e| {
        assert_eq!(e.code, codes::E_SKYLIGHT_OFF_FACE, "{e}");
        e.message
    })
}

#[test]
fn roof_6_11_case_12_across_a_hip() {
    let l = roof(RoofShape::Hip, 0.75);
    // The hip from (0, 0) runs up the south face at 45 degrees in plan.
    let e = try_at(&l, "south", &at(1.0, 1.0)).unwrap_err();
    assert!(e.contains("a hip") && e.contains("top surface"), "{e}");
    assert!(try_at(&l, "south", &at(4.6, 1.0)).is_ok());
}

#[test]
fn roof_6_11_case_12_below_the_ridge() {
    // 12:12, T 250 mm: the mouth on the underside is 250 mm further up, so 350 mm below the ridge are needed.
    let l = roof(RoofShape::Gable, 1.0);
    let slope = 4.0 * 2f64.sqrt();
    within(face_extent(&l, face(&l, "south")).unwrap().y, slope, 1e-9);
    let below = |d: f64| try_at(&l, "south", &at(4.0, slope - d - 1.18));
    let e = below(0.26).unwrap_err();
    assert!(
        e.contains("a ridge") && e.contains("underside") && e.contains("0.090"),
        "{e}"
    );
    assert!(below(0.36).is_ok());
    assert!(below(0.349).is_err() && below(0.351).is_ok());
    // On the top surface alone 100 mm would do: nearer than that it is refused there already.
    let e = below(0.05).unwrap_err();
    assert!(e.contains("top surface") && e.contains("0.050"), "{e}");
}

#[test]
fn roof_6_11_case_12_on_the_wall_head() {
    let l = roof(RoofShape::Gable, 0.25);
    let heads = InTheWay {
        under: vec![vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 0.2), v(0.0, 0.2)]],
        ..InTheWay::default()
    };
    let place = |v: f64| place_skylight(&l, face(&l, "south"), &at(4.0, v), &heads);
    let e = place(0.1).unwrap_err();
    assert_eq!(e.code, codes::E_SKYLIGHT_OFF_FACE);
    assert!(
        e.message.contains("a wall") && e.message.contains("underside"),
        "{e}"
    );
    // The shaft leans 62.5 mm up the slope; the wall takes 200 mm of plan, and 100 mm of margin in the plane.
    let least = 0.2 * steepness(0.25) + MARGIN - 0.25 * 0.25;
    assert!(place(least - 1e-3).is_err() && place(least + 1e-3).is_ok());
    let short = least - 0.1;
    assert!(e.message.contains(&format!("{short:.3}")), "{e}");
    // Without the wall the same place is legal.
    assert!(try_at(&l, "south", &at(4.0, 0.1)).is_ok());
}

#[test]
fn roof_6_11_case_12_beside_the_valley_of_model_b() {
    let l = cross_gable(&MODEL_B).layout;
    // On the west slope of the wing, `u` runs south from the main wall line and `v` up to the wing's ridge.
    let f = face(&l, "near");
    let small = |u: f64, v: f64| FaceRect {
        u: u * FT,
        v: v * FT,
        width: 1.5 * FT,
        height: 2.0 * FT,
    };
    // At v the valley of the top is where the wing's top equals the main's: in plan (x − 6) + 1.1785 = y·10/12 + 1.0848.
    let (tw, tm, k) = (
        10.0 / 12.0 * steepness(1.0),
        10.0 / 12.0 * steepness(10.0 / 12.0),
        10.0 / 12.0,
    );
    let valley_y = |x: f64| (x + tw - tm) / k;
    let (v0, root2) = (4.0, 2f64.sqrt());
    // The nearest corner to the valley is the lower north one; on the underside the valley is y = x·12/10, and the mouth
    // has moved T·s up the slope, away from it.
    let x = v0 / root2;
    let nearest = |gap: f64| small(-valley_y(x) + gap, v0);
    assert!(try_at(&l, "near", &nearest(0.9)).is_ok());
    let e = try_at(&l, "near", &nearest(50.0 / 304.8)).unwrap_err();
    assert!(e.contains("a valley") && e.contains("top surface"), "{e}");
    let e = try_at(&l, "near", &nearest(-0.5)).unwrap_err();
    assert!(e.contains("a valley"), "{e}");
    let _ = f;
}

#[test]
fn a_skylight_may_cross_from_piece_to_piece_of_one_plane() {
    // The L hip: its west and south planes belong to both rectangles, so the joint between them is no border.
    let l = built(&[RoofMember::new(
        MAIN,
        "r",
        labelled(
            &L,
            &["south", "east", "inner", "stem", "north", "west"],
            3.0,
        ),
        spec(RoofShape::Hip, 0.75),
    )])
    .layout;
    let west: Vec<&RoofFace> = l
        .faces
        .iter()
        .filter(|f| f.label.as_deref() == Some("west"))
        .collect();
    let mut placed = 0;
    for f in &west {
        // Both are measured along the whole west wall, from its north end.
        within(face_extent(&l, f).unwrap().x, 10.0, 1e-9);
        // Down the middle of the slope of the stem, which is 2 m wide in plan: from the north end past y = 5.
        for u in [3.0, 3.6, 4.2, 4.8, 5.4, 6.0] {
            let r = FaceRect {
                u,
                v: 0.4,
                width: 0.7,
                height: 0.8,
            };
            let on = f.frame.origin.xy().y;
            within(on, 10.0, 1e-9);
            assert!(
                place_skylight(&l, f, &r, &InTheWay::default()).is_ok(),
                "{u}"
            );
            placed += 1;
        }
    }
    assert!(placed >= 6);
}

#[test]
fn a_skylight_keeps_clear_of_a_dormer_and_the_edge() {
    let l = roof(RoofShape::Gable, 0.75);
    let way = InTheWay {
        top: vec![vec![v(5.0, 0.5), v(7.0, 0.5), v(7.0, 3.0), v(5.0, 3.0)]],
        ..InTheWay::default()
    };
    let place = |u: f64| place_skylight(&l, face(&l, "south"), &at(u, 1.0), &way);
    assert!(place(5.0 - 0.78 - 0.101).is_ok() && place(7.101).is_ok());
    for u in [5.0 - 0.78 - 0.099, 5.5, 7.099] {
        assert!(place(u).unwrap_err().message.contains("a dormer"), "{u}");
    }
    // The rake is 300 mm out; the roof ends there.
    assert!(try_at(&l, "south", &at(-0.19, 1.0)).is_ok());
    let e = try_at(&l, "south", &at(-0.25, 1.0)).unwrap_err();
    assert!(
        e.contains("the edge of the roof") && e.contains("0.050"),
        "{e}"
    );
    let e = try_at(&l, "south", &at(40.0, 1.0)).unwrap_err();
    assert!(e.contains("is not on the roof plane"), "{e}");
}

#[test]
fn a_skylight_has_a_size() {
    let l = roof(RoofShape::Gable, 0.75);
    for r in [
        FaceRect {
            width: 0.0,
            ..at(4.0, 1.0)
        },
        FaceRect {
            v: f64::NAN,
            ..at(4.0, 1.0)
        },
    ] {
        let e = place_skylight(&l, face(&l, "south"), &r, &InTheWay::default()).unwrap_err();
        assert_eq!(e.code, codes::E_RANGE);
    }
}

#[test]
fn the_extent_of_a_face() {
    let l = cross_gable(&MODEL_B).layout;
    let of = |n: &str| face_extent(&l, face(&l, n)).unwrap();
    let is = |got: V2, x: f64, y: f64| {
        within(got.x, x * FT, 1e-9);
        within(got.y, y * FT, 1e-9);
    };
    is(of("north"), 34.0, 13.0 * steepness(10.0 / 12.0));
    // The middle of the south wall line, x = 17 ft, is under the wing: from the wall line up, the main plane shows only
    // beyond the valley.
    within(of("south").x, 34.0 * FT, 1e-9);
    is(of("near"), 4.0, 7.0 * steepness(1.0));
    // A gambrel: the lower plane up to the break of the top, the upper from there to the ridge.
    let g = built(&[RoofMember::new(
        MAIN,
        "g",
        rect(10.0, 8.0, 3.0),
        RoofSpec::new(RoofShape::Gambrel),
    )])
    .layout;
    let souths: Vec<&RoofFace> = g
        .faces
        .iter()
        .filter(|f| f.label.as_deref() == Some("south"))
        .collect();
    assert_eq!(souths.len(), 2);
    let (s1, s2) = (20.0f64 / 12.0, 7.0f64 / 12.0);
    let top_break = 1.4 - 0.25 * (steepness(s1) - steepness(s2)) / (s1 - s2);
    within(
        face_extent(&g, souths[0]).unwrap().y,
        top_break * steepness(s1),
        1e-9,
    );
    within(souths[1].frame.origin.y, top_break, 1e-9);
    within(
        face_extent(&g, souths[1]).unwrap().y,
        (4.0 - top_break) * steepness(s2),
        1e-9,
    );
    // A flat roof has one face, over its whole plan.
    let flat = built(&[RoofMember::new(
        MAIN,
        "f",
        rect(9.0, 7.0, 3.0),
        RoofSpec::new(RoofShape::Flat),
    )])
    .layout;
    assert_eq!(
        (
            flat.faces.len(),
            flat.faces[0].edge,
            flat.faces[0].label.clone()
        ),
        (1, None, None)
    );
}

#[test]
fn a_corner_a_few_millimetres_over_the_hip_is_over_it() {
    // Found by the random test: the upper right corner of the mouth, with its margin, is 6 mm beyond the hip.
    let l = built(&[RoofMember::new(
        MAIN,
        "r",
        rect(12.0, 9.0, 3.0),
        spec(RoofShape::Hip, 1.23180545879415),
    )])
    .layout;
    let south = l.faces.iter().find(|f| f.frame.x.x > 0.9).unwrap();
    let place = |u: f64| {
        let r = FaceRect {
            u,
            v: 1.1691273216668554,
            width: 0.4002166325116389,
            height: 1.0157946241877989,
        };
        place_skylight(&l, south, &r, &InTheWay::default())
    };
    let e = place(9.871864251104178).unwrap_err();
    assert_eq!(e.code, codes::E_SKYLIGHT_OFF_FACE);
    assert!(
        e.message.contains("a hip") && e.message.contains("underside"),
        "{e}"
    );
    assert!(place(9.864).is_ok());
}
