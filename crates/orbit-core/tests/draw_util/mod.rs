//! What the drawing tests share: a two-room house of real kernel bodies, in any frame, with its materials, classes and
//! levels, and measures of a drawing that are computed here and not in the code under test.
//!
//! The house, in metres in its own frame:
//!
//! - `shell`, brick, one body: walls 0.3 thick round 8 x 5 outside, from 0 to 2.7. A door 0.9 wide and 2.1 high in the south
//!   wall from x = 1; a window 1.8 wide in the north wall from x = 2, sill 0.9, head 2.1.
//! - `partition`, brick, a body of its own butted to the shell: x from 5.0 to 5.1, with a door 0.8 wide and 2.1 high from
//!   y = 2.
//! - `floor`, concrete: 8 x 5, from -0.25 to 0.
//! - `stair`, timber, one solid stepped body in the east room: x from 6 to 6.9, four steps going north from y = 1, each 0.27
//!   deep and 0.18 high.
//! - `roof`, slate: a gable prism on the walls, its ridge along x at 4.2 over y = 2.5.
//! - `ground`, earth, site: from -1.5 to -0.1 over 30 x 27, less what the floor takes of it.
#![allow(dead_code, unused_imports)]

use std::collections::BTreeMap;
use std::sync::Arc;

use orbit_base::draw::{Drawing, Hatch, Pen, Prim2, Symbol2};
use orbit_base::units::{LengthFormat, SlopeFormat, UnitPolicy, UnitSystem};
use orbit_core::draw::section::hatch_named;
use orbit_core::draw::source::{
    DrawDocument, DrawInst, DrawLevel, DrawMaterial, DrawModel, DrawOpening, DrawRoof, DrawSpace,
    FloorOpening, SymbolSource,
};
use orbit_core::draw::symbol::{self, Door, Window};
use orbit_core::draw::view::{draw, ElevationSite, View, ViewDef, ViewKind};
use orbit_core::kernel::{check, settle, skin_with, Body, Cell, CellTag, Solid};
use orbit_core::kinds::stair::flight::StairLayout;
use orbit_core::kinds::ViewCx;
use orbit_core::num::{Frame, Plane, V2, V3};
use orbit_core::value::{Path2, ShapeExpr, Value};
use orbit_core::{InstId, KindRef, MaterialId, Sym};

pub const BRICK: MaterialId = MaterialId(11);
pub const CONCRETE: MaterialId = MaterialId(12);
pub const TIMBER: MaterialId = MaterialId(13);
pub const SLATE: MaterialId = MaterialId(14);
pub const EARTH: MaterialId = MaterialId(15);
pub const GLASS: MaterialId = MaterialId(16);

pub const SHELL: InstId = InstId(1);
pub const PARTITION: InstId = InstId(2);
pub const FLOOR: InstId = InstId(3);
pub const STAIR: InstId = InstId(4);
pub const ROOF: InstId = InstId(5);
pub const GROUND: InstId = InstId(6);
pub const LEVEL: InstId = InstId(90);
pub const LOFT: InstId = InstId(91);
pub const VIEW: InstId = InstId(99);

/// The bodies of a model and what the drawings need beside them.
#[derive(Clone)]
pub struct Fixture {
    pub frame: Frame,
    pub bodies: Vec<Body>,
    pub cell_materials: Vec<Vec<MaterialId>>,
    pub insts: BTreeMap<InstId, DrawInst>,
    pub levels: Vec<DrawLevel>,
    pub lots: Vec<(InstId, Vec<V2>)>,
    pub floor_openings: Vec<FloorOpening>,
    pub symbols: Symbols,
    pub openings: Vec<DrawOpening>,
    pub roofs: Vec<DrawRoof>,
    pub rows: Vec<(InstId, Vec<(Sym, Value)>)>,
    pub spaces: Vec<DrawSpace>,
    pub document: DrawDocument,
}

/// The symbols of a fixture's kinds, each with its plan frame.
#[derive(Clone, Debug, Default)]
pub struct Symbols(pub BTreeMap<InstId, (Frame, SymbolOf)>);

