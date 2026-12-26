//! "`window in shell.south at left(1m)` … issues a `Claim` on the wall with a bounded region: the opening profile extruded
//! through the host and no further" (4.4): the hole in a wall, whole bays of a glazing run, and the cut in what is below.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use std::sync::Arc;

use orbit_core::diag::{codes, Severity};
use orbit_core::eval::Model;
use orbit_core::kinds::VoidRole;

fn read(text: &str) -> (Site, Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    (s, m)
}

fn good(text: &str) -> (Site, Arc<Model>) {
    let (s, m) = read(text);
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{text}{}", s.told(&m));
    sound(&m);
    for c in &m.claims {
        assert!(c.claim.region.iter().all(|r| r.is_bounded()), "a void region is always bounded");
    }
    (s, m)
}

/// Who cuts whom, as what, and the bounds of what went.
fn holes(m: &Model) -> Vec<(String, String, VoidRole, [f64; 6])> {
    let one = |c: &orbit_core::eval::ClaimInfo| {
        let pts = c.removed.iter().flat_map(|c| c.verts.iter().map(|v| v.to_v3()));
        let b = orbit_core::num::Aabb::from_points(pts);
        let near = |x: f64| (x * 1e4).round() / 1e4 + 0.0;
        let at = [b.min.x, b.max.x, b.min.y, b.max.y, b.min.z, b.max.z].map(near);
        (m.insts[&c.claimant].path.clone(), m.insts[&c.claim.target].path.clone(), c.claim.role, at)
    };
    m.claims.iter().map(one).collect()
}

/// A wall 6 m long, 3 m high and 20 cm thick, on the left of its line along +x.
const WALL: &str = "level ground at 0\nwall w on ground from (0m, 0m) to (6m, 0m) { height: 3m }\n";

#[test]
fn a_window_in_a_wall() {
    // Seen from the outside, which is −y, its left is at x = 0. Seen from the inside it is at x = 6 m.
    for (face, x) in [("right", [1.0, 2.0]), ("left", [4.0, 5.0])] {
        let (_, m) = good(&format!("{WALL}window v in w.{face} at left(1m) {{ width: 1m, height: 1.2m, sill: 90cm }}\n"));
        assert!((volume(&m, "w") - (3.6 - 1.2 * 0.2)).abs() < 1e-4);
        assert_eq!(holes(&m), [("v".into(), "w".into(), VoidRole::Opening, [x[0], x[1], 0.0, 0.2, 0.9, 2.1])], "{face}");
        assert_eq!(m.claims[0].claim.face.as_deref(), Some(face));
        assert!(!m.claims[0].auto);
    }
}

/// "A window can therefore never cut the opposite wall of the same shell": the void ends with the thickness of its host.
#[test]
fn a_window_cuts_its_host_only() {
    let (_, m) = good(&format!(
        "{WALL}wall back on ground from (0m, 20cm) to (6m, 20cm) {{ height: 3m }}\nwindow v in w.right at left(1m) {{ width: 1m, height: 1m, sill: 1m }}\n"
    ));
    assert!((volume(&m, "back") - 3.6).abs() < 1e-4);
    assert_eq!(m.claims.len(), 1);
}

#[test]
fn a_window_under_a_mirror_and_a_turn() {
    for more in ["mirror: x", "mirror: y", "rotated: 30deg"] {
        let (_, m) = good(&format!(
            "level ground at 0\ngroup g at (3m, 4m) {{\n  {more}\n  wall w from (0m, 0m) to (6m, 0m) {{ height: 3m }}\n\
               window v in w.right at left(1m) {{ width: 1m, height: 1m, sill: 1m }}\n}}\n"
        ));
        assert!((volume(&m, "g.w") - 3.4).abs() < 1e-3, "{more}: {}", volume(&m, "g.w"));
        // The window is in its hole.
        let (low, high) = bounds(&m, "g.v");
        let (_, _, _, h) = holes(&m)[0].clone();
        assert!(low.x > h[0] - 1e-3 && high.x < h[1] + 1e-3 && low.y > h[2] - 1e-3 && high.y < h[3] + 1e-3, "{more}");
    }
}

