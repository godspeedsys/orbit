//! Kinds that exist only in tests: each shows the engine one behaviour.

use std::sync::{Arc, OnceLock};

use orbit_core::diag::{codes, Diag, Severity};
use orbit_core::eval::{Anchor, Cx, Eval, Filter};
use orbit_core::ids::{InstId, KindRef, Sym};
use orbit_core::kernel::{ConvexRegion, Region2, Solid};
use orbit_core::kinds::{
    BlockKind, CapMode, Catalog, ChildSpec, Claim, DefaultSpec, Envelope, KindFlags, KindSchema, OutputGroup,
    OutputSpec, ParamSpec, Part, Presentation, RoleSpec, VoidRole,
};
use orbit_core::lang::parse_expr;
use orbit_core::num::{Frame, Plane, Rect2, V2, V3};
use orbit_core::types::Type;
use orbit_core::value::{Path2, Value};

/// The built-in catalogue with the kinds of this file.
pub fn cat() -> &'static Arc<Catalog> {
    static CAT: OnceLock<Arc<Catalog>> = OnceLock::new();
    CAT.get_or_init(|| Arc::new(fresh()))
}

/// The same, for another file to add to.
pub fn fresh() -> Catalog {
        let mut cat = Arc::try_unwrap(Catalog::builtin(1)).ok().unwrap();
        let toys: Vec<Arc<dyn BlockKind>> = vec![
            Arc::new(Probe(probe())),
            Arc::new(Gauge(gauge())),
            Arc::new(Bomb(bomb())),
            Arc::new(Peek(peek())),
            Arc::new(Cutter(cutter())),
            Arc::new(Nest(nest())),
            Arc::new(Census(census())),
            Arc::new(Silent(schema("silent", vec![]))),
            Arc::new(Aside(schema("aside", vec![param("split", Type::Bool, DefaultSpec::Value(Value::Bool(false)))]))),
        ];
        for t in toys {
            cat.kinds.insert(t.schema().name.clone(), t);
        }
        cat
}

pub fn param(name: &str, ty: Type, default: DefaultSpec) -> ParamSpec {
    ParamSpec {
        name: name.into(),
        ty,
        default,
        hard: None,
        soft: None,
        choices: None,
        any: false,
        step: None,
        clause: None,
        handed: false,
        fact: false,
        since: 1,
        doc: "".into(),
    }
}

pub fn words(list: &[&str]) -> Type {
    Type::Enum(list.iter().map(|w| Sym::from(*w)).collect())
}

pub fn word(w: &str) -> DefaultSpec {
    DefaultSpec::Value(Value::Word(w.into()))
}

pub fn length(x: f64) -> DefaultSpec {
    DefaultSpec::Value(Value::Length(x))
}

pub fn schema(name: &str, params: Vec<ParamSpec>) -> KindSchema {
    KindSchema {
        name: name.into(),
        class: "object".into(),
        version: 1,
        flags: KindFlags { physical: true, ..KindFlags::default() },
        params,
        outputs: vec![],
        anchors: vec![],
        roles: vec![RoleSpec { name: "body".into(), primary: true }],
        under: CapMode::Trim,
        auto_top: None,
        generates: vec![],
        expects: vec![],
    }
}

pub fn output(name: &str, ty: Type, group: u8, stage: u8) -> OutputSpec {
    OutputSpec { name: name.into(), ty, group: OutputGroup(group), stage, doc: "".into() }
}

fn slab(size: V3, frame: &Frame) -> Solid {
    let pts = vec![V2::ZERO, V2::new(size.x, 0.0), V2::new(size.x, size.y), V2::new(0.0, size.y)];
    let path = Path2 { pts, closed: true, ..Path2::default() };
    Solid::prism_in(frame, &path, 0.0, size.z, None).unwrap()
}

fn one_part(cx: &mut Cx, size: V3) -> Eval<Envelope> {
    let me = cx.inst();
    let frame = cx.placed_of(me)?.frame;
    let material = cx.material("body")?;
    Ok(Envelope { parts: vec![Part { solid: slab(size, &frame), material, role: "body".into(), piece: 0 }] })
}

fn unit() -> Rect2 {
    Rect2 { min: V2::ZERO, max: V2::new(1.0, 1.0) }
}

