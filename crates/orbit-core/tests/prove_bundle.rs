//! The prover on its own: what it writes, without the checker (12.1). Whether the checker accepts it is tested in
//! `crates/orbit-app/tests/prove_*.rs`, which may name both.

use std::collections::BTreeMap;

use orbit_core::bundle::*;
use orbit_core::eval::{InstInfo, Model, ProofFacts, Relation};
use orbit_core::kernel::{skin, Body, Cell, CellTag, Solid};
use orbit_core::kinds::{CapMode, KindFlags, KindSchema, OutputSpec, RoleSpec};
use orbit_core::prove::cells::Cells;
use orbit_core::prove::pairs::Meetings;
use orbit_core::prove::rows::kind_row;
use orbit_core::value::Path2;
use orbit_core::{Frame, InstId, KindRef, RecordId, A_MIN, V2, V3};

/// A box turned by an angle, tagged with its block.
fn cuboid(turn: f64, id: u128, lo: [f64; 3], hi: [f64; 3]) -> Cell {
    let (sin, cos) = turn.sin_cos();
    let f = Frame {
        x: V3::new(cos, sin, 0.0),
        y: V3::new(-sin, cos, 0.0),
        ..Frame::WORLD
    };
    let path = Path2 {
        pts: vec![
            V2::new(lo[0], lo[1]),
            V2::new(hi[0], lo[1]),
            V2::new(hi[0], hi[1]),
            V2::new(lo[0], hi[1]),
        ],
        closed: true,
        fixed: vec![false; 4],
        labels: vec![None; 4],
        holes: vec![],
        ends: [None, None],
    };
    let solid = Solid::prism_in(&f, &path, lo[2], hi[2], None).unwrap();
    let tag = CellTag {
        inst: InstId(id),
        role: "body".into(),
        ..CellTag::untagged()
    };
    solid.cells[0].clone().stamped(&tag, 0)
}

fn body(id: u128, cell: Cell) -> Body {
    Body {
        id: InstId(id),
        members: vec![InstId(id)],
        shell: vec![cell.clone()],
        skin: skin(std::slice::from_ref(&cell)).unwrap(),
        cells: vec![cell],
        dropped: vec![],
    }
}

fn info(path: &str, parent: Option<u128>) -> InstInfo {
    InstInfo {
        kind: KindRef::Builtin("box".into()),
        class: "object".into(),
        record: None,
        parent: parent.map(InstId),
        path: path.into(),
        state: InstState::Evaluated,
        bodies: vec![],
        storeys: vec![],
        facts: InstFacts {
            rules: "none".into(),
            facts: vec![],
        },
    }
}

fn model(insts: Vec<(u128, InstInfo)>, bodies: Vec<Body>) -> Model {
    Model {
        seq: 0,
        insts: insts.into_iter().map(|(i, x)| (InstId(i), x)).collect(),
        bodies,
        claims: vec![],
        relations: vec![],
        roofs: vec![],
        stairs: vec![],
        presentations: BTreeMap::new(),
        diags: vec![],
        style: Default::default(),
        proof: ProofFacts::default(),
    }
}

/// Two boxes, the second `gap` above the first.
fn stack(turn: f64, gap: f64) -> Model {
    let lower = cuboid(turn, 1, [0.0; 3], [1.0; 3]);
    let upper = cuboid(turn, 2, [0.0, 0.0, 1.0 + gap], [0.5, 0.5, 2.0 + gap]);
    let mut m = model(
        vec![(1, info("lower", None)), (2, info("upper", None))],
        vec![body(1, lower), body(2, upper)],
    );
    m.relations.push(Relation {
        kind: RelationKind::On,
        subject: InstId(2),
        object: InstId(1),
        clear: 0.0,
        auto: false,
    });
    m
}

fn filed(b: &ProofBundle, class: ObligationClass) -> Vec<&Evidence> {
    let rows = b.evidence.iter().filter(|o| o.class == class);
    rows.map(|o| &o.evidence).collect()
}

/// The bundle is serialised as JSON: what is read back is what was written, to the last bit.
#[test]
fn a_bundle_survives_its_file() {
    for gap in [0.0, -0.1, 0.5] {
        let b = stack(0.7, gap).prove(&[]);
        let text = serde_json::to_string(&b).unwrap();
        let read: ProofBundle = serde_json::from_str(&text).unwrap();
        assert_eq!(read, b);
    }
}

