//! Work package: Language. Implements the Rust builder of 9.9, which "produces the same edit operations as the text
//! importer".
//!
//! Every relation clause has a method; every other parameter is set with [`BlockBuilder::set`]. A value is an expression
//! made with the helpers below, which carry the names of the functions of 9.3, or a string of OIL source. Arguments a
//! function takes by label or may leave out (`at:`, `facets:`, a `step`) are written as source, where a block is named by
//! its id: `format!("{}.outline.edge(west, from: 0, to: 2m)", tray.spelled())`.

use std::ops::{Add, BitAnd, Div, Mul, Neg, Sub};
use std::sync::Arc;

pub use crate::doc::Document;
pub use crate::eval::Model;
pub use crate::expr::Expr;
pub use crate::kinds::Catalog;

use crate::doc::{keys, RecordKind};
use crate::expr::{BinOp, Callee, Node, RefPath, RefRoot, Step, UnOp};
use crate::ids::{DocId, IdSource, KindRef, RecordId, Sym};
use crate::lang::bare::doc_id;
use crate::units::parse_length;
use crate::value::{TextPart, Value};

mod finish;

/// A value given to a block: an expression from the helpers, or OIL source that `finish` parses.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Expr(Expr),
    Source(Arc<str>),
}

impl From<Expr> for Arg {
    fn from(e: Expr) -> Arg {
        Arg::Expr(e)
    }
}

impl From<&str> for Arg {
    fn from(source: &str) -> Arg {
        Arg::Source(source.into())
    }
}

impl From<RecordId> for Arg {
    fn from(id: RecordId) -> Arg {
        Arg::Expr(id.into())
    }
}

impl From<bool> for Arg {
    fn from(b: bool) -> Arg {
        Arg::Expr(lit(Value::Bool(b)))
    }
}

impl From<i32> for Arg {
    fn from(n: i32) -> Arg {
        Arg::Expr(n.into())
    }
}

impl From<f64> for Arg {
    fn from(x: f64) -> Arg {
        Arg::Expr(x.into())
    }
}

impl From<RecordId> for Expr {
    fn from(id: RecordId) -> Expr {
        reference(id, Vec::new())
    }
}

impl From<i32> for Expr {
    fn from(n: i32) -> Expr {
        lit(Value::Int(n.into()))
    }
}

impl From<f64> for Expr {
    fn from(x: f64) -> Expr {
        lit(Value::Number(x))
    }
}

/// Builds a document from Rust (9.9). Statements stand in the order of the calls, in the body of the file or in that of
/// the statement that [`Builder::body`] is filling.
#[derive(Default)]
pub struct Builder {
    doc: Option<DocId>,
    ids: Option<Box<dyn IdSource>>,
    /// What the next statements stand in.
    inside: Option<RecordId>,
    drafts: Vec<Draft>,
}

struct Draft {
    id: RecordId,
    parent: Option<RecordId>,
    kind: RecordKind,
    name: Option<Sym>,
    fields: Vec<(Sym, Arg)>,
    note: Option<String>,
}

impl Builder {
    /// A builder with no blocks. Section 9.9.
    pub fn new() -> Builder {
        Builder::default()
    }

    /// Gives the document the id that a bare file of this name has (10.1).
    pub fn for_file(mut self, name: &str) -> Builder {
        self.doc = Some(doc_id(name));
        self
    }

    /// Takes the ids of the statements from a source, for blocks that go into a document which has others. Without one
    /// they are 1, 2, 3 and so on.
    pub fn with_ids(mut self, ids: impl IdSource + 'static) -> Builder {
        self.ids = Some(Box::new(ids));
        self
    }

