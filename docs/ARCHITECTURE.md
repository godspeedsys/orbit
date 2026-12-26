# Orbit Architecture

Status: the architecture reference for the Orbit rewrite, revision 4. It replaces `ARCHITECTURE_REVIEW.md`, `ORB-FORMAT-SPEC.md`, `ORBIT-INTENT-LANGUAGE.md` and `docs/scripting-migration-plan.md` as the description of what is to be built. It is written to be implemented from without any other document. Revision 2 incorporated the first review round (decisions 27 to 48), revision 3 the second (decisions 49 to 72). Revision 4 incorporates the third: what changed and why is in 16.2 (decisions 73 to 98 and the rows marked "rev 4") and 16.5.

Conventions used throughout: Z is up, the right-handed model frame has X to plan east and Y to plan north, all stored quantities are SI (metres, radians), `f64` in the core and `f32` only in the GPU scene. "Must" marks a requirement an implementation is tested against. Numbers in worked examples were computed by hand or by script; the examples themselves become CI fixtures as soon as the foundation can run them (15.2), and until then a number in an example is a claim to be checked, not a guarantee.

Contents: 1 Goals and vocabulary. 2 Data model. 3 Parametric semantics. 4 Composition. 5 Geometry kernel. 6 Roofs. 7 Stairs. 8 Catalogue. 9 Language. 10 Document, persistence, sync. 11 Scene, renderer, CLI. 12 Proofs. 13 Drawings. 14 Quality. 15 Workspace and build plan. 16 Decision log.

---

## 1. Goals, non-goals, vocabulary

### 1.1 Goals, in priority order

1. **Ease of use.** A house is described the way one is described aloud: a wall on a level along a rectangle, a roof on that wall, a door in its south face, a chimney against the east wall. Blocks snap by meaning. Defaults are good. A number the model already knows is never typed twice, and a block placed on another block follows it.
2. **Flexibility.** Anything expressible with planar faces can be built, including by composing generic solids and by defining new block kinds in the language.
3. **Roofs and stairs are right.** They are specified here as algorithms with test cases, and they are built first.
4. **Robust by construction.** Every solid is a set of convex cells, closed and consistently oriented. Two blocks never share volume, so z-fighting cannot occur. No input causes a panic. All invariants are testable without a GPU.
5. **Proven, not inspected.** Every evaluated model carries obligations. Each is discharged by a certificate that a small independent checker verifies, or it is refuted with a counterexample.
6. **Working drawings and persistence are derived, not maintained.** Plans, sections, elevations, schedules and sheets are computed from the model. The `.orb` file stores source and a change log, never geometry.
7. **Small enough to finish.** One solid representation, one boolean primitive, one statement form, one operation log, and an explicit list of what waits for a later pass (1.2). Where a review showed that something was too complicated to finish, it was cut or deferred, not hedged.

### 1.2 Non-goals

Never in this design: NURBS, true curves and B-rep (curves are faceted); structural analysis (support means connected to ground); MEP; terrain grading; import of arbitrary meshes; layered wall build-ups, framing and energy data; a straight-skeleton roof solver; winder stairs, bell-cast eaves, jerkinheads, chimney crickets.

Deferred to a later pass, with the design left open for them:

- *Editing.* Mouse-driven editing (the document is ready: stable ids, edit operations, undo, picking by block, parameter handles); a consumer for the handles that built-in kinds publish (2.7); per-instance overrides of generated blocks.
- *Sync and storage.* A live Convex deployment (the protocol, the local side and the tests are in scope); upload and download of binary assets (the value type, the table and the transport methods are reserved, 10.6); libraries of definitions shared between documents (`use`); catalogue versions beyond 1 (carrying several versions in one program, parameter aliases, `orbit orb upgrade`); op formats beyond 1 and their negotiation; log compaction, snapshots, tombstone collection and change groups; persisted derived data (models are re-evaluated on open).
- *Language.* `when` and `was` on the parameters of a `define`; the same block name in two arms of an `if`; a kind-valued parameter (a `param` that says which definition a body instantiates; an `if` chain does it today); `handle` sections in definitions (built-in kinds publish their handles, 2.7); statements nested in the body of a block other than a group or a definition; generated typed builders for the Rust API.
- *Kinds.* `revolve` and `sweep` solids; `tilt` and `roll` on groups and defined instances, and standing one on a sloped face (single generic solids have all three); fascia boards and boxed soffits; wall dormers, dormers other than gable, Dutch gables; joined roof parts whose plate is not that of the host eave they cross (6.4); `mono` stairs, cut stringers and landing-pinned stairs; built-in sliding and double doors, window mullions and transoms, arched heads (a `define` with a class covers the first two, 9.4); hosted voids that span two facets of a faceted wall; footings and a foundation plan; a plan-datum kind with drawn grid axes.
- *Tooling.* `orbit explain`, `orbit mv`, `orbit marks assign`, `orbit orb fork` (a copy with a new document id), `trash` and `restore`; exact section caps, ghosting and shadows in headless renders; a diagnostics overlay in the window; DXF output; PDF/A.

### 1.3 Vocabulary

- **Block.** The one primitive. A block is a record with a kind, an optional name and parameters. Walls, levels, roofs, materials, dimensions and sheets are all blocks.
- **Kind.** The type of a block: its parameter schema, anchors and geometry rule. Kinds are built in (Rust) or user-defined in the language with `define`. Every kind has a **class** (`wall`, `door`, `window`, `fixture`, …). The class is a table entry (`ClassSpec`, 2.3) that fixes the contract parameters, hosting margins, schedule, mark, plan convention and expected obligations of every kind that has it.
- **Parameter.** A named, typed input of a block, bound to an expression. A **relation** (`on`, `in`, `against`, `at`, `along`, `from … to`, `through`, `under`, `joins`, `within`, `facing`, `rotated`, `of`) is a parameter written as a clause.
- **Output.** A named, typed value a block computes (`stair.run`, `wall.length`, `roof.ridge`). Parameters and outputs together are the block's **values**.
- **Level.** A named elevation: the top of the structural floor of a storey, or a bare datum.
- **Own frame, context frame.** Every placed block has its own frame: +x to its right (across), +y forward (front to back is depth), +z up. The context frame is the frame in which the block's position is read: the frame of what it stands on or is hosted in. The block's own shape (an outline, a profile) is read in its own frame (4.2).
- **Host.** The block or face another block is placed `in`. Hosting positions the guest in the host's face frame and makes a real hole in the host.
- **Anchor.** A named point, edge or face on a block that other blocks attach to.
- **Instance.** One evaluated occurrence of a block. A block inside a `for` loop or a `define` body yields several instances.
- **Cell, solid, body.** A cell is a convex polytope. A solid is a set of interior-disjoint cells. A body is the solid of one unfused block, of a fuse group, or of a whole roof assembly (6.5).
- **Envelope, shell.** The envelope is a block's gross shape from its own parameters. The shell is the envelope after it has been capped by what it stands under. The solid is the shell after other blocks' holes are removed.
- **Claim.** A request by one block to remove a bounded region from another (a `Void`).
- **Document.** The canonical model: a tree of records. Text is a projection of it.
- **Scene.** The render-ready output of evaluation: triangles, edge lines and item metadata in `f32`.
- **Obligation, certificate.** A property the model must have, and the machine-checkable evidence that it has it.

### 1.4 The pipeline

```
.oil text ──parse/import──▶ Document ──evaluate──▶ Model ──┬─▶ Scene ──▶ wgpu window / PNG
     ▲                        │  ▲                         ├─▶ Proof bundle ──▶ independent checker ──▶ report
     └────────print───────────┘  │ ops                     └─▶ Drawings ──▶ SVG / PDF
                        .orb (SQLite) ◀──▶ Transport (memory now, Convex later)
```

---

## 2. Data model

The definitions below are the foundation types (15.2). Every name used in them is defined in this document. Two crates hold them: an item whose first line ends with the comment `// base`, and every item of a block headed `orbit-base`, belongs to `orbit-base`; the rest belong to `orbit-core`. The CI harness sorts the items by that mark and compiles the two crates in order, once imports and derives (`Clone`, `Default`, `serde`) are added and the signatures in `impl` blocks are given bodies, so a base item that names a core type fails the build (15.2).

### 2.1 Base types and the numeric lattice (`orbit-base`)

```rust
// orbit-base
pub const RES: f64         = 1.0 / 1_048_576.0;  // 2^-20 m, about 0.954 micrometres: the vertex lattice
pub const T_ON: f64        = 3.0 * RES;          // kernel classification: a vertex is "on" a plane within this; the weld radius
pub const T_VTX: f64       = 16.0 * RES;         // after welding, every vertex is within this of each plane it lies on
pub const T_IN: f64        = 32.0 * RES;         // in-plane tolerance: on a segment, inside a polygon, covers, display ties
pub const TOL: f64         = 64.0 * RES;         // 61 micrometres: contact and proof tolerance
pub const T_SEP: f64       = 256.0 * RES;        // 0.244 mm: smallest overlap reported as a collision
pub const MIN_FEATURE: f64 = 1024.0 * RES;       // 0.98 mm: no feature of a solid is narrower than this
pub const T_SNAP: f64      = 0.010;              // 10 mm: plan ends this close to a wall-like member meet it (4.6)
pub const A_MIN: f64       = 0.25e-4;            // 0.25 cm²: the smallest contact that counts (12.3)
pub const FP_BOUND: f64    = 1.0e-9;             // bound on f64 error of one plane evaluation
pub const WORLD_MAX: f64   = 8192.0;             // |coordinate| limit in metres

pub struct V2 { pub x: f64, pub y: f64 }
pub struct V3 { pub x: f64, pub y: f64, pub z: f64 }
pub struct P3i(pub [i64; 3]);                    // lattice point; metres = k * RES, |k| <= 2^33
pub struct Frame { pub origin: V3, pub x: V3, pub y: V3, pub z: V3 }  // orthonormal; right-handed except under a mirror (4.2)
pub struct Rect2 { pub min: V2, pub max: V2 }
pub struct Aabb { pub min: V3, pub max: V3 }
pub struct Plane { pub n: V3, pub d: f64 }       // unit normal; the plane is n·x = d; n points out of a cell

pub type Sym = std::sync::Arc<str>;
pub struct RecordId(pub u128);   // random 128 bits (UUIDv7 layout); never reused. RecordId(0) is the nil id
pub struct InstId(pub u128);     // hash of the instantiation path (2.6)
pub struct DocId(pub u128);
pub struct ChangeId(pub u128);   // ChangeId(0) is the nil id: "never written" (10.2)
pub struct ReplicaId(pub u128);
pub struct MaterialId(pub u128); // the InstId of a `material` block; a built-in material is the hash of its name
pub trait IdSource { fn next(&mut self) -> u128; }   // random in the store; deterministic in bare mode and tests

/// Where a diagnostic points: a record, optionally one field, optionally a token range inside that field (2.8).
pub struct Loc { pub record: RecordId, pub field: Option<Sym>, pub tokens: Option<(u32, u32)> }
```

Vectors are in-house (about 150 lines); the core does not depend on a linear algebra crate. Trigonometry goes through `libm` so results are bit-identical across platforms. `orbit-base` also holds the unit types (13.9), the checker's half of the class table and the rule registry (2.3, 7.2), the drawing IR (13.1) and the proof bundle types with the enums they use (12.1), because the checker needs them without the core. It holds no value, type or parameter types: those are the core's.

**The tolerance budget** is one chain of inequalities, tested at its limits in the kernel suite (5.2 explains each term):

```
on-plane error (T_ON = 3 RES)  +  weld movement (√3 · 2·T_ON = 10.4 RES)  =  13.4 RES   <=   T_VTX (16 RES)
2 · T_VTX (32 RES)   <=   T_IN (32 RES)   =   TOL / 2
TOL (64 RES)   <   T_SEP / 2 (128 RES)        and        T_SEP (256 RES)   <   MIN_FEATURE / 2 (512 RES)
```

### 2.2 Values, units and types

```rust
pub enum Type {
    Number, Int, Bool, Text, Color, Percent, Ratio,
    Length, Area, Elev, Height, Angle, Slope, Scale, Dir,
    Vec, Point, Path, Plane, Shape, Pos, Asset,
    Enum(Vec<Sym>), Label, Level, Block(Option<KindRef>), Anchor(AnchorClass), Material, Selector,
    List(Box<Type>), Tuple(Vec<Type>), Record(Vec<(Sym, Type)>), Range,
    Or(Box<Type>, Vec<Sym>),       // a type or one of the listed words: `Path | auto`, `Length | through`
}

pub enum Value {
    Number(f64), Int(i64), Bool(bool), Color([u8; 4]),
    Text(Arc<[TextPart]>),  // literal pieces and unformatted quantities (13.1); a length in a text is formatted when a drawing is made
    Percent(f64),           // 55% is 0.55
    Ratio(f64, f64),        // 10:12 or 1:50; becomes a Slope or a Scale where one is expected
    Length(f64),            // metres
    Area(f64),
    Elev(f64),              // metres above the project datum
    Angle(f64),             // radians
    Slope(f64),             // rise over run; 10:12 is 0.8333
    Scale(f64),             // paper over real, 1:50 is 0.02
    Vec(V3, u8),            // a frame-free offset with 2 or 3 components
    Point(V3),              // a position in the world frame
    Path(Arc<Path2>), Plane(Plane),
    Shape(Arc<ShapeExpr>),  // a construction tree, not cells (5.2)
    Pos(Arc<FacePos>),      // a position on a face (4.3)
    Asset(Sym),             // a content hash, "sha256:…" (10.6); never the bytes
    Word(Sym),              // an enum variant, an edge label, a compass word, `auto`, `none`
    Block(InstId), Anchor(AnchorRef), Material(MaterialId), Selector(Arc<Selector>),
    List(Arc<[Value]>), Tuple(Arc<[Value]>), Record(Arc<BTreeMap<Sym, Value>>), Range(i64, i64),
}

pub struct Path2 {
    pub pts: Vec<V2>, pub closed: bool,
    pub fixed: Vec<bool>,             // fixed[i]: pts[i] is a world position already (it came from an anchor, a face position or
                                      // `world(…)`). Otherwise it is as written, and is read in the frame of the field that holds it (4.2)
    pub labels: Vec<Option<Sym>>,     // labels[i] names the edge that starts at pts[i]
    pub holes: Vec<Vec<V2>>,          // inner contours of a closed path, clockwise
    pub ends: [Option<AnchorRef>; 2], // the faces the first and the last point of an open path lie on, when they were given
                                      // on a face: exact butt joints (4.3), and an attached path such as a wing (4.6)
}
pub enum ShapeExpr {
    Box { size: V3 }, Cylinder { r: f64, h: f64, facets: u32 }, Prism { path: Arc<Path2>, h: f64 },
    Placed(Frame, Arc<ShapeExpr>),    // at:, facing:, tilt:, roll: on any constructor
    Union(Vec<Arc<ShapeExpr>>), Inter(Vec<Arc<ShapeExpr>>),
    Diff(Arc<ShapeExpr>, Arc<ShapeExpr>), Cut(Arc<ShapeExpr>, Plane),
}
pub enum FacePos {                    // u along the face; an optional v up the face
    Center, At(f64), Left(f64), Right(f64), Start(f64), End(f64), From(V3, f64), Spread(u32, u32),
    Bay(u32),                         // the i-th bay of a glazing run (4.4)
    Offset(Arc<FacePos>, f64),        // `center + 1.2m`
    Uv(Arc<FacePos>, f64, bool),      // v as a length, or as a share of the face height when the flag is set
}
pub enum Selector {                   // which instances a view, schedule or CLI filter means (8.5)
    All, Kind(KindRef), Class(Sym), Tag(Sym), Storey(InstId), Block(InstId),
    Not(Arc<Selector>), And(Arc<Selector>, Arc<Selector>), Or(Arc<Selector>, Arc<Selector>),
}
pub struct LenLit { pub num: i64, pub den: i64, pub spelling: Spelling }   // base. Exact metres as a rational
pub enum Spelling { M, Cm, Mm, Ft, In, FtIn, Marks }                       // base. Kept so text round-trips
```

Rules:

- **Lengths have no default unit.** `3.5m`, `3500mm`, `350cm`, `12ft 6in`, `6 1/2in`, `12'6"`, `12'-6 1/2"` are all lengths; a bare `3.5` where a length is expected is error `E-UNIT-MISSING`. Zero is exempt: a bare `0` is a `Length` wherever a `Length` or a `Height` is expected (so `sill: 0` is zero above the datum), and an `Elev` only where an `Elev` alone is expected (`level ground at 0`). Literals are exact rationals (1 in is exactly 0.0254 m) and are converted to `f64` once.
- **Arithmetic is dimension-checked.** `Int` promotes to `Number`. `Length * Number` is a `Length`, `Length * Length` an `Area`, `Length / Length` a `Number`, `Area / Length` a `Length`, `sqrt(Area)` a `Length`; any other result whose length exponent is not 0, 1 or 2 is `E-TYPE`. `Percent * T` is a `T` for any numeric or dimensioned `T` (`55% * width`), and `Slope * Length` is a `Length` (pitch times run). Comparison requires equal dimensions. `Length` and `Elev` values compare on the lattice: two are equal when they differ by less than half of `RES`, so `3 * 4in == 1ft` and `0.1m + 0.2m == 0.3m` are true; ordered comparisons use the same half-step, so `a < b` is false for two lengths that are equal. **Integer conversions are tie-safe too**: `floor(x)` is `floor(x + e)`, `ceil(x)` is `ceil(x − e)` and `round(x)` rounds half up after adding `e`, with `e = 1e-9 · max(1, |x|)`; `floor(x, step)`, `ceil(x, step)`, `round(x, step)` and `mod` apply the same allowance to `x / step`. A quotient that is a whole number in exact arithmetic therefore counts as that whole number however the two lengths were typed: `floor(60cm / 20cm)` is 3, `floor(14ft / 2ft)` is 7, `ceil(8ft / 16in)` is 6, `ceil(8.4m / 1.2m)` is 7 and `ceil(2.7m / 180mm)` is 15, although the `f64` quotients are 2.9999999999999996, 6.999999999999999, 6.000000000000001 and so on. These six are unit tests.
- **`Elev` and `Length` are different types.** A level's name is an `Elev`. `Elev + Length` and `Elev - Length` are `Elev`; `Elev - Elev` is a `Length`; `Elev + Elev` is an error.
- **Every vertical parameter is a `Height`**: it accepts an `Elev`, which is absolute, or a `Length`, measured up from the block's **datum**. For a free-standing block the datum is its own base. For a hosted block it is the base line of the host face (4.4). `sill: 90cm` and `sill: loft + 90cm` are both valid and mean different things. Every kind with a vertical extent accepts either `height` (a `Length`) or `top` (a `Height`), never both (`E-PARAM-BOTH`); openings also accept `head` in place of `height`. The resolved value of a `Height` parameter, as read by other blocks, is always the `Elev`. A level's `at` takes a `Height` measured from the project datum, so `level loft at 2.7m` and `level mezz at ground + 1.4m` are both valid.
- **Offsets, points and anchors.** A tuple of two or three lengths is a `Vec`: an offset with no frame. A `Point` is a world position. A point anchor such as `tray1.sw` is an `Anchor` that knows its owner and converts to a `Point` wherever one is expected. Three rules say in which frame an offset is read:
  1. A `Vec` consumed by a point-typed parameter, and each as-written vertex of a path, is read in the frame that parameter is read in (4.2), once: the **context frame** for `at`, `from`, `to` and `along`; the block's **own frame** for the fields that give its own shape (`outline`, `holes`, `profile`, `shape`).
  2. `anchor + Vec` and `anchor - Vec` are `Point`s, the offset read along the **own axes of the block that owns the anchor**. So `tray1.sw + (5.2m, 6m)` is measured in `tray1`'s frame whoever writes it, and still means the same spot when `tray1` is turned. `B.at(x, y)` and `B.at(x, y, z)` are the same thing measured from `B`'s origin.
  3. `Point + Vec`, where the left side is a plain point, reads the offset along the axes of the context frame of the block whose field the expression is in (the enclosing group, or the world for a `let` outside any block). `p.x`, `p.y` and `p.z` are a point's coordinates in that same frame.

  `world(x, y)` and `world(x, y, z)` make a `Point` from world coordinates. `Point - Point` is a `Vec`, expressed in that same context frame, so the offset between two anchors can be reused. A `Point` read from another block therefore never changes meaning, and a `Vec` never silently crosses a frame.
- **Tuples** that are not all lengths stay `Tuple`s and are checked against the parameter's type: `(5.5m, 55%)` is a face position, `(25cm, 50cm)` a size. A size tuple always reads (across, depth, up): the block's own x, y, z (4.2).
- **Ratios.** `10:12` and `1:50` are `Ratio` values (decimals are allowed: `7.5:12`). A ratio becomes a `Slope` where a slope is expected and a `Scale` where a scale is expected; an angle (`35deg`) is also accepted for a slope, and `angle(slope)` converts the other way. A ratio used in arithmetic is `E-TYPE-AMBIGUOUS`, and `9/12` where a slope is expected is `E-TYPE` with the fix `9:12`.
- **Words.** Where the expected type is an enum, a `Label`, a `Dir` or an `Or` type, a bare identifier that is one of the admissible words is that word (3.1 rule 3). A `Dir` is one of the eight compass words (`east`, `northeast`, `north`, `northwest`, `west`, `southwest`, `south`, `southeast`), `toward(point)`, or an angle counter-clockwise from the +x of the frame it is read in. The clause `facing` takes the first two only (4.2).
- **Text** is a sequence of parts: literal strings, and quantities that are still numbers. A string literal is one literal part; `text(x)` of a `Length`, `Area`, `Elev` or `Slope` is one quantity part, unformatted; `+` concatenates. Formatting happens once, when a drawing is made for a unit policy (13.1), so a schedule cell or a label written as `"casement " + text(width)` prints millimetres on the metric sheet and feet and inches on the imperial one. Where a plain string is needed (a tag, a mark, a selector argument, either side of `==`) the text must be all literal: `E-TEXT-UNITS` otherwise. The message of a `require` is formatted with the document's own unit policy.

### 2.3 Parameters, classes and schemas

```rust
pub struct ParamSpec {
    pub name: Sym, pub ty: Type, pub default: DefaultSpec,
    pub hard: Option<(Value, Value)>,    // outside: error E-RANGE, the block is blocked
    pub soft: Option<(Value, Value)>,    // outside: warning W-RANGE-UNUSUAL
    pub choices: Option<Vec<Value>>,     // a value list; `any` set admits other values with a warning
    pub any: bool, pub step: Option<Value>,
    pub clause: Option<RelWord>,         // may be written as a clause
    pub handed: bool,                    // an enum reported swapped for a mirrored instance (4.2)
    pub fact: bool,                      // an enum the checker's expectations depend on; copied to InstFacts (12.1)
    pub since: u16, pub doc: Sym,
}
pub enum DefaultSpec {
    Required,
    Value(Value),
    Module { metric: Value, imperial: Value },   // chosen by `document.module` (4.8)
    Expr(Sym),            // OIL source, evaluated hygienically: built-ins, `self`, `host`, `parent` only
    Auto,                 // the kind or the engine computes it; the resolved value is readable under the same name
}
pub enum RelWord { On, In, Against, At, Along, From, To, Through, Under, Joins, Within, Facing, Rotated, Of }
pub struct OutputSpec { pub name: Sym, pub ty: Type, pub group: OutputGroup, pub stage: u8, pub doc: Sym }   // stage 1, 2 or 5 (3.2)
pub struct OutputGroup(pub u8);          // outputs in one group are computed together (3.2)
pub enum AnchorClass { Point, Edge, Face }
pub enum AnchorName { Fixed(Sym), PerEdge, PerEdgeInside, Indexed(Sym) }   // `top_face`; `south`; `south.inside`; `tread[i]`
pub struct AnchorSpec { pub name: AnchorName, pub class: AnchorClass, pub doc: Sym }
pub struct RoleSpec { pub name: Sym, pub primary: bool }   // a cell role; `material:` sets primary roles only (4.8)

pub enum CapMode { Trim, Resolve }       // what an automatic or declared `under` does to a block (4.5)
pub enum PlanRole { None, Encloses, Bounds }   // Encloses: closes floors, rooms and roof outlines (wall, glazing, a mass that says so). Bounds: rooms only (4.7)
pub enum Covers { No, All, Children }          // All: a floor or roof. Children: a dormer, whose cover caps only the walls it generates (6.7)
pub struct KindFlags {
    pub physical: bool, pub site: bool, pub annotation: bool,
    pub may_be_empty: bool,              // an instance may rightly produce no cells (a railing beside a wall)
    pub plan: PlanRole,
    pub covers: Covers,                  // blocks with `top: auto` stop under a cover (4.5)
    pub gross: bool,                     // made of thin members (glazing, railing): its passage through another block is the
                                         // prism of each run, and its cells carry the run's index as `part` (4.5, 12.3)
    pub plan_above: bool,                // drawn dashed on plans cut below it (13.5)
}
pub struct KindSchema {
    pub name: Sym, pub class: Sym, pub version: u16, pub flags: KindFlags,
    pub params: Vec<ParamSpec>,          // the kind's own; the class's contract parameters are merged in when registered
    pub outputs: Vec<OutputSpec>, pub anchors: Vec<AnchorSpec>,
    pub roles: Vec<RoleSpec>,            // the keys of `materials` and of rule measurements
    pub under: CapMode,                  // what a cover does to this kind (4.5); an instance may differ (`cap_mode`)
    pub auto_top: Option<Sym>,           // the parameter that defaults to `auto` and is resolved under a cover, if any
    pub generates: Vec<(Sym, KindRef)>,  // (child key, kind) of everything `expand` may emit
    pub expects: Vec<Expect>,            // obligations beyond the class's (12.3)
}

/// A class is one row of a table (8.6). The checker reads this half from orbit-base.
pub struct ClassSpec {                   // base
    pub name: Sym,
    pub hosts_in: Vec<Sym>,              // host classes whose faces a kind of this class is placed `in`; empty: free-standing
    pub roles: Vec<Sym>,                 // roles a kind of the class must provide (a door: `frame`, `leaf`)
    pub margins: [LenLit; 4],            // host required beyond the void's left, right, bottom, top edge on a slab host (12.3 H1)
    pub fill: LenLit,                    // the widest gap allowed between a guest and a side of its void (12.3)
    pub mark: Option<Sym>,               // schedule mark prefix: D, W, S, G
    pub schedule: Option<(Sym, Vec<Sym>)>,   // default schedule name and columns (13.8)
    pub symbol: Sym,                     // plan convention of 13.5: door | window | skylight | stair | run | rail | none
    pub expects: Vec<Expect>,
}
pub struct Expect { pub class: ObligationClass, pub when: Vec<(Sym, Sym)> }   // base. Owed when every listed fact has that value
/// The half only the engine and the type checker read, keyed by class name in the catalogue.
pub struct ClassParams {
    pub params: Vec<ParamSpec>,          // the contract parameters every kind of the class has (8.6)
    pub plan: PlanRole,
}

pub struct Catalog {
    pub version: u16,
    pub kinds: BTreeMap<Sym, Arc<dyn BlockKind>>,
    pub classes: BTreeMap<Sym, ClassSpec>,
    pub class_params: BTreeMap<Sym, ClassParams>,
    pub prelude: Vec<Record>,            // definitions shipped with the catalogue version, written in OIL (9.4)
    pub rules: Vec<RuleDef>,
    pub solvers: Solvers,                // the three multi-block solvers, as trait objects (2.7)
}
```

All schema strings are `Sym`, because `define` builds a `KindSchema` at run time. The classes are `wall`, `glazing`, `floor`, `roof`, `door`, `window`, `skylight`, `opening`, `stair`, `railing`, `object`, `fixture`, `divider`, `symbol`, `site` and `annotation`; their table is in 8.6. The checker's copy of the kind and class tables is generated from the catalogue (`orbit schema --json`) and CI fails when it is stale, exactly as for section 8, so adding a kind never means editing a second table by hand.

Every physical kind has the **base parameters** `material`, `materials`, `through`, `clear`, `cut_by`, `fuse`, `under`, `automatic`, `tags`, `rules`, `data` and `hidden` (4.5, 4.8). Every free-standing kind has the **placement parameters** `on`, `at`, `facing`, `rotated`, `against`, `side`, `base` and `datum` (4.2, 4.3). `data: Record` adds cells to the block's schedule row (a fire rating, a glazing type), on built-in and defined kinds alike. `hidden: true` is presentation only: the block is built and proved like any other and omitted from the scene and the drawings.

### 2.4 Expressions and references

```rust
pub struct ExprSrc(pub Arc<str>);   // stored form: canonical OIL text in which every reference to a
                                    // record is written @<record id> (26 characters, 9.1), never a name
pub struct Expr { pub node: Node, pub tokens: (u32, u32) }   // token range within its field
pub enum Node {
    Lit(Value), Len(LenLit),
    Ref(RefPath),
    Unary(UnOp, Box<Expr>), Binary(BinOp, Box<Expr>, Box<Expr>),
    Call { callee: Callee, args: Vec<(Option<Sym>, Expr)> },                 // one ordered list: positional
    Method { recv: Box<Expr>, name: Sym, args: Vec<(Option<Sym>, Expr)> },   // and labelled arguments interleave
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Tuple(Vec<Expr>), List(Vec<Expr>), Record(Vec<(Sym, Expr)>),
    Comp { body: Box<Expr>, var: Sym, over: Box<Expr>, filter: Option<Box<Expr>> },
    Range(Box<Expr>, Box<Expr>),
    Invalid(Arc<str>),                  // stored text that does not parse; evaluates to Blocked (below)
}
pub enum Callee { Builtin(Sym), Let(RecordId) }      // a `let` function is called by id: `@id(args)`
pub enum UnOp { Neg, Not }
pub enum BinOp { Add, Sub, Mul, Div, Inter, And, Or, Eq, Ne, Lt, Le, Gt, Ge }
pub struct RefPath { pub root: RefRoot, pub steps: Vec<Step> }
pub enum RefRoot { Record(RecordId), Local(Sym), SelfBlock, Host, Parent, View, Missing(Sym) }
pub enum Step {
    Member(Sym),          // a value or anchor of a built-in kind, a standard member, a generated child: shell.south
    Child(RecordId),      // a record of a definition's body seen from outside: a param, a let, a block, a section
    Index(Box<Expr>),     // post[2].top, up.tread[3]
}
pub enum KindRef { Builtin(Sym), Defined(RecordId) }
```

**Every reference to something the author declared is an id.** That holds for a block, a `let` (as a value or as a called function), a `param`, a loop variable (the `For` record's id), a user-defined kind (`KindRef::Defined`), a member of a defined instance (`w1.pane` is `Record(w1)` then `Child(pane)`), and the parameters of a defined kind on its instances (the field of `hand: right` is keyed by the `Param` record's id, 2.6). Names of built-in kinds, of their parameters, outputs and anchors, and of built-in functions are catalogue names and stay names. `Local` is used only for names bound inside one expression: the arguments of a `let` function and comprehension variables.

Names are presentation: the parser resolves a name to an id once, at import, and the printer writes a name back. Renaming a block, a definition, a parameter of a definition, a `let` function or a loop variable therefore never breaks a reference, and two replicas renaming concurrently cannot retarget one. A `let` named like a built-in function cannot capture stored calls, because a stored call says which it is. **The printer proves its own output**: before writing a name it checks that the name, resolved at that site by the rules of 3.1, yields the same id. If it does not (the target is shadowed, out of scope, deleted, or its name is a reserved word of this grammar) it writes a qualified path where one exists (`g.w`), and otherwise the literal `@id`, which is valid OIL, with `W-REF-OPAQUE` and a rename fix. If the target is unnamed, the printer writes a synthesised name (`window_3`) for it at both the declaration and the use; importing that text gives the record the name through an ordinary `SetName` (10.4).

Three stored forms are not references to records and are healed or contained instead of failing the round trip:

- `Missing(name)`: a name that had no target when it was imported. It is resolved **at evaluation**, by the lexical rule of 3.1 at the record that holds it, on every run. When the target has since arrived (by a later import, `orbit add`, the builder or sync) the value evaluates normally with the note `N-NAME-LATE` and a fix that rewrites the field to the id. Otherwise it is `E-NAME-UNKNOWN`. It prints as the bare name.
- `Invalid(text)`: field text that the reader's grammar cannot parse (it can arrive by sync from a malformed or newer peer). It evaluates to `Blocked` with `E-EXPR-STORED`, and prints as `invalid("…")`, which the parser stores back as the same text.
- A field keyed by a parameter the kind does not have is kept, printed as written, and reported with `W-PARAM-UNKNOWN`.

**The round-trip property** is therefore stated about ops, not about equality of structures: for every reachable document `d`, importing `print(d)` into `d` yields an empty change, apart from the `SetName` of synthesised names; and `print` after that import is a fixed point. Section 14 tests exactly this.

### 2.5 Placement and anchors

```rust
pub struct Local {
    pub frame: Frame,        // the own frame expressed in the context frame
    pub within: Within,
    pub how: Placement,
}
pub enum Within { World, Block(InstId), Face(AnchorRef) }      // whose frame `Local.frame` is expressed in
pub struct Placed {
    pub frame: Frame,        // the own frame in the world: +x right, +y forward, +z up; a reflection when mirrored
    pub context: Frame,      // the frame the block's tuples and local paths were read in
    pub mirrored: bool,      // an odd number of the mirrors above this instance are in effect (4.2)
    pub how: Placement,
}
pub enum Placement {
    Free    { support: Option<InstId> },                       // on a level or a block's top, `at`, `facing`
    Against { face: AnchorRef, side: Side },                   // back or side to a face
    Hosted  { face: AnchorRef, u: f64, v: f64 },               // in a face, with a void
    Path    { support: Option<InstId>, path: Arc<Path2> },     // walls, glazing, railings, parapets; world path
    Span    { a: V3, b: V3 },                                  // beams
    Rise    { from: f64, to: f64 },                            // stairs
}
pub enum Side { Back, Left, Right }
pub struct Anchor {
    pub name: Sym, pub class: AnchorClass, pub owner: InstId,
    pub frame: Frame,        // face frame: x left to right seen from outside, y up the face, z out
    pub extent: V2,          // nominal face size along x and y, for positioning; edge length in x; zero for points
    pub host: HostForm,      // what a void in this face is bounded by (4.4)
}
pub enum HostForm {                        // base
    None,                                  // not a face that hosts
    Slab { thickness: f64 },               // a wall or floor face: the opposite face is parallel, this far behind
    Sloped { thickness: f64, lean: f64 },  // a roof plane: thickness along the normal; the underside lags by `lean` along v (6.8)
    Framed { bays: Vec<f64>, depth: f64, mullion: f64 },   // a glazing run: the mullion centre lines along x; member depth; mullion width
}
pub struct AnchorRef { pub owner: InstId, pub name: Sym }
```

A kind's `place` method returns a `Local`: where the block is in its context. The engine composes `Placed(inst) = Placed(context) ∘ Local(inst)`. Separating the two is what lets a group, or an instance of a defined kind, be placed by its own extent (`against` a face, centred `on` a block): its extent is computed from its children's `Local` frames and plan extents, which never read where the instance itself is (4.3). The vertical extent is a query of its own (`Vertical`, 3.2): a block's base and top come from what it stands on and from its own sizes, never from its plan position, so one block may be placed by another's plan position while the other takes its height from the first.

### 2.6 The document

```rust
pub enum RecordKind { Block(KindRef), Group, Let, Param, Define, For, If, Else, Require, Defaults(KindRef), Section(Sym) }
pub struct Slot { pub by: ChangeId, pub touched: ChangeId }         // `by`: the writer guards compare and undo puts back.
                                                                    // `touched`: the change that last really wrote it; never put back (10.2)
pub struct Field { pub value: Option<ExprSrc>, pub slot: Slot }     // None: reset to the default
pub struct Writers { pub name: Slot, pub place: Slot, pub live: Slot, pub note: Slot }
pub struct Record {
    pub id: RecordId, pub parent: Option<RecordId>,
    pub kind: RecordKind, pub name: Option<Sym>,
    pub fields: BTreeMap<Sym, Field>,     // parameters and relation clauses alike
    pub note: Option<String>,             // the comment attached to the statement
    pub deleted: bool,                    // tombstone
    pub by: Writers,                      // who last set the name, the position, the deleted flag, the note
}
pub struct Document {
    pub id: DocId, pub seq: u64,
    pub records: BTreeMap<RecordId, Record>,
    pub order: BTreeMap<Option<RecordId>, Vec<RecordId>>,   // the children of each parent, in order, tombstones included
}
```

Sibling order is the explicit sequence in `order`; there are no order keys (10.2). Each field and each of a record's four attributes is a **slot** that remembers two changes (the nil id when it was never written): its *writer*, which guards compare and an undo puts back, and the change that last *touched* it, which no undo rewrites and which is what notices and blame read (10.3, 10.6).

**Everything in the source is a record**, so the whole text round-trips through one structure and one set of edit operations. A record's `fields` hold expressions, except the entries marked *syntax*, which hold the canonical text of another grammar production:

| Record kind | `name` | Fields |
|---|---|---|
| `Block(kind)` | the block's name | its parameters and clauses, keyed by parameter name for a built-in kind and by `@id` of the `Param` record for a parameter of a defined kind |
| `Group` | the group's name | the parameters of the `group` kind (8.1); the body is its children. It is a record kind of its own because it opens a scope, and `apply` must know that without a catalogue (10.2) |
| `Let` | the value's name | `value`; for a function also `args` (*syntax*: the argument names) |
| `Param` | the parameter's name | `type` (*syntax*: a `type` production), `default`, and the optional `step`, `soft`, `choices`, `any`, `doc` |
| `Define` | the kind's name | `class`, `host` (words); the body is its children |
| `For` | none | `var` (*syntax*: the loop variable's name), `in`; the body is its children. References to the variable name this record's id |
| `If` | none | `cond`; its children are the then-arm, except its `Else` children |
| `Else` | none | none; a child of its `If`; its children are the else-arm. Several `Else` children of one `If` (possible after a concurrent edit) read as one arm, in order. `else if` is an `Else` holding one `If` |
| `Require` | none | `cond`, `message` |
| `Defaults(kind)` | none | the defaulted parameters |
| `Section(word)` | optional | the section's fields; the section's statements are its children. The words are `void`, `symbol`, `data`, `anchor`, `clearance`, `motion` (9.4) |

Document-wide settings live in a `document` block (8.1), including the pinned catalogue version.

**Instances.** An instance is identified by its instantiation path: `InstId = hash(parent InstId, step)`, where a step is one of

```rust
pub enum PathStep { Record(RecordId), Iter(RecordId, i64), Arm(RecordId, bool), Child(Sym) }
```

`Record` for a block, group or definition use; `Iter` for one iteration of a `for` record, numbered by **ordinal from 0** whatever the range's first value or the list's contents (nested loops nest steps); `Arm` for the taken arm of an `if`; `Child` for a block generated by a kind's `expand` (which has no record; its key comes from `KindSchema.generates`). The root is the hash of the `DocId`. Instance ids are stable under every edit that does not change the path, which is what lets picks, proof reports and schedules refer to "the third iteration's `post`". Reports address instances by a printed path (`post[2]`, `d1.front`, `window#3` for the third unnamed window of a body).

### 2.7 The kind trait, evaluation context and result

```rust
pub type Eval<T> = Result<T, Blocked>;
pub struct DiagId(pub u64);                        // fingerprint of (code, location, subject instance)
pub struct Blocked { pub cause: DiagId }           // the value could not be computed; see 3.5

pub trait BlockKind: Send + Sync + 'static {
    fn schema(&self) -> &KindSchema;
    /// Stage 0. Sub-blocks this block generates (a stair's rails, a dormer's walls). Reads own parameters only.
    fn expand(&self, cx: &mut Cx) -> Eval<Vec<ChildSpec>> { Ok(Vec::new()) }
    /// Stage 1, 2 or 5 (OutputSpec.stage). One group of outputs.
    fn outputs(&self, cx: &mut Cx, group: OutputGroup) -> Eval<Vec<(Sym, Value)>>;
    /// Stage 1. The nominal plan bounding rectangle in the own frame. Never reads `top`, `height` or the up component of a size.
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2>;
    /// Stage 2. Where the block is in its context. The default resolves the standard relation clauses (4.2, 4.3).
    fn place(&self, cx: &mut Cx) -> Eval<Local> { cx.standard_placement() }
    /// Stage 2. The nominal vertical extent: the base elevation and, unless the top is `auto`, the top elevation.
    /// Reads own parameters and the `Top` of what the block stands on; never its own plan position, except
    /// when it stands on a sloped face (3.2). The default reads `on`, `base`, `from … to`, `height`, `top`, `size`.
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> { cx.standard_vertical() }
    /// Stage 2, memoised per instance. A kind's own typed layout (a stair's flights, a glazing run's bays), read by its
    /// other methods and by its generated children through `cx.layout_of::<T>(inst)`. Default: none.
    fn layout(&self, cx: &mut Cx) -> Eval<Arc<dyn Any + Send + Sync>> { Ok(Arc::new(())) }
    /// Stage 2. The names of this instance's anchors, and one anchor on demand. Anchors are nominal:
    /// they ignore joins, voids and caps.
    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>>;
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor>;
    /// Stage 2. The nominal plan footprint in the world. Never reads `top`. Default: the plan extent, placed.
    fn footprint(&self, cx: &mut Cx) -> Eval<Arc<Region2>> { cx.standard_footprint() }
    /// Stage 2. For a wall-like kind: its path, face offsets and vertical range (4.6). Reads own parameters only.
    fn member(&self, cx: &mut Cx) -> Eval<Option<PlanMember>> { Ok(None) }
    /// Stage 2. This instance's cap mode; the default is the schema's (an `extrude` is Trim with `axis: up`, Resolve otherwise).
    fn cap_mode(&self, cx: &mut Cx) -> Eval<CapMode> { cx.standard_cap_mode() }
    /// Stage 2. The lowest and highest elevation of this block's underside over a plan region, or None when it
    /// does not lie over it. Default: (base, top) of the nominal extent where the footprints overlap.
    fn soffit(&self, cx: &mut Cx, over: &Region2) -> Eval<Option<(f64, f64)>> { cx.standard_soffit(over) }
    /// Stage 2. A superset of the blocks this one may claim on, from parameters, footprints and elevations.
    fn targets(&self, cx: &mut Cx) -> Eval<Vec<InstId>> { cx.standard_targets() }
    /// Stage 3. The gross shape, before anything is cut from it.
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope>;
    /// Stage 3. The region under this block, offered to blocks capped by it. Default: under each envelope cell.
    fn cover(&self, cx: &mut Cx) -> Eval<Vec<ConvexRegion>> { cx.standard_cover() }
    /// Stage 3. Holes this block makes in others. Reads its own shell and layouts, never another solid.
    fn claims(&self, cx: &mut Cx) -> Eval<Vec<Claim>> { cx.standard_claims() }
    /// Stage 5. Schedule row, clearance zones, rule facts, handles. May read final solids.
    fn present(&self, cx: &mut Cx) -> Eval<Presentation> { Ok(Presentation::default()) }
    /// Stage 5. The plan symbol for one view; `None` means "project my solids".
    fn symbol(&self, cx: &mut Cx, view: &ViewCx) -> Eval<Option<Symbol2>> { Ok(None) }
}

pub struct ChildSpec { pub key: Sym, pub kind: KindRef, pub fields: BTreeMap<Sym, Expr> }
pub struct Part { pub solid: Solid, pub material: MaterialId, pub role: Sym,
                  pub piece: u16 }                // the kind's own grouping (a run, a flight), else 0; copied to `CellTag.part`
pub struct Envelope { pub parts: Vec<Part> }
pub struct Claim { pub target: InstId, pub region: Vec<ConvexRegion>, pub role: VoidRole,
                   pub face: Option<Sym> }         // the host face a hosted void lies in; None: no H1 is owed.
                                                   // Margins and fill are the class's, never the claim's (2.3)
pub enum VoidRole { Opening, Niche, Bay, Support, Well, Passage, Pocket, CutBy, Seat, Room, Yield, Headspace, Fuse }   // base. 12.3
pub struct Presentation {
    pub row: Vec<(Sym, Value)>,                    // schedule cells, unformatted (13.8)
    pub clearances: Vec<Clearance>, pub rules: Vec<RuleFact>, pub handles: Vec<Handle>,
    pub stair: Option<StairRow>,                   // a stair's layout statement for the proof bundle (12.1), from its `layout`
}
pub struct Clearance { pub name: Sym, pub kind: ClearanceKind, pub cells: Vec<Cell>, pub required: f64 }
pub enum ClearanceKind { Headroom { flight: u32 }, Landing, Approach { top: bool },   // base
                         Swing { hinge: V2, angle: f64 },   // the vertical hinge axis in plan and the angle swept
                         Declared }
pub struct RuleFact { pub rule: Sym, pub measured: Option<f64> }   // None: the checker measures it (7.2)
pub enum Motion { Line(V3), Arc { centre: V3, normal: V3 } }
pub struct Handle { pub at: V3, pub base: Option<V3>, pub motion: Motion,
                    pub param: Sym, pub scale: Option<f64> }   // parameter change per unit of drag; None: derived from how the
                                                               // instance is positioned (1 from a fixed edge, 2 when centred)
pub struct ViewCx {                                // what a symbol may depend on; the key of the Symbol query
    pub kind: Sym,            // plan | roof_plan | site_plan
    pub scale: f64, pub detail: Sym,               // coarse | medium | fine, from the scale (13.5)
    pub state: Sym,           // cut | above | below: where the instance is relative to the view's cut
    pub level: Option<InstId>,
    pub cut: Option<f64>,     // the cut elevation, for break lines
}
```

**The multi-block layouts.** Four facts involve more than one block: which walls enclose what on a level, which rooms result, how wall ends meet, and how the parts of a roof combine. Each is a query with a typed result, computed by a solver that a package registers in the catalogue; consumers name only the result type, so a package can be developed against a stub solver.

```rust
/// Stage 2, per instance of a wall-like kind (wall, glazing, parapet, railing), and of a mass with `plan: encloses`
/// or `plan: divider`: what it is in plan.
pub struct PlanMember {
    pub inst: InstId, pub role: PlanRole,
    pub level: Option<InstId>,           // the level it stands on, directly or through its support
    pub base: f64, pub top: Option<f64>, // from the block's own `Vertical`; `top` is None while the parameter is `auto` (4.5)
    pub segs: Vec<MemberSeg>,
    pub mass: Vec<Vec<V2>>,              // a block that closes by its whole footprint: its convex pieces; empty for a path member
}
pub struct MemberSeg {
    pub label: Option<Sym>, pub a: V2, pub b: V2,     // the path edge, world
    pub left: f64, pub right: f64,                    // distances from the path edge to the two nominal faces
    pub top: Option<f64>,                             // a per-edge override
    pub strip: Vec<V2>,                               // the nominal footprint: square at free ends, mitred at the path's own corners
}

/// Stage 2, per level: floors and what encloses them (4.7). Reads members with `PlanRole::Encloses` only.
pub struct LevelPlan {
    pub level: InstId,
    pub regions: Vec<PlanRegion>,                     // enclosed regions, in canonical order
    pub floors: Vec<(InstId, Arc<Path2>)>,            // each floor on the level with its resolved outline
    pub free_edges: Vec<(InstId, Vec<EdgeRun>)>,      // per floor: outline sub-ranges that no enclosing member stands on or passes (4.7)
    pub interior: Vec<(InstId, u32)>,                 // (member, segment) with `top: auto` that an automatic floor here covers
}
pub struct PlanRegion { pub outline: Arc<Path2>, pub bounded_by: Vec<(InstId, u32)> }
pub struct EdgeRun { pub edge: u32, pub from: f64, pub to: f64, pub name: Sym }   // `west`; `west_1`, `west_2` when an edge is split

/// Stage 2, per level: rooms (4.7). Reads enclosing and bounding members, obstacles and `boundary` lines; never wells.
pub struct Rooms { pub level: InstId, pub pieces: Vec<RoomPiece> }
pub struct RoomPiece { pub outline: Arc<Path2>, pub leak: Option<(V2, V2)>, pub bounded_by: Vec<InstId> }

/// Stage 3, per wall-like instance: how its ends and crossings are cut (4.6). Reads `PlanMember`s and resolved tops.
pub struct MemberJoints { pub inst: InstId, pub segs: Vec<Vec<JointBand>> }      // per segment, height bands bottom up
pub struct JointBand { pub z0: f64, pub z1: f64,
                       pub start: Option<(Plane, InstId)>, pub end: Option<(Plane, InstId)>,   // the cutting plane and what is met
                       pub gaps: Vec<(Plane, Plane, InstId)> }                   // where a member that runs through splits this one

/// Stage 2, per roof assembly (keyed by its main roof) and per dormer: 6.1 to 6.7.
pub struct RoofLayout {
    pub main: InstId, pub members: Vec<InstId>,       // the main roof, then joined roofs in document order
    pub parts: Vec<RoofPart>,
    pub outline: Arc<Path2>,                          // the union of footprints: the wall line
    pub faces: Vec<RoofFace>,                         // the top surface as trimmed by assembly, in plan, one per (part, plane)
    pub plate: f64, pub ridge: f64, pub eave: f64,
    pub attic: Option<Vec<V2>>,                       // a dormer's layout: its attic polygon (6.7), which bounds its `Room` claim
}
pub struct RoofPart { pub roof: InstId, pub footprint: Vec<V2>,                                // F, extension included (6.4)
                      pub ring: Vec<Vec<V2>>, pub runout: Vec<Vec<V2>>,                       // convex pieces: overhang strips and corners; run-out strips (6.5)
                      pub edges: Vec<RoofEdge>, pub thickness: f64 }
pub enum EdgeKind { Eave, Gable, High, Abut, Open }   // base
pub struct RoofEdge { pub kind: EdgeKind, pub label: Option<Sym>, pub a: V2, pub b: V2,
                      pub plate: f64, pub pitch: f64, pub upper: Option<(f64, f64)>,   // second pitch and where it takes over
                      pub overhang: f64,
                      pub over: Vec<(f64, f64, InstId)> }                             // sub-ranges and the wall or glazing beneath or abutted
pub struct RoofFace { pub part: u32, pub edge: u32, pub label: Option<Sym>, pub plane: Plane,
                      pub frame: Frame, pub plan: Vec<Vec<V2>> }                      // convex plan pieces

pub trait PlanSolver: Send + Sync {
    fn level_plan(&self, cx: &mut Cx, level: InstId) -> Eval<LevelPlan>;
    fn rooms(&self, cx: &mut Cx, level: InstId) -> Eval<Rooms>;
}
pub trait JointSolver: Send + Sync { fn joints(&self, cx: &mut Cx, member: InstId) -> Eval<MemberJoints>; }
pub trait RoofSolver: Send + Sync { fn layout(&self, cx: &mut Cx, roof: InstId) -> Eval<RoofLayout>; }
pub struct Solvers { pub plan: Arc<dyn PlanSolver>, pub joints: Arc<dyn JointSolver>, pub roofs: Arc<dyn RoofSolver> }
```

```rust
pub trait Fingerprint { fn fingerprint(&self) -> u128; }         // canonical encoding, truncated SHA-256
pub struct Filter { pub kind: Option<KindRef>, pub class: Option<Sym>, pub flag: Option<Sym>, pub near: Option<Aabb> }
pub trait FromValue: Sized { fn from_value(v: &Value) -> Option<Self>; }
pub struct QueryKey(pub Sym, pub u128, pub u128);   // (query name of the table in 3.2, subject, argument fingerprint)
pub struct Cx<'e> { engine: &'e Engine, key: QueryKey, stage: u8 }
impl Cx<'_> {
    pub fn inst(&self) -> InstId;                                   // the subject of the running query; in a solver: the level,
                                                                    // the assembly's main roof, or the member asked about
    pub fn param<T: FromValue>(&mut self, name: &str) -> Eval<T>;   // own, resolved; points and paths in the world
    pub fn param_part<T: FromValue>(&mut self, name: &str, i: usize) -> Eval<T>;   // one component of a tuple written as a tuple (3.2)
    pub fn param_of<T: FromValue>(&mut self, of: InstId, name: &str) -> Eval<Option<T>>;   // another block's parameter as written
                                                                    // or defaulted: `auto` and unset give None. Stage 1
    pub fn value_of(&mut self, of: InstId, name: &str) -> Eval<Value>;   // `of.name` exactly as the language reads it (3.1 rule 4)
    pub fn layout_of<T: Any + Send + Sync>(&mut self, of: InstId) -> Eval<Arc<T>>;   // the kind's own `layout`
    pub fn plan_extent_of(&mut self, of: InstId) -> Eval<Rect2>;
    pub fn plan_of(&mut self, of: InstId) -> Eval<Arc<Local>>;             // the plan half only: origin and heading, base 0
    pub fn local_of(&mut self, of: InstId) -> Eval<Arc<Local>>;
    pub fn placed_of(&mut self, of: InstId) -> Eval<Arc<Placed>>;
    pub fn anchor_of(&mut self, of: InstId, name: &str) -> Eval<Arc<Anchor>>;
    pub fn anchors_of(&mut self, of: InstId) -> Eval<Arc<[Sym]>>;
    pub fn children_of(&mut self, of: InstId) -> Eval<Arc<[InstId]>>;
    pub fn instances(&mut self, filter: &Filter) -> Eval<Arc<[InstId]>>;   // 3.2: never runs an unrelated `expand`
    pub fn footprint_of(&mut self, of: InstId) -> Eval<Arc<Region2>>;      // plan only
    pub fn member_of(&mut self, of: InstId) -> Eval<Option<Arc<PlanMember>>>;
    pub fn base_of(&mut self, of: InstId) -> Eval<f64>;                    // the base elevation; never reads `of`'s plan position
    pub fn top_of(&mut self, of: InstId) -> Eval<f64>;                     // the resolved top elevation (4.5)
    pub fn body_of(&mut self, of: InstId) -> Eval<Arc<[InstId]>>;          // the members of the body `of` belongs to (3.2)
    pub fn soffit_of(&mut self, cover: InstId, under: InstId) -> Eval<Option<(f64, f64)>>;   // over `under`'s footprint
    pub fn level_plan(&mut self, level: InstId) -> Eval<Arc<LevelPlan>>;
    pub fn rooms(&mut self, level: InstId) -> Eval<Arc<Rooms>>;
    pub fn roof_layout(&mut self, roof: InstId) -> Eval<Arc<RoofLayout>>;  // any member of an assembly, or a dormer
    pub fn joints(&mut self) -> Eval<Arc<MemberJoints>>;            // stage 3: this instance's joints
    pub fn shell(&mut self) -> Eval<Arc<Vec<Part>>>;                // stage 3: own shell, for `claims`
    pub fn solid_of(&mut self, of: InstId) -> Eval<Arc<Vec<Part>>>; // stage 5 only
    pub fn standard_placement(&mut self) -> Eval<Local>;
    pub fn standard_vertical(&mut self) -> Eval<(f64, Option<f64>)>;
    pub fn standard_footprint(&mut self) -> Eval<Arc<Region2>>;
    pub fn standard_cap_mode(&mut self) -> Eval<CapMode>;
    pub fn standard_soffit(&mut self, over: &Region2) -> Eval<Option<(f64, f64)>>;
    pub fn standard_targets(&mut self) -> Eval<Vec<InstId>>;
    pub fn standard_cover(&mut self) -> Eval<Vec<ConvexRegion>>;
    pub fn standard_claims(&mut self) -> Eval<Vec<Claim>>;
    pub fn diag(&mut self, d: Diag);
}

pub struct Engine { /* a copy of the evaluated document, the memo table, the catalogue */ }
impl Engine {
    pub fn new(catalog: Arc<Catalog>) -> Engine;
    pub fn reset(&mut self, doc: &Document);                        // make the held document equal `doc` by input diff (3.4)
    pub fn apply(&mut self, change: &Change) -> Applied;            // the same, for one change on the held document
    pub fn document(&self) -> &Document;
    pub fn model(&mut self) -> Arc<Model>;                          // incremental
}

pub struct Model {
    pub seq: u64,
    pub insts: BTreeMap<InstId, InstInfo>,
    pub bodies: Vec<Body>,                     // final geometry (5.1)
    pub claims: Vec<ClaimInfo>,                // every void applied: claimant, target, role, region, removed cells
    pub relations: Vec<Relation>,              // declared and automatic relations, for the verifier
    pub roofs: Vec<RoofRow>,                   // per assembly (12.1)
    pub stairs: Vec<StairRow>,                 // per stair (12.1)
    pub presentations: BTreeMap<InstId, Arc<Presentation>>,
    pub diags: Vec<Diag>,                      // in a canonical order (3.4)
}
impl Model {
    pub fn evaluate(doc: &Document, catalog: &Arc<Catalog>) -> Arc<Model>;   // one-shot wrapper over Engine
    pub fn scene(&self) -> Scene;                                            // 11.1
    pub fn drawing(&self, view: InstId, units: &UnitPolicy) -> Drawing;      // 13
    pub fn sheets(&self, names: &[Sym], units: &UnitPolicy) -> Vec<Sheet>;   // 13.8; laid out for that unit system
    pub fn prove(&self, issued: &[Sheet]) -> ProofBundle;                    // 12; includes the drawings being issued
    pub fn pick(&self, origin: V3, dir: V3) -> Option<Hit>;
}
pub struct InstInfo { pub kind: KindRef, pub class: Sym, pub record: Option<RecordId>, pub parent: Option<InstId>,
                      pub path: String, pub state: InstState, pub bodies: Vec<u32>,     // one per material for a defined instance
                      pub storeys: Vec<InstId>,          // every storey its extent meets; a hosted guest: its one storey (4.1)
                      pub facts: InstFacts }             // 12.1
pub struct ClaimInfo { pub claim: Claim, pub claimant: InstId, pub auto: bool,
                       pub removed: Vec<Cell> }   // cells of the target's body; in a roof assembly they may belong to several members
pub enum RelationKind {                           // base
    On, In, Against, Through, CutBy, Fuse, Under, Joins, Seated, Bears }
pub struct Relation { pub kind: RelationKind, pub subject: InstId, pub object: InstId, pub clear: f64, pub auto: bool }
pub struct Hit { pub inst: InstId, pub point: V3, pub t: f64 }
```

`Cx` enforces the one staging rule at run time: before stage 5, no kind method can read another block's envelope, shell or solid; `solid_of` called from any method but `present`, `symbol` and a stage 5 output returns `Blocked` with the internal error `E-STAGE` and fails the kind's unit tests. That rule is why hosting, cutting and capping can never form a cycle (3.2). `Model::prove`, `drawing` and `sheets` are batch functions of a finished model; only evaluation is incremental.

**What a kind owns and what it may ask.** A kind's methods share one typed memo, `layout`, so a stair computes its flights once and its `outputs`, `anchors`, `envelope`, `claims`, `present` and `symbol` methods, and its `stair_rail` children, read the same value. A kind reads its own parameters with `param`; another block's **raw** parameter (as written or defaulted, before any `auto` is resolved) with `param_of`, which is what the plan solver uses for a floor's written `outline` and the roof solver for its members' pitches; and another block's **value** with `value_of`, which follows 3.1 rule 4 and may therefore depend on stage 2. The rows of the proof bundle that only a kind can state come from the kind: the stair row from `Presentation.stair`, the roof rows from `RoofLayout`.

The engine holds its own copy of the document it evaluates. Whoever owns the authoritative document (the replica of 10.6, or the file loader in bare mode) hands it over with `reset`, which compares records and fields by fingerprint and marks only the inputs that differ, or with `apply` when the difference is one change. Either way the memo table survives.

### 2.8 Diagnostics (`orbit-core`)

```rust
pub enum Severity { Error, Warning, Note }
pub struct Diag {
    pub code: &'static str,            // "E-UNIT-MISSING", "E-STAIR-NOFIT", "W-RANGE-UNUSUAL"
    pub severity: Severity,
    pub subject: Option<InstId>, pub at: Option<Loc>,
    pub message: String, pub notes: Vec<(Option<Loc>, String)>,
    pub fixes: Vec<Fix>,               // machine-applicable
}
pub struct Fix { pub title: String, pub ops: Vec<Op> }      // 10.2: a fix is an edit like any other
pub struct Span { pub file: Sym, pub line: u32, pub col: u32, pub start: u32, pub end: u32 }   // bytes in the file
pub struct SourceMap {
    pub statements: BTreeMap<RecordId, Span>,                   // the whole statement, comment included
    pub fields: BTreeMap<(RecordId, Sym), (Span, Vec<Span>)>,   // the field, and one span per token of its canonical form
    pub names: BTreeMap<RecordId, Span>,                        // the name token of each named statement
    pub refs: BTreeMap<RecordId, Vec<Span>>,                    // every token that resolved to that record (3.1)
}
```

Records and expressions carry no file positions, so an edit above a block never invalidates it. A diagnostic points at a `Loc`: a record, a field, and a range of that field's tokens. The parser and the printer each produce a `SourceMap` for the text they read or wrote; because it keeps a span per token, a `Loc` maps to an exact line and column in the author's own file whatever the stored spelling of ids. For a document opened from an `.orb` the positions are those of its printed text. Generated children are located at the record of the block that generated them. `--json` output carries the same structure, including fixes as ops.

`orbit fix` applies fixes: to an `.orb` as a change. On a bare `.oil` the editing commands (`fix`, `set`, `add`, `rename`, `rm`) **patch the text in place** through the source map: each op replaces one field's span or one statement's span, or inserts a printed statement, and nothing else in the file is touched. A rename is the one op that touches several places: in a bare file references are names, so a `SetName` patches the declaration token **and every token that resolves to that record** (`SourceMap.refs`), and is refused with `E-RENAME-CAPTURE` when the new name, resolved at any of those sites by the rules of 3.1, would mean a different record or be shadowed there. `orbit rename starter.oil shell house` therefore rewrites the roof's `on shell` and every `in shell.south` with it. Comments on field lines, blank-line grouping and the author's field order therefore survive, which matters because `orbit fix` is the centre of the correct-from-diagnostics loop (9.5).

---

## 3. Parametric semantics

### 3.1 Name resolution

Resolution is static. It happens when text is imported and produces id-based references (2.4). Resolution and type checking are also a query, `Check(record)`, rooted at every live record (3.3), so a record that arrives by sync, by `orbit set` or by the builder is checked exactly as one that arrives by import. Every field of every record is checked against its schema, including statements under an `if` that is currently false and in loops that currently run zero times, so a unit or type mistake is reported when it is written and not when a parameter change first reaches it.

1. **Bare identifiers are lexical.** A name is looked up from the innermost enclosing scope outward to the file, then among built-in functions and constants. Scopes are of two sorts.
   - A **body scope** is opened by the file, a `define`, a `group` and a section. Its candidates are its `let` and `param` names and its named blocks, groups and definitions, including blocks declared inside the `for` and `if` statements of that body. Declarations are visible throughout their body, regardless of order.
   - A **control scope** is opened by a `for` and by each arm of an `if`. It holds exactly the loop variable and the `let`s declared directly in it, visible only inside it. Blocks declared in it belong to the enclosing body scope, which is what makes them reachable from outside the loop. Two sibling loops may therefore both use `i`, and a helper `let` may be declared in each.
   - Inside the iteration that declares it, `p` is that iteration's own instance. Anywhere else `p` is a list and is indexed: `p[i]`, `q[i][j]`; `len(p)` counts. **Indices are ordinals from 0**, whatever the range starts at or the list holds, and **`k` indices address the `k` innermost loops round the target**: the loops further out must enclose the referrer too, and take the referrer's own iteration. From outside both loops `q[i][j]` is written in full; from a sibling statement in the outer loop `q[j]` is this iteration's `j`-th; inside the inner loop `q[j - 1]` is the previous one of the same row (chained repeats) and `q[i - 1][j]` the one in the previous row. Too few indices for where the referrer stands is `E-REF-INDEX`, listing the loops. The loop variable itself has the value of its range or list element; `index(i)` is its ordinal.
   - An index out of range, and a block under an `if` whose condition is false, yield a blocked value with `E-REF-ABSENT`.
   - `g.w` reaches the block named `w` inside the named group or defined instance `g`.
   - A reference written inside a `define` body or a loop to a record of the same body means the instance that shares the longest instantiation-path prefix with the referrer: a definition's `shaft` is this instance's `shaft`.
2. **A bare name never means the block's own parameter.** Own values are `self.x`. `host.x` reads the host of the **nearest hosted block**, starting at the block whose field or default is being evaluated and going outward through its parents: first the values of the face that block is placed in (`thickness`, `width`, `height`, `base`, `top` of that wall segment, so a per-edge override is honoured; in a glazing run `thickness` is the mullion depth), then the host block's values. A member of a defined window therefore reads the wall its window is in, a block that is itself hosted inside a definition reads its own host, and `parent.host` says the outer one explicitly; `E-NAME-HOST` when nothing on the way out is hosted. `parent.x` reads the enclosing group, defined instance or generating block. Inside a `define` body the definition's own `param`s and `let`s are ordinary lexical names (rule 1), so its blocks write `width`, not `parent.width`; a parameter typed `T | auto` reads there as its **resolved** value (what the engine settled on at stage 2), never as the word `auto`, so `height - cap_t` is arithmetic whether or not the instance stated a height. Writing `height: width * 2` when no `width` is in scope is `E-NAME-SELF` with the fix `self.width`. This is what lets a roof be named `top` and a floor `deck` although both are value names of other kinds.
3. **Typed words win.** Where the expected type admits a closed set of words (an enum, a `Dir`, an `Or` type) and the identifier is one of them (`shape: gable`, `facing east`, `outline: auto`), it is the word. Where a `Label` is expected (`edges: [west, south]`, `edge(west)`) a bare identifier is **always** a label, because labels are an open set: it is checked against the target's labels when the field is evaluated (`E-ANCHOR`, listing them). In both cases a `let`, `param` or block in scope with the same spelling raises `W-SHADOW`. The expectation carries through an expression: both arms of `if c then a else b` are read with the type expected of the whole, and the operand across `==` or `!=` from an enum-typed value is read as that enum, so `shape: if steep then gable else hip` and `if self.style == cased { … }` need no quoting.
4. **Members.** `a.b` on a block looks for a value, then an anchor, then a named child (generated by the kind or declared in its body). A kind's value names, anchor names and generated child keys form **one namespace**, checked when the catalogue is built and, for a `define`, at import (its params, lets, named blocks and sections against each other, against the standard members of 4.3 and against the contract parameters of its class, `E-NAME-CLASS`, 8.6): a name is used once, with one exception. An output may share a parameter's name when it is that parameter's **resolved value**: the value computed for an `auto` default (`stair.riser_count`, `wall.top`), or the `Elev` of a `Height` parameter (`window.sill`). `a.b` always yields the resolved value. Points have `.x`, `.y`, `.z`; paths have the members of 9.3; an edge-named face has `.inside`, `.start`, `.end`.
5. **Context names.** `view.kind`, `view.scale`, `view.detail`, `view.state` and `view.cut` exist only inside `symbol` sections. The position words of 4.3 (`center`, `left(d)`, `spread(i, n)`, …) are typed words and functions of type `Pos` (9.3). They are read as positions wherever a `Pos` is expected (in an `at`, as an argument such as `wing(main.south, left(6ft), 14ft, 4ft)`, as the default of a `param p: Pos`), and there a block named `center` or `left` does not capture them (rule 3); a `let` may hold one. **Call syntax never means a block:** `f(…)` resolves among the `let` functions in scope and the built-ins only. A `let`, `param`, block or definition that takes the name of a built-in function, constant or position word is legal and draws `W-SHADOW-BUILTIN` where it is declared, with a rename as the fix.
6. **Names** match `[A-Za-z_][A-Za-z0-9_]*` and are unique within a body scope (control scopes are separate for loop variables and their `let`s only). A second declaration of a name in one scope is `E-NAME-DUP` on the later one; it keeps a record of its own (in a bare file, its own identity: 10.4), and references mean the first. The grammar's reserved words `self host parent view true false if then else for in and or not auto none` cannot be written as names; a record that carries one anyway (it can arrive by sync from a newer grammar) is legal in the document, is reported with `W-NAME-RESERVED`, and is printed by reference as `@id` (2.4). An unknown name is `E-NAME-UNKNOWN` with the nearest candidates as fixes; it is stored as `Missing(name)` and resolved again at every evaluation (2.4), so a reference written before its target exists heals when the target arrives by any route.

### 3.2 The dependency graph

Evaluation is a set of memoised queries. The dependency graph is the set of query-to-query reads recorded while they run; nothing is declared by hand.

| Stage | Query (key) | Computes |
|---|---|---|
| input | `Field(record, name)`, `Children(record)`, `Name(record)`, `KindOf(record)` | stored source |
| 0 | `Check(record)` | resolution of `Missing` names, types and dimensions of every field (3.1) |
| 0 | `Instances(inst)` | child instances: the statements of a body, the iterations of a `for`, the taken arm of an `if`, and the kind's `expand` |
| 1 | `Param(inst, name)` | one parameter value as written or defaulted; `auto` stays `auto` |
| 1 | `Output(inst, group)` for stage 1 groups | outputs that need no position: a stair's riser count |
| 1 | `PlanExtent(inst)` | the nominal plan rectangle in the own frame; for a group or defined instance, the union of its children's, through their `PlanLocal`. It reads the plan components of a size written as a tuple and never the up component (`Cx::param_part`), so a box whose height is computed late can still be placed |
| 2 | `Layout(inst)` | the kind's own typed layout (2.7): a stair's flights, a glazing run's bays |
| 2 | `Vertical(inst)` | the nominal base elevation and, unless the top is `auto`, the top: from `on`, `base`, `from … to`, `height`, `top` and `size`, and from the `Top` of what the block stands on. It never reads the block's own plan position (the one exception: a block `on` a sloped face) |
| 2 | `PlanLocal(inst)` | the plan half of the own frame in its context: origin and heading. It never reads an elevation, its own or another block's |
| 2 | `Local(inst)`, `Placed(inst)` | the own frame in its context, and in the world: `PlanLocal` composed with `Vertical` |
| 2 | `Anchor(inst, name)`, `Anchors(inst)` | nominal anchors |
| 2 | `Footprint(inst)` | the nominal plan footprint in the world, from the plan half of the placement; never reads `Top` or `Vertical` |
| 2 | `Member(inst)` | a wall-like block's `PlanMember` |
| 2 | `Soffit(cover, under)` | the underside elevations of `cover` over `under`'s footprint |
| 2 | `Top(inst)` | the resolved top elevation: `Vertical`'s when it is stated, otherwise the result of the `auto` rule (4.5), per segment for a path kind (`wall.top` is the highest of them, `wall.south.top` one segment's) |
| 2 | `LevelPlan(level)`, `Rooms(level)`, `RoofLayout(roof)` | the multi-block layouts of 2.7 |
| 2 | `Output(inst, group)` for stage 2 groups | outputs that need the position: a stair's wells, a floor's outline, a space's outline |
| 2 | `Targets(inst)` | a superset of the blocks this one may claim on |
| 2 | `BodyOf(inst)` | the body an instance's cells go to and its other members: itself, its fuse group (the closure of `fuse`), its roof assembly (the closure of `joins`), or its defined instance and material. Reads those parameters only |
| 3 | `Joints(inst)` | junction planes of a wall-like block (4.6) |
| 3 | `Envelope(inst)` | gross parts, each cell tagged with the member block that built it |
| 3 | `Cover(inst)` | the region under the envelope |
| 3 | `Shell(inst)` | the envelope capped by the covers of what it stands under |
| 3 | `Claims(inst)` | voids, from the block's own shell and from layouts |
| 4 | `Solid(inst)` | the shell, less `ClaimsOn(self)`; a `cut_by` is a claim like the others (4.5) |
| 4 | `Body(id)` | the cells of a block, fuse group or roof assembly, and their skin |
| 5 | `Present(inst)`, `Symbol(inst, view)`, `Output(inst, group)` for stage 5 groups | schedule row, clearances, rule facts; plan symbols; outputs that need solids or wells (a space's net area). Stage 5 outputs are readable only by `require` and by annotation kinds |

**The rule that is enforced.** Queries of stages 0 to 2 may read any query of stages 0 to 2 of any block. From stage 3 on the reads are fixed: joints read stage 2 only; an envelope reads stages 0 to 2 and its own joints; a cover reads only its own envelope; a shell reads its own envelope and other blocks' covers; claims read the claimant's own shell; a solid reads its own shell and the claims on it. Nothing before stage 5 reads a solid. `Cx` enforces this (2.7).

**Why hosting cannot cycle.** Covers do not depend on shells, shells depend only on covers, claims only on shells, solids only on shells and claims. A window's void in a wall, a stair's well in a floor, a chimney through a roof and a wall capped by that roof are all stage 3 facts.

**Read sets of the stage 2 layouts.** A cycle among stage 0 to 2 queries is reported as `E-CYCLE` (3.5). For the report to be the author's cycle and never the engine's, the queries that aggregate many blocks read only what this table lists, and each row is a test on the real kinds (15.2):

| Query | Reads | Never reads |
|---|---|---|
| `Footprint(inst)` | own parameters; `PlanLocal` of itself and of the groups and instances above it | any `Top` or `Vertical`, any layout (except: a parapet with `edges: free` reads its floor's `LevelPlan`; a dormer's walls read their dormer's `RoofLayout`) |
| `Member(inst)` | own parameters, own `Footprint`, own `Vertical` | other members |
| `LevelPlan(level)` | `Footprint` and `Vertical` of the members with `PlanRole::Encloses`; the level table; the written `outline` of floors on the level; openings in those members | the resolved `Top` of any member whose top is `auto` (it uses the level rule of 4.7 instead); parapets, railings, stairs and their wells; `Rooms` |
| `Rooms(level)` | `LevelPlan(level)`; `Footprint` and `Vertical` of the bounding members and obstacles on the level; `boundary` lines | wells; any block whose source refers to a `space` (4.7) |
| `RoofLayout(roof)` | `Footprint` and `Top` of the members named by `on` of each member roof; for an open member path whose ends lie on a face, the `Footprint` and `Top` of that face's owner (6.3); the member roofs' parameters | `LevelPlan`; walls generated by a dormer; anything placed on or in the roof |
| `Vertical(inst)` | own parameters; the level table; `Top` of the block named by `on`, `base` or `from … to` | own `Local`, `Placed` and `Footprint`, unless it stands `on` a sloped face |
| `Top(inst)` for `auto`, enclosing member | own `Footprint` and `Vertical`; the level table; `Soffit` of the roofs and of the floors with a written outline above it, except a cover that stands on it, directly or through other blocks, and the other members of that cover's assembly | `LevelPlan`; any floor whose outline is `auto`; anything of a cover that stands on it |
| `Top(inst)` for `auto`, other kinds | the same, and `Soffit` of floors with an automatic outline, which reads `LevelPlan` | anything of a cover that stands on it |
| a stair's `wells` | the stair's own layout and elevations; the elevations of floors (never their outlines) | `LevelPlan`, `Rooms` |

Consequences an author can rely on: a parapet round the free edges of a slab, a parapet on a flat roof that stands on walls, a dormer on a roof that stands on a list of walls, and a guard round a stair well evaluate without a cycle. A block may be placed by another block's plan position while that block takes its height from the first (a hung stair that descends to the top of a plinth placed at the stair's foot), because heights never read plan positions. A wall drawn `along` the outline of a floor whose outline is `auto` is a real cycle (the walls are what define that outline) and is reported as one with the fix `outline:`. A wall placed `within` a room it bounds is likewise real. So is a block whose top is `auto` and whose own height is read by something that places it: an automatic top reads the footprint, and the fix is to state the top.

**Finding other blocks.** A kind asks for other blocks with `cx.instances(filter)`: all walls, all floors, every block whose kind bounds a space. The engine answers from a static index of records by kind in each body, plus the `Instances` of exactly those `for` and `if` records whose subtree contains, in the source, a statement of a matching kind or of a definition that can produce one, plus the `expand` of exactly those kinds whose `generates` list contains a matching kind. A loop that makes only tiles is therefore never run by a query for walls, however its range is computed. A stair asking for walls therefore runs a dormer's `expand` (dormers generate walls) and never its own. `expand` itself reads only the block's own parameters; a decision that depends on other blocks' geometry is made later, by a child that always exists (a stair always generates `rail_left`, and that rail's envelope is empty when a wall stands beside it).

`ClaimsOn(target)` is an index: it reads `Targets` of the instances whose kind can claim, then `Claims` of only those that name the target. `Targets` is deliberately a superset, computed from parameters, footprints and elevations (a stair names every floor whose elevation lies between its foot and its arrival; a block with a stated top names every floor and roof whose footprint its own overlaps below that top; a block named in another's `cut_by` names that block); `Claims` then returns no region for a target that is not actually crossed. Moving a wall re-runs `Targets` of the blocks near it, not of the model.

**Why coarse stages do not manufacture cycles.** Stage 1 and 2 queries are per parameter, per output group, per anchor and per instance, not per model. Cases that must work, each an engine test on the real kinds:

- A two-storey shell with stated tops, floors with `outline: auto`, and partitions with no stated top on both storeys: each floor's outline reads wall footprints and `Vertical`; each partition's `Top` reads the level or the roof above it; nothing reads back.
- Two rings with no tops, `wall lower on ground` and `wall upper on first`, with an automatic floor on each level and a roof on `upper`: `lower` stops at `first` by the level rule although the roof is over it; and the same with `wall upper on lower`.
- A one-storey wing with no stated top beside a two-storey house, and an attached garage with no height: each stops at the next level, and the upper floor's plan does not take them for walls of its storey (4.7 rule 1).
- A bay whose roof `joins` the main roof, with no top on the bay's walls: no member of the assembly counts as a cover over them.
- A wall with no stated top under a tray: the tray's outline is written; `Top(wall)` reads the tray's soffit.
- `roof r on [a, b] { shape: flat }` with `parapet on r`: the roof's layout reads `a` and `b`; the parapet reads the roof's outline.
- A dormer on a roof that is `on [a, b]`, with a window in the dormer's front wall.
- `parapet rim on tray2` with `edges: free` under a higher tray, with a glazing run standing 50 mm inside one edge of the slab and a taller wall rising past another: its path reads `LevelPlan`; both edges are taken (4.7); its height is its own.
- A stair pinned at its arrival: its layout (riser count, going, run) reads only levels, parameters and the `Top` of what it starts from; `Local` then reads the run; `wells` is a stage 2 output chosen by elevation.
- Model C's hung stair and its plinth: `stair plunge from plinth.top to living … { pin: top }` and `box plinth on bed at plunge.foot - (80cm, 1.2m)`. `Vertical(plinth)` reads `Top(bed)` and its own size; the stair's rise reads `Top(plinth)`; `Local(plinth)` reads the anchor `plunge.foot`, which reads the stair's `Local`. Nothing returns.
- `define pier` with a capstone (9.4), placed `against` a face with no stated height: its plan extent reads the plan halves of its members' placements and the plan components of their sizes, its `auto` height resolves under the slab above, and the shaft's `height: height - cap_t` reads the resolved value. A plan size computed from an automatic height (`size: (height / 4, …)`) is `E-CYCLE`, naming `height` and the plan extent, with the fix that states the height.
- `column c on ground at lobby.outline.center` and a counter `within kitchen.outline.inset(60cm)`: neither is read by `Rooms` (4.7).
- A `for` whose range reads a room's outline and whose body contains only boxes, in a model whose stair asks for walls: the loop is not expanded by that question.
- `for i in 0..hatch.count`: the name `hatch` resolves statically to a record; `Instances` reads `Output(hatch, …)`.
- Two sibling loops that both use `i`, each with a `let` of the same name.
- A window in a wall that is mitred to its neighbour: anchors are nominal (pre-join), so the window never waits for joints.
- A defined fixture placed `against` a face, and a group centred `on` a block (4.3).
- Model A's stair with `rail: auto`: `expand` reads only the stair's parameters; the rail children decide at stage 3 from the walls' nominal faces.
- A wing in a rotated group, and the same wing mirrored (4.2).
- A wall `along deck.outline` with `deck` automatic: `E-CYCLE`, naming `deck.outline` and the wall's path, with the fix.

### 3.3 Evaluation order, determinism and limits

Evaluation is demand-driven. The roots are `Check` of every live record, `Present` of every instance, `Body` of every body, and every `Let`, `Param` and `Require` record, requested in document order. A query runs at most once per revision. Results are pure functions of their inputs: no clocks, no random numbers, no iteration over hash maps (ordered maps only), `libm` for transcendental functions, a fixed order for every loop over cells and planes. The same document and catalogue version produce byte-identical models, scenes, proofs and drawings; this is a tested property.

Evaluation always terminates. The graph of which definition uses which kind must be acyclic; a cycle is `E-DEFINE-RECURSIVE` at import, printing the cycle. `let` functions cannot recurse. A `for` runs at most 100,000 iterations, instantiation nests at most 64 deep, a document yields at most 200,000 instances, and a chain of queries is at most 512 deep; each limit has its own diagnostic (`E-INSTANCE-LIMIT`, `E-DEPTH`) naming the record that hit it.

### 3.4 Incremental re-evaluation

Each memo entry stores its value, the diagnostics it emitted, a 128-bit fingerprint of both (truncated SHA-256 of the canonical encoding), the list of queries it read with the fingerprints it saw, and the revision at which it was last verified. `Engine::apply` and `Engine::reset` bump the revision and mark the touched inputs: `Field`, `Children`, `Name` (a rename changes paths, selectors and default labels) and `KindOf`. `reset` finds them by comparing the new document with the held one, record by record and field by field, by fingerprint; it is what a rebase, an undo that rebuilt the optimistic document, and a bare-mode reload all use, and it costs a pass over the records, not a re-evaluation. A later request for a query (a) returns immediately if verified at this revision; (b) otherwise verifies its recorded dependencies recursively and, if every fingerprint is unchanged, marks itself verified without running; (c) otherwise re-runs and, if its new fingerprint equals the old one, stops propagation there (early cutoff). Moving a window therefore re-runs that window, its host wall's solid and the body, and nothing else. Proofs and drawings are then recomputed from the new model as batch steps.

`Model.diags` is assembled from the memo entries reachable from the roots and sorted by the subject's position in the document, then query key, then code, so it does not depend on the order in which queries happened to be demanded. Because `Check` is a root for every live record, a type error in a record under a false `if` is reported however the record arrived. Required property (14): for random documents and random edit sequences, the incrementally maintained model, diagnostics included, equals the model evaluated from scratch.

The engine is budgeted at 3,000 lines; it is the one piece of infrastructure every kind depends on and is written and tested in the foundation stage, together with standard placement, the vertical rules of 4.5 and defined kinds (15.2).

### 3.5 Failure semantics and diagnostics

A query that cannot produce a value returns `Blocked { cause }`, where `cause` identifies one diagnostic. A query that reads a blocked value is blocked with the same cause and adds a note, not a second error. One mistake therefore produces one error and a list of what it stopped.

Blocking does not spread through cuts and caps. A blocked claimant contributes no claim, and a blocked cap source leaves the block beneath it at its nominal top; in both cases the surviving block gets the note `N-DEGRADED` and is drawn, so one bad parameter does not empty the window while its author iterates. The model still fails (E1).

| Situation | Diagnostic | Behaviour |
|---|---|---|
| Parameter cycle | `E-CYCLE`, printed in a canonical rotation (smallest query key first) as names: `up.at → up.run → up.at`; when a layout query of 3.2 is on the cycle, the fix its row names | the queries on the cycle are blocked; queries that merely led into it get a note |
| Dangling reference (target deleted) | one `E-REF-DANGLING` per missing target, naming it as last known and the change that last touched its deleted flag (2.6), with every referrer as a note and a `Restore` fix | the referring parameters are blocked |
| Reference to an absent instance | `E-REF-ABSENT` | blocked |
| Value outside the hard range | `E-RANGE` with the range and the value | the parameter is blocked; never clamped silently |
| Value outside the soft range | `W-RANGE-UNUSUAL` | evaluation continues |
| Type or dimension mismatch | `E-TYPE`, `E-UNIT-MISSING`, `E-TYPE-ELEV` (an `Elev` where a `Length` is needed, or two elevations added) | blocked |
| Ambiguous or unknown anchor | `E-ANCHOR`, listing the candidates with their labels | blocked |
| Kind cannot solve (stair does not fit, roof part never meets its host) | kind-specific code with the numbers and the options | block is blocked |
| A kind method panics | caught at the query boundary: `E-INTERNAL` with the kind and query; the memo entries of that query are discarded | block is blocked; the process continues. On targets without unwinding (WebAssembly) the process reports the same diagnostic and aborts the evaluation |

A blocked block contributes no geometry, is listed in every report, and fails obligation E1 (12.3), so a model with a blocked block can never be accepted. `require expr, "message"` statements (9.2) are evaluated at the latest stage their expression reads and produce `E-REQUIRE` with the message and the values of the names in the expression.

---

## 4. Composition

### 4.1 Levels and storeys

`level ground at 0` declares a named elevation, the top of the structural floor of a storey. `at` on a level is its height above the project datum (or an elevation: `at ground + 1.4m`); this is the one kind where `at` is not a plan position. A level's name is an `Elev` value, so `loft + 90cm` is an elevation. `storey: false` makes a level a bare datum that gets no floor plan.

The **storey** of a level is the range from its elevation up to the next storey level (the top of the model for the highest). The storey is a label, not a filter on geometry:

- A block belongs to **every storey its vertical extent meets** by more than `MIN_FEATURE`. A wall that spans two storeys is in both; a chimney in all it passes.
- A floor belongs to the storey of the level it is `on`, although its slab hangs below that level. A floor on a datum that is not a storey (a terrace 300 mm down) belongs to the storey whose level is nearest above its top.
- A hosted block belongs to the one storey that contains its sill or threshold, whatever its host spans.
- A block wholly below the lowest storey level (a plinth in a stream bed, a hung stair's foot) belongs to the lowest storey.

The storey decides three things: the `level` column of schedules, the `storey()` selector, and the plan on which a hosted block's symbol and tag appear. **What a plan shows is geometric** (13.2): every cell the cut plane crosses is cut, whatever storey its block is listed under. The plan cut height is `cut`, 1.2 m (4 ft) above the level unless the author sets it; it is never moved automatically.

### 4.2 Frames, relation clauses and mirroring

A block statement is `kind name clauses { parameters }`. Clauses are parameters written as phrases; each kind's schema says which it accepts.

| Clause | Meaning | Geometry effect | Obligation added |
|---|---|---|---|
| `on X` | stands on level X, on the top of block X, or on a sloped face X | base elevation from X; coordinates are read in X's frame. On a kind that takes its elevation elsewhere (stair, roof with a written outline, space, section, group) `on B` supplies the frame only | support and contact with X when X is a block |
| `in X` | hosted in face X. A block may be named in place of a face only when it has a single segment: its right-of-travel face is meant, and a door reports the room it opens into (`N-DOOR-SIDE`). Otherwise `E-ANCHOR` lists the faces | positioned in the face frame; a bounded void is claimed on the host | hosting (H1) and contact |
| `against X` | back (or a side) flush with vertical face X | plan position and heading from the face | contact with X |
| `at P` | position: a point, or a position on the face named by `in`, `against` or a `from` face | | |
| `along PATH` | follows a path | | |
| `from A to B` | spans two elevations (stair, column) or two points or faces (wall, glazing, railing, beam) | | exact butt joint at an end given as a face |
| `through X, Y` | passes through the listed blocks, in addition to the automatic ones (4.5) | a void in each, bounded to this block's extent | contact with each |
| `under X` | top follows the underside of X | this block is capped by X's cover | contact with X |
| `joins X` | part of X's roof assembly | 6.5 | envelope closure |
| `within R` | must fit inside region R | the kind solves inside R | fit |
| `facing D` | heading, as a direction: a compass word or `toward(point)` | | |
| `rotated A` | heading, as an angle counter-clockwise from the context's axes; not together with `facing` | | |
| `of X` | the subject of an annotation or view | | |

**The own frame.** Every placed block has one: a plan origin, a heading and a base elevation. For every kind, local **+x is across** (to the block's right), **+y is forward** (front to back is the block's depth), **+z is up**. A size is therefore always written `(across, depth, up)`, `rect(w, d)` is `w` across and `d` deep, and the parameter named `width` is always along x and `depth` along y. The catalogue states each kind's origin: the low corner of a box (or its centre, `origin: center`), the centre of a chimney or column, the centre of a stair's first riser. The heading is given in one of two ways. `facing D` turns the block's +y, its front (the edge `rect` labels `north`), toward `D`: for a fixture the way its front looks, for a stair the direction of ascent, for a view the direction it looks. `rotated A` turns the own axes by the angle `A`, counter-clockwise from the context's: `facing north` is `rotated 0`, `facing west` is `rotated 90deg`. The default is no turn. Giving both is `E-PARAM-BOTH`, and an angle given to `facing` is `E-TYPE` with the fix `rotated`, because "facing 30 degrees" does not say which axis is meant. A kind that follows a path (wall, glazing, railing, parapet, beam) has no heading and no `at` of its own (on these `at` is only the position on a `from` face, 4.3): its own frame is the context frame moved to the first point of its path.

**The context frame** is where a block's **position** is read: the tuples of `at`, `from` and `to`, and the as-written vertices of an `along` path.

| The block is | Its context frame |
|---|---|
| `in F` or `against F` | the face frame of `F` (4.3) |
| `on F`, with `F` a sloped face | the face frame of `F`, with the block's +z along the face normal and +y up the slope |
| `on B`, with `B` a block | `B`'s own frame, raised to `B.top` |
| `on L`, with `L` a level, or not placed on anything | the own frame of the enclosing `group` or defined instance, else the world. A level supplies an elevation and nothing else |
| any of the above, with the field `datum: B` | `B`'s own frame, in plan only: tuples are measured from `B`'s origin and turn with `B`, while elevation and support still come from `on` |

**A block's own shape is read in its own frame.** The fields that say what the block is (`outline`, `holes`, `profile`, `shape`, and the `profile` of an opening) are read in the block's own frame: the context frame moved to `at` and turned by the heading. So `floor tray1 on living at (-1m, -5m) { outline: rect(15m, 10m) }` is a slab whose south-west corner and origin are at (−1, −5), and turning the floor turns its outline. The spelling `floor tray1 on living { outline: rect(15m, 10m, at: (-1m, -5m)) }` builds the same cells and the same `sw` anchor; the two differ only in where the block's origin is, which is what `tray1.at(x, y)` and every block placed `on tray1` measure from. The first is the form for anything other blocks stand on. Vertices that are points already (an anchor, `world(…)`) are moved by neither frame (2.2). Required test: both spellings give equal cells and the origins stated here.

So `(2m, 3m)` under `on ground` is a plan position in the enclosing group (the world, at top level); under `on tray1` it is measured from `tray1`'s origin and follows `tray1` when that moves or turns; under `in shell.south` it is 2 m along and 3 m up that face. Groups compose: a wall `on ground` inside `group wing at (8m, 2m) rotated 30deg` is rotated with the group, because the level contributes only z. World coordinates are spelled `world(x, y)`. A position relative to another block is written with its anchors or its frame, `at plinth.sw + (20cm, 20cm)` or `at tray1.at(5.2m, 6m)`, and the offset is read along that block's axes (2.2), so everything measured from `tray1` turns with it. A stair, a space, a section or a roof outline that should be measured from a tray says `on tray1` and writes plain tuples; a wall on an upper level that should be measured from the same tray says `datum: tray1`.

When a block's elevation comes from `on`, `from … to` or `base`, a point given to `at` contributes its plan position only, and a z written in that `at` is ignored with `W-AT-Z`. A block with none of the three stands at the datum, elevation 0, and a document with no `level` has one implicit storey there. A block `on B` with no `at` is centred on `B`'s plan bounds; when that centre does not lie on `B`'s footprint (a ring of walls) it is `E-ON-NOWHERE`, which asks for an `at`. A block placed by a tuple `on B` that lands outside `B`'s plan bounds, when `B`'s own origin is outside them too (a terrain whose outline was written with `rect(…, at:)`), draws `W-ON-OUTSIDE` with the fix `B.sw + (…)`. A support whose top is not level (a capped wall, a roof) cannot be stood on by name: `E-ON-UNEVEN` asks for a face.

**On a sloped face.** `on attic.south at (3m, 50%)` stands a block on a roof plane: its origin at the face position, its base in the plane. It claims no void and owes a contact with the roof. This is how a solar panel, a vent, a snow guard or a chimney pot is mounted. It is accepted for generic solids.

**Tilt.** `tilt` (about the own x axis, raising the front) and `roll` (about the own y axis) exist on generic solids (8.3) and are applied in the order heading, tilt, roll. A group or a defined instance does not take them in this version (1.2): `E-TILT-MEMBER`. Walls, stairs, roofs and hosted blocks keep their invariants by standing plumb.

**Mirroring.** A `group` and an instance of a defined kind take `mirror: x | y`, which reflects everything inside across the plane x = 0 (or y = 0) of that frame. `mirror` is a parameter and may be an expression; an instance is **mirrored** when an odd number of the mirrors above it on its instantiation path evaluate to a reflection. A mirrored instance has a **reflected own frame**: `Placed.frame` is left-handed and `Placed.mirrored` is set. No kind implements mirroring, because of three rules:

1. **Kinds build through their frame.** A kind makes its cells from points and planes mapped through `Placed.frame`, and never from a cross product of frame axes. A reflection maps a half-space to a half-space, so the cells of a mirrored block are exactly the mirror image, and a skin extracted from cells always faces outward.
2. **What crosses a block boundary is in proper world terms.** `Cx::param` returns points and paths in the world; a path that passed through a mirror is also reversed, so its outside is still on the right of travel and a closed path is still counter-clockwise, and labels stay with their edges (the `east` edge of a mirrored rectangle lies on its west). Anchors of a mirrored block are ordinary right-handed face frames, computed from the reflected geometry.
3. **A mirrored guest reads its position from the reflected end, when its host is mirrored with it.** For a block placed `in` or `against` a face, compare the mirrors above the guest with the mirrors above the host. If they are the same mirrors and their number is odd, `left` and `right`, `start` and `end` exchange (4.3), and so does `side`: a door hinged `left` at `left(1m)` in the original is the exact mirror image in the copy, and schedules report enum values flagged `handed` (`hinge`, `turn`) swapped. If the guest is under a mirror its host is not under, the reflection of its position need not lie on the host at all: `E-MIRROR-HOST` asks for the guest to be declared outside the mirrored group or the host inside it. A guest outside the mirror that is hosted in a mirrored block sees only ordinary anchors and needs no rule.

Required test: every built-in kind, placed in a mirrored group, yields cells equal to the reflection of the unmirrored cells, and passes G4 (12.3).

### 4.3 Anchors, positions and snapping

**Standard members.** Every physical block has the values `base` and `top` (elevations of its nominal extent) and `height`, and these anchors:

| Anchor | Is |
|---|---|
| `top_face`, `bottom_face` | the nominal top and underside |
| a face per plan edge, by label | for kinds with an outline or path (`shell.south`, `tray1.west`, `ledge.south`); on a path kind the face named by the label is the one on the **right of travel** (the outside of a counter-clockwise outline) and `<label>.inside` is the other. An inside face runs between the inside corners of the path's own vertices, so a position on it is measured from the room's corner, not from the outside of the wall |
| `front`, `back`, `left`, `right` | the four sides of a kind with a rectangular extent (box, chimney, column, a defined instance): `front` is the +y side, `right` the +x side. A one-segment wall has `right` and `left` (of travel) |
| `<label>.start`, `<label>.end` | the vertices of an edge; `start` and `end` of an open path |
| `sw`, `se`, `ne`, `nw`, `center` | the corners and centre of the plan bounding box in the block's own frame, at its base (`sw` is the low-x, low-y corner). On a rectangle they are its vertices |

Kinds add their own (8). Anchors are **nominal**: they are computed from parameters and placement and ignore joins, voids and caps. A face anchor's `extent` is for positioning; what bounds a void in the face is the built host (4.4).

**The face frame.** Every face anchor uses one convention: origin at the bottom-left corner as seen from outside, x running left to right, y up the face, z out toward the viewer. An elevation drawing of a face is its frame.

**Naming edges.** A path's edges carry labels. Constructors label what they build: `rect` gives `south`, `east`, `north`, `west`; `wing` gives `near`, `outer`, `far`; `regular` and `circle` give `f0`, `f1`, … counter-clockwise from +x; `poly`, `polyline` and `ell` take labels from the author (9.3). Anchors derived from an edge inherit its label, so `shell.south` is the south wall face and `attic.south` the roof plane over it. A compass word (one of the eight, 2.2) that is not a label resolves to the unique face whose outward normal lies within 22.5 degrees of that direction in the block's own frame (plan north is +Y; `document.north` only turns the north arrow). On a closed outline the candidates are the outside faces. On an open path they are **both** faces of every segment, so `drive_wall.west` on a wall drawn from south to north is the face that looks west whichever way the path was drawn, and its `.inside` is the other. If the word fits no face or more than one, `E-ANCHOR` lists the candidates; on an outline that carries no labels its fix writes labels into the path. When a kind uses only parts of an edge (a parapet with a gap in its west run), the parts are named in path order `west_1`, `west_2`. Index names (`e3`) are accepted and draw `W-EDGE-INDEX`, because inserting a vertex renumbers them; labels never renumber. The corner names, `center`, `start`, `end`, `inside`, `front`, `back`, `left`, `right` cannot be used as labels.

**Positions on a face** are `Pos` values, made by ordinary functions (9.3) and consumed by the `at` of a block placed `in` or `against` a face or spanning `from` a face, and by any parameter or function argument of type `Pos`:

| Expression | Meaning |
|---|---|
| `center` | the guest's centre at the middle of the face |
| a length `d` | the guest's centre `d` from the left end, seen from outside |
| `left(d)`, `right(d)` | the guest's nearer edge is `d` clear of that end, seen from outside |
| `start(d)`, `end(d)` | the same, from the start or end of the underlying path edge: independent of which side the face is seen from |
| `from(P, d)` | the guest's centre at the signed distance `d` along the face's x from the foot of point `P` on the face (negative: toward the left end, seen from outside): "3 ft from that corner", or bolsters two each side of a stair's foot |
| `spread(i, n)` | the guest's centre at `(i + ½)/n` of the face width, `i` from 0 |
| `bay(i)` | on a glazing face: the `i`-th bay from the left, `i` from 0 (4.4) |
| `pos + d`, `pos - d` | any of the above moved along the face |
| `(u, v)` | `u` is any of the above; `v` is the guest's centre up the face, a length or a percentage of the nominal face height |

**The guest** in these rows is, for a hosted block, its void (the rough opening, 8.6): `left(1m)` leaves 1 m of wall between the end of the face and the jamb, and dimension chains measure the same faces (13.7). For a block placed `against` a face it is the block's plan extent, and for a spanning block its thickness.

The vertical position of an opening is its `sill` (a `Height`, 4.4), so `at` on a wall face is normally a single coordinate; giving both a `v` and a `sill` is `E-PARAM-BOTH`. The mirror exchange of 4.2 rule 3 is applied where a `Pos` is consumed, so a `Pos` passed through a parameter behaves like one written in place.

**Three ways to snap.** `on` stands a block on top of another. `in` puts it into a face and cuts the hole (4.4). `against F` puts a free-standing block's **back** flush with a vertical face: its own +y points out of the face, its +x runs along the face from right to left as seen from outside (the block's own right, for someone standing with their back to the wall), and `at` is a position on the face as above (default `center`). A size therefore reads the same against a wall as anywhere else: `box counter against kitchen.north.inside { size: (2.4m, 60cm, 90cm) }` is 2.4 m along the wall and 600 mm out from it. `side: left | right` puts the block's own left or right side on the face instead, with +y along the face: left to right as seen from outside for `side: left`, right to left for `side: right`. That is how a stair runs along a wall. The base elevation still comes from `on`. A chimney against a wall, a counter against a partition, a stair against a wall, a bolster against a rock face and half-timber trim on a facade are all one statement and contain no coordinates.

**No kind implements `against` or centring.** The engine places a block from its nominal plan extent in its own frame (`PlanExtent`, 3.2). For a group or an instance of a defined kind that extent is the union of its children's plan extents, each carried through the child's `Local` frame, which is expressed relative to the instance and so never reads where the instance is. A child that is placed by a world point or relative to a block outside the instance is left out of the extent. This is why `cooker on ground against kitchen.north.inside at start(1.2m)` (9.4) is not a cycle.

**Spanning.** `from A to B` on a wall, glazing, railing or beam accepts points and faces:

| Ends | Result |
|---|---|
| point to point | the segment |
| point to face | ends at the foot of the perpendicular on the face |
| face to face, with `at` a position on the first face | starts there and runs along the first face's normal, in whichever sense reaches the second face; `E-SPAN-MISS` if neither does |
| `along polyline(A, …, B)` with `A` or `B` a face | the end leg runs from its neighbouring vertex to the foot of the perpendicular on the face |

An end given as a face is cut by that face's own plane, so the joint is exact by construction: `wall p on ground from shell.south.inside to shell.north.inside at start(3m)` is a partition, and `beam b from house.north to cliff.west at start(1m)` a trellis beam, with no thickness arithmetic. The face stays with the path (`Path2.ends`), so the joint, the closing edge of a roof over the path (6.3) and the opening behind a wing (4.6) read it and do not have to rediscover it. Other vertices of a path may be tuples or points, mixed freely (2.2).

### 4.4 Hosting

`window in shell.south at left(1m)` does three things. It places the window in the face frame. It issues a `Claim` on the wall with a bounded region: the opening profile extruded through the host and no further. It adds the obligations that the void lies in the host with the class's edge margins, clear of other voids, and that the guest fills its void (12.3 H1, G5). A void region is always bounded; a kind returning an unbounded region is an internal error. A window can therefore never cut the opposite wall of the same shell or the wall round the corner, and a skylight on a steep roof can never pierce the other slope.

Kinds never implement being cut. The engine computes the solid from the shell and the claims, so any block, including one from a `define`, can host.

**The vertical datum of a hosted block.** A `Length` given for `sill` or `head` is measured from the **base line of the host face** (the face frame's y = 0): the wall's base for a wall, the top of the sill wall for glazing that stands on one, the highest point of the seat for a wall seated on a roof (a dormer's walls, 6.7). An `Elev` is absolute. Defaults per class:

| Class | Default `sill` | Margins required of the host: sides, bottom, top |
|---|---|---|
| `door` | `auto`: the floor. That is the base of the host, or, when the host itself stands `on` another wall-like block, the base of the lowest block of that chain | 50 mm, 0, 50 mm |
| `window` | 900 mm [3 ft] above the face's base line | 50 mm, 50 mm, 50 mm |
| `skylight` | none (`at (u, v)`) | 100 mm all round, on the top surface and on the underside (6.8) |
| `opening` | 0 | 0, 0, 0: a full-height, full-width opening is legal |

Margins, and the widest gap allowed between a guest and its void, are data of the class (`ClassSpec.margins`, `ClassSpec.fill`), so a defined door has a door's. A percentage `v`, and `center` vertically, refer to the nominal face height. An `opening` with a written `profile` is placed by the profile's origin: `at` says where on the face that origin is.

**What bounds a void** depends on the host face (`Anchor.host`):

- **Slab host** (a wall or floor face). The void is the profile's planes plus the host's own two face planes. Along the face it must stay within the face segment it was placed in, with its side margins, so it cannot cross a corner, a mitre or the end of a wall. Vertically it is bounded by the **built** host, not by the nominal face height: a window in a gable wall may sit wholly above the wall's nominal top, in the part the roof's cap adds (Model A's west window), and what proves it legal is that host skin surrounds it by the margins on both faces.
- **Sloped host** (a roof plane): 6.8.
- **Framed host** (a `glazing` run). A guest replaces **whole bays**. Its position snaps to the mullion lines, and `at bay(2)` names the bay without counting widths. Its void runs between the facing faces of the two bounding mullions, so its rough width, unless given, is one bay less one mullion width. The claim (role `Bay`) removes every glass and rail cell of the host inside that void, from the guest's sill to the guest's head; the two mullions stay. Margins are zero: the mullions are the surround. Where the guest's head is below the glazing's head, the glazing builds a **transom** over it as part of its own envelope (it reads where its guests are, a stage 2 value): a rail at the guest's head and a pane above it. A door in a ribbon window is therefore never left with a hole over it. A definition written `in wall` of class `door` or `window` may be placed in a glazing run in the same way; `host.thickness` is then the mullion depth.

**A guest that reaches below its host** (a door in glazing that stands on a sill wall, whose default sill is the floor) also claims its void in each wall-like block of the support chain below, through that block's thickness, with role `Support`. That claim has no face and owes no H1: it is bounded by the guest's jamb planes and the support's own faces, and it is proved by disjointness, contact and volume like any passage. It is reported as `N-AUTO-CUT`.

### 4.5 Declared overlap, and the vertical rule

Two blocks may not share volume. There is no exemption and no "allow overlap" switch. An intended intersection is declared, and the declaration removes the shared volume from one side:

- `through X`: X loses this block's **passage** (a pocket or a hole). The passage is the block's shell, cell by cell. A kind made of thin members (glazing, railings: flagged `gross`, 2.3) passes as the convex hull of each run instead, so a window wall through a slab leaves a clean slot, not mullion-shaped holes. `clear: d` grows the passage by `d` on every side: a tree through a deck with 15 cm of air round it. Declared by the passing block; accepts a list. Declared targets are **in addition to** the automatic ones below.
- `cut_by X`: this block loses X's passage. The same relation declared from the other side, and the same kind of claim (role `CutBy`, issued by the engine for X on this block), so a solid is always its shell less the claims on it.
- `fuse: X`: this block and X form one **body**. Their cells are kept, the overlap is removed from the later block, internal faces vanish, and drawings show no joint. For monolithic construction such as a slab with its upturned parapet. The overlap is a recorded claim (role `Fuse`, the earlier block on the later), so its volume is conserved, reported and subject to `W-CUT-LARGE` like any other removal. Materials should match; a mismatch is `W-FUSE-MATERIAL`.
- `under X`: this block is built up to X. What that does depends on the block's **cap mode** (listed per kind in section 8). `Trim` kinds have a cross-section that does not change with height (wall, column, a vertical `extrude`, `box`, parapet, railing): the block is built tall and trimmed by X's cover, so a wall under a roof follows its slope. `Resolve` kinds (glazing, chimney, a profile `extrude`, a defined kind) have their top set to X's underside, which must be level over the block (`E-UNDER-SLOPED` otherwise), so a head rail or a cap is kept, not sawn off.

Each declaration adds a contact obligation: after cutting, the two must actually touch (with `clear`, the passing block must instead lie inside the hole). A chimney declared `through` a roof it misses fails.

**Fusion never hides a collision.** Blocks that form one body without a `fuse` declaration (the same-material members of one defined instance, 9.4; the members of a roof assembly, 6.5) are **concatenated**, never subtracted: their cells are put in one body as they are, coincident faces cancel in the skin, and obligation G2 then proves the members disjoint. Two members of a definition that run through each other are refuted exactly as two top-level blocks would be, with a witness naming both. An intended overlap inside a definition is declared with `fuse:` or `cut_by`, like anywhere else.

**Partial cover.** Where a trimmed block lies under the cover in plan it rises to the cover; where it runs out from under it, it keeps its own nominal top:

```
Shell = ( Tall ∩ ⋃ Cover )  ∪  ( Envelope \ prism( plan(⋃ Cover) ) )
```

`Tall` is the block's prism built to the highest point of the cover's underside over the block's footprint (`Soffit`, 3.2). A stone wall with a stated top that is declared `under` a slab it runs out past is therefore capped under the slab and keeps its own height beyond; `W-CAP-PARTIAL` reports it. Every physical kind offers a cover: by default the region below each cell of its envelope, so a hand-built roof made of `extrude` and `solid` blocks caps walls exactly as a `roof` does.

**The vertical rule.** What happens where a block meets a floor or roof above it is decided by the schema and the numbers, never by a guess about what the author meant. A **cover** is a floor or a roof (kinds flagged `covers`), however its outline was obtained.

1. **Only a kind with an automatic top takes part in automatic capping.** These are `wall` (`top`), `column` (`top`), `glazing` (`head`), a vertical `extrude` (`top`), and a defined kind that declares `param height: Length | auto = auto`; section 8 marks them. Their top parameter defaults to the word `auto`. A value written on the block, or supplied by a `defaults` block, is a stated top. Kinds whose height is a product size (parapet 900 mm, railing 1.0 m, a `box`, a door) have no automatic top: a parapet under a higher tray stays a parapet.
2. **`auto` resolves at stage 2 (`Top`), separately for each segment of a path kind, to the lowest of the candidates that exist:**
   - *A cover.* The underside of the lowest **counted** cover that lies over the block: over the whole centre line of the segment for a path kind, over the whole footprint otherwise, with its underside above the block's base. Roofs and floors are counted, with two exceptions. A cover that stands on this block, directly or through other blocks standing on it, is not, and neither is any other member of that cover's roof assembly (6.5): a roof never caps the walls it rests on, nor the walls of a wing that joins it. And for an enclosing member (wall, glazing, a mass that encloses) a floor whose outline is `auto` is not: that floor is fitted to the members (4.7), so it cannot also set their height. A `Trim` block takes the highest point of the underside over the segment as its nominal top and is trimmed to the cover at stage 3; a `Resolve` block takes the lowest point, and the underside must be level over it.
   - *A level.* For an enclosing member only: the next storey level above its base.
   - If neither exists: its base plus 2.7 m [9 ft].

   A cover that lies over only part of a segment (an eave that clips the end of a wing's wall, a tray that stops half way along a ribbon) sets no height. It still trims what rises into it (rule 3); for a `Resolve` block that would saw off its head, so a partial cover lower than the resolved head is `E-UNDER-PARTIAL`, with the fixes `head:` and splitting the run. When the segments of one block resolve to different tops, `W-CAP-PARTIAL` lists them by segment, with the fix that states the top.

   The choice is reported as `N-AUTO-UNDER` with the cover's name, or `N-AUTO-LEVEL` with the level's, and the resolved value is what `wall.top` and `glazing.head` return. So a ground-floor ring with no top stops at the level above although the roof two storeys up is over it, a one-storey wing beside a taller house stops at that level too, a partition on the top storey follows the roof over it, a column carries the slab over it, a pier on a stream bed rises to the tray above it and not to a datum it happens to pass, and none of them needs a number. A wall meant to be two storeys tall states its top.
3. **A top that crosses a cover it was not resolved to** (a stated top, or an `auto` top set by a level or by a lower cover) is settled by where it ends. Above the cover's top surface: the block passes through, and the cover loses the block's passage (`N-AUTO-CUT`, with the volume). At or below the top surface: the block stops under the cover, trimmed to its underside (`N-AUTO-UNDER`). A tower wall with `top: third + 2.3m` therefore cuts through the trays it passes, a wall with `top: second` under a tray whose top is at `second` ends at the tray's underside, and a partition with no top under an automatic floor has the level as its nominal top and the floor's underside as its built one.
4. **A wall also follows any roof that is `on` it** (6.6): its nominal top stays where it was stated or resolved, and its shell rises to the roof's underside.
5. **A beam that bears** into a face of a building block (`bear` > 0, 8.2) claims its own pocket in the block that owns the face (role `Pocket`, `N-AUTO-CUT`). Into a site block it needs none: rule 6 seats it.
6. **Site blocks yield, and that is the only rule between a site block and a building block.** A `terrain` or `water` block loses the passage of every building block that enters it (role `Seat`, `N-SEATED`, with volume), and above every floor that is seated in it the room volume as well (role `Headspace`): the prism of the floor's outline up to the next storey level (2.7 m where there is none). A floor set into a hillside is therefore not left with rock lying on it. Among site blocks water yields to terrain, and otherwise the later yields to the earlier, terrain to terrain and water to water, so stacked ledges, a stream, a fall and a pool need no tiling by hand. Automatic capping and passing never apply to a site block: terrain is not a cover and is never stopped under one. A site block that names a building block in `through` or `cut_by` reverses the direction for that pair (a boulder through a floor), and is then an obstacle in the rooms of the storeys it enters (4.7).

**The one opt-out** is the base parameter `automatic: all | under | through | none` (default `all`). `under` keeps automatic capping and switches off automatic passing (the passing half of rule 3, and rule 5); `through` keeps passing and switches off capping (rules 2 to 4: an `auto` top then resolves by the level or the default height alone); `none` switches off both. The `through` and `under` clauses are always lists of declared targets and never switches. Each opt-out is listed in the proof report. Kind-defined targets are automatic in the same sense: a stair claims a well in each floor it rises through; a dormer claims its opening in its host roof.

**Order of removal.** The claims on one target are applied, and credited in the report, in a fixed order: hosted voids (openings, bays, niches), then declared claims (`through`, `cut_by`, `fuse`, and kind-defined wells and dormer openings), then automatic ones, each group in the document order of the claimants. A later claim is clipped by the earlier ones, so no volume is counted twice: a flue declared `through` a floor inside a stair well removes only what the well left. An automatic passage that removes nothing after clipping (a column that rises through a hole already there) creates no relation and owes no contact; it is listed as `N-AUTO-CLEAR`, so the report still says the block passes.

`orbit check --strict` makes every automatic target an error until it is written out, and `orbit fix` writes them. Every removal, declared or automatic, is listed in the proof report with its volume and its share of the target, and a removal above half of the target's shell is `W-CUT-LARGE`. Any other overlap is a collision and fails verification (12); the collision report's hints include `under` when the two blocks are stacked.

### 4.6 Walls: paths, joins, wings

A wall follows a path at a `thickness`, with `justify: outside | center | inside | left | right`. Under `outside` the path is the wall's outer face line (the right of travel) and the body lies to its left; `inside` is the reverse. `left` and `right` say directly on which side of the direction of travel the body lies, for an open path whose "outside" the author would otherwise have to work out. The default is `outside` for a closed path, a wing and a parapet, `center` otherwise. Each segment's nominal faces are the two offset lines of its path edge. An open path whose ends lie within one wall thickness of each other draws `W-PATH-OPEN`.

**Members and their footprints.** A wall, and each block that behaves as a wall in plan (`glazing`, `parapet`, `railing`), publishes a `PlanMember` at stage 2 (2.7): per segment its path edge, the two face offsets, its nominal footprint strip and its vertical range. A mass declared `plan: encloses` or `plan: divider` (8.3) publishes one whose strips are the convex pieces of its footprint. A member is computed from the block's own parameters, placement and `Vertical` (3.2) alone. Floors, rooms, roofs, parapets and stairs read members; nothing a member reads depends on another member, which is what keeps the layouts of 4.7 and 6.3 free of cycles (3.2).

**Joints.** How wall ends are cut is a stage 3 fact, per member (`Joints`, 2.7), computed from the member's own `PlanMember` and those of the members near it, and read only by the member's own envelope. A member end **meets** another member when its path end lies within `T_SNAP` (10 mm) of that member's nominal footprint, or when the end was given as a face (4.3). An end between 10 mm and one thickness away draws `W-WALL-NEAR`; the fix is `to <face>`, or, when the gap equals the wall's own thickness, the other `justify`. One rule decides every junction, for any number of members and any heights:

1. **Bands.** At a junction point, the heights at which some member starts or stops divide the vertical range into bands. The rule below is applied per band, to the members present in it by more than `MIN_FEATURE`. A partition on the upper level therefore butts a two-storey shell only over its own height, a tall glazing shaft meets a one-storey wall and then a sill wall with a different end plane in each band, and two walls that never share a height never cut each other.
2. **Order.** The members present are ordered by thickness (greater first), then height, then document order; `glazing`, `parapet` and `railing` always come after every wall, in that order among themselves.
3. **The first member runs through.** If the junction is a vertex of its own path, its two segments **mitre**: the mitre plane is the vertical plane through the intersection of the two outer face lines and the intersection of the two inner face lines, defined for every justification and angle (below 1 degree of turn it is perpendicular to the path, which is also the joint of two collinear segments). If two different members of equal rank end at the point (equal thickness and top), they mitre in the same way; two glazing runs that meet so form the corner one run would form by turning, with or without a post as `corner_posts` says.
4. **Every other member butts** the faces already present, in order: its end plane is the face plane of the member it reaches, the same plane value, so the contact is exact. A member that crosses a member of higher rank is split in two by that member's two faces. Collinear members of unequal thickness meeting end to end fall under this rule: the thinner butts the end of the thicker.

Each segment between two junction planes, in each band, is one convex cell. Joins are part of the envelope; nothing about them is authored. A crossing (as opposed to a corner or a T) is reported as `N-WALL-CROSS` and listed in the proof report with the volume the crossed member lost, so a wall drawn through another by mistake is visible to the golden gate (12.6).

**Glazing bays** are laid out at stage 2 from the nominal run (the path edge between its own vertices): `n = max(1, round(L / bays))` equal bays of width `L / n`. That count and width are the values `ribbon.bay_count` and `ribbon.bay`, and they fix the mullion lines that guests snap to (4.4). A joint that trims the run's end at stage 3 shortens the end pane; it never re-equalises the run.

**Per-edge overrides.** `edges: { north: { top: 2.4m }, west: { thickness: 30cm } }` changes one segment. Unequal segment tops are how a saltbox or a shed's high wall is described (6.2).

**Wings.** `wing(face, at, width, depth)` returns an open three-segment path that leaves a host face at the position `at` (any `Pos` of 4.3), projects `depth` and returns: a bay, a cross-gable front, an attached garage. Both its ends lie on the face and say so (`Path2.ends`). Its edges are labelled `near`, `outer` and `far` (`near` is the side nearer the left end of the face, seen from outside), so a wing's faces have names in any orientation; compass words work as on any path. `width` and `depth` are measured to the outer faces, and a wall along a wing path is justified `outside`. `angle: a` (default 90deg) is the angle the two sides make with the face: below 90 degrees the wing is a canted bay whose outer edge is `width − 2·depth / tan(a)` long, `E-RANGE` when that is not positive. It T-joins the host wall. By default (`attach: open`) it also generates an `opening` in the host wall between the inside faces of its side walls, **over the height the two walls share**: from the floor to the wing wall's nominal top when that is below the host's, and through the host's whole built height, cap included, when it is not. A one-storey bay on a two-storey wall opens the lower storey only, and the host wall above the opening closes the gap up to the main eave; a cross gable as tall as its host opens the full height, so the wing is one room with the house and one attic with its roof. `attach: closed` keeps the host wall (a garage). The wing's roof is a statement of its own: a part that `joins` the host's roof when the two plates are equal (6.4), otherwise a roof of its own that abuts the host wall (6.3).

### 4.7 Floors, parapets and rooms

**Floors.** A floor's top is at its level; `thickness` (default 250 mm) goes down. `outline:` is a closed path in the floor's own frame, optionally with `holes`. With `outline: auto`, the default, the floor is fitted to the walls round it by the level's plan (`LevelPlan`, 2.7), from member footprints alone:

1. **The enclosing set.** Take the footprint strips of every enclosing member (`PlanRole::Encloses`: walls, glazing, and masses declared `plan: encloses`) that **reaches** the floor: its base is below the floor's top, and either its top is stated and at or above the floor's underside, or its top is `auto` and no storey level lies between its base and the floor's level. The second test is the level rule of 4.5: an automatic top never rises past the next storey level, so a one-storey wing with no stated height is not taken for a wall of the storey above. A strip end within `T_SNAP` of another strip is extended to that strip's far face, so corners between separate walls close. Footprint under an `opening` that reaches the floor is not a barrier, so a floor runs through the mouth of an open wing.
2. **Regions.** The enclosed regions are the plan regions that cannot be reached from outside without crossing a strip, computed in two dimensions (`Region2`, 5.3).
3. **Bounding or covered.** A member segment with a stated top, and every mass, bounds the floor: the floor fits against its face. A member segment with `top: auto` bounds the floor when the outside lies on its other side, and is **covered** by the floor when enclosed region lies on both sides: the floor runs over it and trims it to its underside (4.5 rule 3). So an exterior wall bounds the floor at its head and a partition stops under the floor above it, with no top written on either. A tall interior wall that should divide a floor states its top.
4. **If no member reaches the floor from below** (the lowest floor): the regions enclosed by the **outer** faces of the members that stand on the level. A slab on grade therefore extends under the walls that stand on it, including wings and garages.
5. **Which regions a floor takes.** An automatic floor with an `at` takes the one region that contains that point. An automatic floor with no `at` takes every region of its level that no other floor takes by `at` or covers with a written outline. Two automatic floors with no `at` on one level are `E-FLOOR-DUP`, naming both, with the fix that gives each an `at` (a garage slab with its own `drop` beside the main slab). A floor left with no region is `E-FLOOR-OUTLINE`, naming the members that fall short of the level and by how much, or the gap through which the region leaks, with the fix `outline:`.

Upper floors are attached to the walls that bound them by side contact. An automatic outline is a stage 2 output that other blocks may read (`deck.outline`), except to draw the walls that define it (3.2).

**Parapets.** `parapet on tray2` runs an upstand round the slab's free edges and fuses it with the slab. `edges: free` (the default) means every part of the outline that is not **taken**, in sub-ranges where needed. A part is taken when the strip of an enclosing member whose vertical range crosses the parapet's own lies on it or within `T_SNAP` of it, on either side of the edge: a wall standing on the slab's edge, a glazing run just inside it, a taller wall rising past it outside. `edges: [west, south]` names whole edges, and `outline.edge(west, from: 0, to: 8m)` part of one. A parapet hosts `opening`s (a gap for steps is `opening in rim1.west at … { height: full }`), joins as a member that always butts (4.6), and keeps its own height whatever is above it (4.5 rule 1).

**Rooms.** The rooms of a level (`Rooms`, 2.7) are the plan regions closed by: the strips of every enclosing member; the strips of bounding members (`parapet`, `railing`, masses declared `plan: divider`, and defined kinds declared `as divider`, 9.4); the footprints of **obstacles**, which are the other physical building blocks of class `object`, and the site blocks that pass through a floor by declaration (4.5 rule 6), that pass through the band from 100 mm to 1 m above the floor (a chimney, a column, a boulder through the hearth); and `boundary` blocks (a line or path, no solid), which close an open plan where the author wants two rooms. Doors and windows are closed; an `opening` that reaches the floor is open, consistent with rule 1 above. A `space` is the room containing its seed point; `outline:` on the space states the region outright. An obstacle's footprint is never part of a room, so a chimney breast is not counted in the room's area. A space whose region reaches the outside is `E-SPACE-OPEN`, with the location of the leak (13.6).

**A block placed by a room is not part of that room's boundary.** `Rooms` leaves out every obstacle and bounding block whose own fields, the fields of the block that generates it, or the range or condition of a `for` or `if` round it, refer to a `space`, directly or through `let`s. This is decided from the source, before anything is evaluated, so `column c at lobby.outline.center` and a counter fitted `within kitchen.outline.inset(60cm)` are never cycles. Such a block does not shape the room's outline; its footprint is subtracted from the net area at stage 5 (`N-ROOM-FREE`, once per block). An enclosing member is never exempt: a wall placed by the room it encloses is a real cycle.

A space's `outline` is a stage 2 value, so other blocks can be placed by a room: `stair hall … within stairwell.outline`, `column c at lobby.outline.center`, `counter … within kitchen.outline.inset(60cm)`. Rooms never read stair wells (3.2); the net `area` of a space, with wells and floor holes subtracted, is a stage 5 output for drawings and `require`.

### 4.8 Defaults and materials

**Defaults.** A parameter's value is the first of: the field written on the block; the nearest `defaults <kind> { … }` that sets that parameter, searching the enclosing bodies innermost first (within one body the later `defaults` for a kind wins, parameter by parameter); the kind's default in the pinned catalogue version. `defaults` reach blocks generated by a kind's `expand` (a dormer's walls, a stair's rails) and stop at the boundary of a `define`, whose body is self-contained; a `defaults` block that for that reason reaches no block at all draws the note `N-DEFAULTS-BOUNDARY`. An expression in a `defaults` block is evaluated in the scope of the block that receives it.

Catalogue defaults that are lengths come in two sets, metric and imperial (a door is 900 by 2,100 mm, or 3 ft by 6 ft 8 in; a wall 200 mm, or 8 in). `document.module: metric | imperial` selects the set. It is written when the document is created (`orbit new --module imperial`; metric otherwise), is pinned with the catalogue version, and is never read from `units` or changed by any display option, so re-issuing a drawing set in the other unit system cannot move a wall. A document pins `catalog: N` (10.5). Without `catalog` the current catalogue applies and `W-CATALOG-UNPINNED` offers the fix that writes it. Without `module` the metric set applies and `W-MODULE-UNPINNED` offers the fix that writes it: `module: metric`, or `module: imperial` when every length literal in the file is in feet and inches.

**Materials.** `materials: { frame: cherokee, tread: stone }` sets parts by role; the roles of each kind are listed in the catalogue (`frame`, `leaf`, `glass`, `tread`, `stringer`, `rail`, `outside`, `inside`, …). `material:` sets the block's **primary** roles only. Each role is marked primary or secondary in the schema: `frame`, `leaf`, `core`, `slab`, `shell`, `tread`, `body` are primary; `glass`, `inside`, `outside`, `cap` are secondary and keep their defaults unless named in `materials`. So `window … { material: cherokee }` paints the frame and leaves the glass glass. In a `define`, each named block is a role and is primary unless its own `material:` is a transparent material.

---

## 5. Geometry kernel

### 5.1 Representation

```rust
pub struct ConvexRegion { pub planes: Vec<Plane> }   // the intersection of the half-spaces n·x <= d; may be unbounded
pub struct Cell {
    pub planes: Vec<Plane>,                      // H-representation: primary, never refitted
    pub verts: Vec<P3i>,                         // lattice vertices derived from the planes
    pub faces: Vec<CellFace>,                    // one per plane that has a face
    pub tag: CellTag,
    pub parent: u32,                             // the shell cell of its body that it was cut from (5.5 K6)
}
pub struct CellFace { pub plane: u16, pub ring: Vec<u16>, pub origin: FaceOrigin }  // ring counter-clockwise seen from outside
pub struct FaceOrigin { pub feature: u32, pub smooth: Option<u16>, pub finish: Option<MaterialId> }
pub struct CellTag { pub inst: InstId, pub part: u16, pub role: Sym, pub index: u32 }   // inst: the member block that built the cell
                                                 // (a rail, a dormer's wall, a member of a definition), never its ancestor.
                                                 // part: a group the kind defines, else 0: the run of a `gross` kind (4.5),
                                                 // the flight of a stair (7.7). E.g. role "tread", index 7
pub struct Solid { pub cells: Vec<Cell> }        // interiors pairwise disjoint
pub struct Region2 { pub pieces: Vec<Vec<[i64; 2]>> }   // the same idea in a plane: disjoint convex polygons
pub struct Skin { pub verts: Vec<P3i>, pub pieces: Vec<SkinPiece>, pub edges: Vec<SkinEdge> }   // welded vertices, by index
pub struct SkinPiece { pub ring: Vec<u32>, pub normal: V3, pub material: MaterialId, pub source: (u32, u16) }  // (cell, face)
pub enum EdgeClass { Crease, Smooth }            // Smooth: drawn only where it is a silhouette
pub struct SkinEdge { pub a: u32, pub b: u32, pub class: EdgeClass }
pub struct Body {
    pub id: InstId, pub members: Vec<InstId>,
    pub shell: Vec<Cell>,                        // the members' shells, concatenated: the body before anything was cut from it
    pub cells: Vec<Cell>,                        // the final cells
    pub dropped: Vec<Cell>,                      // slivers that were removed (5.3); normally empty
    pub skin: Skin,
}
pub enum Separation { Apart(Plane), Overlap { centre: V3, radius: f64 }, Undecided }
pub struct Contact { pub plane: Plane, pub ring: Vec<P3i>, pub area: f64 }
```

A solid is a finite set of convex cells with disjoint interiors. That is the only solid representation. A non-convex shape is several cells; a hole is the absence of cells. `Region2` is the same structure in two dimensions and is used for footprints, level plans and rooms. `FaceOrigin.smooth` marks faces that facet one curved surface (a column, an arch): edges between faces of one smooth group are drawn only where they are silhouettes. A `ConvexRegion` may be unbounded (a cover has no floor); it only ever clips or cuts cells, which are bounded. A `Claim`'s regions must be bounded, and the engine rejects one that is not.

A body keeps three sets of cells: its shell, its final cells, and whatever was dropped. With the removed cells recorded on each claim (`ClaimInfo.removed`, 2.7), every shell cell is tiled exactly by its children, which is what lets the checker re-derive that nothing was lost (12.3 G5) without trusting any volume the engine reports.

### 5.2 Numeric model and tolerance policy

1. **Construct in `f64`, store on the lattice.** Every vertex coordinate is an integer multiple of `RES`. Planes are the primary data; a vertex is the snapped intersection of three of its cell's planes and may lie up to 0.87 `RES` from them. Planes are never recomputed from snapped vertices, so error does not accumulate through chains of operations (measured worst case over 3,000 sequential cuts: 1.63 `RES`; the budget below allows 2).
2. **One point per vertex.** A new vertex is computed by one function, `meet(p, q, r)`, of three planes taken in a canonical order (sorted by the bit patterns of their coefficients), so every cell that makes a vertex from the same three planes gets the same lattice point, in whatever order its operations ran. A vertex that a later plane passes within `T_ON` (3 `RES`) of is *on* that plane and stays where it is; it is never recomputed. Cells that reach one geometric vertex through different planes (a wall cell and a roof cell at an eave corner) can still differ by a lattice step or two, so every body is **welded** before its skin is taken (5.4): vertices within `T_ON` of each other become one.
3. **The budget.** The constants of 2.1 are chosen so that each stage's error fits inside the next stage's tolerance, with room to spare:

   | Quantity | Bound | Why |
   |---|---|---|
   | a vertex from its own three planes, after cuts | 2 `RES` | rule 1 |
   | a vertex from any plane it was classified as on | `T_ON` = 3 `RES` | rule 2: a later plane within `T_ON` adopts the vertex where it is |
   | a vertex moved by welding | √3 · 2·`T_ON` = 10.4 `RES` | a weld cluster is at most 2·`T_ON` wide in each coordinate (5.4) |
   | a welded vertex from each plane it lies on | 3 + 10.4 = 13.4 `RES`, within `T_VTX` = 16 `RES` | the sum of the two rows above; `T_VTX` is the bound of G1 |
   | a welded vertex from the line of an edge it lies on, or from a coplanar face of a neighbouring cell | `T_IN` = 32 `RES` = 2·`T_VTX` | both ends are welded vertices |
   | two cells of different bodies in exact contact, apparent overlap | 2·`T_VTX` = 32 `RES` = `TOL` / 2 | each side is within `T_VTX` of the common plane; C1 accepts up to `TOL`, so a body at the limit of G1 is still decided |
   | the undecided band between contact and collision | `TOL` to `T_SEP` (64 to 256 `RES`) | kernel output cannot land in it: exact contact shows at most `TOL` / 2 |
   | the thinnest cell | `MIN_FEATURE` = 1024 `RES` | four times `T_SEP`, so a collision witness ball always fits in a real overlap of two cells |

   Each row is a kernel test at its limit, on oblique inputs, with welding and with vertices of two bodies. One of them is the case that sets `T_ON`: a vertex 3 `RES` off a cut plane, adopted by it, inside a weld cluster of full width, which must still pass G1.
4. **Three bands.** Within `T_ON` two things are the same thing. Beyond `MIN_FEATURE` they are distinct and every operation keeps them distinct. Between the two, a cell is never produced (a thinner piece is a sliver, 5.3), but two different blocks may legitimately sit that close: a 0.5 mm gap between two blocks is a gap, and a 0.5 mm overlap is a collision.
5. **Signs.** Tests of a point against a plane of a cell, and every in-plane test, are evaluated in `f64` against a stated tolerance; none relies on lattice points being exactly collinear or coplanar, because points snapped to a lattice on an oblique line never are (a window sill in a wall turned 30 degrees in plan is exactly collinear with its ends in none of 20,000 trials). Exact `i128` arithmetic is used only where the inputs are exactly representable: comparing lattice points for identity, and orienting 2D paths whose vertices are lattice points.
6. **What proven means.** A certificate inequality such as `n·v − d <= TOL` is evaluated in `f64` and accepted only with the margin `FP_BOUND` (1e-9 m). For unit `n` and `|v| <= WORLD_MAX` the rounding error of the evaluation is below 1.3e-11 m, so an accepted inequality is true of the real numbers the stored values denote. The theorem is about the stored, rendered, drawn coordinates, with the tolerance written in it.

| Predicate | Test | Where |
|---|---|---|
| vertex on a plane | `abs(n·v − d) <= T_ON` | every kernel classification, before welding |
| same vertex | Chebyshev distance `<= T_ON` | welding |
| welded vertex on its plane | `abs(n·v − d) <= T_VTX` | G1 |
| skin vertex on its piece's plane | `abs(n·v − d) <= T_IN` | G4: a conforming vertex (5.4 step 4) comes from a neighbouring piece, whose plane may differ by a coplanarity allowance |
| coplanar faces | normals parallel or opposite within 1e-9, offsets within `T_ON` | skin grouping |
| point on a segment | within `T_IN` of the segment's line, measured in 3D, and more than `T_IN` inside both ends along it | conforming, covers |
| polygon convex; point inside a polygon; polygon inside a polygon | true after moving each edge line outward by `T_IN` | G4, covers |
| polygons disjoint | true after moving each edge line inward by `T_IN` | G4, void against void |
| a set of polygons covers a polygon | the uncovered area is at most the polygon's perimeter times `T_IN` | every Cover certificate (12.3) |
| sliver | width below `MIN_FEATURE` along some plane normal of the cell | every split |
| contact, in proofs | for a unit direction `n`: `max over A of n·v − min over B of n·v <= TOL` | C1, C2 |
| a contact polygon | its vertices within `TOL` of a face plane of each cell, and inside both face rings by the tolerant test | C2, S1, F3 |
| collision, in proofs | a ball of radius `T_SEP / 2` inside both cells | C1 |
| certificate inequality | holds with `FP_BOUND` to spare | the checker |

The 2D frame of a plane is fixed by its normal alone: `x` is the horizontal direction `ẑ × n` normalised (world +X for a horizontal plane), `y = n × x`. Plan tests drop the z coordinate.

All geometry is built directly in world coordinates. There is no rigid-transform operation on cells, because re-deriving vertices after a transform could separate vertices that neighbours share. A `Shape` value (9.3) stays a construction tree, with any `Placed` frames composed symbolically, until the block that owns it evaluates it in its world frame.

### 5.3 Operations and contracts

Every operation is total: it returns a valid result or a typed error, never panics, and preserves the invariants of 5.5.

| Operation | Contract |
|---|---|
| `Cell::from_planes(&[Plane]) -> Option<Cell>` | Clips the world box by each plane in turn. Returns the bounded polytope with redundant planes removed, or `None` if empty or thinner than `MIN_FEATURE`. |
| `Cell::split(&self, &Plane) -> (Option<Cell>, Option<Cell>)` | Returns the parts below and above. If every vertex is on or below, returns the cell unchanged as "below" (no new geometry). New vertices follow rule 2. The two children share the cut plane with opposite normals and inherit `parent`. A child thinner than `MIN_FEATURE` is returned flagged as a sliver. |
| `Solid::prism(&Path2, z0, z1) -> Result<Solid, PathError>` | The path's region, holes removed, decomposed into convex pieces, one cell per piece. |
| `Solid::from_shape(&ShapeExpr, &Frame) -> Result<Solid, ShapeError>` | Evaluates a construction tree in a world frame, using the operations below. |
| `Solid::clip(&self, &ConvexRegion) -> Solid` | Intersection with a convex region: each cell is split by each plane, keeping the inside. |
| `Solid::subtract_region(&self, &ConvexRegion) -> (Solid, Solid)` | Peel: for each cell, split by the region's planes in order; each outside piece is kept, the inside remainder continues. Returns (kept, removed). The pieces are disjoint by construction and tile the input. Slivers follow the rule below. |
| `Solid::subtract(&self, &Solid) -> (Solid, Solid)` | `subtract_region` for each cell of the argument, pruned by bounding boxes. |
| `Solid::union(a, b) -> Solid` | `a` plus `b.subtract(a)`. Used inside one block's own construction (a `solid`'s shape tree); never between blocks (4.5). |
| `Solid::intersect(a, b) -> Solid` | The union over cell pairs of `clip`. |
| `Solid::section(&self, &Plane) -> Region2` | The polygons `cell ∩ plane`, in the plane's 2D frame, for areas. Half-open rule: a cell contributes only if it extends above the plane by more than `T_ON`, so a cut exactly at a floor's top shows what stands on the floor, once. |
| `Skin::cut(&self, &Plane) -> Vec<Loop2>` | The closed outlines of a body on a plane, for poche (13.3). Each welded vertex is classed above (by more than `T_ON`) or not; each skin piece with vertices of both classes yields one directed segment between the crossing points of two of its edges; a crossing point is computed once per skin edge. Because the skin is closed and conforming (K3), the segments chain into closed loops by identity of their end points, with no tolerance and no repair. |
| `skin(&[Cell]) -> Skin` | 5.4. |
| `separate(&Cell, &Cell) -> Separation` | Narrow phase (12.4): a separating plane, a witness ball, or undecided. |
| `contact(&Cell, &Cell) -> Option<Contact>` | The polygon two cells share on a common plane, with its area. |
| `Path2::normalise(&self) -> Result<Path2, PathError>` | Removes repeated points; merges two collinear edges only when they carry the same label or none (so a labelled or overridden edge is never merged away); makes a closed path counter-clockwise and its holes clockwise. A self-intersection, a hole outside the contour or an edge shorter than `MIN_FEATURE` is `E-PATH` with the offending vertex. Every kind receives paths already normalised. |
| `Path2::offset(&self, d) -> Result<Path2, PathError>` | The path moved `d` to its left with mitred corners (`inset(d)` on a closed path is `offset(d)`; `outset(d)` is `offset(−d)`); `E-PATH` if the result self-intersects or vanishes. |
| `Region2::{from_path, union, subtract, intersect, outline, area, contains, clip, components}` | The 2D counterparts, built on a split by a line with the same classification (`T_ON`) and the same sliver rule. `from_path` decomposes a simple polygon with holes into convex pieces (ear clipping, then merging). `outline` returns boundary loops with holes; shared edges are cancelled with the tolerant on-segment test, as intervals along their common line. `clip` keeps the part of a region on one side of a line, and `components` returns its connected components with a convexity flag: the roof's piece rule (6.3) is built from these two and nothing else. |
| `volume`, `centroid`, `aabb` | Exact for the stored polytope up to `f64` summation. |

**Slivers.** A split can leave a kept piece `S` thinner than `MIN_FEATURE`. Cell boundaries inside a body are an artefact of the order in which cuts were made, so whether such a piece is a feature of the solid is decided by what lies on its two broad faces, the planes `Q` and `Q′`:

1. **Partition.** The kept cells of the same body that have a face on `Q` or on `Q′` overlapping a broad face of `S` are its neighbours. `S` is split by the side planes of every neighbour (its planes other than the shared one). Each resulting piece `P` then has, on each broad face, either one neighbour whose face contains the whole of that face of `P`, or none.
2. **Absorbed.** A piece `P` is absorbed into a neighbour `N` across `Q` when three things hold: `N` has the same `parent` shell cell as `S`; the face of `N` on `Q` contains the broad face of `P` (true after step 1); and no other plane of `N` cuts `P`, which is to say that `P` lies on the inner side of each within `T_ON`. `N` is split by the side planes of `P`, and the part of `N` behind `P` is replaced by `from_planes(planes(that part) ∪ planes(P) − {Q})`. That cell is convex and is exactly the union of the two: both are bounded sideways by the same planes, and the third condition says that the planes of `N` which bound it elsewhere do not bite into `P`. Volume and shape are unchanged, and K6 still holds because the two had one parent. If both broad faces offer a neighbour, the one on `Q` (the plane of the cut that made the sliver) is taken.
3. **Dropped.** Every other piece is removed: one with skin or removed material on both broad faces (a real feature thinner than the kernel keeps), one whose only neighbour belongs to another shell cell, and one that a plane of its neighbour would cut (a sliver against the sloping face of a roof cell). It is kept in the body's `dropped` list, reported as `N-SLIVER` with its volume, and accounted for by G5.

A piece left by step 2's splitting of `N` that is itself a sliver is treated by the same rule, to a depth of 8. Two tests fix the cases that are not a plain strip: a sliver along the inside corner of an L-shaped slab, whose broad face spans two neighbours (it is partitioned, and each half absorbed), and a sliver under an oblique roof cell (dropped, with the note).

The case that matters in practice is a soft unit conversion: a door at `left(1m)` and, above it in the same wall, a window at `left(3ft 3 3/8in)`, whose jamb passes 0.125 mm from the cell boundary the door's jamb left. The strip has the wall cell beside it as its neighbour, with the same parent, and is absorbed; the wall keeps a true 0.125 mm step in its face; nothing is deleted. Where two blocks leave such a step (two parallel cut planes in one target between `T_ON` and `MIN_FEATURE` apart, with overlapping extents), `W-NEAR-ALIGNED` names both blocks, both parameters and the offset, with a fix that aligns the later to the earlier. An *authored* dimension below `MIN_FEATURE` is the error `E-THIN`. The union of a body's final cells does not depend on the order of the claims on it, which is a property test.

The plane split is the only 3D boolean primitive. There is no general mesh boolean, no polygon-boolean dependency, and no code path in which two inputs in "general position" produce a different algorithm from two inputs in contact.

### 5.4 Skin extraction

The skin of a body is the boundary of the union of its cells, as convex pieces that remember which cell face they came from.

1. **Weld.** Vertices of the body's cells within `T_ON` of one another (found with a spatial hash) are replaced by one representative, the lexicographically smallest lattice point of the cluster. A cluster wider than `2·T_ON` in any coordinate is `E-INTERNAL` and reports the body. A face ring that loses an edge to welding drops the repeated vertex. Everything below, and every proof obligation, uses welded vertices, identified by index.
2. **Group coplanar faces.** Faces are bucketed by a spatial hash of their plane (normal direction and offset, bucket size `T_ON`), neighbouring buckets are examined, and two faces are joined when their planes pass the coplanarity test of 5.2. The grouping is a pure function of the body's cells (no global table), so incremental and from-scratch evaluation agree. A group that chains across more than `2·T_ON` is `E-INTERNAL`.
3. **Cancel.** In each group, faces looking one way (`U+`) and the other (`U−`) are convex polygons in one plane, up to `T_VTX`. The skin on that plane is `U+ minus U−` and `U− minus U+`, computed by 2D peeling in the plane's frame, in which a vertex within `T_IN` of a cutting line is on it. A residue narrower than `T_IN` is not a piece. Faces of disjoint cells on the same side never overlap, so no union is needed.
4. **Make conforming.** Where a vertex of one piece lies on an edge of another by the tolerant on-segment test of 5.2, the edge is split there and takes that vertex. The two halves then meet at an angle of at most `T_IN` over the half's length, which every later test allows for.
5. **Classify edges.** An edge shared by two coplanar pieces of the same material is interior and not drawn. Other edges are creases, or `Smooth` when both faces belong to one smooth group.

Each piece carries the plane normal of its source face, pointing out of the body, and its ring runs counter-clockwise about that normal. Triangulating a convex piece is a fan. The scene, the hidden-line pass and the poche all consume the skin; nothing downstream needs a general polygon. A body whose cells have more than one material (an explicit `fuse` across materials, a roof assembly with two roofings) is sectioned per material for poche: `Skin::cut` runs on the skin of each material's cells.

### 5.5 Invariants

These hold for every body and are checked as proof obligations (12.3), in debug builds after every kernel operation, and in every kernel test:

- **K1** Each cell is a closed convex polytope: every vertex within `T_VTX` of each plane it is on and not above any other by more than `T_VTX`; every face ring planar and convex by the tolerant test, counter-clockwise from outside; every edge shared by exactly two faces of the cell; Euler characteristic 2.
- **K2** Cells of a body have pairwise disjoint interiors, whichever members they came from.
- **K3** The skin is closed and oriented: every directed edge, as a pair of welded vertex indices, is matched by its reverse an equal number of times. (Equal multiplicity, not exactly once: two cells may touch along an edge.) The test is combinatorial; no coordinate enters it.
- **K4** The skin is exactly the boundary: on every plane, the skin pieces equal the uncancelled parts of the cell faces to within `T_IN` at their edges, each wound about its outward normal, no two overlapping. No internal membranes, nothing missing, nothing inside out.
- **K5** No final cell is thinner than `MIN_FEATURE`; no coordinate exceeds `WORLD_MAX`.
- **K6** Nothing is lost: every shell cell is tiled by its children. The final cells, the removed cells of the claims on the body and the dropped cells that name it as `parent` lie inside it, are pairwise disjoint, and their volumes sum to its volume.

**No z-fighting, by construction.** Z-fighting needs two visible faces on one plane. Within a body, coincident faces cancel (K4). Between bodies, interiors are disjoint (12), so coincident faces are back-to-back contact patches enclosed by the two solids. The one case where a patch could be seen is through glass, and the transparent pass culls back faces and draws after opaque geometry (11.2).

---

## 6. The roof system

A roof is never a set of rotated boxes and never a skeleton computation. A roof **part** is the space between two lower envelopes of planes over a convex footprint and its overhang. An **assembly** combines parts by one rule: at every point of the plan, the roof is the highest shell. Hips, ridges, valleys, gable walls, dormer cheeks and the corners of eaves all fall out as intersections. The whole layout (parts, edges, planes, the trimmed faces) is the stage 2 value `RoofLayout` (2.7); the cells are built from it at stage 3.

### 6.1 A part

A part has a convex plan **footprint** `F`, whose edges lie on the *outer* faces of the supporting walls (the wall line), a thickness `T` measured perpendicular to the slope, and per-edge data:

| Edge kind | Has a plane | May overhang | Meaning |
|---|---|---|---|
| `eave` | yes | yes | the roof rises from this edge |
| `gable` | no | yes (a rake) | the roof stops in a vertical plane; the wall below rises to the underside |
| `high` | no | yes (a rake) | the high side of a shed; the plane from the opposite eave passes over it |
| `abut` | no | never | the roof stops against the face of a taller member (a wall, or a mass) |
| `open` | as given | a run-out only (6.5) | an internal edge between parts of one assembly: no wall |

Each plane-bearing edge `e` has a pitch `s_e` (rise over run), a plate elevation `p_e`, and optionally a second pitch `s2_e < s_e` that takes over at horizontal distance `b_e` from the edge. With `d_e(x, y)` the horizontal distance inward from the edge's line:

```
under_e(x,y) = p_e + s_e·d_e                                     single pitch
under_e(x,y) = min( p_e + s_e·d_e ,  p_e + s_e·b_e + s2_e·(d_e − b_e) )   two pitches
top_e(x,y)   = each under plane raised vertically by T·sqrt(1 + s²) for its own s
u(x,y) = min over plane-bearing edges of under_e          the underside
t(x,y) = min over plane-bearing edges of top_e            the top surface
```

The underside passes through the outer top corner of each eave wall: at `d_e = 0`, `u = p_e`. Because a minimum of planes is concave, `{z <= t}` and `{z < u}` are each an intersection of half-spaces, hence convex. Hips and ridges are simply where the minimum changes plane.

**The overhang is part of the part.** Each `eave`, `gable` and `high` edge has an overhang `o_e >= 0`. The part's **ring** is a rectangular strip of depth `o_e` on each such edge, with square ends, and at each convex corner the quadrilateral left between two strip ends: the corner `V`, `V + o_a·n_a`, the point `X` where the two offset lines meet, and `V + o_b·n_b`. At a reflex corner (possible only on the one-plane roofs of 6.3) the two strips overlap and nothing is added. The **extended footprint** `F⁺` is the union of `F`, the strips and the corner pieces: a handful of convex pieces, which may overlap. The functions `u` and `t` are simply evaluated there. In an eave strip `d_e` is negative, so the eave drops below the plate. In a corner piece the minimum of the two eave planes continues the hip to the corner of the eaves. Along a rake the roof's profile is carried outward. Unequal pitches, plates or overhangs at an outline corner need no rule of their own: the lower envelope is the roof, and where the two eave lines then arrive at different heights the corner shows the step a carpenter would have to resolve. The outer edge is a plumb cut. An edge's overhang defaults to `min(300 mm, 300 mm / s_e)` [12 in], so the eave of a steep mansard does not hang a metre down the wall.

```
TopVol = prism(F⁺) ∩ { z <= t }          convex on each piece of F⁺
Under  = prism(F⁺) ∩ { z <  u }          convex on each piece
Body   = TopVol \ Under                  the shell; convex cells by peeling
```

### 6.2 Shapes

`shape` assigns edge kinds. `ridge_dir` is a direction in the roof's own frame; the default is along the footprint's longer side (local x on a square).

| Shape | Assignment | Parameters (metric defaults) |
|---|---|---|
| `flat` | no planes: `u = p`, `t = p + T`; every edge is a `gable`, so a flat roof may overhang on all sides | `thickness` |
| `shed` | one plane, from the `low` edge, over the whole outline; edges whose outward normal is within 30 degrees of the opposite direction are `high`; the rest `gable`. `low` defaults to the longest edge, the first in path order on a tie | `pitch` (3:12), or `auto` when the low and high walls have different tops |
| `gable` | edges whose direction is within 30 degrees of `ridge_dir` (inclusive) are eaves, the others `gable`; no eave at all is `E-ROOF-NO-EAVE` | `pitch` (9:12), `ridge_dir` |
| `hip` | every edge an eave | `pitch` |
| `gambrel` | gable with two pitches per eave | `pitch` (20:12), `upper_pitch` (7:12), `break` (35%) |
| `mansard` | hip with two pitches per eave | `pitch` (36:12), `upper_pitch` (3:12; 0 gives a flat deck), `break` (20%) |

`break` is the horizontal distance from the wall line at which the pitch changes, as a length or as a percentage of the half-span of the main part (wall line to ridge line in plan; the shortest half-span for a mansard). A percentage is resolved once for the whole assembly, so every part breaks at the same height.

Per-edge overrides: `edges: { north: { kind: gable }, south: { pitch: 6:12, overhang: 60cm, plate: second + 2.1m } }`. An edge's `plate` defaults to the top of the wall segment, or the head of the glazing, beneath it, so a wall with unequal segment heights gives a **saltbox** or **catslide** with no roof parameters at all: the planes start at different heights and the ridge lands where they meet.

### 6.3 Footprints and non-convex outlines

**Where the outline comes from.** `roof r on shell` takes the outer outline of the wall path. `roof r on [a, b, c]` takes the outer boundary of what those members enclose. The list may mix walls, `glazing` and masses declared `plan: encloses` (8.3), so an enclosure of stone, glass and a chimney core is roofed like any other. The boundary is computed from the members' nominal footprints with the end-extension rule of 4.7; members that do not close are `E-ROOF-OPEN`, naming the gap. `outline:` states the footprint outright, in the roof's own frame (4.2: `on tray3` supplies the context, and then `plate` must be given or defaults to the supports' top). A roof that stands on nothing, with `enclosed: false`, is a canopy.

**An open path is closed along the face it ends on.** When the members named by `on` form an open path whose two ends lie on one face of another member (a wing, or any run written `from` or `to` that face: `Path2.ends`), the outline is closed along that face. If the roof `joins` the roof that stands on that member, the closing edge is `open` and the part is extended into its host (6.4). Otherwise the closing edge is `abut`, against the face's owner: the roof stops in the plane of the face, and the member must rise at least to the roof's top surface all along the edge, `E-ROOF-ABUT-LOW` with both heights otherwise. An outline edge that lies on a face of a mass in the `on` list is `abut` against the mass in the same way, and gives the roof no plate. The same edge can be declared by hand: `edges: { north: { kind: abut, against: tower } }`. The layout reads the footprints and resolved tops of the members named by `on` and of the member a closing edge abuts, and nothing else (3.2).

**One plane or none.** A `flat` or `shed` roof has at most one plane, so its outline may be any simple polygon: the body is `prism(F⁺)` between the two parallel surfaces, decomposed into convex cells by the kernel. No decomposition into parts is needed, and no outline is refused.

**Several planes.** If the outline is convex, it is one part. Otherwise it is decomposed into overlapping convex **pieces**, each a part:

> For every way of choosing, at each reflex vertex of the outline, one of the two edge lines that meet there, or neither, clip the outline to the inner side of the chosen lines. Keep each connected component that is convex. Discard a component contained in another.

Every side of a piece lies on the line of an outline edge. The sub-edges lying on the outline are eaves with walls and overhang; the rest of a piece's boundary is `open` but still plane-bearing, with the pitch and plate of the outline edge whose line it is on. Two outline edges on one line (within `T_ON`) must therefore agree in kind, pitch and plate; if they do not, a piece's side would carry two planes, and the roof is `E-ROOF-EDGE-CONFLICT`, naming both edges. The lines are compared, and the pieces computed, in the roof's own frame, so a house in a rotated group decomposes exactly as it does unrotated. An outline with more than 8 reflex vertices is `E-ROOF-COMPLEX` and asks for explicit parts.

On a rectilinear outline the pieces are exactly its maximal inscribed rectangles (checked on L, T, U, Z, H, plus-shaped, notched and stepped outlines). On other outlines they are what a hip needs and a partition cannot give: for the concave pentagon (0,0) (8,0) (8,6) (5,3) (0,6) the two pieces are the outline on the inner side of each diagonal's line, they overlap, and the valley from the reflex vertex comes out as the line where the two diagonal planes are equally high (test 17).

- **Hip** (also mansard): every piece is a full hip part. For equal pitch and plate the assembly's underside is then `plate + s·D(x, y)`, with `D` the largest distance from the point to the boundary of a piece that contains it. On a rectilinear outline `D` is the distance to the outline in the maximum norm: the same surface a straight skeleton gives, without one. (Checked numerically on the outlines above, over the walls as well as inside them: maximum difference zero.)
- **Gable** (also gambrel): requires every piece to be a rectangle (four sides, corners square to within `T_IN` over the side). The rectangle with the largest span (its shorter side; ties by area, then by position: lower y, then lower x) is the main part, ridge along its long axis. Every other rectangle, less the main footprint, must be a single rectangle that meets the main part along one of its **eave** edges: a **wing**, which becomes a gable part with its ridge perpendicular to that edge and `joins` the main part (6.4). Anything else (a remainder that is not a rectangle, or one that hangs off a gable end of the main part) is `E-ROOF-GABLE-COMPLEX`, which names the piece and offers what fits: `shape: hip`, a `ridge_dir` that turns the main part, or explicit parts. This yields the roof a builder expects on an L, T or U plan; the naive rule "eaves on every edge parallel to the ridge" does not.

**Explicit parts.** An author can always state the parts: one `roof` per part, each with its own `outline:` or its own walls, the later ones `joins` the first. Parts whose footprints overlap combine directly by 6.5. A part that only abuts its host is first extended into it (6.4). A roof no rule here describes can also be built from `extrude` and `solid` blocks; they cap the walls under them like any roof (4.5).

### 6.4 Joined parts and the extension rule

`roof front on bay joins big` adds a part to `big`'s assembly. A joined part must die into its host's slope, and this version builds the one case that does so without cheek walls: the part leaves its host across an **eave** edge, and the plate of its own eaves **equals** the plate of that edge (within `TOL`). Anything else is `E-ROOF-JOIN-PLATE`, with both plates and the remedy that fits: a lower roof that stays below the host's eave drops `joins` and abuts the host wall (6.3); a higher one is a `dormer` (6.7) or should be the main part; one that is lower but rises past the host's eave needs its plate raised or its pitch lowered. If the part's footprint does not already overlap the host's, it is **extended** into the host along its ridge direction (for a shed, the direction of rise) until both its ridge lines have met the host:

1. Walk the joined part's ridge line into the host footprint. The host's `t` and `u` restricted to a line are piecewise linear and concave. Find the first distance at which the part's top ridge height equals the host's `t`, and the first at which its underside ridge height equals the host's `u`; `L` is the **larger** of the two. They differ whenever the two shells differ in vertical thickness, and stopping at the smaller would leave the part's attic, or its top, ending in a vertical face (tests 21 and 22). Heights within `T_ON` are equal: a wing whose ridge is level with the host's gets `L` equal to the distance to the host's ridge line, and the two ridges meet.
2. If no such point exists inside the host footprint: `E-ROOF-JOIN-HIGHER` ("ridge of `front` at 9.21 m is above `big` along this line; make it the main part, narrow it or lower its pitch"). For a shed whose plane rises at least as steeply as the host: `E-ROOF-NEVER-MEETS`.
3. Extend the footprint by `L`: to the line square to the ridge at distance `L` beyond the point where the ridge line crosses the closing edge, the two side edges being produced to that line (the closing edge itself need not be square to the ridge). The new edges are `open`; the two that continue the eave lines keep their planes.

The test is against the host's actual top surface, not a nominal plane, so it is correct for hosts that are themselves assemblies. It is a test of the ridge lines only; whether the rest of the part closes against its host is the cliff check of 6.5.

`joins` is for roofs that merge. A lower roof that stops against a taller wall is a roof of its own with an `abut` edge (6.3): the two assemblies do not trim each other, the taller one's eave or rake passes over the lower one, and the pair is checked for collision like any two blocks.

### 6.5 Assembly

Let `K(q)` be the parts whose extended footprint contains the plan point `q`. The assembly is defined by one statement:

```
over q, the roof occupies   [ U(q), Tt(q) ]     with  U = max over K(q) of u_k ,   Tt = max over K(q) of t_k
```

and is built, taking the main part first and joined parts in document order, as

```
Net_k = ( Body_k  \  ⋃ over j≠k of Under_j )  \  ⋃ over j<k of Body_j
```

The first subtraction removes from every part whatever lies beneath another part's underside. The second makes the cells disjoint by priority. Every operand is a convex region, so this is plain peeling.

**An assembly is one body.** The cells of all its members form a single body (1.3), tagged per member for picking and reports. Its skin, its poche and obligation F1 are per assembly: there is no seam on the soffit where one member's cells pass under another's top surface, and no joint in a section. A claim on any member is a claim on the assembly (`BodyOf`, 3.2): it is cut from every cell of the body, because near a valley or a hip the cells under one member's plane can belong to another, and it is recorded once, with removed cells that may carry several members' tags.

**Why the rule is right.** On the vertical line through `q`, the union of bodies is the union of the intervals `[u_k, t_k]`, and removing every `Under_j` removes everything below `max u_k`. What remains is `[max u_k, max t_k]`: the shell of whichever part is higher, with the lower part's shell removed where it would hang inside the higher part's attic. Valleys are where the maximum changes part; they are creases of the result, not computed objects. The statement makes no distinction between a point over a room, over a wall or out in the overhang, so:

- **Over walls** the roof has the same single underside `U` as everywhere else, and 6.6 caps walls with that same surface. A roof shell can therefore never be buried in the wall beneath a junction of two parts.
- **At an inside corner** the strips of the two eaves overlap, the maximum applies, and the valley runs on to the inside corner of the eaves. The soffit there is the higher of the two planes; nothing hangs below it.
- **Where a wing is flush with the end of its host**, the host's corner piece overlaps the wing's eave strip and the valley again runs out to the eave.
- **Eave strips are made on the outline.** A strip is made only on the portions of an edge that lie on the outline of the union of footprints, and a corner piece only at footprint corners on that outline, sized by the overhangs of the outline edges its two sides lie on. A ring piece that reaches under another part is below that part's shell and is removed by the formula. The sub-range of a host's eave edge that lies beneath a joined part is not on the outline: it is `open`, keeps its plane, and gets a run-out, below.

**Run-out at open edges.** A part must not end in a vertical face where its top surface is above its neighbour's. That happens at every plane-bearing `open` edge whenever the two parts differ in pitch or in thickness, because the steeper or thicker shell is taller vertically: a 12:12 wing with a 10 in shell stands 29 mm above a 10:12 host along the line where the wing's footprint stops, and a 6:12 wing lies 47 mm *below* that host along the host's own wall line. Every plane-bearing `open` edge therefore carries a **run-out strip** of depth `T·√(1 + s²) / s` beyond the edge, the distance over which the part's top surface falls to its own plate. This holds for the joined part's edges inside the host and equally for the host's eave beneath the joined part, whose run-out reaches into the wing. The strip exists only over the other parts' extended footprints, and the assembly rule trims it like everything else. With it, the top surfaces of two parts meet in a true valley, which starts a little outside the reflex corner when the shells differ: on the host's wall line when the wing is the taller (test 8), on the wing's when the host is (test 21). For equal pitch, thickness and plate the strips lie wholly inside the neighbour and change nothing.

**The cliff check.** After assembly the layout is tested along every line inside the union of the members' footprints on which the set of parts `K(q)` changes (the boundaries of the extended footprints, run-outs included). On each side of such a line the roof occupies an interval `[U, Tt]`, and the two intervals must share a height at every point of the line, within `TOL`. Both are piecewise linear along the line, so the test is exact at the breakpoints. Where they do not meet there is a way into the attic between one part's top and the other's underside: `E-ROOF-CLIFF`, with the parts, the place and the heights ("`front`'s underside is 0.58 m above the top of `big` along its west side for the first 0.70 m from the wall line"). The plate rule of 6.4 keeps joined wings out of this case; it remains reachable with explicit overlapping parts, and the remedies offered are to lower the part, to make it the main part, or to make it a `dormer`. A step in the top surface across which the shells still overlap is not an opening; it is in the solid and is reported as `N-ROOF-STEP`. The same condition is proved independently on the cells (F2, 6.10), so a roof with a way into its attic is never accepted.

### 6.6 Walls following the roof

The assembly's cover is everything beneath its underside: `Cover = ⋃ over k of closure(Under_k)`, the region `z <= U` over the union of extended footprints. Every wall the roof is `on`, every glazing run it is `on` (whose head must be level: its cap mode is `Resolve`), and every block capped by it under the vertical rule (4.5), is capped with the formula of 4.5:

```
Shell = ( Tall ∩ Cover )  ∪  ( Envelope \ prism(plan(Cover)) )
```

For a gable end under one part the result is a single convex cell per segment, since `z <= min(planes)` is an intersection. Under several parts the union is made disjoint by peeling. The consequences are the behaviours the brief asks for, with no special cases: an eave wall's top is bevelled to the slope (3.60 m at the outer face, 3.75 m at the inner face of a 200 mm wall under 9:12); a gable wall is a pentagon; under a shed the low wall is bevelled, the high wall follows the plane, the side walls are trapezoids; a partition with no stated top under the roof gets a sloped head; a garden wall that runs out from under the eaves keeps its own top beyond them (`W-CAP-PARTIAL`).

Where a wing joins, the host's wall beneath the wing roof rises to the higher of the two undersides. With `attach: closed` that is the separating wall of a garage. With `attach: open` the wing's generated opening runs through the host wall's whole built height and removes it, so the two attics are one space. Under a lower roof that abuts the wall (6.3) the opening stops at the wing wall's top (4.6) and the host wall above it stays: the lower roof's end bears against its outer face. `automatic: through` on a wall opts it out of capping (4.5); the opt-out is listed in the proof report.

### 6.7 Dormers

`dormer d1 in big.south at 26ft { width: 5ft, setback: 3ft, face: 4ft, pitch: 12:12 }` is a gable dormer.

- `at` is the dormer's centre along the host eave, measured as on any face. `setback` is the horizontal distance from the host wall line to the outer face of the dormer's front wall (default 600 mm). `face` is the height of the front wall from the host's top surface at that line to the dormer's plate. So the plate is `Tt_host(front line) + face`.
- The dormer is a part of its own: footprint `width` wide, starting at the front line and extended by 6.4, with eaves on its sides and a gable at its front. Its inner footprint `Fin` is the footprint inset by the wall thickness on the three walled edges.
- `expand` generates exactly three children, `front`, `left` and `right`, and they are ordinary walls, so `window in d1.front at center` works. Each has these fields and no others: `from` and `to` (the ends of that side's wall line, as points), `thickness` (the dormer's `wall_thickness`), `justify: outside`, `base`, `root`, `top` (the dormer's plate) and `automatic: none`, each an expression over the dormer's own stage 2 outputs, so `expand` itself reads nothing of the host. Their nominal `base`, the datum from which a sill in them is measured (4.4), is the host's top surface at its highest point under the front wall, which is at that wall's inner face. A window with `sill: 6in` therefore has 6 in of wall under it on the inside as well as the outside. `root` is a parameter of `wall` that only generated walls set: the elevation the wall's prism starts from when that is below its `base`, here the lowest point of the host's top surface under the wall. `automatic: none` keeps the vertical rule (4.5) from capping these walls under the host or passing them through it; the three rules below do both jobs exactly.

A dormer is not merged into the assembly by the rule of 6.5, because the host roof must continue under its cheeks. Three rules place it instead, each an ordinary claim:

1. **The attic.** The dormer claims on its host (role `Room`, no face, so no H1 is owed) the region over its **attic polygon** below the dormer's underside `u_d`. The attic polygon is `Fin` carried on along the ridge to the line where the dormer's underside meets the host's underside, so the dormer's ceiling dies into the host's soffit just as its roof dies into the host's slope, with no notch at the end. The layout publishes the polygon, and it bounds the claim (12.3 G5).
2. **The roof.** The host claims on the dormer's roof (role `Yield`) its own `TopVol` over the dormer's extended footprint: the dormer's body and ring lose everything at or below the host's top surface.
3. **The walls.** The dormer's walls are tall prisms, built from their `root` and capped by the dormer's own cover. The host claims on each of them (role `Yield`) its `TopVol` over that wall's plan extent. The cheeks come out as triangles standing on the host's top surface, the front wall as a rectangle on it, for every position.

The dormer's cover is used only by the walls it generates (the kind is flagged `covers: Children`, 2.3); a partition of the storey below is capped by the host.

Diagnostics: `E-DORMER-ABOVE-RIDGE` when the dormer's top ridge is not below the host's (with both heights); `E-DORMER-OFF-FACE` when its footprint leaves the host plane it was placed in (crosses a hip, valley or ridge).

### 6.8 Penetrations and things on a roof

- **Skylight.** The face frame of a roof plane has its origin at the left end of the wall line seen from outside, `u` along the eave, `v` up the slope on the top surface; a percentage `v` is of the slope length from wall line to the plane's upper boundary at the face's middle. The skylight's size is `width` along the eave and `height` up the slope. The void is that rectangle extruded along the plane's normal through the thickness `T` only (six planes), cut from every cell of the assembly. Because the shaft follows the normal, its mouth on the underside lies `T·s` further up the slope than the rectangle on top. One rule covers both ends: **the rectangle on the top surface and its projection on the underside must each lie at least 100 mm inside the roof plane as trimmed by assembly** (ridge, hips, valleys, dormers and other voids), and the projection on the underside must also lie at least 100 mm inside the inner face of the wall beneath the eave, so a shaft never lands on a wall head. A skylight must therefore be `T·s + 100 mm` below the ridge on the top surface: 350 mm for a 250 mm shell at 12:12. The layout applies the rule at stage 2 and reports `E-SKYLIGHT-OFF-FACE` with the edge and the shortfall, so the author gets a diagnostic and not only a refutation; the hosting obligation then proves exactly this on both planes (12.3 H1, sloped host).
- **Chimney, flue, column.** A block that passes through the roof voids it by its passage, bounded to the block's own extent, automatically or by `through` (4.5). The sides of the hole touch the stack (contact obligation). Crickets and flashing are not modelled.
- **On the slope.** A generic solid stands `on` a roof face (`on attic.south at (3m, 50%)`, 4.2): its base lies in the top surface, it claims nothing, and it owes a contact. Solar panels, vents and snow guards are placed this way.
- **On a flat roof.** A flat roof has a `top_face`, so `parapet rim on r` and `box plant on r at (…)` work as on a floor.

### 6.9 Outputs and anchors

Outputs: `plate` (the lowest plate), `ridge` (the elevation of the highest point of the top surface), `eave` (the elevation of the lowest point of the top surface), `outline`, `area` (sloped area of the top surface). Anchors: one face per eave edge label (`attic.south`), with the trimmed plan of the plane as its extent for positioning; `ridge_line`; the plan corners; and, on a `flat` roof only, `top_face`. A block cannot stand on a pitched roof by name (`E-ON-UNEVEN`), only on, in or against one of its faces.

### 6.10 Obligations specific to roofs (12.3)

All three are stated about cells and are checked from the bundle's roof row (the members, their footprints and extended footprints, the attic polygons of dormers, and per edge its kind, plate, planes and the members beneath it or abutted by it, 12.1). F1 is stated about the roof as it was before anything was cut from it, which the checker rebuilds from the body's shell cells.

- **F1 cover.** Every plan point of the union of footprints lies under an upward-facing skin piece of the assembly's shell. In the final body, every plan point lies under such a piece or inside the plan projection of a void claimed on the roof, and every such void belongs to a guest that satisfies H1 (a skylight) or a contact obligation of its own (a chimney, a dormer and its roof row). A hole nobody claims is a failure.
- **F2 envelope closure**, for a roof that is `enclosed` (the default when it stands on members):
  - *Rakes.* For every `gable` and `high` outline edge, each sub-range of the edge is closed by the member the roof row lists beneath it: a capped wall whose cells touch the roof's underside along that sub-range, a glazing run whose head is in contact with the underside along it, or a mass whose cells reach the underside or pass it there. The sub-ranges must cover the edge.
  - *Abutments.* For every `abut` edge, the roof's end faces on the edge's vertical plane are covered by faces of the abutted member's cells.
  - *No cliffs.* No vertical skin piece of the assembly's body over the union of the members' footprints, more than `T_IN` inside its outline, joins the top surface to the underside. Such a piece is recognised from the skin alone: of the two pieces it meets along its upper and lower edges, one faces up and the other down. It is accepted only as the side of a void claimed on the roof, or where faces of wall cells cover it. A step between two top surfaces, or between two soffits, joins like to like and is not an opening. A part that does not close against its host, by height or by reach, therefore fails here whatever the layout code did.

  `enclosed: false` (a canopy or porch) waives the first two, and every roof row that carries it is listed in the report as a narrowing.
- **F3 bearing.** Each wall segment or glazing run the roof row lists *under* an edge sub-range touches the roof body over at least half of the area of its **top** within that sub-range: the upward-facing skin of its own cells that has no cell of the same member above it in plan. The area is summed over all contacts, so a gable-end wall whose top has two or four sloping faces counts all of them. A window sill, the head of an opening and a rail below the head of a glazing run are not top, because the member's own cells stand over them; so a wall with windows on two storeys and a glazing run with rails are measured on their heads alone. Members a roof only abuts, and masses, are listed separately in the row and owe no bearing.

### 6.11 Test cases

Each is a unit test with closed-form expectations and must also pass K1 to K6 and F1 to F3. "Underside" and "top" are sampled on vertical lines through the stated plan points, including points over walls and in overhangs.

1. **Gable**, 8 m by 6 m, 9:12, plate 3.6 m, `T` 250 mm, overhang 450 mm on all sides. Underside at the ridge 5.850 m; top ridge 6.1625 m; underside at the eave edge 3.2625 m; volume `8.9 × 6.9 × 0.3125 = 19.1906 m³` (vertical thickness is constant). F3 on each gable wall is discharged by two contacts, one per slope.
2. **Hip**, 12 m by 8 m, 6:12: ridge 4 m long at plate + 2.0 m; four hips at 45 degrees in plan, each continuing to the corner of the eaves.
3. **Shed**, 6 m by 4 m, low south, 3:12, plate 2.4 m: underside at the north wall line 3.4 m; all four walls capped; side walls trapezoidal; `pitch: auto` reproduces 3:12 from wall tops of 2.4 m and 3.4 m. The same shed on an L outline has one plane over both arms.
4. **Gambrel**, 8 m span, 20:12 then 7:12, break 35%: underside break at plate + 2.333 m, ridge at plate + 3.850 m; the top-surface break lies nearer the eave by `T(√(1+s1²) − √(1+s2²))/(s1 − s2)`; each gable wall is still one convex cell per segment (a minimum of four planes is concave) with four sloping top faces, and F3 on it is discharged by four contacts (no single one exceeds 26% of its top).
5. **Mansard** with `upper_pitch: 0`: a flat deck of thickness `T`; deck and slopes meet without a gap.
6. **L hip**: outline (0,0) (12,0) (12,5) (4,5) (4,10) (0,10) m, 9:12, walls 200 mm, overhang 300 mm. The pieces are the rectangles 12 by 5 and 4 by 10. Top surface equals `s·min(x, y, 12−x, 10−y, max(5−y, 4−x))` above the plate plus vertical thickness; the valley runs from (4,5) to (2,3). Over the west wall at (0.15, 4.95), where two rectangles overlap: underside plate + 0.1125 m, and the wall top is the same value. Underside at (4.29, 5.01), in the inside-corner overhang: plate − 0.0075 m (the higher of the two eave planes). Underside at (−0.001, 5.299): plate − 0.00075 m; nothing hangs lower. The same model inside `group … rotated 30deg` yields the same pieces and the same heights.
7. **L gable** on the same outline: main part 12 by 5, wing 4 by 5 flush with the main part's west end, its ridge at x = 2 dying into the main slope at (2, 3). Over the main gable wall at (0.1, 4.0): underside and wall top plate + 0.75 m. In the flush corner the valley continues outward along `y = 5 − x`: underside at (−0.2, 5.1) is plate − 0.075 m (the main slope) and at (−0.1, 5.2) plate − 0.075 m (the wing's eave).
8. **Cross gable** (model B): main 34 ft by 26 ft at 10:12, plate 18 ft, `T` 10 in, walls 8 in; wing 14 ft wide at 12:12, projecting 4 ft, its west side at x = 6 ft. Main top ridge 29.92 ft; wing top ridge 26.18 ft; extension 8.51 ft; on the underside two valleys run from the reflex corners to the end of the wing ridge. Over the main wall just inside the wing at (6.6 ft, 0.1 ft): underside and wall top 18.60 ft (the wing's plane, the higher). In the inside-corner overhang at (5.5 ft, −0.5 ft): underside 17.583 ft, the higher of the main eave (17.583) and the wing eave (17.500). With 1 ft overhangs the two eave lines arrive at 17.167 ft and 17.000 ft: a 2 in step, present in the solid and reported as `N-ROOF-EAVE-STEP`. **Run-out:** the wing's shell is 1.1785 ft thick vertically and the main's 1.0848 ft, so the top surfaces meet 0.094 ft outside the reflex corner: the top is continuous across x = 6 (19.178 ft at (5.999, 0.05) and 19.180 ft at (6.001, 0.05)), the top-surface valley starts at (5.906, 0) and crosses x = 6 at y = 0.1125 ft, and the body has no vertical face on x = 6 or on y = 0.
9. **T plan with level ridges**: main 12 m by 6 m and a wing of the same span and pitch: `L` is 3 m, the ridges meet at a point, two valleys.
10. **Unequal corner**: a hip with overhang 600 mm on the south and 300 mm on the west: the corner piece is 300 by 600 mm, the hip crosses it on `y = x` and leaves through its west side; underside at (−0.3, −0.6) is plate − 0.45 m.
11. **Dormer sweep**: on a 10:12 host, for every setback from 300 mm to the ridge in 100 mm steps, the result is a valid dormer whose cheeks touch the host, or `E-DORMER-ABOVE-RIDGE`. Model B's dormer (thickness 6 in, walls 6 in): plate 25.58 ft, top ridge 28.79 ft, dying 11.65 ft from the wall line; wall base 22.00 ft (the host top at the front wall's inner face); the attic void runs on to 12.10 ft, where the two undersides meet at 28.08 ft.
12. **Skylight**: across a hip line it is refuted with the crossing edge; 260 mm below the ridge of a 12:12 roof with `T` 250 mm it is refuted on the underside (350 mm needed) and at 360 mm it is proven; with its lower edge 100 mm above the wall line of a 3:12 roof on 200 mm walls it is refused because the shaft would land on the wall head; placed legally, the volume removed equals rectangle area times `T` (the far slope is untouched). A legal skylight on the wing slope of test 8, within 1 ft of the valley, removes cells of both members, is recorded as one claim on the assembly, and is proven (H1 on both planes). Moved to within 50 mm of the valley it is `E-SKYLIGHT-OFF-FACE`.
13. **Chimney through the ridge**: cells of both slopes are cut; four contact faces.
14. **Saltbox**: plates 5.4 m and 2.7 m, equal pitch: ridge off-centre at the computed line; both walls capped.
15. **Property**: random convex footprints with random per-edge pitch, plate and overhang. The sampled underside equals `u` at every sample point, and for single-pitch hips with equal pitch the volume equals the plan area including overhang times the vertical thickness. For random simple outlines with up to 8 reflex vertices, every sample point of the outline lies in at least one piece of 6.3.
16. **Refusals**: a gable on a non-rectilinear L, a gable on a plus-shaped plan, a gable on the outline (0,0) (12,0) (12,4) (6,4) (6,5) (0,5) (the main part is the 6 by 5 rectangle, and the remainder hangs off its gable end), a wing wider than its host, two collinear outline edges with different pitches or kinds: each produces its diagnostic and no geometry.
17. **Concave pentagon hip**: outline (0,0) (8,0) (8,6) (5,3) (0,6) m, 6:12. Two pieces: the triangle (2,0) (8,0) (8,6) and the quadrilateral (0,0) (8,0) (8,1.2) (0,6). Underside at (5, 2): plate + 0.4287 m, and the same to within 1 mm at (4.999, 2) and (5.001, 2); the valley runs from (5, 3) through (5.123, 2). No vertical face anywhere inside the outline.
18. **Wing with a higher plate**: test 8 with the wing's walls 3 ft taller. `E-ROOF-JOIN-PLATE` (21.00 ft against 18.00 ft; make it a dormer or the main part), and no geometry. With the plate rule and the cliff check both disabled in the test harness, F2 refutes the model on the cells: the vertical faces along both sides of the wing join its top to its underside for the first 2.30 ft from the wall line.
19. **Wing with a lower plate**: test 8 with the wing's walls 3 ft shorter. With `joins`: `E-ROOF-JOIN-PLATE`. Without it the wing roof's closing edge abuts the main wall, and its top ridge at 23.18 ft is above that wall's top at 18 ft: `E-ROOF-ABUT-LOW`. With the wing's walls at 9 ft and a 6:12 pitch (top ridge 13.43 ft) the roof is built: the opening behind the wing stops at 9 ft, the main wall above it stays, the roof's end faces are covered by that wall's cells (F2, abutments), and the main eave passes over it untouched.
20. **Mixed enclosure**: a flat roof `on [a, b, g]`, with `a` and `b` stone walls and `g` a glazing run closing the third and fourth sides. The outline is the enclosure's; F2 is discharged per sub-range by wall caps and by the glazing head; removing `g` from the list is `E-ROOF-OPEN`. With a stone core declared `plan: encloses` in place of `b`, the edge along the core is `abut`, the core owes no bearing, and a core that stops below the roof is `E-ROOF-ABUT-LOW`.
21. **Shallower wing**: test 8 with the wing at 6:12. The wing's shell is 0.9317 ft thick vertically and the main's 1.0848 ft. The ridge lines meet the host at 4.016 ft (top) and 4.200 ft (underside), so `L` is 4.200 ft. The main's run-out reaches into the wing: the top-surface valley starts 0.184 ft outside the main wall line at (6, −0.184), the top is continuous across y = 0, and the body has no vertical face on y = 0. Without the host run-out the main's top would stand 0.153 ft above the wing's along that line.
22. **Thinner wing**: test 8 with both roofs at 10:12 and the wing's `thickness` 6 in. `L` is 7.000 ft (the underside governs; the top alone gives 6.479 ft), the valley starts 0.521 ft outside the main wall line, and no vertical face lies inside the outline.

---

## 7. The stair system

A stair is solved, not drawn. The author gives two elevations and, at most, a place to fit; the kind chooses the riser count and going under a rule profile, builds the solids, derives the floor opening from the headroom volume, and states every rule as an obligation with its measured number.

### 7.1 Statement

```
stair up from ground to loft at (2m, 3m) facing east
stair up from ground to loft against shell.south.inside at start(2m) { side: right }
stair hall from first to second within stairwell.outline facing north { shape: u, turn: left }
stair plunge from plinth.top to living on tray1 at (6.6m, 6m) facing north { pin: top, support: hung, riser_style: open }
```

`from` and `to` are elevations (levels or expressions); the rise `H` is their difference and the stair always climbs from the lower to the higher. `facing` is the direction of travel going up at the foot: it is the stair's forward axis, own +y (4.2), and the stair's width lies along its own x. `on B` supplies a frame only (the stair's elevations come from `from` and `to`), so a stair measured from a tray says `on tray1` and writes a plain tuple. `against F` with `side:` runs the stair along a wall with no arithmetic (4.3).

**Two widths.** `width` is the **overall width** `W`: everything the stair is made of (treads, stringers, rods, railings) lies within it. The outer `m = 60 mm` on each side is the **side margin**, which holds the stringer or rods and the railing (7.7). The **clear width** is `W − 2m`; it is what a person walks in and what the headroom zones span. `width: auto`, the default, is the larger of the module default (1.0 m; 36 in) and the profile's minimum.

**The flight frame.** The formulas of this chapter are written per flight, in the flight's own coordinates: `s` is the horizontal distance along the direction of travel from the face of the flight's first riser, `w` the distance across from the flight's centre line, `z` up. For flight 1, `s` runs along the stair's own +y from its origin.

### 7.2 Rule profiles and the rule registry

Profiles are data (`orbit-base::rules`, owned by the foundation, 15.2), selected by `document.rules` or a block's own `rules`. Each limit is stored as an exact length in the unit of its source (`7 3/4in`, not 196.85 mm) and compared in metres with `TOL` in the design's favour, so a 36 in stair passes a 36 in minimum however it was typed.

```rust
pub struct RuleDef {
    pub id: Sym, pub profile: Sym, pub class: Sym,     // "stair.riser.max", "irc", "stair"
    pub when: Vec<(Sym, Sym)>,                         // facts the subject must have (12.1): ("shape", "spiral"), ("tag", "egress")
    pub measure: Measure, pub cmp: Cmp, pub limit: LenLit,
    pub checked: bool,                                 // true: the checker measures it itself; false: attested by the core
}
pub enum Cmp { AtMost, AtLeast }
pub enum Measure {                                     // each is a formula over the bundle's stair row or cells (12.3 R1)
    RiserMax, RiserMin, RiserSpread, GoingMin, WalkGoingMin, StairWidth, FlightRise, LandingDepth,
    HandrailHeight, GuardHeight, Gap, FloorGuard, DoorClear,
}
```

A stair's measurements are taken **per flight** over its **walking surfaces**: the surface the flight starts from (the floor under the foot, or a landing), its treads in order, and the surface it arrives on (a landing, or the upper floor). The bundle's stair row lists them (12.1), and the checker confirms the two floor surfaces itself.

| Rule id | Measurement | `irc` | `ibc` | Checked |
|---|---|---|---|---|
| `stair.riser.max` | each difference in height between consecutive walking surfaces of a flight, the first and the last included | ≤ 7 3/4 in | ≤ 7 in | yes |
| `stair.riser.min` | the same | none | ≥ 4 in | yes |
| `stair.riser.even` | the largest minus the smallest of those differences, over the whole stair | ≤ 3/8 in | ≤ 3/8 in | yes |
| `stair.going.min` | within one flight: the distance along the flight's direction between consecutive nosing edges, and from the last nosing to the arrival edge | ≥ 10 in | ≥ 11 in | yes |
| `stair.width.min` | the extent of a flight's `tread` and `stringer` cells across the flight's direction | ≥ 36 in | ≥ 44 in | yes |
| `stair.flight.max` | the height from the surface a flight starts from to the surface it arrives on | ≤ 12 ft 7 in | ≤ 12 ft | yes |
| `stair.landing.min` | the extent of each `landing` cell along the direction of the flight that arrives on it | ≥ 36 in | ≥ 44 in | yes |
| `stair.headroom` | obligation L1 on the headroom zones (7.5), not a measurement | 6 ft 8 in | 6 ft 8 in | yes |
| `stair.handrail.min`, `.max` | the vertical distance from the flight's pitch plane to the top of each `rail` cell of a flight railing (on a spiral: from the line through the nosings at the rail's radius). A flight of a stair whose `railing` fact is not `none` must have at least one such cell | 34 in to 38 in | 34 in to 38 in | yes |
| `stair.guard.min` | the height of the top of each `rail` cell of the well guard and of a landing guard above the surface it stands on | ≥ 36 in | ≥ 42 in | yes |
| `stair.gap.max` | the clear gap between neighbouring `baluster` cells, and under each tread of an open-riser stair | < 4 in | < 4 in | attested |
| `floor.guard` | subject: a floor. Along every free edge of the floor (4.7), and every edge of a well in it other than a stair's arrival edge, where the drop exceeds 30 in: a wall, parapet, railing or glazing within 100 mm of the edge whose top is at least the guard height above the floor | 36 in | 42 in | attested |
| `door.clear.min` | the gap, across the opening, between the innermost `frame` faces on the two jambs (a stop is a `frame` cell), less the thickness of the leaf standing open at 90 degrees (12.3) | ≥ 32 in on doors tagged `egress` | ≥ 32 in on every hinged door | yes |
| spiral rows (`irc`, `shape: spiral`) | riser ≤ 9 1/2 in; `stair.walk.min`: the going at the walk line (12 in from the narrow edge), measured as the chords of the tread's facets, ≥ 6 3/4 in; clear width ≥ 26 in; headroom 6 ft 6 in; all treads identical | | not permitted | yes |

All profiles share the comfort relation `2R + G`, target 630 mm, band 600 to 640 mm, and a preferred riser (180 mm; 165 mm for `ibc`). `rules: none` on a block keeps the `irc` numbers for the solver, the automatic tread thickness and the well, but generates no rule obligations for it; headroom (L1, at the `irc` height) and support (S1) still apply, and the report lists the blocks so exempted. `floor.guard` belongs to the floor: it is waived only by `rules: none` on that floor, never by the stair's own setting, so a hatch with `well_guard: none` in a floor under `irc` fails until the floor says so. The tables are transcribed design aids and must be reviewed against the adopted code text; a passing report is not a compliance certificate.

### 7.3 The riser and going solver

The solver is the first half of the stair's `layout` (2.7). It reads only parameters and the two elevations, never the stair's position, so placement may depend on its results.

1. Candidates: `n` from `max(2, ceil(H / R_max))` upward, six values, bounded by `R_min`. A rise that no candidate of two or more risers can serve is `E-STAIR-SHORT`: one riser is a step, made with a `box` or a floor's `drop`, not a stair.
2. For each `n`: `R = H / n`; `G = clamp(630 mm − 2R, G_min, G_cap)`. `G_cap` is 355 mm, or less when `max_run:` (an upper bound on the plan length) or `within:` leaves less room.
3. A candidate that cannot fit the available plan length even at `G_min`, or whose flights rise more than the profile allows between landings, is rejected.
4. Choose by the key (outside the comfort band, `|R − R_pref|`, `n`), smallest first.
5. No candidate: `E-STAIR-NOFIT` with the numbers ("rise 2.90 m needs a run of 3.56 m at the minimum going, and the room it is fitted to must also hold 0.91 m of approach at the foot; 3.20 m available; options: `shape: l` or `u`, or a longer room"). A chosen candidate outside the comfort band: `W-STAIR-COMFORT`.

`riser_count:` and `going:` override the search. Elevations are `z_i = z_from + (i·H)/n`, multiplying before dividing and snapping once, so risers are equal to within 2 `RES`.

Property test: for every rise from 300 mm to 6 m in 1 mm steps, the solver returns a candidate inside every limit or `E-STAIR-NOFIT` for the flight-rise limit. Under `irc` every candidate is inside the comfort band. Under `ibc` every candidate is inside it except for rises of 356 to 367 mm, where the minimum going forces `W-STAIR-COMFORT`. (The naive rule "fewest risers, then clamp the going" fails this at rises such as 387 to 393 mm under `irc`; the candidate search does not.)

### 7.4 Geometry of a flight

- Riser `i` (1 to `n`) has its face at `s = (i − 1)·G`. Tread `i` (1 to `n − 1`) has its top at `z_i` and spans `s` from `(i − 1)·G − ν` to `i·G`, where `ν` is the `nosing` (25 mm; 0 for `support: solid`).
- The **arrival edge** is the face of riser `n`, at `s = (n − 1)·G = run`. It is the edge of the upper floor, and that edge is riser `n`: there is no riser board there.
- The **pitch plane** is defined once, as the plane through the nosings: `z_p(s) = z_from + R + (R/G)·(s + ν)`.
- A riser board (risers 1 to `n − 1`, when `riser_style: closed`) is 20 mm thick, stands on the tread below it (on the floor, for riser 1) in front of its face line, and stops under the nosing of the tread above.
- `tread_thickness: auto` is 50 mm, except for `riser_style: open` under a profile with `stair.gap.max` (and under `rules: none`, which keeps the `irc` numbers), where it is `max(50 mm, R − 100 mm)`, so the opening under each tread is at most 100 mm and an open-riser stair passes by default. A stated thickness that leaves a larger opening fails the rule.

Every cell of a stair is clipped to `z >= z_from` and to `s <= run`, so nothing is embedded in the lower floor or in the edge of the upper slab.

### 7.5 Headroom zones and the well

The stair's `present` method emits clearance cells of kind `Headroom`, all spanning the clear width:

- over each flight, the prism between `z_p(s)` and `z_p(s) + h`, measured vertically, for `s` from `−ν` to `run`;
- over each landing, a box of height `h` above the walking surface, less the strip of depth `ν` along the edge a flight departs from (that strip is the start of the departing flight's zone). It spans the clear width of both flights it serves (on a U, both lanes and the gap between them) and shares an end edge with the arriving flight's zone and with the departing one's;
- over the bottom approach (from `−ν` back by the landing depth) and the top approach (from `run` on by the landing depth), a box of height `h` above the walking surface. The landing depth is the stair's width, at least the profile's minimum.

The zones tile the walking line without gaps or overlaps, each approach zone abutting the end of its flight zone. They are checked against every solid in the model, the stair's own cells included (12.3 L1). The stair's own stringers, rods and rails lie in the side margins, outside the zones; its own treads are exempt from nothing.

**The well is derived from the zones.** The stair claims a `Void` (role `Well`) in each floor whose top lies above the foot and at or below the arrival level; the floors are chosen by elevation alone, and a floor the stair does not pass under in plan simply loses nothing. The region is one convex prism per zone, through the slab only: in plan, from the point where the zone first enters the slab's height range **to the arrival edge**, across the overall width `W`. (The zone itself leaves the slab's height range one nosing short of the arrival edge; the last tread does not, so the well runs to the edge.) For a U stair the strip between the flights is added, so no tongue of floor is left. For a straight flight under a slab with underside `z_u` this gives a well from

```
s* = −ν + (z_u − h − R − z_from)·G / R
```

to `s = run`, `W` wide. Because the well and the headroom obligation come from the same zones, they cannot disagree: the zone touches the well's lower edge along a line and no more. The checker proves the well is no larger than this (12.3 G5), so a well cannot quietly be cut too long either.

### 7.6 Shapes, fitting and pinning

| `shape` | Layout |
|---|---|
| `straight` | one flight |
| `l` | two flights at 90 degrees (`turn: left \| right`) with a square landing, width by width |
| `u` | two parallel flights in opposite directions, a half landing as deep as the width, and a `gap` (100 mm) between flights |
| `spiral` | 7.8 |

**Landings.** The landing is step `n1`: flight 1 has `n1` risers, the last of which arrives on the landing; flight 2 has the remaining `n − n1`. The default is `n1 = ceil(n/2)`; `landing_after:` overrides it. Each flight abuts the landing: the face of riser `n1` is the landing's near edge, and riser `n1 + 1` rises from the edge flight 2 departs across: on an L, the landing's edge on the `turn` side; on a U, the near edge again, in the other flight's lane. The landing is a walking surface of both flights (7.2): the last of flight 1 and the first of flight 2.

**Fitting.** `within R` gives the region the stair must fit: a rectangle in the stair's context frame, or a room's outline (`within stairwell.outline`, 4.7), of which the largest inscribed rectangle aligned with `facing` is used. `facing` says which way flight 1 climbs inside it. A written rectangle is room for the stair and its landing and nothing else, and the approach zones lie outside it. A room is where people also have to stand, so when `R` comes from a room's outline the fit reserves one approach depth (7.5) inside `R` at the foot end. For a U stair the width becomes `(R.width − gap)/2` unless given, the available flight length is `R.depth − landing depth` (less the approach depth, in a room), and the solver searches `n`, the split and `G` so that `max(n1, n2) − 1` goings fit. The landing lies against the far edge of `R`; any slack is at the foot: the first riser stands in from the near edge (or from the reserved approach) by the slack, and the arrival edge of a U by the slack plus `n1 − n2` goings. The approach zones start at the first riser and at the arrival edge, so they take up the slack before they leave `R`; when one is obstructed, L1 says so with its depth. The anchor `foot` is where the stair's origin ended up. An L stair is fitted along its two legs, a straight stair along its length. Failure is `E-STAIR-NOFIT` with the dimension that is short.

**Pinning.** `pin: foot | top` says what `at` locates: the centre of the first riser on the lower level (default), or the centre of the arrival edge on the upper level. A stair hung below a floor is pinned at its top, so the hatch is where the author put it and the foot falls where the rise sends it. The foot is then an anchor (`plunge.foot`) that other blocks may be placed by; and because heights never read plan positions (3.2), a block placed there may be the very thing the stair descends to.

### 7.7 Solids, railings and guards

| `support` | Cells |
|---|---|
| `stringers` (default) | treads (role `tread`, index `i`) spanning between two stringers; riser boards when `riser_style: closed` (the default). Each stringer is a sloped prism 40 mm wide in the side margin, outside the tread ends: its top edge is the pitch plane raised 50 mm, it is 300 mm deep measured vertically, and it is cut level at the floor it starts from and plumb at the arrival edge |
| `solid` | one convex cell per step, from the riser's face line to the next, between the tread top and a soffit plane parallel to the pitch plane. The waist, 150 mm, is measured perpendicular to the soffit from the line of the steps' internal corners; for concrete |
| `hung` | treads and one hanger rod at each end of each tread, in the side margins, with its outer face in the stair's side plane. A rod under a floor ends at the slab underside; a rod under the well runs up the well's side face, which is that same plane, to the floor top, in contact with the slab edge. `hang_from:` names another block to hang from instead |

Landings are slab cells carried by the stringers, by four posts when `support: solid`, or by four rods at their corners when `support: hung`. Each cell's `part` is its flight (0 for cells of no flight), which is how the checker groups them.

**What is in the side margin.** Positions are measured inward from the stair's side, in millimetres, so the stair's own parts and its railing cannot collide and each contact is definite:

| `support` | Structure in the margin | Flight railing (`mount: posts`) |
|---|---|---|
| `stringers` | stringer, 0 to 40; the treads end at 40 | posts 30 by 30 at 5 to 35, standing on the stringer's top edge; top rail 30 wide at 5 to 35; balusters 12 by 12 at 14 to 26, from the stringer to the rail |
| `solid` | the step cells run the full width | posts 30 by 30 at 15 to 45, standing on the step tops at every second nosing; rail at 15 to 45; balusters at 24 to 36, standing on the steps |
| `hung` | rods 12 by 12 at 0 to 12 | no posts: the rail, at 20 to 50, is carried by a 12 by 12 bracket from each rod; `infill` defaults to `none` |
| spiral (7.8) | none at the column; the outer margin holds the railing only | balusters 12 by 12 at 14 to 26 from the outer edge, one standing on the outer end of each tread; top rail 30 wide at 5 to 35, one chord per facet |

With `mount: wall`, a 40 by 40 handrail runs at 10 to 50 and is carried by brackets, at most 1.2 m apart, that reach from the rail to the wall's face, whatever the distance, so the rail is in contact with the wall it is mounted on. Rods and balusters are never thinner than 12 mm, which keeps every end contact above the support threshold (12.3 S1).

**Children.** `expand` always generates three children: `rail_left` and `rail_right`, of the internal kind `stair_rail`, and `well_guard`, an ordinary `railing`. They can be referenced (`up.rail_left`); one with nothing to build has no cells. A `stair_rail` is built from its parent's stage 2 layout (the flight frames, pitch planes and landing outlines) and has the parameters `side`, `mount: auto | posts | wall | none`, `height`, `infill` and `material`. The stair passes them down:

- `railing: auto | both | left | right | none` sets `mount`. Under `auto`, each side of each flight gets posts unless a wall's nominal face lies within 100 mm of that side for at least 80% of the flight; that side gets `wall`. The free edges of an L or U landing (those that adjoin neither a flight nor a wall) get the same railing at guard height, standing on the landing; that includes the stretch of a U landing's near edge between its two flights, however short.
- `rail: { height:, infill:, material: }` on the stair sets those three on both flight railings and the guard, without touching any other railing in the model. The defaults are 900 mm (36 in) above the pitch plane, and `balusters` (at most 100 mm clear); the other infills are `rails`, `panel` and `none`.
- `well_guard: auto | none`. Under `auto`, a guard runs round each well on the upper floor, 50 mm back from the edge, at the larger of 1.0 m (36 in) and the profile's minimum. It omits the arrival edge, any segment within 100 mm of a wall face, and any segment where another stair's flight, landing or approach stands (the next flight up in a stacked stair). Each omission is listed as `N-GUARD-OMIT`. The guard protects the floor and the flight railing serves the flight; where a flight passes up through its well the two stand 50 mm apart in plan and do not touch.
- `railing: none` and `well_guard: none` are opt-outs: each is listed in the proof report.

### 7.8 Spiral stairs

Parameters: `radius` (outer, default 900 mm), `column` (radius, default 100 mm), `handed: cw | ccw`, and optionally `sweep` or `exit` (the heading on arrival). `at` locates the axis of the column. `facing` is the direction of travel at the first riser, which therefore lies along the radius to the right of that heading for `ccw` and to its left for `cw`. The clear width is `radius − column − m`, the one side margin being at the outer edge. Spirals are built after milestone I4 (15.4).

1. **Risers.** A spiral takes the fewest risers its profile allows: `n = ceil(H / 9 1/2 in)`. The comfort key of 7.3 does not apply, because the going is not chosen until step 3.
2. **The tread angle `α`** is bounded below by the going at the walk line, `r_w = column + 12 in`. A tread is `q` flat-edged wedges (below), so the going a person walks is the sum of `q` chords, and that is what the solver uses and the checker measures: `2·q·r_w·sin(α / 2q) >= G_min`. It is bounded above by headroom, which is a matter of whole treads: the tread standing over tread `i` is `k = floor(2π/α)` steps higher, so the clearance is `k·R − t` (tread thickness `t`, 50 mm), and the platform (below) stands over treads one step sooner. With `c = ceil((h + t)/R)`:

   ```
   α <= 2π / (c + 1)
   ```

   If the interval is empty, `n` is raised by one and the step repeated, within the riser limits; failing that, `E-STAIR-SPIRAL` reports the interval.
3. **Choosing and snapping.** With neither `sweep` nor `exit`, `α = min(30°, α_max)`. Otherwise `α = sweep / (n − 1)`. In both cases `α` is then **snapped** to the nearest value in the interval for which the facet angle `α/q` divides 360 degrees, `q` being the smallest integer giving facets of at most 15 degrees. A requested sweep is therefore honoured to within a fraction of a facet, and the adjustment is reported (`N-STAIR-SPIRAL-SNAP`, with the sweep built). An `α` that cannot be brought into the interval is `E-STAIR-SPIRAL`.

For a 2.7 m rise: `n = 12`, `R = 225 mm`, `c = 10`, `α` between 24.32 and 32.73 degrees, default 30 degrees (`q = 2`, 24 facets, walk-line going 211.4 mm), sweep 330 degrees. For 2.95 m: `n = 13`, `R = 226.9 mm`, `c = 9`, `α` at most 36 degrees, default 30 degrees, sweep 360 degrees. A requested sweep of 300 degrees on the 2.7 m stair gives 27.27 degrees, snapped to 27.69 (26 facets), sweep 304.6 degrees.

**Solids.** The column is a regular prism with a vertex at every multiple of `α/q` (a smooth group); snapping makes that a whole number of facets. Each tread is `q` convex wedge cells, each with one column facet as its inner edge and one chord as its outer edge, so treads meet the column face to face.

**Arrival.** The well is the regular polygon with the same facet angle circumscribed about the circle of radius `radius + 50 mm`. The top step is a **platform** at the arrival level: the sector of angle `2α` following tread `n − 1`, extended outward to the well polygon, so its outer facets lie in the well's side faces, in contact with the slab edge. Those facets are the arrival edge. Each tread and the platform has its own headroom wedge, checked against the stair's own higher treads and platform; the bound in step 2 is what makes it pass, and the obligation is what proves it. The approach zones are boxes of the clear width and the landing depth: at the foot, behind the first riser along the heading of travel; at the top, on the floor beyond the arrival facets, along the radius through the middle of the platform.

### 7.9 Outputs, anchors, obligations

Outputs: `riser_count`, `riser_height`, `going`, `run`, `width`, `clear_width`, `sweep`, and `wells` (one path per floor elevation crossed). Anchors: `foot` (the point at the centre of the first riser, on the surface the stair starts from), `arrival` (edge), `landing` (face), `tread[i]` (the top face of tread `i`). Children: `rail_left`, `rail_right`, `well_guard`. The parameter for the tread's thickness is `tread_thickness`, and the foot is an anchor and nothing else, so no value shares a name with an anchor or a child (3.1 rule 4).

Rule facts are **measured from the cells**, not echoed from the solver (12.3 R1), as the table in 7.2 says. The first riser is measured down to the floor actually under the foot and the last up to the floor actually at the arrival, and the checker finds those two surfaces itself, each within a height window that keeps it from mistaking a roof or an upper floor for them (12.3 R1), so a stair that starts on a slab which is not at its `from` elevation fails. Support is per connected component (S1): every tread must be connected to ground through stringers, rods, column or posts.

### 7.10 Test cases

1. **Model A.** Rise 2.7 m: 15 risers of 180 mm, going 270 mm, run 3.78 m, width 1.0 m, clear width 880 mm. Under the 250 mm loft floor the well starts 332 mm beyond the first riser and runs to the arrival edge: 3.448 m long and 1.0 m wide. Tread 14, which reaches the arrival edge 180 mm below the floor's top, is proven disjoint from the slab. Placed under the ridge, the zone's top at the arrival edge is 4.749 m against a roof underside of 5.52 m at the zone's edge: proven. Placed against the north wall, the underside is 3.795 m at the zone's edge: refuted, with 1.095 m available.
2. **Rise sweeps** under `irc` and `ibc`, 7.3.
3. **Well.** The derived well: proven. The same well shortened by 10 mm: refuted with a witness inside the slab. The same well lengthened by 300 mm at its low end: refuted by G5 (larger than its zones allow).
4. **U fitted** in 7 ft by 10 ft for a 9 ft 6 in rise: 16 risers of 7 1/8 in (181.0 mm), going 268.1 mm, flights 1.017 m wide, eight risers and seven goings per flight (1.876 m in 2.031 m available, the first riser 155 mm in from the near edge), no floor between the flights. R1 measures 16 risers of 181.0 mm, the eighth up to the landing and the ninth up from it, and seven goings in each flight; nothing is measured across the turn. The landing's three free edges, and the 100 mm of its near edge between the two flights, carry a guard.
5. **U that cannot fit** (2.4 m by 2.2 m): `E-STAIR-NOFIT` naming the flight length.
6. **L** with `turn: right`: landing square, both flights within limits, well L-shaped; mirrored in a group, it equals the `turn: left` stair.
7. **Spiral**, 2.7 m: `n = 12`, default proven. For `α` from 20 to 45 degrees in 0.1 degree steps, requested through `sweep` and snapped, the solver accepts exactly the angles for which L1 and R1 are both proven on the built stair: below 24.32 degrees the walk-line going fails, and a sweep giving 38 degrees is `E-STAIR-SPIRAL`; built anyway in a test, it is refuted with 1.75 m under the platform. Every accepted stair has a whole number of column facets and no cell thinner than `MIN_FEATURE`. The platform's outer facets are in contact with the slab edge. At 2.95 m, `n = 13`.
8. **Hung** (model C): rise 3.8 m, 21 risers of 181 mm, going 268.1 mm, treads 81 mm thick (the `irc` gap number, kept under `rules: none`); every tread supported through its rods (12 mm, end contact 1.44 cm²); the rods beside the well lie in its side faces, in contact with the slab edge; deleting one rod pair refutes support for exactly that tread.
9. **Solid** stair on a slab: step 1 and the slab are proven disjoint and in contact.
10. **Beside a wall**: `stair … against w.inside { side: right }` lies with its right side on the face; that side gets a wall handrail whose brackets touch the wall, and no guard; no collision.
11. **Top pin**: changing the rise from 2.7 m to 3.0 m re-solves to 17 risers of 176.5 mm, going 277.1 mm; the arrival edge does not move.
12. **Stacked U** over three levels in one shaft: the lower well's guard omits the segment where the upper flight starts; no collision; both wells proven.
13. **Width**: a 900 mm stair under `irc` is refuted by `stair.width.min` (914.4 mm); a `36in` stair passes; `width: auto` under `ibc` is 44 in.
14. **Foot on the wrong slab**: a stair whose `from` is 40 mm above the slab it stands over is refuted by `stair.riser.even`.
15. **Flight rise**: a 4.1 m straight flight forced with `riser_count: 23` measures 4.1 m from floor to floor and is refuted by `stair.flight.max` (3.835 m).
16. **Open risers** under `irc`, rise 2.7 m: `tread_thickness` resolves to 80 mm and the gap is 100 mm; with `tread_thickness: 50mm` the attested gap rule fails with 130 mm.
17. **Railing and structure**: for each `support` and each `railing` mode, the stair's body and its railings are proven disjoint and every railing component is supported.
18. **Property**: random rises, shapes, widths and profiles produce a verified stair or a diagnostic; never a panic and never an unverifiable stair.
19. **U fitted to a room** (model C's tower): `within` the outline of a room 2.1 m by 4.3 m, rise 3.1 m. 17 risers of 182.4 mm, going 265.3 mm, nine and eight risers, flights 1.0 m wide. The fit reserves 1.0 m of approach at the foot and leaves 2.3 m for eight goings (2.122 m): the first riser stands 178 mm beyond the approach and the arrival edge one going further. The same room 3.3 m deep is `E-STAIR-NOFIT`, naming the approach.
20. **Too short**: a rise of 150 mm is `E-STAIR-SHORT`.
21. **Foot under a roof**: Model A's stair with the roof and the loft floor over its foot measures its first riser to the ground slab, 180 mm, and not to anything above it; with the ground slab removed the foot surface is not found and R1 is refuted (12.3).

---

## 8. Catalogue of built-in kinds

This section is generated from the kind schemas and the class table by `orbit schema --markdown`; CI fails if it is stale. Defaults are those of catalogue version 1, written metric first and imperial in brackets where they differ by module (4.8). Parameters marked (c) may be written as clauses.

**Common to every physical kind.** Base parameters: `material` (the primary roles), `materials` (by role), `through` and `under` (a block or a list: declared targets, added to the automatic ones), `automatic: all | under | through | none` (all; the one opt-out, 4.5), `clear` (0), `cut_by`, `fuse`, `tags: List<Text>`, `rules`, `data: Record` (extra schedule cells), `hidden` (false). Values: `base`, `top`, `height`, `bounds` (the plan bounding rectangle). Anchors: the standard set of 4.3. The tables below list only what a kind adds.

**Common to every free-standing kind.** `on` (c), `at` (c), `facing` (c) or `rotated` (c), `against` (c) with `side`, `base: Height` (the bottom, when it is not the support's top), and `datum` (a block whose frame the plan tuples are read in, 4.2). Vertical extent: `height: Length` or `top: Height`, never both. Sizes read (across, depth, up) in the own frame (4.2).

**Top and cap.** The column "Top" says what a kind does under a floor or roof (4.5). `auto` means the top parameter defaults to the word `auto` and is resolved under the cover above; a kind without it keeps its own height whatever is above. `Trim` and `Resolve` are the cap modes.

### 8.1 Organisation

| Kind | Parameters | Outputs and anchors |
|---|---|---|
| `document` (one per file; a second is `W-DOCUMENT-DUP` and is ignored) | `units: metric \| imperial` (metric), `module: metric \| imperial` (metric; never derived from `units`, 4.8), `length_unit: mm \| m` (mm), `round` (1 mm when `units` is metric; 1/16 in when imperial), `round_secondary` (the other system's `round`: 1/16 in beside metric, 1 mm beside imperial), `dual: Bool` (false), `slope: ratio \| degrees \| percent` (ratio), `feet_zero: Bool` (true), `rules` (irc), `north: Angle` (0), `ground: Elev \| auto`, `catalog: Int`, `views: default \| declared` (default), `title`, `project`, `address`, `designer`, `date: Text` | |
| `level` | `at: Height` (c, required; from the project datum), `storey: Bool` (true), `cut: Length` (1.2 m [4 ft]) | the level's name is its `Elev`; anchor `plane` |
| `group` | `on` (c), `at` (c), `facing` (c) or `rotated` (c), `against` (c), `mirror: none \| x \| y`; children in the body | gives its children a context frame; members by name (`g.w`); `bounds` and the four sides from its children's extents (4.3) |
| `material` | `color`, `opacity` (1), `hatch: none \| concrete \| brick \| stone \| rubble \| timber \| earth \| steel \| insulation \| water`, `cut_color` (the colour with each channel multiplied by 0.6), `edges: Bool` (true) | the built-in materials below |

**Built-in materials and the default material of each role.** Both tables are catalogue data, pinned with the catalogue version.

| Material | Colour | Hatch when cut | | Material | Colour | Hatch when cut |
|---|---|---|---|---|---|---|
| `concrete` | #B8B8B4 | concrete | | `plaster` | #F0EDE6 | none |
| `stone` | #9A948A | stone | | `slate` | #4E5560 | none |
| `brick` | #A65A44 | brick | | `shingle` | #6B5A4A | none |
| `timber` | #B58B5A | timber | | `metal` | #8E969C | steel |
| `steel` | #6E7780 | steel | | `earth` | #7A6A55 | earth |
| `glass` | #A9C8D8, opacity 0.35 | none: one line | | `grass` | #7C9A5B | earth |
| `stucco` | #E6E0D2 | none | | `water` | #7FA9C4, opacity 0.6 | water: broken horizontal lines |

| Roles | Default material |
|---|---|
| `core`, `body`, `inside`, `outside` | `stucco` |
| `slab`, `shaft`, `cap`, the `landing` and steps of a `solid` stair | `concrete` |
| `shell` | `shingle` |
| `stack` | `brick` |
| `frame`, `leaf`, `tread`, `riser`, `stringer`, `landing`, `beam` | `timber` |
| `rod`, `post`, `rail`, `baluster`, `bracket`, `panel`, the `column` of a spiral | `steel` |
| `glass` | `glass` |
| a `terrain`; a `water` | `earth`; `water` |

### 8.2 Building elements

| Kind (class) | Placement and origin | Parameters (defaults) | Top | Values | Anchors | Roles (secondary in brackets) | Hosts |
|---|---|---|---|---|---|---|---|
| `wall` (wall) | `on` a level or a block's top; `along` a path, or `from … to` (4.3). Origin: the path's first point | `top: Height \| auto` (auto) or `height`; `thickness` (200 mm [8 in]; 50 mm to 1.5 m); `justify: outside \| center \| inside \| left \| right`; `edges: Record`; `attach: open \| closed` (open; for wing paths); `root: Elev` (set only by a kind that generates the wall, 6.7) | `auto`, Trim | `path`, `length`, `outline`, `thickness` | a face per segment by label, `<label>.inside`; `left`, `right` on a single segment; `top_path` | `core` (`outside`, `inside`) | door, window, opening; blocks `on` it stand on its centre line |
| `floor` (floor) | `on` a level; `at` (the origin of its frame, and for an automatic outline the region it takes, 4.7) | `outline: Path \| auto` (auto), `holes: List<Path>`, `thickness` (250 mm [10 in]), `drop: Length` (0; lowers the top below the level) | a cover | `outline` (stage 2), `area` | an edge face per outline label; the free runs `west`, `west_1`, … | `slab` | opening; anything `on` it |
| `parapet` (wall) | `on` a floor or a flat roof | `edges: free \| List<Label \| Path>` (free), `height` (900 mm [36 in]), `thickness` (150 mm [6 in]); fused with its support by default | keeps its height; Trim | `path`, `length` | a face per run (`west`, or `west_1`, `west_2` when an edge is split) | `core` | opening |
| `roof` (roof) | `on` a wall, a glazing run or an enclosing mass, or a list of them, or `outline:` with `plate: Elev`; `on` a block for its frame; `joins` | `shape` (gable), `pitch`, `upper_pitch`, `break`, `ridge_dir`, `low: Label`, `overhang` (300 mm [12 in], less on a pitch steeper than 12:12: 6.1), `thickness` (250 mm [10 in]), `edges: Record`, `enclosed: Bool` (true when it stands on members) | a cover | `plate`, `ridge`, `eave`, `outline`, `area` | a face per eave label, `ridge_line`; `top_face` when flat | `shell` | skylight, dormer, opening; generic solids `on` a face |
| `dormer` (roof) | `in` a roof face, `at` | `width` (1.5 m [5 ft]), `setback` (600 mm [2 ft]), `face` (1.2 m [4 ft]), `pitch` (the host's), `overhang` (150 mm [6 in]), `thickness` (150 mm [6 in]), `wall_thickness` (150 mm [6 in]) | a cover for the walls it generates only | `plate`, `ridge` | children `front`, `left`, `right` (walls) | `shell` | via its walls |
| `door` (door) | `in` a wall or glazing face, `at` (default `center`) | `width` (900 mm [3 ft]; 500 mm to 6 m) and `height` (2.1 m [6 ft 8 in]) or `head: Height`: the leaf's nominal size; `sill: Height \| auto` (auto: the floor, 4.4); `swing: in \| out` (in); `hinge: left \| right` (left); and, on the built-in kind only, `style: single \| overhead \| cased` (single), `frame_width` (60 mm [2 1/2 in]), `leaf_thickness` (40 mm [1 3/4 in]) | | `rough_width`, `rough_height` (the void: `width` plus a frame each side, `height` plus a frame over the head), `clear_width`, `mark` | `threshold`, `head_edge` | `frame`, `leaf` | |
| `window` (window) | `in` a wall or glazing face, `at` (default `center`) | `width` (1.2 m [4 ft]) and `height` (1.2 m [4 ft]), or `head: Height`: the unit's overall size, which is the void; `sill: Height` (900 mm [3 ft] above the face's base line); and, on the built-in kind only, `style: fixed \| casement \| double_hung \| slider` (fixed), `frame_width` (60 mm [2 1/2 in]) | | `rough_width`, `rough_height` (equal to the unit), `mark` | `sill_edge`, `head_edge` | `frame` (`glass`) | |
| `opening` (opening) | `in` a wall, glazing, parapet, floor or roof face, `at` | `width`, `height: Length \| full`, `sill` (0), or `profile: Path` in the face frame; `depth: Length \| through` (through; a length makes a niche) | | | | | |
| `skylight` (skylight) | `in` a roof face, `at (u, v)` | `width` (780 mm [2 ft 6 in]) along the eave, `height` (1.18 m [4 ft]) up the slope, `curb` (0) | | `mark` | | `frame` (`glass`) | |
| `stair` (stair) | `from … to`; `at`, `facing`, or `against` with `side`; `on` a block for its frame; `within`. Origin: the centre of the first riser | section 7: `shape`, `width` (auto), `riser_count`, `going`, `max_run`, `nosing`, `tread_thickness` (auto), `pin`, `turn`, `landing_after`, `gap`, `support`, `riser_style: closed \| open`, `railing`, `rail: Record`, `well_guard`, `radius`, `column`, `sweep`, `exit`, `handed`, `hang_from` | | 7.9 | 7.9; children `rail_left`, `rail_right` (`stair_rail`), `well_guard` (`railing`) | `tread`, `riser`, `stringer`, `rod`, `landing`, `column`, `post` | |
| `stair_rail` (railing; generated by `stair` only) | from its parent's layout | `side: left \| right`, `mount: auto \| posts \| wall \| none`, `height`, `infill`, `material` (7.7) | | `length` | | `rail`, `post`, `baluster`, `bracket` | |
| `railing` (railing) | `on` a level or block, `along` a path, or `from … to` | `height` (1.0 m [36 in]), `infill: balusters \| rails \| panel \| none` (balusters), `post_spacing` (1.2 m [4 ft]); posts 40 mm square, balusters 12 mm | keeps its height; Trim | `length` | a face per run | `post`, `rail`, `baluster`, `panel` | |
| `chimney` (object) | free-standing. Origin: its centre | `width` (across), `depth`, `top: Height` (required), `flue: Length` (0), `cap: Length` (0) | stated; Resolve | | | `stack` (`cap`) | opening |
| `column` (object) | free-standing, or `from … to` two elevations. Origin: its centre | `section: (w, d)` (300 mm [12 in] square) or `round: Length` (a diameter) with `facets` (16); `top: Height \| auto` (auto) | `auto`, Trim | | | `shaft` | |
| `beam` (object) | `from … to` two points or faces; `on` a block rests its underside on that block's top. Origin: its start; its own +y runs along the span | `section: (w, h)`, across and up (100 by 200 mm [4 by 8 in]), `top: Height` (if not `on`), `bear: Length` (0; how far each end runs on past its point or into its face. Into a face of a building block it claims its own pocket; into a site block the site yields; past the far face of the block it rests `on` it simply overhangs: 4.5) | stated; Resolve | `length` | `start`, `end` | `beam` | |
| `glazing` (glazing) | `on` a wall (default `along`: that wall's centre line), a floor or a level; `along` a path or `from … to` | `head: Height \| auto` (auto) or `height`; `sill: Length` (0; the bottom rail above its base); `bays` (1.2 m [4 ft]; the run is divided into `max(1, round(L / bays))` equal bays); `rails: List<Length>` (heights above the sill); `mullion: (w, d)` (50 by 100 mm [2 by 4 in]); `justify` (center); `corner_posts: Bool` (true) | `auto`, Resolve | `length`, `area`, `bay` (the equalised width), `bay_count`, `mark` | a face per run | `frame` (`glass`) | door, window, opening, by whole bays (4.4) |

Notes on this table.

- **Doors and windows** bring a frame and a leaf or glass as their own cells inside their void; they reach to within 5 mm of every side of it on which the class requires a margin (the gap the checker allows: `ClassSpec.fill`, 12.3). A door's `width` and `height` are its leaf; its void is larger by the frame, and it is the void's jambs that positions and dimensions measure (8.6). `hinge` is the side the hinges are on, seen from the face the door is placed `in`; `swing: in` opens away from that viewer, `out` toward. On a closed outline that is into and out of the building. `style` decides what else a door is:

  | `style` | Cells | Plan symbol | Swing clearance (L1) | `door.clear.min` |
  |---|---|---|---|---|
  | `single` | frame, with a 12 mm stop on the latch jamb (a `frame` cell), and a hinged leaf | leaf and quarter arc | yes: the sector swept by the leaf through 90 degrees about its hinge axis, with radius `hypot(width, leaf_thickness)`, faceted by the *circumscribed* polygon | measured; `clear_width` is `width` less the leaf thickness and the stop (848 mm for the default door) |
  | `overhead` | frame and a leaf of horizontal panels | the closed leaf, and a dashed rectangle `height` deep inside the room where the door travels overhead | none | not owed (not a hinged door); `clear_width` is `width` |
  | `cased` | frame only | the two jambs | none | not owed; `clear_width` is `width` |

- **`opening`** has no cells, so it owes hosting (H1) and nothing else. With `height: full` it runs from the floor through the whole built height of its host, however the host is capped. In a floor or roof face, `at` is a point in the host's frame and `profile` is drawn in plan. A profile may be any closed path, so a round hole in a floor is `opening in deck at (…) { profile: circle(15cm) }`.
- **`glazing`** is the ribbon window, the window wall and the curtain wall: mullions at the bay lines, horizontal rails at `rails`, glass between, and at a corner of its path either a post or, with `corner_posts: false`, two panes mitred glass to glass. It joins as a member that always butts (4.6), encloses floors and rooms like a wall (4.7), hosts doors and windows by whole bays with a transom over a shorter guest (4.4), carries a roof (6.3), and passes through slabs as one slot (4.5). Frame and glass materials are set with `materials: { frame: …, glass: … }`. In plan it is drawn as its frame members cut and a single glass line.
- **`parapet`** runs along free slab edges (4.7) and keeps its own height under whatever is above it. **`railing`** as a free-standing guard (`railing on tray2 along tray2.outline.edges(west, south)`) satisfies `floor.guard` when it is tall enough.
- **`column`** with no stated top carries what is above it: it stops under the lowest floor or roof over it (4.5), so a slab on a column needs no number.
- **Deferred styles and shapes** are in 1.2.

### 8.3 Generic solids

| Kind (class `object`) | Parameters | Top | Notes |
|---|---|---|---|
| `box` | `size: (w, d, h)`: across, depth, up; or `size: (w, d)` with `height` or `top`; `origin: corner \| center` (corner); `tilt`, `roll: Angle` | keeps its size; Trim | origin at the low corner, or the centre of the base |
| `extrude` | `profile: Path` (closed), `axis: up \| across \| forward` (up), `height` or `top: Height \| auto` (for `up`), `length` (for the others); `tilt`, `roll`; `plan: none \| divider \| encloses` (none) | `auto` with `axis: up`, Trim; otherwise Resolve | `up`: the profile is drawn in plan and extruded upward. `across`: the profile is drawn in the block's y–z plane (first coordinate forward, second up) and extruded `length` along x, centred: bolsters, brackets, steps. `forward`: drawn in the x–z plane (across, up) and extruded `length` along y from the back: arches, shaped panels. For the last two the vertical position comes from `on` (profile z = 0 at the support's top) or from `under` (the profile's highest point at the underside above) |
| `solid` | `shape: Shape`; `tilt`, `roll` | Resolve | a construction tree: `box(…) - cylinder(…)`, `a + b`, `a & b`, `cut(a, plane(…))` (9.3) |

All are free-standing and take the base parameters, so any of them can be `against` a face, `on` a sloped face, `through`, `under`, `fuse`d, a cover, or a host. A non-convex profile is decomposed into convex pieces; each piece becomes a cell. Their one role is `body`. `tilt` (about the own x axis, raising the front) and `roll` (about the own y axis) exist on these kinds only (4.2); a tilted or rolled solid has no edge-face anchors beyond `front`, `back`, `left`, `right`. A generic solid that passes through the band from 100 mm to 1 m above a floor is an obstacle to rooms (4.7). `plan: divider` on an `extrude` makes it bound rooms like a low wall. `plan: encloses` makes a mass (a stone core, a chimney breast the height of the house) close floors, rooms and roof outlines as a wall does: it publishes a `PlanMember` from its footprint, floors fit round it, and a roof may name it in `on`, where it gives no plate and owes no bearing (6.3).

### 8.4 Site

| Kind (class `site`) | Parameters | Notes |
|---|---|---|
| `terrain` | `outline: Path`, `top: Elev`, `base: Elev` (default: 2 m [6 ft] below the lowest `top` among the document's site blocks; `E-RANGE` when it is not below this block's `top`), `at` | a ground or rock mass; root of support; yields to buildings and to earlier terrain (4.5); never a cover. Anchors: a face per outline label, `top_face`, corners |
| `water` | `outline`, `top: Elev`, `depth` | yields to buildings, to terrain and to earlier water; drawn with the water hatch, in plan and in section |
| `lot` | `outline`, `setback: Length` | boundary and setback lines on the site plan; no solid. Its corners and edges are datum features a dimension may end on (13.7) |

### 8.5 Annotation and drawing

These kinds produce no solids.

| Kind | Statement | Parameters |
|---|---|---|
| `space` | `space kitchen on ground at (2m, 1.5m)` | `on` a level, or a block for its frame; `at` (the seed point); `label`; `outline: Path` (overrides detection). Outputs: `outline` (stage 2, usable by other blocks, 4.7); `area`, `perimeter` (stage 5: net of wells and holes, 13.6) |
| `boundary` | `boundary on ground from shell.west.inside to core.left at start(4m)` | a room separator: a line or path that closes spaces and draws as a dashed line; no solid |
| `dimension` | `dimension from shell.sw to front.threshold { offset: 10mm }`; `dimension through [a.sw, b.center, c.se] { axis: x }` | stores anchor references, so it is associative; `on` a level or `of` a view; `axis: aligned \| x \| y \| z \| along(edge)` (aligned); `offset` on paper and `side: left \| right` of the direction measured (13.7) |
| `plan`, `roof_plan`, `site_plan` | `plan p1 of ground` | `cut` (the level's), `depth: Length \| all` (all: everything below the cut is seen), `scale`, `extent: Path \| auto` (auto, 13.2), `dims: auto \| none`, `measure: edges \| centres` (by module, 13.7), `show: Selector` (all) |
| `elevation` | `elevation south_el facing north` | `show: Selector` (all), `scale`, `extent`, `site: profile \| full \| none` (profile, 13.2), `see_through: Bool` (false) |
| `section` | `section a from (0, 3m) to (8m, 3m) facing north`; `on` a block for its frame | `depth` (to the far side of the model), `scale`, `extent`, `show`, `site: cut \| none` (cut: the ground is cut by the section's own plane and poched, 13.2), `see_through` |
| `schedule` | `schedule doors of class(door)` | `columns: List<Text>` (default from the class, 8.6); `group: Bool` (true: one row per mark, with a count, 13.8) |
| `sheet` | `sheet a101 { size: A2, views: [p1, p2] }` | `size` (auto), `size_alt` (the size when issued in the other unit system; auto), `scale` (for views that give none), `views` (views and schedules; an entry may be `{ view: p1, at: (40mm, 60mm) }` to place it by its lower left corner on the paper), `title` (13.8) |
| `camera` | `camera porch { eye: …, target: … }` or `facing` with `distance` | named views for `orbit render` |
| `label` | `label on ground at (…) { text: "…" }` | |
| `line`, `polyline`, `arc`, `circle`, `region`, `text` | inside `symbol` sections only (9.4) | `pen`; `from`/`to`, `points`, `at`, `radius`, `start: Angle` (0, counter-clockwise from the symbol's +x), `sweep`, `outline`, `hatch`, `text`, `size` (a paper length) |

A **selector** says which instances a view shows or a schedule lists: `all`, a block or group by name, `kind(wall)`, `class(door)`, `tag("stone")`, `storey(ground)`, combined with `and`, `or`, `not`. The same expressions are accepted by `orbit` commands that take `--only` (11.3). A selector filters what is drawn or listed; it never changes what is evaluated or proved.

**Default views.** Unless `document.views` is `declared`, a default set is always generated: `plan_<level>` per storey level, `roof_plan`, `elevation_south`, `_east`, `_north`, `_west`, `section_a` (cut along x through the centre of the building's bounds, looking north) and `section_b` (cut along y through the same point, looking west), `site_plan` when terrain or a lot exists, the schedules `doors`, `windows`, `spaces`, and `stairs`, `glazing` and `skylights` when the model has any, and sheets laid out automatically, the first carrying a sheet index (13.8). A default elevation is named by the plan side it shows and titled by its true bearing: the view direction turned by `document.north`, to the nearest of the eight compass points. A declared view with one of those names replaces that default; any other declared view is added to the set. Declaring one section therefore never loses the plans.

### 8.6 Classes

A class is a row of this table (`ClassSpec` and `ClassParams`, 2.3). A kind, built in or defined, gets everything in its class's row: that is the whole of the contract `define … as door` signs (9.4).

| Class | Placed `in` | Contract parameters | Required roles | Margins: sides, bottom, top; fill | Mark; schedule and columns | Plan convention | Owes (12.3) |
|---|---|---|---|---|---|---|---|
| `wall` | | | | | | cut solid; encloses floors and rooms (a `parapet` bounds rooms only) | |
| `glazing` | | | | | G; `glazing`: mark, length, height, bays, area | frame cut, one glass line; encloses | |
| `floor`, `roof` | | | | | | cut solid; `roof` and upper floors dashed on plans below | F1 to F3 (roof); `floor.guard` (floor) |
| `door` | `wall`, `glazing` | `at`, `width`, `height` or `head`, `sill` (auto), `hinge`, `swing` | `frame`, `leaf` | 50 mm, 0, 50 mm; 5 mm | D; `doors`: mark, width, height, rough_width, rough_height, sill, head, level, host | door | H1; fills its void; L1 for its motion and `door.clear.min`, both when it has a hinged leaf |
| `window` | `wall`, `glazing` | `at`, `width`, `height` or `head`, `sill` (900 mm) | `frame` | 50 mm all round; 5 mm | W; `windows`: mark, width, height, sill, head, level, host | window | H1; fills its void |
| `skylight` | `roof` | `at`, `width`, `height` | `frame` | 100 mm all round, on both surfaces; 5 mm | S; `skylights`: mark, width, height, host | skylight (dashed on the plan below) | H1 (sloped); fills its void |
| `opening` | `wall`, `glazing`, `floor`, `roof` | `at`, `width`, `height`, `sill` (0) or `profile` | | 0; none | | opening lines | H1 only (it has no cells) |
| `stair` | | | `tread` | | `stairs`: name, rise, risers, riser, going, width | stair (13.5) | L1 headroom; R1 by profile; S1 |
| `railing` | | | `rail` | | | two lines at the rail's width with a square at each post; bounds rooms | S1 |
| `object` | | | | | | cut solid; an obstacle to rooms when it crosses the band (4.7) | |
| `fixture` | | `width`, `depth`, `height` | | | `fixtures`: name, kind, width, depth, height, level | its `symbol`, else its footprint | L1 for each `clearance` it declares |
| `divider` | | | | | | cut solid; bounds rooms | |
| `symbol` | | | | | | its `symbol`; not physical: no cells are expected and none are allowed | none |
| `site` | | | | | | hatch; root of support | |
| `space` | | | | | `spaces`: name, level, area, perimeter | its label and net area (13.6) | areas attested |
| `annotation` | | | | | | | D1 for dimensions |

Every physical class also owes the general obligations (G1 to G5, C1, C2 for each relation of a block that has cells, S1, E1); the last column lists what the class adds. `tags` named in a rule's `when` (such as `egress`) are part of an instance's facts (12.1). The built-in door and window add the column `style` to their schedules.

**What the contract is.** The contract parameters of a class are the ones the engine itself reads: to place the void (`at`, `sill`, `head` or `height`, `width`), to hand and turn a door (`hinge`, `swing`), and to fill the schedule. Every kind of the class has them, with the class's types and defaults.

- **Sizes.** `width` and `height` are the unit's nominal size. The void is `rough_width` by `rough_height`, two values every hosted kind has: equal to the nominal size unless the kind says otherwise (the built-in door adds its frame; a definition states them in its `void` section, 9.4). Positions on the face, margins, the fill test and dimension chains all measure the void's jambs (4.3, 13.7), for every hosted class.
- **In a definition.** A `param` with a contract parameter's name **is** that parameter: its type must agree (`E-TYPE`), and its default replaces the class's. A contract parameter the definition does not declare exists all the same, with the class default. `height`, `head` and `sill` are resolved before the body is evaluated, so the body reads lengths and never the word `auto` (3.1 rule 2).
- **Names.** Roles and parameters never share a name. A block in a definition's body may not be named like a contract parameter (`E-NAME-CLASS`), which is why the built-in door's sizes are `frame_width` and `leaf_thickness` while its roles are `frame` and `leaf`. A required role is provided by a block of that name, or by any block with the field `role: frame`.
- **Handing.** A defined door is written once, hinged on the left and swinging in. `hinge: right` on an instance mirrors the unit within its void, and `swing: out` turns it to the host's other face; both are applied by the engine, like any mirror (4.2).
- **Built-in only.** `style`, `frame_width` and `leaf_thickness` are parameters of the built-in kinds (8.2), not of the class; a definition has whatever parameters it declares.

---

## 9. The language: OIL 2

The name OIL (Orbit Intent Language) and the `.oil` extension are kept; the old grammar is not. OIL 2 is declarative: a file is a set of statements, their order does not affect meaning (it sets document order, which breaks ties), and there are no variables that change. It is designed to be written by a language model in one pass and corrected from diagnostics.

### 9.1 Lexical rules

- **Comments** run from `//` to the end of the line. A comment directly above a statement, or trailing it on the same line, belongs to that statement (`Record.note`) and survives the round trip. A comment at the end of a body belongs to the body's owner.
- **Identifiers** are `[A-Za-z_][A-Za-z0-9_]*`. Statements end at a newline. A line that begins with a relation word not followed by a colon continues the previous statement; newlines inside parentheses and brackets are ignored. Fields in a body are separated by newlines or commas.
- **Lengths**: a number or a fraction immediately followed by `m`, `cm`, `mm`, `ft` or `in` (`3.5m`, `1/16in`); a compound `12ft 6in` or `6 1/2in`; or marks: `12'`, `6"`, `12'6"`, `12' 6"`, `12'-6"`, `12'-6 1/2"`, `12'-0 1/2"`, `6 1/2"`, `3/4"`. A quote mark directly after a digit is a foot or inch mark, never a string delimiter. A hyphen with no spaces between feet and inches is part of the literal; with spaces it is subtraction. `6 in` with a space is `E-UNIT-SPACE`. The formatter always prints `12'-6 1/2"`.
- **Other literals**: angles `35deg`; percentages `55%`; ratios `10:12`, `7.5:12` and `1:50` (a number on both sides, no spaces); colours `#8B2E1E` or `#8B2E1E80`; strings in double quotes, with `\"` and `\\` as the only escapes; `true`, `false`; a record id: `@` followed by exactly 26 characters of lower-case Crockford base 32 (`0`-`9` and `a`-`z` without `i`, `l`, `o`, `u`), most significant first, with the two spare high bits zero, so the first character is `0` to `7`. Any other spelling is not an id (`E-PARSE` in text, `BadName` in an op, 10.2).
- There is no modulo operator (`%` is only the percent mark); use `mod(a, b)`.

### 9.2 Grammar

```
file      = { item }
item      = let | param | define | for | if | require | defaults | block
let       = "let" IDENT [ "(" IDENT { "," IDENT } ")" ] "=" expr
param     = "param" IDENT ":" type [ "=" expr ] [ body ]
define    = "define" IDENT [ "in" ( "wall" | "roof" | "floor" ) ] [ "as" IDENT ] body
for       = "for" IDENT "in" expr body
if        = "if" expr body [ "else" ( if | body ) ]
require   = "require" expr [ "," STRING ]
defaults  = "defaults" KIND body
block     = KIND [ IDENT ] { clause } [ body ]
clause    = "from" expr "to" expr
          | ( "on" | "in" | "against" | "at" | "along" | "under" | "joins" | "within" | "facing" | "rotated" | "of" ) expr
          | "through" expr { "," expr }
body      = "{" { field | item | section } "}"
field     = ( IDENT | RECORD_ID ) ":" expr
section   = ( "void" | "symbol" | "data" | "anchor" | "clearance" | "motion" ) [ IDENT ] body
type      = tyatom { "|" tyatom }
tyatom    = IDENT [ "(" add [ ".." add ] ")" ]  |  "List" "<" type ">"  |  "(" type { "," type } ")"

expr      = or
or        = and { "or" and }
and       = not { "and" not }
not       = [ "not" ] cmp
cmp       = range [ ( "==" | "!=" | "<" | "<=" | ">" | ">=" ) range ]
range     = add [ ".." add ]
add       = mul { ( "+" | "-" | "&" ) mul }
mul       = unary { ( "*" | "/" ) unary }
unary     = [ "-" ] postfix
postfix   = primary { "." IDENT | "[" expr "]" | "(" [ arg { "," arg } ] ")" }
arg       = [ IDENT ":" ] expr
primary   = NUMBER | LENGTH | ANGLE | PERCENT | RATIO | COLOR | STRING | RECORD_ID | "true" | "false"
          | IDENT | "self" | "host" | "parent" | "view" | "auto" | "none"
          | "(" expr ")"  |  "(" expr "," expr { "," expr } ")"
          | "[" [ expr { "," expr } ] "]"
          | "[" expr "for" IDENT "in" expr [ "if" expr ] "]"
          | "{" IDENT ":" expr { "," IDENT ":" expr } "}"
          | "if" expr "then" expr "else" expr
```

The grammar is LL(2). In a body, `IDENT ":"` (or a record id and a colon: a field of a defined kind whose parameter has lost its name) starts a field and anything else starts a statement, so a field named `section` and a block of kind `section` cannot be confused, and neither can a field named `at` and a clause. `KIND` is an identifier that names a built-in kind or a definition in scope (3.1); an unknown one is `E-KIND-UNKNOWN` with the nearest kinds. `group` is written as a block and stored as its own record kind (2.6). Relation words are reserved only in clause position. Section keywords are reserved only inside `define` bodies. The grammar, the function list of 9.3 and the catalogue are versioned together (10.5).

**Semantics.**

- `block`: creates a record of that kind. Clauses and fields are the same thing; `on ground` is the field `on: ground`. The printer writes relation parameters as clauses in a fixed order and the rest as fields.
- **Bodies.** Statements may stand in the body of the file, a `group`, a `define`, a `for` and an `if`. In the body of any other block a statement is `E-NEST`, with the fix that moves it out beside the block and gives it `in` or `on` that block; nesting there is reserved (1.2). Sections may stand in a `define` only.
- `let x = expr`: a named value, visible in its scope. `let f(a, b) = expr` is a pure function of its arguments; functions cannot recurse. `param x: T = expr`: a named value that is also an input: at file level a design parameter of the document (`--set x=…` on any command that evaluates, 11.3), in a `define` a parameter of the kind. Its optional body gives `doc`, `step`, `soft: (lo, hi)`, `choices: [a, b, …]`, `any: true` (values outside `choices` are accepted with a warning) and `handed: true` (on an enum of two words: a mirrored instance exchanges them, 4.2) (2.3); a hard range is part of the type: `Length(40cm..2.4m)`. The bounds of a range, of `soft` and the entries of `choices` may be expressions over parameters declared earlier in the same body: `param leaf: Length(40cm..width - 10cm)`.
- Types: `Number`, `Int`, `Bool`, `Text`, `Color`, `Length`, `Area`, `Angle`, `Slope`, `Percent`, `Elev`, `Height`, `Dir`, `Point`, `Path`, `Pos`, `Shape`, `Material`, `Level`, `Label`, `Face`, `Asset`, `Block` or `Block(kind)`, `List<T>`, a tuple `(T, T)`, and an enum written as its words: `left | right`. `Path | auto` is a type or a word.
- `for i in a..b { … }`: one instance of each body statement per integer in the half-open range (or per element of a list). The loop is a scope of its own for `i` and for the `let`s written directly in it, so two loops may both use `i`. A block named `p` in the body belongs to the enclosing body: it is `p` inside its own iteration, and a list outside it, indexed by ordinal from 0 (`p[0]`, `p[len(p) - 1]`); inside the loop `p[index(i) - 1]` is the previous iteration's (3.1).
- `if c { … } else { … }`: the body's statements exist only when the condition holds. Each arm is a scope for its own `let`s. A block name may be declared in one arm only (`E-NAME-DUP` otherwise); to vary a block by a condition, write it once and choose its fields with `if … then … else …`.
- `require c, "message"`: an author's invariant. It becomes a rule obligation (12.3 R1) and fails with the message and the values involved.
- `defaults wall { thickness: 8in }`: parameter defaults for a kind within the enclosing body (4.8).
- `define`: 9.4.

### 9.3 Built-in functions

The complete list; anything else is `E-NAME-UNKNOWN`. Arguments are positional unless shown with a label; `d`, `w`, `h`, `r` are lengths, `p`, `q` points or offsets.

| Group | Functions |
|---|---|
| Numbers | `min(a, b, …)`, `max(a, b, …)`, `abs(x)`, `mod(a, b)`, `clamp(x, lo, hi)`, `lerp(a, b, t)`, `sum(list)`: accept any one dimension and return it. `sqrt(x)`: a `Number`, or an `Area` giving a `Length`. `floor(x)`, `ceil(x)`, `round(x)`: take a `Number` and return an `Int`, so `floor(run / 1.2m)` counts whole bays, and counts them the same however the lengths were typed (the tie rule of 2.2). `floor(x, step)`, `ceil(x, step)`, `round(x, step)`: take any one dimension and return it rounded to a multiple of `step` (`round(w, 1in)`); a dimensioned value without a step is `E-TYPE`, because its result would depend on the unit. `sin(angle)`, `cos`, `tan`, `atan2(y, x) → Angle`, `angle(slope) → Angle`, `slope(angle) → Slope`. `len(list) → Int`, `index(i) → Int` (the ordinal of a loop variable's current iteration) |
| Paths | `rect(w, d, at: p)`: closed, `w` across (x) and `d` deep (y), its corner at the origin or at `at`, counter-clockwise from that corner, edges `south` (the first, along x), `east`, `north`, `west`. `poly(p0, p1, …)`: closed. `polyline(p0, p1, …)`: open. A vertex is a tuple, read in the frame of the field that holds the path, or a point (an anchor, `B.at(…)`, `world(…)`), which is fixed; the two may be mixed, and the first or last vertex of a `polyline` may be a face (4.3). Both accept one list instead, and an argument label names the edge that **starts** at that point: `poly(south: (0, 0), east: (8m, 0), (8m, 5m), (0, 5m))`. `ell(w, d, notch_w, notch_d, corner: ne)`: outer edges keep their compass labels; the two notch edges are `notch_south`, `notch_west` and so on, by the way they face. `circle(r, facets: n)` (24 facets unless given) and `regular(n, r)` (`r` is the circumradius): closed, centred on the origin, the first vertex on +x, edges `f0`, `f1`, …. `arc(center, r, from: angle, to: angle, facets: n)`: open. `wing(face, at, width, depth, angle: a)`: open, edges `near`, `outer`, `far` (4.6) |
| Path methods | `.edges(a, b, …)` (the sub-path of those consecutive edges), `.edge(label)`, `.edge(label, from: d, to: d)` (part of one edge), `.offset(d)` (toward the outside: the right of travel), `.inset(d)`, `.moved(v)`, `.turned(angle)`, `.mirrored(x \| y)`, `.reversed()`, `.closed()`, `.with_holes(list)`, `a + b` (joins two open paths end to start), and the values `.length`, `.area`, `.width`, `.depth` (of its bounds in the frame it was written in), `.center`, `.start`, `.end`, `.points`. A method that moves vertices is `E-PATH-MIXED` on a path that mixes fixed and as-written ones, and clears the faces its ends lay on |
| Positions on a face | `center`, `left(d)`, `right(d)`, `start(d)`, `end(d)`, `from(p, d)`, `spread(i, n)`, `bay(i)`: each returns a `Pos` (4.3); `pos + d` and `pos - d` move one along the face |
| Points and directions | `world(x, y)`, `world(x, y, z)`, `B.at(x, y)`, `B.at(x, y, z)` (a point measured from block `B`'s origin along its axes, 2.2), `mid(p, q)`, `dist(p, q)`, `point_on(path_or_edge, d)` (the point at distance `d` from its start), `foot(p, edge_or_face)`, `toward(p) → Dir`, `polar(d, angle)` (the offset of length `d` at that angle from +x); `p - q` is the offset between two points and `p + v` moves a point, the offset being read along the axes of the block the point came from (2.2); members `.x`, `.y`, `.z` |
| Shapes | `box(w, d, h)`, `cylinder(r, h, facets: n)`, `prism(path, h)`, `cut(shape, plane)`, `union(list)`, `inter(list)`; operators `+` (union), `-` (difference), `&` (intersection). Every constructor also takes `at: p`, `facing:` or `rotated:`, `tilt:`, `roll:`, placing it inside the shape's own frame |
| Planes and scales | `plane(point, normal)`, `plane3(p, q, r)`, `scale(paper, real)` (so `scale(1/4", 1')` is 1:48) |
| Selectors | `all`, `kind(k)`, `class(c)`, `tag(text)`, `storey(level)`; combined with `and`, `or`, `not` (8.5) |
| Text | `text(value)`: any value as text. A length, area, elevation or slope stays a quantity inside the text and is formatted by the unit policy of the drawing it appears in (2.2). `a + b` joins two texts |

`rect` has one origin rule everywhere: its corner. A path is read in the frame of the field that holds it (4.2): the block's own frame for `outline`, `holes`, `profile` and `shape`, the context frame for `along`. So `rect(20m, 14m, at: (-4m, 2m))` as the outline of a block with no `at`, and `rect(20m, 14m)` on the same block with `at (-4m, 2m)`, give the same solid but different own origins; anything later placed `on` that block by a tuple is measured from the block's origin, and `W-ON-OUTSIDE` (4.2) catches the mistake the first form invites. A `Shape` is a construction tree; it becomes cells when a `solid` block evaluates it in its own frame.

### 9.4 Defining kinds

`define` makes a kind from blocks. It is the counterpart of a GDL library part, without a transformation stack and with types (16.4 compares the two feature by feature).

```
define casement in wall as window {
  param width:  Length(40cm..2.4m) = 90cm { step: 5cm }
  param height: Length(40cm..2.4m) = 1.2m
  param hand:   left | right = left { handed: true }
  param stile:  Length = 6cm { soft: (4cm, 10cm) }
  let depth   = min(host.thickness, 12cm)
  let hinge_x = if hand == left then 0 else width
  require width <= 2 * height, "a casement wider than twice its height will sag"

  void { profile: rect(width, height) }

  solid frame {
    shape: box(width, depth, height) - box(width - 2 * stile, depth, height - 2 * stile, at: (stile, 0, stile))
    material: timber
  }
  box pane { size: (width - 2 * stile, 6mm, height - 2 * stile), at: (stile, depth / 2 - 3mm, stile), material: glass }

  symbol {
    line from (0, 0) to (width, 0) { pen: cut }
    line from (0, depth) to (width, depth) { pen: cut }
    line from (0, depth / 2) to (width, depth / 2) { pen: fine }
    if view.detail != coarse {
      arc at (hinge_x, 0) { radius: width, start: if hand == left then -30deg else 180deg, sweep: 30deg, pen: fine }
    }
  }
  data   { type: "casement " + text(width), hand: hand }
}

casement in shell.east at center { sill: 90cm, hand: right }
```

- **Schema and values.** The body's `param`s are the kind's parameters. Its `let`s and `param`s are its values, readable from outside as `w1.depth`. Its named blocks are members (`w1.pane`) and are also the kind's **roles**, so `materials: { frame: oak }` works on an instance, and the block named `frame` is what gives this window the role its class requires (8.6); a role is primary, and so follows `material:`, unless the block's own material is transparent (4.8), so `casement … { material: oak }` leaves the pane glass. A param, let, block or section of a definition may not take the name of a standard member (`front`, `top`, `center`, …), and a block may not take the name of a contract parameter of the class (`width`, `sill`, …); both are checked at import (3.1 rule 4). `self.mirrored` is true in a mirrored instance, for the rare body that must know. From outside, members are referenced by record id (2.4), so renaming `pane` breaks nothing.
- **One body per material, and no hidden collisions.** Blocks of one instance that share a material form one body, so no joint is drawn between them. They are concatenated, never subtracted (4.5): two members that run through each other are refuted exactly as two top-level blocks would be, and an intended overlap is declared with `fuse:` or `cut_by`.
- **Class.** `as window` gives the kind a class, which is a row of the class table (8.6) and nothing else: the faces it may be placed in, its contract parameters (which a `param` of the same name declares, as `width` and `height` do above), the roles it must provide, its hosting margins, its mark and schedule, its plan convention (13.5) and the obligations the checker expects of it (12.3). A hosted definition may be a `window`, `door`, `skylight` or `opening`; a free-standing one an `object` (the default), a `fixture`, a `divider` (which bounds rooms, 4.7) or a `symbol` (below). A definition that does not provide what its class requires is refused at import (`E-CLASS-CONTRACT`, naming what is missing), not later by a failed proof.
- **Hosted definitions.** `in wall` (or `roof`, `floor`) makes the kind hosted. **Its frame** is the host's face frame moved to the unit's bottom-left corner and labelled like every own frame: x along the face, y into the host, z up the face (up the slope on a roof; the plan direction `v` on a floor). So `box(w, d, h)` reads width, depth, height, and a face position `(u, v)` is `(x, z)`.
- **`void { profile, depth }`** is the hole in the host; a hosted definition needs nothing else. The default is `rect(width, height)` through the host; any closed profile is allowed (`void { profile: circle(d / 2) }` for a porthole); a `depth` makes it a niche; `void: none` hosts the unit without cutting (a wall light). The bounds of the void profile are the values `rough_width` and `rough_height` (8.6); a definition that declares no `width` or `height` gets those from the same bounds, read-only.
- **Doors.** The `door` class requires the roles `frame` and `leaf` and one more statement, which is where a defined door says how it moves: `motion { leaf: leaf, hinge: (0, depth, 0), angle: 90deg }` names the leaf block and a point on the vertical hinge axis, from which the engine builds the swing clearance (L1) and the plan arc exactly as it does for the built-in door; or `motion: none`, for a sliding or folding door, which owes no clearance and is listed in the proof report as a door without one. So a sliding door is a definition, not a missing built-in:

  ```
  define sliding_door in wall as door {
    param width: Length = 1.8m
    param height: Length = 2.1m
    let depth = min(host.thickness, 10cm)
    motion: none
    solid frame { shape: box(width, depth, height) - box(width - 10cm, depth, height - 5cm, at: (5cm, 0, 0)), material: timber }
    box leaf  { size: (width / 2, 4cm, height - 5cm), at: (5cm, depth / 2, 0), material: glass }
    box fixed { size: (width / 2 - 10cm, 4cm, height - 5cm), at: (width / 2 + 5cm, depth / 2 - 4cm, 0), material: glass }
    symbol { line from (5cm, depth / 2 + 2cm) to (width / 2 + 5cm, depth / 2 + 2cm) { pen: outline } }
  }
  ```
- **Free-standing definitions** have the own frame of 4.2 (origin on the ground, +x across, +y forward, +z up) and take `on`, `at`, `facing` or `rotated`, and `against`. Their extent, used for `against`, for centring and for the values `width`, `depth` and `height` when the definition does not declare them, is computed from their blocks (4.3). A definition that declares `param height: Length | auto = auto` takes part in the vertical rule like a wall (4.5), and its body reads the resolved height:

  ```
  define pier as object {
    param width:  Length = 60cm
    param depth:  Length = 60cm
    param height: Length | auto = auto
    let cap_t = 12cm
    box shaft { size: (width, depth), height: height - cap_t, material: stone }
    box capstone on shaft at (-5cm, -5cm) { size: (width + 10cm, depth + 10cm, cap_t), material: concrete }
  }
  pier p1 on bed against ledge.south at start(3m)
  ```

  `p1` rises to the slab above it, its capstone under the slab and its shaft 120 mm shorter, with no number on the instance. This works because a plan extent never reads a height (3.2). Any other definition keeps its height under whatever is above.
- **`as symbol`** makes a kind that is only a mark on a drawing: an electrical outlet, a north point, a survey marker. It has a `symbol` section, `data` and anchors, and no solids (a solid in its body is `E-CLASS-CONTRACT`). It is not physical, so it owes nothing and an empty instance is not an error.
- **`symbol`** is the plan symbol. It is drawn in the plan with the 2D kinds of 8.5: its x is the definition's x and its y is the definition's y for a wall host (into the wall) and for a free-standing kind, or z for a roof or floor host. Pens are `cut`, `outline`, `fine`, `hidden`, `center` and `above` (13.5). Inside it, `view.kind` is `plan`, `roof_plan` or `site_plan`; `view.scale` is the view's scale; `view.detail` is `coarse`, `medium` or `fine` (13.5); `view.state` is `cut`, `above` or `below`, the instance's position relative to the view's cut; `view.cut` is the cut's elevation. Lengths in a symbol are model lengths, except a `text`'s `size`, which is a length on paper. Without a symbol the plan shows the cut and projection of the solids. Strokes drawn with the `cut` and `outline` pens must stay within the solid's plan bounds grown by 50 mm (`W-SYMBOL-DRIFT`); swings and centre lines, drawn `fine`, may leave them.
- **`data`** adds or replaces cells of the schedule row, which otherwise holds the parameters; an instance adds more with its own `data:` field. A text cell keeps its lengths as quantities, so `"casement " + text(width)` prints in the units of each sheet (2.2). A defined kind publishes no drag handles of its own in this version (1.2).
- **`anchor`** and **`clearance`** add named anchors and volumes that must stay empty (12.3 L1):

```
define cooker as fixture {
  param width: Length = 90cm
  box body { size: (width, 60cm, 90cm), material: steel }
  anchor flue { at: (width / 2, 30cm, 90cm) }
  clearance apron { shape: box(width, 1m, 2m, at: (0, 60cm, 0)) }
  symbol { region { outline: rect(width, 60cm), pen: outline } }
}
cooker stove on ground against kitchen.north.inside at start(1.2m)
```

  The cooker's back is flush with the wall and its `width` runs along it; the body projects 600 mm into the room, a metre in front of it must stay clear, and `stove.flue` is a point a flue can be placed at. The size reads (across, depth, up) here exactly as it does for the hosted casement and for a box standing free.

**The prelude.** The catalogue ships a few definitions written in OIL itself (`Catalog.prelude`, 2.3): `casement` and `sliding_door` as above, and `double_door`. They are ordinary definitions, versioned with the catalogue; a file's own definition of the same name takes precedence and draws `W-SHADOW-BUILTIN`.

### 9.5 Diagnostics designed for model-written source

| Mistake | Diagnostic and fix |
|---|---|
| `width: 3.5` | `E-UNIT-MISSING`; fix `3.5m` when the document is metric, `3.5ft` when imperial |
| `width = 3m` in a body | `E-PARSE-FIELD`; fix `width: 3m` |
| `height: width * 2` on a block | `E-NAME-SELF`; fix `self.width` |
| `window on shell.south` | `E-RELATION`: a window is placed `in` a face; fix |
| `height: loft` | `E-TYPE-ELEV`: `height` is a length and `loft` an elevation; fix `top: loft` |
| `shape: "gable"` | `E-ENUM-QUOTED`; fix `gable` |
| `shell.front` on a rectangle | `E-ANCHOR` listing `south, east, north, west` |
| `rof top on shell` | `E-KIND-UNKNOWN`; fix `roof` |
| `# a comment` | `E-COMMENT`; fix `//` |
| `pitch: 9/12` | `E-TYPE`; fix `9:12` |
| `window … at (2m, 1.5m) { sill: 90cm }` | `E-PARAM-BOTH`: the height is given twice; fix removes the `v` |
| `for i in 0..floor(run / 1.2m)` with `run / 1.2` | `E-TYPE`: a length divided by a number is a length; fix `run / 1.2m` |
| a wall that stops one thickness short of its neighbour | `W-WALL-NEAR`; fix `justify: left` or `to <face>` |
| `box b on yard at (1m, 4m)` landing outside `yard` | `W-ON-OUTSIDE`; fix `at yard.sw + (1m, 4m)` |
| `group wing at (8m, 2m) facing 30deg` | `E-TYPE`: `facing` takes a direction; fix `rotated 30deg` |
| `through: none` | `E-TYPE`: `through` lists blocks; fix `automatic: under` |
| `window w1 in shell.south { … }` written inside the body of `wall shell` | `E-NEST`; the fix moves it out beside the wall |
| `door in partition`, where `partition` has three segments | `E-ANCHOR` listing its faces |
| a block named `frame` beside `param frame` in a `define … as window` | `E-NAME-DUP`; and a block named `width` there is `E-NAME-CLASS` |

`orbit schema --card` prints a one-page reference (statement form, relation words, kinds with their most-used parameters, literals) sized for a prompt. Every example in this document and in the catalogue is parsed, evaluated and verified in CI. The sources of 9.6 to 9.8 are files under `models/`, completed where this document prints an excerpt, and they are run through `orbit prove` from the day the foundation can evaluate them (15.2), so a contradiction between an example and the rules is found by a machine before it is found by an implementer.

### 9.6 Model A: the starter house (complete source)

```
// Starter house: one storey and a loft under a gable roof.
document { units: metric, module: metric, rules: irc, catalog: 1, title: "Starter house" }

level ground at 0
level loft   at 2.7m

wall  shell on ground along rect(8m, 6m) { top: loft + 90cm }
floor slab  on ground
floor deck  on loft
roof  attic on shell { shape: gable, pitch: 9:12, overhang: 45cm }

door     front in shell.south at center
window   in shell.south at left(1m)
window   in shell.south at right(1m)
window   in shell.north at center { width: 1.8m }
window   in shell.east  at center
window   in shell.west  at center { sill: loft + 90cm, width: 90cm, height: 1.1m }
skylight in attic.south at (5.5m, 55%)

stair up from ground to loft at (2m, 3m) facing east

space living   on ground at (4m, 1.5m)
space sleeping on loft   at (1m, 3m)
```

What the defaults do. The ridge runs along the longer side, so `attic.south` exists. The slab extends under the walls and the loft floor fits inside them (4.7). The gable walls rise to the roof underside and the eave walls are bevelled to it (6.6). The stair is 1.0 m wide, solves to 15 risers of 180 mm and a 270 mm going, sits under the ridge, cuts its own well in `deck`, and gets railings on both sides and a guard round three sides of the well. Windows are 1.2 m square with a 900 mm sill; the west window gives its sill as an elevation, sits wholly in the gable above the wall's stated top (legal, because hosting is proved against the wall as built, 4.4), and belongs to the loft storey and its plan. The door is 900 by 2,100 mm, starts at the floor and swings in. The skylight is 1.10 m below the ridge, well clear of the 288 mm it needs (6.8). No statement repeats a number another statement owns. `orbit draw` produces the default sheet set with no further input.

Three additions show the vertical rule (4.5); they are part of the acceptance test for this model. `wall p on ground from (6.4m, 3.9m) to shell.north.inside` is a partition with no top: it ends square against the north wall, takes `loft` as its nominal top (`N-AUTO-LEVEL`) although the roof is also over it, and is trimmed under `deck`, which runs over it. `column c on ground at (6.4m, 2m)` rises to the underside of `deck` and carries it. Neither needs a number, and neither collides with the slab above. `door study in p at center` names the wall, not a face: `p` has one segment, so the door goes in its right-of-travel face and `N-DOOR-SIDE` says which room it swings into. A fourth case tests the rule and not the model: with `top:` removed from `shell`, the shell stops at `loft` (`N-AUTO-LEVEL`) and the roof sits there, so the gable window and the stair's headroom are refuted by name. A wall never silently grows to a roof two storeys up.

### 9.7 Model B: the Tudor (excerpt)

```
document { units: imperial, module: imperial, round: 1/16in, rules: irc, catalog: 1 }

level first  at 0
level second at 9ft 6in
let   plate = second + 8ft 6in

defaults wall { thickness: 8in, material: stucco }
defaults roof { thickness: 10in, overhang: 1ft, material: slate }

wall  main on first along rect(34ft, 26ft) { top: plate }
floor slab on first
floor f2   on second
roof  big  on main { shape: gable, pitch: 10:12, ridge_dir: east }

// Front cross gable: 14 ft wide, 4 ft proud, its ridge below the main ridge.
wall  bay   on first along wing(main.south, left(6ft), 14ft, 4ft) { top: plate }
roof  front on bay joins big { shape: gable, pitch: 12:12, ridge_dir: north }
door  entry in bay.outer at center { width: 3ft, height: 6ft 8in, tags: ["egress"] }
window in bay.outer at center { sill: second + 2ft 6in, width: 3ft, height: 4ft 6in }

dormer d1 in big.south at 26ft { width: 5ft, setback: 3ft, face: 4ft, pitch: 12:12 }
window in d1.front at center { width: 2ft 6in, height: 3ft, sill: 6in }

// Chimney breast against the inside of the east wall, up through the upper floor and the roof.
chimney stack on first against main.east.inside at start(15ft) through f2, big {
  width: 4ft, depth: 2ft 6in, top: big.ridge + 2ft, material: brick
}

stair hall from first to second within rect(7ft, 10ft, at: (14ft, 12ft)) facing north { shape: u, turn: left }

// Attached garage with a lower roof of its own that stops against the main wall.
wall garage on first along wing(main.west, left(3ft), 20ft, 12ft) { height: 8ft, attach: closed }
roof garage_roof on garage { shape: gable, pitch: 8:12, ridge_dir: east }
door in garage.outer at center { width: 9ft, height: 7ft, style: overhead }

// Half-timber trim: boards set against the stucco, either side of the gable window.
for i in [0, 1, 4, 5] {
  box stud against bay.outer at spread(i, 6) { size: (6in, 1in, 7ft), base: second + 1ft, material: timber }
}
```

Notes. One wall block spans both storeys and so belongs to both; upper windows give their sills as elevations and are listed on the second storey. `slab` extends under the main house, the bay and the garage; `f2` fits inside `main` and runs through the open mouth of the bay (4.7). The position of each wing is an ordinary `Pos` passed as an argument, and its faces are `near`, `outer` and `far` whichever way it points. The bay is as tall as the main wall, so `attach: open` opens that wall behind it through its whole height; the garage is `closed`. `front` is extended 8.51 ft into `big` until its ridge (26.18 ft) dies into the main slope; the valleys, their start a little outside the reflex corners on the top surface (the steeper shell is thicker), and their continuation across the eaves are consequences (6.11 test 8). The dormer's cheeks stand on the main roof, and its window's 6 in sill is measured from the roof surface at the inside of its front wall (6.7). A roof `on` a wing takes the rectangle the wing encloses and closes it along the host face (6.3): `front` joins `big`, so its closing edge is open and the part runs on into the main slope; `garage_roof` does not, so its closing edge abuts the main west wall, which rises well above its ridge (15.67 ft against a plate of 18 ft), and it is an assembly of its own. The chimney is 4 ft along the wall and stands 2 ft 6 in into the room, the trim boards are 6 in wide and 1 in proud, and neither statement contains a coordinate. The garage door is drawn as an overhead door and owes no swing. The stair is fitted to its well: 16 risers of 7 1/8 in. The omitted remainder is partitions (walls `from` one inside face `to` another, with no tops), the remaining windows and doors, spaces and sheets.

### 9.8 Model C: Fallingwater (excerpt)

```
document { units: metric, module: metric, rules: irc, catalog: 1 }

level stream at -4.2m { storey: false }
level living at 0
level second at 3.1m
level third  at 5.9m

material ochre    { color: #E3C690, hatch: concrete }
material rubble   { color: #8A8378, hatch: rubble }
material cherokee { color: #8B2E1E }

let slab_t = 40cm
// The parapets are 85 cm, lower than a modern guard: the trays opt out of the guard rule, and the report says so.
defaults floor   { thickness: slab_t, material: ochre, rules: none }
defaults parapet { height: 85cm, thickness: 18cm, material: ochre }
defaults terrain { material: rubble }

// The site. Each mass is placed by its corner. A later mass yields to an earlier one, water to rock, all of it to the house.
terrain ledge at (-4m, 2m)  { outline: rect(20m, 14m), top: living - slab_t }
terrain cliff at (16m, 6m)  { outline: rect(8m, 12m),  top: second + 1.2m }
terrain bed   at (-8m, -8m) { outline: rect(30m, 24m), top: stream - 50cm }
water   run   at (-8m, -8m) { outline: rect(30m, 9m),  top: stream, depth: 50cm }

// First tray: bears on the ledge and cantilevers over the stream. Everything on it is measured from its corner.
floor   tray1 on living at (-1m, -5m) { outline: rect(15m, 10m) }
parapet rim1  on tray1 { edges: [west, south, east] }

// Hatch and hung stair from the living room down to a plinth in the stream.
stair plunge from plinth.top to living on tray1 at (6.6m, 6m) facing north {
  pin: top, support: hung, riser_style: open, width: 1.1m, railing: none, well_guard: none, rules: none
}
box   plinth on bed at plunge.foot - (80cm, 1.2m) { size: (1.6m, 1.4m, 90cm), material: ochre }

// Bolsters under the tray, two on each side of the stair, measured from its foot so the lane it hangs in cannot close.
for i in 0..4 {
  extrude bolster against ledge.south at from(plunge.foot, (i - 1.5) * 3.6m) under tray1 {
    axis: across, length: 80cm, material: ochre
    profile: poly((0, 0), (3.6m, 0), (3.6m, -40cm), (2.4m, -40cm), (2.4m, -80cm), (1.2m, -80cm), (1.2m, -1.2m), (0, -1.2m))
  }
}

// Stone core: stands on the ledge, closes the rooms round it, and, because its top is stated, passes through every tray.
extrude core on ledge at (10m, 40cm) { profile: rect(3.4m, 2.8m), top: third + 4.2m, plan: encloses, material: rubble }

floor   tray2 on second at tray1.at(3m, 80cm)  { outline: rect(9m, 13m) }
parapet rim2  on tray2
floor   tray3 on third  at tray2.at(2m, 4.2m) { outline: rect(6m, 9m) }
parapet rim3  on tray3

// Ribbon window on a stone sill wall; glass meets glass at the corner; a door takes one bay and the sill under it.
wall    sill1  on tray1 along polyline((3.4m, 1.4m), (11.6m, 1.4m), (11.6m, 6.8m)) {
  height: 95cm, thickness: 30cm, material: rubble
}
glazing ribbon on sill1 { bays: 1.1m, rails: [1.1m], materials: { frame: cherokee }, corner_posts: false }
door    terrace in ribbon.south at bay(2) { swing: out }

// Trellis over the drive: beams resting on a stone wall and seated in the cliff.
wall drive_wall on ledge from (15m, 9m) to (15m, 14m) { top: second, thickness: 50cm, material: rubble }
for i in 0..5 {
  beam trellis on drive_wall from drive_wall.west to cliff.west at spread(i, 5) {
    section: (25cm, 50cm), bear: 40cm, material: ochre
  }
}
```

Notes. World coordinates appear only where the design begins: the corners of the four site masses and of the first tray. Everything else is placed by meaning. The numbers below were checked by script against the rules of sections 4 to 7; the file is a CI fixture (9.5).

- Every block that others stand on has an `at`, so its frame starts at its own corner (4.2): what stands on `tray1` (`sill1`, the stair) is written in tray coordinates and moves with the tray, and `core` and `drive_wall` are written in the ledge's. The upper trays are placed with `tray1.at(…)` and `tray2.at(…)`, which measure along the lower tray's own axes; turn `tray1` and the whole house turns with it. No site mass states a `base`: they share one, 2 m below the stream bed (8.4).
- `rim2` and `rim3` take the free edges of their slabs; all three parapets are fused with their slabs, so no joint is drawn. A parapet's height is its own (4.5 rule 1): `rim1` under `tray2` and `rim2` under `tray3` stay 850 mm high. Because 850 mm is under the 36 in the `irc` profile asks of a guard, the trays carry `rules: none`; the proof report lists the three opt-outs, and without them `floor.guard` fails on every tray, which is the correct verdict for this house.
- The stair is pinned at its top: the arrival edge is 6.6 m and 6 m from the tray's corner, 21 risers of 181 mm descend southward beneath the tray on a 268 mm going, and each tread hangs from the tray by rods; beside the hatch the rods run up its side faces (7.7). The hatch is 3.63 m long and ends 0.82 m short of the sill wall's inner face; the top approach, 1.1 m deep, stops 0.3 m short of the core. The plinth is placed from where the foot lands (the offset is read along the stair's own axes) and reaches far enough south to carry the whole bottom approach, and the stair's rise is taken from the plinth's top. The two statements depend on each other through different halves of their placement, plan and height, which is not a cycle (3.2). The plinth and the foot lie below the lowest storey level and belong to the `living` storey (4.1); its plan shows the part of the plinth that projects beyond the tray's edge, seen from above (13.2). `rules: none`, `railing: none` and `well_guard: none` are each listed in the report; the unguarded hatch is covered by the tray's own opt-out.
- The bolsters are `against` the ledge's south face and `under` the tray; neither their plan position nor their height is a number. `from(plunge.foot, d)` measures along the face from the foot of the stair, so their centres fall 5.4 m and 1.8 m to each side of it and the nearest is 0.85 m clear of the stair's edge wherever the hatch is moved. (Placed by `start(4m + i * 3.6m)`, as an earlier revision of this example had them, the second bolster stood in the stair: C1 and L1 both refute that, and the report offers the smallest plan move that clears it, 12.4.) Their profile is drawn in section (forward, up) and extruded 800 mm across. The two loops both call their variable `i`; each loop is its own scope (3.1).
- `core` states its top, which is above three slabs, so it passes through them (`N-AUTO-CUT`, three times). `plan: encloses` makes its faces close the rooms and floors round it as a wall would (8.3), so the walls of the full model end on it (`to core.west`) and the living room's area leaves it out. `ribbon` states no head and stops under `tray2`, which lies over the whole of both its runs: level, at 2.70 m. Its path is the centre line of the sill wall it stands on, and its south run, 8.2 m long, has seven bays of 1.171 m.
- `terrace` takes the third bay of the south run. Its void is the 1.121 m between the two mullions and its leaf 1.001 m, the bay less a mullion and less its own frame (4.4, 8.6). Its sill defaults to the floor, so it also takes the 950 mm of sill wall beneath that bay (`N-AUTO-CUT`), its leaf stands 2.1 m high, and a transom of glass closes the gap between its head and the ribbon's.
- The trellis beams rest on the drive wall. `drive_wall.west` is the face that looks west, whichever way the wall was drawn (4.3); the span runs along that face's normal in the sense that reaches `cliff.west`, across the wall's top. The 400 mm of `bear` is an overhang at the wall and a seat in the rock at the cliff, which yields (`N-SEATED`); no pocket is cut in either.

The omitted remainder, each in the form the full model uses: the stone tower and the walls that carry the upper trays (`wall tower on tray1 along polyline(…) { top: third + 2.3m }`, which pass through the trays above them); walls that end on a face at each end (`wall back on tray1 from tower.east to core.west at end(0)`); the upper ribbons, which stand on the upper trays and are measured from the first (`wall sill2 on tray2 along polyline(…) { datum: tray1 }`); the piers in the stream (`column pier on bed at tray1.at(3.5m, 1.2m)`, which have no top and rise to the tray above them); the three-storey window shaft (`glazing shaft on tray1 from tower.end to tower.start { head: third + 2.3m }`, which closes the open side of the tower, meets stone with a different joint in each height band and passes through the trays as one slot); the stacked U stairs (`stair up from storeys[i] to storeys[i + 1] within stairwell.outline …` in a loop, fitted to the room the tower encloses with their approach inside it, 7.6); the canopy (`roof cap on [tower, shaft] { shape: flat, overhang: 1.5m }`, a flat roof carried by stone and glass); the hearth boulder (`terrain boulder at core.sw + (-1.2m, 20cm) through tray1 { … }`, rock that passes through the floor and is an obstacle in the room); the falls (more `terrain` steps and `water`); and the rooms (`space` blocks closed by the stone, the glazing, the core and `boundary` lines).

### 9.9 The Rust builder API

The builder produces the same edit operations as the text importer, so a model built in Rust and one parsed from text are the same document.

```rust
use orbit_core::build::*;

let mut b = Builder::new();
b.block("document").set("units", "metric").set("rules", "irc").set("catalog", 1);
let ground = b.block("level").name("ground").at(m(0.0)).id();
let loft   = b.block("level").name("loft").at(m(2.7)).id();
let shell  = b.block("wall").name("shell").on(ground).along(rect(m(8.0), m(6.0))).set("top", elev(loft) + cm(90.0)).id();
b.block("floor").name("slab").on(ground);
b.block("floor").name("deck").on(loft);
let attic = b.block("roof").name("attic").on(shell)
    .set("shape", word("gable")).set("pitch", ratio(9, 12)).set("overhang", cm(45.0)).id();
b.block("door").name("front").in_(face(shell, "south")).at(center());
b.block("window").in_(face(shell, "west")).at(center()).set("sill", elev(loft) + cm(90.0)).set("width", cm(90.0));
b.block("skylight").in_(face(attic, "south")).at(tuple([m(5.5).into(), pct(55.0)]));
b.block("stair").name("up").from_to(ground, loft).at(vec2(m(2.0), m(3.0))).facing(word("east"));
// Any expression can also be given as source text:
b.block("window").in_(face(shell, "north")).at(center()).set("width", "1.8m");

let doc: Document = b.finish()?;                    // the same static checks as a text import
let catalog = Catalog::builtin(1);                  // Arc<Catalog>
let model = Model::evaluate(&doc, &catalog);
let report = orbit_check::check(&model.prove(&[]));
```

`block(kind)` works for built-in and defined kinds alike. Every relation clause has a method; every other parameter is set with `set(name, value)`, where a value is an expression built from the helpers above (`center()`, `left(d)`, `bay(i)` and the other functions of 9.3 have helpers of the same names) or a string of OIL source. References are record ids, exactly as in the stored document. Per-kind typed setters generated from the schemas are deferred (1.2).

---

## 10. Document editing, persistence and sync

The document is canonical. Text is a projection of it, the `.orb` file is its durable form, and sync is the exchange of the changes that produced it. One function, `Document::apply`, is the whole of merge semantics and is shared by editing, undo, text import, file loading and sync.

### 10.1 Identity

- `RecordId` and `ChangeId` are random 128-bit values in UUIDv7 layout, generated by the replica that creates them. There are no `(replica, counter)` ids, so a copied `.orb` file can never mint an id that collides with its original, and pushes are idempotent by `ChangeId` alone.
- A **bare** `.oil` file (evaluated with no `.orb`) gets deterministic ids, a pure function of its text. The root is the hash of the file's name. A named record's id is `H(parent id, name, occurrence)`, where the occurrence counts earlier records of that name in the scope: 0 unless the name is declared twice, which is `E-NAME-DUP` and still leaves each record its own id. An unnamed record that has no children (an unnamed block, a `require`, a `defaults`) is `H(parent id, kind, content key, occurrence)`, where the content key is the hash of its canonical fields and the occurrence counts earlier siblings with the same kind and key. An unnamed record that has children (`for`, `if`, `else`, an unnamed group) is `H(parent id, kind, ordinal among its unnamed siblings of that kind)`, so editing a loop's range does not re-identify what is inside it. A `for` is identified this way and never by its variable. Ids cannot collide, a cold run and a watch session of the same file agree on every id, and inserting an unnamed window above five others changes no other window's id.
- Instance ids are derived from record ids by the path rule of 2.6. The instance id of an unnamed bare-mode record changes when its content does; reports address instances by path, which does not.
- A copy of an `.orb` is another replica of the same document, although it carries the same replica id: nothing in `apply` or in sync is keyed by replica id, which only labels who made a change. What a file has seen and which changes are its own are defined by change ids (`Change.prev` and the file's own tables, 10.6), so two copies edited apart and attached to one server interleave like any two replicas. Giving a copy a new `DocId` (`orbit orb fork`) is deferred (1.2).

### 10.2 Operations

```rust
pub enum Op {
    Insert   { id: RecordId, parent: Option<RecordId>, after: Option<RecordId>, kind: RecordKind,
               name: Option<Sym>, fields: BTreeMap<Sym, ExprSrc>, note: Option<String> },
    SetField { id: RecordId, field: Sym, value: Option<ExprSrc> },    // None: back to the default
    SetName  { id: RecordId, name: Option<Sym> },
    SetNote  { id: RecordId, note: Option<String> },
    Move     { id: RecordId, parent: Option<RecordId>, after: Option<RecordId> },
    Delete   { id: RecordId },
    Restore  { id: RecordId },
    /// Apply `op` only if the slot it overwrites was last written by `expect`; then record `stamp`,
    /// not this change, as the slot's writer. `op` is a SetField, SetName, SetNote, Move, Delete or Restore.
    Guarded  { expect: ChangeId, op: Box<Op>, stamp: ChangeId },
}
pub struct Change {
    pub id: ChangeId, pub replica: ReplicaId,
    pub prev: ChangeId,               // the previous change made in the same file, confirmed or not; nil for the first
    pub base_seq: u64,                // the confirmed sequence number its author had seen
    pub base_hash: [u8; 32],          // the author's log hash at base_seq (below)
    pub format: u16,
    pub apply_rev: u16,               // the revision of the `apply` implementation that made it: read only when
                                      // log hashes disagree, to say which side should update (10.6)
    pub label: String, pub ops: Vec<Op>,
}
pub enum Adjustment {
    NoSuchRecord, Exists, BadParent, BadName, Cycle, AnchorMissing,
    Renamed(RecordId, Sym), OnTombstone, UnderDeleted, GuardFailed, Undecodable,
    Replaced(ChangeId),               // the op overwrote something written by that other change
    BaseMismatch,                     // the whole change was folded as a no-op: its base_hash is not this log's (10.6)
}
pub struct Applied { pub inverse: Vec<Op>, pub adjusted: Vec<(usize, Adjustment)> }
impl Document { pub fn apply(&mut self, change: &Change) -> Applied; }
```

**Position** is relative: `after` names the sibling a record goes directly behind, and `None` means first. There are no order keys to generate, compare or rebalance. Tombstones stay in the sibling sequence, so a position behind a deleted record still means something.

**Slots, writers and touches.** A record has one slot per field and four more: its name, its place, its deleted flag and its note. Each slot remembers two changes (2.6). Its **writer** is what `Guarded` compares and what an undo puts back. The change that last **touched** it is set by every write that takes effect, guarded or not, and is never put back; it is what notices and `E-REF-DANGLING` read, so an undo cannot erase the fact that a slot was changed. A slot never written has the nil id in both. `SetField` writes one field's slot, `SetName` the name, `Move` the place, `Delete` and `Restore` the flag, `SetNote` the note, each recording the change as writer and as toucher. `Insert` writes all of them. `Delete` sets the flag of that record only: its descendants are hidden because an ancestor is deleted and keep their own flags, so `Restore` brings a subtree back exactly as it was. `Guarded { expect, op, stamp }` looks at the writer of the slot `op` is about to overwrite, applies `op` only if that writer is `expect`, and then sets the writer to `stamp` and the toucher to the current change.

**`apply` uses nothing but the state and the op.** It consults no catalogue, no grammar and no kind schema, so its behaviour is fixed for ever by the op format and two program versions cannot fold one log to two states. Three facts that would otherwise come from the language are made structural:

- *Name validity* is lexical: a name is 1 to 64 characters matching `[A-Za-z_][A-Za-z0-9_]*`. A name that is a reserved word of some grammar is still a valid name to `apply`; the resolver warns and the printer writes references to it by id (3.1 rule 6).
- *Scope* comes from `RecordKind`, which every `Insert` carries. `Group`, `Define` and `Section` records, and the root, open a body scope. `For`, `If` and `Else` records are transparent to the names of blocks, groups and definitions, and are scopes for the `Let` records directly inside them. No block kind other than `group` opens a scope, and that is why `group` is a record kind and not a catalogue entry.
- *Liveness*: a record is live when its own flag and every ancestor's flag are clear. Only live records occupy names.

`apply` is **total and deterministic**: every op on every state has a defined result. Everything that is not the plain effect is recorded in `adjusted`.

| Case | Result | Recorded |
|---|---|---|
| `Insert` of an id that exists, live or deleted | no-op | `Exists` |
| `Insert` or `Move` under a parent that never existed; under a `Let`, `Param`, `Require` or `Defaults` record; of an `Else` under anything but an `If`; of a `Section` under anything but a `Define` | no-op | `BadParent` |
| `Insert` or `Move` under a deleted parent; `Restore` under a deleted ancestor | applied; hidden while the ancestor is deleted | `UnderDeleted` |
| `Insert` or `Move` whose `after` is not a child of that parent | placed last | `AnchorMissing` |
| `Move` whose `after` is the record itself | placed first | |
| two `Insert`s behind the same sibling | the later one applied stands directly behind the sibling, ahead of the earlier one; a run of inserts from one change stays together | |
| `SetField`, `SetName`, `SetNote`, `Move` on a deleted record | applied to the tombstone, so a later `Restore` brings back the edited record whatever the order | `OnTombstone` |
| any op on an id that never existed | no-op | `NoSuchRecord` |
| `Move` that would make a record its own ancestor | no-op | `Cycle` |
| `Insert`, `SetName`, `Move` or `Restore` after which two live records of one scope would share a name. The check covers every record that the op makes live or brings into a scope: the incoming record with the named descendants that enter its scope with it, and, when the subtree was not live before (a `Restore`, or a `Move` out from under a tombstone), every scope inside the subtree as well, in document order | each incoming record that collides takes the first free `name_2`, `name_3`, …, the base being shortened where needed to keep 64 characters. References are by id, so nothing breaks. The rename is a write of that record's name slot by the current change, and `Applied.inverse` carries a guarded `SetName` back to the old name, placed after the inverse of the op that caused it, so undoing the op undoes the rename | `Renamed`, once per record |
| a name that fails the lexical rule | `Insert`: inserted unnamed; `SetName`: no-op | `BadName` |
| a field key that is neither an identifier nor a record id as spelled in 9.1, or is longer than 64 bytes | `SetField`: no-op. Inside an `Insert`: that field alone is dropped and the record is inserted | `BadName` |
| `SetField`, `SetName`, `SetNote`, `Move`, `Delete`, `Restore` over a slot last written by a different change | applied | `Replaced` |
| `Guarded` whose writer check fails | no-op | `GuardFailed` |
| `Delete` of a deleted record, `Restore` of a live one | the flag does not change; the change still becomes the flag's writer and toucher, so an undo of the earlier `Delete` finds its guard failed and does not bring the record back | `Replaced`, when the previous writer was another change |
| a change whose `ops` cannot be decoded in its stated format, or that holds a `Guarded` over an `Insert` or over another `Guarded` | the whole change is a no-op, on every replica alike | `Undecodable` |

Field text is opaque to `apply`: text that does not parse is stored as it is and becomes an `Invalid` node at evaluation (2.4). Because every tie is broken inside the fold, document order, and therefore roof priority, wall priority and schedule order, never depends on the numeric value of an id. Every row has a conformance vector (10.7).

**Canonical encoding.** The core defines one encoding for changes and documents (`doc/encode.rs`): UTF-8 JSON, object keys sorted, no insignificant whitespace, ids as 32 lowercase hex digits, and no floating-point numbers anywhere (every quantity is expression text). The state hash is the SHA-256 of a document's canonical encoding with tombstones included. Change payloads, hashes and test vectors all use it.

**The log hash.** Convergence is by construction, and it is also checked. Each replica keeps a rolling hash of its confirmed log: `h_0 = SHA-256(doc id)`, `h_s = SHA-256(h_(s−1), canonical change s, canonical adjustments of s, d_s)`. `d_s` is a digest of the whole state after change `s`: the sum modulo 2^256 of `SHA-256(canonical record)` over all records, tombstones included, where a record's encoding holds its fields, slots, parent and preceding sibling. It is updated in constant time per record a change touches. The adjustments alone would miss a fold that differs silently (a value written to the wrong record); the state digest does not. A change carries its author's `h` at `base_seq`. A change whose `base_hash` is not the folding replica's own hash at that sequence number, or whose `base_seq` is not below its own sequence number, is folded as a no-op with the adjustment `BaseMismatch`: every replica that holds the true history does the same, so they stay converged, and what the replica that noticed does next is in 10.6.

### 10.3 Undo and redo

Applying a change `C` yields its inverse. For each op that overwrote a slot whose writer was `w` and whose content was `v`, the inverse is `Guarded { expect: C, op: (write v back), stamp: w }`. Writing back is a `SetField` of the previous value, a `SetName` of the previous name, a `SetNote` of the previous note, a `Move` to the previous parent and predecessor, and for the deleted flag the op that sets it as it was (a `Restore` for a `Delete` that hid a live record; a `Delete` for one that found the record already deleted, so undoing the second of two deletes hands the flag back to the first). The inverse of an `Insert` is a `Delete` expecting `C` and stamping the nil writer.

**Undo is a new change** made of those guarded ops. Undoing puts back the old content *and the old writer*, so the slot looks exactly as it did before `C`, and the next undo down the stack finds the writer it expects: set, set, undo, undo returns to the start, as does insert, delete, undo, undo. The toucher is not put back: the slot's history still says that `C` and its undo happened, which is what conflict notices need (10.6). **Redo** is the mirror image: `Guarded { expect: w, op: (write C's content again), stamp: C }`. Because the guards are part of the ops and are evaluated inside `apply`, an undo behaves identically on every replica and at whatever point the server sequences it: where someone else has since written the same slot, its writer is neither `C` nor `w`, that inverse does nothing, and the user is told ("1 of 3 edits not undone: `shell.thickness` was changed after yours"). The undo stack is local to a replica; a new edit clears the redo side.

**Which inverse.** The inverse a replica stores is the one captured when the change was applied to the **confirmed** document; other changes may have been sequenced before it, so the optimistic inverse captured at edit time is only provisional. Undo before confirmation therefore follows two rules:

1. If the change being undone is the newest pending change and has not been sent, undo simply removes it from the pending queue and rebuilds the optimistic document. Nothing is pushed; redo re-issues it.
2. Otherwise the undo takes effect locally at once, but it is **held**: it is not pushed until its target has been confirmed, and its ops are then rebuilt from the confirmed inverse. A change and its undo are never pushed in one batch.

So an offline edit, an offline undo and a concurrent foreign write to the same field end with the foreign value, which is what "I never made that change" should mean. A partly undone change can leave a state nobody authored; the report says so, and the verifier runs after every undo as after every edit.

### 10.4 Text round trip

Export prints canonical text (`orbit fmt` is the same printer) and stamps the first line with the document's id:

```
//! orbit doc=018f3c2e…
```

The store keeps **one base row per text file path**: the text last exported to or imported from that path, its **id map** (the record id of every node in it), and the confirmed sequence number the document had when the row was written. There is nothing to collect: a new export or import replaces the row.

**Import is a three-way merge** that produces the ops a direct edit would have produced, never a comparison of the text with the current document:

1. **Parse** the edited text. A syntax error stops here: nothing is imported, the diagnostics are reported, and a watching window keeps showing the last good model.
2. **Find the base**: the row for this path. A file with no row (it was exported on another machine, or the replica was rebuilt from the server) is refused with `E-IMPORT-BASE` unless one of two options says what to do. `--base <file>` supplies the base text; its id map is rebuilt by matching that text against a fresh export of the current document by resolved content, and a node that matches more than one record is refused by name. `--replace` makes the document equal the text, matching against a fresh export.
3. **Match** nodes of the edited text to nodes of the base, body scope by body scope (control records are transparent, as in 10.2):
   - named nodes match by **name and kind**, wherever in the scope they now stand, so a block wrapped in a new `for` or `if` is still the same block;
   - unnamed siblings are aligned as sequences (longest common subsequence over the content key of 10.1);
   - leftovers of the same kind in the same gap pair up in order, named or not. A pair whose names differ is a **rename**; so is an unnamed node that gained a name. The subtree under a renamed node keeps its matches, so renaming a group, a definition or a loop re-identifies nothing;
   - a named node whose kind changed (`window w1` to `door w1`) does not match: the old record is deleted and a new one inserted.
4. **Resolve names inside the edited text**, by the rules of 3.1, to nodes of that text; a matched node stands for its record id, a new node for a fresh one. Fields are compared in this resolved form, so renaming a block does not make every field that mentions it look edited.
5. **Emit one change**, in this order: `Delete` for removed nodes; `Insert` for new ones; `Move` for matched nodes whose parent changed, and for matched siblings whose order differs from the base (those outside the longest common subsequence of the two orders); `SetName` for renames; `SetField` for changed fields; `SetNote` for comments. Deletes come first so a re-inserted name is free. The change is applied to the *current* document, but it is stamped with the base row's sequence number and the log hash there as its `base_seq` and `base_hash`: the author of the text had seen the document as it was exported and nothing later, and that is what the conflict notices of 10.6 must compare against.
6. **Store** the edited text and its id map as the path's row.

A stale file therefore cannot revert an edit it did not touch or delete a block it never saw; swapping two statements is a `Move`, so order-dependent meaning (which site block yields, which roof part is first) follows the text; and a rename in text is the same op as `orbit rename`. Step 6 makes import idempotent: saving the same text twice yields an empty change. `orbit import --dry-run` prints the ops without applying them. Both it and the import itself list two sets of fields: those where base, document and text hold three different values (the text's edit is applied, and the value it replaces is shown, with the change that wrote it), and those where the text still holds the base value while the document has moved on (left alone).

**The other direction.** A change that did not come from importing a path's text (`orbit set`, `orbit rename`, `orbit fix`, an undo, a change pulled from a collaborator) leaves that text behind the document. For every text file a session is attached to (`orbit view model.orb --text model.oil`, or any editing command given `--text`): if the file on disk is still byte-for-byte the stored row, the document is **re-printed into the file** and the row replaced, so the file the author reads is the document. If the file has edits that were not imported, nothing is overwritten: `W-TEXT-BEHIND` lists the fields where the text differs from the document, and the file is re-printed after its next successful import.

**Bare mode and hot reload.** With no `.orb`, the file is the document. Each load builds the document from the text with the ids of 10.1 and hands it to `Engine::reset`, which finds what changed by fingerprint (3.4), so evaluation is incremental and a reload can never disagree with a cold run of the same file. There are no ops and no tombstones in bare mode; the editing commands patch the text (2.8). A patch needs the document as well as the text, because a rename must find every token that resolves to the record: `lang::patch(text, &Document, &SourceMap, &Op)`.

Literal spellings are preserved (`LenLit.spelling`), so `12'-6"` does not come back as `3.81m`.

**Marks.** A schedule mark (`D1`, `W3`) names a **type**: instances whose schedule rows agree in every column but level and host share one mark, which is how a door or window schedule is read. An instance without a `mark` field gets a derived one when drawings are made: the class prefix and a number, by the first appearance of its type in document order, so twelve identical windows from one loop are all `W1`. Derived marks are not stored, so they can shift when something is inserted; setting the field (`orbit set front.mark D1`) fixes one for good, and a record inside a loop gives its mark to all its instances. Two instances that carry one stated mark and differ in a scheduled column are `W-MARK-DUP`. `orbit draw` never writes to the document.

### 10.5 The `.orb` file

SQLite, as before; a new schema. Table prefixes state the sync boundary: `doc_` and `log_` are synced content, `local_` never leaves the machine.

```sql
PRAGMA application_id = 0x4F524232;      -- 'ORB2'
PRAGMA user_version   = 2;               -- file format version
PRAGMA journal_mode   = DELETE;          -- one self-contained file whenever no process has it open

CREATE TABLE orb_meta (                  -- one row
  doc_id     BLOB NOT NULL,              -- 16 bytes
  format     INTEGER NOT NULL,           -- the op format of this document's log (1)
  sequencer  TEXT NOT NULL CHECK (sequencer IN ('local', 'remote')),
  created_by TEXT NOT NULL
);

-- SOURCE: the confirmed state, exactly the fold of log_changes in seq order.
CREATE TABLE doc_records (
  id       BLOB PRIMARY KEY,             -- 16 bytes
  parent   BLOB REFERENCES doc_records(id),
  pos      INTEGER NOT NULL,             -- index among siblings; a local materialisation of Document.order
  kind     TEXT NOT NULL,                -- 'block:wall', 'block:@<id>' (a defined kind), 'group', 'let', 'param', 'define',
                                         -- 'for', 'if', 'else', 'require', 'defaults:wall', 'section:symbol'
  name     TEXT,
  note     TEXT,
  deleted  INTEGER NOT NULL DEFAULT 0,
  name_by  BLOB NOT NULL, place_by BLOB NOT NULL, live_by BLOB NOT NULL, note_by BLOB NOT NULL,  -- writers (10.2)
  name_at  BLOB NOT NULL, place_at BLOB NOT NULL, live_at BLOB NOT NULL, note_at BLOB NOT NULL   -- last touched by
) WITHOUT ROWID;
CREATE INDEX doc_records_tree ON doc_records(parent, pos);

CREATE TABLE doc_fields (
  record  BLOB NOT NULL REFERENCES doc_records(id),
  name    TEXT NOT NULL,
  expr    TEXT,                          -- ExprSrc: canonical text with @id references; NULL: reset to default
  by      BLOB NOT NULL,                 -- writer
  touched BLOB NOT NULL,                 -- last touched by
  PRIMARY KEY (record, name)
) WITHOUT ROWID;

CREATE TABLE doc_blobs (                 -- binary assets, addressed by content; never in the log (10.6)
  hash BLOB PRIMARY KEY,                 -- SHA-256 of the bytes
  size INTEGER NOT NULL, mime TEXT NOT NULL,
  bytes BLOB                             -- NULL: referenced but not fetched yet
) WITHOUT ROWID;

-- LOG: confirmed changes, immutable, the unit of sync.
CREATE TABLE log_changes (
  seq       INTEGER PRIMARY KEY,         -- dense from 1; assigned by the sequencer
  change_id BLOB NOT NULL UNIQUE,
  replica   BLOB NOT NULL,
  prev      BLOB NOT NULL,
  base_seq  INTEGER NOT NULL,
  base_hash BLOB NOT NULL,
  format    INTEGER NOT NULL,
  apply_rev INTEGER NOT NULL,
  label     TEXT NOT NULL,
  ops       BLOB NOT NULL,               -- canonical JSON
  hash      BLOB NOT NULL,               -- the log hash h_seq (10.2)
  user_id   TEXT,                        -- the server's record of who pushed it and when; outside the hash,
  server_ms INTEGER                      -- absent for a locally sequenced change
);

-- LOCAL: this replica only.
CREATE TABLE local_replica ( replica_id BLOB NOT NULL, remote TEXT, pulled INTEGER NOT NULL DEFAULT 0,
                             folded_rev INTEGER NOT NULL );   -- remote: a URL, never a credential. folded_rev: the apply
                                                              -- revision that produced doc_*; another program re-folds on open
CREATE TABLE local_pending (             -- made here, not yet confirmed, in order
  n INTEGER PRIMARY KEY AUTOINCREMENT, change_id BLOB NOT NULL UNIQUE, prev BLOB NOT NULL,
  base_seq INTEGER NOT NULL, base_hash BLOB NOT NULL, format INTEGER NOT NULL, apply_rev INTEGER NOT NULL,
  label TEXT NOT NULL, ops BLOB NOT NULL, sent INTEGER NOT NULL DEFAULT 0,
  waits_for BLOB                         -- an undo held until this change is confirmed (10.3)
);
CREATE TABLE local_mine ( change_id BLOB PRIMARY KEY );   -- every change made in this file: what "my own" means (10.6)
CREATE TABLE local_refused ( change_id BLOB PRIMARY KEY, label TEXT NOT NULL, ops BLOB NOT NULL, reason TEXT NOT NULL );
CREATE TABLE local_undo (
  n INTEGER PRIMARY KEY AUTOINCREMENT, change_id BLOB NOT NULL, inverse BLOB NOT NULL,
  confirmed INTEGER NOT NULL,            -- 0: the inverse is still the provisional one
  state TEXT NOT NULL CHECK (state IN ('done', 'undone'))
);
CREATE TABLE local_notices ( n INTEGER PRIMARY KEY AUTOINCREMENT, notice BLOB NOT NULL, seen INTEGER NOT NULL DEFAULT 0 );
CREATE TABLE local_texts ( path TEXT PRIMARY KEY, text BLOB NOT NULL, idmap BLOB NOT NULL, seq INTEGER NOT NULL );   -- 10.4
CREATE TABLE local_migrations ( version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL );
```

**Source and derived data.** The `.orb` holds no geometry, no proofs and no drawings: only source and its history. Derived data is recomputed on open; a persistent cache of it is deferred (1.2) and, when it comes, will be a separate file that sync never reads. The state a user sees is `doc_*` with `local_pending` applied on top, rebuilt in memory on open.

**Several processes on one file.** The stated workflow has a window open on a file while an agent edits it from the command line. Every writer opens a `BEGIN IMMEDIATE` transaction, reloads its in-memory state if the head of `log_changes` or `local_pending` has moved since it read them, and only then appends; so sequence numbers, the pending queue and the undo stack are assigned by one process at a time. A viewer polls `PRAGMA data_version` (and the modification time of an attached text file) and, when either moves, reloads the document and calls `Engine::reset`.

**What is written together.** `Store::commit` writes, in one transaction, everything one step of a `Replica` changed: confirmed changes with their hashes, the pending queue, the undo stack, new notices, the ids in `local_mine`, and, when the step was a text import, the path's new base row; a blob's row is written in the same transaction as the first change that names it. So a crash can never leave an imported change without the base that explains it, or the reverse. A change is marked `sent` and committed **before** the `Push` that carries it is handed to the transport: after a crash it is pushed again, which is harmless (pushes are idempotent by change id), where the other order could have let an unsent undo drop a change the server already has; the undo rule that drops an unsent change (10.3) reads the committed flag inside its own `BEGIN IMMEDIATE`, so a second process on the file cannot race it.

**Versioning.** Three numbers, each with one job.

- *File format* (`user_version`): ordered SQL migrations run in one transaction on open; a file from a newer program opens read-only. `ORB1` files held meshes, not a model; they are recognised and not migrated.
- *Op format* (`Change.format`). There is one format, 1. The log is immutable and `apply` depends on nothing but the format (10.2), so a later format can only add op variants and every released format stays readable for ever. A deliberate change to what `apply` does with an existing op is a new format, never a patch; a correction of a program that failed the conformance vectors raises that program's `apply_rev`, which every change it makes then carries. A replica that meets a format it does not know stops applying and goes read-only (`E-FORMAT-NEWER`). Raising a document's format and re-encoding pending changes are deferred with format 2 (1.2).
- *Catalogue version* (`document.catalog`). Kind defaults, parameter names, rule tables, the grammar and the function list of 9.3 are versioned together, and a document is evaluated with the version it pins, so a new release never moves a wall in an old document. There is one version, 1. A document that pins a version the program does not have opens read-only (`E-CATALOG-NEWER`). The mechanics of a second version are deferred (1.2), but one decision is taken now because it constrains the store: **an upgrade never rewrites records.** A renamed parameter keeps its old name as an alias that binds at evaluation, the printer writes the canonical name, both names on one record is an error with a fix (never a silent choice), and the upgrade itself is a single guarded `SetField` on `catalog`, which two replicas upgrading at once apply once.

A read-only replica keeps pulling, shows the newest state it can decode, and still pushes the changes it already has pending (ops are valid whatever the catalogue); it accepts no new edits until the program is updated.

**Offline-only documents** have `sequencer = 'local'`: the replica assigns `seq` itself and changes are confirmed at once. Attaching a remote creates the document there (`Transport::create`), re-queues the local log as pending changes in order with `base_seq` 0 and their `prev` links as they were, and switches to `'remote'`; two copies of one file that attach to the same remote therefore merge as concurrent histories, and their shared prefix, which has the same change ids, is sequenced once.

### 10.6 Sync

**Model.** The unit of sync is the `Change`. The server assigns each change a dense per-document sequence number. The confirmed state at `n` is the fold of `apply` over changes 1 to `n`; every replica that has pulled to `n` holds the identical state. Convergence is by construction, not by a merge algorithm, and the log hash (10.2) checks it.

**The transport and the replica.** The replica is a state machine with no I/O of its own: it says what it needs next and is told what came back. An async client, a browser and a blocking command-line tool drive the same code.

```rust
pub trait Transport {
    fn create(&mut self, doc: DocId, title: &str) -> Result<Head, TransportError>;   // idempotent
    fn head(&mut self, doc: DocId) -> Result<Head, TransportError>;
    fn push(&mut self, doc: DocId, changes: &[Change]) -> Result<Vec<PushResult>, TransportError>;
    fn pull(&mut self, doc: DocId, after: u64, max_count: u32, max_bytes: u32)
        -> Result<Vec<Pulled>, TransportError>;
    fn has_blobs(&mut self, doc: DocId, hashes: &[BlobHash]) -> Result<Vec<bool>, TransportError>;
    fn get_blob(&mut self, doc: DocId, hash: BlobHash) -> Result<Vec<u8>, TransportError>;
    fn put_blob(&mut self, doc: DocId, hash: BlobHash, mime: &str, bytes: &[u8]) -> Result<(), TransportError>;
}
pub struct BlobHash(pub [u8; 32]);
pub struct Head { pub seq: u64, pub format: u16 }
pub struct Pulled { pub seq: u64, pub change: Change,
                    pub user: Option<String>, pub server_ms: Option<u64> }   // the server's record; not part of the change
pub enum PushResult { Sequenced(u64), Refused(String) }      // one per change, in order
pub enum TransportError { Offline, Throttled { retry_after_ms: u64 }, Unauthorized, NoSuchDocument, NoSuchBlob }

pub enum Request  { Create { title: String }, Head, Push(Vec<Change>), Pull { after: u64, max_count: u32, max_bytes: u32 },
                    HasBlobs(Vec<BlobHash>), GetBlob(BlobHash), PutBlob(BlobHash),
                    LocalLog { after: u64, max_count: u32 } }   // answered from the store, not the transport, with
                                                                // `Pulled`: the replica's own confirmed log, for a re-fold
pub enum Response { Head(Head), Pushed(Vec<PushResult>), Pulled(Vec<Pulled>),
                    Blobs(Vec<bool>), Blob(BlobHash, Vec<u8>), Stored(BlobHash), Failed(TransportError) }

pub struct Replica { /* confirmed and optimistic documents, pending queue, undo stacks, notices: private; no I/O */ }
impl Replica {
    pub fn new(doc: DocId, id: ReplicaId, ids: Box<dyn IdSource>) -> Replica;
    pub fn from_parts(state: ReplicaState, ids: Box<dyn IdSource>) -> Replica;   // what `Store::replica` loads
    pub fn into_parts(self) -> ReplicaState;
    pub fn take_dirty(&mut self) -> ReplicaDelta;             // what changed since the last call: what `Store::commit` writes
    pub fn attach(&mut self);                                 // local sequencer to remote: re-queue the log as pending (10.5)
    pub fn confirmed(&self) -> &Document;
    pub fn optimistic(&self) -> &Document;                    // confirmed with the pending queue applied
    pub fn edit(&mut self, label: &str, ops: Vec<Op>) -> ChangeId;     // append to pending, apply to optimistic
    pub fn undo(&mut self) -> Option<UndoReport>;             // 10.3
    pub fn redo(&mut self) -> Option<UndoReport>;
    pub fn next_request(&mut self) -> Option<Request>;        // None: nothing to do until an edit or a head move
    pub fn handle(&mut self, response: Response) -> SyncOutcome;
    pub fn sync_step(&mut self, t: &mut dyn Transport) -> SyncOutcome; // blocking convenience: one request, one handle
    pub fn notices(&self) -> &[Notice];                       // unacknowledged, persisted in local_notices
    pub fn refused(&self) -> &[RefusedChange];                // changes the server or the fold would not take, kept for the author
    pub fn acknowledge(&mut self, upto: usize);
}
pub struct ReplicaState { pub doc: DocId, pub id: ReplicaId, pub remote: bool, pub folded_rev: u16,
                          pub confirmed: Document, pub head: u64,
                          pub hashes: Vec<[u8; 32]>,                    // the log hash at every sequence number up to head
                          pub pending: Vec<PendingChange>, pub undo: Vec<UndoEntry>,
                          pub mine: BTreeSet<ChangeId>, pub notices: Vec<Notice>, pub refused: Vec<RefusedChange> }
pub struct PendingChange { pub change: Change, pub sent: bool, pub waits_for: Option<ChangeId> }
pub struct UndoEntry { pub change: ChangeId, pub inverse: Vec<Op>, pub confirmed: bool, pub undone: bool }
pub struct RefusedChange { pub change: Change, pub reason: String }
pub struct ReplicaDelta { pub confirmed: Vec<(Pulled, [u8; 32])>,       // new log rows, each with its log hash
                          pub records: Vec<RecordId>,                   // records of `confirmed()` to rewrite from it
                          pub pending: Vec<PendingChange>, pub undo: Vec<UndoEntry>,   // whole: both are short
                          pub mine: Vec<ChangeId>, pub notices: Vec<Notice>, pub refused: Vec<RefusedChange>,   // additions
                          pub refolded: bool }                          // doc_* is to be rebuilt whole from `confirmed()`
pub struct UndoReport { pub change: Option<ChangeId>, pub held: bool, pub not_undone: Vec<Loc> }
pub struct SyncOutcome { pub pulled: u64, pub pushed: u64, pub more: bool, pub notices: Vec<Notice> }
pub enum Notice {
    Adjusted     { change: ChangeId, op: usize, how: Adjustment },   // one of my ops did not have its plain effect
    Overwrote    { change: ChangeId, op: usize, theirs: ChangeId },  // I replaced a value touched by a change I had not seen
    Overwritten  { mine: ChangeId, by: ChangeId, at: Loc },          // someone replaced a value I wrote
    DeletedUnseen{ delete: ChangeId, edit: ChangeId, at: Loc },      // a delete and an edit that did not see each other
    Refused      { change: ChangeId, reason: String },
    ReadOnly     { why: String },
    Diverged     { seq: u64, author: ReplicaId, their_rev: u16 },    // a change's base_hash is not this log's hash at seq
}
```

**Rebase.** On pulling changes `n+1 … m`, each is folded into `confirmed` in order. A change whose `base_hash` is not the replica's own log hash at its `base_seq` is folded as a no-op (`BaseMismatch`, 10.2), so replicas that agree with one another stay converged and keep working whatever a faulty peer pushes. The replica that saw the mismatch then decides about itself. It first re-folds its own log from 1 with the running program (`Request::LocalLog`, which the driver answers from the store), since stale state is the cheap explanation. If the hashes still disagree and the foreign change's `apply_rev` is equal to or higher than its own, it cannot rule out that the fault is its own: it raises `Diverged`, goes read-only and asks for the program to be updated; the updated program finds `folded_rev` different from its own and re-folds the log on open, and any of the replica's own changes that then fold as no-ops are moved to `local_refused` for their author to re-apply. If the foreign revision is lower, the fault is presumed there and the replica carries on. A `Head` behind what the replica has already pulled means the server has lost history or is another document's: `ReadOnly`, with that reason.

After the fold: remove from `pending` any change whose id was among those pulled, storing its confirmed inverse and releasing any undo that waited for it (10.3); then set `optimistic` to a copy of `confirmed` and re-apply every remaining pending change. Pending changes are never rolled back with inverses: the inverse of an `Insert` is a `Delete`, which leaves a tombstone, and re-applying the `Insert` would then be a no-op and the record would be lost on this replica alone. The window then calls `Engine::reset(replica.optimistic())`, which finds what actually changed by fingerprint (3.4), so a pull while something is pending costs what the changed records cost and not a re-evaluation. Push sends pending changes in order; the server returns the existing `seq` for a `ChangeId` it already has, so a retry after a lost response is harmless. A change the server refuses for good (too large, or a `base_seq` beyond the server's head) is moved to `local_refused`, reported, and the queue goes on without it.

**Notices.** Nothing that affects a user's work is silent, and nothing depends on the order in which the server happened to sequence two changes. Notices are computed from the confirmed log, which is the same on every replica, and each replica keeps the ones that name a change of its own; they are stored in `local_notices` until acknowledged, so a process that exits after committing a pull loses none. Two definitions carry all of it, and neither mentions a replica id:

- The author of change `D` had **seen** change `W` when `W` was sequenced at or before `D.base_seq`, or `W` lies on `D`'s `prev` chain (the changes made earlier in the same file, confirmed or not).
- A change is a file's **own** when its id is in that file's `local_mine`. A copied file starts with its original's list and adds only what it makes itself.

From these:

- Every adjustment to one of the replica's own ops is `Adjusted`.
- A `Replaced` whose overwritten slot was last *touched* by a change the overwriting author had not seen is `Overwrote` for one author and `Overwritten` for the other. Because it is the toucher that is compared and not the writer, an edit that was undone before the overwrite is still reported: the other author did see a value come and go.
- When a `Delete` from change `D` is folded, the **window** is every change sequenced before `D` that `D`'s author had not seen. Each change `W` in the window with an op on the record or on a descendant it hides, or that moved a record out from under it, is an edit the deleter never saw. In the other order, an op of `W` that lands on or under a tombstone whose flag was last touched by a `Delete` that `W`'s author had not seen is the same situation. Both are `DeletedUnseen { delete: D, edit: W }`, raised for both authors. A dangling reference to a deleted block (`E-REF-DANGLING`, 3.5) names the change that last touched the record's flag and offers a `Restore`.

**Conflict policy by operation.**

| Concurrent pair | Outcome | Who is told |
|---|---|---|
| `SetField` and `SetField` on one field (likewise two renames, two notes) | later in server order wins | both: `Overwrote`, `Overwritten` |
| `SetField` / `SetName` / `SetNote` and `Delete` of the same record or an ancestor; `Move` of a record and `Delete` of that record | the record is deleted and carries the edit; `Restore` returns it edited | both, in either order: `DeletedUnseen` |
| `Move` of a record out of a subtree that another replica deletes | the record is live at its new place (its own flag was never set), and the name check runs on it there | both, in either order: `DeletedUnseen` |
| `Insert` or `Move` under a record another replica deleted | kept under the tombstone; appears on `Restore` | both, in either order: `DeletedUnseen` |
| `Move` and `Move` | later wins; a move that would form a cycle is a no-op | both: `Overwrote` and `Overwritten`, or `Adjusted(Cycle)` |
| two records given one name in one scope | the later is suffixed | its author: `Adjusted(Renamed)` |
| two inserts at one position | both kept; the later stands first | nobody; neither lost anything |
| `Delete` and `Restore` | later wins | both: `Overwrote`, `Overwritten` |
| `Delete` and `Delete`, or `Restore` and `Restore`, of one record | the flag is as both wanted; the later change is its writer, so undoing the earlier one changes nothing | both: `Overwrote`, `Overwritten` |
| an undo and a later edit of the same slot | the undo's guard fails for that slot; the edit stands | the undoer: `Adjusted(GuardFailed)` |
| two clean edits whose combination breaks the building | no textual conflict: the verifier runs on the merged state | whoever evaluates: the failing obligation's report names the changes that touched its dependencies |

Listing and restoring tombstones from the command line (`orbit orb trash`, `orbit orb restore`) is deferred (1.2); the `Restore` fixes above and undo cover the cases that arise from conflicts.

**Tombstones and the log are kept whole.** Dropping either needs snapshots and an acknowledged horizon across replicas; both are deferred (1.2). A new replica bootstraps by pulling from 1.

**Assets.** A texture, a logo or a survey drawing is never in a field or a change. A field of type `Asset` holds a content hash (`asset("sha256:…")`), the bytes live in `doc_blobs`, and blobs travel beside the log through the three blob methods of `Transport`, keyed by hash, so they are idempotent, verifiable by whoever receives them, and need no ordering. A change may arrive before the bytes it names: the value is then `W-ASSET-MISSING` and whatever uses it falls back (a material to its colour) until the fetch completes. A blob is kept while any field, live or tombstoned, names it. Nothing in the catalogue uses an asset yet, and upload from the command line is deferred (1.2); the value type, the table, the transport methods and the server table exist so that the first use changes no schema.

**Limits.** A field value is at most 64 KiB (`E-FIELD-TOO-LARGE`). A change is at most 2,000 ops and 256 KiB encoded; an action too large for one change (a first import of a very large file) is split into consecutive changes labelled `(1/n)`, and treating them as one for undo is deferred. An `Insert` whose fields alone would exceed the cap is emitted with the fields that fit, and the rest follow as `SetField`s in the next part. A push is at most 16 changes and 2 MiB. A pull page is at most **2,000 changes or 2 MiB**, whichever comes first, and always at least one change, so neither a large change nor a long run of one-op changes can stall a replica. A blob is at most 20 MiB (`E-ASSET-TOO-LARGE`).

**Convex.** Facts used here were read from the Convex documentation (limits, optimistic concurrency, file storage, Rust client) on 2026-12-24 and 2026-12-25: a document is at most 1 MiB; an array, including one in a function argument or return value, holds at most 8,192 elements; a mutation is a serializable transaction that is retried automatically on conflict and must be deterministic; one transaction may read and write 16 MiB, write 16,000 documents, scan 32,000 and read 4,096 index ranges, in at most 1 s of user code; function arguments and results are at most 16 MiB; queries are reactive; a file is uploaded by a mutation that calls `ctx.storage.generateUploadUrl()`, an HTTP POST of the bytes to that URL (which expires after an hour, and the POST times out after two minutes) and a second mutation that records the returned storage id, and is read back through `ctx.storage.getUrl(storageId)`; a stored file's metadata is a document of the `_storage` system table, read in a query or mutation with `ctx.db.system.get("_storage", storageId)`, with the fields `sha256` (documented as a base16 string), `size` in bytes and an optional `contentType`; a paginated query takes `PaginationOptions` with `numItems`, `cursor` and the optional caps `maximumRowsRead` and `maximumBytesRead`, both counted before filters, and a page that hits a cap may be short. From these:

- A pull is one paginated read of `by_doc_seq` with all three bounds, so the page cap is enforced by the database and not by code that would first have to read the rows: `numItems` and `maximumRowsRead` hold the count far below 8,192 elements and 32,000 scanned documents, and `maximumBytesRead` holds the bytes. `ops` is stored as one string, not an array.
- The 20 MiB blob cap keeps an upload inside the two-minute POST on a slow connection.
- The server is an **opaque sequencer**. It never interprets ops and keeps no materialised records, so a push touches one `documents` row and one index lookup per change, and there is exactly one implementation of `apply`, in Rust.

```
tables
  documents { docId, title, head, format }                                        index by_doc
  changes   { docId, seq, changeId, replica, userId, prev, baseSeq, baseHash, format, applyRev, label, ops, bytes }
                                                  indexes by_doc_seq [docId, seq], by_doc_change [docId, changeId]
  blobs     { docId, hash, storageId, size, mime }                                index by_doc_hash [docId, hash]
  members   { docId, userId, role }                                               index by_doc_user   (extension point)

functions
  mutation sync:create(docId, title, format)   no-op if the document exists
  mutation sync:push(docId, changes)        for each change: reuse the seq of a known changeId; refuse one whose baseSeq
                                            is beyond head; else head += 1 and insert, stamped with the caller's userId;
                                            patch documents.head; return one result per change
  query    sync:head(docId)                 { head, format }; clients subscribe and pull when it moves
  query    sync:pull(docId, after, maxCount, maxBytes)   by_doc_seq after `after`, .paginate({ numItems, maximumRowsRead,
                                            maximumBytesRead }) from the clamped caps; each change with its userId and
                                            _creationTime; the next call starts after the last seq returned
  query    blobs:has(docId, hashes)         one flag per hash
  mutation blobs:uploadUrl(docId)           ctx.storage.generateUploadUrl()
  mutation blobs:record(docId, hash, storageId, size, mime)   reads _storage for storageId and compares sha256 and size with
                                            the claim; on a mismatch, or if the hash is already recorded, deletes the
                                            uploaded file (ctx.storage.delete); records the row only when new and true
  query    blobs:url(docId, hash)           ctx.storage.getUrl(storageId); the client checks the hash of what it downloads
```

Concurrent pushes contend on the `documents` row; Convex retries one of them, which is what makes the order total. **Authentication and sharing** are extension points: every function begins with a membership check against `members` using the caller's identity, and `userId` on a change is the server's, never the client's claim; roles, invitations and public links are not designed here.

`ConvexTransport` is a later crate (`orbit-convex`) wrapping the `convex` Rust client, which is asynchronous; it drives the replica through `next_request` and `handle`. Nothing in the document model, the store or the transport trait changes when it arrives.

### 10.7 Convergence tests

`MemoryHub` is an in-process implementation of the whole server contract, blobs and page caps included, with fault injection: lost requests, lost responses after commit, duplicates, delays, reordering, throttling and partitions. With two to four replicas, random ops (including concurrent insert, delete, move and rename of the same records, undo, redo and text imports of stale exports) and random faults, after quiescence:

1. **Convergence.** Every replica's confirmed state hash and log hash equal the hub's fold; with nothing pending, optimistic equals confirmed; evaluated model hashes are equal.
2. **No lost inserts.** Every record any replica inserted exists on every replica, live or as a tombstone.
3. **Intent.** A change with no concurrent change to the same slots has every op in effect in the final state.
4. **Stale text.** Importing an edit of an old export changes only what differs between that export and the edited text. Fixed vector: an export at sequence 10, a collaborator's `SetField` on `shell.thickness` at 12, and an import of the old text with its own edit of that field. The import's change carries `base_seq` 10, both authors receive `Overwrote` and `Overwritten`, and `--dry-run` lists the field as changed on both sides.
5. **Import is idempotent and faithful.** Importing the same text twice yields an empty second change; importing `T1` and then `T2` yields, the second time, exactly the difference between them. Fixed vectors cover a reorder of two siblings (one `Move`), a rename (one `SetName`, no id changes), a rename of a group with children (the children keep their ids), an unnamed block given a name, a kind change (a `Delete` then an `Insert`, the name not suffixed), and a block wrapped in a new `for`. After each, `print` of the document equals the imported text.
6. **Undo.** Undoing a change restores every slot no one else has written since, and nothing else, with the same effect on every replica wherever the undo is sequenced. Fixed vectors: set, set, undo, undo, redo, redo; insert, delete, undo, undo; rename, rename, undo, undo; each with a foreign write to the same slot inserted at every position. And: an offline edit, its offline undo and a concurrent foreign write to the same field end with the foreign value.
7. **Idempotence.** Replaying any prefix of pushes or pulls changes nothing.
8. **Totality.** Arbitrary op sequences, including malformed ones, never panic and always leave `Document.order` consistent with `records`, names unique among live records of each scope, and `import(print(d))` empty. Every row of the table in 10.2 has a vector, and so do: a `Restore` of a subtree whose inner scopes now collide with names taken while it was deleted; a `Move` out from under a tombstone into a scope that has the name; the undo of each (name and flag both return); a suffix that would pass 64 characters; an `Insert` with one bad field key; each malformed spelling of a record id; `Delete` after `Delete` and `Restore` after `Restore` followed by an undo of the first.
9. **Nothing silent.** For every pair of concurrent changes of the conflict table, in both server orders, each author named in the "who is told" column holds the notice, including after a restart between pull and display. Three vectors fix the difference between writer and toucher, each in both orders: an edit and its undo against a foreign edit of the same field; a delete and its undo against a foreign edit inside the subtree; a move out of a subtree against a foreign delete of it.
10. **Scale.** A replica that is 10,000 one-op changes behind catches up in pages and converges; so does a new replica pulling from 1.
11. **Divergence is contained.** With one replica built with a deliberately altered `apply` (one row of the table changed) at a lower `apply_rev`: every change it makes after the difference folds as a no-op (`BaseMismatch`) on the others, which stay converged with the hub and keep editing; the altered replica raises `Diverged` at the first foreign change and goes read-only. Rebuilt with the true `apply`, it re-folds from 1, converges, and finds its own lost edits in `local_refused`. With equal revisions on the two sides, both stop.
12. **Text follows the document.** After `set`, `rename`, undo and a pulled change, an attached unmodified text file equals `print` of the document; a modified one is left alone with `W-TEXT-BEHIND`.
13. **Blobs.** A change naming a blob the replica lacks evaluates with `W-ASSET-MISSING`, and without it once the blob has been fetched; a blob with the wrong hash is rejected, by the hub when it is recorded and by the replica when it is downloaded.
14. **Copies.** A file is copied; both copies edit offline, the same record and different ones; both attach to one server. The shared prefix is sequenced once, both tails are sequenced, the states converge, each copy holds exactly the notices that name its own changes, and an undo in one copy never undoes an edit made in the other.
15. **Crashes.** The process is killed between every pair of store writes during an edit, a push, a pull and a text import. On reopening: no change is lost, none is pushed with different content, a text base row exists exactly when the change it produced does, and convergence holds.

The same op sequences with their expected state hashes are kept as JSON vectors, the conformance suite for any future second implementation.

---

## 11. Scene, renderer and CLI

### 11.1 The scene

The scene is the only place `f32` appears. It is built in the core from the bodies' skins and is plain data.

```rust
pub struct Scene {
    pub origin: V3,                      // f64; every f32 position is relative to it
    pub bounds: Aabb,
    pub materials: Vec<Material>,
    pub batches: Vec<MeshBatch>,         // one per material
    pub edges: Vec<[[f32; 3]; 2]>,       // crease edges as line segments, grouped by item
    pub outlines: Vec<[[f32; 3]; 2]>,    // every boundary edge of every skin piece, grouped by item: the wireframe
    pub items: Vec<SceneItem>,           // one per instance: filters, picking, highlighting
    pub views: Vec<NamedView>,
}
pub struct MeshBatch { pub material: MaterialId, pub positions: Vec<[f32; 3]>, pub normals: Vec<[f32; 3]>, pub indices: Vec<u32> }
pub struct SceneItem { pub inst: InstId, pub record: Option<RecordId>, pub name: String, pub kind: Sym, pub class: Sym,
                       pub storeys: Vec<InstId>, pub tags: Vec<Sym>, pub bounds: Aabb,
                       pub mesh: Vec<(u32, u32, u32)>,   // (batch, first index, index count): an item's triangles are contiguous
                       pub lines: (u32, u32),            // first edge segment, count
                       pub wire: (u32, u32) }            // first outline segment, count
pub struct Material  { pub id: MaterialId, pub name: Sym, pub color: [f32; 4], pub cut_color: [f32; 4],
                       pub hatch: Hatch, pub edges: bool }
pub struct NamedView { pub name: Sym, pub eye: V3, pub target: V3, pub ortho_height: Option<f64> }
pub enum Hatch { None, Solid, Lines { angle: f64, gap_mm: f64 }, Cross { gap_mm: f64 }, Dots,   // base
                 Dashes { gap_mm: f64 } }        // broken horizontal lines: water
```

Each skin piece is a triangle fan. Edges come from `Skin.edges`: creases always, smooth-group edges never (their silhouettes appear through shading). Outlines are the boundary edges of all skin pieces, shared edges once. A hidden block (`hidden: true`) has no item. Picking is in the core (`Model::pick`): a ray against cells through an R-tree, returning the instance, so it is testable without a GPU and ready for direct manipulation.

### 11.2 Renderer

The existing wgpu 24 and winit 0.30 code moves into `orbit-app` and is restructured around `Scene`. Kept: the orbit camera and its input handling, the winit event loop, the shadow-map pass and the headless capture path. Rewritten: the vertex layout and buffers (built from `Scene` batches), the edge pipeline, the transparent pass, the draw-list filter and the section discard. Removed: the wireframe pipeline that set the polygon mode to lines, which needs a device feature not every adapter has and draws the diagonals of every triangle. The passes:

1. **Shadow pass**, in the window, over the same filtered draw list and with the same section discard as the colour passes, so hidden or cut-away geometry casts no shadow. Headless renders are unshadowed for now (1.2).
2. **Opaque pass**: one draw per material batch. `cull_mode: None` is kept, as the project's guide requires; with closed skins the back faces are never visible except through a section cut.
3. **Edge pass**: real line segments expanded to screen-space quads in the vertex shader, with a width uniform and a small depth bias toward the camera. No thin boxes. In wireframe mode the fills are not drawn and this pass draws each item's outline range instead of its creases: the boundaries of the skin pieces, which is what the wireframe is for (gaps, overlaps, hidden faces), with no triangle diagonals.
4. **Transparent pass** (glass, water): after opaque, back faces culled, depth write off, sorted back to front by item centre. Alpha is used for transparency and for nothing else.

**Camera.** The camera gains an orthographic projection beside the existing perspective one (`NamedView.ortho_height`; the `above` view uses it), and its near and far planes are fitted to the scene's bounds for every frame; the fixed far plane of today's camera is shorter than `WORLD_MAX`.

**Interior QA.** `--hide` and `--only` take selectors (8.5): `--hide 'kind(roof)'`, `--only 'storey(ground)'`. They are resolved on the CPU to items, and the draw lists are built from the items' index ranges; no filtering happens in shaders. `--section` takes a named `section` block or `x=`, `y=`, `z=` with a length: fragments beyond the plane are discarded, and the back faces the cut exposes are drawn unlit in their material's cut colour (an `unlit` flag in the per-draw uniform; alpha is not involved), which reads as a cap because every solid is closed. Exact cap polygons and ghosted items are deferred (1.2). Hiding the roof, or cutting at `z=1.2m`, is how interiors are inspected in screenshots.

**Views.** `front` looks north at the south side, `gable` looks west at the east end, `rear` looks south, `above` looks down; each is fitted to the model's bounds. `camera` blocks add named views.

**Window.** Orbit camera by mouse drag, zoom by scroll, `E` cycles Solid, Solid with edges, Wireframe; `Escape` closes. There is one viewer per file, by a lock file beside the model that holds the viewer's process id: a new `orbit view` of the same file rewrites the lock, and the running viewer, which reads it in its poll, sees another id and closes. Nothing is ever killed by process name. Every 250 ms the window polls what it shows: the modification time of a `.oil` file, or `PRAGMA data_version` of an `.orb` (10.5) and the modification time of an attached text file. On a change it reloads (10.4), calls `Engine::reset`, re-evaluates incrementally and swaps the buffers. A file that does not parse leaves the last good model on screen. Diagnostics go to the terminal; blocked blocks are absent from the scene and named there. An overlay in the window is deferred (1.2).

**Screenshot QA.** `orbit render --qa` writes four solid views (front, gable, rear, above) and one wireframe to `screenshots/`, named `NNN_YYYY-MM-DD_view.png` with `NNN` following the highest existing number and the date in UTC (computed from `std::time`; no date crate). Exports are always in solid mode regardless of the window's mode. One GPU device is created per run and reused for every image. No Orbit command deletes or overwrites anything in `screenshots/`: the archive is a progress log.

### 11.3 CLI

One binary, `orbit`. Every command takes a `.oil` or `.orb` file. Exit status: 0 success, 1 the model has errors or unproven obligations, 2 usage or I/O error. Every command that evaluates accepts `--set name=expr` to override a document parameter for that run.

```
orbit check   <file> [--json] [--strict] [--rules irc|ibc|none]
        Parse and evaluate; print diagnostics. --strict makes automatic cuts and caps errors.
orbit prove   <file> [--json] [--bundle <out.orbproof>] [--only <selector>]
        Evaluate, generate certificates, run the independent checker, print the report.
        The bundle and the verdict always cover the whole model; --only limits which obligations are listed.
orbit proof-check <bundle.orbproof> [--json]
        Run only the checker on an existing bundle.
orbit render  <file> --view <name,…|all|qa> [--size <W>x<H>] [--mode solid|edges|wire]
              [--hide <sel>]… [--only <sel>]… [--section <name|axis=len>] [--out <dir>]
        Headless PNGs. --qa is shorthand for --view qa --out screenshots.
orbit draw    <file> [--sheets <name,…|all>] [--units metric|imperial|dual] [--format svg|pdf] [--out <dir>]
        Working drawings (section 13). Runs the checker on the drawing facts of what it issues (13.10);
        a sheet whose content does not fit is an error, not a clipped drawing (13.8).
orbit view    <file> [--text <file.oil>] [--qa]
        Interactive window with hot reload; --qa also exports the QA screenshots at start.
orbit fmt     <file.oil> [--check]              Canonical formatting.
orbit fix     <file>                            Apply every machine-applicable fix (2.8), including writing out automatic targets.
orbit schema  [<kind>|<class>] [--card|--json|--markdown]
orbit new     <file> [--module metric|imperial] [--units metric|imperial]
        A document with its module, units and catalogue pinned (4.8).

orbit set     <file> <ref>.<param> <expr>       One SetField; `orbit set f.orb shell.thickness 30cm`.
orbit add     <file> '<statement>' [--into <ref>] [--after <ref>]
orbit rename  <file> <ref> <name>
orbit rm      <file> <ref>
        Each editing command (and `fix`) makes one change on an `.orb`; with --text <file.oil> the attached text
        follows (10.4). On a bare `.oil` it patches the statement or field in place through the source map (2.8),
        so comments, blank lines and field order elsewhere in the file are untouched; a rename there also patches
        every reference, or is refused when the new name would be captured.

orbit import  <file.oil> --into <file.orb> [--dry-run] [--base <file.oil>] [--replace]
orbit export  <file.orb> [--out <file.oil>]
orbit orb     info|log|undo|redo <file.orb>
orbit sync    status <file.orb>                 Replica state: confirmed sequence, pending and refused changes, notices.
```

`orbit sync push` and `pull` arrive with `orbit-convex`; until then the sync machinery is exercised through `MemoryHub` (10.7). `explain`, `mv`, `marks assign` and the tombstone and fork commands are deferred (1.2).

`cargo run` with no arguments runs `orbit view models/tudor.oil --qa`, preserving today's behaviour of opening the window and exporting the four screenshots. The project guide's "Building & Running" section is updated at integration, with the owner's approval: it describes startup as killing any running orbit process, which the viewer lock of 11.2 replaces.

---

## 12. The proof system

### 12.1 Shape

Evaluation is untrusted. `Model::prove` (the **prover**, in the core) writes a **bundle**: everything the checker needs to decide every obligation without asking the core anything. `orbit-check` (the **checker**) is a separate crate that depends only on `orbit-base` and `serde`, shares no code with the kernel, and is written from this section alone by someone who has not written the kernel. It is budgeted at 7,500 lines: bundle validation, plane evaluation with margins, convex clipping and area in 2D and volume in 3D, sort and sweep, a union-find, the per-form hosting rules, the bounds by role, the stair measurements, and the drawing checks of 13.10.

Each obligation ends as **proven** (certificate accepted), **refuted** (counterexample accepted) or **undecided** (neither). Undecided fails exactly as refuted does. A model is **accepted** when nothing is refuted or undecided.

```rust
pub struct ProofBundle {
    pub format: u32, pub catalog: u32, pub rules: Sym, pub ground: f64,
    pub kinds: Vec<KindRow>,               // every kind in use, defined kinds included
    pub materials: Vec<Sym>,
    pub instances: Vec<InstRow>,           // every instance, blocked and hidden ones included
    pub bodies: Vec<BodyRow>,              // shell cells, final cells, dropped cells and skin
    pub claims: Vec<ClaimRow>,             // every void applied, with the cells it removed
    pub relations: Vec<RelationRow>,       // declared and automatic (2.7)
    pub contacts: Vec<ContactRow>,         // every contact a certificate uses; certificates name them by index
    pub roofs: Vec<RoofRow>,               // per assembly and per dormer roof
    pub stairs: Vec<StairRow>,
    pub clearances: Vec<ClearanceRow>,
    pub lines: Vec<LineRow>,               // geometry that is not solid: levels, lot and boundary lines, room outlines
    pub attested: Vec<AttestRow>,          // facts the checker can only compare (12.2)
    pub issued: Vec<Sheet>,                // the drawings being issued, as IR (13.1); empty for `orbit prove`
    pub narrowed: Vec<NarrowRow>,          // resolutions only the evaluator knows of (12.2)
    pub evidence: Vec<Obligation>,
}
pub struct KindRow  { pub name: Sym, pub class: Sym, pub physical: bool, pub may_be_empty: bool,
                      pub roles: Vec<Sym>, pub expects: Vec<Expect> }
pub struct InstRow  { pub inst: InstId, pub kind: u32, pub parent: Option<InstId>, pub path: String, pub at: Option<Loc>,
                      pub state: InstState, pub bodies: Vec<u32>, pub storeys: Vec<InstId>, pub facts: InstFacts }
                      // bodies: every body that holds cells of this instance or of a descendant (a stair fused with
                      // nothing has one; a definition with two materials has two). "The cells of an instance" are,
                      // everywhere in this section, the cells tagged with it or with any descendant.
pub enum InstState  { Evaluated, Empty, Blocked }
/// What the expectations and rule limits of one instance depend on. Copied from its parameters by the evaluator.
pub struct InstFacts {
    pub rules: Sym,                        // the profile that applies to it: its own `rules`, else the document's; or `none`
    pub facts: Vec<(Sym, Sym)>,            // every `fact` parameter with its value, ("shape", "spiral"), ("style", "overhead"),
}                                          // ("enclosed", "false"), ("railing", "none"), ("automatic", "none"), ("motion", "none");
                                           // and ("tag", t) for tags a rule names

pub struct CellRow  { pub planes: Vec<Plane>, pub verts: Vec<P3i>, pub faces: Vec<(u16, Vec<u16>)>,
                      pub inst: InstId, pub part: u16, pub role: Sym, pub index: u32, pub material: u32,
                      pub parent: u32 }                          // index into its body's `shell`; for a shell cell, itself
pub struct SkinRow  { pub ring: Vec<u32>, pub normal: V3, pub source: (u32, u16) }      // welded vertex indices; (cell, face)
pub struct BodyRow  { pub id: InstId, pub members: Vec<InstId>,
                      pub shell: Vec<CellRow>, pub cells: Vec<CellRow>, pub dropped: Vec<CellRow>,
                      pub skin_verts: Vec<P3i>, pub skin: Vec<SkinRow> }
pub struct FaceRow  { pub owner: InstId, pub name: Sym, pub frame: Frame, pub length: f64, pub host: HostForm }   // 2.5
pub struct ClaimRow { pub claimant: InstId, pub target: InstId, pub role: VoidRole, pub auto: bool,
                      pub face: Option<FaceRow>, pub region: Vec<Vec<Plane>>,
                      pub removed: Vec<CellRow> }                // what the claim took out of the target; `parent` in its shell
                      // margins and fill are not in the row: the checker takes them from the class table (2.3)
pub struct RelationRow  { pub kind: RelationKind, pub subject: InstId, pub object: InstId, pub clear: f64, pub auto: bool }
pub struct ContactRow   { pub a: CellAddr, pub b: CellAddr, pub plane: Plane, pub polygon: Vec<P3i> }   // convex, counter-clockwise about the plane normal
pub struct RoofRow      { pub body: u32, pub members: Vec<InstId>, pub enclosed: bool,
                          pub footprints: Vec<Vec<V2>>,          // per member
                          pub extended: Vec<Vec<Vec<V2>>>,       // per member: the convex pieces of its extended footprint
                          pub attic: Option<Vec<V2>>,            // a dormer's roof: its attic polygon (6.7)
                          pub edges: Vec<RoofEdgeRow> }
pub struct RoofEdgeRow  { pub member: u32, pub kind: EdgeKind, pub a: V2, pub b: V2, pub plate: f64,
                          pub planes: Option<(Plane, Plane)>,    // the underside and top planes that bear on the edge, if any
                          pub over: Vec<(f64, f64, InstId)>,     // sub-ranges and the wall or glazing that stands beneath: owes F3
                          pub abuts: Vec<(f64, f64, InstId)> }   // sub-ranges and the member or mass the roof ends against: no F3
pub struct StairRow     { pub stair: InstId, pub flights: Vec<FlightRow>,
                          pub axis: Option<(V2, f64, i8)> }      // a spiral: centre in plan, outer radius, turn (+1 counter-clockwise)
pub struct FlightRow    { pub dir: V2,                           // unit plan direction of travel going up; a flight is `part` i + 1
                          pub treads: (u32, u32),                // first tread index and count: the cells tagged `tread[i]`
                          pub from: Option<u32>, pub to: Option<u32>,   // the landing it starts from, arrives on; None: a floor
                          pub arrival: (V2, V2),                 // the arrival edge in plan
                          pub rails: Vec<InstId> }               // the stair's railing children that serve this flight
pub struct ClearanceRow { pub owner: InstId, pub name: Sym, pub kind: ClearanceKind, pub cells: Vec<CellRow>, pub required: f64 }
pub struct LineRow      { pub owner: InstId, pub what: Sym, pub z: f64, pub points: Vec<V2>, pub closed: bool }
pub struct AttestRow    { pub rule: Sym, pub subject: InstId, pub measured: Option<f64>, pub holds: bool, pub message: String }
pub struct NarrowRow    { pub what: Sym, pub subject: InstId, pub object: Option<InstId>, pub volume: f64, pub reported: bool }
pub struct Obligation   { pub class: ObligationClass, pub subjects: Vec<InstId>, pub evidence: Evidence }
pub enum ObligationClass { G1, G2, G3, G4, G5, C1, C2, H1, L1, S1, R1, F1, F2, F3, D1, E1 }
pub enum Evidence { Certificates(Vec<Certificate>), Counterexample(Counterexample), Nothing }
pub enum Certificate {
    Data,                                                   // the checker recomputes from the bundle: G1, G3, G4, R1, D1, E1
    Planes(Vec<(CellAddr, CellAddr, Plane)>),               // separations: G2, G5, C1, L1, H1 on a slope
    Cover(Vec<(Surface, Vec<Vec<P3i>>)>),                   // convex pieces, each inside the named surface: H1, G5, F1, F2
    Contact(Vec<u32>),                                      // rows of `contacts`, their areas summed: C2, F2, F3
    Path(Vec<(CompRef, CompRef, u32)>),                     // S1: component, parent component, contact row
}
pub enum Counterexample {
    Ball { centre: V3, radius: f64, a: CellAddr, b: CellAddr }, Point(V3), Edge(u32, u32),
    Value { measured: f64, limit: f64 }, Missing(Vec<InstId>),
}
pub enum CellAddr { Body(u32, u32), Shell(u32, u32), Dropped(u32, u32), Removed(u32, u32), Zone(u32, u32) }
                                                 // (body, cell); (claim, cell); (clearance, cell)
pub struct FaceAddr(pub CellAddr, pub u16);
pub enum Surface { Face(FaceAddr), Skin(u32, u32) }   // a cell face, or a skin piece (body, index)
pub struct CompRef(pub u32, pub u32);            // (body, lowest cell index of the connected component)
pub enum Verdict { Proven, Refuted, Undecided }
pub struct Report { pub verdicts: Vec<(ObligationClass, Vec<InstId>, Verdict, String)>,
                    pub attested: u32, pub narrowed: Vec<NarrowRow>, pub accepted: bool }
pub fn check(bundle: &ProofBundle) -> Report;                      // orbit-check's whole public surface
```

The bundle is serialised as JSON (`.orbproof`). All of these types, and the types they use (`VoidRole`, `RelationKind`, `ClearanceKind`, `EdgeKind`, `HostForm`, `Expect`, the drawing IR), live in `orbit-base`.

**The checker validates before it reasons.** Every plane in the bundle, in cells and in certificates alike, must be finite and have a unit normal (`abs(n·n − 1) <= 1e-12`); every index must be in range; every lattice coordinate within `WORLD_MAX`. A bundle that fails is rejected as malformed, which is a failure of every obligation.

### 12.2 What "proven" means

- The subject of every statement is the stored data: lattice vertices and `f64` planes. A cell denotes the convex hull of its vertices.
- Every inequality a certificate relies on is evaluated in `f64` and accepted only with the margin `FP_BOUND`; by 5.2 rule 6 it then holds of the stored numbers.
- **Every statement carries its tolerance**, from the table in 5.2, and none relies on lattice points being exactly collinear or coplanar. "A and B do not collide" means: for every pair of their cells there is a direction along which `max over A − min over B` is at most `TOL` (61 micrometres). "These pieces cover that polygon" means: the uncovered area is at most the polygon's perimeter times `T_IN` (a strip 31 micrometres wide). "This polygon is a contact" means: its vertices are within `TOL` of a face plane of each cell and inside both face rings by the tolerant test. Areas and lengths compared with a threshold are compared in the design's favour by the same margins.
- **What is trusted.** The checker. The class table and the rule registry in `orbit-base`. The evaluator, in so far as it reports *what the author asked for*: the instance table and each instance's facts (its kind, its rule profile, its style and shape, its tags and opt-outs), the relations, the cell tags (instance, part, role, index), which face a void was placed in, and the layout statements of the roof and stair rows (which footprint a roof must cover and which member stands under which edge; which treads make which flight). These are tested by the suites of section 14, not proven.
- **What is not.** The kernel, the roof and stair geometry, the join solver, the vertical rule, the drawing code. In particular: **claim regions** are not trusted (H1 bounds where a hosted void may be, G5 bounds how large any void may be); **clearance zones** are not trusted (L1 validates each against the cells it stands on); **volumes** are not reported but recomputed (G5 is an exact tiling of each shell cell); the instance states `Empty` and `Evaluated` are recomputed from the cells; and what the shell of a block *should* have been is not provable in general, which is why roofs, stairs, contacts and support have obligations of their own.

The report separates what the checker **re-derived from cells** (proven) from what it could only **compare** (attested: `require` results, parameter ranges, schedule and symbol contents, room areas, dimensions to nominal anchors, and the two attested rows of 7.2). It lists every place where a guarantee was narrowed. Most of that list the checker builds itself: each automatic claim with the volume it removed, each `Fuse` overlap, each dropped sliver, and every opt-out found in the instance facts (`rules: none`, `enclosed: false`, `railing: none`, `well_guard: none`, `automatic` other than `all`, `motion: none`). The rest comes from the evaluator and is marked `reported`: wall crossings with the volume the crossed member lost (4.6) and omitted guard segments (7.7).

### 12.3 Obligations

| Code | Obligation | Certificate (what the checker verifies) | Counterexample |
|---|---|---|---|
| G1 | Each cell is a valid convex polytope (K1, K5) | the cell: every vertex within `T_VTX` of each plane it is on and not above any other by more than `T_VTX`; rings convex by the tolerant test and counter-clockwise; each edge in exactly two faces; a final cell at least `MIN_FEATURE` wide | the vertex and plane, with distance |
| G2 | Cells of one body are interior-disjoint (K2) | a separating direction for each pair whose boxes overlap, whichever members the cells belong to | a witness ball naming both member instances |
| G3 | The skin is closed and oriented (K3) | every directed edge, as a pair of welded vertex indices, occurs as often as its reverse. Combinatorial; no coordinate enters | the unbalanced edge |
| G4 | The skin is exactly the boundary, facing out (K4) | each skin piece names its source cell face; the checker verifies that the piece's vertices are within `T_IN` of that face's plane (skin vertices are welded, so they carry the weld's allowance as well as the cell's: 5.2), that it is convex and inside the face by the tolerant test, wound counter-clockwise about its `normal`, that `normal` is the face's outward plane normal, that pieces on a plane are pairwise disjoint and disjoint from every opposite-facing cell face there, and that for each cell face the pieces' area equals the face area less its overlaps with opposite faces, within `perimeter × T_IN` | the piece or face and the discrepancy |
| G5 | Nothing is lost and nothing extra is cut (K6) | below | the child outside its parent; the volume gap; the part of a void outside its bound |
| C1 | No two bodies interpenetrate | a separating direction for every pair of cells of different bodies whose boxes overlap; the checker enumerates the pairs itself (12.4) | a witness ball, the two blocks, their locations, a hint (`through`, `cut_by`, `fuse`, or move) |
| C2 | Declared relations are real | for each relation whose subject has cells: contacts between cells of the two blocks whose areas sum to at least `A_MIN`; for members of one body (`fuse`, `joins`), a shared face polygon of that area; for a relation with `clear`, instead a separation of at least that distance for each facing pair | "`stack` is declared through `big` but is 37 mm clear of it" |
| H1 | A hosted void lies in its host, whole and surrounded | below, by host form | the uncovered point; the guest vertex outside; the missing member |
| L1 | Clearances are free | the zone is valid (below), and a separating direction for each (zone cell, solid cell) pair whose boxes overlap, the owner's cells included | a witness ball and the available dimension |
| S1 | Everything is supported | 12.5 | the components with no path ("floating: `plunge` treads 8 to 19") |
| R1 | Rules hold | the checked rows of 7.2 are measured by the checker from cells it selects itself (below) and compared with the registry's limit; attested rows are compared only | the measured number and the limit |
| F1 to F3 | A roof covers its footprint, is closed, and is borne | 6.10, from the roof row | the uncovered plan point; the open sub-range or cliff face; the segment and its contact area |
| D1 | Drawings agree with the model | 13.10, on the drawing IR itself | the disagreeing entity |
| E1 | Nothing was skipped | no instance is `Blocked`; every instance of a physical kind has cells unless its kind may be empty; no instance of class `symbol` has any; every obligation the checker expects is present | the blocked or empty blocks; the missing obligations |

**The checker decides what must be proved.** It does not trust the bundle's list of obligations: it derives the expected set from the instance table, the facts and the tables, and a missing obligation is a refutation under E1. The built-in kind table it uses is generated from the catalogue and checked for staleness in CI (2.3); a defined kind gets the row of its class.

| Subject | When | Owed |
|---|---|---|
| every body | | G1 to G5 |
| every pair of bodies | | C1 |
| every relation | its subject has cells (an `opening` has none) | C2 |
| every connected component of a body that is not a site block | | S1 |
| every claim | | G5 locality and its bound by role (below) |
| every claim with a face | | H1 in the form of the face |
| a claim whose claimant's class has a `fill` (door, window, skylight) | | the guest fills its void (G5) |
| a `door` | fact `motion` is not `none` (the built-in: `style: single`) | L1 for its swing; R1 `door.clear.min` when the rule's `when` matches its facts |
| a `stair` | | L1 for one flight zone per flight (per tread and platform for a spiral), one zone per landing and two approach zones, at the profile's headroom (the `irc` height under `rules: none`); S1 |
| a `stair` | its profile is not `none` | R1 for every rule of its profile whose `when` matches its facts; and, when fact `railing` is not `none`, at least one `rail` cell per flight |
| a `floor` | its profile is not `none` | R1 `floor.guard` (attested) |
| every `clearance` section of an instance | | L1 |
| every roof row | | F1; F3 for each member listed in `over` |
| every roof row | `enclosed` | F2 |
| every `require`, every ranged parameter | | R1, attested |
| every dimension on an issued sheet | | D1 |
| every instance | | E1 |

`hidden` is presentation only: a hidden block is built, tabled and proved like any other.

**G5 in full.** For each body the checker proves an exact tiling. Every final cell, every dropped cell and every cell removed from the body by a claim names a parent shell cell. For each shell cell, its children lie inside it (vertices against planes, within `T_VTX`), are pairwise disjoint (final cells by G2, the rest by separating directions in the certificate), and their volumes, which the checker computes, sum to the parent's within its surface area times `T_VTX`. Dropped volume is at most 1 cm³ per body. Every removed cell lies inside its claim's region.

**And every void is bounded by what it is for.** The region a claim states is the evaluator's; the bound is built by the checker from other rows of the bundle, and every *removed cell* of the claim must lie inside it (vertices against planes, within `T_IN`). A bound is always a convex set or a short list of them, and a removed cell must lie in one.

| Role | Claimant → target | The bound, built by the checker |
|---|---|---|
| `Opening`, `Niche`, `Bay` | a hosted guest → its host | H1 (they have a face) |
| `Well` | a stair → a floor | in plan, the stair's validated zones (L1) where they reach the slab's height range, widened by the side margin and extended to the arrival edge, with the strip between two side-by-side flights (7.5). For a spiral: the disc about the row's axis of the row's radius plus the side margin, as the circumscribed polygon of its treads |
| `Passage`, `Pocket`, `CutBy`, `Seat` | the block that passes → the block that loses | the claimant's own shape, grown by the relation's `clear`. For a kind that is not `gross`: one shell cell of the claimant. For a `gross` kind (glazing, railing): the convex hull of the claimant's shell cells that share one `part`, which is one straight run, so a run that turns a corner is bounded leg by leg |
| `Headspace` | a floor → a site block | in plan, one shell cell of the floor; in height, from that cell's top to the next level line above it in `lines`, or 2.7 m above it where there is none |
| `Support` | a hosted guest → a member under its host | the guest's void profile on the face row, between its two jamb planes and from its sill to its head, through the target's thickness |
| `Room` | a dormer → its host roof | in plan, the `attic` polygon of the dormer's roof row; in height, below the underside planes of that row's edges |
| `Yield` | a host roof → a dormer's roof or wall | the claimant's `TopVol`: over one convex piece of one member's extended footprint, below the top planes of that member's edges |
| `Fuse` | a later member → an earlier one | one shell cell of the earlier member: the region is the overlap and nothing else |

A claim whose role does not fit its claimant and target (a `Yield` from something that has no roof row, a `Headspace` whose target is not a site block) is malformed. So a well cut too long, a passage bigger than the thing that passes, a host roof that eats more of a dormer than lies under its own surface, rock removed beside a floor and not over it, and a cell lost between shell and final body are all refutations, not golden-file differences.

A guest that must **fill** its void (a class with `fill`: 5 mm for door, window and skylight) is tested at the void's perimeter, where a gap would show, and not over its area, which a leaf, a pane or an empty cased opening need not cover. For each edge of the void's polygon on the host face whose class margin is not zero, the strip inside that edge from `fill` to `fill + 10 mm` deep must be covered by the projections of the guest's cells onto the face plane. A frame that stops short of its rough opening fails; a `style: cased` door, which is a frame and nothing else, passes, and so does a sill with horns, because nothing limits the guest from outside here (H1 clause 4 does).

**H1 in full.** The statement is about the host as it was before this void was cut: its final cells together with this claim's removed cells. The face row says which face the void was placed in and what kind of host it is.

*Slab host* (a wall or floor face; `HostForm::Slab`). With the face plane and the parallel plane `thickness` behind it:

1. the region is the void's profile between those two planes (a niche: between the face plane and its own back plane);
2. on the face plane, and for a through void on the back plane too, the part of the void's polygon that lies on faces of the host's **shell** cells is covered by faces of this claim's removed cells, so the hole is whole and is this claim's alone. Where the host never had material (the opening of a bay, the part of a void that reaches past a raked top) nothing is owed;
3. on each of those planes the margin ring (the polygon grown by the class's four margins, less the polygon) is covered by skin pieces of the host's final body, so the void is surrounded by host on every edge whose margin is not zero;
4. every cell of the guest that lies between the two planes lies inside the void's profile. Guest cells in front of the face or behind the back (a projecting sill, a casing, a bay's own walls) are outside the host and are held to C1 like anything else.

Nothing in this refers to the nominal height of the face: a window in the part of a gable wall that the roof's cap added passes, because the built skin surrounds it. Two overlapping voids fail at 2; a void across a mitre, a corner or the end of a wall fails at 3; a frame larger than its hole fails at 4, and a casing that only laps the wall face does not. A door at floor level and a full-height opening pass, because those edges have zero margin.

*Sloped host* (a roof plane; `HostForm::Sloped`). Clauses 1 to 4 hold with the top surface as the face plane and the underside as the back plane, the polygon on the underside being the profile carried along the plane's normal. The ring is 100 mm on both, and it must be covered by skin pieces that lie on this one plane: a skylight across a valley, a hip or a ridge has part of its ring on another plane and fails (`E-SKYLIGHT-OFF-FACE` at evaluation, 6.8). In addition the shaft continued 100 mm below the underside and widened by 100 mm contains no cell of any body but the guest's (separating directions), so a shaft never lands on a wall head. Skin on a roof plane ends at ridges, hips, valleys, dormers and other voids, so clause 3 is exactly the rule of 6.8.

*Framed host* (a glazing run; `HostForm::Framed`). The void has no solid faces to cover, so the statement is about members:

1. the region lies between the facing faces of the mullions on two of the face row's bay lines (each bay line moved inward by half the row's `mullion` width), from the guest's sill to its head, through the member depth;
2. no final cell of the host meets the interior of the region, and every removed cell of the claim lies in it: every pane and rail in the bay is gone, and nothing outside it;
3. the surround is intact: host cells with role `mullion` stand on both bounding bay lines over the whole height of the region, and above it there is a host cell with role `rail` across the bay (the run's head rail or a transom rail);
4. every cell of the guest that lies within the member depth lies between those two mullion faces and between sill and head. A guest one bay wide is therefore the bay less one mullion width, which is the `rough_width` it reports.

A claim without a face owes no H1. It is held by its G5 bound, and by what else its claimant owes: a dormer's `Room` and its host's `Yield`s by the dormer's contact with the host and by F1 on both roof rows; a `Support` cut by the hosted void it continues.

**Zone validity (L1).** The checker verifies each zone against the cells it stands on before testing it for emptiness. "The flight's treads" are the final cells tagged `tread` with the indices the stair row gives; a tread's *nosing line* is the edge of its top face that is lowest along the flight's direction.

- *A flight zone.* Its lower face passes within `TOL` through the nosing lines of the flight's first and last treads (for a flight of one tread: through that nosing line and, at the arrival edge, between the arrival surface and one riser above it); its upper face is at least the profile's headroom above the lower, measured vertically; in plan it covers the flight's treads except the side margin of 60 mm on each side (7.1).
- *A landing zone.* Its lower face lies on the top faces of the landing's cells; it is at least the headroom high; in plan it covers the landing less the side margin, is at least as wide as the clear width of each flight it joins, and shares an end edge with each of those flights' zones.
- *An approach zone.* Its lower face lies on the floor surface the checker finds there (the floor finder, below); it is at least the headroom high and at least the landing depth long, as wide as its flight's zone, and shares an end edge with it, so the zones tile the walking line.
- *A spiral tread zone.* Its lower face lies on the top faces of that tread's cells and covers them except the side margin; it is at least the headroom high.
- *A door swing.* `ClearanceKind::Swing` states the hinge axis. The checker requires that axis to be a vertical edge of a `leaf` cell lying in the leaf's face on the swing side; measures the leaf's width `w` and thickness `t` from its cells; and requires wedge cells that share the axis, lie wholly on the swing side of that face plane, turn from it through the angle the row states (at least 90 degrees) with no gap, are as high as the leaf, and each have their outer face at least `hypot(w, t)` from the axis. The union then contains everything the leaf sweeps, and contains neither the closed leaf nor the frame.
- *A `clearance` section's zone* is taken as declared.

**Rule measurements (R1).** For a stair the checker works from the stair row and the cells, per flight. The *walking surfaces* of a flight are, in order: the surface it starts from, its treads, the surface it arrives on. The height `z(S)` of a tread or a landing is the height of the top faces of its cells, which must be horizontal and agree within `TOL`. The height of a floor is found by the checker, not taken from the bundle, by the **floor finder**: over a probe point, the upward skin pieces of bodies other than the stair's, within a height window. At the foot the probe is 100 mm before the first nosing line and the floor is the highest such piece at or below the first tread's top; at the arrival it is 100 mm beyond the arrival edge and the floor is the lowest such piece at or above the last tread's top less `TOL`. Both probes are on the flight's centre line. The window is what keeps a slab, a roof or a beam overhead from being taken for the floor under a stair. No piece in the window is a refutation: the stair starts from, or arrives at, nothing. With `t_i` the position of tread `i`'s nosing line along `dir`:

| Measure | Formula |
|---|---|
| `RiserMax`, `RiserMin` | every `z(S_(k+1)) − z(S_k)` of the flight, the first and last included |
| `RiserSpread` | the largest minus the smallest of those, over all the stair's flights |
| `GoingMin` | every `t_(i+1) − t_i` of the flight, and the arrival edge's position less the last `t` |
| `StairWidth` | the extent across `dir` of the flight's cells tagged `tread` or `stringer` |
| `FlightRise` | `z(last surface) − z(first surface)` |
| `LandingDepth` | the extent along `dir` of the cells of the landing the flight arrives on |
| `HandrailHeight` | for each `rail` cell of the flight's railings: the vertical distance from the plane through the first and last nosing lines to each vertex of its top face |
| `GuardHeight` | for each `rail` cell of a well guard or landing guard: its top less the height the floor finder gives under it, the window being at or below the rail's top |
| `WalkGoingMin` (spiral) | with `r_w` the least distance of a tread's top face from the axis plus 12 in, `α` the angle about the axis between consecutive nosing lines and `q` the number of cells of a tread: `2·q·r_w·sin(α / 2q)` |
| `DoorClear` | across the opening: the gap between the innermost faces of the `frame` cells on the two jambs (a stop is a `frame` cell), less the thickness of the leaf, which stands in that gap when open at 90 degrees (7.2) |
| `Gap`, `FloorGuard` | attested by the core (7.2) |

Nothing is measured across a turn: a U stair's sixteen risers are eight per flight, the eighth up to the landing and the ninth up from it.

### 12.4 Collision detection

**Collision freedom is proved, not sampled.** Bodies are finite unions of convex cells, so "A and B do not interpenetrate" is exactly "every cell of A is separated from every cell of B", and each separation is one plane.

- **Broad phase.** The prover proposes pairs with an R-tree. The checker ignores that: it recomputes each cell's box from its integer vertices, sorts on x and sweeps, testing y and z, with boxes grown by `TOL`. Every overlapping pair must carry a certificate or a witness. A pair whose boxes are disjoint is separated by an axis plane, which the sweep itself has established. The pair set is complete by construction.
- **Narrow phase (prover).** Try the planes the two cells already have (a wall on a slab, a frame in its jamb, a mitre: contacts are certified by a shared plane at once). Otherwise run the separating-axis search over both cells' face normals and the cross products of their edge directions, keeping the axis of greatest separation. If `max over A of n·v − min over B of n·v <= TOL`, emit the plane. Otherwise clip one cell by the other's planes and find the Chebyshev centre of the intersection (a four-variable linear programme, solved incrementally in fixed order); if a ball of radius at least `T_SEP / 2` fits, emit it as the witness.
- **Verdicts.** A direction with overlap at most `TOL`: proven. A ball of radius at least 122 micrometres inside both cells (checked against every plane of both): refuted. Anything else is undecided and fails, with the pair and the measured overlap. The band exists so that no verdict depends on how rounding fell. Kernel output cannot land in it: two bodies in exact contact show an apparent overlap of at most `TOL / 2` even with both at the limit of G1 (5.2 rule 3). A design that does is told which two blocks to move.
- **What a refutation says.** Beside the witness, a C1 or L1 refutation between two placed blocks reports the smallest plan translation of the later block that clears the earlier (the least separating distance over the directions tried, along a wall's line first), and, when the later block is positioned by a point on a face and the overlap is about half its own width, the hint that `start(…)` or `end(…)` may have been meant instead of a centre.
- **Declared relations are not exemptions.** A window's wall has a real hole, mitred walls really are cut, a pocketed beam really has a pocket. Those pairs are proved disjoint like any other, and C2 additionally proves they touch. There is no "embed" relation and no pair is ever skipped.
- **Fusion is not an exemption either.** Blocks that form one body (an explicit `fuse`, the same-material blocks of one definition, a roof assembly) have their cells concatenated, never united, so G2 proves the members disjoint exactly as C1 would have, and a rail run through a post inside a definition is refuted with a ball naming both. An overlap the author wants is declared with `fuse:` and is then a `Fuse` claim: recorded, bounded, balanced in the tiling and listed in the report.

### 12.5 Support

**Support is connectivity, not statics.** Nodes are the connected components of each body's final cells: two cells are adjacent when they share a face polygon of at least `A_MIN`, and a component is numbered by its lowest cell index. Edges are contacts of at least `A_MIN` between components of different bodies, from the bundle's contact table. Roots are the components of site blocks (`terrain`); in a model with none, any component with a vertex at or below `document.ground` (by default the lowest level's elevation). `water` is neither a root nor a support. S1 holds when every component reaches a root. Working per component is what catches a tread whose rods were cut, a wall strip left above a full-width opening, and a mullion severed by a void.

`A_MIN` is 0.25 cm², a quarter of the smallest section the catalogue builds (rods, balusters and brackets are 12 mm square, 1.44 cm²), and the comparison is made in the design's favour, so no verdict turns on how a contact's corners were snapped. Whether a cantilever is strong enough is outside the system, and the report says "support: connectivity only".

### 12.6 Report and command

```
$ orbit prove models/starter.oil
model      models/starter.oil   catalog 1   rules irc   support: connectivity only
blocks 21  instances 96  bodies 31  cells 1,284
proven     6,412   geometric, re-derived by orbit-check
attested      58   ranges, requires, schedule contents, floor guards
refuted        0
undecided      0
narrowed   well up → deck 0.862 m³   under shell → attic   slivers 0   crossings 0   opt-outs 0
ACCEPTED

$ orbit prove models/starter-bad.oil
refuted  L1 headroom   stair `up`   models/starter-bad.oil:21:1
  the headroom zone above the arrival meets roof `attic` (models/starter-bad.oil:10:1)
  available 1.095 m, required 2.032 m   witness (5.84, 5.42, 4.31) r 0.12 m
  hint: move the stair toward the ridge, raise shell.top, or add a dormer over the arrival
REJECTED  1 refuted, 0 undecided
```

(Counts, source positions and the witness ball are illustrative; the well volume and the headroom figures are those of 7.10.) Every line names a block by its source name, with file, line and column from the source map (2.8). `--json` carries the same content, with instance paths, for agents. `--only` limits which obligations are listed and changes neither the bundle nor the verdict. The three acceptance models are gated in CI on `ACCEPTED` and on a golden copy of the `narrowed` lines, so a change in what was resolved automatically, a wall that newly crosses another, or a new opt-out is a test failure. Model C's golden copy lists its three trays with `rules: none`, the hung stair's three opt-outs (`rules`, `railing`, `well_guard`), and the volumes the site gave up to the house (`Seat`, `Headspace`).

### 12.7 Testing the verifier

- **Fixture pairs.** Every obligation class has at least one hand-written bundle that must be proven and one that must be refuted, kept as JSON; H1 has a pair for each host form (slab, sloped, framed); G5 has a pair for the tiling, one for the fill and one for **each role** of the bounds table (so nine: the spiral well is its own). H1 slab has four more that fix its clauses: a bay whose opening has no host material in part of it (accepted), a window with a sill whose horns lap the wall face (accepted), a frame wider than its hole within the wall's thickness (refuted, clause 4), and a skylight across a valley (refuted). Two pairs are on oblique snapped geometry, where no three lattice points are collinear: a wall turned 30 degrees in plan with a window, and a 9:12 roof slope with a skylight. The dormer, the stair well and the automatic passage of the F1 model (15.2) must pass G5 with their bounds before the bundle format is frozen.
- **Seeded faults.** From each accepted model, apply mutations and require the specific failure: push a block 1 mm into its neighbour (C1); drop a void claim (C1); move a block of a definition into its same-material sibling (G2, naming both); shorten a well by 10 mm (L1); lengthen it by 300 mm (G5 bound); grow a dormer's attic void 200 mm past its polygon, a host's `Yield` 100 mm above its top surface, and a `Headspace` 300 mm beside its floor (G5 bounds); widen a window's void 20 mm beyond its frame (G5 fill); delete a shell cell's child (G5 tiling); delete a hanger rod (S1 names the tread); flip a skin piece (G3); reverse the winding of every piece of one body, and mirror a group without re-deriving its skin (G4); add an internal membrane (G4); widen a void past its face (H1); slide a void across a mitre (H1 slab, clause 3); cut the hole on the outer face only (H1 slab, clause 2); remove a mullion beside a door in glazing, and leave a pane in its bay (H1 framed, clauses 3 and 2); move a skylight to 200 mm below the ridge of a 12:12 roof (H1 sloped); raise a joined wing's walls by 3 ft with the layout check off (F2, no cliffs); lift a headroom zone 300 mm off its treads, tilt a flight zone, and narrow a door swing to 60 degrees (L1 validity); stand a stair on a slab 20 mm below its `from` (R1, first riser); remove the slab at a stair's foot under a roof (R1: no floor in the window, where the unwindowed finder would have measured to the roof); remove every rail cell of one flight (R1); move a wall 100 micrometres into another (undecided); lower a beam into a headroom zone (L1); remove an obligation from the bundle (E1); change an overhead door's facts to hinged without adding a swing (E1); cut a block away entirely (E1).
- **Not faults.** The door-and-window pair of 5.3, whose jambs are 0.125 mm apart, is accepted with `W-NEAR-ALIGNED` and no dropped volume. A `style: cased` door fills its void. A column that rises through a hole a stair well has already cut is accepted with `N-AUTO-CLEAR`: no relation, and so no contact owed (4.5).
- **Tampered certificates and bundles.** Perturbed planes, a normal scaled to length 0.5 or 2, a NaN, swapped cells, a contact polygon outside its face, a removed cell attributed to the wrong claim or the wrong parent: each must be rejected.
- **Oracle.** Random convex pairs, random covers and random skins, decided in exact rational arithmetic on the unsnapped inputs; the checker's verdicts for C1, H1 and G4 on the snapped data must agree outside the stated tolerances. Half the cases are on small integer coordinates and half are the same cases turned through an arbitrary angle and snapped.
- **Metamorphic.** Translating a whole model by a lattice vector, rotating it by 30 degrees in plan, or splitting one cell in two, changes no verdict.
- **Fuzzing** of the bundle reader. **Completeness metric:** undecided verdicts on kernel output are counted in CI; the target is zero.

---

## 13. Working drawings

Drawings are derived from the model in the core, with no GPU, into one intermediate form. Nothing in a drawing is authored except annotations that refer to anchors, and what is issued is checked against the model (13.10).

### 13.1 The drawing IR

```rust
pub struct Drawing { pub view: InstId, pub name: Sym, pub kind: Sym, pub scale: f64, pub units: UnitPolicy,
                     pub projection: Projection,
                     pub prims: Vec<Prim2>,
                     pub symbols: Vec<(InstId, V2, V2)>,       // instances drawn as a symbol here, with the symbol's extent
                     pub omitted: Vec<InstId> }                // instances left out by `show` or `hidden`
/// A model point p is drawn at ((p − origin)·x, (p − origin)·y), in metres.
pub struct Projection { pub origin: V3, pub x: V3, pub y: V3,
                        pub cut: Option<Plane>,                // normal toward the viewer
                        pub extent: Vec<V2> }                  // the view's frame, in view coordinates: nothing is drawn, and
                                                               // nothing is cut, outside it (13.2)
pub enum Prim2 {                                  // coordinates in metres in the view plane
    Line     { a: V2, b: V2, pen: Pen, src: InstId },
    Polyline { pts: Vec<V2>, closed: bool, pen: Pen, src: InstId },
    Arc      { c: V2, r: f64, from: f64, to: f64, pen: Pen, src: InstId },
    Region   { outer: Vec<V2>, holes: Vec<Vec<V2>>, hatch: Hatch, src: InstId,
               poche: Option<Sym> },              // the material, when the region is a body cut by the view's plane
    Text     { at: V2, parts: Vec<TextPart>, height_mm: f64, anchor: TextAnchor, angle: f64, src: InstId },
    Dim      { a: V2, b: V2,                      // the two witness points
               ends: (Feature, Feature), axis: V3,             // what is measured, and along which model direction
               line: f64,                         // signed distance on paper from the witness points to the dimension line, mm
               values: Vec<DimValue>,             // one per unit system printed; two when dual
               chain: Option<(u32, u32, Option<u32>)>,         // (chain, position, parent: the index of the Dim this run must sum to)
               src: InstId },
    Mark     { at: V2, of: Feature, value: DimValue, label: String, src: InstId },   // an elevation mark: a level, a plate, a ridge
}
pub struct DimValue { pub system: UnitSystem, pub quantum: f64, pub quanta: i64, pub text: String }   // prints quanta × quantum
pub enum TextPart { Lit(String), Length(f64), Area(f64), Elev(f64), Slope(f64) }   // formatted by the drawing's unit policy
pub enum Pen { Cut, Outline, Medium, Fine, Hidden, Above, Center, Hatch, Dim }
pub enum TextAnchor { Start, Middle, End }
pub struct Table { pub schedule: InstId, pub columns: Vec<Sym>, pub rows: Vec<(Vec<InstId>, Vec<Vec<TextPart>>)> }
pub struct Sheet { pub name: Sym, pub size: Sym, pub size_mm: V2, pub placed: Vec<(Drawing, V2)>,
                   pub tables: Vec<(Table, V2)>, pub title: TitleBlock,
                   pub index: Vec<(String, String)> }          // on the first sheet of a set: number and title of every sheet
pub struct TitleBlock { pub project: String, pub address: String, pub designer: String,
                        pub number: String, pub page: (u32, u32),          // this sheet, of how many
                        pub title: String, pub scale: String,
                        pub units_note: String, pub date: String, pub north: Option<f64>, pub notes: Vec<String> }
pub struct Symbol2 { pub prims: Vec<Prim2> }                  // in the block's plan frame; text still in typed parts

pub enum Feature {                                // something a dimension can end at, which the checker finds again in the bundle
    Vertex(CellAddr, u16),
    Face(FaceAddr),
    Mid(Box<Feature>, Box<Feature>),              // the centre of an opening: between its two jambs
    Datum(u32),                                   // a level: a row of the bundle's `lines`
    Line(u32, u32),                               // a vertex of a lot line, a boundary or a room outline: (row, index)
    Nominal(V3, InstId),                          // an anchor that is no cell feature (a centre, a path end inside a junction)
}
```

A symbol's text is carried as typed parts and a schedule row as typed values (2.7), so one model yields correct metric, imperial and dual sheets. A text value built in the language from quantities (`"R.O. " + rough_width`) keeps them as quantities too (`Value::Text`, 2.2). All of it is formatted in exactly one place, `Model::drawing` and `Model::sheets`, when a drawing is made for a unit policy; never inside a kind and never at evaluation. Dimensions and elevation marks are primitives of their own, carrying what they measure, the number they print and the string, so that obligation D1 can check the drawing itself and not an account of it. `Hatch` is defined with materials (11.1). The types live in `orbit-base`.

### 13.2 Views

A view is a direction, an optional cut plane, a scale, an extent and a selector (`show`). What a view shows is decided by geometry; a block's storeys (4.1) only label it.

| View | Direction | Cut | Shows |
|---|---|---|---|
| plan of a level | down | horizontal, at the level's `cut` height above it: fixed, never moved to catch a window | **at the cut**, the section of every selected cell that crosses it (poche); **below**, a hidden-line view looking down of everything selected, with no depth limit unless `depth` gives one, so the floor, the terraces, lower roofs and the site beyond the building all appear; **above**, dashed, the kinds flagged `plan_above` between the cut and the next storey level (the top of the model, for the highest) |
| roof plan | down | none | eaves in outline, ridges, hips and valleys, slope arrows with pitch, wall line below dashed, skylights, chimneys |
| elevation | horizontal | none | hidden-line view; ground line; level marks |
| section | horizontal | a vertical plane along its line, carried on to the view's extent at both ends | poche, the site included; then a hidden-line view beyond to `depth`; level marks |
| site plan | down | none | the roof plan of everything, terrain and water outlines, the `lot` boundary and setback with their dimensions, north arrow |

A wall that spans two storeys is therefore cut on both plans, a roof whose eaves dip below an upper plan's cut shows a band of poche along each eave with the eave below and the ridge dashed above, and a plinth below the lowest level is seen from above on that level's plan where nothing covers it. The plan a **symbol** appears on is the one thing the storey decides: a door or window is drawn as its symbol, with its tag, on the plan of its one storey (4.1), and a stair on the plan of every storey it serves. On any other plan whose cut crosses it (a tall stair window that runs through two storeys) a door or window is drawn as what the cut finds, its frame and glass in section, with no symbol and no tag, so no plan shows solid wall across a hole.

**Extent.** Every view has one: a closed path in the view plane outside which nothing is drawn or cut. `extent: auto` is the bounding rectangle of the selected **building** bodies as the view sees them, grown by 2 m; for a `site_plan` it is the lot where there is one, and otherwise the bounds of everything selected. Site bodies are clipped to the extent and never enlarge it, so a house on a hectare of terrain is drawn at the scale of the house. A stated `extent` is a path in the view's frame.

**Glass is opaque in drawings.** Every material occludes in hidden-line views, so an elevation shows a window's frame and glazing bars and not the furniture behind them. `see_through: true` on a view makes transparent materials transparent there.

**The site is drawn where it is cut, and never hides the house.** In a **section**, `site: cut` (the default) treats site bodies like any others: they are cut by the section's own plane and poched in their material (13.3), and what lies beyond the plane is seen in the hidden-line view. Because the cut runs to the extent, the ground continues past the building on both sides. In an **elevation**, `site: profile` (the default) uses a *profile plane*: the vertical plane square to the view direction through the nearest point of the selected building bodies. Site in front of that plane is left out. Its section by the plane is the ground line, drawn with the `Cut` pen and no poche. Site beyond the plane stays in the hidden-line view as background, so a cliff behind the house is drawn and the boulders in front of it are not. Building edges hidden by site bodies alone are drawn with the `Hidden` pen, dashed: a slab edge or a footing below grade reads as buried. `site: full` draws the site whole, as solids; `none` omits it. Three golden drawings of Model C fix this: the south elevation (the stream bed as ground line, the cliff behind the trays), the section through the stair (the ledge poched under the living tray, the plinth standing in the bed) and the site plan.

### 13.3 Section cuts (poche)

1. For each selected body that is not drawn as a symbol, and for each material in it, `Skin::cut` (5.3) gives the closed loops in which the cut plane meets the body's skin. They come from the welded, conforming skin, so they close by identity of their points, on oblique geometry as on axis-aligned, with no tolerance and no repair. The half-open rule applies: a body that only touches the plane from the far side is not cut, so a plan cut exactly at a floor's top shows what stands on the floor, once.
2. Each loop set becomes a `Region` with the material's hatch, marked as poche with its material.
3. The outline is drawn with the `Cut` pen, except where two regions of the **same material** from different building bodies share an edge: there no line is drawn. Shared stretches are found as intervals along a common line, with points within `TOL` of the line on it. A partition butted to the shell, two mitred walls and a slab under its parapet therefore read as one cut with no joint, while brick against concrete keeps its line. Site bodies never merge with building bodies, so rubble masonry stays distinct from a rubble cliff and the cut edge of the site is the ground line.

Because cells are proved disjoint and skins closed, poche has no gaps to heal.

### 13.4 Hidden-line removal

Object space, over convex pieces, with the tolerances of 5.2.

1. **Occluders**: the front-facing skin pieces of every selected body (transparent materials too, unless the view is `see_through`). In a view with a cut, every skin piece is first **clipped to the far side of the cut plane**, and the poche regions of 13.3 are added as occluders lying in the plane, so nothing in front of the cut is drawn and nothing is seen through a cut solid. Occluders are projected to the view plane with depth and indexed in an R-tree.
2. **Candidate edges**: crease edges with at least one front-facing piece, clipped the same way; smooth-group edges only where one adjacent piece faces front and the other back (a silhouette), so a faceted column draws as two lines, not sixteen. An edge between two pieces that are coplanar and of the same material is not a candidate even when the pieces belong to different bodies, so stacked walls of one material show no seam.
3. For each candidate edge `E` and each occluder `P` whose box overlaps it, other than pieces adjacent to or coplanar with `E`: clip `E` to the convex polygon `P`, giving one parameter interval. Depth is linear along `E` and planar on `P`, and since bodies are proved not to interpenetrate, `E` cannot pass through `P`; one comparison at the interval's midpoint decides the whole interval. If `P` is nearer by more than `TOL`, the interval is hidden.
4. The visible part of `E` is the complement of the union of hidden intervals. A visible segment is drawn with the `Outline` pen when a point just to one side of it is covered by no occluder (an R-tree point query), otherwise `Medium`.
5. Coincident segments are merged (bodies in contact share edges), and **the heavier pen wins**: a poche outline over a projected edge stays `Cut`. Hidden parts are not drawn, except those that only site bodies hide (13.2).

The collision proof is what makes this simple: there are no intersection lines between solids to find, because there are no intersections.

### 13.5 Plan conventions

- **Solids** follow 13.2: cut where they cross the plane, seen below it, dashed above it when their kind is flagged `plan_above` (floors and roofs, so the edge of the slab or the eaves overhead is shown; beams; dormers), together with the wells and openings of the floor above. An opening in this level's own floor is outlined with a cross.
- **Symbols replace both the cut and the projection** of the kinds that have one. A symbol is given its instance's state relative to the cut (`view.state`: `cut` when any of its cells crosses the plane, `below` or `above` when all lie on one side) and the cut's elevation (`view.cut`):
  - a **door**, by `style` (8.2): `single` is the leaf at 90 degrees and a quarter arc of the leaf's width; `overhead` is the closed leaf and a dashed rectangle `height` deep inside the room, where the door travels; `cased` is the two jambs. A defined door draws its own `symbol`, with the arc from its `motion` section;
  - a **window** in state `cut` is two sill lines and a glass line in the wall gap; in state `above` (a clerestory) the same, dashed; `below`, the same in the `Medium` pen;
  - a **`glazing`** run is its cut mullions and one glass line;
  - a **stair** is its tread lines, a break line where the flight passes the cut, an arrow with direction and riser count ("UP 15R"), and the part above the break dashed; on the plan of the storey it arrives at, the whole flight with "DN";
  - a **skylight** is its outline, dashed on the plan below it;
  - a **railing** is one line along its centre with its posts as squares; balusters and rods are not drawn in plan. A parapet has no symbol: it is cut or seen like a wall;
  - defined kinds use their `symbol` section, and a kind of class `symbol` is nothing else.
- **Detail** is passed as `view.detail`, from the scale: `fine` at 1:25 and larger, `coarse` below 1:100, `medium` between. The paired metric and imperial scales (13.8) fall in the same range, so a sheet shows the same symbols in both systems.
- **Tags and marks.** Each door, window, skylight and glazing run carries its mark in a tag beside its symbol. Each section and elevation that crosses or faces a plan is marked on it with its name. Each view is titled beneath with its name, its scale and a **bar scale**; an elevation is titled by its true bearing ("South-west elevation": the view direction turned by `document.north`, to the nearest of eight), whatever the block is called. Rooms carry their name and area (13.6).
- **Line weights** on paper: `Cut` 0.50 mm, `Outline` 0.35, `Medium` 0.25, `Fine`, `Center` and `Dim` 0.18, `Hidden` and `Above` 0.18 dashed (2 mm on, 1 mm off; `Center` 6-1-1-1), `Hatch` 0.13. Text is 2.5, 3.5 and 5 mm high; a symbol's `text` size is a paper length. Hatches are drawn at paper spacing: `concrete` dots, `brick` and `timber` lines at 45 degrees 1.5 mm apart, `stone` and `rubble` crossed lines 2 mm apart, `earth` lines at 45 degrees 3 mm apart, `steel` solid, `insulation` lines 1 mm apart, `water` broken horizontal lines 2 mm apart.
- **Elevations and sections** carry a ground line (13.2, or a line at `document.ground` when there is no site) and a `Mark` for each level, each plate and each ridge, with name and elevation.

### 13.6 Spaces

`space kitchen on ground at (2m, 1.5m)` is the room of that level (`Rooms`, 4.7) that contains the seed. The level's rooms are computed once:

1. Take a rectangle one metre larger than the model's bounds on that level as a `Region2`.
2. Subtract the footprint strips of every enclosing and bounding member, and the footprints of obstacles, that pass through the band from 100 mm to 1 m above the level's floor (4.7). Footprints are gross, so doors and windows are closed; the rectangle of an `opening` that reaches within 100 mm of the floor is put back. The result is a set of convex pieces.
3. Cut the pieces along every `boundary` line of the level; edges on a boundary line are not shared.
4. Flood from the border of the rectangle through shared edges. What the flood reaches is outside. The other pieces, grouped by shared edges, are the rooms.

A seed in a room gives the space that room's outline (a stage 2 output). A seed outside is `E-SPACE-OPEN`, with the gap the shortest path from the seed to the border first crosses. `outline:` on the space replaces the search. `area` is the room less the wells and holes of the level's floors, and `perimeter` comes from its outline; both are stage 5 outputs, for drawings and `require`, because wells depend on stairs that may themselves be placed by a room (3.2).

Tests: Model A's two rooms (the loft's area excludes the stair well; the guard round the well bounds it). On model C: a terrace enclosed by parapets alone is a space; the living room, enclosed by glazing, a sill wall and two `boundary` lines, with the stone core an obstacle inside it and left out of its area, is a space; removing one boundary gives `E-SPACE-OPEN` naming the gap.

### 13.7 Dimensions

**Automatic chains on plans.** For each of the four sides of the plan's bounding rectangle (axes taken from the longest wall), collect the exterior faces that look toward that side and are not hidden from it: wall and glazing faces first, and, where the level has no enclosing member on that side, the edges of its floor slabs and the faces of free-standing structure (columns, piers, a core). A house of trays and piers is therefore dimensioned as fully as a house of walls. This definition works for L, U and pinwheel plans alike. Three tiers, outward: openings, faces with corners and jogs, overall. Openings are dimensioned to the jambs of their **voids** (the rough opening, which is what is built and what the schedule lists as `rough_width`) or to their centres, as the plan's `measure: edges | centres` says (the default is edges when the document's module is metric, centres when imperial). A tier that would repeat the one outside it (a side with no openings, a side with a single face) is not drawn. Tiers are 8 mm apart on paper, the first 12 mm from the outermost **building** geometry on that side; site bodies do not push the chains out. A segment too short for its text has the text moved out on a leader, alternating sides.

**Interior chains, until everything is located.** A member is *located* on an axis when some dimension on the plan ends on one of its faces across that axis; an opening, when one ends on a jamb or on its centre. The exterior tiers locate the exterior. Then, in `draw/dims.rs`, a coverage pass:

1. *Across the building.* Along each of the plan's two axes, consider the lines through the building parallel to that axis. Among those that cross at least one wall, glazing run or obstacle not yet located on it, take the ones that cross the most; positions that cross the same set of members form intervals, and the chain is placed at the midpoint of the widest, so the choice is deterministic and the chain never grazes the end of a wall. It runs from inside face to inside face of the exterior members, through both faces of everything it crosses. Repeat until nothing unlocated is crossed by any line, to at most eight chains per axis.
2. *Along interior walls.* Each interior wall or glazing run with openings gets one chain along it, from its end faces through the jambs or centres of its openings, on the side with more room.
3. *What is left* (a wall oblique to both axes, a curved run, anything past the cap) is reported by name as `W-DIM-UNLOCATED` and counted among the narrowings of D1 (13.10), so a set is never silently short of the dimension that locates a wall. An author dimension (below) locates like any other and silences it.

`dims: none` on the plan removes all automatic chains, and the warning with them.

**Rounding.** With display quantum `q` (1 mm, or 1/16 in), a length `L` prints as `N = floor((|L| + T_ON) / q + 1/2)` quanta. The `T_ON` absorbs lattice noise: the lattice holds no decimal millimetre exactly, so a 12.5 mm board is 12.4998 mm at one place and 12.5008 mm at another, and without the allowance it would print `12` here and `13` there. With it, any length within `T_ON` of a tie rounds up, everywhere, and the same block at any position prints the same number.

**Chains close, top down, and equal lengths print equal.** The overall is rounded on its own. Each tier is then closed to the tier above it: the faces tier to the overall, and each run of the openings tier to the face segment it spans. To close a run, every segment is rounded on its own; if the sum misses its parent by `k` quanta, `k` segments are moved one quantum back, chosen by how far their own rounding went in the offending direction, **wall segments before openings** (an opening is moved only when no wall segment qualifies) and the later segment first on a tie. Every printed segment is then within one quantum of the truth, every run sums exactly to the segment above it, an opening's segment prints the `rough_width` its schedule row prints (in every run that has a wall segment to take the difference, which is every run but an unbroken ribbon of openings), and two equal walls print the same number unless closing forbids it. Model A's 8 m north wall, with a 1.8 m window in the middle, prints `10'-2 1/16"`, `5'-10 7/8"`, `10'-2"` under `26'-2 15/16"`: the two 3.1 m segments each round to `10'-2 1/16"`, which would overshoot by a sixteenth, so the later one gives it back and the window keeps its width.

**Author dimensions.** A dimension stores anchor references; its value is recomputed, never typed.

- `dimension from A to B` measures between two anchors. `axis` says along what: `aligned` (the default for two points: the distance between them), `x`, `y` or `z` (along that axis of the frame of the level or view it belongs to), or `along(edge)`. When an end is an edge or a face, the default is the perpendicular distance to it. `dimension from shell.sw to front.threshold` is therefore the distance from the corner to the door's threshold line, square to that line.
- `dimension through [a, b, c, …]` is one chain through the listed anchors, with an overall, closed by the rule above. Interior strings are written this way.
- `offset` is the distance on paper from the geometry to the dimension line, and `side: left | right` (default `right`) is the side of the direction of measurement on which it is drawn.
- `on L` shows the dimension on the plans of level `L`; `of V` on view `V` alone. A `z` dimension belongs to an elevation or section.

A non-chain dimension and an overall are always within half a quantum of the truth. Sections and elevations get their level, plate and ridge marks automatically; sill and head heights are in the schedules (13.8). The interior clear height of a storey is not dimensioned automatically: `dimension from deck.top to attic.underside { axis: z }` on a section does it.

### 13.8 Schedules, sheets and output

**Schedules.** `schedule doors of class(door)` collects the row of every selected instance (2.7), each cell a typed value formatted for the sheet's units. The default columns come from the class (8.6). Doors and windows list mark, width, height, rough width and height, **sill, head**, style, level and host; `sill` and `head` are heights above the floor of the instance's storey level, which is how they are set out on site, and the absolute elevations are the optional columns `sill_elev` and `head_elev`. `stairs` lists rise, riser count, riser, going, width, handrail height, guard height and headroom (the height proved clear over the walking line, 12.3). `glazing` and `skylights` have schedules of their own. Every key of an instance's `data` (4.8) is available as a column, so a fire rating or a glazing type is one field on the block and one name in `columns`. A mark names a type (10.4): instances of one mark are one row, with a count and the levels they occur on, and the tag beside each of them on the plans shows that mark; `group: false` lists every instance on a row of its own.

**Sheets.** Sizes A0 to A4, ARCH A to E and ANSI A to E. A `scale` is any ratio (`1:75`) or an imperial scale written as paper length to the foot or as inches to feet. Five pairs have a neighbour in the other system and are what the defaults use: 1:20 and `1/2"`, 1:50 and `1/4"`, 1:100 and `1/8"` to the foot (1:24, 1:48, 1:96), 1:200 and 1 in to 20 ft (1:240), 1:500 and 1 in to 40 ft (1:480). Views are placed in reading order in a grid inside the border unless given `at`.

- **Defaults.** A view with no `scale` is drawn at 1:50 (`1/4"`), stepping to 1:100, 1:200 and 1:500 (their imperial neighbours in an imperial document) when it would not fit its sheet. Automatic sheets are A2 (ARCH C), take as many pages as their views need, and step to A1 and A0 (ARCH D and E) for a view that does not fit at 1:500. Past that it is `E-SHEET-OVERFLOW`, with the extent that would fit: the remedy is a smaller `extent` or a stated scale. The first sheet of an automatic set carries the sheet index.
- **Nothing is left off.** A view that does not fit a declared sheet at a declared scale is the error `E-SHEET-OVERFLOW`, and `orbit draw` writes nothing for that sheet; a set is never issued with a plan silently missing.
- **The other unit system.** A sheet is declared in the document's system. Issued with `--units` in the other, its scales map to their neighbours (a scale with none is kept as its ratio), its size to `size_alt`, or to the paired size when none is given (A4 to A0 with ARCH A to E, and with ANSI A to E), and **the layout is run again**. The pairs do not scale together exactly, so if the views no longer fit, the sheet steps to the next size up and says so (`N-SHEET-STEPPED`). Positions given with `at` are kept in proportion to the drawing area.
- **Title block.** Project, address and designer from the document (8.1); sheet number, "sheet n of N" and title; the scale in the notation of the unit system (`1:50` or `1/4" = 1'-0"`), a units note, the date from `document.date` (never the clock, so output is reproducible), on plans a north arrow turned by `document.north`, and notes. The notes of an automatic set state what the set does not contain, so it is not mistaken for a permit set: no foundation plan, no ceiling-height lines under sloping ceilings, no storey or ceiling heights beyond the level marks, no wall-type or hatch legend, roof pitch and overhang on the roof plan only, no keynotes or specifications, support checked for connectivity only; and, where the dimension pass left any, the members it could not locate.

**Writers.** Hand-written, no dependencies. SVG at physical size in millimetres. PDF 1.4: one page per sheet at the sheet's size in points, the built-in Helvetica with its standard width table for layout (so no font is embedded), WinAnsi text, hatches as clipped line patterns, objects in a fixed order and no timestamps other than `document.date`, so the file is reproducible byte for byte. A `Dim` is drawn by one fixed convention (witness lines from the two points, the line at its offset, ticks, the text above the line) and its strings are emitted as they stand in the IR. DXF is deferred (1.2).

**Commands.** `orbit draw house.oil --sheets all --units metric --format pdf --out out/` writes the whole set; `--units imperial` or `dual` re-issues it in the other system; `--sheets a101,a201` selects sheets (11.3).

### 13.9 Units

```rust
pub enum UnitSystem { Metric, Imperial }
pub struct LengthFormat {
    pub system: UnitSystem,
    pub metric_m: bool,        // metres with three decimals instead of integer millimetres
    pub round_mm: f64,         // metric rounding: 1, 5 or 10
    pub inch_den: u32,         // imperial denominator: a power of two up to 64
    pub feet_zero: bool,       // print 0'-6" rather than 6"
}
pub enum SlopeFormat { Ratio12, Degrees, Percent }
pub struct UnitPolicy { pub primary: LengthFormat, pub secondary: Option<LengthFormat>, pub slope: SlopeFormat }
```

- **Input** is free: any literal in any system anywhere, whatever the document displays.
- **Display** is declared by the document: `units` chooses the primary system, `round` its quantum, `round_secondary` the quantum of the other system (by default 1/16 in beside metric and 1 mm beside imperial; used for the bracketed value under `dual`, and as the primary quantum when a set is re-issued with `--units`), `length_unit`, `slope` and `feet_zero` the rest (8.1). Display never changes the model: catalogue defaults follow `module`, which display options do not touch (4.8).
- **Rounding** is the rule of 13.7, `N = floor((|L| + T_ON) / q + 1/2)`, for every length, in both systems.
- **Metric**: integer millimetres, or metres with three decimals; areas in square metres with two decimals; elevations in metres with a sign and three decimals (`+2.700`, `±0.000`).
- **Imperial**: with `N` in units of `1/den` inch, feet are `N div (12·den)`, inches `(N mod (12·den)) div den`, and the remainder over `den` is reduced. The forms, which are also exactly what the lexer reads back (9.1): `12'-6 1/2"`; whole feet `12'-0"`; **the whole-inch digit is always printed when feet are** (`12'-0 1/2"`, never `12'-1/2"`); under a foot `0'-6"`, or `6"` with `feet_zero: false`; under an inch with no feet printed, the bare fraction `1/2"`; zero `0"`; a negative value with one leading minus. Rounding carries: 0.3046 m is `1'-0"`, not `0'-12"`. Areas in square feet with one decimal. Elevations are signed lengths with feet always printed: `+9'-6"`, and zero is `0'-0"`. Checked values: 3.81 m is `12'-6"`; 0.9 m is `2'-11 7/16"`; 12.345 m is `40'-6"`; 3.6703 m is `12'-0 1/2"`; 0.0127 m is `0'-0 1/2"`, or `1/2"` without `feet_zero`.
- **Dual**: primary, then secondary in brackets: `12'-6" [3810]`.
- **Slopes**: `9:12` (rise in 12), degrees with one decimal, or percent.

### 13.10 Obligation D1: drawings agree with the model

`orbit draw` evaluates, lays out each requested sheet for its unit policy, puts the sheets themselves in the bundle (`issued`, 12.1) and does not write a sheet on which D1 is refuted. The checker works on the drawing IR, with the view's `Projection`, its own implementation of the formatting rules of 13.9, and the bundle's cells. It verifies:

- **Each `Dim`.** Both ends resolve in the bundle. The two witness points are where the projection puts the two features, within half a pen width on paper. The checker measures the distance between the features along `axis`: between the two face planes when both ends are faces, which carries no vertex snap, and otherwise between the stored points. It must be within `q/2 + T_ON` of `quanta × quantum` for a single dimension or an overall whose ends are faces, levels or lines, within `q/2 + T_IN` when an end is a vertex (two snapped vertices may each stand `T_VTX` from where the core measured), and within one quantum for a member of a chain; every chain run sums, in whole quanta, exactly to the `Dim` it names as its parent; and `text` is what the checker's own formatter prints for that value.
- **Each `Mark`.** It stands at the projected height of its feature, and its value and text agree with that height in the same way.
- **Each cut.** For each body the view cuts and each material, the checker computes the body's section itself from the cells: the convex polygons `C = cell ∩ plane` of the cells that reach more than `T_ON` to the viewer's side of the plane, clipped to the view's `extent`. For every such `C`, the area of `C` inside the `Region`s marked as poche for that body and material equals the area of `C`, within its perimeter times `T_IN`; and the total area of those regions equals the total of the `C`s within the same margin. Poche therefore covers the section and nothing else: a region that is missing, shifted, mirrored or drawn for the wrong material fails, including one whose area and bounds happen to match.
- **Completeness of the cut.** Every cell that crosses the plane within the extent belongs to a body with poche in the view, to an instance listed in the drawing's `symbols`, or to one listed in `omitted`. The report gives the number omitted per sheet and the members left unlocated by the dimension pass (`W-DIM-UNLOCATED`, 13.7), as narrowings.

A dimension that ends on a `Nominal` feature (an anchor that is not a vertex or face of any cell, such as a centre) is issued and **attested**: the checker verifies the arithmetic and the placement from the stated point, and the report counts it. An anchor maps to a cell feature when a vertex or face lies within `T_IN` of it, and to `Nominal` otherwise; levels, lot lines, boundaries and room outlines map to `Datum` and `Line`, which the checker finds in the bundle's `lines`. Schedule cells and symbols are attested too: the report states what each claims, and the core warns when a symbol drifts from its solid (9.4).

**What D1 does not prove.** The SVG and PDF writers are trusted to draw the IR; they are small, have no geometry in them, and are covered by byte-for-byte golden files. Hidden-line completeness (that no visible edge is missing) is not proved. It is covered by golden drawings and by two metamorphic tests: the drawings of a model and of the same model with every cell split in two must be identical; and the drawings of a model turned 30 degrees in plan must have the same regions, the same loop counts and the same dimension texts as the original.

---

## 14. Quality strategy

- **Invariants in the loop.** K1 to K6 are asserted after every kernel operation in debug builds and in every kernel test. A kernel bug is caught at the operation, not in a screenshot.
- **Unit tests** for every kernel operation, every kind (the lists in 6.11 and 7.10 are the minimum), every formatter table, every row of the `apply` and conflict tables, every row of the rule registry, and every row of the tolerance budget of 5.2 at its limit, on oblique inputs.
- **Property tests** (`proptest`, a dev-dependency, for its shrinking):
  - kernel: `vol(A) = vol(A − B) + vol(A ∩ B)`; disjointness after subtraction; the union of a body's final cells does not depend on the order of the claims on it; no sliver piece is dropped that a neighbour with the same parent shell cell could have absorbed whole, and none is absorbed across a shell boundary (5.3);
  - language: for every document reachable through `apply`, importing `print(d)` into `d` yields an empty change, apart from the `SetName` of synthesised names (2.4), and `print(parse(s))` is a fixed point, including documents with shadowed, deleted, unnamed and unparseable content;
  - engine: incremental evaluation equals evaluation from scratch, diagnostics included, after random edits, and after `Engine::reset` to a randomly edited document;
  - documents: `apply` never panics on arbitrary op sequences and leaves names unique in every live scope; the convergence properties of 10.7; a process killed at any store write reopens consistent (10.7 case 15);
  - units: `parse(format(x))` is within half a quantum of `x`; the same block at random positions prints the same dimension text; `floor`, `ceil` and `round` of `(k·a) / a` give `k` for random lengths `a` typed in any unit, with the six fixed cases `60cm / 20cm`, `1.2m / 40cm`, `14ft / 2ft`, `8ft / 16in`, `8.4m / 1.2m` and `2.7m / 180mm` (2.2);
  - kinds: the riser sweeps; random parameter values on every kind give a verified block or a diagnostic; every kind in a mirrored group equals the reflection of the original;
  - whole models: a model turned 30 degrees in plan has the same verdicts, the same volumes, and drawings with the same regions, loop counts and dimension texts.
- **Fuzzing** of the lexer and parser, the proof bundle reader and the `.orb` reader.
- **Golden tests**: canonical text, the proof report with its `narrowed` lines, and the SVG drawing sets in metric and imperial for the three acceptance models, compared as text; among them the three site cases of 13.2 on Model C.
- **Documentation is tested.** Every OIL example in this document and in the catalogue is extracted and run: full models through `orbit prove`, fragments through `orbit check`. Every Rust block of this document is compiled, per crate (2). The three model sources of 9.6 to 9.8 are extracted into `models/` from day 0: they must parse as soon as the Text track delivers and type-check as soon as the type checker exists, the figures this document states about them (the stair of 9.8, the roof numbers of 9.7) are unit tests of the solvers in isolation, and each is gated on `orbit prove` at its milestone. An example in this document can therefore no longer contain a collision that nobody ran.
- **Determinism.** Each acceptance model is evaluated twice in CI, in separate processes; model, scene, bundle and drawing hashes must match. A third run shuffles the model's named top-level statements, keeping the relative order of those whose order carries meaning (site blocks, walls that cross, the parts of one roof assembly), and must give the same verdicts, the same volume for every named block and the same drawings once derived marks are removed. Comparing hashes across operating systems is deferred until there is a second platform to support.
- **No panics.** `unwrap`, `expect`, `panic!` and unchecked indexing are denied by lint in `orbit-base`, `orbit-core`, `orbit-check` and `orbit-store`; a panic in a kind is still caught at the query boundary (3.5).
- **Screenshot QA.** `orbit render --qa` runs on each acceptance model at every milestone. All four views must look right; a defect visible from one angle is a defect. Screenshots judge appearance; correctness is the verifier's job. Nothing in `screenshots/` is ever deleted.
- **Budgets**, measured from the first milestone: model A evaluates and proves in under 0.5 s, model B under 3 s, model C under 15 s and 60,000 cells; moving one window re-evaluates in under 100 ms; a pull that changes one field while ten changes are pending re-evaluates in under 100 ms.

---

## 15. Workspace layout and build plan

### 15.1 Crates, modules, files

Five crates now and one later. The only boundaries that carry weight are the GPU-free core and the checker's independence.

```
Cargo.toml                         workspace
crates/
  orbit-base/     deps: serde
    src/  lib.rs  num.rs (lattice constants, V2, V3, P3i, Frame, Aabb, Plane)  ids.rs (ids, IdSource, Loc, KindRef)
          units.rs (LenLit, LengthFormat, UnitPolicy, parse, format)
          class.rs (ClassSpec, Expect, the checker's half of the class table of 8.6)
          rules.rs (RuleDef, Measure, the registry of 7.2)
          draw.rs (the drawing IR of 13.1, Hatch)  bundle.rs (the proof bundle types of 12.1 and the enums they use)
  orbit-core/     deps: orbit-base, serde, serde_json, sha2, libm, rstar, thiserror.  No GPU, no SQLite.
    src/  lib.rs  value.rs  types.rs  expr.rs  diag.rs  scene.rs  pick.rs
          doc/     record.rs  op.rs  apply.rs  undo.rs  encode.rs (canonical encoding, state hash, log hash)
          lang/    expr/ (lexer.rs  parse.rs  resolve.rs  typecheck.rs: the expression core, foundation)
                   parser.rs (statements)  printer.rs  sourcemap.rs  import.rs  patch.rs  fixes.rs  card.rs
          eval/    engine.rs  query.rs  cx.rs  index.rs  place.rs  vertical.rs  host.rs (standard hosted voids, support cuts)
                   body.rs (body membership, claims on a body)  funcs.rs  model.rs
          kernel/  cell.rs  split.rs  sliver.rs  solid.rs  path.rs  region2.rs  weld.rs  skin.rs  sep.rs  contact.rs
          kinds/   mod.rs (registry, schema types, layout types, solver traits, stub solvers)
                   base.rs (document, level, group, material, the class parameters of 2.3)
                   defined/  mod.rs (instances of a definition: foundation)  sections.rs  contract.rs  prelude.rs
                   wall/   mod.rs  members.rs  joints.rs (the joint solver)  wing.rs  parapet.rs  railing.rs
                   opening.rs (door, window, opening, skylight)  glazing.rs
                   floor.rs  plan.rs (the plan solver: level plans and rooms)
                   solids.rs (box, extrude, solid)  site.rs  structure.rs (column, beam, chimney)
                   roof/   mod.rs  part.rs  shapes.rs  pieces.rs  layout.rs (the roof solver)  assembly.rs  dormer.rs
                   stair/  mod.rs  solve.rs  flight.rs  spiral.rs  zones.rs  rail.rs
                   annotate.rs (space, boundary, dimension, views, schedule, sheet, camera, label, 2D kinds)
          prove/   mod.rs  obligations.rs  pairs.rs  narrow.rs  tiling.rs  hosting.rs  support.rs  roofs.rs  stairs.rs
          draw/    view.rs  section.rs  hlr.rs  plan.rs  dims.rs  schedule.rs  sheet.rs  svg.rs  pdf.rs
          sync/    transport.rs  replica.rs  hub.rs
          build/   mod.rs (the Rust builder)
  orbit-check/    deps: orbit-base, serde, serde_json.  Shares no code with orbit-core.
    src/  lib.rs  validate.rs  cells.rs  sweep.rs  planes.rs  clip.rs  skin.rs  tiling.rs  hosting.rs  zones.rs
          support.rs  rules.rs  stairs.rs  roofs.rs  format.rs  drawings.rs  report.rs
          kinds_gen.rs (generated from the catalogue; CI fails when stale)
  orbit-store/    deps: orbit-core, rusqlite (bundled), uuid
    src/  lib.rs  schema.rs  migrate.rs  load.rs  save.rs  log.rs  texts.rs  notices.rs  blobs.rs
  orbit-app/      the `orbit` binary. deps: the above, wgpu 24, winit 0.30, nalgebra, bytemuck, pollster, image, log, env_logger, anyhow
    src/  main.rs  cli/ (one file per command)  window.rs  reload.rs
          render/  camera.rs  pipeline.rs  passes.rs  gpu_scene.rs  headless.rs  lock.rs (one viewer per file)
    shaders/  basic.wgsl  shadow.wgsl  edge.wgsl
  orbit-convex/   later. deps: orbit-core, convex, tokio
models/           starter.oil  tudor.oil  fallingwater.oil  starter-defined.oil  and failing variants used by tests
tests/            acceptance/  golden/  vectors/ (sync and import conformance JSON)  fixtures/ (proof bundle pairs)
```

**Dependencies.** New: `sha2` (query fingerprints, state and log hashes, content hashes), `libm` (bit-identical trigonometry), and `proptest` as a dev-dependency (shrinking). Dropped: `chrono` (dates are document text; the screenshot date comes from `std::time`). `nalgebra` stays only in the app, for the existing camera. Not added: a polygon-boolean crate, an exact-arithmetic crate, a scripting engine, a file-watching crate, a PDF or font crate.

**Existing code.** About 1,700 lines of today's program belong to what becomes the app (the renderer, two shaders and `main.rs`), and less than half survives. Kept, moved to `orbit-app/render`: the orbit camera and its controller, device and surface setup, the shadow-map target, the PNG read-back. Rewritten, because they are bound to the mesh types that go away: the GPU scene and vertex layout, the uniforms (split per frame and per draw), both shaders, the wireframe (11.2), and the headless path, which today creates a device per image. Removed: killing other `orbit` processes by name. `src/spatial/aabb.rs` and `rtree.rs` inform `prove/pairs.rs` and `pick.rs`. `src/oil`, `src/solver`, `src/orb` and the occupancy and clash types are replaced.

**Size.** About 80,000 lines before tests, against 6,000 today, and tests of at least the same size (a vector per table row, fixture and tamper pairs, property tests, golden sets in two unit systems).

| Part | Lines |
|---|---|
| `orbit-base` | 3,500 |
| `orbit-core`: kernel | 6,000 |
| engine, placement, the vertical rule, standard hosting and bodies | 8,000 |
| language (of which the expression core 2,500) | 8,000 |
| documents and sync | 5,000 |
| kinds: roofs 5,500; stairs 4,500; walls, openings, glazing and railings 5,000; floors, plan, solids, site and structure 3,500; definitions 2,500; annotation and 2D kinds 2,000 | 23,000 |
| prover | 4,000 |
| drawings | 8,000 |
| `orbit-check` | 7,500 |
| `orbit-store` | 2,500 |
| `orbit-app` (about 800 kept) | 4,500 |

**About 21,000 of these lines are on the serial path**: `orbit-base`, the kernel, the engine with placement, the vertical rule and hosting, the expression core, and the kind registry with its stubs and the instance mechanics of definitions. That is the foundation, and it is the part no package can start without, which is why the plan below starts every package on a slice of the walking skeleton instead of after it. The deferral list of 1.2 and the staging of 15.4 are what keep the path to the first acceptance model at about half of the whole.

### 15.2 Stage F: foundation

**F2a. Day 0: freeze what the engine does not shape.** Four groups of interfaces depend only on sections of this document that evaluation cannot change. They are version 1 from the first day, so that six tracks can run beside the foundation:

1. `orbit-base`: the constants, `V2`, `V3`, `P3i`, `Frame`, `Aabb`, `Plane`, all id types, `IdSource`, `Loc`, `KindRef`; `LenLit`, `LengthFormat`, `UnitPolicy` and `units::{parse_length, format_length, format_area, format_elev, format_slope}`; `ClassSpec`, `Expect` and the class table; `RuleDef`, `Measure` and the rule registry; the drawing IR of 13.1 with `Hatch`. (The bundle types are in this crate but freeze later, below.)
2. `Type`, `Value`, `TextPart`, `Path2`, `ShapeExpr`, `FacePos`, `Selector`, `Expr`, `Node`, `ExprSrc`, `RefPath` (2.2, 2.4); the grammar of 9.2 and the function list of 9.3.
3. `Record`, `RecordKind` and the record encodings of 2.6, `Slot`, `Document`, `Op`, `Change` (with `prev` and `apply_rev`), `Adjustment`, `Applied`, `Document::apply` and its case table, the canonical encoding, the state digest and the log hash (10.2); `Transport`, `TransportError`, `Pulled`, `PushResult`, `Request`, `Response`, `Replica` with `from_parts`, `into_parts`, `take_dirty`, `attach` and `refused`, `ReplicaState`, `SyncOutcome`, `Notice`, `MemoryHub` (10.6).
4. `ConvexRegion`, `Cell`, `CellFace`, `FaceOrigin`, `CellTag`, `Solid`, `Region2`, `Skin`, `Body`, and the signatures and contracts of 5.3; `Scene`, `MeshBatch`, `SceneItem`, `Material`, `NamedView` (11.1); the writers `svg::write(&Sheet) -> String` and `pdf::write(&[Sheet]) -> Vec<u8>` (13.8).

| Day-0 track | Needs only | Delivers |
|---|---|---|
| Units | 2.2, 13.9 | literals, parsing, formatting, the tables of 13.9, the tie-safe integer conversions with their six cases |
| Documents | 2.6, 10.2, 10.3 | `Document::apply` with a vector for every row, undo, the canonical encoding, `MemoryHub` and the sans-IO replica |
| Text | 9.1, 9.2 | lexer, parser, printer, source map; the three model sources of 9.6 to 9.8 parse |
| Solvers in isolation | 7.3, 6.3 | the riser solver; the roof piece rule on plain polygons |
| Checker | 12 | bundle validation, planes, sweep, clipping, the bounds by role, and the hand-written fixture pairs |
| Writers | 13.1, 13.8 | SVG from hand-built IR (PDF follows I3, 15.4) |

**F1. Walking skeleton: the hard seams, built by the people who own them.** Not a box world and not a thin copy of Model A: the smallest model in which every interface between packages carries its hardest case. The foundation team builds the engine under it; **each seam case is the first deliverable of the package that owns it, written in that package's own files**, so nothing in F1 is a second implementation to be thrown away. The model, and who brings what:

| In the F1 model | Seam it exercises | Package |
|---|---|---|
| two levels; a floor with `outline: auto`, one with a written outline | level plans, the enclosing set, `Vertical` without `LevelPlan` | Floors |
| walls with a mitred corner, a T-junction and a crossing; two stacked storey walls with default tops | the joint solver; the level rule of 4.5 | Walls |
| a window in a wall, a door in a run of glazing | hosted claims in the slab and framed forms | Walls |
| a column under the upper floor and a block through it | automatic `under` and `through`, order of removal | foundation (`eval/vertical.rs`) |
| a gable roof on the walls with a joined part and a dormer | `RoofLayout`, claims on a body (`BodyOf`), the dormer's three claims, `covers: Children` | Roof |
| a straight stair with its well and railings; a box placed from a top-pinned stair's foot, from whose top that stair rises | `layout`, the stair row, `PlanLocal` against `Vertical` (the pair of 9.8) | Stair |
| one block `against` a face; one `for` | placement, `Instances` | foundation |
| one hosted `define` with a `void` and a `symbol` | the class contract, defined instances | foundation (instance mechanics); Definitions takes it over |
| the bundle and its verdicts | G5 with its bounds by role, C1, H1 slab and framed, L1, F1 to F3, E1 | Verification |
| a PNG of it | `Scene`, picking | Renderer |

End to end it must: parse, resolve and type-check; build the document through `apply`; evaluate through the staged engine, including the three solvers, claims, covers, the vertical rule and `expand`; re-evaluate incrementally after one edit, re-running only what the edit reaches, and after an `Engine::reset`; render to PNG; and pass the checker. Every feature is in its simplest form that is still correct. It has no store, no sync, no drawings and no mirror: those have their own tracks or stages and shape no kind interface.

**F2b. Freeze the kind interfaces, after F1 runs.** Until milestone I1 they change only by addition; a breaking change goes through the foundation owner and lands with the fix to every package in the same commit.

5. `BlockKind` with `vertical` and `layout`; `KindSchema` and its parts, `ClassParams`; the layout types `PlanMember`, `LevelPlan`, `Rooms`, `MemberJoints`, `RoofLayout` and the solver traits `PlanSolver`, `JointSolver`, `RoofSolver`, with what `cx.inst()` is inside each; `Cx` and its methods; `Local`, `Placed`, `Placement`, `Anchor`, `HostForm`; `Envelope`, `Part`, `Claim`, `Presentation`, `Clearance`, `Handle`, `ViewCx`; the `Catalog` (2.3, 2.5, 2.7).
6. `Engine` with `new`, `reset`, `apply`, `document`, `model`; `Model`, `InstInfo`, `ClaimInfo`, `Relation` and their methods; `Diag`, `Fix`, `SourceMap` (2.7, 2.8); the diagnostic code names.
7. The language entry points: `lang::parse(text) -> (Ast, SourceMap, Vec<Diag>)`, `lang::parse_expr`, `lang::resolve` and `lang::typecheck` (which the engine calls on stored expressions), `lang::print(&Document) -> String`, `lang::bare(name, text) -> Document` (10.1), `lang::import(&Document, base, text, ids) -> Change` with the new base (10.4), and `lang::patch(text, &Document, &SourceMap, &Op) -> Result<String, Diag>` (2.8).
8. The store: `Store::{create, open, replica, log, commit, text_base, blob}`, where `replica` returns a `ReplicaState`, `log(after, max_count)` answers `Request::LocalLog`, and `commit(&Replica, &ReplicaDelta, Option<&TextBase>, &[Blob])` persists in one transaction what one step of a `Replica` changed, with the text base row and blob rows that belong to it (10.5).
9. The builder: `Builder::{new, block, finish}` and the block builder's clause methods and `set` (9.9).
10. The bundle types of 12.1, frozen last: when every fixture pair of 12.7 passes the checker (the pairs per host form, per role bound and on oblique geometry included) and the F1 model's bundle passes with them.

**What the foundation owns.** Everything every package calls is written once, in the foundation, and not in a package that others would wait for:

- the kernel and the query engine;
- `eval/place.rs`: standard placement, `FacePos` resolution, `against`, spanning (4.2, 4.3); mirrors follow I1 (15.4), in the same file;
- `eval/vertical.rs`, `eval/host.rs`, `eval/body.rs`: the vertical rule with automatic `under` and `through`, seats and headspace; standard hosted voids in the three host forms and support cuts; body membership and claims on a body (4.4, 4.5, 3.2);
- `kinds/base.rs` and `kinds/defined/mod.rs`: `document`, `level`, `group`, `material`, and the instance mechanics of a definition (parameters, the body as children, one body per material). The sections of a definition, the class contract and the prelude are the Definitions package's (15.3);
- `lang/expr/`: the lexer, the expression parser, the resolver and the type checker, because the engine evaluates stored expressions and expression defaults. The lexer is delivered first, by the foundation, to the Text track;
- the class table and the rule registry in `orbit-base`, with the generator for the checker's kind table;
- `kinds/mod.rs` with **stub solvers** for the three solver traits (a plan solver that returns outlines given to it, a joint solver that butts everything square, a roof solver for one rectangle), so every package has something to run against from the day it starts; and an empty file with a `register(&mut Catalog)` function for every kind file in 15.1, so no package ever edits a shared file to add a kind;
- the harness that compiles the Rust blocks of this document crate by crate.

**F3. Kernel and engine complete.** Every operation of 5.3 with K1 to K6 tests and the tolerance-limit tests, welding, the three-step sliver rule and skin extraction; the query engine with incrementality, `reset`, cycle detection, blocked values, the instance index and stage enforcement; standard placement, the vertical rule, hosting and defined instances. The engine cases of 3.2 pass on the stub solvers and the F1 slices here, and are run again on the whole kinds at I1.

### 15.3 Parallel work packages

Each package owns its files outright. A package that needs a frozen interface extended asks the foundation owner. Each has a **local gate** it can pass alone, against stubs and fixtures, and an **integration gate** that needs the other packages.

| Package | Owns | Starts after | Local gate | Integration gate |
|---|---|---|---|---|
| **Roof** | `kinds/roof/*`, the roof solver | its F1 slice, then F3 (`pieces.rs` and `shapes.rs` at day 0) | the cases of 6.11 on outlines given directly, with K1 to K6 | F1 to F3 against real walls, through the checker |
| **Stair** | `kinds/stair/*` | its F1 slice, then F3 (`solve.rs` at day 0) | the solver, geometry, zone and railing cases of 7.10 against stub floors | L1, R1, S1 through the checker |
| **Walls and openings** | `kinds/wall/*` with the joint solver and `railing.rs`, `opening.rs`, `glazing.rs` | its F1 slice, then F3 | the join table, wings, hosting in each host form, glazing bays and transoms, parapets, railings and guards; tops received from a stub cover | H1 and F3 through the checker; real roofs |
| **Floors, plan, solids, site** | `kinds/floor.rs`, `plan.rs` with the plan solver, `solids.rs`, `site.rs`, `structure.rs` | its F1 slice, then F3 | the floor outline rules and rooms on member strips given directly; site yielding and headspace; beams and columns under covers | level plans with real walls; spaces on models A and C |
| **Definitions** | `kinds/defined/*` other than `mod.rs`; the `define` cases of `lang/typecheck` | F3 | the sections of 9.4, the class contract with its diagnostics, `motion`, the prelude; every example of 9.4 through `orbit check` | `models/starter-defined.oil`, Model A with its south window replaced by the `casement` of 9.4, its door by the prelude's `sliding_door` and a `pier` of 9.4 under the deck, is ACCEPTED |
| **Language** | `lang/*` other than `lang/expr/`, `build/*` | day 0 | round trip, static check, in-place patching with renames, fixes, schema card; every example in this document parses | every example evaluates; the merging import with its vectors at I4 |
| **Verification** | `prove/*`, `crates/orbit-check/*` | day 0 for the checker; its F1 slice of the prover, then F3 | the fixture pairs, the tamper suite and the oracle of 12.7 | the seeded-fault suite on the acceptance models |
| **Drawings** | `draw/*`, `kinds/annotate.rs` | day 0 for the SVG writer and units, F3 for the rest | views, poche, hidden lines, dimensions with the coverage pass, and unit tables on hand-built cell fixtures | golden SVG sheets in both unit systems; PDF, dual and D1 after I3 |
| **Storage and sync** | `crates/orbit-store/*`, `sync/*`, `doc/undo.rs` | day 0 | the properties of 10.7 on in-memory documents | the same on real `.orb` files, crashes and text imports included, at I4 |
| **Renderer and CLI** | `crates/orbit-app/*`, `scene.rs`, `pick.rs` | its F1 slice, then F3 | every command of 11.3 on the F1 model; hot reload; the viewer lock; QA screenshots | the same on the acceptance models |

### 15.4 Integration and acceptance

| Milestone | Gate |
|---|---|
| I1 Model A | `orbit prove models/starter.oil` is ACCEPTED; the engine cases of 3.2 pass on the real kinds; SVG drawing sets in metric and imperial match golden files; four QA screenshots look right |
| after I1 | `mirror` on groups (4.2), `handed` parameters and the every-kind reflection test of section 14; the Definitions gate (`starter-defined.oil`) |
| I2 Model B | the same for the Tudor, compared against `reference/tudor/`. Its roof is written with `joins`, so the gate does not wait for the automatic piece rule |
| after I2 | the automatic piece rule for non-convex roof outlines (6.3) and the two-pitch shapes (gambrel, mansard), with their cases of 6.11; the `anchor` and `clearance` sections of `define` |
| I3 Model C | the same for Fallingwater, with the three site drawings of 13.2 |
| after I3 | the PDF writer and `--units dual`, with golden files; obligation D1 on all three models, after which `orbit draw` refuses a sheet that fails it (until then every title block says the sheet is unchecked) |
| I4 Sync | the properties of 10.7 hold for two to four replicas backed by real `.orb` files over `MemoryHub`; the merging text import (10.4) and `--text` following, with stale imports in the mix. Until I4 an `.orb` is written by `orbit import --replace` and edited by the editing commands |
| after I4 | spiral stairs and the `ibc` profile, which no acceptance model uses |

Every row is in scope and none is optional: the rows marked "after" are the parts that no acceptance model's source needs, taken off the path to the model before them so that each gate is reached on the smallest correct system.

Each milestone ends with a red-team round: reviewers who did not write the code build adversarial models and run them through `orbit prove`.

**Risks, in order.** The staged engine: a kind that needs a read the stage rule forbids, or a layout query whose read set closes a cycle the author did not write (mitigation: the read-set table of 3.2 is enforced, F1 exercises the hardest kinds before the freeze, and the cases of 3.2 are tests on stubs and again on real kinds). Roofs on outlines that are not rectilinear (the piece rule is exhaustive up to 8 reflex vertices; the property test of 6.11; F1 to F3; explicit parts with `joins` as the fallback). Tolerant predicates on oblique geometry (one table in 5.2, tested at its limits; K3 and K4 on every body; the rotated-model tests for verdicts and for drawings). The size of the whole, about 80,000 lines with 21,000 on the serial path (the day-0 freeze and tracks, F1 built as package slices, the stub solvers, the staging of 15.4 and the deferral list). Cell counts on model C (a merge pass for cells whose union is convex; the 60,000-cell budget measured from I1). Hidden-line cost (R-tree, per-view cache). The import merge on heavily edited text (it degrades to delete and insert, never to silent reversion).

---

## 16. Decision log

### 16.1 The spine

Four proposals were written (CAD veteran, kernel first, language first, composition first) and each was attacked by a red team. The **kernel-first** proposal is the spine: convex cells on a snapped lattice, a staged kind trait, real voids, a short obligation list and a small crate set. It was the only numeric model the red team could not break, and it is the smallest design that can be finished. Onto it were grafted: from the veteran, the staging rule that nothing reads another block's solid, `Elev` as a type, and cut-and-prove relations; from the language proposal, the grammar's constructs, no default unit, typed definitions, fix-carrying diagnostics, the roof assembly algebra, the server as an opaque sequencer; from the composition proposal, the statement form with relation words, the face-frame convention, generic claims, walls capped by the roof's own underside, exact rational literals.

The specification then went through two review rounds, each by eight fresh reviewers, two of whom wrote the acceptance models from the text alone. Decisions 27 to 48, and the changes marked "rev 2", came from the first. The second attacked revision 2 under eight lenses (Fallingwater, roofs and stairs, parametrics, usability, proofs, drawings, sync, implementability) and produced 101 findings, nearly all of them right; decisions 49 to 72, and the changes marked "rev 3", came from it. Where a finding showed that something was too complicated to finish, it was cut or deferred (1.2) and not given more machinery.

A third round attacked revision 3 under the same eight lenses and produced 83 findings. Most were of one kind: a rule that was right in the common case and undefined, or wrong, at a seam that the acceptance models themselves cross (a stair and the plinth it lands on, a wing shallower than its host, a dormer's claims against the checker's bounds, two storey walls with default tops, an undo against a concurrent edit). Decisions 73 to 98, and the changes marked "rev 4", came from it. Again scope was cut before machinery was added: joined roofs now build one case and refuse the rest, `handle` sections left the language, and the build plan stages everything no acceptance model needs behind the model before it.

### 16.2 Decisions

| # | Decision | Alternatives considered | Why |
|---|---|---|---|
| 1 | `f64` planes, vertices on a 2^-20 m lattice, proofs with an explicit margin | exact integer planes with 256-bit predicates (veteran); `f64` with a global tolerance-based plane table and an exact-predicate crate (composition) | integer planes lose identity under rotation and their exact volumes overflow the stated width; a global table is order-dependent and makes incremental and from-scratch results differ. The lattice model survived every attack and needs no extra dependency |
| 2 | One solid form: convex cells; one primitive: plane split | none; all four agree | |
| 3 | `Region2` in-house instead of a polygon-boolean crate | `i_overlay` (three proposals) | every 2D need reduces to convex clipping and edge cancellation, which the 3D kernel already has; one concept, one set of invariants. If piece counts exceed budget, `i_overlay`'s integer engine fits the lattice and can sit behind `region2.rs` |
| 4 | Queries per parameter, output group and anchor; one enforced staging rule (nothing reads another block's envelope, shell or solid before stage 5) (rev 2) | one layout query per block (veteran, composition, kernel); a table of permitted reads per stage (rev 1) | per-block layout manufactured cycles on the simplest two-storey model; the per-stage table forbade what floors, spaces and stairs need and was not what made hosting acyclic |
| 5 | Being cut is generic (`Claim`), with bounded regions | each kind implements its voids (kernel, veteran) | any block can host; bounded regions remove the unbounded-prism defect that cut opposite walls |
| 6 | No overlap exemption at all; `through`, `cut_by`, `fuse`, `under` | an `embed` or `overlap` relation shown as assumed (all four) | an exemption needs containment proofs across host cells and reintroduces coplanar faces; pockets and fusing cover the real uses and keep "no shared volume" universal |
| 7 | A roof is the highest shell at every plan point, overhang included: `[max u, max t]` over extended footprints (rev 2) | inner-footprint attics plus strips built from the outline with corner rules (rev 1); per-part overhangs trimmed pairwise (all four proposals) | rev 1 had two undersides (the assembly's and the wall cap's) that disagreed over walls at junctions, burying shell in wall, and its corner rules held only for equal pitch, plate and overhang. One formula has one underside and no corner cases |
| 8 | Several-plane roofs on any simple outline by the piece rule: at each reflex vertex choose one of its two edge lines or neither, clip, keep the maximal convex pieces. On rectilinear outlines this is the maximal rectangles of rev 2. Flat and shed roofs take any outline as it is. No straight skeleton (rev 3) | maximal rectangles with refusal of everything else (rev 2); a straight skeleton; an automatic cover by cutting at reflex edges in order (composition) | the refusal's suggested remedy built a stepped roof, not the hip the author wanted; the piece rule is exhaustive, order-free, checked numerically against the rectangles on eight outline families, and bounded (8 reflex vertices) |
| 9 | Gable on L, T, U plans as a main part with wings | eaves on every edge parallel to the ridge | the latter gives cross-wise gables nobody wants and verifies clean |
| 10 | Stair: candidate search, well derived from headroom zones, fit-to-space, top pinning | fewest risers then clamp (fails rise sweeps); well from tread footprints or a separate formula (one riser short on model A in the veteran's) | one definition of the pitch line serves geometry, well and proof |
| 11 | Statement form `kind name clauses { fields }` with `let`, `param`, `define`, `for`, `if`, `require`, `defaults` | styles and `repeat` (veteran); an embedded scripting language | one shape for a model to learn; declarative source diffs structurally and evaluates deterministically; a general-purpose script does neither |
| 12 | Bare names are lexical; own parameters need `self.`. A `for` or `if` body is a scope for its variable and its `let`s and is transparent to block names; iterations are numbered from 0 (rev 3) | own parameters first (composition); loop variables as names of the enclosing body (rev 2) | otherwise a roof named `top` shadows every `top:` parameter; and two loops that both say `i`, which every model writes, collided |
| 13 | Stored references are ids for every kind of target, kinds, loop variables and the parameters of defined kinds included; a name with no target yet is resolved again at every evaluation; names are presentation; the printer verifies what it prints (rev 3) | names (kernel, language); ids for blocks only (rev 1); ids with three by-name holes and a `missing` marker that never healed (rev 2) | renames and concurrent edits cannot retarget or break references, and a reference written before its target arrives must not stay broken for good |
| 14 | Floors fit inside walls that pass them; a slab on grade runs under the walls on it; a partition with no stated top is covered by the floor above it (rev 3) | walls sit on floors, wall tops derived from floor thickness | no coupling between wall height and floor thickness; one wall may span storeys; no false cycle |
| 15 | Text import is a three-way merge against the text last exchanged with that file, and it emits the ops a direct edit would have: renames, moves and reorders included (rev 3) | two-way diff (all four proposals); a base identified by sequence number (rev 1); a lineage key per export, with renames and moves read as delete and insert (rev 2) | a stale file must not revert or delete what it never saw; and text is the main way of authoring, so renaming or reordering in text must not destroy identity or silently do nothing |
| 16 | Rebase recomputes `confirmed + pending` | undo pending by inverses, then re-apply (composition) | the inverse of an insert leaves a tombstone and the insert is lost |
| 17 | The server is an opaque sequencer | server-side materialised records with a TypeScript `apply` (three proposals) | one implementation of merge semantics; no per-op index reads against Convex limits |
| 18 | Random 128-bit ids | `(replica, counter)` (kernel) | a copied file must not collide with its original |
| 19 | The `.orb` holds source and history only; derived data is recomputed (rev 2) | cache tables inside the `.orb` (three proposals); a sidecar cache file (rev 1) | the sync boundary stays a table prefix and the file stays small; the cache was machinery without a measured need and is deferred |
| 20 | The checker enumerates pairs and derives the expected obligations itself, from the instance facts and the class table (rev 3) | trust the prover's list; expectations per kind only (rev 2) | otherwise a missing obligation is invisible; and what a door owes depends on its style and its tags, not on its kind alone |
| 21 | Support per connected component, with a defined root | per block (all four) | floating treads and severed strips passed per-block support |
| 22 | Dimension segments are rounded independently with a `T_ON` allowance, then closed top down, tier to tier, moving wall segments before openings (rev 3) | rounded as stations (rev 1); closed to the overall only, by rounding error alone (rev 2) | unrepaired chains contradict their overall; rev 2 let two tiers of one chain disagree, could print a door 1 mm wider than its schedule, and printed one board two ways because the lattice holds no decimal millimetre |
| 23 | Back-face culling stays off in the opaque pass | on (language, composition) | the project guide requires it; closed skins make it harmless and section views need it |
| 24 | Five crates | ten and twelve (veteran, language) | at this size crate boundaries cost more than they protect, apart from the checker's |
| 25 | A walking skeleton made of the hard seams (a joined roof part and a dormer, a door in glazing, a block under and through a slab, `against`, a stair and the block it lands on), with no store, sync or drawings, **built as the first slice of each package in its own files**; the interfaces the engine does not shape are frozen on day 0, the kind interfaces after the skeleton runs (rev 4) | freeze ten interfaces in week one (rev 1); a thin Model A that also had to save, sync and draw (rev 2); a skeleton built by the foundation alone before any package started (rev 3) | the thin model exercised none of the seams the second review broke; and the rev 3 skeleton needed the kinds of five packages that by its own table had not started, so it was either a throwaway second implementation or a serial build of most of the system |
| 26 | The name OIL is kept | a new name | continuity; the file extension and the project's vocabulary already use it |
| 27 | One frame rule: `on` a block means that block's frame; a level gives an elevation only; tuples are offsets read in the context frame; an anchor plus an offset moves along the anchor owner's axes, and `B.at(x, y)` is a point in B's frame; `world(…)` is explicit (rev 3) | "the level frame raised to the block's top" (rev 1); frame-free tuples with no way to name another block's frame (rev 2) | coordinates must follow what they are measured from; a tray placed from another tray needed either world numbers or arithmetic |
| 28 | One own-frame convention for every kind: +x across, +y forward, +z up; `width` is always across and `depth` always front to back; `facing` turns +y; under `against` the back is on the face (rev 3) | per-kind conventions left implicit (rev 1); +x forward, +y left (rev 2) | under rev 2 a size read (projection, along the wall, up), the opposite of its own letters and of a hosted definition, so a counter against a wall came out as a peninsula and nothing failed |
| 29 | `against` a face, and `from … to` with faces, as placement relations resolved by the engine from nominal extents | world coordinates and thickness arithmetic | "a chimney against the east wall" and "a partition from this wall to that one" are how buildings are described; an end given as a face is cut by the face's own plane, so the joint is exact |
| 30 | A value namespace per kind with one exception: an output may share a parameter's name when it is that parameter's resolved value; anchors and children never share a name with a value | a blanket ban the catalogue itself broke (rev 1) | `a.b` has one meaning; `roof.ridge` is an elevation and `ridge_dir` the parameter |
| 31 | Standard values (`base`, `top`, `height`, `bounds`) and anchors (faces by label and their `.inside`, `front`/`back`/`left`/`right`, corners, `top_face`) on every physical kind | per-kind lists with gaps for generic and site kinds | a rock ledge and a `box` must be as attachable as a wall |
| 32 | A kind has a class, and a class is a row of one table: contract parameters, required roles, hosting margins and fill, mark, schedule, plan convention, expected obligations. `define … as door` gets the whole row. The checker reads its half (`ClassSpec`, in `orbit-base`); the parameters are the core's (`ClassParams`) (rev 4) | defined kinds as classless objects (rev 1); a class as a bare name whose meaning was spread over five packages (rev 2); one struct in the base crate that named the core's value types (rev 3) | a user's casement must be a window to the schedule, the plan and the checker, and the checker must not keep a second table by hand; and the rev 3 crate split did not compile |
| 33 | Symbols are a query keyed by view (kind, scale, detail, cut state, cut height); schedule rows and symbol text are typed values formatted when a drawing is made | one presentation per instance, with strings (rev 1) | one model must yield metric, imperial and dual sheets at any scale |
| 34 | Set-valued discovery through `Cx::instances`, answered from a static record index and `KindSchema.generates` | no way to ask "all walls" (rev 1) | floors, spaces, stairs and automatic targets need it, and it must not run unrelated `expand`s |
| 35 | An `Engine` handle that applies changes; `Model::evaluate` is its one-shot wrapper; proofs and drawings are batch functions of a model | a single `evaluate(doc)` (rev 1) | incrementality was specified but not reachable from the interface |
| 36 | Sibling order is a sequence and positions are "after this sibling" | fractional order keys with tie repair (rev 1) | no key algorithm to specify, no ties, and the fold is total by inspection |
| 37 | Undo guards are part of the op and restore the writer as well as the value: `Guarded { expect, op, stamp }`, evaluated inside `apply`; inverses are recaptured at confirmation (rev 3). What a slot's history says to other authors is kept apart from the writer (decision 90) | guards evaluated by the undoing replica against values (rev 1); a guard that stamped the undo itself as writer (rev 2) | an undo must have the same effect on every replica wherever it is sequenced; and under rev 2 the second undo in a row failed its own guard, with one user and no concurrency |
| 38 | Mirroring is a reflected (left-handed) frame; kinds build only through their frame; anchors stay right-handed; a mirrored guest reads face positions from the reflected end when it and its host share the mirror | a `mirror` flag with no semantics (rev 1); a proper frame plus per-kind cooperation; cutting group mirror | the kernel is plane-based, and a reflection maps half-spaces to half-spaces, so no kind implements mirroring; G4 proves the result faces outward |
| 39 | `under` trims kinds with a constant cross-section and resolves `top` for the rest; partial cover keeps the block's own top beyond the cover; every physical kind offers a cover | trimming everything by a roof-only cover (rev 1) | a glazing head rail must not be sawn off; a stone wall may run out from under a slab; hand-built roofs must cap walls |
| 40 | The vertical rule. Kinds whose top is `auto` (walls, columns, glazing, vertical extrusions, definitions that say so) stop, per segment, at the lowest of: the underside of the lowest floor or roof over their **whole** centre line or footprint, and, for a member that encloses, the next storey level. Everything else keeps its own height. A stated top above a cover passes through it; one inside its thickness stops under it. Partial cover is never resolved silently. All of it is reported (rev 4) | automatic `through` only (rev 1); automatic `under` for every kind, under written-outline slabs only (rev 2); the lowest cover whose plan merely overlaps the footprint (rev 3) | rev 2 stretched parapets up to the next tray; under rev 3 the lower of two stacked storey walls rose through the floor to the roof and collided with the upper, a balcony that clipped a wall's end lowered the whole wall, and a glazing run half under a slab got one head for its whole length |
| 41 | Site blocks yield to buildings, including the room volume over a seated floor, and to earlier site blocks; water yields to everything | terrain yields to solids only (rev 1) | a floor set into a hillside was left with rock in the room |
| 42 | `glazing`, `parapet` and `railing` are plan members beside walls. Glazing is a class of its own: it always butts, encloses floors and rooms, carries a roof, hosts guests by whole bays with a transom over a shorter one, and has a schedule; a guest that reaches below its host opens the host's support (rev 3) | glazing as an isolated kind (rev 1); glazing as a wall with no schedule, unable to carry a roof (rev 2) | ribbon windows, window walls with doors and parapets on slab edges are most of a modern house |
| 43 | Rooms are closed by enclosing and bounding members, obstacles and `boundary` lines, or stated by `outline:`; a room's outline is a stage 2 value other blocks may be placed by (rev 3) | walls only (rev 1); spaces evaluated only at stage 5 (rev 2) | an open plan closed by glass and parapets had no rooms, and everything placed inside a room was thickness arithmetic |
| 44 | Stair `width` is the overall width; a fixed side margin holds structure and rails; zones span the clear width; the well is the zone's plan widened to the overall width and run to the arrival edge (rev 3) | one width used three ways (rev 1) | the stair's own stringers and rods stood in its own headroom, or the well was too narrow for them |
| 45 | Rule limits are exact lengths in their source units, compared in the design's favour; defaults follow the module and the profile | millimetre transcriptions (rev 1) | Model A's own stair failed its own profile by 14 mm |
| 46 | Spiral: fewest risers; the tread angle is bounded below by the going measured as facet chords and above by whole-tread headroom, `α <= 2π/(c + 1)`, then snapped so the column has a whole number of facets (rev 3) | a continuous headroom bound (rev 1); the comfort key applied to a spiral, an arc-length going, facets left to chance (rev 2) | the worked example contradicted the key, and the solver must accept exactly what the proof accepts |
| 47 | H1 is stated about the host before the void was cut, and has a form per kind of host: a slab (both faces covered and ringed by built skin), a slope (both surfaces, and clear of the wall head) and a frame (the bay emptied, its members intact) (rev 3) | tests against the face after cutting (rev 1); the slab form for every host, bounded by the nominal face (rev 2) | a door in glazing has no solid face to cover, a roof's underside is not congruent with its top, and a gable window lies above its wall's nominal height: all three are in the acceptance models |
| 48 | Comments are `//`; `use` libraries, asset upload, snapshots, the cache, DXF and the items of 1.2 are deferred, but the asset seam is reserved (rev 3) | `#` comments (which collide with colours); specifying upload, snapshot verification and tombstone collection now; no assets at all (rev 2) | each deferred item was machinery ahead of need; the seam costs a value type, a table and three methods now and a schema change later |
| 49 | One tolerance budget (`T_ON` 3, `T_VTX` 16, `T_IN` 32, `TOL` 64, `T_SEP` 256 lattice steps) and tolerant in-plane predicates; every cover proves "uncovered area at most perimeter × `T_IN`"; closure of the skin is combinatorial. The chain closes with the on-plane classification in it: 3 + √3·6 = 13.4 ≤ 16, and skin vertices are tested against their plane at `T_IN` (rev 4) | exact integer collinearity tests on lattice points (rev 2); `T_ON` 4 with a cut error counted as 2 (rev 3) | points snapped to a lattice on an oblique line are never collinear, so closed skins, covers and contacts had no defined meaning on any rotated wall or sloping roof; and with `T_ON` at 4 a vertex kept on a cut plane and then welded could stand 17.9 steps off it, so G1 could refute sound kernel output |
| 50 | A sliver is first split by the side planes of its neighbours; a piece is absorbed only by a neighbour with the same parent shell cell whose face contains the piece's and whose other planes do not cut it; any other piece is dropped, recorded and bounded; two cuts under a millimetre apart are a warning with an aligning fix (rev 4) | drop every piece thinner than `MIN_FEATURE` (rev 2); absorb into any kept cell that shares a broad face (rev 3) | cell boundaries are an artefact of cut order, so dropping everything deleted real wall; but absorbing across a shell boundary (an L-shaped slab is two shell cells) put a final cell outside its parent and the checker refuted the tiling of a sound model |
| 51 | A body is the concatenation of its members' cells, never their union; G2 proves the members disjoint; an intended overlap is a `Fuse` claim, bounded and reported | uniting fused members in favour of the earlier (rev 2) | wrapping a house in one `define` switched off collision checking between everything in it that shared a material |
| 52 | Shell cells are kept and bundled; G5 is an exact tiling of each shell cell by its final, removed and dropped children, plus a bound on every void by its role, built by the checker from other rows (decision 83), and a fill test at the perimeter of a guest's void (decision 84); claim regions are not trusted | self-reported envelope and dropped volumes, trusted regions (rev 2) | a well twice too long, a rough opening a metre too wide and a cell lost in the kernel all verified clean |
| 53 | The facts that involve several blocks are typed layout queries (`PlanMember`, `LevelPlan`, `Rooms`, `MemberJoints`, `RoofLayout`) with a stated read set each, computed by solvers registered in the catalogue as trait objects | one generic `scope<S>` over a global wall network (rev 2) | the global query read what it fed, so a parapet on a flat roof was a cycle blamed on the author; the types were names without fields; and no package could run against a stub |
| 54 | A block belongs to every storey it meets, and storeys only label. A plan is geometric: it cuts every cell at its height, sees everything below, and dashes what is flagged above | one storey per block, deciding which plan cuts it (rev 2) | upper-floor plans lost every wall that started on the floor below, and slabs belonged to the storey under them |
| 55 | A hosted block's vertical datum is the base line of its host face; a door's default sill is the floor, through whatever its host stands on; margins are a table per class; a void is bounded by the built host, not the nominal face | "measured from the block's own base", undefined for a hosted block (rev 2) | models A, B and C each needed a different reading of the same sentence |
| 56 | A defined door says how it moves (`motion { … }` or `motion: none`); the built-in door's symbol, clearance and clear-width rule follow its `style`; a 2D-only definition is `as symbol`. The section is not called `swing`, which is the door's contract parameter for the side it opens to (rev 4) | every door owes a hinged swing (rev 2); a section named `swing` beside a parameter named `swing` (rev 3) | a garage door reserved a 9 ft sector and every defined door failed for want of an obligation it could not state |
| 57 | Per-instance facts (rule profile, style, shape, tags, opt-outs) are in the bundle as trusted evaluator output, and the checker builds the list of narrowings itself wherever it can | one rule profile per document; prover-written opt-out rows (rev 2) | a waiver is exactly what must not be self-reported |
| 58 | The stair row and the roof row state layout only; every rule measurement is a formula the checker evaluates on cells it selects itself, per flight, over walking surfaces; every clearance zone has a validity rule per kind | the prover lists the cells each rule is measured on (rev 2) | a literal reading measured two risers across every landing, and a zone resting on one tread could be tilted out of the way |
| 59 | A joined roof part gets a run-out strip at its open edges; the layout is checked for cliffs (`E-ROOF-CLIFF`), and F2 proves on the cells that no vertical roof face joins the top surface to the underside over the footprint. What `joins` builds is narrowed in decision 81 | the bare extension rule (rev 2); generating cheek walls for a higher wing | Model B's own cross gable had a 29 mm cliff at each reflex corner, and a higher wing left a hole into the attic that verified clean. Cheek walls are a dormer's construction; building them inside `joins` is a second roof system |
| 60 | A roof assembly is one body; a void in any member's face is cut from every cell of it; a roof stands on walls and glazing alike; F3 sums contacts | one body per member (unstated in rev 2); walls only | near a valley the cells under one member's plane belong to another, so a skylight there was half cut; and a gable-end wall touches its roof on two or four faces, none of them half its top |
| 61 | Flight railings are children of the stair, of a kind of their own, built from the stair's layout, at stated positions in the side margin; the well guard is an ordinary railing; guarding a floor's edge is the floor's rule | generated `railing` blocks along a plan path (rev 2); a well guard that doubles as the handrail | a plan path cannot follow a pitch line; and a guard 1 m above the floor is 0.8 to 1.9 m above the pitch line of the flight beside it, so it cannot be that flight's handrail |
| 62 | `Engine::reset(doc)` diffs inputs by fingerprint and keeps the memo; the replica is a state machine with no I/O (`next_request`, `handle`) | `Engine::load` unspecified; a blocking `sync_step` (rev 2) | a rebase, an undo and a bare reload each produce a document no single change leads to, and re-evaluating Model C from scratch on every pull is 15 s against a 100 ms budget; an async or browser client cannot block |
| 63 | `Document::apply` uses nothing but the state and the op: names are lexical, scope is structural (`group` is a record kind), liveness is own flag and ancestors'. Every pushed change carries a hash of the log it was made on; what a mismatch does is decision 91 | reserved words and scope taken from the grammar and catalogue (rev 2); no detection | "convergence by construction" needs one fold for ever; two program versions could fold one log two ways and nothing would notice |
| 64 | Text follows the document: after a change that did not come from a file, an attached unmodified file is re-printed, and a modified one is warned about. In bare mode the file is the document: reloads rebuild and `reset`, and edit commands patch the text in place | nothing wrote back (rev 2); bare edits re-printed the whole file | after one `orbit rename` or one undo the file the author was reading no longer described the model; and a re-print deleted comments and field order from hand-written source |
| 65 | Notices are computed from the confirmed log, so they do not depend on server order (made true in rev 4 by decision 90), and are stored until acknowledged; a delete and an edit that did not see each other are reported to both authors in either order | notices from an op's own adjustments only (rev 2) | whether a lost edit was reported depended on which of two concurrent changes the server happened to sequence first |
| 66 | Undo before confirmation is local (an unsent change is simply dropped) or held until its target is confirmed; pull pages are bounded by count as well as bytes | undo from the optimistic inverse; pages bounded by bytes (rev 2) | an offline undo restored a value older than a collaborator's edit; and 8,192 small changes in a row exceeded a Convex array limit and stalled every new replica for good |
| 67 | A catalogue upgrade never rewrites records: old parameter names bind at evaluation. Only catalogue 1 and op format 1 are built | a guarded rewrite of renamed parameters; format negotiation (rev 2) | the guard could not be expressed, old and new names could coexist with no rule, and none of it is needed until a version 2 exists |
| 68 | D1 checks the drawing itself: dimensions and marks are primitives that carry what they measure and what they print, the checker has its own formatter, and each body's cut is compared per material, piece by piece, with the checker's own section (decision 93), with a completeness clause. The writers are the trusted base | facts written beside the drawing by the drawing code (rev 2) | the facts proved the bookkeeping, not the sheet; the poche fact could not be computed from the bundle at all, so no plan with a door could have been issued |
| 69 | Poche comes from the welded skin cut by the plane (`Skin::cut`), with same-material joints suppressed as intervals; in a cut view skins are clipped to the far side and the poche occludes; the heavier pen wins; work below the ground line is dashed | cell sections merged by exact edge cancellation; no clipping rule (rev 2) | section vertices of neighbouring cells are not collinear after snapping, so Model A's own roof showed a hairline joint; and a section showed what stood in front of it |
| 70 | Dimensions end on features the checker can find: cell vertices and faces, levels, lot lines, room outlines, or a stated nominal point (attested). Author dimensions have an axis, a chain form and a side. The default set adds an interior chain, slab edges and free-standing structure, sill and head columns, stair, glazing and skylight schedules and a bar scale; what it still lacks is printed in the title block | cell features only; `dimension from A to B` with no direction; exterior wall chains only (rev 2) | a legal dimension to a level or a lot line withheld the sheet, and a house of trays and piers was barely dimensioned |
| 71 | A view that does not fit is an error, never an omission; re-issuing in the other unit system runs the layout again and steps the sheet size; default scales and sizes are stated; symbol detail is by ranges that keep paired scales together | a warning and a missing view; fixed size pairs (rev 2) | paired scales and paired sheets do not grow together, so a set could be issued with a plan silently gone |
| 72 | Bare-mode ids are a function of the text: named records by name, unnamed leaves by content, unnamed containers by ordinal | ordinals in one section and content keys in another (rev 2) | a cold run and a watch session of one file must agree on every id, and inserting a window must not re-identify the windows below it |
| 73 | A written shape is read in the frame of the block it shapes (`outline`, `holes`, `profile`, `shape`); where the block is put (`at`, `from`, `to`, `along`) is read in the context frame; a path kind has no heading and its origin is its first point. `datum: B` reads plan tuples in another block's frame without standing on it | `Path2.world`, with the frame of a written outline stated two ways in four places (rev 3) | three of the four statements put every tray of Model C in the wrong place, and the fourth made a moved floor leave its outline behind |
| 74 | `rotated A` turns a block by an angle, counter-clockwise; `facing` takes one of eight compass words or `toward(p)`, and an angle there is an error with the fix | `facing 30deg` (rev 3) | `facing` turns +y, angles are measured from +x: `facing 30deg` turned the block 60 degrees clockwise, and nothing failed |
| 75 | On an open path a compass word names whichever side faces that way, `.inside` and the labels keep their meaning, and `from(P, d)` is a signed distance along the face from the projection of `P` to the guest's centre | compass words for the right-of-travel face only; positions from the start of a face (rev 3) | `drive_wall.west` did not exist in the spec's own Model C, and bolsters placed by `start(…)` stood in the stair they were meant to flank |
| 76 | Stage 2 is two halves: `PlanLocal` (where a block is in plan) never reads an elevation, and `Vertical` (its base and top) never reads its own plan position; `BlockKind::vertical` has a standard default | one `Local` that fused plan and height; no producer for a block's nominal vertical extent (rev 3) | Model C's stair rises from the top of a plinth that is placed from the stair's foot: one query for both halves made that a cycle, and a defined instance's `PlanExtent` read its own height |
| 77 | One opt-out, `automatic: all \| under \| through \| none`; `through` and `under` are lists of declared targets only; an automatic passage that finds the hole already there removes nothing, creates no relation and is reported (`N-AUTO-CLEAR`) | `through: none` as a field beside targets in the clause (rev 3) | clause and field are one thing, so the opt-out erased the targets; and a column standing in a stair well was refuted for not touching the slab it passed |
| 78 | A kind may publish one typed layout per instance (`layout`, `Cx::layout_of`); `param_of` reads another block's raw parameter and `value_of` its value; body membership is a query (`BodyOf`), and a claim on a member of a roof assembly is cut from the whole body and recorded once | values only, through `output_of`; claims and solids per instance (rev 3) | the stair's proof row, its rails and its well had no way to share the flight layout; `LevelPlan` could not read a floor's written outline without reading the resolved one; and a skylight near a valley was half cut or failed H1 twice |
| 79 | `extrude { plan: none \| divider \| encloses }`: a mass says whether it closes rooms only or floors and roofs as well; a roof-outline edge on a mass is `abut` and owes no bearing | obstacles close rooms and nothing else; a default taken from `Rooms` (considered and rejected: it adds a read from the level plan to every extrusion) | a stone core closed the living room but not the floor or the roof around it, and the fallback roof owed no envelope proof |
| 80 | What is over a wall decides its top once, in 4.5; `Top(auto)` of an enclosing member never reads the level plan, and the level plan uses the level rule for such members | level plans and tops reading each other through `Footprint` (rev 3) | a room outline used to place a column closed a cycle the author did not write |
| 81 | `joins` builds one case: the part leaves its host across an eave whose plate equals its own, extended by the larger of the distances at which its top ridge meets the host's top and its underside ridge the host's underside. Any other plate is `E-ROOF-JOIN-PLATE`; a lower roof abuts the wall instead, and an open member path is closed along the face it ends on | extension to the top-ridge meeting only; lower plates accepted (rev 3); a ring that subtracts only where shells overlap in height (considered: more machinery for the case a dormer or an abutting roof already builds) | a wing shallower or thinner than its host left a step at each reflex corner and a notch in the soffit, and the spec's own lower-plate test contradicted its own cliff check |
| 82 | A dormer is a roof row of its own with three wall children whose fields are fixed by the kind (`root` below the sill datum, `automatic: none`); it claims its attic (`Room`), and its host claims back what lies under the host's surface (`Yield`) from the dormer's roof and walls; its cover serves its children only (`covers: Children`) | walls described as "ordinary", seated by a `Seat` claim of the dormer on itself (rev 3) | the walls' base and built bottom differ, the vertical rule would have trimmed the cheeks away under the host, and the checker's `Seat` bound refuted every dormer wall of Model B |
| 83 | Every generated claim is (claimant, target, role, region) and every role has a bound the checker builds itself: `CutBy`, `Yield` and `Headspace` are roles of their own, the gross kinds are bounded per part, and the spiral well has its own clause | six bounds for nine uses; two claims with no role (rev 3) | Model B's dormer and Model C's terrace door were refuted by a checker written from the text, and rock over a seated floor had no bound that fitted |
| 84 | A guest fills its void at the perimeter (a strip inside each edge that has a margin); H1 covers the void only where the host's shell had material, and limits the guest only between the host's two faces; margins and fill come from the class table, never from the claim | an area cover; clause 2 on the whole polygon; clause 4 on every guest cell (rev 3) | the catalogue's own cased door, every open bay under a raked cap and every sill, casing or hood were refuted |
| 85 | The checker finds the floor under a stair in a height window; a landing zone must span the clear width of both flights and share an edge with each; `rules: none` keeps the `irc` headroom; a stair with railings owes at least one rail cell per flight; the door's clear width is measured between frame faces | the highest upward skin over a probe; landing zones of any width; a `stop` role the door did not have (rev 3) | the finder took the roof for the floor, a 1 mm strip was a valid landing zone, and Model C's stair had no headroom number at all |
| 86 | A class's contract parameters (`at`, `width`, `height` or `head`, `sill`; `hinge` and `swing` for a door) are distinct from the parameters of the built-in kind (`style`, `frame_width`, `leaf_thickness`); a `param` in a definition named like a contract parameter is that parameter (`E-NAME-CLASS` when its type disagrees); every hosted kind has `rough_width` and `rough_height`; sliding and double doors and a casement ship as a prelude of definitions | one list of "standard parameters" per class (rev 3) | the reference casement broke its own contract (a `param frame` took the name of the required role), and a definition could not follow the built-ins' naming |
| 87 | Text is a sequence of typed parts in the value model (`Value::Text`) and is formatted only when a drawing is made; `floor`, `ceil`, `round` and ordered comparisons of dimensioned values are computed on the lattice, so they are exact at whole multiples | `Value::Text(Sym)`; `f64` quotients (rev 3) | a schedule cell written `"casement " + text(width)` printed a metric number on the imperial sheet, and `floor(60cm / 20cm)` was 2 |
| 88 | Three resolution cases are fixed and stored: `k` indices address the `k` innermost loops (`E-REF-INDEX`), `host` is the nearest hosted block outward (`E-NAME-HOST`), and a word where a label is expected is a label; a block or parameter that takes the name of a built-in constant, selector or material is `W-SHADOW-BUILTIN`; `module` never reads `units` (`W-MODULE-UNPINNED`) | left to the resolver (rev 3) | the choice is stored as an id, so two implementations would have stored two documents; and editing display units moved every defaulted wall |
| 89 | `apply` is completed: the name check runs in every scope of a subtree that becomes live; a forced rename is a write with an inverse; a `Delete` of a deleted record still takes the flag's writer; a suffix that would pass 64 characters shortens its base; a bad field key inside an `Insert` drops that field; a record id has one spelling | four undefined or wrong rows in a table "fixed for ever" (rev 3) | restoring a group could leave two live blocks of one name, two concurrent deletes let an undo resurrect the record, and one id could be two field slots |
| 90 | A slot records its writer (what guards compare and undo restores) and who last touched it (what notices read; never restored). "Seen" is by sequence number or the author's `prev` chain, "own" is by change id, and a text import is stamped with the sequence number its text was exported at | notices from slot writers; "mine" and "seen" from replica ids; imports stamped with the current head (rev 3) | an undo rewrote history, so whether a lost edit was reported depended on server order after all; two copies of one file merged with no notices; and an agent's stale file overwrote a collaborator's edit silently |
| 91 | The log hash folds in a digest of the whole state; a change made on a log the folder does not have is a no-op for everyone who holds the true one, and the replica that disagrees decides about itself by `apply_rev`; any deliberate change to `apply` is a new op format | a hash of changes and adjustments; `Diverged` freezing whoever noticed (rev 3) | a fold that differed without an adjustment was invisible, and one faulty build could stop every correct replica for good with no way out |
| 92 | The store writes a change, its text base and its blobs in one transaction, and marks a change sent before it leaves; a `Replica` is rebuilt from a `ReplicaState`. On Convex a pull is one paginated read bounded in rows and bytes by the database, a recorded blob is checked against the `_storage` table, and each pulled change carries the server's author and time | separate calls; `Replica::new` only; a range read "within the caps"; `blobs:record` on trust (rev 3) | a kill between two calls duplicated every imported block, the frozen interface could not reopen a file, 2,000 medium changes read 500 MiB in one transaction, and one truncated upload poisoned its hash for good |
| 93 | Openings are dimensioned to the jambs of their voids and scheduled with their rough size; a coverage pass adds interior chains until every wall and opening is located on each axis and reports the rest (`W-DIM-UNLOCATED`); a mark names a type; `sill` and `head` are heights above the storey's floor; D1 measures between face planes and compares each section piece with the poche | leaf widths against void jambs; one interior chain per axis; a mark per instance; absolute sill elevations; totals and bounds per body (rev 3) | a door's plan dimension and schedule width were different numbers, a partition the one chain missed was located nowhere, twelve identical windows had twelve marks, and a door gap drawn a metre off passed D1 |
| 94 | The site is cut and poched by a section's own plane; an elevation draws it beyond a profile plane as background and never in front; every view has an extent, taken from the building and not from the site; a scale is any ratio | one rule for both, in two contradictory statements; no extent; four scale pairs (rev 3) | Model C's default sheets showed the main floor four metres above a ground line with the core standing on nothing, and drew a 15 m house at the scale of its 30 m stream bed |
| 95 | In a bare file a rename patches the declaration and every token that resolves to it, and is refused when the new name would be captured | one name token (rev 3) | `orbit rename` broke every reference to the block it renamed |
| 96 | The size is about 80,000 lines with 21,000 on the serial path; a tenth package owns definitions; everything no acceptance model needs is staged behind the model before it (mirror after I1, the automatic piece rule and two-pitch roofs after I2, PDF, dual units and D1 after I3, the merging import at I4, spirals and `ibc` after I4) | 55,000 lines; nine packages; D1 and spirals after I2 only (rev 3); deferring mirror, PDF and D1 outright (considered: the brief requires them) | the estimate left 6,500 lines for some twenty-five kinds, and `define`, the counterpart of GDL the owner asked for, sat wholly on the serial path with no gate of its own |
| 97 | Wireframe is the edge pass over the outlines of the skin pieces, with no fill; the viewer is single-instance by a lock file beside the model; the unlit flag is a uniform; screenshot names keep `NNN_YYYY-MM-DD_view.png`, dated in UTC | polygon-mode lines; "a new view replaces a running one"; alpha below 0.99 as the unlit flag (rev 3) | polygon mode needs a device feature and draws every fan diagonal; killing by process name would kill `orbit prove` and parallel tests; and the archive's names would have changed format mid-series |
| 98 | Hung rods stand in the plane of the well's side face; a spiral is placed by its column axis and has its own margin row, approach zones and well clause; a stair's `foot` is an anchor and nothing else; a stair fitted in a room reserves its approach at the foot | rods 4 mm clear of the slab edge they bear on; `foot` as output and anchor; fit that ignored approach zones (rev 3) | every tread under Model C's hatch was unsupported, and the catalogue's own namespace check rejected the stair kind |

### 16.3 Rejected ideas

A straight-skeleton roof solver. An embedded scripting language for geometry. Half-edge B-rep with mesh booleans. A CRDT for sync (a server order already exists). An exact rational kernel. A global plane interner. An overlap exemption. Authored wall joins. Geometry stored in the `.orb`. Matching unnamed blocks by ordinal. A watcher dependency for hot reload. Fractional order keys. Undo guarded by comparing values. Text bases identified by sequence number. Roof overhangs built from the outline with per-corner rules. Mirroring that every kind must implement. A moving plan cut that rises to catch high windows. See-through glass in elevations by default.

From the second round: exact collinearity tests on snapped points. Uniting the members of a fuse group. One global wall-network query. One storey per block. Cheek walls generated by `joins`. A well guard that serves as a handrail. Automatic `under` for every kind. The same block name in two arms of an `if` (a reference holds one id; write one block with conditional fields). Rewriting records when the catalogue is upgraded. Drawing facts beside the drawing. Re-printing an author's file to apply an edit. Leaving a view off a sheet it does not fit. A transformation stack, in any form.

From the third round: one stage 2 query for plan and height together. An angle on `facing`. A field that switches off automatic targets and erases the declared ones. An automatic top taken from any cover that overlaps the footprint. Joined roof parts with unequal plates. An area test for "fills its void". Absorbing a sliver across a shell boundary. Notices read from slot writers. Seen and own decided by replica id. A divergence check that stops whoever noticed. A kind-valued parameter and author-written handles (both deferred, 1.2). Killing a running viewer by process name.

### 16.4 Comparison with GDL

Graphisoft's GDL, the language of Archicad's library parts, was studied as the reference for parametric objects, at the owner's request. A GDL part is a parameter table and a set of scripts (master, 2D, 3D, parameter, user interface, properties, forward and backward migration) whose geometry commands run against a transformation stack. The GDL reference guide was consulted for the parameter script and for hotspots. The table below is what OIL takes from it, what it changes and what it leaves.

| GDL | OIL | |
|---|---|---|
| Parameter table with types | `param name: Type = default`, with units and dimension checking | taken |
| `VALUES` with a list, `RANGE`, `STEP`, `CUSTOM` | `{ choices: […], soft: (a, b), step: …, any: true }` and a hard range in the type, `Length(40cm..3m)` | taken whole; `any` is `CUSTOM`. A value outside the hard range blocks the block and offers a fix; nothing is ever substituted silently |
| Master script | `let` in a `define` | taken |
| Parameter script: derived values, validation, value lists and ranges that depend on other parameters, `LOCK`, `HIDEPARAMETER` | `let`, `require`, defaults, and range bounds, `soft` and `choices` that are expressions of earlier parameters | taken; locking and hiding are not (a value is either derived or free, and hiding waits for an editor) |
| Subtypes (a part *is a* window, a door, an object) | `define … as window`: the class, one table row (8.6) | taken; it decides parameters, margins, schedule, mark, plan convention and obligations |
| 3D script: `BLOCK`, `PRISM_`, `SLAB_`, `EXTRUDE`, `REVOLVE`, `SWEEP`, `TUBE` | `box`, `extrude` (up, across or forward), `solid`, and every architectural kind | taken as blocks, not commands; `revolve` and `sweep` deferred |
| `ADD`, `ROT`, `MUL`, `DEL`: the transformation stack | none. `on`, `in`, `against`, `at`, `facing`; `tilt` and `roll` on generic solids and groups of them; `mirror` on a group | replaced: position is a relation to something named |
| `ADDGROUP`, `SUBGROUP`, `ISECTGROUP`, `CUTPLANE` | `+`, `-`, `&`, `cut` on shapes; `through`, `cut_by`, `fuse` between blocks | taken |
| `WALLHOLE`, `WALLNICHE` | a `void` section with any closed profile, with `depth` for a niche; `void: none`; hosting in any face of any block, slopes and glazing included | taken and generalised; a hosted definition needs only its void, not a width and a height |
| 2D script, `PROJECT2`, `GLOB_SCALE`, cut-plane globals | `symbol` section, default projection, `view.scale`, `view.detail`, `view.state`, `view.cut` | taken; the symbol's cut strokes are checked against the solid; a 2D-only part is `as symbol` |
| Properties script, descriptors | `data` on every block, built in or defined; typed schedule values | taken, and not confined to library parts |
| Editable hotspots: a base, a moving and a hidden reference point bound to a parameter for a length; the same with a centre for an angle | built-in kinds publish `Handle`s (2.7): motion on a line or on an arc, bound to a parameter, the drag-to-value ratio derived from how the instance is positioned | taken as data for the built-ins; a `handle` section in a definition is deferred with the editor that would consume it (1.2) |
| `WALL_THICKNESS`, `WIDO_SILL` and the other host globals | `host.thickness`, any value of the host or of the face | taken, typed |
| `CALL` of macros with `PARAMETERS` | using a defined kind as a block | taken. A macro chosen by a parameter (a kind-valued parameter) is not: an `if` chain does it, and the type is deferred (1.2) |
| String functions (`STR`, `SPLIT`, concatenation) | `text(value)`, `+` on `Text` | the two that labels and schedules need |
| Materials, fills and pens per surface | `material` and `materials` by role, with `cut_color` and `hatch` | taken per part, not per face |
| Interface script (`UI_DIALOG`, `UI_INFIELD`) | none; `orbit schema --card` prints a kind's parameters, ranges and choices | left: a parameter dialogue belongs to an editor |
| Door and window opening lines and swing symbols by macro | the `door` class contract: `motion { leaf, hinge, angle }` gives the plan arc and the proved clearance | taken as one statement |
| Library files, migration scripts | definitions are per document, with a small built-in prelude (`casement`, `sliding_door`, `double_door`); old parameter names bind at evaluation | reduced: shared libraries (`use`) and catalogue versions are deferred |
| `SYMB_MIRRORED` | `handed: true` on a two-word parameter: a mirrored instance exchanges the words, so the schedule reports the true hand | taken |

Deliberately different, and in our judgement better:

- **No transformation stack.** A GDL object is placed by moving a cursor; an OIL block is placed by saying what it stands on, is in or is against, so it knows its neighbours and follows them.
- **No mutable state.** No variables that change, no `GOTO`, no status codes, no parameter buffer. The source is declarative, diffs structurally and merges by field.
- **Units and types everywhere.** `floor(run / 1.2m)` is an integer; `run / 1.2` is a length and an error where a count is wanted.
- **Objects see each other.** A block may read another's values and anchors (`stove.flue`, `tray1.at(3m, 80cm)`); GDL objects cannot.
- **Nothing structural is written in the part.** A defined kind can host, be hosted, cap, be cut, tilt, sit on a slope, bound rooms and carry a schedule row exactly as a built-in can, because none of that is the kind's code.
- **Errors carry locations and fixes.**
- **Every instance is proved** closed, non-colliding, supported and filling its hole. GDL has no notion of validity: a part that leaves a gap round itself is found by looking.

### 16.5 Review findings deliberately not addressed

| Finding | Reason |
|---|---|
| Push or pull of part of a face; non-uniform scale of any block | Face-level editing belongs with mouse manipulation, which is out of scope; scaling would break kind invariants such as wall thickness. Shape algebra and `cut` cover the modelling need |
| Sloped slabs, ramps, battered walls, tapered solids as first-class kinds | Expressible with `extrude`, `solid`, `cut` and `tilt`; first-class versions wait for a later catalogue |
| General per-face materials | Materials are per role; arbitrary face painting needs face identity under edits, which is deferred |
| Arbitrary mesh import; sculpted terrain; true curves; winders; bell-cast eaves; jerkinheads; chimney crickets | Declared non-goals; the flared foot of the Tudor's catslide is therefore not modelled |
| A plan-datum kind (named grid axes drawn on plans) | `datum: B` on any block, `let` names, anchors and `B.at(…)` remove the repeated coordinates that motivated it; drawn grid lines are an annotation feature for a later pass (1.2) |
| Fascia boards, boxed soffits, wall dormers, non-gable dormers, Dutch gables, arched heads, reveals, footings, a fixture library, built-in sliding and double doors, window mullions, `mono` stairs and cut stringers | Deferred (1.2). None is needed by the acceptance models; a sliding or double door is a `define … as door` today |
| **A joined roof part whose plate differs from the host eave it crosses** (rounds 2 and 3) | Not built. A higher one needs cheek walls, which is how a dormer is built; a lower one is a roof of its own that abuts the wall. `joins` reports `E-ROOF-JOIN-PLATE` with the remedy that fits, and F2 proves no such roof is accepted. Model B's equal-plate cross gable is the case that is built |
| **A well guard that stands in for the flight railing where they coincide, or the reverse** (round 2) | Rejected on the merits: the guard's top is 0.8 to 1.9 m above the pitch line there, so it is not a graspable rail, and a handrail does not guard the floor. Their positions are now defined so that they stand 50 mm apart and do not collide |
| **Spiral column facets independent of the tread angle** (round 2) | The tread angle is snapped instead (at most a fraction of a facet), which keeps treads and column meeting face to face; a requested sweep is honoured to within that snap and the difference is reported |
| **A hosted void across two facets of a faceted curved wall** (round 2) | Deferred (1.2). It needs a claim per facet and a hosting rule across a mitre. A guest must fit within one facet for now (4.4: a void stays within the face segment it was placed in), and one that does not fails H1 on its side margin |
| **A foundation plan, ceiling-height lines under sloping ceilings, keynotes** (round 2) | Not in this pass; the title block of every automatic set says they are absent. The rest of that finding (interior chains, structure in chains, sill and head columns, stair, glazing and skylight schedules, `data` on built-ins, bar scales) was adopted |
| **Deferring D1, mirror, PDF and the three-way import outright** (rounds 2 and 3) | Staged, not dropped (15.4): each is required by the brief, and each is now behind the acceptance model that does not need it. `handle` sections in definitions, which round 2 kept, are deferred after all: nothing consumes them, and their `scale` cannot be written in a definition because it depends on how each instance is positioned |
| **Warnings for a block that projects further than it is wide, or lies off its support** (round 2) | The convention changed instead: sizes read (across, depth, up) everywhere, so the mistake the first warning targeted cannot be written. A block placed off its support is reported as `W-ON-OUTSIDE` |
| Revision marks, detail callouts, per-edge lot setbacks, vertical dimension chains beyond marks and author dimensions | Not goals of this pass |
| The rake of a part does not continue over a lower part joined to its gable end | `joins` merges roofs; a lower roof against a gable wall is a roof of its own with an `abut` edge, and then the rake is whole |
| Asset upload from the command line, verification on the server, garbage collection | The seam is reserved (10.6); the commands wait for the first kind that uses an asset |
| Snapshots, log compaction, tombstone collection, change groups | Deferred together; the log is kept whole and bootstrapping is a pull from 1. The canonical encoding, the state hash and the log hash they will need are specified |
| A command to give a copied `.orb` a new document id (`orbit orb fork`) | Deferred (1.2). A copy that stays the same document needs none: what a file has seen and which changes are its own are decided by change ids, so two copies merge as two replicas, with notices (10.6) |
| Proof of schedule cells and symbols; rules beyond stairs, guards and door widths | Attested, and reported as such; the checker's budget goes to geometry |
| Hidden-line completeness is not proved | It would need a second hidden-line implementation in the checker; covered by golden and metamorphic tests |
| **`from(P, d)` measuring to the guest's nearer edge** (round 3) | The signed distance to the guest's centre is kept: it is what places things symmetrically about a point (Model C's bolsters about the stair) and what a negative `d` needs. The clearance to an edge is `d` less half a width, which the report's "smallest move that clears" now states when it matters |
| **A kind-valued parameter; an author-written `scale` on handles** (round 3) | Deferred with what they belong to (1.2): the first needs a type for "a kind of class C" in the kind position of a statement, the second went with `handle` sections |
| **A mass that encloses by default when `Rooms` finds it on a room's boundary** (round 3) | The author says so with `plan: encloses`. Deriving it would make every extrusion's role in the level plan depend on the rooms that plan produces |
| **Keeping a bare angle on `facing`, with a note** (round 3) | An error with a fix instead: `facing 30deg` had two defensible readings 90 degrees apart, and a note does not stop a model from being built wrong |
| **A roof ring that subtracts only where two shells overlap in height** (round 3) | Not adopted: it would have kept unequal-plate joins alive by adding a second assembly rule. They are refused instead, and the two real cases have their own constructions |
| What a block's shell should have been is not proved in general | There is no independent statement of "the right shape" for an arbitrary kind. Roofs, stairs, hosting, contacts and support have obligations of their own, and everything cut from a shell is accounted for exactly |
| Structural adequacy of cantilevers | Support is connectivity; stated in every report |
| Symbols that differ in section or elevation | Sections and elevations always show true geometry |
| Cross-platform hash comparison in CI; an authoring metric; `orbit query`, `orbit graph` and `orbit explain`; a diagnostics overlay; generated typed builders; PDF/A | Deferred as tooling ahead of need. `orbit fix` is kept: fixes are ops, the command is small, and it is how automatic targets are written out |
| A partly undone change can leave a state nobody authored | Accepted: the alternative is discarding other people's edits. It is reported and re-verified |
| Per-instance overrides of blocks inside a `for` body or generated by a kind | Differences are written with `if` in the loop or through the parent's parameters; a general override record waits for direct manipulation, which is when it is needed |
| Witnesses for thin interpenetrations (deeper than `TOL`, but too thin for a ball of radius `T_SEP / 2`) | Such a pair is reported undecided with the measured overlap, which fails the model just as a refutation does |
| Comments inside expressions and on field lines | Only statement-level comments are held by the document; in bare mode the file keeps all of them, because edits patch the text |
| The code tables are transcribed, not certified | Labelled as design aids; review against the adopted code is a release task |