/// "An `opening` with a written `profile` is placed by the profile's origin": a gable of 2 m by 1 m, and an ell in two pieces.
#[test]
fn an_opening_with_a_profile() {
    for (profile, area, at) in [
        ("poly((-1m, 0m), (1m, 0m), (0m, 1m))", 1.0, [2.0, 4.0, 0.0, 0.2, 1.0, 2.0]),
        ("poly((0m, 0m), (2m, 0m), (2m, 1m), (1m, 1m), (1m, 1.5m), (0m, 1.5m))", 2.5, [3.0, 5.0, 0.0, 0.2, 1.0, 2.5]),
    ] {
        let (_, m) = good(&format!("{WALL}opening o in w.right at left(3m) {{ profile: {profile}, sill: 1m }}\n"));
        assert!((volume(&m, "w") - (3.6 - area * 0.2)).abs() < 1e-4, "{profile}: {}", volume(&m, "w"));
        assert_eq!(holes(&m)[0].3, at, "{profile}");
    }
}

/// "A guest replaces whole bays": the mullions are a metre apart and 5 cm wide, and stay.
#[test]
fn a_door_in_glazing() {
    let run = "level ground at 0\nglazing g on ground from (0m, 0m) to (6m, 0m) { head: 2.5m, thickness: 10cm }\n";
    for (width, at, x) in [("90cm", "bay(1)", [1.025, 1.975]), ("1.9m", "left(1.05m)", [1.025, 2.975])] {
        let (_, m) = good(&format!("{run}door d in g.right at {at} {{ width: {width}, height: 2.1m }}\n"));
        assert_eq!(holes(&m), [("d".into(), "g".into(), VoidRole::Bay, [x[0], x[1], 0.0, 0.1, 0.0, 2.1])], "{at}");
    }
    let (s, m) = read(&format!("{run}door d in g.right at bay(0) {{ width: 99cm, height: 2.1m }}\n"));
    let found: Vec<_> = m.diags.iter().filter(|d| d.severity == Severity::Error).collect();
    assert_eq!(found.len(), 1, "{}", s.told(&m));
    assert_eq!(found[0].code, codes::E_RANGE);
    // The run stands without its door.
    assert!((volume(&m, "g") - 1.5).abs() < 1e-4);
}

/// "A guest that reaches below its host (a door in glazing that stands on a sill wall, whose default sill is the floor) also
/// claims its void in each wall-like block of the support chain below, through that block's thickness, with role `Support`."
#[test]
fn a_door_through_the_sill_below() {
    let text = "level ground at 0\nwall low on ground from (0m, 0m) to (6m, 0m) { height: 90cm }\n\
                glazing rib on low { from: (0m, 0m), to: (6m, 0m), height: 2m, thickness: 10cm }\n\
                door d in rib.right at bay(1) { width: 90cm, height: 2.1m }\n";
    let (mut s, m) = good(text);
    assert_eq!(
        holes(&m),
        [
            ("d".into(), "low".into(), VoidRole::Support, [1.025, 1.975, 0.0, 0.2, 0.0, 0.9]),
            ("d".into(), "rib".into(), VoidRole::Bay, [1.025, 1.975, 0.0, 0.1, 0.9, 2.1]),
        ]
    );
    assert!(m.claims[0].auto && m.claims[0].claim.face.is_none(), "it owes no H1");
    assert!(m.diags.iter().any(|d| d.code == codes::N_AUTO_CUT), "{}", s.told(&m));
    // On its own sill it leaves the wall alone, and moves with its position.
    s.set("d", "sill", Some("0m"));
    s.set("d", "at", Some("bay(2)"));
    let m = s.check_scratch();
    assert_eq!(holes(&m), [("d".into(), "rib".into(), VoidRole::Bay, [2.025, 2.975, 0.0, 0.1, 0.9, 2.9])]);
    s.set("d", "width", Some("1m / 0"));
    let m = s.check_scratch();
    assert!((volume(&m, "low") - 6.0 * 0.2 * 0.9).abs() < 1e-4 && m.claims.is_empty());
}

