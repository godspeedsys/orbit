//! The worked example of the guide in `src/kinds/mod.rs`, from the schema to the tests: a `deck`, which is a slab that others
//! stand on, hang in and are cut to, and a `hatch`, which is put in a deck and cuts a hole and a ledge in it.
//!
//! In the crate, everything above the line "How to test a kind" stands in the kind's own file, with `crate::` for
//! `orbit_core::`. The two lines of [`register`] are then in the `register` function that the file has already.

use std::any::Any;
use std::sync::Arc;

use orbit_core::diag::codes;
use orbit_core::draw::{Pen, Prim2};
use orbit_core::eval::{written, Anchor, Cx, Eval, Placement};
use orbit_core::ids::{InstId, KindRef, Sym};
use orbit_core::kernel::{ConvexRegion, Region2, Solid};
use orbit_core::kinds::base::{extent_anchors, no_anchor, param, schema};
use orbit_core::kinds::{
    AnchorClass, AnchorName, AnchorSpec, BlockKind, Catalog, Claim, Covers, Envelope, KindFlags, KindSchema, OutputGroup,
    OutputSpec, Part, Presentation, RoleSpec, Symbol2, ViewCx, VoidRole,
};
use orbit_core::num::{Frame, Plane, Rect2, V2, V3};
use orbit_core::types::Type;
use orbit_core::value::{Path2, Value};

pub fn register(cat: &mut Catalog) {
    cat.kinds.insert("deck".into(), Arc::new(Deck { schema: deck() }));
    cat.kinds.insert("hatch".into(), Arc::new(Hatch { schema: hatch() }));
}

// ---- deck: a slab of boards ----

/// `deck d on first { outline: rect(4m, 3m) }`: its top is at the level, its boards run along its own x.
struct Deck {
    schema: KindSchema,
}

fn deck() -> KindSchema {
    let mut s = schema(
        "deck",
        // The class decides what it is to other blocks: an `opening` may be `in` a floor, for one.
        "floor",
        vec![
            param("outline", Type::Path, "the closed outline, in its own frame").required(),
            param("thickness", Type::Length, "from the top to the underside")
                .or_module(0.2, 0.2032)
                .within(Value::Length(0.02), Value::Length(2.0)),
            param("board", Type::Length, "the width of a board")
                .or(Value::Length(0.5))
                .within(Value::Length(0.05), Value::Length(2.0)),
        ],
    );
    // Blocks with an automatic top stop under it, and one that rises through it cuts it (4.5).
    s.flags = KindFlags { physical: true, covers: Covers::All, ..KindFlags::default() };
    // Every name that `anchor` answers to, for the checker and for completion: the sides by the labels of the outline too.
    s.anchors = extent_anchors();
    s.anchors.push(AnchorSpec { name: AnchorName::PerEdge, class: AnchorClass::Face, doc: "a side, by its label".into() });
    s.roles = vec![RoleSpec { name: "slab".into(), primary: true }];
    let output = |name: &str, ty, group, stage, doc: &str| OutputSpec {
        name: name.into(),
        ty,
        group: OutputGroup(group),
        stage,
        doc: doc.into(),
    };
    s.outputs = vec![
        output("area", Type::Area, 0, 1, "of its top"),
        output("boards", Type::Int, 0, 1, "how many boards it is made of"),
    ];
    s
}

/// What `layout` gives: any type of the kind's own. It is public, for others that read it.
pub struct DeckLayout {
    /// where a board ends and the next begins, along the deck's own y
    pub joints: Vec<f64>,
}

impl Deck {
    /// The outline in the deck's own frame, counter-clockwise. A mistake is reported here, at the field, and once: the
    /// method that calls this is blocked, and so is whatever reads that.
    fn outline(&self, cx: &mut Cx) -> Eval<Arc<Path2>> {
        match cx.own_outline("outline")?.filter(|p| p.closed) {
            Some(p) => Ok(p),
            None => Err(cx.fail_at("outline", codes::E_PATH, "the `outline` of a `deck` is a closed path".into())),
        }
    }