#[derive(Clone, Debug)]
pub enum SymbolOf {
    Door(Door),
    Window(Window),
    Skylight(f64, f64),
    /// with the elevations of the levels
    Stair(Arc<StairLayout>, BTreeMap<InstId, f64>),
    Drawn(Symbol2),
    /// "Project my solids", as a kind may say in one view and not in another.
    Nothing,
}

impl SymbolSource for Symbols {
    fn frame(&self, inst: InstId) -> Option<Frame> {
        self.0.get(&inst).map(|(f, _)| *f)
    }

    fn symbol(&self, inst: InstId, view: &ViewCx) -> Option<Symbol2> {
        match &self.0.get(&inst)?.1 {
            SymbolOf::Door(d) => Some(symbol::door(d, view)),
            SymbolOf::Window(w) => Some(symbol::window(w, view)),
            SymbolOf::Skylight(w, h) => Some(symbol::skylight(*w, *h, view)),
            SymbolOf::Stair(layout, levels) => {
                let floor = view.level.map(|l| levels[&l]);
                Some(symbol::stair(layout, floor, view))
            }
            SymbolOf::Drawn(s) => Some(s.clone()),
            SymbolOf::Nothing => None,
        }
    }
}

pub fn turned(degrees: f64) -> Frame {
    let (s, c) = degrees.to_radians().sin_cos();
    Frame {
        origin: if degrees == 0.0 {
            V3::ZERO
        } else {
            V3::new(3.7, -2.1, 0.0)
        },
        x: V3::new(c, s, 0.0),
        y: V3::new(-s, c, 0.0),
        z: V3::Z,
    }
}

