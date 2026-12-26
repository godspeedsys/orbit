//! The builder example of section 9.9, kept compiling. It is not run until `Builder::finish`, the engine and the checker
//! have bodies: it then becomes a test.
#![allow(dead_code, unused_variables)]

use orbit_core::build::*;
use orbit_core::diag::Diag;

fn starter_house() -> Result<(), Vec<Diag>> {
    let mut b = Builder::new();
    b.block("document")
        .set("units", "metric")
        .set("rules", "irc")
        .set("catalog", 1);
    let ground = b.block("level").name("ground").at(m(0.0)).id();
    let loft = b.block("level").name("loft").at(m(2.7)).id();
    let shell = b
        .block("wall")
        .name("shell")
        .on(ground)
        .along(rect(m(8.0), m(6.0)))
        .set("top", elev(loft) + cm(90.0))
        .id();
    b.block("floor").name("slab").on(ground);
    b.block("floor").name("deck").on(loft);
    let attic = b
        .block("roof")
        .name("attic")
        .on(shell)
        .set("shape", word("gable"))
        .set("pitch", ratio(9, 12))
        .set("overhang", cm(45.0))
        .id();
    b.block("door")
        .name("front")
        .in_(face(shell, "south"))
        .at(center());
    b.block("window")
        .in_(face(shell, "west"))
        .at(center())
        .set("sill", elev(loft) + cm(90.0))
        .set("width", cm(90.0));
    b.block("skylight")
        .in_(face(attic, "south"))
        .at(tuple([m(5.5).into(), pct(55.0)]));
    b.block("stair")
        .name("up")
        .from_to(ground, loft)
        .at(vec2(m(2.0), m(3.0)))
        .facing(word("east"));
    // Any expression can also be given as source text:
    b.block("window")
        .in_(face(shell, "north"))
        .at(center())
        .set("width", "1.8m");

    let doc: Document = b.finish()?; // the same static checks as a text import
    let catalog = Catalog::builtin(1); // Arc<Catalog>
    let model = Model::evaluate(&doc, &catalog);
    let report = orbit_check::check(&model.prove(&[]));
    Ok(())
}