    fn joints(&self, cx: &mut Cx) -> Eval<Vec<f64>> {
        let me = cx.inst();
        let r = cx.plan_extent_of(me)?;
        let board = cx.param::<f64>("board")?;
        // The last board may be a narrow one. A count is bounded by the ranges in the schema, never by hope.
        let count = (r.size().y / board).ceil().max(1.0) as usize;
        Ok((1..count).map(|i| r.min.y + i as f64 * board).collect())
    }
}

impl BlockKind for Deck {
    fn schema(&self) -> &KindSchema {
        &self.schema
    }

    /// Both are in one group, so one read computes them together. They are read as `d.area` and `d.boards`.
    fn outputs(&self, cx: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        let path = self.outline(cx)?;
        let area = match Region2::from_path(&path) {
            Ok(r) => r.area(),
            Err(e) => return Err(cx.fail_at("outline", codes::E_PATH, format!("this deck has no plan: {e}"))),
        };
        let boards = self.joints(cx)?.len() + 1;
        Ok(vec![("area".into(), Value::Area(area)), ("boards".into(), Value::Int(boards as i64))])
    }

    /// It reads no height, so a deck can be placed before anyone knows how thick it is.
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2::from_points(self.outline(cx)?.pts.iter().copied()))
    }

    // `place` is the default: `on`, `at`, `facing`, `rotated`, `against`.

    /// The top is where it stands, and the slab hangs below that. The default would build upward from there.
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        let top = cx.standing()?;
        Ok((top - cx.param::<f64>("thickness")?, Some(top)))
    }

    fn layout(&self, cx: &mut Cx) -> Eval<Arc<dyn Any + Send + Sync>> {
        Ok(Arc::new(DeckLayout { joints: self.joints(cx)? }))
    }

    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
        cx.standard_anchors()
    }

    /// The standard ones come from the extent and from `edges`, whose default knows the `outline`.
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        match cx.standard_anchor(name)? {
            Some(a) => Ok(a),
            None => Err(no_anchor(cx, &self.schema, name)),
        }
    }

    /// The default is the rectangle of the extent, which is too much for an outline that is none.
    fn footprint(&self, cx: &mut Cx) -> Eval<Arc<Region2>> {
        let me = cx.inst();
        let frame = cx.plan_frame_of(me)?;
        let mut path = (*self.outline(cx)?).clone();
        let on = |v: &mut V2| *v = frame.point(v.with_z(0.0)).xy();
        path.pts.iter_mut().chain(path.holes.iter_mut().flatten()).for_each(on);
        match Region2::from_path(&path) {
            Ok(r) => Ok(Arc::new(r)),
            Err(e) => Err(cx.fail_at("outline", codes::E_PATH, format!("this deck has no plan: {e}"))),
        }
    }

    /// The underside is level: its lowest and its highest point are at the base. The default gives (base, top).
    fn soffit(&self, cx: &mut Cx, over: &Region2) -> Eval<Option<(f64, f64)>> {
        Ok(cx.standard_soffit(over)?.map(|(base, _)| (base, base)))
    }

    /// The gross slab. The holes that others make in it are not its business.
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let own = cx.placed_of(me)?.frame;
        let thickness = cx.top_of(me)? - cx.base_of(me)?;
        let path = self.outline(cx)?;
        let solid = Solid::prism_in(&own, &path, 0.0, thickness, None)
            .map_err(|e| cx.fail_at("outline", codes::E_PATH, format!("this deck cannot be built: {e}")))?;
        let material = cx.material("slab")?;
        Ok(Envelope { parts: vec![Part { solid, material, role: "slab".into(), piece: 0 }] })
    }

    // `cover` is the default: the region under the slab. So is `claims`: a deck makes no holes.

    /// The schedule row; and a warning, with a fix that an editor can apply.
    fn present(&self, cx: &mut Cx) -> Eval<Presentation> {
        let me = cx.inst();
        let across = cx.plan_extent_of(me)?.size();
        let (least, has) = (across.x.min(across.y) / 40.0, cx.param::<f64>("thickness")?);
        if has < least {
            let message = format!("a deck of this size is at least {} thick, and this one is {}", written(least), written(has));
            cx.remark(Some("thickness"), codes::W_RANGE_UNUSUAL, message);
            cx.offer(format!("make it {} thick", written(least)), "thickness", Some(&written(least)));
        }
        let row = vec![("area".into(), cx.value_of(me, "area")?), ("boards".into(), cx.value_of(me, "boards")?)];
        Ok(Presentation { row, ..Presentation::default() })
    }

    /// In a detailed plan its joints are drawn over it; in any other it is drawn as its solid projects.
    fn symbol(&self, cx: &mut Cx, view: &ViewCx) -> Eval<Option<Symbol2>> {
        if &*view.detail != "fine" {
            return Ok(None);
        }
        let me = cx.inst();
        let r = cx.plan_extent_of(me)?;
        let layout = cx.layout_of::<DeckLayout>(me)?;
        let joint = |y: &f64| Prim2::Line { a: V2::new(r.min.x, *y), b: V2::new(r.max.x, *y), pen: Pen::Fine, src: me };
        Ok(Some(Symbol2 { prims: layout.joints.iter().map(joint).collect() }))
    }
}