#[test]
fn contact_shows_a_plane_and_a_polygon() {
    let b = stack(0.7, 0.0).prove(&[]);
    let [Evidence::Certificates(list)] = filed(&b, ObligationClass::C1)[..] else {
        panic!("{:?}", b.evidence)
    };
    let [Certificate::Planes(rows)] = &list[..] else {
        panic!("{list:?}")
    };
    let (a, z, plane) = rows[0];
    assert_eq!((a, z), (CellAddr::Body(0, 0), CellAddr::Body(1, 0)));
    // The first cell is below the plane: the floor between them, at 1 m.
    assert!((plane.n - V3::Z).length() < 1e-12 && (plane.d - 1.0).abs() < 1e-5);
    assert_eq!(b.contacts.len(), 1);
    let named = Evidence::Certificates(vec![Certificate::Contact(vec![0])]);
    assert_eq!(filed(&b, ObligationClass::C2), [&named]);
}

#[test]
fn an_overlap_shows_a_ball_and_a_gap_shows_what_is_missing() {
    let b = stack(0.7, -0.1).prove(&[]);
    let [Evidence::Counterexample(Counterexample::Ball { centre, radius, .. })] =
        filed(&b, ObligationClass::C1)[..]
    else {
        panic!("{:?}", b.evidence)
    };
    assert!((centre.z - 0.95).abs() < 1e-4 && (radius - 0.05).abs() < 1e-4);
    let b = stack(0.7, 0.5).prove(&[]);
    assert!(filed(&b, ObligationClass::C1).is_empty(), "far apart");
    let none = Evidence::Counterexample(Counterexample::Value {
        measured: 0.0,
        limit: A_MIN,
    });
    assert_eq!(filed(&b, ObligationClass::C2), [&none]);
}

/// The cells of an instance are those tagged with it or with a descendant, also where the parents go in a ring.
#[test]
fn cells_belong_to_a_block_and_to_all_above_it() {
    let one = body(3, cuboid(0.0, 3, [0.0; 3], [1.0; 3]));
    let mut m = model(
        vec![
            (1, info("house", None)),
            (2, info("house/shelf", Some(1))),
            (3, info("house/shelf/board", Some(2))),
            (4, info("other", None)),
        ],
        vec![one],
    );
    let own = [CellAddr::Body(0, 0)];
    let cells = Cells::new(&m);
    for id in 1..=3 {
        assert!(cells.of(InstId(id)).iter().eq(&own), "{id}");
        assert_eq!(cells.bodies_of(InstId(id)), [0]);
    }
    assert!(cells.of(InstId(4)).is_empty() && !cells.has(InstId(4)));
    let line = [3, 2, 1].map(InstId);
    assert_eq!(cells.lineage(InstId(3)), line);
    m.insts.insert(InstId(1), info("house", Some(3)));
    assert_eq!(Cells::new(&m).lineage(InstId(3)), line);
    assert_eq!(m.prove(&[]).bodies.len(), 1, "it ends");
}

/// The rows are in document order, and an instance the order leaves out is not lost.
#[test]
fn instances_are_in_document_order() {
    let named = |i| (i, info(&format!("b{i}"), None));
    let mut m = model((1..=4).map(named).collect(), vec![]);
    m.proof.order = [3, 1, 3, 9].map(InstId).to_vec();
    let b = m.prove(&[]);
    let order: Vec<InstId> = b.instances.iter().map(|i| i.inst).collect();
    assert_eq!(order, [3, 1, 2, 4].map(InstId));
}

#[test]
fn what_the_evaluator_states_is_passed_on() {
    let mut m = model(vec![(1, info("a", None))], vec![]);
    let row = NarrowRow {
        what: "crossing".into(),
        subject: InstId(1),
        object: None,
        volume: 0.25,
        reported: false,
    };
    m.proof = ProofFacts {
        catalog: 7,
        rules: "ibc".into(),
        ground: -1.5,
        attested: vec![AttestRow {
            rule: "require".into(),
            subject: InstId(1),
            measured: None,
            holds: true,
            message: "wide enough".into(),
        }],
        narrowed: vec![row],
        ..ProofFacts::default()
    };
    let b = m.prove(&[]);
    assert_eq!(
        (b.format, b.catalog, &*b.rules, b.ground),
        (1, 7, "ibc", -1.5)
    );
    assert_eq!(b.attested, m.proof.attested);
    // Not the checker's own finding, whoever wrote it (12.2).
    assert!(b.narrowed[0].reported && b.narrowed[0].volume == 0.25);
}

