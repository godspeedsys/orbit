//! Work package: foundation. The built-in kind table (2.3, 12.3).
//!
//! Written by hand from the catalogue of section 8 for now. It is to be generated from the kind schemas by
//! `orbit schema --json`, with CI failing when it is stale; the generator replaces this file whole.

/// What the checker holds a built-in kind to, whatever the bundle's row of it says.
#[derive(Clone, Copy, Debug)]
pub struct Builtin {
    pub name: &'static str,
    pub class: &'static str,
    pub physical: bool,
    pub may_be_empty: bool,
}

const fn solid(name: &'static str, class: &'static str) -> Builtin {
    Builtin {
        name,
        class,
        physical: true,
        may_be_empty: false,
    }
}

const fn hollow(name: &'static str, class: &'static str) -> Builtin {
    Builtin {
        name,
        class,
        physical: false,
        may_be_empty: true,
    }
}

const fn optional(name: &'static str, class: &'static str) -> Builtin {
    Builtin {
        name,
        class,
        physical: true,
        may_be_empty: true,
    }
}

/// The kinds of sections 8.2 to 8.5 that have a class of 8.6.
pub const KINDS: [Builtin; 24] = [
    solid("wall", "wall"),
    solid("floor", "floor"),
    solid("parapet", "wall"),
    solid("roof", "roof"),
    solid("dormer", "roof"),
    solid("door", "door"),
    solid("window", "window"),
    hollow("opening", "opening"),
    solid("skylight", "skylight"),
    solid("stair", "stair"),
    // One beside a wall, or with `railing: none`, has nothing to build (7.7).
    optional("stair_rail", "railing"),
    optional("railing", "railing"),
    solid("chimney", "object"),
    solid("column", "object"),
    solid("beam", "object"),
    solid("glazing", "glazing"),
    solid("box", "object"),
    solid("extrude", "object"),
    solid("solid", "object"),
    solid("terrain", "site"),
    solid("water", "site"),
    hollow("lot", "site"),
    hollow("space", "space"),
    hollow("boundary", "annotation"),
];

pub fn builtin(name: &str) -> Option<&'static Builtin> {
    KINDS.iter().find(|k| k.name == name)
}

/// Whether a kind may rightly have an instance without cells. A defined kind gets the row of its class (12.3).
pub fn may_be_empty(name: &str, class: &str) -> bool {
    builtin(name).map_or(class == "railing", |k| k.may_be_empty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_base::class::class_table;
    use std::collections::BTreeSet;

    #[test]
    fn every_kind_has_one_row_and_a_known_class() {
        let classes = class_table();
        let names: BTreeSet<&str> = KINDS.iter().map(|k| k.name).collect();
        assert_eq!(names.len(), KINDS.len());
        for k in KINDS {
            assert!(classes.iter().any(|c| &*c.name == k.class), "{}", k.name);
        }
        assert!(may_be_empty("stair_rail", "railing") && may_be_empty("my_rail", "railing"));
        assert!(!may_be_empty("wall", "wall") && !may_be_empty("bookcase", "object"));
    }
}