    fn add(&mut self, kind: RecordKind, parent: Option<RecordId>) -> BlockBuilder<'_> {
        let next = self.drafts.len() as u128 + 1;
        self.drafts.push(Draft {
            id: RecordId(self.ids.as_mut().map_or(next, |ids| ids.next())),
            parent,
            kind,
            name: None,
            fields: Vec::new(),
            note: None,
        });
        BlockBuilder {
            drafts: &mut self.drafts,
        }
    }

    /// Adds a block. "`block(kind)` works for built-in and defined kinds alike." Section 9.9.
    pub fn block(&mut self, kind: &str) -> BlockBuilder<'_> {
        let kind = match kind {
            "group" => RecordKind::Group,
            word => RecordKind::Block(KindRef::Builtin(word.into())),
        };
        self.add(kind, self.inside)
    }

    /// Adds the statements that `fill` makes to the body of a `group`, a `define`, a `for`, an `if`, an `else` or a
    /// section.
    pub fn body(&mut self, of: RecordId, fill: impl FnOnce(&mut Builder)) {
        let outer = self.inside.replace(of);
        fill(self);
        self.inside = outer;
    }

    /// `let name = value`. The value is read by its id.
    pub fn let_(&mut self, name: &str, value: impl Into<Arg>) -> BlockBuilder<'_> {
        let b = self.add(RecordKind::Let, self.inside).name(name);
        b.set(keys::VALUE, value)
    }

    /// `let name(a, b) = body`. The body is source, where the arguments have names; [`apply`] calls the function.
    pub fn function(&mut self, name: &str, args: &[&str], body: &str) -> BlockBuilder<'_> {
        self.let_(name, body).set(keys::ARGS, &*args.join(", "))
    }

    /// `param name: type`, the type as it is written in a text; see [`BlockBuilder::default`].
    pub fn param(&mut self, name: &str, ty: &str) -> BlockBuilder<'_> {
        let b = self.add(RecordKind::Param, self.inside).name(name);
        b.set(keys::TYPE, ty)
    }

    /// `define name`, whose body has the parameters, blocks and sections; see [`BlockBuilder::host`] and
    /// [`BlockBuilder::class`].
    pub fn define(&mut self, name: &str) -> BlockBuilder<'_> {
        self.add(RecordKind::Define, self.inside).name(name)
    }

    /// `defaults kind`.
    pub fn defaults(&mut self, kind: &str) -> BlockBuilder<'_> {
        let kind = RecordKind::Defaults(KindRef::Builtin(kind.into()));
        self.add(kind, self.inside)
    }

    /// `for var in over`. In its body the variable is the id of the loop, or its name in source.
    pub fn for_(&mut self, var: &str, over: impl Into<Arg>) -> BlockBuilder<'_> {
        let b = self.add(RecordKind::For, self.inside);
        b.set(keys::VAR, var).set(keys::IN, over)
    }

    /// `if cond`.
    pub fn if_(&mut self, cond: impl Into<Arg>) -> BlockBuilder<'_> {
        self.add(RecordKind::If, self.inside).set(keys::COND, cond)
    }

    /// The `else` of an `if`.
    pub fn else_(&mut self, of: RecordId) -> BlockBuilder<'_> {
        self.add(RecordKind::Else, Some(of))
    }

    /// `require cond, "message"`.
    pub fn require(&mut self, cond: impl Into<Arg>, message: &str) -> BlockBuilder<'_> {
        let b = self.add(RecordKind::Require, self.inside);
        b.set(keys::COND, cond).set(keys::MESSAGE, string(message))
    }

    /// A section of a definition: `void`, `symbol`, `data`, `anchor`, `clearance` or `motion` (9.4).
    pub fn section(&mut self, word: &str) -> BlockBuilder<'_> {
        self.add(RecordKind::Section(word.into()), self.inside)
    }
}

/// One statement being built: a method for its name, one for each relation clause of 9.2, and `set` for the rest (9.9).
pub struct BlockBuilder<'b> {
    /// It is the last of these.
    drafts: &'b mut Vec<Draft>,
}