/// Two definitions of one name in different scopes have rows of different names, and neither takes a built-in's.
#[test]
fn kinds_have_names_of_their_own() {
    let mut m = model(vec![], vec![]);
    let kinds = [
        KindRef::Builtin("wall".into()),
        KindRef::Defined(RecordId(1)),
        KindRef::Defined(RecordId(2)),
    ];
    for (i, kind) in (1..).zip(&kinds) {
        let mut one = info(&format!("b{i}"), None);
        one.kind = kind.clone();
        one.class = "wall".into();
        m.insts.insert(InstId(i), one);
        let row = KindRow {
            name: "wall".into(),
            class: "wall".into(),
            physical: true,
            may_be_empty: false,
            roles: vec![],
            expects: vec![],
        };
        m.proof.kinds.insert(kind.clone(), row);
    }
    let b = m.prove(&[]);
    let names: Vec<&str> = b.kinds.iter().map(|k| &*k.name).collect();
    let spelled = |i| format!("wall{}", RecordId(i).spelled());
    assert_eq!(names, ["wall", spelled(1).as_str(), spelled(2).as_str()]);
}

#[test]
fn a_kinds_row_is_its_schemas() {
    let expects = vec![orbit_core::class::Expect {
        class: ObligationClass::S1,
        when: vec![],
    }];
    let schema = KindSchema {
        name: "railing".into(),
        class: "railing".into(),
        version: 1,
        flags: KindFlags {
            physical: true,
            may_be_empty: true,
            ..KindFlags::default()
        },
        params: vec![],
        outputs: Vec::<OutputSpec>::new(),
        anchors: vec![],
        roles: vec![RoleSpec {
            name: "rail".into(),
            primary: true,
        }],
        under: CapMode::Trim,
        auto_top: None,
        generates: vec![],
        expects: expects.clone(),
    };
    let row = kind_row(&schema);
    assert_eq!((&*row.name, &*row.class), ("railing", "railing"));
    assert!(row.physical && row.may_be_empty);
    assert_eq!((row.roles, row.expects), (vec!["rail".into()], expects));
}

/// Cells of one body, of two bodies, and of a body and a zone go to the obligation that owes them a separation.
#[test]
fn pairs_are_sorted_by_what_owes_them() {
    let unit = |id: u128, x: f64| cuboid(0.0, id, [x, 0.0, 0.0], [x + 1.0, 1.0, 1.0]);
    let mut first = body(1, unit(1, 0.0));
    first.cells.push(unit(1, 1.0));
    let mut m = model(
        vec![(1, info("a", None)), (2, info("b", None))],
        vec![first, body(2, unit(2, 2.0))],
    );
    let zone = orbit_core::kinds::Clearance {
        name: "front".into(),
        kind: ClearanceKind::Declared,
        cells: vec![unit(2, 3.0), unit(2, 3.5)],
        required: 0.0,
    };
    let shown = orbit_core::kinds::Presentation {
        clearances: vec![zone],
        ..Default::default()
    };
    m.presentations
        .insert(InstId(2), std::sync::Arc::new(shown));
    let found = Meetings::of(&Cells::new(&m));
    let (a0, a1) = (CellAddr::Body(0, 0), CellAddr::Body(0, 1));
    let (b0, z0) = (CellAddr::Body(1, 0), CellAddr::Zone(0, 0));
    assert_eq!(found.within, BTreeMap::from([(0, vec![(a0, a1)])]));
    assert_eq!(found.between, BTreeMap::from([((0, 1), vec![(a1, b0)])]));
    // The two cells of the zone overlap, and nothing is owed for that.
    assert_eq!(found.zones, BTreeMap::from([(0, vec![(b0, z0)])]));
}
