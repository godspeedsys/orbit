//! The solids of a stair (7.7) against closed forms: volumes, elevations on the lattice, what touches what, the zones and
//! the wells as cells (7.5), and the figures that 7.10 gives for the stairs of models A and C.

mod stair_util;

use orbit_base::bundle::CellAddr;
use orbit_core::diag::codes;
use orbit_core::ids::InstId;
use orbit_core::kernel::{check, separate, skin, Cell, Separation, Solid};
use orbit_core::kinds::stair::flight::*;
use orbit_core::kinds::stair::plan::{common_area, to_own, to_world};
use orbit_core::kinds::stair::rail::*;
use orbit_core::kinds::stair::rail_solids::*;
use orbit_core::kinds::stair::solids::*;
use orbit_core::kinds::stair::solve::*;
use orbit_core::kinds::{ClearanceKind, Envelope};
use orbit_core::num::{Frame, P3i, Rect2, MIN_FEATURE, RES, TOL, V2, V3};
use proptest::prelude::*;
use stair_util::*;

/// The headroom of every profile (7.2).
const H: f64 = 2.032;
const NU: f64 = 0.025;

#[track_caller]
fn near(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-5, "{got} is not {want}");
}

/// Equal to a tenth of a cubic centimetre: a lattice step over a square metre is one of them.
#[track_caller]
fn near_volume(got: f64, want: f64) {
    assert!(
        (got - want).abs() < 1e-6 + want * 1e-5,
        "{got} is not {want}"
    );
}

fn volume(cells: &[Cell]) -> f64 {
    cells.iter().map(Cell::volume).sum()
}

fn model_a() -> House {
    let l = build(
        "irc",
        &StairSpec::new(0.0, 2.7),
        &form(Support::Stringers, false),
    );
    House::new(Site::new(l, V2::new(2.0, 3.0), EAST))
}

/// The hung stair of 9.8: on `tray1`, whose corner is at (-1, -5), at (6.6, 6) facing north, pinned at its top, under a
/// tray 400 mm thick, with no rails and no guard.
fn model_c() -> House {
    let spec = StairSpec {
        width: Some(1.1),
        ..StairSpec::new(-3.8, 0.0)
    };
    let l = build("none", &spec, &form(Support::Hung, true));
    let frame = l.frame(Pin::Top, V2::new(5.6, 1.0), NORTH);
    let mut site = Site::new(l, V2::ZERO, NORTH);
    site.frame = frame;
    site.rules = "none";
    site.slabs = vec![slab(0.0, 0.4)];
    site.mount = [Mount::None; 2];
    site.guards = false;
    House::new(site)
}

/// Every support, shape and hand, 2.7 m high; the frame turns with the hand, and one of the two is mirrored.
fn every_style() -> Vec<House> {
    let mut out = Vec::new();
    for support in Support::ALL {
        for shape in Shape::ALL {
            for (turn, dir) in [(Turn::Left, EAST), (Turn::Right, V2::new(0.8, 0.6))] {
                let l = build(
                    "irc",
                    &shaped(shape, turn, support, 2.7),
                    &form(support, false),
                );
                let mut site = Site::new(l, V2::new(-31.7, 12.9), dir);
                if turn == Turn::Right && shape != Shape::L {
                    site.frame.x = -site.frame.x;
                }
                out.push(House::new(site));
            }
        }
    }
    out
}

/// K1 to K6 on the body of an envelope, whose shell is its cells.
#[track_caller]
fn assert_sound(e: &Envelope) {
    let all = cells(e);
    if all.is_empty() {
        return;
    }
    for c in &all {
        check::k1(c).unwrap_or_else(|f| panic!("{:?}: {f:?}", c.tag));
    }
    check::k2(&all).unwrap();
    let s = skin(&all).unwrap();
    check::k3(&s).unwrap();
    check::k4(&all, &s).unwrap();
    check::k5(&all).unwrap();
    check::k6(&all, &all).unwrap();
}

/// Whether any two of the cells share volume.
#[track_caller]
fn assert_apart(all: &[Cell]) {
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            if a.aabb().grown(TOL).overlaps(&b.aabb()) {
                let s = separate(a, b);
                assert!(
                    matches!(s, Separation::Apart(_)),
                    "{:?} and {:?}: {s:?}",
                    a.tag,
                    b.tag
                );
            }
        }
    }
}

// ---- Every style ----

#[test]
fn k1_to_k6_hold_for_every_body_of_every_style() {
    for h in every_style() {
        h.envelopes().for_each(assert_sound);
        for z in &h.zones {
            z.cells.iter().for_each(|c| check::k1(c).unwrap());
        }
    }
}

#[test]
fn no_two_parts_of_a_stair_and_its_railings_share_volume() {
    for h in every_style() {
        assert_apart(&h.cells());
    }
}

#[test]
fn every_part_has_the_role_material_and_place_of_7_7() {
    for h in every_style() {
        let l = &h.site.layout;
        let concrete = l.support == Support::Solid;
        for p in &h.stair.parts {
            let want: &[&str] = match l.support {
                Support::Stringers => &["tread", "riser", "stringer", "landing"],
                Support::Solid => &["tread", "landing", "post"],
                Support::Hung => &["tread", "riser", "rod", "landing"],
            };
            assert!(want.contains(&&*p.role), "{}", p.role);
            assert_eq!(p.material, material(&p.role, l.support));
            let of = match &*p.role {
                "tread" | "landing" if concrete => "concrete",
                "tread" | "landing" | "riser" | "stringer" => "timber",
                _ => "steel",
            };
            assert_eq!(default_material(&p.role, l.support), of);
            for c in &p.solid.cells {
                assert_eq!((&c.tag.role, c.tag.part), (&p.role, p.piece));
                assert_eq!(c.tag.inst, STAIR);
            }
            // Nothing belongs to a flight but its own steps, boards, stringers and rods.
            let flightless = matches!(&*p.role, "landing" | "post");
            assert!(!flightless || p.piece == 0, "{}", p.role);
            assert!(flightless || p.role == "rod".into() || p.piece > 0);
        }
        // Each tread is named by its walking surface, in the flight that has it.
        for (i, f) in (1u16..).zip(&l.flights) {
            let mut treads = h.of("tread");
            treads.retain(|c| c.tag.part == i);
            let got: Vec<u32> = treads.iter().map(|c| c.tag.index).collect();
            let want: Vec<u32> = f.treads.iter().map(|t| t.index).collect();
            assert_eq!(got, want);
        }
        // Tags name one cell each, but for a stringer in two pieces and a landing's rods and a tread's.
        let mut one: Vec<_> = h.cells().into_iter().map(|c| c.tag).collect();
        one.retain(|t| !matches!(&*t.role, "stringer" | "rod"));
        let count = one.len();
        one.sort_by(|a, b| {
            (a.inst, &a.role, a.part, a.index).cmp(&(b.inst, &b.role, b.part, b.index))
        });
        one.dedup();
        assert_eq!(one.len(), count);
        // Each cell is a shell cell of its own envelope.
        for e in h.envelopes() {
            assert!(cells(e)
                .iter()
                .enumerate()
                .all(|(i, c)| c.parent == i as u32));
        }
    }
}