// ---- hatch: a lid in a floor ----

/// `hatch h in d at (2m, 1m)`: a hole through its host, and round the top of it a ledge that the lid lies in.
struct Hatch {
    schema: KindSchema,
}

fn hatch() -> KindSchema {
    let size = |name, value, doc| {
        param(name, Type::Length, doc).or(Value::Length(value)).within(Value::Length(0.1), Value::Length(5.0))
    };
    let thin = |name, value, doc| {
        param(name, Type::Length, doc).or(Value::Length(value)).within(Value::Length(0.01), Value::Length(0.2))
    };
    let mut s = schema(
        "hatch",
        // Its blocks are `in` a face: `in` and `at` come with the class, and the margins of the hole.
        "opening",
        vec![
            // The class has these two without a default. A parameter of the kind takes the place of one of the class.
            size("width", 0.8, "the width of the hole"),
            size("height", 0.6, "how far the hole goes up the face: in a floor, to its back"),
            thin("lid", 0.04, "the thickness of the lid"),
            thin("ledge", 0.05, "how far the lid reaches over the edge of the hole"),
        ],
    );
    s.flags = KindFlags { physical: true, ..KindFlags::default() };
    s.anchors = extent_anchors();
    s.roles = vec![RoleSpec { name: "leaf".into(), primary: true }];
    s
}

impl Hatch {
    /// What the lid takes up in the frame of the hatch: x along the face, y into the host, z up the face.
    fn lid(&self, cx: &mut Cx) -> Eval<(V3, V3)> {
        let (w, h) = (cx.param::<f64>("width")?, cx.own_height()?);
        let (lid, ledge) = (cx.param::<f64>("lid")?, cx.param::<f64>("ledge")?);
        Ok((V3::new(-ledge, 0.0, -ledge), V3::new(w + ledge, lid, h + ledge)))
    }

    /// The block that it is in: `place` found it out already.
    fn host(&self, cx: &mut Cx) -> Eval<Option<InstId>> {
        let me = cx.inst();
        Ok(match &cx.placed_of(me)?.how {
            Placement::Hosted { face, .. } => Some(face.owner),
            _ => None,
        })
    }
}

/// A box of a frame as the six planes that bound it, each with its normal outward.
fn between(frame: &Frame, low: V3, high: V3) -> ConvexRegion {
    let face = |at: V3, out: V3| Plane::through(frame.point(at), frame.vector(out));
    let at = |p, axes: [V3; 3], way: f64| axes.map(|n| face(p, n * way));
    let axes = [V3::X, V3::Y, V3::Z];
    ConvexRegion { planes: at(low, axes, -1.0).into_iter().chain(at(high, axes, 1.0)).collect() }
}