pub fn block(frame: &Frame, lo: [f64; 3], hi: [f64; 3]) -> Solid {
    let size = V3::new(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
    let at = Frame {
        origin: V3::new(lo[0], lo[1], lo[2]),
        ..Frame::WORLD
    };
    let shape = ShapeExpr::Placed(at, Arc::new(ShapeExpr::Box { size }));
    Solid::from_shape(&shape, frame).expect("a box is a solid")
}

pub fn path(pts: &[(f64, f64)]) -> Path2 {
    Path2 {
        pts: pts.iter().map(|&(x, y)| V2::new(x, y)).collect(),
        closed: true,
        ..Path2::default()
    }
}

pub fn material(name: &str, hatch: &str, transparent: bool) -> DrawMaterial {
    DrawMaterial {
        name: name.into(),
        hatch: hatch_named(hatch).expect("a hatch of 8.1"),
        transparent,
    }
}

pub fn inst(kind: &str, class: &str) -> DrawInst {
    DrawInst {
        name: kind.into(),
        parent: None,
        kind: KindRef::Builtin(kind.into()),
        class: class.into(),
        storeys: vec![LEVEL],
        tags: Vec::new(),
        hidden: false,
        site: class == "site",
        plan_above: matches!(kind, "floor" | "roof"),
    }
}

impl Fixture {
    pub fn empty(frame: Frame) -> Fixture {
        Fixture {
            frame,
            bodies: Vec::new(),
            cell_materials: Vec::new(),
            insts: BTreeMap::new(),
            levels: vec![DrawLevel {
                inst: LEVEL,
                name: "ground".into(),
                elev: 0.0,
                cut: 1.2,
                storey: true,
            }],
            lots: Vec::new(),
            floor_openings: Vec::new(),
            symbols: Symbols::default(),
            openings: Vec::new(),
            roofs: Vec::new(),
            rows: Vec::new(),
            spaces: Vec::new(),
            document: DrawDocument::default(),
        }
    }

    /// Adds a body as the engine makes one: settled, tagged and skinned, each of its parts with its own material.
    pub fn add(&mut self, id: InstId, kind: &str, class: &str, parts: Vec<(Solid, MaterialId)>) {
        let mut cells: Vec<Cell> = Vec::new();
        let mut materials = Vec::new();
        for (part, (solid, material)) in parts.into_iter().enumerate() {
            let tag = CellTag {
                inst: id,
                part: part as u16,
                role: "body".into(),
                index: 0,
            };
            let settled = settle(solid.cells);
            assert!(settled.dropped.is_empty());
            for c in settled.cells {
                cells.push(c.stamped(&tag, 0));
                materials.push(material);
            }
        }
        self.push(id, cells, materials);
        self.insts.insert(id, inst(kind, class));
    }

    fn push(&mut self, id: InstId, cells: Vec<Cell>, materials: Vec<MaterialId>) {
        let by_part: BTreeMap<u16, MaterialId> = cells
            .iter()
            .map(|c| c.tag.part)
            .zip(materials.iter().copied())
            .collect();
        let skin = skin_with(&cells, |c| by_part[&c.tag.part]).expect("a skin");
        assert_eq!(check::k3(&skin), Ok(()));
        self.bodies.push(Body {
            id,
            members: vec![id],
            shell: cells.clone(),
            cells,
            dropped: Vec::new(),
            skin,
        });
        self.cell_materials.push(materials);
    }

    pub fn model(&self) -> DrawModel<'_> {
        let materials = [
            (BRICK, material("brick", "brick", false)),
            (CONCRETE, material("concrete", "concrete", false)),
            (TIMBER, material("timber", "timber", false)),
            (SLATE, material("slate", "none", false)),
            (EARTH, material("earth", "earth", false)),
            (GLASS, material("glass", "none", true)),
        ];
        DrawModel {
            bodies: &self.bodies,
            cell_materials: self.cell_materials.clone(),
            materials: materials.into_iter().collect(),
            insts: self.insts.clone(),
            levels: self.levels.clone(),
            lots: self.lots.clone(),
            floor_openings: self.floor_openings.clone(),
            symbols: Some(&self.symbols),
            openings: self.openings.clone(),
            roofs: self.roofs.clone(),
            rows: self.rows.clone(),
            spaces: self.spaces.clone(),
            document: self.document.clone(),
            ..DrawModel::default()
        }
    }

    /// The same solids with every cell cut in two by a plane through its middle (13.10).
    pub fn split(&self) -> Fixture {
        let mut out = Fixture {
            bodies: Vec::new(),
            cell_materials: Vec::new(),
            ..self.clone()
        };
        for (b, body) in self.bodies.iter().enumerate() {
            let (mut cells, mut materials) = (Vec::new(), Vec::new());
            for (c, cell) in body.cells.iter().enumerate() {
                let along = [self.frame.x, self.frame.y, self.frame.z][(b + c) % 3];
                let plane = Plane::through(cell.centroid(), along);
                let (below, above) = cell.split(&plane);
                for half in [below, above].into_iter().flatten() {
                    cells.push(half);
                    materials.push(self.cell_materials[b][c]);
                }
            }
            assert!(cells.len() > body.cells.len());
            out.push(body.id, cells, materials);
            out.bodies[b].shell = body.shell.clone();
        }
        out
    }

    /// Gives the body added last the solid it was before anything was cut from it.
    pub fn uncut(&mut self, shell: Solid) {
        let body = self.bodies.last_mut().expect("a body");
        let tag = body.cells[0].tag.clone();
        body.shell = shell
            .cells
            .into_iter()
            .map(|c| c.stamped(&tag, 0))
            .collect();
    }

    pub fn plan(&self, x: f64, y: f64) -> V2 {
        self.frame.point(V3::new(x, y, 0.0)).xy()
    }

    /// A direction of the frame in plan.
    pub fn toward(&self, x: f64, y: f64) -> V2 {
        self.frame.vector(V3::new(x, y, 0.0)).xy()
    }

    /// A plan of the level with its cut at a height.
    pub fn plan_at(&self, cut: f64) -> ViewDef {
        let kind = ViewKind::Plan {
            level: LEVEL,
            cut: Some(cut),
            depth: None,
        };
        ViewDef::new(VIEW, "plan_ground", kind)
    }

    /// A section along a line of the frame, looking in a direction of the frame.
    pub fn section(&self, from: (f64, f64), to: (f64, f64), facing: (f64, f64)) -> ViewDef {
        let kind = ViewKind::Section {
            from: self.plan(from.0, from.1),
            to: self.plan(to.0, to.1),
            facing: self.toward(facing.0, facing.1),
            depth: None,
            site: true,
        };
        ViewDef::new(VIEW, "section_a", kind)
    }

    pub fn elevation(&self, facing: (f64, f64), site: ElevationSite) -> ViewDef {
        let facing = self.toward(facing.0, facing.1);
        ViewDef::new(VIEW, "elevation", ViewKind::Elevation { facing, site })
    }

    pub fn resolve(&self, def: &ViewDef) -> View {
        View::resolve(&self.model(), def, &metric()).expect("the view resolves")
    }
}

