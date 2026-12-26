//! S1 (12.5) from the prover to the checker: what hangs together with the ground, by component, and what does not.

mod prove_kit;

use orbit_base::bundle::ObligationClass::S1;
use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::Frame;
use prove_kit::*;

fn path_of(b: &ProofBundle, body: InstId) -> Vec<(CompRef, CompRef, u32)> {
    let row = b
        .evidence
        .iter()
        .find(|o| o.class == S1 && o.subjects == [body]);
    match &row.expect("a row").evidence {
        Evidence::Certificates(list) => match list.as_slice() {
            [Certificate::Path(steps)] => steps.clone(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

fn adrift(b: &ProofBundle, body: InstId) -> Vec<InstId> {
    let row = b
        .evidence
        .iter()
        .find(|o| o.class == S1 && o.subjects == [body]);
    match &row.expect("a row").evidence {
        Evidence::Counterexample(Counterexample::Missing(list)) => list.clone(),
        other => panic!("{other:?}"),
    }
}

/// A block on the ground, one on it, and one `gap` over that.
fn tower(f: Frame, gap: f64) -> (Kit, [InstId; 3]) {
    let mut k = Kit::new(f);
    let low = k.solid("low", "box", cuboid(&f, [0., 1.], [0., 1.], [0., 1.]));
    let mid = k.solid("mid", "box", cuboid(&f, [0.2, 0.8], [0.2, 0.8], [1., 2.]));
    let top = cuboid(&f, [0., 1.], [0., 1.], [2. + gap, 3. + gap]);
    let top = k.solid("top", "box", top);
    (k, [low, mid, top])
}

#[test]
fn a_supported_block_is_accepted_and_a_floating_one_refuted() {
    for (name, f) in upright() {
        let (k, [low, mid, top]) = tower(f, 0.0);
        let b = k.prove();
        accepted(name, &b);
        // In a model without terrain, what stands at the ground is a root and takes no step.
        assert_eq!(path_of(&b, low), []);
        assert_eq!(path_of(&b, mid), [(CompRef(1, 0), CompRef(0, 0), 0)]);
        assert_eq!(path_of(&b, top), [(CompRef(2, 0), CompRef(1, 0), 1)]);

        let (k, [.., top]) = tower(f, 0.01);
        let b = k.prove();
        assert_eq!(failing(&b), [S1], "{name}");
        refused(name, &b, S1, Verdict::Refuted, &["floating", "top"]);
        assert_eq!(adrift(&b, top), [top]);
    }
}

/// "Edges are contacts between components of different bodies": the two parts of one block each need their own.
#[test]
fn each_component_of_a_body_is_supported_by_itself() {
    for (name, f) in upright() {
        for (gap, sound) in [(0.0, true), (0.02, false)] {
            let mut k = Kit::new(f);
            k.solid("base", "box", cuboid(&f, [0., 3.], [0., 1.], [0., 1.]));
            let mut cells = cuboid(&f, [0., 1.], [0., 1.], [1., 2.]);
            cells.extend(cuboid(&f, [2., 3.], [0., 1.], [1. + gap, 2.]));
            let pair = k.solid("pair", "extrude", cells);
            let b = k.prove();
            if sound {
                accepted(name, &b);
                let steps = path_of(&b, pair);
                let from: Vec<CompRef> = steps.iter().map(|s| s.0).collect();
                assert_eq!(from, [CompRef(1, 0), CompRef(1, 1)]);
            } else {
                refused(name, &b, S1, Verdict::Refuted, &["`pair` body 1"]);
                assert_eq!(adrift(&b, pair), [pair]);
            }
        }
    }
}

/// Cells of one body that share a face are one component, however long the chain, and it goes by its lowest cell.
#[test]
fn cells_that_share_a_face_are_one_component() {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    k.solid("post", "box", cuboid(&f, [0., 1.], [0., 1.], [0., 1.]));
    // The cell that rests on the post is the last.
    let span = |i: usize| [i as f64, i as f64 + 1.0];
    let cells = (0..6)
        .rev()
        .flat_map(|i| cuboid(&f, span(i), [0., 1.], [1., 2.]));
    let beam = k.solid("beam", "extrude", cells.collect());
    let b = k.prove();
    accepted("a beam", &b);
    assert_eq!(path_of(&b, beam), [(CompRef(1, 0), CompRef(0, 0), 0)]);
}

/// "`A_MIN` is 0.25 cm²", and a touch along an edge is no contact however long it is.
#[test]
fn a_contact_that_is_too_small_supports_nothing() {
    let side = |square: f64| square.sqrt();
    // 0.25 cm² with one per cent to spare, and one fifth too little.
    for (lap, sound) in [(side(0.2525e-4), true), (side(0.2e-4), false), (0.0, false)] {
        for (name, f) in upright() {
            let mut k = Kit::new(f);
            k.solid("low", "box", cuboid(&f, [0., 1.], [0., 1.], [0., 1.]));
            let high = cuboid(&f, [1. - lap, 2.], [1. - lap, 2.], [1., 2.]);
            k.solid("high", "box", high);
            let b = k.prove();
            if sound {
                accepted(name, &b);
            } else {
                assert_eq!(failing(&b), [S1], "{name} {lap}");
            }
        }
    }
}

/// With terrain in the model only what hangs together with it stands, whatever its height; water carries nothing.
#[test]
fn terrain_is_the_root_and_water_is_none() {
    for (name, f) in upright() {
        for (site, sound) in [("terrain", true), ("water", false)] {
            let mut k = Kit::new(f);
            // The other ground, so that there is terrain in both.
            k.solid(
                "far",
                "terrain",
                cuboid(&f, [20., 30.], [0., 9.], [-1., 0.]),
            );
            k.solid("pool", site, cuboid(&f, [0., 9.], [0., 9.], [-1., 0.]));
            let pier = k.solid("pier", "box", cuboid(&f, [1., 2.], [1., 2.], [0., 1.]));
            let b = k.prove();
            // A site block owes nothing itself.
            let owing = b.evidence.iter().filter(|o| o.class == S1);
            assert_eq!(
                owing.map(|o| o.subjects.clone()).collect::<Vec<_>>(),
                [vec![pier]]
            );
            if sound {
                accepted(name, &b);
            } else {
                refused(name, &b, S1, Verdict::Refuted, &["pier"]);
            }
        }
    }
}

/// What stands on the ground of a model without terrain is what reaches down to `document.ground`.
#[test]
fn the_ground_is_where_the_document_says() {
    let f = turned(30.0);
    for (ground, sound) in [(0.0, true), (0.5, true), (-0.5, false)] {
        let (mut k, _) = tower(f, 0.0);
        k.facts.ground = ground;
        let b = k.prove();
        assert_eq!(check_ok(&b), sound, "ground at {ground}");
    }
}

fn check_ok(b: &ProofBundle) -> bool {
    orbit_check::check(b).accepted
}

/// Hanging counts: support is connectivity, not statics.
#[test]
fn a_block_may_hang() {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    k.solid("post", "box", cuboid(&f, [0., 1.], [0., 1.], [0., 3.]));
    k.solid("arm", "box", cuboid(&f, [1., 3.], [0., 1.], [2., 3.]));
    k.solid("lamp", "box", cuboid(&f, [2., 2.5], [0.2, 0.5], [1.5, 2.]));
    accepted("a lamp on an arm", &k.prove());
}

/// Faces that lean from each other by one or two degrees are back to back for the checker and not for the kernel. The
/// prover then states no path, since it cannot name the components, and the checker finds them itself.
#[test]
fn a_body_of_doubtful_components_states_no_path() {
    let f = Frame::WORLD;
    let mut k = Kit::new(f);
    k.solid("base", "box", cuboid(&f, [0., 3.], [0., 1.], [0., 1.]));
    let lean = 0.03;
    let ring = [(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0 + lean, 1.0)];
    let mut cells = cuboid(&f, [0., 1.], [0., 1.], [1., 2.]);
    cells.extend(prism(&f, &path(&ring, &[]), [1., 2.]));
    let pair = k.solid("pair", "extrude", cells);
    let b = k.prove();
    accepted("two leaning blocks", &b);
    let row = b
        .evidence
        .iter()
        .find(|o| o.class == S1 && o.subjects == [pair]);
    let stated = &row.expect("a row").evidence;
    assert_eq!(*stated, Evidence::Certificates(vec![Certificate::Data]));
}

/// A stated path is not taken on trust: a wrong step spoils it.
#[test]
fn a_false_step_is_found_out() {
    let (k, [_, mid, _]) = tower(turned(30.0), 0.0);
    let good = k.prove();
    let spoil: [(&str, (CompRef, CompRef, u32)); 4] = [
        ("another contact", (CompRef(1, 0), CompRef(0, 0), 1)),
        ("no contact", (CompRef(1, 0), CompRef(0, 0), 9)),
        ("another component", (CompRef(1, 0), CompRef(2, 0), 0)),
        ("no component", (CompRef(1, 7), CompRef(0, 0), 0)),
    ];
    for (what, step) in spoil {
        let mut b = good.clone();
        let mut rows = b.evidence.iter_mut();
        let row = rows
            .find(|o| o.class == S1 && o.subjects == [mid])
            .expect("a row");
        row.evidence = Evidence::Certificates(vec![Certificate::Path(vec![step])]);
        assert!(!check_ok(&b), "{what}");
    }
}

/// Random piles of bricks, each on the one before it or a little over it: accepted when none has a gap, and otherwise the
/// first that has one is named, and nothing below it.
#[test]
fn random_towers_stand_or_fall_as_built() {
    let mut fell = 0;
    for seed in 0..60 {
        let mut dice = Dice(seed);
        let f = turned(dice.within(0.0, 360.0));
        let mut k = Kit::new(f);
        let (mut z, mut gap_at) = (0.0, None);
        let count = 2 + (dice.unit() * 6.0) as usize;
        for i in 0..count {
            if i > 0 && dice.unit() < 0.1 {
                gap_at.get_or_insert(i);
                z += dice.within(0.002, 0.2);
            }
            let (x, high) = (dice.within(0.0, 0.5), dice.within(0.1, 0.6));
            let brick = cuboid(&f, [x, x + 1.0], [0., 1.], [z, z + high]);
            k.solid(&format!("brick{i}_"), "box", brick);
            z += high;
        }
        let b = k.prove();
        let named: Vec<String> = faults(&b).into_iter().map(|f| f.3).collect();
        match gap_at {
            None => assert_eq!(named, Vec::<String>::new(), "seed {seed}"),
            Some(at) => {
                fell += 1;
                assert_eq!(named.len(), count - at, "seed {seed}: {named:?}");
                assert!(named.iter().any(|m| m.contains(&format!("brick{at}_"))));
            }
        }
    }
    assert!(fell > 5 && fell < 55, "{fell}");
}

/// A chain takes one step for each block, however far from the ground it is.
#[test]
fn a_chain_of_blocks_takes_a_step_each() {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    let count = 200;
    let mut last = None;
    for i in 0..count {
        let x = [f64::from(i), f64::from(i) + 1.0];
        let z = if i == 0 { [0.0, 1.0] } else { [0.5, 1.0] };
        last = Some(k.solid(&format!("link{i}_"), "box", cuboid(&f, x, [0., 1.], z)));
    }
    let b = k.prove();
    accepted("a chain", &b);
    let steps = b
        .evidence
        .iter()
        .filter(|o| o.class == S1)
        .map(|o| path_of(&b, o.subjects[0]).len());
    assert_eq!(steps.sum::<usize>(), count as usize - 1);
    let end = path_of(&b, last.expect("a link"));
    assert_eq!(end, [(CompRef(199, 0), CompRef(198, 0), 198)]);
}

/// The same model gives the same bundle, to the last digit.
#[test]
fn a_bundle_is_the_same_every_time() {
    let build = || {
        let mut k = Kit::new(turned(30.0));
        build::climb(&mut k, &build::straight());
        format!("{:?}", k.prove())
    };
    assert_eq!(build(), build());
}

// ---- faces that lean a little from each other ----

/// A deck that falls 1 in `fall` along x, and a plate `thick` across the fall, `gap` over the deck at its nearest. Its
/// foot is level.
fn on_a_fall(f: Frame, fall: f64, thick: f64, gap: f64) -> Kit {
    let mut k = Kit::new(f);
    let top = |x: f64| x / fall;
    let section = [
        (-1.0, -0.3),
        (1.0, -0.3),
        (1.0, top(1.0)),
        (-1.0, top(-1.0)),
    ];
    // The section is in the plane of x and z.
    let side = Frame {
        x: f.x,
        y: f.z,
        z: -f.y,
        ..f
    };
    let deck = k.solid(
        "deck",
        "box",
        prism(&side, &path(&section, &[]), [-2.0, 1.0]),
    );
    let foot = top(thick) + gap;
    let plate = cuboid(&f, [0.0, thick], [0.0, 1.0], [foot, 1.0]);
    let plate = k.solid("plate", "box", plate);
    k.relate(RelationKind::On, plate, deck, 0.0);
    k
}

/// 12.5: a contact is a common polygon within `TOL` of both faces. A narrow foot on a slight fall has one as long as its far
/// edge is within 61 µm of the deck, and floats when it is not. Prover and checker agree on every fall: nothing is
/// undecided.
#[test]
fn a_narrow_foot_on_a_slight_fall_is_decided() {
    use orbit_base::num::{RES, TOL};
    let mut dice = Dice(5);
    let (mut stood, mut fell) = (0, 0);
    for i in 0..600 {
        let f = turned(dice.within(0.0, 360.0));
        // From 0.29 to 2.55 degrees, and feet that are at most 2 TOL off the deck at one side.
        let fall = dice.within(22.5, 200.0);
        let open = dice.within(0.2, 2.0) * TOL;
        let thick = (open * fall).max(0.0012);
        let b = on_a_fall(f, fall, thick, 0.0).prove();
        let open = thick / fall;
        let what = format!("{i}: 1 in {fall}, {thick} wide, open {} steps", open / RES);
        let undecided = faults(&b).into_iter().filter(|v| v.2 == Verdict::Undecided);
        assert_eq!(undecided.collect::<Vec<_>>(), [], "{what}");
        // On a fall under 0.57 degrees the strip along the edge counts, which is wide enough. The lattice moves the far
        // edge by a step or two.
        if open < TOL - 4.0 * RES {
            accepted(&what, &b);
            stood += 1;
        } else if open > TOL + 4.0 * RES && fall < 95.0 {
            assert_eq!(failing(&b), [ObligationClass::C2, S1], "{what}");
            fell += 1;
        }
    }
    assert!(stood > 50 && fell > 30, "{stood} and {fell}");
}

/// The same between two cells of one body, one of which hangs on the other by such a foot.
#[test]
fn a_narrow_foot_inside_a_body_is_decided() {
    for (name, f) in upright() {
        for (thick, sound) in [(0.004, true), (0.012, false)] {
            let two = on_a_fall(f, 80.0, thick, 0.0);
            let m = two.model();
            let mut k = Kit::new(f);
            let both = m.bodies.iter().flat_map(|b| b.shell.clone());
            k.solid("both", "extrude", both.collect());
            // The deck stands on the ground, which is as low as its foot.
            k.facts.ground = -0.3;
            let b = k.prove();
            let undecided = faults(&b).into_iter().filter(|v| v.2 == Verdict::Undecided);
            assert_eq!(undecided.collect::<Vec<_>>(), [], "{name} {thick}");
            assert_eq!(check_ok(&b), sound, "{name} {thick}");
        }
    }
}

/// Two wide cells of one body that lean 0.3 degrees from each other share a strip for the kernel and nothing for the
/// checker, so for it they are two components. Each stands on a block of its own here: the prover must not say that one
/// is reached through the block of the other.
#[test]
fn two_views_of_one_body_do_not_spoil_its_support() {
    let f = Frame::WORLD;
    let mut k = Kit::new(f);
    k.solid("right", "box", cuboid(&f, [1.5, 2.5], [0., 1.], [0., 1.]));
    k.solid("left", "box", cuboid(&f, [-0.5, 0.5], [0., 1.], [0., 1.]));
    let lean = 0.005;
    let ring = [(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0 + lean, 1.0)];
    let mut cells = cuboid(&f, [0., 1.], [0., 1.], [1., 2.]);
    cells.extend(prism(&f, &path(&ring, &[]), [1., 2.]));
    k.solid("pair", "extrude", cells);
    accepted("two cells that lean", &k.prove());
}