impl BlockKind for Hatch {
    fn schema(&self) -> &KindSchema {
        &self.schema
    }

    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(Vec::new())
    }

    /// The width of this is the width of the hole that `standard_claims` cuts, and what `left(1m)` measures to.
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2 { min: V2::ZERO, max: V2::new(cx.param::<f64>("width")?, cx.param::<f64>("lid")?) })
    }

    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
        cx.standard_anchors()
    }

    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        match cx.standard_anchor(name)? {
            Some(a) => Ok(a),
            None => Err(no_anchor(cx, &self.schema, name)),
        }
    }

    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let own = cx.placed_of(me)?.frame;
        let (low, high) = self.lid(cx)?;
        let pts = vec![low.xy(), V2::new(high.x, low.y), high.xy(), V2::new(low.x, high.y)];
        let path = Path2 { pts, closed: true, ..Path2::default() };
        let solid = Solid::prism_in(&own, &path, low.z, high.z, None)
            .map_err(|e| cx.block(codes::E_PATH, format!("this lid cannot be built: {e}")))?;
        let material = cx.material("leaf")?;
        Ok(Envelope { parts: vec![Part { solid, material, role: "leaf".into(), piece: 0 }] })
    }

    /// The hole is the standard claim of a block that is `in` a face. The ledge is one more on the same block. The two may
    /// overlap: what the first took is not there for the second.
    fn claims(&self, cx: &mut Cx) -> Eval<Vec<Claim>> {
        let mut all = cx.standard_claims()?;
        if let Some(target) = self.host(cx)? {
            let me = cx.inst();
            let own = cx.placed_of(me)?.frame;
            let (low, high) = self.lid(cx)?;
            all.push(Claim { target, region: vec![between(&own, low, high)], role: VoidRole::Niche, face: None });
        }
        Ok(all)
    }

    /// How many joints of the deck its hole goes over: read from the layout of the host, when that is a deck.
    fn present(&self, cx: &mut Cx) -> Eval<Presentation> {
        let mut row = vec![("width".into(), cx.param::<Value>("width")?)];
        if let Some(host) = self.host(cx)? {
            // A layout is of the type that its kind made. To ask for another is an internal error, so the kind comes first.
            if cx.kind_of(host)? == KindRef::Builtin("deck".into()) {
                let me = cx.inst();
                let layout = cx.layout_of::<DeckLayout>(host)?;
                let (deck, own) = (cx.placed_of(host)?.frame, cx.placed_of(me)?.frame);
                let y = |z: f64| deck.local_point(own.point(V3::new(0.0, 0.0, z))).y;
                let ends = (y(0.0), y(cx.own_height()?));
                let (low, high) = (ends.0.min(ends.1), ends.0.max(ends.1));
                let over = layout.joints.iter().filter(|j| low < **j && **j < high).count();
                row.push(("joints".into(), Value::Int(over as i64)));
            }
        }
        Ok(Presentation { row, ..Presentation::default() })
    }
}

// ---- How to test a kind -----------------------------------------------------------------------------------------------------

use orbit_core::diag::Severity;
use orbit_core::doc::Document;
use orbit_core::eval::{Engine, Model};
use orbit_core::lang::bare_with;

/// The catalogue of the program with the kinds of this file. A kind that is registered in the crate is in it already.
fn catalog() -> Arc<Catalog> {
    let mut cat = Arc::try_unwrap(Catalog::builtin(1)).ok().unwrap();
    register(&mut cat);
    Arc::new(cat)
}

/// Evaluates a source. The `document` block says which catalogue and which module it was written for; without it every
/// source draws a warning.
fn read(text: &str) -> (Document, Arc<Model>) {
    let cat = catalog();
    let doc = bare_with("test.oil", &format!("document {{ catalog: 1, module: metric }}\n{text}"), &cat).doc;
    let model = Model::evaluate(&doc, &cat);
    (doc, model)
}

/// The same for a source that should have no mistake. The notes are the engine saying what it did.
fn good(text: &str) -> Arc<Model> {
    let (_, m) = read(text);
    let wrong: Vec<_> = m.diags.iter().filter(|d| d.severity != Severity::Note).collect();
    assert!(wrong.is_empty(), "{text}\n{wrong:#?}");
    m
}