/// The house of the head of this file.
pub fn house(frame: Frame) -> Fixture {
    let mut h = Fixture::empty(frame);
    let f = &h.frame.clone();

    let mut shell = path(&[(0.0, 0.0), (8.0, 0.0), (8.0, 5.0), (0.0, 5.0)]);
    let inside = [(0.3, 0.3), (0.3, 4.7), (7.7, 4.7), (7.7, 0.3)];
    shell.holes = vec![inside.iter().map(|&(x, y)| V2::new(x, y)).collect()];
    let gross = Solid::prism_in(f, &shell, 0.0, 2.7, None).expect("a shell");
    let (shell, _) = gross.subtract(&block(f, [1.0, -0.1, 0.0], [1.9, 0.4, 2.1]));
    let (shell, _) = shell.subtract(&block(f, [2.0, 4.6, 0.9], [3.8, 5.1, 2.1]));
    h.add(SHELL, "wall", "wall", vec![(shell, BRICK)]);
    h.uncut(gross);

    let gross = block(f, [5.0, 0.3, 0.0], [5.1, 4.7, 2.7]);
    let (partition, _) = gross.subtract(&block(f, [4.9, 2.0, 0.0], [5.2, 2.8, 2.1]));
    h.add(PARTITION, "wall", "wall", vec![(partition, BRICK)]);
    h.uncut(gross);

    let slab = block(f, [0.0, 0.0, -0.25], [8.0, 5.0, 0.0]);
    let ground = block(f, [-11.0, -11.0, -1.5], [19.0, 16.0, -0.1]);
    let (ground, _) = ground.subtract(&slab);
    h.add(FLOOR, "floor", "floor", vec![(slab, CONCRETE)]);

    let step = |i: usize| {
        let (y, z) = (1.0 + 0.27 * i as f64, 0.18 * (i + 1) as f64);
        block(f, [6.0, y, 0.0], [6.9, y + 0.27, z])
    };
    let steps = Solid {
        cells: (0..4).flat_map(|i| step(i).cells).collect(),
    };
    h.add(STAIR, "stair", "stair", vec![(steps, TIMBER)]);

    // The gable stands in the frame's y and z and runs along its x.
    let gable = Frame {
        origin: f.origin,
        x: f.y,
        y: f.z,
        z: f.x,
    };
    let roof = path(&[(0.0, 2.7), (5.0, 2.7), (2.5, 4.2)]);
    let roof = Solid::prism_in(&gable, &roof, 0.0, 8.0, None).expect("a roof");
    h.add(ROOF, "roof", "roof", vec![(roof, SLATE)]);

    h.add(GROUND, "terrain", "site", vec![(ground, EARTH)]);
    h
}

pub fn units(system: UnitSystem) -> UnitPolicy {
    UnitPolicy {
        primary: LengthFormat {
            system,
            metric_m: false,
            round_mm: 1.0,
            inch_den: 16,
            feet_zero: true,
        },
        secondary: None,
        slope: SlopeFormat::Ratio12,
    }
}

pub fn metric() -> UnitPolicy {
    units(UnitSystem::Metric)
}

pub fn ring_area(ring: &[V2]) -> f64 {
    let n = ring.len();
    (0..n)
        .map(|i| ring[i].cross(ring[(i + 1) % n]))
        .sum::<f64>()
        / 2.0
}

pub fn length(pts: &[V2], closed: bool) -> f64 {
    let n = pts.len();
    let steps = if closed { n } else { n - 1 };
    (0..steps)
        .map(|i| (pts[(i + 1) % n] - pts[i]).length())
        .sum()
}

/// An area or a length worked out by hand, against one measured on snapped vertices.
#[track_caller]
pub fn close(got: f64, expected: f64, what: &str) {
    assert!(
        (got - expected).abs() < 1e-4,
        "{what}: {got} and should be {expected}"
    );
}

pub fn lines_hatch(angle: f64, gap_mm: f64) -> Hatch {
    Hatch::Lines { angle, gap_mm }
}

/// Coordinates in millimetres with one decimal, and no minus before a zero.
fn mm(x: f64) -> String {
    let tenths = (x * 1e4).round() + 0.0;
    format!("{:.1}", tenths / 10.0)
}

