//! Work package: foundation. Implements the checker's half of the class table: 2.3 (`ClassSpec`, `Expect`) and the rows
//! of 8.6. The parameters of a class are the core's (`ClassParams`).

use serde::{Deserialize, Serialize};

use crate::bundle::ObligationClass;
use crate::ids::Sym;
use crate::units::LenLit;

/// A class is one row of a table (8.6). The checker reads this half from orbit-base.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassSpec {
    pub name: Sym,
    /// host classes whose faces a kind of this class is placed `in`; empty: free-standing
    pub hosts_in: Vec<Sym>,
    /// roles a kind of the class must provide (a door: `frame`, `leaf`)
    pub roles: Vec<Sym>,
    /// host required beyond the void's left, right, bottom, top edge on a slab host (12.3 H1)
    pub margins: [LenLit; 4],
    /// the widest gap allowed between a guest and a side of its void (12.3)
    pub fill: LenLit,
    /// schedule mark prefix: D, W, S, G
    pub mark: Option<Sym>,
    /// default schedule name and columns (13.8)
    pub schedule: Option<(Sym, Vec<Sym>)>,
    /// plan convention of 13.5: door | window | skylight | stair | run | rail | none
    pub symbol: Sym,
    pub expects: Vec<Expect>,
}

/// Owed when every listed fact has that value
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expect {
    pub class: ObligationClass,
    pub when: Vec<(Sym, Sym)>,
}

fn syms(words: &[&str]) -> Vec<Sym> {
    words.iter().map(|w| Sym::from(*w)).collect()
}

fn expect(class: ObligationClass, when: &[(&str, &str)]) -> Expect {
    Expect {
        class,
        when: when
            .iter()
            .map(|(k, v)| (Sym::from(*k), Sym::from(*v)))
            .collect(),
    }
}

/// A row that owes, hosts and lists nothing.
fn row(name: &str, symbol: &str) -> ClassSpec {
    ClassSpec {
        name: name.into(),
        hosts_in: Vec::new(),
        roles: Vec::new(),
        margins: [LenLit::ZERO; 4],
        fill: LenLit::ZERO,
        mark: None,
        schedule: None,
        symbol: symbol.into(),
        expects: Vec::new(),
    }
}

/// The class table of 8.6, in the order it is printed there.
///
/// `margins` are left, right, bottom, top. A `fill` of zero means the class has none, so its guests owe no fill test
/// (12.3). `expects` holds what the class adds to the general obligations (G1 to G5, C1, C2, S1, E1) on the strength of
/// an instance's facts alone. What depends on other rows of the bundle is not listed, because the checker finds it
/// there: F3 for each member in the `over` list of a roof row (a roof on masses alone owes none, 6.10), L1 for each
/// `clearance` of a `fixture`, D1 for each dimension on an issued sheet, and the profile, which `InstFacts.rules` holds
/// and `rules: none` waives.
pub fn class_table() -> Vec<ClassSpec> {
    use ObligationClass::*;
    let fifty = LenLit::mm(50);
    let hundred = LenLit::mm(100);
    let five = LenLit::mm(5);
    // "When it has a hinged leaf": the evaluator states the fact `motion`, `hinged` or `none`, for every door.
    let hinged = [("motion", "hinged")];
    vec![
        row("wall", "none"),
        ClassSpec {
            mark: Some("G".into()),
            schedule: Some((
                "glazing".into(),
                syms(&["mark", "length", "height", "bays", "area"]),
            )),
            ..row("glazing", "run")
        },
        ClassSpec {
            expects: vec![expect(R1, &[])],
            ..row("floor", "none")
        },
        ClassSpec {
            expects: vec![expect(F1, &[]), expect(F2, &[("enclosed", "true")])],
            ..row("roof", "none")
        },
        ClassSpec {
            hosts_in: syms(&["wall", "glazing"]),
            roles: syms(&["frame", "leaf"]),
            margins: [fifty, fifty, LenLit::ZERO, fifty],
            fill: five,
            mark: Some("D".into()),
            schedule: Some((
                "doors".into(),
                syms(&[
                    "mark",
                    "width",
                    "height",
                    "rough_width",
                    "rough_height",
                    "sill",
                    "head",
                    "level",
                    "host",
                ]),
            )),
            expects: vec![expect(H1, &[]), expect(L1, &hinged), expect(R1, &hinged)],
            ..row("door", "door")
        },
        ClassSpec {
            hosts_in: syms(&["wall", "glazing"]),
            roles: syms(&["frame"]),
            margins: [fifty; 4],
            fill: five,
            mark: Some("W".into()),
            schedule: Some((
                "windows".into(),
                syms(&["mark", "width", "height", "sill", "head", "level", "host"]),
            )),
            expects: vec![expect(H1, &[])],
            ..row("window", "window")
        },
        ClassSpec {
            hosts_in: syms(&["roof"]),
            roles: syms(&["frame"]),
            margins: [hundred; 4],
            fill: five,
            mark: Some("S".into()),
            schedule: Some((
                "skylights".into(),
                syms(&["mark", "width", "height", "host"]),
            )),
            expects: vec![expect(H1, &[])],
            ..row("skylight", "skylight")
        },
        ClassSpec {
            hosts_in: syms(&["wall", "glazing", "floor", "roof"]),
            expects: vec![expect(H1, &[])],
            ..row("opening", "none")
        },
        ClassSpec {
            roles: syms(&["tread"]),
            schedule: Some((
                "stairs".into(),
                syms(&["name", "rise", "risers", "riser", "going", "width"]),
            )),
            expects: vec![expect(L1, &[]), expect(R1, &[]), expect(S1, &[])],
            ..row("stair", "stair")
        },
        ClassSpec {
            roles: syms(&["rail"]),
            expects: vec![expect(S1, &[])],
            ..row("railing", "rail")
        },
        row("object", "none"),
        ClassSpec {
            schedule: Some((
                "fixtures".into(),
                syms(&["name", "kind", "width", "depth", "height", "level"]),
            )),
            ..row("fixture", "none")
        },
        row("divider", "none"),
        row("symbol", "none"),
        row("site", "none"),
        ClassSpec {
            schedule: Some((
                "spaces".into(),
                syms(&["name", "level", "area", "perimeter"]),
            )),
            ..row("space", "none")
        },
        row("annotation", "none"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_the_rows_of_8_6() {
        let table = class_table();
        let names: Vec<&str> = table.iter().map(|c| &*c.name).collect();
        assert_eq!(
            names,
            [
                "wall",
                "glazing",
                "floor",
                "roof",
                "door",
                "window",
                "skylight",
                "opening",
                "stair",
                "railing",
                "object",
                "fixture",
                "divider",
                "symbol",
                "site",
                "space",
                "annotation"
            ]
        );
        for c in &table {
            assert!(
                c.hosts_in.iter().all(|h| names.contains(&&**h)),
                "{} is hosted in an unknown class",
                c.name
            );
        }
        let door = &table[4];
        assert_eq!(door.margins.map(|m| m.metres()), [0.05, 0.05, 0.0, 0.05]);
        assert_eq!(door.fill.metres(), 0.005);
    }
}