fn volume(m: &Model, path: &str) -> f64 {
    m.body(m.find(path).unwrap()).unwrap().cells.iter().map(|c| c.volume()).sum()
}

const DECK: &str = "level first at 3m\ndeck d on first { outline: rect(4m, 3m) }\n";

/// The schemas are in order: one namespace for all that `d.name` can mean, stages that exist, a class that exists.
#[test]
fn the_schemas_have_no_mistake() {
    assert_eq!(catalog().mistakes(), Vec::<String>::new());
}

/// Volumes and places are worked out by hand from the source, never copied from what the program said.
#[test]
fn a_deck_hangs_from_its_level() {
    let m = good(DECK);
    // 4 m by 3 m by 20 cm. The kernel rounds to a lattice of about a micrometre.
    assert!((volume(&m, "d") - 2.4).abs() < 1e-5);
    let d = m.find("d").unwrap();
    let z: Vec<f64> = m.body(d).unwrap().cells.iter().flat_map(|c| &c.verts).map(|v| v.to_v3().z).collect();
    let (low, high) = (z.iter().fold(f64::INFINITY, |a, b| a.min(*b)), z.iter().fold(0.0_f64, |a, b| a.max(*b)));
    assert!((low - 2.8).abs() < 1e-5 && (high - 3.0).abs() < 1e-5);
    // Boards of 50 cm over 3 m.
    let row = &m.presentations[&d].row;
    assert_eq!(row[1], ("boards".into(), Value::Int(6)));
}

/// Nothing in the kind says how: the engine places, tops out and cuts by the schema.
#[test]
fn what_a_deck_is_to_other_blocks() {
    // A post without a height stops under it, a flue with one passes through it, and a box stands on it.
    let m = good(&format!(
        "{DECK}level ground at 0\nextrude post on ground at (1m, 1m) {{ profile: rect(20cm, 20cm) }}\n\
         extrude flue on ground at (3m, 1m) {{ profile: rect(50cm, 40cm), height: 5m }}\n\
         box crate on d at (2m, 2m) {{ size: (1m, 50cm, 50cm) }}\n"
    ));
    assert!((volume(&m, "post") - 0.04 * 2.8).abs() < 1e-5);
    assert!((volume(&m, "d") - (2.4 - 0.2 * 0.2)).abs() < 1e-5);
    let crated = m.body(m.find("crate").unwrap()).unwrap();
    assert!(crated.cells.iter().flat_map(|c| &c.verts).all(|v| v.to_v3().z > 2.99999));
}

/// The hole is 80 cm by 60 cm through 20 cm; the ledge is 5 cm round it and 4 cm deep, and the lid fills it.
#[test]
fn a_hatch_cuts_a_hole_and_a_ledge() {
    let m = good(&format!("{DECK}hatch h in d at (2m, 1m)\n"));
    let (hole, lid) = (0.8 * 0.6, 0.9 * 0.7);
    assert!((volume(&m, "d") - (2.4 - hole * 0.2 - (lid - hole) * 0.04)).abs() < 1e-5);
    assert!((volume(&m, "h") - lid * 0.04).abs() < 1e-5);
    let roles: Vec<VoidRole> = m.claims.iter().map(|c| c.claim.role).collect();
    assert_eq!(roles, [VoidRole::Opening, VoidRole::Niche]);
    // `at` is the middle: the hole goes from 70 cm to 1.3 m of the deck, over the joint at 1 m.
    let row = &m.presentations[&m.find("h").unwrap()].row;
    assert_eq!(row[1], ("joints".into(), Value::Int(1)));
    // Another block reads its size as the author wrote it.
    let m = good(&format!("{DECK}hatch h in d at (2m, 1m)\nbox b on first at (9m, 0m) {{ size: (h.width, h.height, d.boards * 10cm) }}\n"));
    assert!((volume(&m, "b") - 0.8 * 0.6 * 0.6).abs() < 1e-5);
}

