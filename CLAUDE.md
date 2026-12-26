# Orbit CAD — Development Guide

## Status: block-based rewrite in progress (paused after wave 2)

Orbit is being rewritten from scratch as a block-based parametric modeller: every element (wall, door, roof, stair, level, sheet) is a **block** with typed parameters, placed by relations (`on`, `in`, `against`, `at`), evaluated by a memoised query engine, checked by an independent proof checker, and drawn as working drawings in metric and imperial.

- **Design:** `docs/ARCHITECTURE.md`. Read the section for whatever you touch.
- **Errata:** `docs/ARCHITECTURE-ERRATA.md` lists, by section, where the code deliberately differs from the design. **Where they differ, the errata win.**
- **Where the work stopped and what is next:** `docs/REWRITE-STATUS.md` (per package: not done, and what the next engineer needs).
- **Superseded documents** (kept until the rewrite lands): `ARCHITECTURE_REVIEW.md`, `ORB-FORMAT-SPEC.md`, `ORBIT-INTENT-LANGUAGE.md`, `TODO.md`, `docs/scripting-migration-plan.md`.
- **Old program:** the top-level `src/` directory is the previous implementation (room-level OIL, BSP layout, box geometry). It is no longer compiled and is kept only as reference; delete it when the first acceptance model runs.

### What exists

Built as pure, tested libraries, merged and green:

| Area | Where |
|---|---|
| Numeric lattice, ids, units (metric, feet-inches-fractions), class table, rule registry, drawing IR, proof bundle types | `crates/orbit-base` |
| Geometry kernel: convex cells, plane split, solids, 2D regions, sliver rule, skin | `crates/orbit-core/src/kernel` |
| Language: lexer, parser, printer, name resolution, type checking, merging text import, in-place patch, fixes, schema card; Rust builder | `crates/orbit-core/src/lang`, `src/build` |
| Documents: records, operations, total `apply`, undo, canonical encoding; sync replica and in-memory hub | `crates/orbit-core/src/doc`, `src/sync` |
| Evaluation engine: query table, incremental re-evaluation, cycles, placement, vertical rule, caps, claims, bodies, definitions (instances) | `crates/orbit-core/src/eval` |
| Kinds bound to the engine: `document`, `level`, `group`, `material`, `box`, `extrude`, `solid` | `crates/orbit-core/src/kinds/base.rs`, `solids.rs` |
| Roofs, stairs, walls, openings, glazing, parapets, railings, floors, plan solver, site, structure: layouts and solids as pure functions | `crates/orbit-core/src/kinds/*` |
| Prover (model to proof bundle) | `crates/orbit-core/src/prove` |
| Drawings: section cuts, hidden lines, plan conventions, dimensions, schedules, sheets, SVG writer | `crates/orbit-core/src/draw` |
| Independent checker (shares no code with the core) | `crates/orbit-check` |
| `.orb` store (SQLite), crash-safe commits | `crates/orbit-store` |
| Renderer drawing a `Scene`, headless PNG, window, CLI argument parsing | `crates/orbit-app` |

### What does not exist yet

- **The building kinds are not bound to the engine.** The `register` functions for walls, openings, glazing, roofs, stairs, floors, site and structure are empty, so a model that uses them does not evaluate. `crates/orbit-core/src/kinds/mod.rs` has the guide for writing and registering a kind.
- **No acceptance model runs.** `models/starter.oil`, `models/tudor.oil` and `models/fallingwater.oil` parse; none evaluates, proves or draws end to end.
- **The CLI is mostly unwired.** `orbit demo-scene` works; `view`, `render`, `prove`, `check`, `draw`, `import` and the editing commands parse their arguments and exit with "not available yet".
- Definition sections (`void`, `symbol`, `anchor`, `clearance`), annotation kinds, `Model::drawing`, `Model::sheets`, the PDF writer, obligation D1, mirroring, spiral stairs and a live Convex backend.

### Next steps

1. Bind each kind package to the engine (walls and openings, floors and plan, roofs, stairs, site and structure), then definitions and annotation kinds.
2. Fill `Model.proof`, run the prover and checker on evaluated models, wire the CLI.
3. Acceptance, in order: `models/starter.oil`, `models/tudor.oil` (compare with `reference/tudor/`), `models/fallingwater.oil`. Each must be accepted by `orbit prove`, produce drawing sets in metric and imperial, and pass screenshot QA. Then sync on real `.orb` files.

## Building and testing

```bash
cargo build --workspace
cargo test --workspace          # about 3,250 tests, a few minutes
cargo run -- demo-scene --out /tmp/orbit-demo   # renders the renderer's hand-built test scene
```

- Long sweeps are `#[ignore]`d; run them with `cargo test --workspace -- --ignored`. `ORBIT_KERNEL_CASES` and `ATTACK_CASES` raise the case counts of the random kernel tests.
- A few kernel property tests draw fresh random seeds and have known rare failures (see `docs/REWRITE-STATUS.md`); rerun before assuming a regression. Two reproductions of open kernel defects are in `tests/known-defects/`.
- Tests named `attack*` were written by independent reviewers to break a package. Keep them as regression tests.

## Conventions

- Z is up; X is plan east, Y plan north. Metres and radians, `f64` in the core, `f32` only in the GPU scene.
- `orbit-base`, `orbit-core`, `orbit-check` and `orbit-store`: no `unsafe`; no `unwrap`, `expect`, `panic!` or unchecked indexing on input data outside tests.
- Determinism: no iteration over `HashMap` or `HashSet`, no clocks or randomness outside tests, `libm` for transcendental functions. The same document must give byte-identical models, scenes, proofs and drawings.
- `orbit-check` must never depend on `orbit-core`; it re-derives what it trusts.
- Lengths in messages and drawings go through `orbit_base::units`.
- Expected values in tests come from first principles, not from running the code and pasting its output.

## Viewer

| Key | Action |
|-----|--------|
| **E** | Cycle view modes: Solid → Solid + Edges → Edges only |
| **Escape** | Close window |
| Mouse drag | Orbit camera |
| Scroll | Zoom in/out |

Edges are real line edges from the scene's outlines. The viewer no longer kills other `orbit` processes; one viewer per file is enforced by a lock file.

## Screenshot QA

Render the four QA views (front, gable, rear, above) plus an edges view of each acceptance model at every milestone. All views must look right — a defect visible from one angle is still a defect. Screenshots judge appearance; correctness is the checker's job.

**IMPORTANT: Do NOT delete screenshots unless explicitly asked by the user.** The `screenshots/` archive is a visual progress log. Old screenshots are valuable for comparing before/after.

Screenshots are exported in **Solid mode** for consistent QA baselines, regardless of the current interactive view mode. Renders made while developing or testing go to a temporary directory, not into `screenshots/`.
