//! Values as short texts, so that a table of expressions can state what each has to give.

use orbit_core::ids::InstId;
use orbit_core::kernel::Solid;
use orbit_core::num::{Frame, V2, V3};
use orbit_core::value::{FacePos, Path2, Selector, TextPart, Value};

/// A number with at most nine decimals, and without a negative zero.
pub fn num(x: f64) -> String {
    let r = (x * 1e9).round() / 1e9;
    format!("{}", if r == 0.0 { 0.0 } else { r })
}

fn v2(p: V2) -> String {
    format!("({}, {})", num(p.x), num(p.y))
}

fn v3(p: V3) -> String {
    format!("({}, {}, {})", num(p.x), num(p.y), num(p.z))
}

pub fn path(p: &Path2) -> String {
    let mut out = String::from(if p.closed { "closed" } else { "open" });
    for (i, v) in p.pts.iter().enumerate() {
        out.push(' ');
        if let Some(Some(l)) = p.labels.get(i) {
            out += &format!("{l}:");
        }
        out += &v2(*v);
        if p.fixed.get(i) == Some(&true) {
            out.push('!');
        }
    }
    for h in &p.holes {
        let ring: Vec<String> = h.iter().map(|v| v2(*v)).collect();
        out += &format!(" hole {}", ring.join(" "));
    }
    out
}

fn pos(p: &FacePos) -> String {
    match p {
        FacePos::Center => "center".into(),
        FacePos::At(d) => format!("at {}", num(*d)),
        FacePos::Left(d) => format!("left {}", num(*d)),
        FacePos::Right(d) => format!("right {}", num(*d)),
        FacePos::Start(d) => format!("start {}", num(*d)),
        FacePos::End(d) => format!("end {}", num(*d)),
        FacePos::From(p, d) => format!("from {} {}", v3(*p), num(*d)),
        FacePos::Spread(i, n) => format!("spread {i} {n}"),
        FacePos::Bay(i) => format!("bay {i}"),
        FacePos::Offset(p, d) => format!("{} + {}", pos(p), num(*d)),
        FacePos::Uv(p, v, share) => format!("{} | {}{}", pos(p), num(*v), if *share { " of the height" } else { "" }),
    }
}

fn selector(s: &Selector, name: &dyn Fn(InstId) -> String) -> String {
    let of = |s: &Selector| selector(s, name);
    match s {
        Selector::All => "all".into(),
        Selector::Kind(k) => format!("kind {k:?}").replace("Builtin(\"", "").replace("\")", ""),
        Selector::Class(c) => format!("class {c}"),
        Selector::Tag(t) => format!("tag {t}"),
        Selector::Storey(i) => format!("storey {}", name(*i)),
        Selector::Block(i) => format!("block {}", name(*i)),
        Selector::Not(s) => format!("not {}", of(s)),
        Selector::And(a, b) => format!("({} and {})", of(a), of(b)),
        Selector::Or(a, b) => format!("({} or {})", of(a), of(b)),
    }
}

/// The kind and the size of a value. A shape is measured: its volume and its bounds.
pub fn show(v: &Value, name: &dyn Fn(InstId) -> String) -> String {
    let all = |v: &[Value]| v.iter().map(|v| show(v, name)).collect::<Vec<_>>().join(", ");
    match v {
        Value::Number(x) => num(*x),
        Value::Int(x) => format!("int {x}"),
        Value::Bool(x) => x.to_string(),
        Value::Color([r, g, b, a]) => format!("#{r:02X}{g:02X}{b:02X}{a:02X}"),
        Value::Text(t) => {
            let piece = |p: &TextPart| match p {
                TextPart::Lit(s) => format!("'{s}'"),
                TextPart::Length(x) => format!("{{{} m}}", num(*x)),
                TextPart::Area(x) => format!("{{{} m2}}", num(*x)),
                TextPart::Elev(x) => format!("{{elev {}}}", num(*x)),
                TextPart::Slope(x) => format!("{{slope {}}}", num(*x)),
            };
            t.iter().map(piece).collect::<Vec<_>>().join("+")
        }
        Value::Percent(x) => format!("{}%", num(x * 100.0)),
        Value::Ratio(a, b) => format!("{}:{}", num(*a), num(*b)),
        Value::Length(x) => format!("{} m", num(*x)),
        Value::Area(x) => format!("{} m2", num(*x)),
        Value::Elev(x) => format!("elev {}", num(*x)),
        Value::Angle(x) => format!("{} deg", num(x.to_degrees())),
        Value::Slope(x) => format!("slope {}", num(*x)),
        Value::Scale(x) => format!("scale 1:{}", num(1.0 / x)),
        Value::Vec(v, 2) => v2(v.xy()),
        Value::Vec(v, _) => v3(*v),
        Value::Point(p) => format!("@{}", v3(*p)),
        Value::Path(p) => path(p),
        Value::Plane(p) => format!("plane {} {}", v3(p.n), num(p.d)),
        Value::Shape(s) => match Solid::from_shape(s, &Frame::WORLD) {
            Ok(s) => {
                let points: Vec<V3> = s.cells.iter().flat_map(|c| c.verts.iter().map(|v| v.to_v3())).collect();
                let b = orbit_core::num::Aabb::from_points(points);
                let r = |x: f64| num((x * 1e4).round() / 1e4);
                let corner = |p: V3| format!("({}, {}, {})", r(p.x), r(p.y), r(p.z));
                format!("{} m3 in {} to {}", r(s.volume()), corner(b.min), corner(b.max))
            }
            Err(e) => format!("no shape: {e}"),
        },
        Value::Pos(p) => pos(p),
        Value::Asset(a) => a.to_string(),
        Value::Word(w) => format!("`{w}`"),
        Value::Block(b) => format!("block {}", name(*b)),
        Value::Anchor(a) => format!("{}.{}", name(a.owner), a.name),
        Value::Material(m) => format!("material {:032x}", m.0),
        Value::Selector(s) => selector(s, name),
        Value::List(v) => format!("[{}]", all(v)),
        Value::Tuple(v) => format!("({})", all(v)),
        Value::Record(r) => {
            let cells: Vec<String> = r.iter().map(|(k, v)| format!("{k}: {}", show(v, name))).collect();
            format!("{{{}}}", cells.join(", "))
        }
        Value::Range(a, b) => format!("{a}..{b}"),
    }
}