/// The deck may be turned and reflected; nothing in either kind knows.
#[test]
fn a_hatch_in_a_deck_that_is_turned_or_reflected() {
    for how in ["rotated: 30deg", "mirror: x", "mirror: y"] {
        let m = good(&format!(
            "level first at 3m\ngroup g at (7m, 5m) {{\n  {how}\n  deck d on first at (0m, 0m) {{ outline: rect(4m, 3m) }}\n  hatch h in d at (2m, 1m)\n}}\n"
        ));
        assert!((volume(&m, "g.d") - (2.4 - 0.48 * 0.2 - 0.15 * 0.04)).abs() < 1e-4, "{how}: {}", volume(&m, "g.d"));
        assert_eq!(m.presentations[&m.find("g.h").unwrap()].row[1].1, Value::Int(1), "{how}");
    }
}

/// A mistake stands at the field that is wrong, stops the block and leaves the others.
#[test]
fn mistakes() {
    let (_, m) = read(&format!("{DECK}deck e on first at (9m, 0m) {{ outline: polyline((0m, 0m), (1m, 0m), (1m, 1m)) }}\n"));
    let errors: Vec<_> = m.diags.iter().filter(|d| d.severity == Severity::Error).collect();
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0].code, codes::E_PATH);
    assert_eq!(errors[0].at.as_ref().unwrap().field.as_deref(), Some("outline"));
    assert!(m.body(m.find("e").unwrap()).is_none());
    assert!((volume(&m, "d") - 2.4).abs() < 1e-5);
}

/// The fix of a warning is a change like any other: applied, it takes the warning away.
#[test]
fn a_fix_mends_what_it_is_offered_for() {
    let (mut doc, m) = read("level first at 3m\ndeck d on first { outline: rect(8m, 6m), thickness: 10cm }\n");
    let told: Vec<_> = m.diags.iter().filter(|d| d.severity == Severity::Warning).collect();
    assert_eq!(told.len(), 1, "{:#?}", m.diags);
    assert_eq!(told[0].message, "a deck of this size is at least 0.15m thick, and this one is 0.1m");
    let change = orbit_core::doc::Change {
        id: orbit_core::ids::ChangeId(1),
        replica: orbit_core::ids::ReplicaId(1),
        prev: orbit_core::ids::ChangeId(0),
        base_seq: doc.seq,
        base_hash: [0; 32],
        format: orbit_core::doc::OP_FORMAT,
        apply_rev: orbit_core::doc::APPLY_REV,
        label: told[0].fixes[0].title.clone(),
        ops: told[0].fixes[0].ops.clone(),
    };
    doc.apply(&change);
    let m = Model::evaluate(&doc, &catalog());
    assert!(m.diags.iter().all(|d| d.severity == Severity::Note), "{:#?}", m.diags);
    assert!((volume(&m, "d") - 48.0 * 0.15).abs() < 1e-4);
}

/// What a method reads decides what an edit costs. `reads_of` tells everything below a query, by the names of 3.2.
#[test]
fn what_a_deck_reads() {
    let cat = catalog();
    let text = format!("document {{ catalog: 1, module: metric }}\n{DECK}hatch h in d at (2m, 1m)\n");
    let mut engine = Engine::new(cat.clone());
    engine.reset(&bare_with("test.oil", &text, &cat).doc);
    engine.model();
    let plan = engine.reads_of("PlanExtent(d)").unwrap();
    assert!(plan.contains("Param(d.outline)"), "{plan:?}");
    // The extent of the plan never reads a height, and a hatch changes nothing of its deck before the solid.
    assert!(!plan.contains("Param(d.thickness)") && !plan.contains("Vertical(d)"));
    let shell = engine.reads_of("Shell(d)").unwrap();
    assert!(!shell.contains("Claims(h)") && !shell.iter().any(|q| q.starts_with("Field(h.")), "{shell:?}");
    assert!(engine.reads_of("Solid(d)").unwrap().contains("Claims(h)"));
}