/// The methods that most kinds here do not care about.
macro_rules! plain {
    ($($what:ident),*) => { $(plain!(@$what);)* };
    (@schema) => {
        fn schema(&self) -> &KindSchema { &self.0 }
    };
    (@outputs) => {
        fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> { Ok(vec![]) }
    };
    (@extent) => {
        fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> { Ok(unit()) }
    };
    (@vertical) => {
        fn vertical(&self, _: &mut Cx) -> Eval<(f64, Option<f64>)> { Ok((0.0, Some(1.0))) }
    };
    (@anchors) => {
        fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> { cx.standard_anchors() }
        fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
            match cx.standard_anchor(name)? {
                Some(a) => Ok(a),
                None => Err(cx.block(codes::E_ANCHOR, format!("no {name}"))),
            }
        }
    };
    (@envelope) => {
        fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> { one_part(cx, V3::new(1.0, 1.0, 1.0)) }
    };
}

// ---- probe: shows the values of its parameters ----

/// Every parameter that is set becomes a cell of its schedule row, as `Cx::param` gives it.
struct Probe(KindSchema);

fn probe() -> KindSchema {
    let auto = |name: &str, ty| param(name, ty, DefaultSpec::Auto);
    let mut s = schema(
        "probe",
        vec![
            auto("number", Type::Number),
            auto("int", Type::Int),
            auto("bool", Type::Bool),
            auto("note", Type::Text),
            auto("percent", Type::Percent),
            auto("length", Type::Length),
            auto("area", Type::Area),
            auto("elev", Type::Elev),
            auto("angle", Type::Angle),
            auto("slope", Type::Slope),
            auto("scale", Type::Scale),
            auto("dir", Type::Dir),
            auto("vec", Type::Vec),
            auto("point", Type::Point),
            auto("path", Type::Path),
            auto("outline", Type::Path),
            auto("plane", Type::Plane),
            auto("shape", Type::Shape),
            auto("pos", Type::Pos),
            auto("pick", Type::Selector),
            auto("made_of", Type::Material),
            auto("face", Type::Anchor(orbit_core::kinds::AnchorClass::Face)),
            auto("lengths", Type::List(Box::new(Type::Length))),
            auto("numbers", Type::List(Box::new(Type::Number))),
            ParamSpec {
                hard: Some((Value::Length(0.5), Value::Length(6.0))),
                soft: Some((Value::Length(0.6), Value::Length(2.0))),
                ..param("ranged", Type::Length, DefaultSpec::Auto)
            },
            ParamSpec {
                choices: Some(vec![Value::Length(0.1), Value::Length(0.2)]),
                ..param("chosen", Type::Length, DefaultSpec::Auto)
            },
            ParamSpec {
                choices: Some(vec![Value::Length(0.1), Value::Length(0.2)]),
                any: true,
                ..param("advised", Type::Length, DefaultSpec::Auto)
            },
            param(
                "by_module",
                Type::Length,
                DefaultSpec::Module { metric: Value::Length(0.9), imperial: Value::Length(0.9144) },
            ),
            param("derived", Type::Length, DefaultSpec::Expr("max(2 * self.by_module, 1m)".into())),
        ],
    );
    s.flags.may_be_empty = true;
    s
}

impl BlockKind for Probe {
    plain!(schema, outputs, extent, anchors);
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        let me = cx.inst();
        let base = match cx.param_of::<InstId>(me, "on")? {
            Some(_) => cx.standard_vertical(),
            None => Ok((0.0, Some(1.0))),
        };
        base.or(Ok((0.0, Some(1.0))))
    }
    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        Ok(Envelope::default())
    }
    fn present(&self, cx: &mut Cx) -> Eval<Presentation> {
        let mut row = vec![];
        let names = self.0.params.iter().map(|p| &*p.name).chain(["data"]);
        for name in names {
            if let Some(v) = cx.param_opt::<Value>(name)? {
                row.push((name.into(), v));
            }
        }
        if let Some(a) = cx.param_opt::<orbit_core::eval::AnchorRef>("face")? {
            let a = cx.anchor_of(a.owner, &a.name)?;
            let f = a.frame;
            let cells = [("origin", f.origin), ("right", f.x), ("up", f.y), ("out", f.z), ("extent", a.extent.with_z(0.0))];
            row.extend(cells.map(|(k, v)| (k.into(), Value::Vec(v, 3))));
        }
        Ok(Presentation { row, ..Presentation::default() })
    }
}

// ---- gauge: a value that comes from another block ----

/// `span` is its own `width`, or that of the block it is `like`, with `extra` added; `steps` is `span` in whole metres.
struct Gauge(KindSchema);

fn gauge() -> KindSchema {
    let mut s = schema(
        "gauge",
        vec![
            param("width", Type::Length, length(1.0)),
            param("like", Type::Block(None), DefaultSpec::Auto),
            param("extra", Type::Length, length(0.0)),
        ],
    );
    s.outputs = vec![
        output("span", Type::Length, 0, 1),
        output("steps", Type::Int, 1, 1),
        output("volume", Type::Number, 2, 5),
    ];
    s
}