#[test]
fn consecutive_treads_differ_by_one_riser_and_one_going() {
    for h in every_style() {
        let l = &h.site.layout;
        let s = &l.solution;
        for (i, f) in (1u16..).zip(&l.flights) {
            let mut treads = h.of("tread");
            treads.retain(|c| c.tag.part == i);
            let dir = h.site.frame.vector(f.flight.dir.with_z(0.0));
            for t in treads.windows(2) {
                let [a, b] = t else { unreachable!() };
                assert_eq!(b.tag.index, a.tag.index + 1);
                near(b.extent(V3::Z).1 - a.extent(V3::Z).1, s.riser);
                // From nosing to nosing, and from back to back, along the travel.
                near(b.extent(dir).0 - a.extent(dir).0, s.going);
                near(b.extent(dir).1 - a.extent(dir).1, s.going);
            }
        }
        // Tops lie on the lattice exactly at the solved elevations, landing and arrival included.
        let mut surfaces = h.of("tread");
        surfaces.extend(h.of("landing"));
        for c in &surfaces {
            let z = c.verts.iter().map(|v| v.0[2]).max().unwrap();
            let want = s.elevation(c.tag.index).unwrap();
            assert_eq!(z, P3i::snap(V3::Z * want).0[2]);
            assert_eq!(z as f64 * RES, want);
        }
        assert_eq!(surfaces.len() as u32 + 1, s.risers);
        // The last riser goes up from the last tread, and its top is the arrival level to the lattice step.
        let last = surfaces
            .iter()
            .map(|c| c.extent(V3::Z).1)
            .fold(f64::MIN, f64::max);
        assert_eq!(s.elevation(s.risers).unwrap(), l.arrival_level());
        near(l.arrival_level() - last, s.riser);
        assert_eq!(l.arrival_level(), P3i::snap(V3::Z * 2.7).0[2] as f64 * RES);
    }
}

// ---- Volumes in closed form ----

#[test]
fn the_volumes_of_treads_and_boards() {
    for h in every_style() {
        let l = &h.site.layout;
        let s = &l.solution;
        let across = match l.support {
            Support::Stringers => s.width - 0.080,
            _ => s.width,
        };
        if l.support != Support::Solid {
            for c in h.of("tread") {
                // A first tread that is thicker than its riser less a level stands on the ground.
                let t = l.tread_thickness.min(s.riser);
                near_volume(c.volume(), (s.going + NU) * across * t);
            }
        }
        for c in h.of("riser") {
            near_volume(c.volume(), 0.020 * across * (s.riser - l.tread_thickness));
        }
        // One board to a riser but for the last, which is the edge of the floor, and that up to a landing.
        let boards = if l.support == Support::Solid {
            0
        } else {
            h.of("tread").len()
        };
        assert_eq!(h.of("riser").len(), boards);
    }
}

#[test]
fn the_volume_of_a_stringer() {
    // Of model A: its section is the band between the pitch line raised 50 mm and 300 mm below that, over the run and one
    // nosing, less what of the band would be under the floor. Below it lies a triangle: at the first nosing the lower
    // edge is at 180 + 50 − 300 mm, 70 mm down, and it comes up at 2 in 3 after 105 mm.
    let h = model_a();
    let band = (3.78 + NU) * 0.3;
    let under = 0.07 * 0.105 / 2.0;
    let all = h.of("stringer");
    assert_eq!(all.len(), 2);
    for c in &all {
        near_volume(c.volume(), (band - under) * 0.040);
        // Level at the floor, plumb at the arrival edge; the top edge 50 mm above the pitch line at both ends.
        near(c.extent(V3::Z).0, 0.0);
        near(c.extent(V3::Z).1, 0.18 + (3.78 + NU) * 2.0 / 3.0 + 0.05);
        near(c.extent(V3::X).0, 2.0 - NU);
        near(c.extent(V3::X).1, 5.78);
    }
}

#[test]
fn the_volume_of_a_waist_slab() {
    // Under the steps lies a waist of 150 mm, square to the soffit from the line of the inner corners: 0.15·√(1 + k²)
    // measured upright. The section is the steps' n − 1 rectangles down to the floor, less the triangle under the soffit.
    for rise in [1.0, 2.0, 2.7, 3.3] {
        let spec = StairSpec {
            nosing: 0.0,
            ..StairSpec::new(0.0, rise)
        };
        let l = build("irc", &spec, &form(Support::Solid, false));
        let h = House::new(Site::new(l, V2::new(0.3, 0.1), NORTH));
        let s = &h.site.layout.solution;
        let (r, g, n) = (s.riser, s.going, f64::from(s.risers));
        let k = r / g;
        let steps = r * g * n * (n - 1.0) / 2.0;
        let high = k * (n - 1.0) * g - 0.15 * (1.0 + k * k).sqrt();
        let under = high * high / (2.0 * k);
        let got = volume(&h.of("tread"));
        // The soffit leaves the floor at this distance beyond a riser. Within a millimetre of one there is no room for a
        // corner. Just past it the step loses the thin triangle between the corner and the straight edge; just before
        // the next, the step stays on the floor and has the small triangle there as well.
        let past = ((n - 1.0) * g - high / k).rem_euclid(g);
        let lost = if past < MIN_FEATURE {
            past * k * (g - past) / 2.0
        } else if g - past < MIN_FEATURE {
            -k * (g - past) * (g - past) / 2.0
        } else {
            0.0
        };
        let want = (steps - under - lost) * s.width;
        assert!((got - want).abs() < 3e-6, "{got} is not {want}");
        // Step 1 is the full block.
        near_volume(h.of("tread")[0].volume(), r * g * s.width);
    }
}

