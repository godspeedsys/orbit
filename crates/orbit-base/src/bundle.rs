//! Work package: foundation (frozen last, 15.2 item 10). Implements 12.1 (the proof bundle and its rows) and the enums
//! those rows use: `HostForm` (2.5), `VoidRole`, `ClearanceKind`, `EdgeKind`, `RelationKind` (2.7).

use serde::{Deserialize, Serialize};

use crate::class::Expect;
use crate::draw::Sheet;
use crate::ids::{InstId, Loc, Sym};
use crate::num::{Frame, P3i, Plane, V2, V3};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HostForm {
    /// not a face that hosts
    None,
    /// a wall or floor face: the opposite face is parallel, this far behind
    Slab { thickness: f64 },
    /// a roof plane: thickness along the normal; the underside lags by `lean` along v (6.8)
    Sloped { thickness: f64, lean: f64 },
    /// a glazing run: the mullion centre lines along x; member depth; mullion width
    Framed {
        bays: Vec<f64>,
        depth: f64,
        mullion: f64,
    },
}

/// Section 12.3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum VoidRole {
    Opening,
    Niche,
    Bay,
    Support,
    Well,
    Passage,
    Pocket,
    CutBy,
    Seat,
    Room,
    Yield,
    Headspace,
    Fuse,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClearanceKind {
    Headroom {
        flight: u32,
    },
    Landing,
    Approach {
        top: bool,
    },
    /// the vertical hinge axis in plan and the angle swept
    Swing {
        hinge: V2,
        angle: f64,
    },
    Declared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EdgeKind {
    Eave,
    Gable,
    High,
    Abut,
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RelationKind {
    On,
    In,
    Against,
    Through,
    CutBy,
    Fuse,
    Under,
    Joins,
    Seated,
    Bears,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProofBundle {
    pub format: u32,
    pub catalog: u32,
    pub rules: Sym,
    pub ground: f64,
    /// every kind in use, defined kinds included
    pub kinds: Vec<KindRow>,
    pub materials: Vec<Sym>,
    /// every instance, blocked and hidden ones included
    pub instances: Vec<InstRow>,
    /// shell cells, final cells, dropped cells and skin
    pub bodies: Vec<BodyRow>,
    /// every void applied, with the cells it removed
    pub claims: Vec<ClaimRow>,
    /// declared and automatic (2.7)
    pub relations: Vec<RelationRow>,
    /// every contact a certificate uses; certificates name them by index
    pub contacts: Vec<ContactRow>,
    /// per assembly and per dormer roof
    pub roofs: Vec<RoofRow>,
    pub stairs: Vec<StairRow>,
    pub clearances: Vec<ClearanceRow>,
    /// geometry that is not solid: levels, lot and boundary lines, room outlines
    pub lines: Vec<LineRow>,
    /// facts the checker can only compare (12.2)
    pub attested: Vec<AttestRow>,
    /// the drawings being issued, as IR (13.1); empty for `orbit prove`
    pub issued: Vec<Sheet>,
    /// resolutions only the evaluator knows of (12.2)
    pub narrowed: Vec<NarrowRow>,
    pub evidence: Vec<Obligation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindRow {
    pub name: Sym,
    pub class: Sym,
    pub physical: bool,
    pub may_be_empty: bool,
    pub roles: Vec<Sym>,
    pub expects: Vec<Expect>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstRow {
    pub inst: InstId,
    pub kind: u32,
    pub parent: Option<InstId>,
    pub path: String,
    pub at: Option<Loc>,
    pub state: InstState,
    /// every body that holds cells of this instance or of a descendant (a stair fused
    /// with nothing has one; a definition with two materials has two). "The cells of an instance"
    /// are, everywhere in this section, the cells tagged with it or with any descendant.
    pub bodies: Vec<u32>,
    pub storeys: Vec<InstId>,
    pub facts: InstFacts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstState {
    Evaluated,
    Empty,
    Blocked,
}

/// What the expectations and rule limits of one instance depend on. Copied from its parameters by the evaluator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstFacts {
    /// the profile that applies to it: its own `rules`, else the document's; or `none`
    pub rules: Sym,
    /// every `fact` parameter with its value, ("shape", "spiral"), ("style", "overhead"), ("enclosed", "false"),
    /// ("railing", "none"), ("automatic", "none"), ("motion", "none"); and ("tag", t) for tags a rule names
    pub facts: Vec<(Sym, Sym)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellRow {
    pub planes: Vec<Plane>,
    pub verts: Vec<P3i>,
    pub faces: Vec<(u16, Vec<u16>)>,
    pub inst: InstId,
    pub part: u16,
    pub role: Sym,
    pub index: u32,
    pub material: u32,
    /// index into its body's `shell`; for a shell cell, itself
    pub parent: u32,
}

/// welded vertex indices; (cell, face)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkinRow {
    pub ring: Vec<u32>,
    pub normal: V3,
    pub source: (u32, u16),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyRow {
    pub id: InstId,
    pub members: Vec<InstId>,
    pub shell: Vec<CellRow>,
    pub cells: Vec<CellRow>,
    pub dropped: Vec<CellRow>,
    pub skin_verts: Vec<P3i>,
    pub skin: Vec<SkinRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceRow {
    pub owner: InstId,
    pub name: Sym,
    pub frame: Frame,
    pub length: f64,
    /// Section 2.5.
    pub host: HostForm,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClaimRow {
    pub claimant: InstId,
    pub target: InstId,
    pub role: VoidRole,
    pub auto: bool,
    pub face: Option<FaceRow>,
    pub region: Vec<Vec<Plane>>,
    /// what the claim took out of the target; `parent` in its shell. Margins and fill are not in
    /// the row: the checker takes them from the class table (2.3)
    pub removed: Vec<CellRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelationRow {
    pub kind: RelationKind,
    pub subject: InstId,
    pub object: InstId,
    pub clear: f64,
    pub auto: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContactRow {
    pub a: CellAddr,
    pub b: CellAddr,
    pub plane: Plane,
    /// convex, counter-clockwise about the plane normal
    pub polygon: Vec<P3i>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoofRow {
    pub body: u32,
    pub members: Vec<InstId>,
    pub enclosed: bool,
    /// per member
    pub footprints: Vec<Vec<V2>>,
    /// per member: the convex pieces of its extended footprint
    pub extended: Vec<Vec<Vec<V2>>>,
    /// a dormer's roof: its attic polygon (6.7)
    pub attic: Option<Vec<V2>>,
    pub edges: Vec<RoofEdgeRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoofEdgeRow {
    pub member: u32,
    pub kind: EdgeKind,
    pub a: V2,
    pub b: V2,
    pub plate: f64,
    /// the underside and top planes that bear on the edge, if any
    pub planes: Option<(Plane, Plane)>,
    /// sub-ranges and the wall or glazing that stands beneath: owes F3
    pub over: Vec<(f64, f64, InstId)>,
    /// sub-ranges and the member or mass the roof ends against: no F3
    pub abuts: Vec<(f64, f64, InstId)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StairRow {
    pub stair: InstId,
    pub flights: Vec<FlightRow>,
    /// a spiral: centre in plan, outer radius, turn (+1 counter-clockwise)
    pub axis: Option<(V2, f64, i8)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlightRow {
    /// unit plan direction of travel going up; a flight is `part` i + 1
    pub dir: V2,
    /// first tread index and count: the cells tagged `tread[i]`
    pub treads: (u32, u32),
    // the landing it starts from, arrives on; None: a floor
    pub from: Option<u32>,
    pub to: Option<u32>,
    /// the arrival edge in plan
    pub arrival: (V2, V2),
    /// the stair's railing children that serve this flight
    pub rails: Vec<InstId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClearanceRow {
    pub owner: InstId,
    pub name: Sym,
    pub kind: ClearanceKind,
    pub cells: Vec<CellRow>,
    pub required: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LineRow {
    pub owner: InstId,
    pub what: Sym,
    pub z: f64,
    pub points: Vec<V2>,
    pub closed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttestRow {
    pub rule: Sym,
    pub subject: InstId,
    pub measured: Option<f64>,
    pub holds: bool,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NarrowRow {
    pub what: Sym,
    pub subject: InstId,
    pub object: Option<InstId>,
    pub volume: f64,
    pub reported: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Obligation {
    pub class: ObligationClass,
    pub subjects: Vec<InstId>,
    pub evidence: Evidence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ObligationClass {
    G1,
    G2,
    G3,
    G4,
    G5,
    C1,
    C2,
    H1,
    L1,
    S1,
    R1,
    F1,
    F2,
    F3,
    D1,
    E1,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Evidence {
    Certificates(Vec<Certificate>),
    Counterexample(Counterexample),
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Certificate {
    /// the checker recomputes from the bundle: G1, G3, G4, R1, D1, E1
    Data,
    /// separations: G2, G5, C1, L1, H1 on a slope
    Planes(Vec<(CellAddr, CellAddr, Plane)>),
    /// convex pieces, each inside the named surface: H1, G5, F1, F2
    Cover(Vec<(Surface, Vec<Vec<P3i>>)>),
    /// rows of `contacts`, their areas summed: C2, F2, F3
    Contact(Vec<u32>),
    /// S1: component, parent component, contact row
    Path(Vec<(CompRef, CompRef, u32)>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Counterexample {
    Ball {
        centre: V3,
        radius: f64,
        a: CellAddr,
        b: CellAddr,
    },
    Point(V3),
    Edge(u32, u32),
    Value {
        measured: f64,
        limit: f64,
    },
    Missing(Vec<InstId>),
}

/// (body, cell); (claim, cell); (clearance, cell)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CellAddr {
    Body(u32, u32),
    Shell(u32, u32),
    Dropped(u32, u32),
    Removed(u32, u32),
    Zone(u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FaceAddr(pub CellAddr, pub u16);

/// a cell face, or a skin piece (body, index)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Surface {
    Face(FaceAddr),
    Skin(u32, u32),
}

/// (body, lowest cell index of the connected component)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CompRef(pub u32, pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Proven,
    Refuted,
    Undecided,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub verdicts: Vec<(ObligationClass, Vec<InstId>, Verdict, String)>,
    pub attested: u32,
    pub narrowed: Vec<NarrowRow>,
    pub accepted: bool,
}