impl BlockKind for Gauge {
    plain!(schema, vertical, anchors);
    fn outputs(&self, cx: &mut Cx, group: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        let me = cx.inst();
        match group.0 {
            0 => {
                let from = match cx.param::<Option<InstId>>("like")? {
                    Some(other) => match cx.value_of(other, "span")? {
                        Value::Length(x) => x,
                        v => panic!("{v:?}"),
                    },
                    None => cx.param::<f64>("width")?,
                };
                Ok(vec![("span".into(), Value::Length(from + cx.param::<f64>("extra")?))])
            }
            1 => match cx.value_of(me, "span")? {
                Value::Length(x) => Ok(vec![("steps".into(), Value::Int(x.floor() as i64))]),
                v => panic!("{v:?}"),
            },
            _ => {
                let v: f64 = cx.solid_of(me)?.iter().map(|p| p.solid.volume()).sum();
                Ok(vec![("volume".into(), Value::Number(v))])
            }
        }
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        let me = cx.inst();
        match cx.value_of(me, "span")? {
            Value::Length(x) => Ok(Rect2 { min: V2::ZERO, max: V2::new(x, 1.0) }),
            v => panic!("{v:?}"),
        }
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let size = cx.plan_extent_of(me)?.size();
        one_part(cx, V3::new(size.x, size.y, 1.0))
    }
}

// ---- bomb: panics where it is told to ----

struct Bomb(KindSchema);

const METHODS: &[&str] = &["never", "outputs", "extent", "vertical", "envelope", "present", "anchor", "targets"];

fn bomb() -> KindSchema {
    let mut s = schema("bomb", vec![param("when", words(METHODS), word("never"))]);
    s.outputs = vec![output("value", Type::Length, 0, 1)];
    s
}

impl Bomb {
    fn maybe(&self, cx: &mut Cx, here: &str) -> Eval<()> {
        if &*cx.param::<Sym>("when")? == here {
            // What was emitted before the panic goes with it.
            cx.block(codes::E_RANGE, "never seen".into());
            panic!("boom in {here}");
        }
        Ok(())
    }
}

impl BlockKind for Bomb {
    plain!(schema);
    fn outputs(&self, cx: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        self.maybe(cx, "outputs")?;
        Ok(vec![("value".into(), Value::Length(1.0))])
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        self.maybe(cx, "extent")?;
        Ok(unit())
    }
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        self.maybe(cx, "vertical")?;
        Ok((0.0, Some(1.0)))
    }
    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
        cx.standard_anchors()
    }
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        self.maybe(cx, "anchor")?;
        Ok(cx.standard_anchor(name)?.unwrap())
    }
    fn targets(&self, cx: &mut Cx) -> Eval<Vec<InstId>> {
        self.maybe(cx, "targets")?;
        Ok(vec![])
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        self.maybe(cx, "envelope")?;
        one_part(cx, V3::new(1.0, 1.0, 1.0))
    }
    fn present(&self, cx: &mut Cx) -> Eval<Presentation> {
        self.maybe(cx, "present")?;
        Ok(Presentation::default())
    }
}

// ---- peek: reads what its stage may not ----

/// `by` names the method that reads, `what` the thing of the block `of` that it reads.
struct Peek(KindSchema);

fn peek() -> KindSchema {
    let by = ["never", "extent", "vertical", "claims", "envelope", "present", "outputs", "targets"];
    let what = [
        "top", "solid", "volume", "extent", "placed", "param", "shell", "anchor", "footprint", "instances", "span",
    ];
    let mut s = schema(
        "peek",
        vec![
            param("of", Type::Block(None), DefaultSpec::Auto),
            param("by", words(&by), word("never")),
            param("what", words(&what), word("param")),
        ],
    );
    s.outputs = vec![output("seen", Type::Bool, 0, 1)];
    s
}

impl Peek {
    fn look(&self, cx: &mut Cx, here: &str) -> Eval<()> {
        if &*cx.param::<Sym>("by")? != here {
            return Ok(());
        }
        let of = cx.param::<Option<InstId>>("of")?.unwrap();
        match &*cx.param::<Sym>("what")? {
            "top" => cx.top_of(of).map(drop),
            "solid" => cx.solid_of(of).map(drop),
            "extent" => cx.plan_extent_of(of).map(drop),
            "placed" => cx.placed_of(of).map(drop),
            "shell" => cx.shell().map(drop),
            "anchor" => cx.anchor_of(of, "sw").map(drop),
            "footprint" => cx.footprint_of(of).map(drop),
            "instances" => cx.instances(&Filter::default()).map(drop),
            "param" => cx.param_of::<Value>(of, "hidden").map(drop),
            name => cx.value_of(of, name).map(drop),
        }
    }
}