#[test]
fn stair_7_10_case_09_step_1_stands_on_the_slab_with_its_whole_underside() {
    // Over a sweep of rises the soffit leaves the floor anywhere in a step, just before the end of step 1 as well.
    let mut close = 0;
    for mm in 700..3400 {
        let rise = f64::from(mm) / 1000.0;
        let spec = StairSpec {
            nosing: 0.0,
            ..StairSpec::new(0.0, rise)
        };
        let p = profile("irc", Shape::Straight);
        let Ok(solved) = solve(&spec, &p) else {
            continue;
        };
        let l = layout(&solved.solution, &form(Support::Solid, false), &p).unwrap();
        let s = &l.solution;
        let one = &l.flights[0].treads[0].section;
        let k = s.riser / s.going;
        let leaves = 0.15 * (1.0 + k * k).sqrt() / k;
        close += u32::from(leaves < s.going && s.going - leaves < MIN_FEATURE);
        let on = one.iter().filter(|p| p.y.abs() < 1e-9).map(|p| p.x);
        near(
            on.fold(f64::MIN, f64::max),
            if s.going - leaves < MIN_FEATURE {
                s.going
            } else {
                leaves
            },
        );
    }
    assert!(close > 0);
}

#[test]
fn the_volume_of_a_landing() {
    for h in every_style() {
        let l = &h.site.layout;
        let Some(landing) = &l.landing else {
            assert!(h.of("landing").is_empty());
            continue;
        };
        let s = &l.solution;
        let long = match s.shape {
            Shape::U => 2.0 * s.width + s.gap,
            _ => s.width,
        };
        let c = &h.of("landing")[0];
        near_volume(
            c.volume(),
            long * s.width * (landing.top - landing.underside),
        );
    }
}

// ---- Rails ----

#[test]
fn rails_follow_the_pitch_line_at_the_height_of_the_profile() {
    for h in every_style() {
        let l = &h.site.layout;
        let height = h.site.heights().rail;
        let (low, high) = profile("irc", l.solution.shape).handrail;
        assert!(low <= height && height <= high);
        for (i, side) in h.rails.iter().zip([-1.0, 1.0]) {
            for c in cells(&i.envelope).iter().filter(|c| &*c.tag.role == "rail") {
                let Some(f) = usize::from(c.tag.part).checked_sub(1) else {
                    continue;
                };
                let f = &l.flights[f];
                let mut over = (0, 0);
                for v in &c.verts {
                    let p = to_own(&h.site.frame, v.to_v3().xy());
                    let s = (p - f.flight.origin).dot(f.flight.dir);
                    let up = v.to_v3().z - f.pitch.at(s);
                    // Every corner is at the height, or 40 mm below it.
                    if (up - height).abs() < 1e-5 {
                        over.0 += 1;
                    } else {
                        near(up, height - RAIL_DEPTH);
                        over.1 += 1;
                    }
                    // And on its own side of the flight, inside the stair.
                    let w = -(p - f.flight.origin).dot(f.flight.dir.perp());
                    assert!(w * side > 0.0 && w.abs() <= l.solution.width / 2.0);
                }
                assert_eq!(over, (4, 4));
                // From the first nosing to the arrival edge.
                let dir = h.site.frame.vector(f.flight.dir.with_z(0.0));
                let (a, b) = c.extent(dir);
                near(b - a, f.flight.run + l.solution.nosing);
            }
        }
        // One to each side of each flight.
        for r in &h.rails {
            let rails = cells(&r.envelope);
            let on = rails
                .iter()
                .filter(|c| &*c.tag.role == "rail" && c.tag.part > 0);
            assert_eq!(on.count(), l.flights.len());
        }
    }
}

#[test]
fn every_infill_leaves_at_most_100_mm() {
    for support in Support::ALL {
        for shape in Shape::ALL {
            for infill in Infill::ALL {
                let l = build(
                    "irc",
                    &shaped(shape, Turn::Left, support, 2.7),
                    &form(support, false),
                );
                let mut site = Site::new(l, V2::ZERO, NORTH);
                site.infill = infill;
                let h = House::new(site);
                assert_apart(&h.cells());
                for r in &h.rails {
                    assert_sound(&r.envelope);
                    let has = |role: &str| cells(&r.envelope).iter().any(|c| &*c.tag.role == role);
                    let bars = matches!(infill, Infill::Balusters | Infill::Rails);
                    assert_eq!(has("baluster"), bars, "{support:?} {infill:?}");
                    assert_eq!(has("panel"), infill == Infill::Panel);
                    assert_eq!(r.gap.is_some(), bars);
                    assert!(
                        r.gap.is_none_or(|g| g <= CLEAR + TOL && g > 0.0),
                        "{:?}",
                        r.gap
                    );
                    // A flight's rail stands on posts, or hangs on brackets as far as the rods reach.
                    let flight = |c: &Cell| c.tag.part > 0;
                    let all = cells(&r.envelope);
                    let any = |role: &str| all.iter().any(|c| flight(c) && &*c.tag.role == role);
                    assert!(any("post"));
                    assert!(support == Support::Hung || !any("bracket"));
                }
            }
        }
    }
}

