//! Work package: foundation. What the language knows of a kind, built in or defined: its parameters with their types, its
//! values, anchors and children (2.3, 3.1 rule 4), and the types of declarations.

use crate::diag::codes;
use crate::doc::{keys, Record, RecordKind};
use crate::expr::{Callee, Expr, KindRef, Node, RefRoot, Step};
use crate::ids::{RecordId, Sym};
use crate::kinds::{AnchorClass, AnchorName, KindSchema, ParamSpec};
use crate::lang::ast::TypeExpr;
use crate::lang::expr::checker::{At, Checker, Cx};
use crate::lang::expr::names::{nearest, text_of};
use crate::lang::expr::parse::{parse_expr, INDEX_METHOD};
use crate::lang::expr::text::read_id;
use crate::lang::parser::parse_type;
use crate::types::Type;
use crate::value::Value;

/// The compass words (2.2, "Words").
pub(crate) const COMPASS: &[&str] = &[
    "east",
    "northeast",
    "north",
    "northwest",
    "west",
    "southwest",
    "south",
    "southeast",
];

pub(crate) fn words(w: &[&str]) -> Type {
    Type::Enum(w.iter().map(|w| Sym::from(*w)).collect())
}

pub(crate) fn list(t: Type) -> Type {
    Type::List(Box::new(t))
}

const FACE: Type = Type::Anchor(AnchorClass::Face);

/// A record whose keys are not declared: `data`, the `edges` of a wall.
pub(crate) const OPEN: Type = Type::Record(Vec::new());

/// The base parameters of every physical kind (2.3, 8).
fn base_param(name: &str) -> Option<Type> {
    Some(match name {
        "material" => Type::Material,
        "materials" | "data" => OPEN,
        "through" | "under" | "cut_by" | "fuse" => list(Type::Block(None)),
        "automatic" => words(&["all", "under", "through", "none"]),
        "clear" => Type::Length,
        "tags" => list(Type::Text),
        "rules" => Type::Or(Box::new(OPEN), vec!["none".into()]),
        "hidden" => Type::Bool,
        "mark" => Type::Text,
        // "Any block with the field `role: frame`" gives a definition that role (8.6). Roles are an open set.
        "role" => Type::Label,
        _ => return None,
    })
}

/// The placement parameters of every free-standing kind (2.3, 4.2, 4.3).
fn placement_param(name: &str) -> Option<Type> {
    Some(match name {
        "on" | "datum" => Type::Block(None),
        "at" => Type::Point,
        "facing" => Type::Dir,
        "rotated" => Type::Angle,
        "against" => FACE,
        "side" => words(&["back", "left", "right"]),
        "base" => Type::Height,
        _ => return None,
    })
}

/// The standard anchors of 4.3 that every block with an extent has.
fn standard_anchor(name: &str) -> Option<Type> {
    Some(match name {
        "top_face" | "bottom_face" => FACE,
        "sw" | "se" | "ne" | "nw" | "center" => Type::Anchor(AnchorClass::Point),
        _ => return None,
    })
}

fn side(name: &str) -> bool {
    matches!(name, "front" | "back" | "left" | "right")
}

/// The type of a parameter as other blocks and the body of a definition read it: "the resolved value of a `Height` is
/// always the `Elev`" (2.2), and a `T | auto` reads as its resolved value, "never as the word `auto`" (3.1 rule 2).
pub(crate) fn resolved(t: &Type) -> Type {
    match t {
        Type::Height => Type::Elev,
        Type::Or(t, words) => {
            let rest: Vec<Sym> = words.iter().filter(|w| &***w != "auto").cloned().collect();
            if rest.is_empty() {
                resolved(t)
            } else {
                Type::Or(Box::new(resolved(t)), rest)
            }
        }
        t => t.clone(),
    }
}

/// What the static checks need to know of a kind besides its parameters.
#[derive(Clone, Debug, Default)]
pub(crate) struct Traits {
    /// It is placed `in` a face.
    pub hosted: bool,
    pub physical: bool,
}