impl BlockKind for Peek {
    plain!(schema, anchors);
    fn outputs(&self, cx: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        self.look(cx, "outputs")?;
        Ok(vec![("seen".into(), Value::Bool(true))])
    }
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        self.look(cx, "extent")?;
        Ok(unit())
    }
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        self.look(cx, "vertical")?;
        Ok((0.0, Some(1.0)))
    }
    fn targets(&self, cx: &mut Cx) -> Eval<Vec<InstId>> {
        self.look(cx, "targets")?;
        // One that looks from its claims has to be asked for them: it says that it cuts what it looks at.
        let claims = &*cx.param::<Sym>("by")? == "claims";
        Ok(cx.param::<Option<InstId>>("of")?.filter(|_| claims).into_iter().collect())
    }
    fn claims(&self, cx: &mut Cx) -> Eval<Vec<Claim>> {
        self.look(cx, "claims")?;
        Ok(vec![])
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        cx.plan_extent_of(me)?;
        self.look(cx, "envelope")?;
        one_part(cx, V3::new(1.0, 1.0, 1.0))
    }
    fn present(&self, cx: &mut Cx) -> Eval<Presentation> {
        self.look(cx, "present")?;
        let me = cx.inst();
        cx.value_of(me, "seen")?;
        Ok(Presentation::default())
    }
}

// ---- cutter: claims on another block ----

/// Takes from the block `into` everything between x = `from` and x = `to`, two world planes, as a void of the role `as`. With
/// `stray` it does what no kind may: `endless`, a region without an end; `secret`, a target that it does not name.
struct Cutter(KindSchema);

fn cutter() -> KindSchema {
    schema(
        "cutter",
        vec![
            param("into", Type::Block(None), DefaultSpec::Auto),
            param("from", Type::Length, length(0.25)),
            param("to", Type::Length, length(0.5)),
            param("as", words(&CUTS.map(|(w, _)| w)), word("well")),
            param("stray", words(&["no", "endless", "secret"]), word("no")),
        ],
    )
}

pub const CUTS: [(&str, VoidRole); 13] = [
    ("opening", VoidRole::Opening),
    ("niche", VoidRole::Niche),
    ("bay", VoidRole::Bay),
    ("support", VoidRole::Support),
    ("well", VoidRole::Well),
    ("passage", VoidRole::Passage),
    ("pocket", VoidRole::Pocket),
    ("cut_by", VoidRole::CutBy),
    ("seat", VoidRole::Seat),
    ("room", VoidRole::Room),
    ("yield", VoidRole::Yield),
    ("headspace", VoidRole::Headspace),
    ("fuse", VoidRole::Fuse),
];

impl BlockKind for Cutter {
    plain!(schema, outputs, extent, vertical, anchors, envelope);
    fn targets(&self, cx: &mut Cx) -> Eval<Vec<InstId>> {
        let into = cx.param::<Option<InstId>>("into")?;
        if &*cx.param::<Sym>("stray")? == "secret" {
            let boxes = cx.instances(&Filter { kind: Some(KindRef::Builtin("box".into())), ..Filter::default() })?;
            return Ok(boxes.iter().copied().filter(|b| Some(*b) != into).collect());
        }
        Ok(into.into_iter().collect())
    }
    fn claims(&self, cx: &mut Cx) -> Eval<Vec<Claim>> {
        let Some(target) = cx.param::<Option<InstId>>("into")? else { return Ok(vec![]) };
        let (a, b) = (cx.param::<f64>("from")?, cx.param::<f64>("to")?);
        let low = Plane::through(V3::new(a, 0.0, 0.0), -V3::X);
        let high = Plane::through(V3::new(b, 0.0, 0.0), V3::X);
        let mut planes = vec![low, high];
        if &*cx.param::<Sym>("stray")? != "endless" {
            let far = |n: V3| Plane { n, d: 1000.0 };
            planes.extend([far(V3::Y), far(-V3::Y), far(V3::Z), far(-V3::Z)]);
        }
        let region = vec![ConvexRegion { planes }];
        let word = cx.param::<Sym>("as")?;
        let role = CUTS.iter().find(|(w, _)| **w == *word).unwrap().1;
        Ok(vec![Claim { target, region, role, face: None }])
    }
}

// ---- nest: generates other blocks ----

/// Generates a `box` called `low` and, while `both`, one called `high` on top of it.
struct Nest(KindSchema);

