//! "A kind's value names, anchor names and generated child keys form one namespace, checked when the catalogue is built" (3.1
//! rule 4), and what else `Catalog::mistakes` looks at.

mod engine_common;
use engine_common::toys::{output, param, schema};

use std::sync::Arc;

use orbit_core::eval::{Anchor, Cx, Eval};
use orbit_core::ids::{KindRef, Sym};
use orbit_core::kinds::{
    AnchorClass, AnchorName, AnchorSpec, BlockKind, Catalog, DefaultSpec, Envelope, KindSchema, OutputGroup,
};
use orbit_core::num::Rect2;
use orbit_core::types::Type;
use orbit_core::value::Value;

struct Bare(KindSchema);

impl BlockKind for Bare {
    fn schema(&self) -> &KindSchema {
        &self.0
    }
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(vec![])
    }
    fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2::EMPTY)
    }
    fn anchors(&self, _: &mut Cx) -> Eval<Vec<Sym>> {
        Ok(vec![])
    }
    fn anchor(&self, cx: &mut Cx, _: &str) -> Eval<Anchor> {
        Err(cx.block(orbit_core::diag::codes::E_ANCHOR, "none".into()))
    }
    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        Ok(Envelope::default())
    }
}

#[test]
fn the_mistakes_of_a_schema() {
    let length = |name: &str| param(name, Type::Length, DefaultSpec::Auto);
    let start = || schema("thing", vec![length("reach")]);
    let fixed = |name: &str| AnchorSpec { name: AnchorName::Fixed(name.into()), class: AnchorClass::Face, doc: "".into() };
    let of = |change: &dyn Fn(&mut KindSchema)| {
        let mut cat = Arc::try_unwrap(Catalog::builtin(1)).ok().unwrap();
        let mut s = start();
        change(&mut s);
        cat.kinds.insert("thing".into(), Arc::new(Bare(s)));
        cat.mistakes()
    };
    let none: [&str; 0] = [];
    assert_eq!(of(&|_| ()), none);
    // The resolved value of a parameter has the name of the parameter.
    assert_eq!(of(&|s| s.outputs = vec![output("reach", Type::Length, 0, 1)]), none);
    // A kind may state a parameter of its class itself.
    assert_eq!(of(&|s| (s.class, s.params) = ("window".into(), vec![length("width")])), none);
    for (change, said) in [
        (&(|s: &mut KindSchema| s.name = "other".into()) as &dyn Fn(&mut KindSchema), "its schema calls it `other`"),
        (&|s| s.class = "thingummy".into(), "there is no class `thingummy`"),
        (&|s| s.params.push(length("reach")), "two parameters are called `reach`"),
        (&|s| s.outputs = vec![output("a", Type::Int, 0, 1), output("a", Type::Int, 1, 1)], "two outputs are called `a`"),
        (&|s| s.outputs = vec![output("a", Type::Int, 0, 3)], "the output `a` is of stage 3, and there are 1, 2 and 5"),
        (
            &|s| s.outputs = vec![output("a", Type::Int, 0, 1), output("b", Type::Int, 0, 2)],
            "the outputs of group 0 are of more than one stage",
        ),
        (&|s| s.anchors = vec![fixed("reach")], "`reach` is among its parameters and among its anchors"),
        (
            &|s| (s.anchors, s.generates) = (vec![fixed("a")], vec![("a".into(), KindRef::Builtin("box".into()))]),
            "`a` is among its anchors and among its generated blocks",
        ),
        (
            &|s| s.generates = vec![("a".into(), KindRef::Builtin("sprocket".into()))],
            "it generates `a`, whose kind is not in the catalogue",
        ),
        (&|s| s.auto_top = Some("head".into()), "its automatic top `head` is none of its parameters"),
        (&|s| s.roles.clear(), "it has a body and no role for its cells"),
    ] {
        assert_eq!(of(change), [format!("`thing`: {said}")]);
    }
}

/// The kinds of the tests are held to the same.
#[test]
fn the_kinds_of_the_tests_have_no_mistakes() {
    assert_eq!(engine_common::house::house().mistakes(), Vec::<String>::new());
}