/// What a field of a record is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expected {
    /// The kind of the record is not known, so nothing can be said of its fields.
    Unknown,
    /// The kind has no such parameter.
    NoParam,
    /// The grammar states no type: the value of a `let`.
    Any,
    /// Another production of the grammar (2.6).
    Syntax,
    /// The range or list of a `for`.
    Sequence,
    Is(Type),
}

/// The edges of a path as far as the source shows them.
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct Edges {
    pub labels: Vec<Sym>,
    pub count: usize,
}

impl Edges {
    fn of(labels: &[&str]) -> Edges {
        Edges {
            labels: labels.iter().map(|l| Sym::from(*l)).collect(),
            count: labels.len(),
        }
    }

    /// The names of the faces: the labels, or the index names of an outline without labels (4.3).
    pub fn names(&self) -> Vec<Sym> {
        if self.labels.is_empty() {
            (0..self.count).map(|i| format!("e{i}").into()).collect()
        } else {
            self.labels.clone()
        }
    }
}

/// `west` of `west_1`: the parts of an edge that is split (4.3).
fn whole(label: &str) -> &str {
    match label.rsplit_once('_') {
        Some((l, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => l,
        _ => label,
    }
}

fn index_name(label: &str) -> bool {
    let digits = label.strip_prefix('e').unwrap_or("");
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

impl<'d> Checker<'d> {
    pub(crate) fn schema(&self, kind: &str) -> Option<&'d KindSchema> {
        self.cat.kinds.get(kind).map(|k| k.schema())
    }

    pub(crate) fn kind_of(&self, r: &Record) -> Option<KindRef> {
        match &r.kind {
            RecordKind::Block(k) | RecordKind::Defaults(k) => Some(k.clone()),
            RecordKind::Group => Some(KindRef::Builtin("group".into())),
            _ => None,
        }
    }

    /// The name of a kind, for messages.
    pub(crate) fn kind_name(&self, kind: &KindRef) -> Sym {
        match kind {
            KindRef::Builtin(k) => k.clone(),
            KindRef::Defined(id) => {
                let name = self.names.get(*id).and_then(|r| r.name.clone());
                name.unwrap_or_else(|| "definition".into())
            }
        }
    }

    pub(crate) fn class_of(&self, kind: &KindRef) -> Option<Sym> {
        match kind {
            KindRef::Builtin(k) => self.schema(k).map(|s| s.class.clone()),
            KindRef::Defined(id) => {
                let word = text_of(self.names.get(*id)?, keys::CLASS);
                Some(word.unwrap_or("object").into())
            }
        }
    }

    /// None for a kind that is not known.
    pub(crate) fn traits(&self, kind: &KindRef) -> Option<Traits> {
        match kind {
            KindRef::Builtin(k) if &**k == "group" => Some(Traits::default()),
            KindRef::Builtin(k) => {
                let schema = self.schema(k)?;
                let class = self.cat.classes.get(&schema.class);
                let hosted = class.is_some_and(|c| !c.hosts_in.is_empty())
                    || schema.params.iter().any(|p| &*p.name == "in");
                Some(Traits {
                    hosted,
                    physical: schema.flags.physical,
                })
            }
            KindRef::Defined(id) => {
                let def = self.names.get(*id)?;
                Some(Traits {
                    hosted: text_of(def, keys::HOST).is_some(),
                    physical: text_of(def, keys::CLASS) != Some("symbol"),
                })
            }
        }
    }

    fn class_param(&self, kind: &KindRef, name: &str) -> Option<&'d ParamSpec> {
        let params = self.cat.class_params.get(&self.class_of(kind)?)?;
        params.params.iter().find(|p| &*p.name == name)
    }

    /// The `param` of a definition that a field of its instances names, by id or by name.
    pub(crate) fn defined_param(&self, def: RecordId, key: &str) -> Option<RecordId> {
        let param = |id: &RecordId| {
            let r = self.names.get(*id);
            r.is_some_and(|r| r.kind == RecordKind::Param && r.parent == Some(def))
        };
        match read_id(key) {
            Some(id) => Some(id).filter(param).filter(|id| self.names.live(*id)),
            None => self.names.member(def, key).filter(|id| param(id)),
        }
    }

    /// The type of a parameter of a kind; None when it has none of that name.
    pub(crate) fn param(&self, kind: &KindRef, key: &str) -> Option<Type> {
        let traits = self.traits(kind)?;
        let own = match kind {
            KindRef::Builtin(k) => {
                let schema = self.schema(k);
                let specs = schema.map_or(&[][..], |s| &s.params);
                specs.iter().find(|p| &*p.name == key).map(|p| &p.ty)
            }
            KindRef::Defined(def) => {
                if let Some(id) = self.defined_param(*def, key) {
                    // A type that cannot be read is reported at the parameter.
                    return Some(self.param_type(id).unwrap_or(OPEN));
                }
                None
            }
        };
        let group = matches!(kind, KindRef::Builtin(k) if &**k == "group");
        let composed = group || matches!(kind, KindRef::Defined(_));
        let found = own
            .or_else(|| self.class_param(kind, key).map(|p| &p.ty))
            .cloned()
            .or_else(|| base_param(key).filter(|_| traits.physical))
            .or_else(|| {
                placement_param(key).filter(|_| !traits.hosted && (traits.physical || composed))
            })
            .or_else(|| match key {
                // "Every kind with a vertical extent accepts either `height` or `top`" (2.2). The extent of a floor, a
                // roof and a stair is given by other parameters.
                "height" | "top" if traits.physical && !traits.hosted && !group => {
                    let class = self.class_of(kind)?;
                    let own = matches!(&*class, "floor" | "roof" | "stair");
                    let ty = if key == "top" {
                        Type::Height
                    } else {
                        Type::Length
                    };
                    (!own).then_some(ty)
                }
                "in" if traits.hosted => Some(FACE),
                "at" if traits.hosted => Some(Type::Pos),
                "mirror" if composed => Some(words(&["none", "x", "y"])),
                _ => None,
            })?;
        // The keys of `materials` are the kind's roles (4.8).
        if key == "materials" && found == OPEN {
            let roles = self.roles(kind).into_iter();
            return Some(Type::Record(roles.map(|r| (r, Type::Material)).collect()));
        }
        Some(found)
    }

    fn roles(&self, kind: &KindRef) -> Vec<Sym> {
        match kind {
            KindRef::Builtin(k) => {
                let roles = self.schema(k).map_or(&[][..], |s| &s.roles);
                roles.iter().map(|r| r.name.clone()).collect()
            }
            KindRef::Defined(def) => {
                let mut roles = Vec::new();
                for (name, id) in self.names.members(*def) {
                    let r = self.names.get(id);
                    let given = r.and_then(|r| text_of(r, "role")).map(Sym::from);
                    if r.is_some_and(|r| matches!(r.kind, RecordKind::Block(_))) {
                        roles.push(name);
                        roles.extend(given);
                    }
                }
                roles
            }
        }
    }

    /// The names of the parameters of a kind that its schema or its definition states.
    pub(crate) fn param_names(&self, kind: &KindRef) -> Vec<Sym> {
        let specs = |p: &[ParamSpec]| p.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        let mut out = match kind {
            KindRef::Builtin(k) => self.schema(k).map_or(Vec::new(), |s| specs(&s.params)),
            KindRef::Defined(def) => {
                let params = self.names.children(Some(*def));
                let params = params.filter(|r| r.kind == RecordKind::Param);
                params.filter_map(|r| r.name.clone()).collect()
            }
        };
        let class = self.class_of(kind);
        if let Some(c) = class.and_then(|c| self.cat.class_params.get(&c)) {
            let more = specs(&c.params);
            out.extend(
                more.into_iter()
                    .filter(|p| !out.contains(p))
                    .collect::<Vec<_>>(),
            );
        }
        out
    }

    /// What the field `key` of a record holds.
    pub(crate) fn expected(&self, r: &Record, key: &str) -> Expected {
        use Expected::*;
        let none = || Is(words(&["none"]));
        match &r.kind {
            RecordKind::Let if key == keys::VALUE => Any,
            RecordKind::Let if key == keys::ARGS => Syntax,
            RecordKind::Param if key == keys::TYPE => Syntax,
            RecordKind::Param => {
                let ty = self.param_type(r.id);
                let plain = ty.as_ref().map(|t| match t {
                    Type::Or(t, _) => (**t).clone(),
                    t => t.clone(),
                });
                let whole = |t: Option<Type>| t.map_or(Unknown, Is);
                match key {
                    keys::DEFAULT => whole(ty),
                    keys::STEP => whole(plain),
                    keys::SOFT => whole(plain.map(|t| Type::Tuple(vec![t.clone(), t]))),
                    keys::CHOICES => whole(ty.map(list)),
                    keys::ANY | keys::HANDED => Is(Type::Bool),
                    keys::DOC => Is(Type::Text),
                    _ => NoParam,
                }
            }
            RecordKind::Define => match key {
                keys::CLASS | keys::HOST => Syntax,
                "void" | "motion" => none(),
                _ => NoParam,
            },
            RecordKind::For if key == keys::IN => Sequence,
            RecordKind::For if key == keys::VAR => Syntax,
            RecordKind::If | RecordKind::Require if key == keys::COND => Is(Type::Bool),
            RecordKind::Require if key == keys::MESSAGE => Is(Type::Text),
            RecordKind::Section(word) => match (&**word, key) {
                ("void", "profile") => Is(Type::Path),
                ("void", "depth") => Is(Type::Length),
                ("anchor", "at") | ("motion", "hinge") => Is(Type::Point),
                ("clearance", "shape") => Is(Type::Shape),
                ("motion", "leaf") => Is(Type::Block(None)),
                ("motion", "angle") => Is(Type::Angle),
                ("data", _) => Any,
                _ => NoParam,
            },
            RecordKind::Block(kind) | RecordKind::Defaults(kind) => {
                self.expected_param(r, kind, key)
            }
            RecordKind::Group => self.expected_param(r, &KindRef::Builtin("group".into()), key),
            _ => NoParam,
        }
    }

    fn expected_param(&self, r: &Record, kind: &KindRef, key: &str) -> Expected {
        if self.traits(kind).is_none() {
            return Expected::Unknown;
        }
        match self.param(kind, key) {
            None => Expected::NoParam,
            // "a position, or a position on the face named by `in`, `against` or a `from` face" (4.2)
            Some(Type::Point) if key == "at" && self.on_face(r) => Expected::Is(Type::Pos),
            Some(t) => Expected::Is(t),
        }
    }

    /// The block is placed relative to a face.
    fn on_face(&self, r: &Record) -> bool {
        let set = |k: &str| text_of(r, k).is_some();
        let face =
            |k: &str| set(k) && self.field_type(r.id, k) == Some(Type::Anchor(AnchorClass::Face));
        set("in") || set("against") || face("on") || face("from")
    }

    // ---- Declared types ----

    /// The type a `param` declares; None when it cannot be read.
    pub(crate) fn param_type(&self, id: RecordId) -> Option<Type> {
        self.memo(id, |c| {
            let text = text_of(c.names.get(id)?, keys::TYPE)?;
            let (source, diags) = parse_type(text);
            if !diags.is_empty() {
                return None;
            }
            c.read_type(&source.ty, id).ok()
        })
    }

    /// The type of a `type` production, whose record gives the scope of the kinds it names. An error is a code and a
    /// message.
    pub(crate) fn read_type(
        &self,
        ty: &TypeExpr,
        record: RecordId,
    ) -> Result<Type, (&'static str, String)> {
        let unknown = |name: &str| {
            let known = TYPES.iter().map(|(n, _)| *n);
            let near = nearest(name, known.chain(["List", "Block"]));
            let hint = near
                .first()
                .map(|n| format!("; did you mean `{n}`?"))
                .unwrap_or_default();
            (
                codes::E_NAME_UNKNOWN,
                format!("there is no type `{name}`{hint}"),
            )
        };
        match ty {
            TypeExpr::Name(name, arg) if &**name == "Block" => {
                let Some((kind, _)) = arg else {
                    return Ok(Type::Block(None));
                };
                match self.named_kind(kind, record) {
                    Some(k) => Ok(Type::Block(Some(k))),
                    None => Err((
                        codes::E_KIND_UNKNOWN,
                        "`Block(…)` takes the name of a kind".into(),
                    )),
                }
            }
            TypeExpr::Name(name, _) => match TYPES.iter().find(|(n, _)| *n == &**name) {
                Some((_, t)) => Ok(t.clone()),
                // One lower-case word is an enum of one, unless it is a misspelt type.
                None if name.starts_with(|c: char| c.is_ascii_uppercase())
                    || TYPES.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) =>
                {
                    Err(unknown(name))
                }
                None => Ok(Type::Enum(vec![name.clone()])),
            },
            TypeExpr::List(t) => Ok(list(self.read_type(t, record)?)),
            TypeExpr::Tuple(v) => {
                let items: Result<Vec<Type>, _> =
                    v.iter().map(|t| self.read_type(t, record)).collect();
                items.map(Type::Tuple)
            }
            TypeExpr::Either(v) => {
                let mut words = Vec::new();
                let mut of = None;
                for t in v {
                    match self.read_type(t, record)? {
                        Type::Enum(w) => words.extend(w),
                        t if of.is_none() => of = Some(t),
                        _ => {
                            let message = "a type is one type, or words, or one type and words";
                            return Err((codes::E_TYPE, message.into()));
                        }
                    }
                }
                Ok(match of {
                    Some(t) => Type::Or(Box::new(t), words),
                    None => Type::Enum(words),
                })
            }
            TypeExpr::Invalid(_) => Err((codes::E_EXPR_STORED, "this is no type".into())),
        }
    }

    /// The kind that `Block(kind)` and `kind(kind)` name.
    pub(crate) fn named_kind(&self, e: &Expr, record: RecordId) -> Option<KindRef> {
        let word = match &e.node {
            Node::Lit(Value::Word(w)) => w,
            Node::Ref(p) if p.steps.is_empty() => match &p.root {
                RefRoot::Missing(w) => w,
                RefRoot::Record(id) => {
                    let define = self.names.get(*id)?.kind == RecordKind::Define;
                    return define.then_some(KindRef::Defined(*id));
                }
                _ => return None,
            },
            _ => return None,
        };
        if let Some(id) = self.names.definition(Some(record), word) {
            return Some(KindRef::Defined(id));
        }
        let known = &**word == "group" || self.cat.kinds.contains_key(word);
        known.then(|| KindRef::Builtin(word.clone()))
    }

    // ---- Members ----

    /// "`a.b` on a block looks for a value, then an anchor, then a named child" (3.1 rule 4). Err holds the names that
    /// would have been found; it is empty when nothing is known of the block.
    pub(crate) fn block_member(
        &self,
        cx: &Cx,
        kind: &KindRef,
        block: Option<RecordId>,
        name: &str,
    ) -> Result<(At, Option<RecordId>), Vec<Sym>> {
        let plain = |t: Type| Ok((At::of(t), None));
        let Some(traits) = self.traits(kind) else {
            return Err(Vec::new());
        };
        let group = matches!(kind, KindRef::Builtin(k) if &**k == "group");
        // The members that are records.
        let body = match kind {
            KindRef::Defined(def) => Some(*def),
            _ => block.filter(|_| group),
        };
        if let Some(id) = body.and_then(|b| self.names.member(b, name)) {
            return Ok((self.record_at(cx, id), Some(id)));
        }
        if let Some(t) = self.param(kind, name) {
            return plain(resolved(&t));
        }
        let extent = traits.physical || group;
        let composed = group || matches!(kind, KindRef::Defined(_));
        let value = match name {
            "base" | "top" if extent => Some(Type::Elev),
            "height" if extent => Some(Type::Length),
            "bounds" if extent => Some(Type::Path),
            "width" | "depth" if composed => Some(Type::Length),
            "rough_width" | "rough_height" if traits.hosted => Some(Type::Length),
            "mirrored" if composed => Some(Type::Bool),
            _ => None,
        };
        let schema = match kind {
            KindRef::Builtin(k) => self.schema(k),
            KindRef::Defined(_) => None,
        };
        let output = schema.and_then(|s| s.outputs.iter().find(|o| &*o.name == name));
        if let Some(t) = output.map(|o| resolved(&o.ty)).or(value) {
            return plain(t);
        }
        let mut edges = false;
        for a in schema.map_or(&[][..], |s| &s.anchors) {
            match &a.name {
                AnchorName::Fixed(n) if &**n == name => return plain(Type::Anchor(a.class)),
                AnchorName::Indexed(n) if &**n == name => {
                    return plain(list(Type::Anchor(a.class)))
                }
                AnchorName::PerEdge => edges = true,
                _ => {}
            }
        }
        let standard = standard_anchor(name).filter(|_| extent);
        if let Some(t) = standard.or_else(|| (composed && side(name)).then_some(FACE)) {
            return plain(t);
        }
        let generated = schema.and_then(|s| s.generates.iter().find(|(k, _)| &**k == name));
        if let Some((_, k)) = generated {
            return plain(Type::Block(Some(k.clone())));
        }
        let known = block.filter(|_| edges).and_then(|b| self.edges_of(b, 0));
        if edges {
            if matches!(name, "start" | "end") {
                return plain(Type::Anchor(AnchorClass::Point));
            }
            let label = whole(name);
            let fits = match &known {
                Some(e) => e.labels.iter().any(|l| &**l == label),
                // Labels are an open set: this one is looked for when the field is evaluated (rule 3).
                None => true,
            };
            if fits || COMPASS.contains(&label) || index_name(name) {
                return plain(FACE);
            }
        }
        Err(match known {
            Some(e) => e.names(),
            None => self.member_names(kind, body),
        })
    }

    /// The names of the values, anchors and children of a kind.
    fn member_names(&self, kind: &KindRef, body: Option<RecordId>) -> Vec<Sym> {
        let mut out: Vec<Sym> = Vec::new();
        if let Some(b) = body {
            out.extend(self.names.members(b).into_iter().map(|(n, _)| n));
        }
        if let KindRef::Builtin(k) = kind {
            for a in self.schema(k).map_or(&[][..], |s| &s.anchors) {
                if let AnchorName::Fixed(n) | AnchorName::Indexed(n) = &a.name {
                    out.push(n.clone());
                }
            }
            if let Some(s) = self.schema(k) {
                out.extend(s.generates.iter().map(|(n, _)| n.clone()));
                out.extend(s.outputs.iter().map(|o| o.name.clone()));
            }
        }
        out.extend(self.param_names(kind).into_iter().filter(|n| &**n != "at"));
        let extent = self.traits(kind).is_some_and(|t| t.physical);
        if extent || body.is_some() {
            let standard = ["sw", "se", "ne", "nw", "center", "top_face", "base", "top"];
            out.extend(standard.map(Sym::from));
        }
        let mut seen = std::collections::BTreeSet::new();
        out.retain(|n| seen.insert(n.clone()));
        out
    }

    // ---- Edges ----

    /// The edges of the path a block follows or of the outline it has, when its source shows them.
    pub(crate) fn edges_of(&self, block: RecordId, depth: u32) -> Option<Edges> {
        let r = self.names.get(block).filter(|_| depth < 32)?;
        for key in ["along", "outline", "profile"] {
            if text_of(r, key).is_some() {
                return self.edges_in(&self.field_expr(block, key)?, depth + 1);
            }
        }
        if text_of(r, "from").is_some() && text_of(r, "to").is_some() {
            return Some(Edges {
                labels: Vec::new(),
                count: 1,
            });
        }
        // A roof takes the labels of the walls it stands on.
        let on = self.field_expr(block, "on")?;
        let Node::Ref(path) = &on.node else {
            return None;
        };
        let RefRoot::Record(id) = path.root else {
            return None;
        };
        let class = self.kind_of(r).and_then(|k| self.class_of(&k))?;
        let roof = &*class == "roof" && path.steps.is_empty();
        if roof {
            self.edges_of(id, depth + 1)
        } else {
            None
        }
    }

    fn edges_in(&self, path: &Expr, depth: u32) -> Option<Edges> {
        if depth >= 32 {
            return None;
        }
        match &path.node {
            Node::Call {
                callee: Callee::Builtin(f),
                args,
            } => match &**f {
                "rect" => Some(Edges::of(&["south", "east", "north", "west"])),
                "wing" => Some(Edges::of(&["near", "outer", "far"])),
                "poly" | "polyline" => {
                    if let [(None, one)] = args.as_slice() {
                        let Node::List(points) = &one.node else {
                            return None;
                        };
                        return Some(Edges {
                            labels: Vec::new(),
                            count: points.len().saturating_sub(usize::from(&**f == "polyline")),
                        });
                    }
                    let edges = args.len().saturating_sub(usize::from(&**f == "polyline"));
                    let labels = args.iter().take(edges).filter_map(|(l, _)| l.clone());
                    Some(Edges {
                        labels: labels.collect(),
                        count: edges,
                    })
                }
                _ => None,
            },
            Node::Method { recv, name, args } => match &**name {
                "offset" | "inset" | "moved" | "turned" | "mirrored" | "reversed"
                | "with_holes" => self.edges_in(recv, depth + 1),
                "edge" | "edges" => {
                    let label = |(l, a): &(Option<Sym>, Expr)| match &a.node {
                        Node::Lit(Value::Word(w)) if l.is_none() => Some(w.clone()),
                        _ => None,
                    };
                    let labels: Vec<Sym> = args.iter().filter_map(label).collect();
                    let count = labels.len();
                    Some(Edges { labels, count })
                }
                _ => None,
            },
            Node::Ref(p) => {
                let RefRoot::Record(id) = p.root else {
                    return None;
                };
                let r = self.names.get(id)?;
                match (&r.kind, p.steps.as_slice()) {
                    (RecordKind::Let, []) => {
                        self.edges_in(&self.field_expr(id, keys::VALUE)?, depth + 1)
                    }
                    (RecordKind::Block(_), [Step::Member(m)])
                        if matches!(&**m, "outline" | "path" | "profile" | "along") =>
                    {
                        self.edges_of(id, depth + 1)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The resolved expression of a stored field, without its diagnostics.
    pub(crate) fn field_expr(&self, record: RecordId, key: &str) -> Option<Expr> {
        let r = self.names.get(record)?;
        let (e, diags) = parse_expr(text_of(r, key)?);
        if !diags.is_empty() {
            return None;
        }
        Some(self.resolved_quietly(&e, record, key))
    }
}

/// The types an author may write (9.2), by name, without `List` and `Block`, which have arguments.
const TYPES: &[(&str, Type)] = &[
    ("Number", Type::Number),
    ("Int", Type::Int),
    ("Bool", Type::Bool),
    ("Text", Type::Text),
    ("Color", Type::Color),
    ("Length", Type::Length),
    ("Area", Type::Area),
    ("Angle", Type::Angle),
    ("Slope", Type::Slope),
    ("Percent", Type::Percent),
    ("Elev", Type::Elev),
    ("Height", Type::Height),
    ("Dir", Type::Dir),
    ("Point", Type::Point),
    ("Path", Type::Path),
    ("Pos", Type::Pos),
    ("Shape", Type::Shape),
    ("Material", Type::Material),
    ("Level", Type::Level),
    ("Label", Type::Label),
    ("Face", Type::Anchor(AnchorClass::Face)),
    ("Asset", Type::Asset),
];

/// `f(x)[i]` read as a method.
pub(crate) fn is_index(name: &str) -> bool {
    name == INDEX_METHOD
}