/// Two windows that overlap: the later takes what the earlier left.
#[test]
fn windows_that_overlap() {
    let (_, m) = good(&format!(
        "{WALL}window a in w.right at left(1m) {{ width: 1m, height: 1m, sill: 1m }}\n\
         window b in w.left at right(1.5m) {{ width: 1m, height: 1m, sill: 1m }}\n"
    ));
    let taken: Vec<f64> = m.claims.iter().map(|c| c.removed.iter().map(|c| c.volume()).sum()).collect();
    assert!((taken[0] - 0.2).abs() < 1e-5 && (taken[1] - 0.1).abs() < 1e-5, "{taken:?}");
}

/// "In a floor or roof face, `at` is a point in the host's frame and `profile` is drawn in plan … `opening in deck at (…)`" (8.3).
/// The slab is 4 m by 3 m by 25 cm and its south-west corner lies 1 m west and 2 m south of its origin.
#[test]
fn a_hole_in_a_floor() {
    let slab = "level l at 1m\nfloor deck on l { outline: rect(4m, 3m, at: (-1m, -2m)) }\n";
    for (text, area, [x0, x1, y0, y1]) in [
        // The point is where the middle of the hole is, or the origin of its profile.
        ("in deck at (1m, 0.5m) { width: 1m, height: 0.5m }", 0.5, [0.5, 1.5, 0.25, 0.75]),
        ("in deck.top_face at (1m, 0.5m) { width: 1m, height: 0.5m }", 0.5, [0.5, 1.5, 0.25, 0.75]),
        ("in deck at (1m, 0.5m) { profile: rect(1m, 0.4m) }", 0.4, [1.0, 2.0, 0.5, 0.9]),
        // The other positions are along the face, which is 4 m wide and 3 m deep: its middle is at (1, −0.5).
        ("in deck at left(1m) { width: 1m, height: 0.5m }", 0.5, [0.0, 1.0, -0.75, -0.25]),
        ("in deck { width: 1m, height: 0.5m }", 0.5, [0.5, 1.5, -0.75, -0.25]),
        ("in deck at right(50cm) { width: 1m, height: full }", 3.0, [1.5, 2.5, -2.0, 1.0]),
        // Seen from below the left end is still the west one, and up is to the south: 2 m from the north side.
        ("in deck.bottom_face at (1m, 2m) { width: 1m, height: 0.5m }", 0.5, [-0.5, 0.5, -1.25, -0.75]),
    ] {
        let (_, m) = good(&format!("{slab}opening o {text}\n"));
        assert!((volume(&m, "deck") - (12.0 - area) * 0.25).abs() < 1e-4, "{text}: {}", volume(&m, "deck"));
        assert_eq!(holes(&m), [("o".into(), "deck".into(), VoidRole::Opening, [x0, x1, y0, y1, 0.75, 1.0])], "{text}");
    }
}

/// The point goes with the slab, turned or reflected.
#[test]
fn a_hole_in_a_floor_that_is_turned_or_reflected() {
    for (how, [x0, x1, y0, y1]) in [
        // Of the point (1, 0.5) and a hole of 1 m by 50 cm.
        ("mirror: x", [-1.5, -0.5, 0.25, 0.75]),
        ("mirror: y", [0.5, 1.5, -0.75, -0.25]),
        ("rotated: 90deg", [-0.75, -0.25, 0.5, 1.5]),
    ] {
        let (_, m) = good(&format!(
            "level l at 1m\ngroup g on l at (0m, 0m) {{\n  {how}\n  floor deck on l at (0m, 0m) {{ outline: rect(4m, 3m, at: (-1m, -2m)) }}\n  \
             opening o in deck at (1m, 0.5m) {{ width: 1m, height: 0.5m }}\n}}\n"
        ));
        let (_, _, _, at) = holes(&m)[0].clone();
        assert_eq!(at[..4], [x0, x1, y0, y1], "{how}");
    }
}

/// A block of a kind that is `in` a floor lies in it: it goes down from the top of the slab.
#[test]
fn a_window_in_a_floor() {
    let (_, m) = good("level l at 1m\nfloor deck on l { outline: rect(4m, 3m) }\nwindow v in deck.top_face at (1m, 1m) { width: 1m, height: 0.5m }\n");
    // It is 10 cm deep.
    assert_bounds(&m, "v", (0.5, 0.75, 0.9), (1.5, 1.25, 1.0));
    assert!((volume(&m, "deck") - 11.5 * 0.25).abs() < 1e-4);
}