impl BlockBuilder<'_> {
    pub fn name(self, name: &str) -> Self {
        if let Some(d) = self.drafts.last_mut() {
            d.name = Some(name.into());
        }
        self
    }

    /// The comment of the statement, a line of it for each line.
    pub fn note(self, text: &str) -> Self {
        if let Some(d) = self.drafts.last_mut() {
            d.note = Some(text.into());
        }
        self
    }

    /// The value a `param` has when nothing is given.
    pub fn default(self, value: impl Into<Arg>) -> Self {
        self.set(keys::DEFAULT, value)
    }

    /// `define … in host`: `wall`, `roof` or `floor`.
    pub fn host(self, host: &str) -> Self {
        self.set(keys::HOST, host)
    }

    /// `define … as class`.
    pub fn class(self, class: &str) -> Self {
        self.set(keys::CLASS, class)
    }

    /// Sets a parameter: "every other parameter is set with `set(name, value)`". Section 9.9.
    pub fn set(self, name: &str, value: impl Into<Arg>) -> Self {
        if let Some(d) = self.drafts.last_mut() {
            d.fields.push((name.into(), value.into()));
        }
        self
    }

    pub fn on(self, value: impl Into<Arg>) -> Self {
        self.set("on", value)
    }

    pub fn in_(self, face: impl Into<Arg>) -> Self {
        self.set("in", face)
    }

    pub fn against(self, face: impl Into<Arg>) -> Self {
        self.set("against", face)
    }

    pub fn at(self, position: impl Into<Arg>) -> Self {
        self.set("at", position)
    }

    pub fn along(self, path: impl Into<Arg>) -> Self {
        self.set("along", path)
    }

    pub fn from_to(self, from: impl Into<Arg>, to: impl Into<Arg>) -> Self {
        self.set("from", from).set("to", to)
    }

    pub fn through(self, target: impl Into<Arg>) -> Self {
        self.set("through", target)
    }

    pub fn under(self, cover: impl Into<Arg>) -> Self {
        self.set("under", cover)
    }

    pub fn joins(self, roof: impl Into<Arg>) -> Self {
        self.set("joins", roof)
    }

    pub fn within(self, region: impl Into<Arg>) -> Self {
        self.set("within", region)
    }

    pub fn facing(self, direction: impl Into<Arg>) -> Self {
        self.set("facing", direction)
    }

    pub fn rotated(self, angle: impl Into<Arg>) -> Self {
        self.set("rotated", angle)
    }

    pub fn of(self, target: impl Into<Arg>) -> Self {
        self.set("of", target)
    }

    /// The block's record id: what every reference to it holds. Section 9.9.
    pub fn id(self) -> RecordId {
        self.drafts.last().map_or(RecordId::NIL, |d| d.id)
    }
}

fn expr(node: Node) -> Expr {
    Expr {
        node,
        tokens: (0, 0),
    }
}

fn lit(value: Value) -> Expr {
    expr(Node::Lit(value))
}

fn reference(id: RecordId, steps: Vec<Step>) -> Expr {
    expr(Node::Ref(RefPath {
        root: RefRoot::Record(id),
        steps,
    }))
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    let args = args.into_iter().map(|a| (None, a)).collect();
    expr(Node::Call {
        callee: Callee::Builtin(name.into()),
        args,
    })
}

/// The length literal of `x` and a unit, as `parse_length` reads the shortest decimal that reads back as `x`. What is no
/// length (a NaN, an infinity, 1e300) is kept as text that does not parse, which `finish` reports.
fn length(x: f64, unit: &str) -> Expr {
    let text = format!("{x}{unit}");
    match parse_length(&text) {
        Ok(literal) => expr(Node::Len(literal)),
        Err(_) => expr(Node::Invalid(text.into())),
    }
}

/// A length in metres.
pub fn m(x: f64) -> Expr {
    length(x, "m")
}

/// A length in centimetres.
pub fn cm(x: f64) -> Expr {
    length(x, "cm")
}

/// A length in millimetres.
pub fn mm(x: f64) -> Expr {
    length(x, "mm")
}

/// A length in feet.
pub fn ft(x: f64) -> Expr {
    length(x, "ft")
}

/// A length in inches.
pub fn inch(x: f64) -> Expr {
    length(x, "in")
}

/// An angle in degrees.
pub fn deg(x: f64) -> Expr {
    lit(Value::Angle(x.to_radians()))
}

