//! Messages of the roof solver in the units of the document: metres unless a unit policy says feet and inches.

#[path = "roof_model.rs"]
mod roof_model;
use roof_model::*;

use orbit_core::diag::codes;
use orbit_core::kinds::roof::dormer::{dormer_layout, DormerSpec};
use orbit_core::kinds::roof::layout::{Beneath, RoofMember};
use orbit_core::kinds::roof::part::{Remedy, RoofError};
use orbit_core::kinds::roof::shapes::{Break, RoofShape, RoofSpec};
use orbit_core::kinds::roof::skylight::{place_skylight, FaceRect, InTheWay};
use orbit_core::kinds::roof::text::METRIC;
use orbit_core::kinds::{EdgeKind, RoofFace, RoofLayout};
use orbit_core::units::{LengthFormat, UnitPolicy, UnitSystem};
use orbit_core::InstId;

const FEET: UnitPolicy = UnitPolicy {
    primary: LengthFormat {
        system: UnitSystem::Imperial,
        ..METRIC.primary
    },
    // What a drawing prints in brackets has no place in a message.
    secondary: Some(METRIC.primary),
    ..METRIC
};

fn in_feet(mut m: RoofMember) -> RoofMember {
    m.spec.units = FEET;
    m
}

/// The message has these texts and speaks of no metres.
#[track_caller]
fn says(message: &str, texts: &[&str]) {
    for t in texts {
        assert!(message.contains(t), "no {t} in: {message}");
    }
    assert!(
        !message.contains(" m ") && !message.contains(" m,"),
        "{message}"
    );
    assert!(!message.contains('['), "{message}");
}

fn south(l: &RoofLayout) -> &RoofFace {
    l.faces
        .iter()
        .find(|f| f.label.as_deref() == Some("south"))
        .unwrap()
}

#[test]
fn a_wing_with_another_plate() {
    let high = Wing {
        plate: 21.0,
        ..MODEL_B
    };
    let e = refused_as(
        &[in_feet(big()), in_feet(front(&high))],
        codes::E_ROOF_JOIN_PLATE,
    );
    // As 6.11 case 18 states them: 21.00 ft against 18.00 ft.
    says(&e.message, &["21'-0\"", "18'-0\""]);
    let low = Wing {
        plate: 15.0,
        ..MODEL_B
    };
    let both = [big(), front(&low)];
    let e = refused_as(&both.clone().map(in_feet), codes::E_ROOF_JOIN_PLATE);
    let note = |e: &RoofError| e.diag(WING).notes[0].1.clone();
    assert_eq!(note(&e), "raise its eaves to 18'-0\"");
    assert_eq!(e.remedies[0], Remedy::RaisePlate(18.0 * FT));
    // The same without a policy.
    let e = refused_as(&both, codes::E_ROOF_JOIN_PLATE);
    assert!(e.message.contains("4.572 m") && e.message.contains("5.486 m"));
    assert_eq!(note(&e), "raise its eaves to 5.486 m");
}

#[test]
fn a_wing_too_high_for_its_host() {
    let wide = Wing {
        width: 32.0,
        west: 1.0,
        pitch: 1.0,
        ..MODEL_B
    };
    let e = refused_as(
        &[in_feet(big()), in_feet(front(&wide))],
        codes::E_ROOF_JOIN_HIGHER,
    );
    // 18 + 16 + 1.1785 = 35.1785 ft and 18 + 13·10/12 + 1.0848 = 29.918 ft, to the sixteenth.
    says(&e.message, &["35'-2 1/8\"", "29'-11\""]);
}

#[test]
fn the_step_between_two_eaves() {
    let a = built(&[in_feet(big()), in_feet(front(&MODEL_B))]);
    let step = a
        .notes
        .iter()
        .find(|n| n.code == codes::N_ROOF_EAVE_STEP)
        .unwrap();
    // 6.11 case 8: 17.167 ft and 17.000 ft, a 2 in step.
    says(
        &step.message,
        &["17'-2\"", "17'-0\"", "a step of 2\"", "(6'-0\", 0\")"],
    );
}

#[test]
fn a_roof_above_the_wall_it_stops_against() {
    let low = Wing {
        plate: 15.0,
        ..MODEL_B
    };
    let mut m = in_feet(RoofMember {
        joins: None,
        outline: bay(&low, EdgeKind::Abut),
        ..front(&low)
    });
    m.beneath = vec![Beneath {
        edge: 3,
        from: 0.0,
        to: 14.0 * FT,
        member: InstId(9),
        top: 18.0 * FT,
    }];
    let e = refused_as(&[m], codes::E_ROOF_ABUT_LOW);
    // 23.1785 ft.
    says(&e.message, &["23'-2 1/8\"", "18'-0\""]);
}