#[test]
fn every_tread_of_a_hung_flight_carries_its_rail_once() {
    // By a bracket from its rod where the rod goes up as far as the rail, and where it does not, because it ends at the
    // floor's top beside the well or is not there at all, by a post on the tread.
    let (mut brackets, mut posts) = (0, 0);
    for shape in Shape::ALL {
        for turn in [Turn::Left, Turn::Right] {
            for infill in Infill::ALL {
                for (rise, thick, open) in [(2.7, 0.25, false), (3.8, 0.4, true), (2.2, 0.1, true)]
                {
                    let l = build(
                        "irc",
                        &shaped(shape, turn, Support::Hung, rise),
                        &form(Support::Hung, open),
                    );
                    let mut site = Site::new(l, V2::ZERO, NORTH);
                    site.slabs = vec![slab(rise, thick)];
                    site.infill = infill;
                    let h = House::new(site);
                    assert_accepted(&h);
                    let l = &h.site.layout;
                    let rods = l.rods(&h.crossings);
                    for (rail, sign) in h.rails.iter().zip([-1.0, 1.0]) {
                        let all = cells(&rail.envelope);
                        for (i, f) in (0u32..).zip(&l.flights) {
                            let dir = f.flight.dir.with_z(0.0);
                            let origin = V3::dot(dir, f.flight.origin.with_z(0.0));
                            let of = |role: &str| -> Vec<&Cell> {
                                let mine = |c: &&Cell| c.tag.part == i as u16 + 1;
                                all.iter()
                                    .filter(mine)
                                    .filter(|c| &*c.tag.role == role)
                                    .collect()
                            };
                            for t in &f.treads {
                                let from = origin + t.s.0 + l.solution.nosing;
                                let here = |c: &&&Cell| {
                                    let (a, b) = c.extent(dir);
                                    ((a + b) / 2.0 - from).clamp(0.0, l.solution.going)
                                        == (a + b) / 2.0 - from
                                };
                                let rod = rods.iter().find(|r| {
                                    r.flight == Some(i) && r.index == t.index && r.w.0 * sign > 0.0
                                });
                                // The middle of the rail, 900 mm to its top and 40 mm deep, over the rod.
                                let rail_at = |s: f64| {
                                    let k = l.solution.riser / l.solution.going;
                                    let first = f.treads[0].top;
                                    first + k * (s + l.solution.nosing) + 0.9 - 0.02
                                };
                                let reaches = rod.is_some_and(|r| r.z.1 >= rail_at(r.s) + 0.006);
                                let on_rail = of("bracket").iter().filter(here).any(|c| {
                                    let (a, b) = upright_extent(c);
                                    let s = c.extent(dir).0 + ROD / 2.0 - origin;
                                    ((a + b) / 2.0 - rail_at(s)).abs() < 1e-5
                                });
                                assert_eq!(on_rail, reaches);
                                let standing = of("post").iter().filter(here).count();
                                if reaches {
                                    assert_eq!(standing, 0);
                                    brackets += 1;
                                } else {
                                    // Bars and panels end at one more.
                                    let last = t.index == f.treads.last().unwrap().index;
                                    let bars = matches!(infill, Infill::Rails | Infill::Panel);
                                    assert_eq!(standing, 1 + usize::from(last && bars));
                                    posts += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(brackets > 0 && posts > 0);
}

#[test]
fn balusters_stand_as_close_as_the_gap_says() {
    // Measured on the cells: along each flight, from the back of each upright to the front of the next.
    for h in every_style() {
        for r in &h.rails {
            let Some(gap) = r.gap else { continue };
            let mut widest: f64 = 0.0;
            for (i, f) in (1u16..).zip(&h.site.layout.flights) {
                let dir = h.site.frame.vector(f.flight.dir.with_z(0.0));
                let mut spans: Vec<(f64, f64)> = cells(&r.envelope)
                    .iter()
                    .filter(|c| c.tag.part == i && matches!(&*c.tag.role, "post" | "baluster"))
                    .map(|c| c.extent(dir))
                    .collect();
                spans.sort_by(|a, b| a.0.total_cmp(&b.0));
                for p in spans.windows(2) {
                    assert!(p[1].0 > p[0].1);
                    widest = widest.max(p[1].0 - p[0].1);
                }
            }
            assert!(widest <= gap + 1e-5, "{widest} {gap}");
        }
    }
}

#[test]
fn the_side_margin_holds_what_the_table_of_7_7_says() {
    // Inward from the stair's side: role, from, to.
    for h in every_style() {
        let l = &h.site.layout;
        let table: &[(&str, f64, f64)] = match l.support {
            Support::Stringers => &[
                ("stringer", 0.0, 0.040),
                ("post", 0.005, 0.035),
                ("rail", 0.005, 0.035),
                ("baluster", 0.014, 0.026),
            ],
            Support::Solid => &[
                ("post", 0.015, 0.045),
                ("rail", 0.015, 0.045),
                ("baluster", 0.024, 0.036),
            ],
            Support::Hung => &[
                ("rod", 0.0, 0.012),
                ("bracket", 0.012, 0.020),
                ("rail", 0.020, 0.050),
            ],
        };
        for (i, f) in (1u16..).zip(&l.flights) {
            let right = h.site.frame.vector((-f.flight.dir.perp()).with_z(0.0));
            let mid = right.dot(to_world(&h.site.frame, f.flight.origin).with_z(0.0));
            for (role, from, to) in table {
                let mut on = h.of(role);
                on.retain(|c| c.tag.part == i);
                assert!(!on.is_empty(), "{role}");
                for c in on {
                    let (a, b) = c.extent(right);
                    let half = l.solution.width / 2.0;
                    let (near_side, far) = if a + b > 2.0 * mid {
                        (mid + half - b, mid + half - a)
                    } else {
                        (a - mid + half, b - mid + half)
                    };
                    near(near_side, *from);
                    near(far, *to);
                }
            }
        }
    }
}

#[test]
fn stair_7_10_case_10_brackets_reach_the_wall() {
    // The right side of the stair on the face of a wall: a handrail there, 40 by 40 at 10 to 50 mm, and no guard on
    // that side of the well. The same 80 mm from the wall, the brackets are as much longer.
    for off in [0.0, 0.08] {
        let l = build(
            "irc",
            &StairSpec::new(0.0, 2.7),
            &form(Support::Stringers, false),
        );
        let mut site = Site::new(l, V2::new(4.0, 4.0), V2::new(0.6, -0.8));
        let plan = rect(0.5 + off, -1.0, 0.7 + off, 5.0);
        for (low, high) in [(0.0, 2.45), (2.7, 5.1)] {
            site.walls.push(Standing {
                plan: orbit_core::kinds::stair::plan::corners(&plan).to_vec(),
                low,
                high,
            });
        }
        let h = House::new(site);
        assert_eq!(h.runs[1][0].carrier, Carrier::Wall);
        assert_eq!(h.runs[0][0].carrier, Carrier::Posts);
        let rail = cells(&h.rails[1].envelope);
        let brackets: Vec<&Cell> = rail.iter().filter(|c| &*c.tag.role == "bracket").collect();
        let right = h.site.frame.vector(V3::X);
        let dir = h.site.frame.vector(V3::Y);
        let face = right.dot(to_world(&h.site.frame, V2::new(0.5 + off, 0.0)).with_z(0.0));
        assert!(rail
            .iter()
            .all(|c| matches!(&*c.tag.role, "rail" | "bracket")));
        for b in &brackets {
            let (from, to) = b.extent(right);
            near(to, face);
            near(to - from, 0.010 + off);
            near_volume(b.volume(), 0.012 * 0.012 * (0.010 + off));
        }
        let mut at: Vec<f64> = brackets.iter().map(|b| b.extent(dir).0).collect();
        at.sort_by(f64::total_cmp);
        assert!(at.len() >= 4);
        assert!(at.windows(2).all(|p| p[1] - p[0] <= SPACING + 1e-6));
        // The first and the last stand 12 mm in from the ends of the rail, to their middles.
        near(at[at.len() - 1] - at[0], 3.78 + NU - 0.024);
        // No part of the well's guard is on the side of the wall.
        let guard = cells(&h.guards[0].built.envelope);
        assert!(guard.iter().all(|c| c.extent(right).1 < face));
        assert_accepted(&h);
    }
}

/// The brackets of the right rail of a straight stair, 2.7 m high, on walls of the own frame: from and to along the stair,
/// and their length. The floor ends at `floor_to`, where a wall goes up past it.
fn brackets_on(
    support: Support,
    mount: Mount,
    walls: &[(Rect2, f64, f64)],
    floor_to: Option<f64>,
) -> (House, Vec<(f64, f64)>) {
    let l = build(
        "irc",
        &shaped(Shape::Straight, Turn::Left, support, 2.7),
        &form(support, false),
    );
    let mut site = Site::new(l, V2::ZERO, NORTH);
    site.mount[1] = mount;
    site.floors = floor_to.map(|x| rect(-3.0, -3.5, x, 8.0));
    for (plan, low, high) in walls {
        site.walls.push(Standing {
            plan: orbit_core::kinds::stair::plan::corners(plan).to_vec(),
            low: *low,
            high: *high,
        });
    }
    let h = House::new(site);
    let mut out: Vec<(f64, f64)> = cells(&h.rails[1].envelope)
        .iter()
        .filter(|c| &*c.tag.role == "bracket")
        .map(|c| (c.extent(V3::Y).0, c.extent(V3::X).1 - c.extent(V3::X).0))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    (h, out)
}

/// The elevation of the middle of a bracket: that of a handrail 40 mm deep whose top is 900 mm over the pitch line.
fn bracket_level(h: &House, from: f64) -> f64 {
    let s = &h.site.layout.solution;
    let along = from + ROD / 2.0 + s.nosing;
    s.riser + s.riser / s.going * along + 0.88
}

#[test]
fn no_bracket_goes_through_a_floor_to_a_wall_that_passes_it() {
    // One wall through both storeys, 50 mm off the stair, with the floor up to its face: 50 mm of floor are between the
    // stair and the wall, at the heights from 2.45 to 2.7.
    for support in Support::ALL {
        let wall = (rect(0.55, -1.0, 0.75, 6.0), 0.0, 5.1);
        let (h, found) = brackets_on(support, Mount::Auto, &[wall], Some(0.55));
        assert_accepted(&h);
        let inset = if support == Support::Hung {
            0.016
        } else {
            0.010
        };
        assert!(found.len() >= 4);
        for (at, long) in &found {
            near(*long, inset + 0.05);
            let z = bracket_level(&h, *at);
            assert!(z + 0.006 <= 2.45 + 1e-4 || z - 0.006 >= 2.7 - 1e-4, "{z}");
        }
        assert!(found.windows(2).all(|p| p[1].0 - p[0].0 <= SPACING + 1e-6));
        // It does reach the wall over the floor too.
        assert!(bracket_level(&h, found[found.len() - 1].0) > 2.7);
    }
}

#[test]
fn a_rail_told_to_be_on_a_wall_reaches_for_it_whatever_the_distance() {
    // 7.7, `mount: wall`. The wall is 300 mm off; before it stands a stub 20 mm off, along 400 mm of the flight.
    let far = |low, high| (rect(0.8, -1.0, 1.0, 6.0), low, high);
    let stub = (rect(0.52, 1.0, 0.7, 1.4), 0.0, 2.45);
    let walls = [far(0.0, 2.45), far(2.7, 5.1), stub];
    let (h, found) = brackets_on(Support::Stringers, Mount::Wall, &walls, None);
    assert_accepted(&h);
    assert!(found.len() >= 3);
    for (at, long) in &found {
        let before = *at + ROD > 1.0 && *at < 1.4;
        near(*long, if before { 0.03 } else { 0.31 });
        // The guard stands on the upper floor, between the stair and the wall, up to 1 m above it.
        assert!(bracket_level(&h, *at) < 2.45);
    }
    // Under `auto` that is no wall for a rail.
    let (h, found) = brackets_on(Support::Stringers, Mount::Auto, &walls, None);
    assert_eq!((h.runs[1][0].carrier, found.len()), (Carrier::Posts, 0));
}

// ---- Zones and wells ----

#[test]
fn the_zones_are_the_prisms_of_7_5() {
    for h in every_style() {
        let l = &h.site.layout;
        let s = &l.solution;
        let clear = s.width - 0.120;
        let mut names = Vec::new();
        for z in &h.zones {
            names.push(z.name.to_string());
            assert_eq!(z.required, H);
            assert!(!z.cells.is_empty());
            let plan: f64 = match z.kind {
                ClearanceKind::Headroom { flight } => {
                    let f = &l.flights[flight as usize];
                    // Upright it is as high as the headroom all along, so its volume is that of its plan.
                    clear * (f.flight.run + s.nosing)
                }
                ClearanceKind::Approach { .. } => clear * s.approach,
                ClearanceKind::Landing => {
                    let w = s.width;
                    let (m, nu) = (0.060, s.nosing);
                    match s.shape {
                        // Between the flights' edges and 60 mm short of the free ones.
                        Shape::L => clear * (w - m) + (w - 2.0 * m) * (m - nu),
                        _ => {
                            let whole = 2.0 * w + s.gap - 2.0 * m;
                            whole * (w - 2.0 * m) + clear * m + clear * (m - nu)
                        }
                    }
                }
                _ => panic!("{:?}", z.kind),
            };
            near_volume(volume(&z.cells), plan * H);
        }
        let want: &[&str] = if s.shape == Shape::Straight {
            &["foot", "headroom_1", "arrival"]
        } else {
            &["foot", "headroom_1", "landing", "headroom_2", "arrival"]
        };
        assert_eq!(names, want);
        // They do not overlap, and nothing of the stair or its railings is in one.
        let zones: Vec<Cell> = h.zones.iter().flat_map(|z| z.cells.clone()).collect();
        assert_apart(&zones);
        for z in &zones {
            for c in h.cells() {
                assert!(
                    matches!(separate(z, &c), Separation::Apart(_)),
                    "{:?}",
                    c.tag
                );
            }
        }
    }
}

#[test]
fn a_well_is_the_plan_projection_through_the_slab() {
    for h in every_style() {
        let deck = h.site.slabs[0];
        let w = &h.guards[0].well;
        let region = w.region(&h.site.frame);
        assert_eq!(region.len(), w.parts.len());
        assert!(region.iter().all(|r| r.is_bounded()));
        // Cut from a slab that reaches beyond it, it takes its plan times the thickness, whatever the slab is.
        let plan = h.floor_plan();
        let mut level = h.site.frame;
        level.origin.z = 0.0;
        let path = orbit_core::value::Path2 {
            pts: orbit_core::kinds::stair::plan::corners(&plan).to_vec(),
            closed: true,
            ..Default::default()
        };
        // 100 mm higher and lower than the floor: the region goes no further than the floor itself.
        let (low, high) = (deck.underside - 0.1, deck.top + 0.1);
        let mut left = Solid::prism_in(&level, &path, low, high, None).unwrap();
        let mut taken = Vec::new();
        for r in &region {
            let (k, out) = left.subtract_region(r);
            left = k;
            taken.extend(out.cells);
        }
        let open: f64 = w.parts.iter().map(|p| p.size().x * p.size().y).sum();
        near_volume(volume(&taken), open * 0.25);
        for c in &taken {
            near(c.extent(V3::Z).0, deck.underside);
            near(c.extent(V3::Z).1, deck.top);
        }
        // The parts do not overlap, and each zone where it is in the slab's height is inside them in plan.
        for (i, a) in w.parts.iter().enumerate() {
            assert!(w.parts[i + 1..].iter().all(|b| !shares(a, b)));
        }
        for z in h.site.layout.zones.iter().flat_map(|z| &z.cells) {
            let steps = 50;
            for i in 0..steps {
                let t = (f64::from(i) + 0.5) / f64::from(steps);
                let size = z.rect.size();
                let p = if z.dir.x.abs() > 0.5 {
                    z.rect.min + V2::new(t * size.x, size.y / 2.0)
                } else {
                    z.rect.min + V2::new(size.x / 2.0, t * size.y)
                };
                let low = z.floor(p);
                if low < deck.top - TOL && low + z.height > deck.underside + TOL {
                    let e = V2::new(1e-6, 1e-6);
                    let spot = orbit_core::num::Rect2::from_points([p - e, p + e]);
                    let covered: f64 = w.parts.iter().map(|r| common_area(r, &spot)).sum();
                    assert!((covered - 4e-12).abs() < 1e-15, "{p:?}");
                }
            }
        }
    }
}

// ---- The acceptance models ----

#[test]
fn stair_7_10_case_01_the_solids_of_model_a() {
    let h = model_a();
    let count = |role: &str| h.of(role).iter().filter(|c| c.tag.inst == STAIR).count();
    assert_eq!(
        (count("tread"), count("riser"), count("stringer")),
        (14, 14, 2)
    );
    assert_eq!((count("rod"), count("landing"), count("post")), (0, 0, 0));
    // The well: 3.448 m long and 1.0 m wide, from 332 mm beyond the first riser to the arrival edge.
    let w = &h.guards[0].well;
    let region = &w.region(&h.site.frame);
    assert_eq!(region.len(), 1);
    let part = w.parts[0];
    assert!((part.min.y - 0.332).abs() < 5e-4);
    assert!((part.size().y - 3.448).abs() < 5e-4);
    near(part.size().x, 1.0);
    near(part.size().x * part.size().y * 0.25, 0.862);
    // Tread 14 reaches the arrival edge, 180 mm below the floor's top, and does not meet the slab.
    let last = &h.of("tread")[13];
    near(last.extent(V3::X).1, 5.78);
    near(last.extent(V3::Z).1, 2.52);
    // The top of the zone at the arrival edge.
    let zone = &h.zones[1].cells[0];
    assert!((zone.extent(V3::Z).1 - 4.749).abs() < 5e-4);
    assert_eq!(h.zones[1].kind, ClearanceKind::Headroom { flight: 0 });
    // The row that the checker reads.
    let row = h.site.layout.stair_row(&h.site.frame, STAIR, &RAILS);
    assert_eq!((row.stair, row.flights.len(), row.axis), (STAIR, 1, None));
    let f = &row.flights[0];
    assert_eq!((f.treads, f.from, f.to), ((1, 14), None, None));
    assert_eq!(f.rails, RAILS);
    assert!((f.dir - EAST).length() < 1e-12);
    assert!((f.arrival.0 - V2::new(5.78, 3.5)).length() < 1e-5);
    assert!((f.arrival.1 - V2::new(5.78, 2.5)).length() < 1e-5);
}

#[test]
fn the_stair_row_names_the_landing_between_two_flights() {
    for h in every_style() {
        let l = &h.site.layout;
        let row = l.stair_row(&h.site.frame, STAIR, &RAILS);
        assert_eq!(row.flights.len(), l.flights.len());
        for (f, own) in row.flights.iter().zip(&l.flights) {
            assert_eq!(f.treads, own.flight.treads());
            near(f.dir.length(), 1.0);
            let got = f.arrival.1 - f.arrival.0;
            near(got.length(), l.solution.width);
            near(got.dot(f.dir), 0.0);
        }
        if let [one, two] = row.flights.as_slice() {
            let index = h.of("landing")[0].tag.index;
            assert_eq!((one.from, one.to), (None, Some(index)));
            assert_eq!((two.from, two.to), (Some(index), None));
            assert_eq!(one.treads.1 + 1, index);
            assert_eq!(two.treads.0, index + 1);
        }
    }
}

#[test]
fn stair_7_10_case_08_the_rods_of_model_c() {
    let h = model_c();
    let l = &h.site.layout;
    let (treads, rods) = (h.of("tread"), h.of("rod"));
    assert_eq!((treads.len(), rods.len()), (20, 40));
    assert!(h.of("riser").is_empty() && h.of("stringer").is_empty());
    assert!(h.rails.iter().all(|r| r.envelope.parts.is_empty()));
    let hatch = l.well(&h.site.slabs[0]).unwrap().parts[0];
    near(hatch.size().x, 1.1);
    assert!((hatch.size().y - 3.63).abs() < 0.005);
    let (mut beside, mut under) = (0, 0);
    let deck = h.bundle();
    for t in &treads {
        let own: Vec<&Cell> = rods.iter().filter(|r| r.tag.index == t.tag.index).collect();
        assert_eq!(own.len(), 2);
        for r in own {
            // The end contact of 7.10: 12 mm by 12 mm.
            let end = touching(r, t);
            assert!((end - 1.44e-4).abs() < 1e-7, "{end}");
            near(r.extent(V3::Z).0, t.extent(V3::Z).1);
            // The outer face is in the stair's side plane, x = 5.6 ± 0.55.
            let (a, b) = r.extent(V3::X);
            near(b - a, ROD);
            near(((a + b) / 2.0 - 5.6).abs(), 0.55 - ROD / 2.0);
            // In the hatch it goes to the floor's top beside the edge; elsewhere to the underside.
            let y = r.centroid().y;
            let low_edge = to_world(&h.site.frame, V2::new(0.0, hatch.min.y)).y;
            let top = r.extent(V3::Z).1;
            if y > low_edge {
                near(top, 0.0);
                beside += 1;
            } else {
                near(top, -0.4);
                under += 1;
            }
        }
    }
    assert_eq!(beside + under, 40);
    assert!(beside > 0 && under > 0, "{beside} {under}");
    // In the bundle, each of those beside the hatch touches the edge of the tray over its whole height.
    let role = |at: CellAddr| match at {
        CellAddr::Body(b, c) => deck.bodies[b as usize].cells[c as usize].role.to_string(),
        _ => panic!("{at:?}"),
    };
    let faces = deck.contacts.iter().filter(|c| c.plane.n.z.abs() < 1e-9);
    let faces = faces.filter(|c| role(c.a) == "rod" || role(c.b) == "rod");
    let areas: Vec<f64> = faces.map(|c| area_of(&c.polygon)).collect();
    assert_eq!(areas.len(), beside);
    for a in areas {
        // Tread 20's rods, a riser below the top, are shorter than the tray is thick.
        assert!(a <= 0.4 * ROD + 1e-6 && a >= 0.18 * ROD - 1e-6, "{a}");
    }
}

fn area_of(ring: &[P3i]) -> f64 {
    let p: Vec<V3> = ring.iter().map(|p| p.to_v3()).collect();
    let twice = p
        .windows(2)
        .fold(V3::ZERO, |s, w| s + (w[0] - p[0]).cross(w[1] - p[0]));
    twice.length() / 2.0
}

#[test]
fn a_rod_ends_where_something_holds_it() {
    let spec = shaped(Shape::Straight, Turn::Left, Support::Hung, 2.7);
    let l = build("irc", &spec, &form(Support::Hung, true));
    // Without any floor the rods go up to the arrival level.
    let free = l.rods(&[]);
    assert_eq!(free.len(), 28);
    assert!(free.iter().all(|r| r.z.1 == l.arrival_level()));
    // Under something named by `hang_from`, to its underside.
    let hung = l.rods(&[Crossing {
        slab: slab(3.5, 0.2),
        well: None,
    }]);
    assert!(hung.iter().all(|r| (r.z.1 - 3.3).abs() < 1e-9));
    // Under a floor whose well it passes with nothing beside it, on to the next.
    let mut well = l.well(&slab(2.7, 0.25)).unwrap();
    let r = &mut well.parts[0];
    r.min.x -= 0.3;
    r.max.x += 0.3;
    r.min.y = 1.0;
    r.max.y += 0.3;
    let open = Crossing {
        slab: slab(2.7, 0.25),
        well: Some(well),
    };
    let above = Crossing {
        slab: slab(5.4, 0.25),
        well: None,
    };
    let both = l.rods(&[above.clone(), open.clone()]);
    assert_eq!(both.len(), 28);
    let through = both.iter().filter(|r| (r.z.1 - 5.15).abs() < 1e-9).count();
    let short = both.iter().filter(|r| (r.z.1 - 2.45).abs() < 1e-9).count();
    assert!(through > 0 && short > 0 && through + short == 28);
    // With nothing above that, those are left out: they would hang from nothing.
    assert_eq!(l.rods(&[open]).len(), short);
}

#[test]
fn a_stair_outside_the_world_is_refused() {
    let l = build(
        "irc",
        &StairSpec::new(0.0, 2.7),
        &form(Support::Stringers, false),
    );
    let of = |role: &str| material(role, Support::Stringers);
    let frame = l.frame(Pin::Foot, V2::new(9000.0, 0.0), EAST);
    let place = Place {
        frame: &frame,
        inst: InstId(1),
        material: &of,
    };
    assert_eq!(l.structure(&place, &[]).unwrap_err().code, codes::E_RANGE);
    assert_eq!(l.clearances(&place).unwrap_err().code, codes::E_RANGE);
}

#[test]
fn the_two_hands_are_mirror_images() {
    for support in Support::ALL {
        for shape in [Shape::L, Shape::U] {
            let [left, right] = [Turn::Left, Turn::Right].map(|turn| {
                let l = build(
                    "irc",
                    &shaped(shape, turn, support, 2.7),
                    &form(support, false),
                );
                let mut site = Site::new(l, V2::ZERO, NORTH);
                if turn == Turn::Right {
                    site.frame = Frame {
                        x: -site.frame.x,
                        ..site.frame
                    };
                }
                House::new(site)
            });
            let (a, b) = (left.cells(), right.cells());
            assert_eq!(a.len(), b.len());
            let sum = |c: &[Cell]| {
                c.iter()
                    .fold(V3::ZERO, |s, c| s + c.centroid() * c.volume())
            };
            near_volume(volume(&a), volume(&b));
            assert!((sum(&a) - sum(&b)).length() < 1e-4);
        }
    }
}

// ---- Random stairs ----

proptest! {
    #![proptest_config(ProptestConfig::with_cases(150))]

    /// Any legal stair, straight, L or U and of either hand: its solids are valid and share no volume, and over every
    /// tread and landing the zones stand on it with the profile's headroom, clear of everything it is built with.
    #[test]
    fn any_legal_stair_is_sound_and_has_its_headroom(any in random::any_site()) {
        let Some(site) = any.site() else { return Ok(()) };
        let headroom = profile(site.rules, site.layout.solution.shape).headroom;
        let h = House::new(site);
        h.envelopes().for_each(assert_sound);
        let all = h.cells();
        assert_apart(&all);
        let zones: Vec<&Cell> = h.zones.iter().flat_map(|z| &z.cells).collect();
        for z in &zones {
            for c in &all {
                if z.aabb().overlaps(&c.aabb()) {
                    prop_assert!(matches!(separate(z, c), Separation::Apart(_)), "{:?}", c.tag);
                }
            }
        }
        // On an upright line through the middle of each tread: the zone begins at or above it, less than a riser up.
        let l = &h.site.layout;
        for (f, i) in l.flights.iter().zip(0u32..) {
            let zone = h.zones.iter().find(|z| z.kind == ClearanceKind::Headroom { flight: i });
            let zone = &zone.unwrap().cells[0];
            for t in &f.treads {
                for s in [t.s.0 + 1e-3, (t.s.0 + t.s.1) / 2.0, t.s.1 - 1e-3] {
                    let p = to_world(&h.site.frame, f.flight.at(s, 0.0));
                    let (low, high) = upright(zone, p).unwrap();
                    prop_assert!(high - low >= headroom - TOL);
                    prop_assert!(low >= t.top - TOL, "{low} {}", t.top);
                    prop_assert!(low - t.top <= l.solution.riser * (1.0 + 0.06 / l.solution.going) + TOL);
                    prop_assert!(high - t.top >= headroom - TOL);
                }
            }
        }
    }
}

/// A stair that no profile judges, however steep, narrow or short its steps are.
fn wild() -> impl Strategy<Value = (StairSpec, Form, Infill, f64)> {
    (
        (0.05f64..4.0, 0.15f64..3.0, 0.0f64..0.5, 0.0f64..0.05),
        (0usize..3, 0usize..3, 0usize..4, any::<bool>()),
        (
            proptest::option::of(2u32..30),
            proptest::option::of(0.05f64..0.5),
            proptest::option::of(0.002f64..0.3),
            0.02f64..1.0,
        ),
    )
        .prop_map(|(sizes, (support, shape, infill, left), pins)| {
            let (rise, width, gap, nosing) = sizes;
            let (riser_count, going, tread_thickness, deck) = pins;
            let support = Support::ALL[support];
            let turn = if left { Turn::Left } else { Turn::Right };
            let plain = shaped(Shape::ALL[shape], turn, support, rise);
            let spec = StairSpec {
                width: Some(width),
                gap,
                nosing: if support == Support::Solid {
                    0.0
                } else {
                    nosing
                },
                riser_count,
                going,
                ..plain
            };
            let form = Form {
                tread_thickness,
                ..form(support, left)
            };
            (spec, form, Infill::ALL[infill], deck)
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(150))]

    /// Under `rules: none` whatever the solver and the layout let through is built, and no two of its parts collide.
    #[test]
    fn a_stair_that_no_rule_judges_is_still_sound((spec, form, infill, deck) in wild()) {
        let p = profile("none", spec.shape);
        let Ok(solved) = solve(&spec, &p) else { return Ok(()) };
        let Ok(l) = layout(&solved.solution, &form, &p) else { return Ok(()) };
        let mut site = Site::new(l, V2::new(3.3, 0.7), V2::new(0.6, 0.8));
        site.rules = "none";
        site.infill = infill;
        site.slabs = vec![slab(site.layout.arrival_level(), deck)];
        let h = House::new(site);
        h.envelopes().for_each(assert_sound);
        assert_apart(&h.cells());
    }
}

/// Where an upright line through a plan point is inside a cell.
fn upright(c: &Cell, p: V2) -> Option<(f64, f64)> {
    let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
    for f in &c.planes {
        let rest = f.d - f.n.dot(p.with_z(0.0));
        if f.n.z.abs() < 1e-9 {
            if rest < -1e-6 {
                return None;
            }
        } else if f.n.z > 0.0 {
            high = high.min(rest / f.n.z);
        } else {
            low = low.max(rest / f.n.z);
        }
    }
    (low < high).then_some((low, high))
}