fn nest() -> KindSchema {
    let mut s = schema(
        "nest",
        vec![
            param("both", Type::Bool, DefaultSpec::Value(Value::Bool(true))),
            param("rogue", Type::Bool, DefaultSpec::Value(Value::Bool(false))),
        ],
    );
    let kind = |k: &str| KindRef::Builtin(k.into());
    s.generates = vec![("low".into(), kind("box")), ("high".into(), kind("box"))];
    s.flags.may_be_empty = true;
    s
}

impl BlockKind for Nest {
    plain!(schema, outputs, extent, vertical, anchors);
    fn expand(&self, cx: &mut Cx) -> Eval<Vec<ChildSpec>> {
        let child = |key: &str, size: &str| ChildSpec {
            key: key.into(),
            kind: KindRef::Builtin("box".into()),
            fields: [(Sym::from("size"), parse_expr(size).0)].into(),
        };
        let mut all = vec![child("low", "(1m, 1m, 1m)")];
        if cx.param::<bool>("both")? {
            all.push(child("high", "(50cm, 50cm, 1m)"));
        }
        if cx.param::<bool>("rogue")? {
            all.push(child("stray", "(1m, 1m, 1m)"));
        }
        Ok(all)
    }
    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        Ok(Envelope::default())
    }
}

// ---- census: looks for other blocks ----

/// Its row holds how many gauges there are, how many physical blocks, and how many near it.
struct Census(KindSchema);

fn census() -> KindSchema {
    schema("census", vec![])
}

impl BlockKind for Census {
    plain!(schema, outputs, extent, vertical, anchors, envelope);
    fn present(&self, cx: &mut Cx) -> Eval<Presentation> {
        let me = cx.inst();
        let at = cx.placed_of(me)?.frame.origin;
        let near = orbit_core::num::Aabb::from_points([at, at + V3::new(2.0, 2.0, 2.0)]);
        let gauges = Filter { kind: Some(KindRef::Builtin("gauge".into())), ..Filter::default() };
        let physical = Filter { flag: Some("physical".into()), ..Filter::default() };
        let mut row = vec![];
        for (name, f) in [
            ("gauges", gauges),
            ("objects", Filter { class: Some("object".into()), ..Filter::default() }),
            ("physical", physical.clone()),
            ("near", Filter { near: Some(near), ..physical }),
        ] {
            row.push((name.into(), Value::Int(cx.instances(&f)?.len() as i64)));
        }
        Ok(Presentation { row, ..Presentation::default() })
    }
}

// ---- silent: blocked, and does not say why ----

struct Silent(KindSchema);

impl BlockKind for Silent {
    plain!(schema, outputs, extent, vertical, anchors);
    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        let d = Diag {
            code: codes::E_RANGE,
            severity: Severity::Error,
            subject: None,
            at: None,
            message: "kept to itself".into(),
            notes: vec![],
            fixes: vec![],
        };
        Err(orbit_core::eval::Blocked { cause: d.id() })
    }
}

// ---- aside: does not lie at its own origin ----

/// Covers x from 5 to 9 and y from 0 to 4 in its own frame; `split`, only the two outer quarters of that.
struct Aside(KindSchema);

impl BlockKind for Aside {
    plain!(schema, outputs, vertical, anchors);
    fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2 { min: V2::new(5.0, 0.0), max: V2::new(9.0, 4.0) })
    }
    fn footprint(&self, cx: &mut Cx) -> Eval<Arc<Region2>> {
        let me = cx.inst();
        let frame = cx.placed_of(me)?.frame;
        let split = cx.param::<bool>("split")?;
        let pieces: &[(f64, f64)] = if split { &[(5.0, 6.0), (8.0, 9.0)] } else { &[(5.0, 9.0)] };
        let mut all = Region2::default();
        for (a, b) in pieces {
            let pts = [(*a, 0.0), (*b, 0.0), (*b, 4.0), (*a, 4.0)].map(|(x, y)| frame.point(V3::new(x, y, 0.0)).xy());
            let path = Path2 { pts: pts.to_vec(), closed: true, ..Path2::default() };
            all = all.union(&Region2::from_path(&path).unwrap());
        }
        Ok(Arc::new(all))
    }
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope> {
        let me = cx.inst();
        let mut frame = cx.placed_of(me)?.frame;
        frame.origin = frame.point(V3::new(5.0, 0.0, 0.0));
        let material = cx.material("body")?;
        let solid = slab(V3::new(4.0, 4.0, 1.0), &frame);
        Ok(Envelope { parts: vec![Part { solid, material, role: "body".into(), piece: 0 }] })
    }
}