/// A percentage: `pct(55.0)` is `55%`.
pub fn pct(x: f64) -> Expr {
    lit(Value::Percent(x / 100.0))
}

/// A ratio: `ratio(9, 12)` is `9:12`.
pub fn ratio(a: impl Into<f64>, b: impl Into<f64>) -> Expr {
    lit(Value::Ratio(a.into(), b.into()))
}

/// A word: an enum variant, a label, a compass word.
pub fn word(w: &str) -> Expr {
    lit(Value::Word(w.into()))
}

/// A text: `string("Starter house")` is `"Starter house"`. A plain `&str` is OIL source.
pub fn string(text: &str) -> Expr {
    lit(Value::Text([TextPart::Lit(text.into())].into()))
}

/// `a..b`, without `b`.
pub fn range(a: impl Into<Expr>, b: impl Into<Expr>) -> Expr {
    expr(Node::Range(Box::new(a.into()), Box::new(b.into())))
}

/// A parameter of the block itself: `self.name` (3.1).
pub fn own(name: &str) -> Expr {
    let steps = vec![Step::Member(name.into())];
    let root = RefRoot::SelfBlock;
    expr(Node::Ref(RefPath { root, steps }))
}

/// A value of the face or the block that this one is placed in: `host.name` (3.1).
pub fn host(name: &str) -> Expr {
    let steps = vec![Step::Member(name.into())];
    let root = RefRoot::Host;
    expr(Node::Ref(RefPath { root, steps }))
}

/// Calls a function that [`Builder::function`] made.
pub fn apply<const N: usize>(function: RecordId, args: [Expr; N]) -> Expr {
    let args = args.into_iter().map(|a| (None, a)).collect();
    let callee = Callee::Let(function);
    expr(Node::Call { callee, args })
}

/// The elevation of a level.
pub fn elev(level: RecordId) -> Expr {
    reference(level, Vec::new())
}

/// A face, or any other member, of a block by name.
pub fn face(block: RecordId, name: &str) -> Expr {
    reference(block, vec![Step::Member(name.into())])
}

/// A tuple: `(5.5m, 55%)`.
pub fn tuple<const N: usize>(items: [Expr; N]) -> Expr {
    expr(Node::Tuple(items.into()))
}

/// An offset with two components.
pub fn vec2(x: Expr, y: Expr) -> Expr {
    tuple([x, y])
}

/// A list: `[a, b]`.
pub fn list<const N: usize>(items: [Expr; N]) -> Expr {
    expr(Node::List(items.into()))
}

/// The position word `center` (4.3).
pub fn center() -> Expr {
    word("center")
}

/// The selector word `all` (8.5).
pub fn all() -> Expr {
    word("all")
}

macro_rules! functions {
    ($($rust:ident = $name:literal ( $($arg:ident),* );)+) => {$(
        #[doc = concat!("The function `", $name, "` of 9.3.")]
        pub fn $rust($($arg: impl Into<Expr>),*) -> Expr {
            call($name, vec![$($arg.into()),*])
        }
    )+};
}

macro_rules! variadic_functions {
    ($($name:ident),+) => {$(
        #[doc = concat!("The function `", stringify!($name), "` of 9.3, over any number of arguments.")]
        pub fn $name<const N: usize>(args: [Expr; N]) -> Expr {
            call(stringify!($name), args.into())
        }
    )+};
}