fn at(p: V2) -> String {
    format!("({}, {})", mm(p.x), mm(p.y))
}

/// The IR of a drawing as text, one primitive to a line: what the golden files hold.
pub fn dump(d: &Drawing) -> String {
    let mut out = format!("{} {} at 1:{:.0}\n", d.kind, d.name, 1.0 / d.scale);
    let ring = |pts: &[V2]| pts.iter().map(|p| at(*p)).collect::<Vec<_>>().join(" ");
    let degrees = |a: f64| format!("{:.2}", a.to_degrees() + 0.0);
    for (id, lo, hi) in &d.symbols {
        out += &format!("symbol #{} {} {}\n", id.0, at(*lo), at(*hi));
    }
    for id in &d.omitted {
        out += &format!("omitted #{}\n", id.0);
    }
    for p in &d.prims {
        out += &match p {
            Prim2::Line { a, b, pen, src } => {
                format!("line {pen:?} #{} {} {}", src.0, at(*a), at(*b))
            }
            Prim2::Polyline {
                pts,
                closed,
                pen,
                src,
            } => {
                let what = if *closed { "ring" } else { "polyline" };
                format!("{what} {pen:?} #{} {}", src.0, ring(pts))
            }
            Prim2::Arc {
                c,
                r,
                from,
                to,
                pen,
                src,
            } => {
                let sweep = format!("{} to {}", degrees(*from), degrees(*to));
                format!("arc {pen:?} #{} {} r {} {sweep}", src.0, at(*c), mm(*r))
            }
            Prim2::Region {
                outer,
                holes,
                hatch,
                src,
                poche,
            } => {
                let holes: String = holes.iter().map(|h| format!(" less {}", ring(h))).collect();
                let of = poche.as_deref().unwrap_or("-");
                format!("region {of} {hatch:?} #{} {}{holes}", src.0, ring(outer))
            }
            Prim2::Text {
                at: p,
                parts,
                angle,
                src,
                ..
            } => format!("text #{} {} {} {parts:?}", src.0, at(*p), degrees(*angle)),
            other => panic!("{other:?}"),
        };
        out.push('\n');
    }
    out
}

pub fn drawing(f: &Fixture, def: &ViewDef) -> Drawing {
    draw(&f.model(), def, &metric()).expect("it is drawn")
}

/// The projected lines of a drawing: (pen, source, left end, right end).
pub type Seg = (Pen, InstId, V2, V2);

pub fn segs(d: &Drawing) -> Vec<Seg> {
    let line = |p: &Prim2| match p {
        Prim2::Line { a, b, pen, src } => Some((*pen, *src, *a, *b)),
        _ => None,
    };
    d.prims.iter().filter_map(line).collect()
}

/// Whether two sets of segments are the same, whichever end each begins at.
#[track_caller]
pub fn assert_segs(got: &[Seg], expected: &[Seg], what: &str) {
    let same = |s: &Seg, t: &Seg| {
        let near = |a: V2, b: V2| (a - b).length() < 1e-4;
        (s.0, s.1) == (t.0, t.1)
            && ((near(s.2, t.2) && near(s.3, t.3)) || (near(s.2, t.3) && near(s.3, t.2)))
    };
    for g in got {
        assert!(
            expected.iter().any(|e| same(g, e)),
            "{what}: {g:?} should not be there"
        );
    }
    for e in expected {
        assert!(
            got.iter().any(|g| same(g, e)),
            "{what}: no {e:?} in {got:#?}"
        );
    }
    assert_eq!(got.len(), expected.len(), "{what}");
}