#[test]
fn a_dormer_above_the_ridge_and_one_too_narrow() {
    let host = built(&[in_feet(big())]).layout;
    let d = DormerSpec {
        width: 5.0 * FT,
        setback: 3.0 * FT,
        face: 7.0 * FT,
        pitch: Some(1.0),
        overhang: 0.5 * FT,
        thickness: 0.5 * FT,
        wall_thickness: 0.5 * FT,
        units: FEET,
        ..DormerSpec::new(InstId(5), "d1", 26.0 * FT)
    };
    let e = dormer_layout(&host, south(&host), &d).unwrap_err();
    assert_eq!(e.code, codes::E_DORMER_ABOVE_RIDGE);
    // 18 + 2.5 + 1.0848 + 7 + 2.5 + 0.7071 = 31.7919 ft, against 29.918 ft.
    says(&e.message, &["31'-9 1/2\"", "29'-11\""]);
    let narrow = DormerSpec {
        width: 1.0 * FT,
        ..d
    };
    let e = dormer_layout(&host, south(&host), &narrow).unwrap_err();
    says(&e.message, &["it is 1'-0\" wide"]);
}

#[test]
fn a_skylight_too_near_the_ridge() {
    let m = RoofMember::new(MAIN, "r", rect(10.0, 8.0, 3.0), spec(RoofShape::Gable, 1.0));
    let l = built(&[m]).layout;
    let r = FaceRect {
        u: 4.0,
        v: 4.0 * 2f64.sqrt() - 0.0492 - 1.18,
        width: 0.78,
        height: 1.18,
    };
    let feet = InTheWay {
        units: FEET,
        ..InTheWay::default()
    };
    // 100 mm less 49.2 is 50.8 mm, which is 2 in; 100 mm is 3 15/16 in.
    let e = place_skylight(&l, south(&l), &r, &feet).unwrap_err();
    says(&e.message, &["is 2\" too near", "3 15/16\" inside"]);
    let e = place_skylight(&l, south(&l), &r, &InTheWay::default()).unwrap_err();
    assert!(e.message.contains("0.051 m") && e.message.contains("0.1 m"));
}

#[test]
fn parameters_out_of_range() {
    let refused = |change: fn(&mut RoofSpec), shape: RoofShape| {
        let mut s = spec(shape, 0.75);
        s.units = FEET;
        change(&mut s);
        build(&rect(9.0, 7.0, 3.0), &s).unwrap_err().message
    };
    let m = refused(
        |s| s.break_at = Some(Break::Length(-0.5 * FT)),
        RoofShape::Gambrel,
    );
    says(&m, &["`break` is -6\""]);
    let m = refused(|s| s.overhang = Some(-FT), RoofShape::Hip);
    says(&m, &["`overhang` is -1'-0\""]);
    let m = refused(|s| s.thickness = -FT, RoofShape::Hip);
    says(&m, &["`thickness` is -1'-0\""]);
}

#[test]
fn walls_on_one_line_with_two_plates() {
    let t = &rectilinear()[1].1;
    let mut o = outline(t, 9.0 * FT);
    o[2].set.plate = Some(10.5 * FT);
    let s = RoofSpec {
        units: FEET,
        ..spec(RoofShape::Hip, 0.75)
    };
    let e = build(&o, &s).unwrap_err();
    assert_eq!(e.code, codes::E_ROOF_EDGE_CONFLICT);
    says(&e.message, &["plates 10'-6\" and 9'-0\""]);
}

/// A Z has no main rectangle with wings on its eaves (6.11 case 5), and the message says which piece is in the way.
#[test]
fn a_gable_on_a_plan_it_cannot_cover() {
    let z = [
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 10.0),
        (30.0, 10.0),
        (30.0, 22.5),
        (10.0, 22.5),
        (10.0, 12.0),
        (0.0, 12.0),
    ];
    let refused = |units: UnitPolicy| {
        let feet: Vec<(f64, f64)> = z.iter().map(|p| (p.0 * FT, p.1 * FT)).collect();
        let s = RoofSpec {
            units,
            ..spec(RoofShape::Gable, 0.75)
        };
        let e = build(&outline(&feet, 9.0 * FT), &s).unwrap_err();
        assert_eq!(e.code, codes::E_ROOF_GABLE_COMPLEX);
        assert!(e.piece.len() >= 3);
        e
    };
    let e = refused(FEET);
    says(&e.message, &["the piece ("]);
    // Every corner of the piece is a corner of the plan or in line with two, in whole and half feet.
    for q in &e.piece {
        let text = |c: f64| {
            let feet = (c / FT * 2.0).round() / 2.0;
            let inches = if feet.fract() == 0.0 { 0 } else { 6 };
            match feet {
                0.0 => "0\"".to_string(),
                f => format!("{}'-{inches}\"", f.trunc()),
            }
        };
        says(&e.message, &[&format!("({}, {})", text(q.x), text(q.y))]);
    }
    let m = refused(METRIC);
    let q = m.piece[0];
    let metres = format!("({:.3}, {:.3})", q.x, q.y);
    assert!(
        m.message.contains(&metres) && m.message.contains(") m "),
        "{}",
        m.message
    );
}