functions! {
    // Numbers
    abs = "abs"(x);
    mod_ = "mod"(a, b);
    clamp = "clamp"(x, lo, hi);
    lerp = "lerp"(a, b, t);
    sum = "sum"(list);
    sqrt = "sqrt"(x);
    floor = "floor"(x);
    ceil = "ceil"(x);
    round = "round"(x);
    sin = "sin"(angle);
    cos = "cos"(angle);
    tan = "tan"(angle);
    atan2 = "atan2"(y, x);
    angle = "angle"(slope);
    slope = "slope"(angle);
    len = "len"(list);
    index = "index"(i);
    // Paths
    rect = "rect"(w, d);
    ell = "ell"(w, d, notch_w, notch_d);
    circle = "circle"(r);
    regular = "regular"(n, r);
    arc = "arc"(center, r);
    wing = "wing"(face, at, width, depth);
    // Positions on a face
    left = "left"(d);
    right = "right"(d);
    start = "start"(d);
    end = "end"(d);
    from = "from"(p, d);
    spread = "spread"(i, n);
    bay = "bay"(i);
    // Points and directions
    mid = "mid"(p, q);
    dist = "dist"(p, q);
    point_on = "point_on"(path, d);
    foot = "foot"(p, target);
    toward = "toward"(p);
    polar = "polar"(d, angle);
    // Shapes
    box_ = "box"(w, d, h);
    cylinder = "cylinder"(r, h);
    prism = "prism"(path, h);
    cut = "cut"(shape, plane);
    union = "union"(list);
    inter = "inter"(list);
    // Planes and scales
    plane = "plane"(point, normal);
    plane3 = "plane3"(p, q, r);
    scale = "scale"(paper, real);
    // Selectors
    kind = "kind"(k);
    class = "class"(c);
    tag = "tag"(text);
    storey = "storey"(level);
    // Text
    text = "text"(value);
}

variadic_functions!(min, max, poly, polyline, world);

/// Members and path methods (9.3). A block's `RecordId` becomes an `Expr` with `into()`; `face(block, name)` is the same
/// as `Expr::from(block).member(name)`.
impl Expr {
    /// A member: `a.name`. On a reference it is one more step of the path. The tree has no node for a member of a computed
    /// value, such as `rect(4m, 3m).area`, so there it is a method without arguments.
    pub fn member(self, name: &str) -> Expr {
        match self.node {
            Node::Ref(mut path) => {
                path.steps.push(Step::Member(name.into()));
                expr(Node::Ref(path))
            }
            _ => self.method(name, []),
        }
    }

    /// A method call with positional arguments: `a.name(args)`.
    pub fn method<const N: usize>(self, name: &str, args: [Expr; N]) -> Expr {
        expr(Node::Method {
            recv: Box::new(self),
            name: name.into(),
            args: args.into_iter().map(|a| (None, a)).collect(),
        })
    }

    /// `B.at(x, y)`: a point measured from the origin of block `B` along its axes.
    pub fn at(self, x: impl Into<Expr>, y: impl Into<Expr>) -> Expr {
        self.method("at", [x.into(), y.into()])
    }

    /// `B.at(x, y, z)`.
    pub fn at3(self, x: impl Into<Expr>, y: impl Into<Expr>, z: impl Into<Expr>) -> Expr {
        self.method("at", [x.into(), y.into(), z.into()])
    }

    /// The sub-path of consecutive edges, given by label: `.edges([word("west"), word("south")])`.
    pub fn edges<const N: usize>(self, labels: [Expr; N]) -> Expr {
        self.method("edges", labels)
    }

    pub fn edge(self, label: impl Into<Expr>) -> Expr {
        self.method("edge", [label.into()])
    }

    pub fn offset(self, d: impl Into<Expr>) -> Expr {
        self.method("offset", [d.into()])
    }

    pub fn inset(self, d: impl Into<Expr>) -> Expr {
        self.method("inset", [d.into()])
    }

    pub fn moved(self, v: impl Into<Expr>) -> Expr {
        self.method("moved", [v.into()])
    }

    pub fn turned(self, angle: impl Into<Expr>) -> Expr {
        self.method("turned", [angle.into()])
    }

    /// `axis` is `word("x")` or `word("y")`.
    pub fn mirrored(self, axis: impl Into<Expr>) -> Expr {
        self.method("mirrored", [axis.into()])
    }

    pub fn reversed(self) -> Expr {
        self.method("reversed", [])
    }

    pub fn closed(self) -> Expr {
        self.method("closed", [])
    }

    pub fn with_holes(self, list: impl Into<Expr>) -> Expr {
        self.method("with_holes", [list.into()])
    }
}