/// Compares a drawing with its golden file, as text. After an intended change `ORBIT_BLESS=1 cargo test -p orbit-core`
/// rewrites the files; read them.
pub fn golden_text(name: &str, d: &Drawing) {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = dir.join("../../tests/golden/drawings");
    let path = dir.join(format!("{name}.txt"));
    let out = dump(d);
    if std::env::var_os("ORBIT_BLESS").is_some() {
        std::fs::write(&path, &out).expect("the golden directory can be written");
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(out, kept, "{name}.txt has changed");
}

/// A view that is the same however the model is turned under it: its frame is far from everything.
pub fn unbounded(def: ViewDef) -> ViewDef {
    let far = path(&[(-60.0, -60.0), (60.0, -60.0), (60.0, 60.0), (-60.0, 60.0)]);
    ViewDef {
        extent: Some(far),
        ..def
    }
}

// ---- The house as it is issued ----

pub const FRONT: InstId = InstId(7);
pub const NORTH_WINDOW: InstId = InstId(8);
pub const STUDY_DOOR: InstId = InstId(9);
pub const LIVING: InstId = InstId(20);
pub const STUDY: InstId = InstId(21);
pub const DOORS: InstId = InstId(100);

pub fn door_of(void: f64, depth: f64) -> Door {
    Door {
        style: symbol::DoorStyle::Single,
        width: void - 0.12,
        height: 2.04,
        frame_width: 0.06,
        leaf_thickness: 0.04,
        depth,
        hinge: symbol::Side::Left,
        swing: symbol::Swing::In,
    }
}

impl Fixture {
    /// A plan frame: an origin in the fixture's frame, and x and y as directions in it.
    pub fn face(&self, at: (f64, f64, f64), x: (f64, f64), y: (f64, f64)) -> Frame {
        Frame {
            origin: self.frame.point(V3::new(at.0, at.1, at.2)),
            x: self.frame.vector(V3::new(x.0, x.1, 0.0)),
            y: self.frame.vector(V3::new(y.0, y.1, 0.0)),
            z: V3::Z,
        }
    }

    pub fn opening(&mut self, inst: InstId, host: InstId, frame: Frame, width: f64, depth: f64) {
        self.openings.push(DrawOpening {
            inst,
            host,
            frame,
            width,
            depth,
        });
    }

    /// An instance with no body of its own.
    pub fn bodiless(&mut self, id: InstId, name: &str, kind: &str, class: &str) {
        let about = DrawInst {
            name: name.into(),
            ..inst(kind, class)
        };
        self.insts.insert(id, about);
    }

    pub fn call(&mut self, id: InstId, name: &str) {
        self.insts.get_mut(&id).expect("an instance").name = name.into();
    }

    pub fn row(&mut self, id: InstId, cells: &[(&str, Value)]) {
        let row = cells.iter().map(|(c, v)| ((*c).into(), v.clone()));
        self.rows.push((id, row.collect()));
    }
}

pub fn door_row(void: f64, host: InstId) -> Vec<(&'static str, Value)> {
    vec![
        ("width", Value::Length(void - 0.12)),
        ("height", Value::Length(2.04)),
        ("rough_width", Value::Length(void)),
        ("rough_height", Value::Length(2.1)),
        ("sill", Value::Length(0.0)),
        ("head", Value::Length(2.1)),
        ("style", Value::Word("single".into())),
        ("level", Value::Block(LEVEL)),
        ("host", Value::Block(host)),
    ]
}

pub fn window_row(width: f64, height: f64, sill: f64, host: InstId) -> Vec<(&'static str, Value)> {
    vec![
        ("width", Value::Length(width)),
        ("height", Value::Length(height)),
        ("rough_width", Value::Length(width)),
        ("rough_height", Value::Length(height)),
        ("sill", Value::Length(sill)),
        ("head", Value::Length(sill + height)),
        ("style", Value::Word("fixed".into())),
        ("level", Value::Block(LEVEL)),
        ("host", Value::Block(host)),
    ]
}

/// The house with its two doors and its window, its two rooms, the schedule rows of all of them, and what a title block
/// says: what a set of drawings is made of.
pub fn home(turn: f64) -> Fixture {
    let mut h = house(turned(turn));
    let at = h.frame;
    for (id, name) in [
        (SHELL, "shell"),
        (PARTITION, "partition"),
        (FLOOR, "slab"),
        (ROOF, "attic"),
    ] {
        h.call(id, name);
    }

    let leaf = block(&at, [1.06, 0.26, 0.0], [1.84, 0.3, 2.04]);
    h.add(FRONT, "door", "door", vec![(leaf, TIMBER)]);
    h.call(FRONT, "front");
    let south = h.face((1.0, 0.0, 0.0), (1.0, 0.0), (0.0, 1.0));
    h.symbols
        .0
        .insert(FRONT, (south, SymbolOf::Door(door_of(0.9, 0.3))));
    h.opening(FRONT, SHELL, south, 0.9, 0.3);

    let pane = block(&at, [2.0, 4.84, 0.9], [3.8, 4.86, 2.1]);
    h.add(NORTH_WINDOW, "window", "window", vec![(pane, GLASS)]);
    h.call(NORTH_WINDOW, "north_window");
    let north = h.face((3.8, 5.0, 0.9), (-1.0, 0.0), (0.0, -1.0));
    let window = Window {
        width: 1.8,
        frame_width: 0.06,
        depth: 0.3,
        glass: 0.15,
    };
    h.symbols
        .0
        .insert(NORTH_WINDOW, (north, SymbolOf::Window(window)));
    h.opening(NORTH_WINDOW, SHELL, north, 1.8, 0.3);

    // In the west face of the partition, seen from the living room: from its north jamb to the south.
    let leaf = block(&at, [5.06, 2.06, 0.0], [5.1, 2.74, 2.04]);
    h.add(STUDY_DOOR, "door", "door", vec![(leaf, TIMBER)]);
    h.call(STUDY_DOOR, "study_door");
    let west = h.face((5.0, 2.8, 0.0), (0.0, -1.0), (1.0, 0.0));
    h.symbols
        .0
        .insert(STUDY_DOOR, (west, SymbolOf::Door(door_of(0.8, 0.1))));
    h.opening(STUDY_DOOR, PARTITION, west, 0.8, 0.1);

    h.row(FRONT, &door_row(0.9, SHELL));
    h.row(NORTH_WINDOW, &window_row(1.8, 1.2, 0.9, SHELL));
    h.row(STUDY_DOOR, &door_row(0.8, PARTITION));
    // 4.7 by 4.4, and 2.6 by 4.4.
    for (id, name, x, width) in [(LIVING, "Living", 2.5, 4.7), (STUDY, "Study", 6.4, 2.6)] {
        h.bodiless(id, name, "space", "space");
        let area = width * 4.4;
        h.spaces.push(DrawSpace {
            inst: id,
            level: LEVEL,
            label: name.into(),
            at: h.plan(x, 3.6),
            area,
        });
        h.row(
            id,
            &[
                ("name", Value::Word(name.into())),
                ("level", Value::Block(LEVEL)),
                ("area", Value::Area(area)),
                ("perimeter", Value::Length(2.0 * (width + 4.4))),
            ],
        );
    }
    h.roofs.push(DrawRoof {
        inst: ROOF,
        plate: 2.7,
        ridge: Some(4.2),
    });
    h.document = DrawDocument {
        title: "Two-room house".into(),
        project: "Two-room house".into(),
        address: "1 Lattice Lane".into(),
        designer: "Orbit".into(),
        date: "2026-01-15".into(),
        ..DrawDocument::default()
    };
    h
}

pub fn imperial() -> UnitPolicy {
    units(UnitSystem::Imperial)
}

/// Ids of the default views and schedules, by name.
pub fn named(name: &str) -> InstId {
    InstId(name.bytes().fold(1000, |h, b| h * 31 + u128::from(b)))
}

// ---- Plans of plain walls ----

/// A hole in a wall, along x or y: its host, the box it takes out in plan, and from which side its frame looks.
pub struct Hole {
    pub inst: u128,
    pub host: u128,
    pub at: [f64; 4],
    /// from the face inward
    pub into: (f64, f64),
}

pub fn hole(inst: u128, host: u128, at: [f64; 4], into: (f64, f64)) -> Hole {
    Hole {
        inst,
        host,
        at,
        into,
    }
}

/// Walls 2.7 high, each `[x0, y0, x1, y1]` and a body of its own called `w<id>`, with doors 2.1 high called `o<id>`.
pub fn walls(frame: Frame, walls: &[(u128, [f64; 4])], holes: &[Hole]) -> Fixture {
    let mut h = Fixture::empty(frame);
    for (id, [x0, y0, x1, y1]) in walls {
        let gross = block(&frame, [*x0, *y0, 0.0], [*x1, *y1, 2.7]);
        let mut net = gross.clone();
        for o in holes.iter().filter(|o| o.host == *id) {
            let [a, b, c, d] = o.at;
            net = net.subtract(&block(&frame, [a, b, 0.0], [c, d, 2.1])).0;
        }
        h.add(InstId(*id), "wall", "wall", vec![(net, BRICK)]);
        h.call(InstId(*id), &format!("w{id}"));
        h.uncut(gross);
    }
    for o in holes {
        let (id, [x0, y0, x1, y1], (ix, iy)) = (InstId(o.inst), o.at, o.into);
        h.bodiless(id, &format!("o{}", o.inst), "door", "door");
        // x along the face, with y inward and z up: x = y cross z.
        let along = (iy, -ix);
        let corner = |from: f64, to: f64, s: f64| if s > 0.0 { from } else { to };
        let start = (
            corner(x0, x1, along.0 + ix),
            corner(y0, y1, along.1 + iy),
            0.0,
        );
        let (width, depth) = if ix == 0.0 {
            (x1 - x0, y1 - y0)
        } else {
            (y1 - y0, x1 - x0)
        };
        let face = h.face(start, along, o.into);
        h.opening(id, InstId(o.host), face, width, depth);
    }
    h
}

/// An L: 10 along the south, 8 along the west, legs 4 and 5 wide, walls 0.3 thick.
pub fn l_plan(frame: Frame) -> Fixture {
    walls(
        frame,
        &[
            (1, [0.0, 0.0, 10.0, 0.3]),
            (2, [9.7, 0.3, 10.0, 4.0]),
            (3, [5.0, 3.7, 9.7, 4.0]),
            (4, [4.7, 3.7, 5.0, 8.0]),
            (5, [0.0, 7.7, 4.7, 8.0]),
            (6, [0.0, 0.3, 0.3, 7.7]),
        ],
        &[
            hole(11, 1, [2.0, 0.0, 3.0, 0.3], (0.0, 1.0)),
            hole(12, 3, [6.0, 3.7, 7.5, 4.0], (0.0, -1.0)),
        ],
    )
}

/// A U open to the north: 12 by 9, the court from x = 4 to 8 and down to y = 3.
pub fn u_plan(frame: Frame) -> Fixture {
    walls(
        frame,
        &[
            (1, [0.0, 0.0, 12.0, 0.3]),
            (2, [11.7, 0.3, 12.0, 9.0]),
            (3, [8.0, 8.7, 11.7, 9.0]),
            (4, [8.0, 3.0, 8.3, 8.7]),
            (5, [4.0, 2.7, 8.0, 3.0]),
            (6, [3.7, 3.0, 4.0, 9.0]),
            (7, [0.0, 8.7, 3.7, 9.0]),
            (8, [0.0, 0.3, 0.3, 8.7]),
        ],
        // In the west side of the court, which no side of the building shows.
        &[hole(11, 6, [3.7, 5.0, 4.0, 6.0], (-1.0, 0.0))],
    )
}

/// Four walls round a core of nothing, each passing the next.
pub fn pinwheel(frame: Frame) -> Fixture {
    walls(
        frame,
        &[
            (1, [0.0, 2.0, 6.0, 2.3]),
            (2, [5.7, 2.3, 6.0, 8.0]),
            (3, [2.0, 5.7, 5.7, 6.0]),
            (4, [2.0, 0.0, 2.3, 2.0]),
        ],
        &[],
    )
}

/// Compares a sheet with its golden file, written by the SVG writer; see `golden_text`.
pub fn golden_sheet(name: &str, svg: &str) {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = dir
        .join("../../tests/golden/drawings")
        .join(format!("{name}.svg"));
    if std::env::var_os("ORBIT_BLESS").is_some() {
        std::fs::write(&path, svg).expect("the golden directory can be written");
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let lines = svg.lines().zip(kept.lines()).enumerate();
    for (i, (got, was)) in lines {
        assert_eq!(got, was, "{name}.svg has changed in line {}", i + 1);
    }
    assert_eq!(svg.len(), kept.len(), "{name}.svg has changed at its end");
}

/// The words of a text or a cell, as the writer gets them: formatted, and nothing else.
pub fn words(parts: &[orbit_base::draw::TextPart]) -> String {
    let word = |p: &orbit_base::draw::TextPart| match p {
        orbit_base::draw::TextPart::Lit(s) => s.clone(),
        other => panic!("only formatted text may reach the writer: {other:?}"),
    };
    parts.iter().map(word).collect()
}