fn binary(op: BinOp, a: Expr, b: Expr) -> Expr {
    expr(Node::Binary(op, Box::new(a), Box::new(b)))
}

impl Add for Expr {
    type Output = Expr;
    fn add(self, o: Expr) -> Expr {
        binary(BinOp::Add, self, o)
    }
}

impl Sub for Expr {
    type Output = Expr;
    fn sub(self, o: Expr) -> Expr {
        binary(BinOp::Sub, self, o)
    }
}

impl Mul<f64> for Expr {
    type Output = Expr;
    fn mul(self, k: f64) -> Expr {
        binary(BinOp::Mul, self, k.into())
    }
}

impl Mul for Expr {
    type Output = Expr;
    fn mul(self, o: Expr) -> Expr {
        binary(BinOp::Mul, self, o)
    }
}

impl Div for Expr {
    type Output = Expr;
    fn div(self, o: Expr) -> Expr {
        binary(BinOp::Div, self, o)
    }
}

/// The intersection of two shapes: `a & b` (9.3).
impl BitAnd for Expr {
    type Output = Expr;
    fn bitand(self, o: Expr) -> Expr {
        binary(BinOp::Inter, self, o)
    }
}

impl Neg for Expr {
    type Output = Expr;
    fn neg(self) -> Expr {
        expr(Node::Unary(UnOp::Neg, Box::new(self)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::{LenLit, Spelling};

    fn metres(e: Expr) -> LenLit {
        match e.node {
            Node::Len(l) => l,
            other => panic!("not a length: {other:?}"),
        }
    }

    #[test]
    fn lengths_are_exact() {
        assert_eq!(
            metres(m(2.7)),
            LenLit {
                num: 27,
                den: 10,
                spelling: Spelling::M
            }
        );
        assert_eq!(
            metres(cm(90.0)),
            LenLit {
                num: 9,
                den: 10,
                spelling: Spelling::Cm
            }
        );
        assert_eq!(
            metres(mm(-12.5)),
            LenLit {
                num: -1,
                den: 80,
                spelling: Spelling::Mm
            }
        );
        assert_eq!(metres(ft(12.5)).metres(), 3.81);
        assert_eq!(metres(inch(0.0625)).metres(), 0.0015875);
        assert_eq!(metres(m(1.0 / 3.0)).metres(), 1.0 / 3.0);
        // The same literal as the same digits in a text.
        let typed = parse_length("0.7874015748031497in");
        assert_eq!(Ok(metres(inch(0.7874015748031497))), typed);
    }

    #[test]
    fn what_is_no_length_is_not_taken_for_zero() {
        for x in [f64::NAN, f64::INFINITY, 1e300] {
            assert!(matches!(m(x).node, Node::Invalid(_)), "{x}");
        }
    }

    #[test]
    fn members_and_methods_hold_the_record_id() {
        let tray = RecordId(7);
        let e = face(tray, "outline").edges([word("west"), word("south")]);
        let Node::Method { recv, name, args } = e.node else {
            panic!("not a method: {:?}", e.node)
        };
        assert_eq!(*recv, Expr::from(tray).member("outline"));
        assert_eq!(&*name, "edges");
        assert_eq!(args, [(None, word("west")), (None, word("south"))]);

        let both = box_(m(1.0), m(1.0), m(1.0)) & cylinder(m(0.5), m(1.0));
        assert!(matches!(both.node, Node::Binary(BinOp::Inter, _, _)));
    }

    #[test]
    fn clauses_are_fields() {
        let mut b = Builder::new();
        let ground = b.block("level").name("ground").at(m(0.0)).id();
        b.block("stair").from_to(ground, "loft").set("rules", "irc");
        assert_ne!(ground, RecordId::NIL);
        let stair = &b.drafts[1];
        let keys: Vec<&str> = stair.fields.iter().map(|(k, _)| &**k).collect();
        assert_eq!(keys, ["from", "to", "rules"]);
        assert_eq!(stair.fields[0].1, Arg::Expr(ground.into()));
        assert_eq!(stair.fields[1].1, Arg::Source("loft".into()));
    }
}
