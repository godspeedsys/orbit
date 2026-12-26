//! Work package: Verification. Implements S1: every connected component is supported (12.5). Connectivity only: whether a
//! cantilever is strong enough is outside the system.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::T_VTX;

use crate::bounds::Fail;
use crate::contacts::{touch, Table};
use crate::index::Index;
use crate::report::Meetings;
use crate::skin::Groups;

/// What a component is to the ones that rest on it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ground {
    /// terrain, or in a model without any a component that reaches down to the ground
    Root,
    /// neither a root nor a support
    Water,
    Plain,
}

/// The components of every body, each named by its lowest cell.
struct Graph {
    groups: Vec<Groups>,
}

impl Graph {
    fn new(ix: &Index, meet: &Meetings) -> Graph {
        let mut groups: Vec<Groups> = ix
            .bodies
            .iter()
            .map(|b| Groups((0..b.cells.len()).collect()))
            .collect();
        for (body, list) in &meet.within {
            for (a, b, _) in list {
                if let (CellAddr::Body(_, i), CellAddr::Body(_, j)) = (a, b) {
                    if touch(ix, *a, *b).is_some_and(|p| p.holds()) {
                        if let Some(g) = groups.get_mut(*body) {
                            g.join(*i as usize, *j as usize);
                        }
                    }
                }
            }
        }
        Graph { groups }
    }

    fn component(&self, a: CellAddr) -> Option<CompRef> {
        let CellAddr::Body(body, cell) = a else {
            return None;
        };
        let root = self.groups.get(body as usize)?.root(cell as usize);
        Some(CompRef(body, root as u32))
    }

    /// The components of one body with their cells.
    fn of_body(&self, body: usize) -> BTreeMap<CompRef, Vec<usize>> {
        let mut out: BTreeMap<CompRef, Vec<usize>> = BTreeMap::new();
        if let Some(g) = self.groups.get(body) {
            for i in 0..g.0.len() {
                out.entry(CompRef(body as u32, g.root(i) as u32))
                    .or_default()
                    .push(i);
            }
        }
        out
    }
}

/// The nearest instance of class `site` among an instance and its ancestors: terrain, or water.
fn site(ix: &Index, inst: InstId) -> Option<Ground> {
    let mut at = Some(inst);
    // Validation has established that the chain of parents ends.
    while let Some(i) = at {
        if ix.class(i) == "site" {
            let water = ix.kind(i).is_some_and(|k| &*k.name == "water");
            return Some(if water { Ground::Water } else { Ground::Root });
        }
        at = ix.inst(i).and_then(|r| r.parent);
    }
    None
}

/// What some cells that hang together are, by the tags of all of them: ground if any is terrain, water if all are.
fn standing<'a>(ix: &Index, cells: impl Iterator<Item = &'a CellRow>) -> Ground {
    let mut all_water = true;
    for c in cells {
        match site(ix, c.inst) {
            Some(Ground::Root) => return Ground::Root,
            Some(Ground::Water) => {}
            _ => all_water = false,
        }
    }
    if all_water {
        Ground::Water
    } else {
        Ground::Plain
    }
}

/// Whether a body owes S1: it has a cell that is of no site block, or no cell at all. The tags of the cells decide, which
/// are trusted (12.2), and not the `id` or the `members` the body's row states for itself, which are the kernel's word.
pub fn owes(ix: &Index, body: &BodyRow) -> bool {
    let mut cells = body.shell.iter().chain(&body.cells).peekable();
    cells.peek().is_none() || cells.any(|c| site(ix, c.inst).is_none())
}

type Edge = (CompRef, CompRef);

/// Everything that a chain of contacts joins to a root. Water passes nothing on.
fn reached(ground: &BTreeMap<CompRef, Ground>, edges: &[Edge]) -> BTreeSet<CompRef> {
    let mut next: BTreeMap<CompRef, Vec<CompRef>> = BTreeMap::new();
    for (a, b) in edges {
        next.entry(*a).or_default().push(*b);
        next.entry(*b).or_default().push(*a);
    }
    let mut todo: Vec<CompRef> = ground
        .iter()
        .filter(|(_, g)| **g == Ground::Root)
        .map(|(c, _)| *c)
        .collect();
    let mut seen: BTreeSet<CompRef> = todo.iter().copied().collect();
    while let Some(c) = todo.pop() {
        for d in next.get(&c).into_iter().flatten() {
            if ground.get(d) != Some(&Ground::Water) && seen.insert(*d) {
                todo.push(*d);
            }
        }
    }
    seen
}

/// "`plunge` tread 8 to 19": the cells of some components, by block and role, their indices in runs.
fn describe(ix: &Index, body: &BodyRow, cells: &BTreeSet<usize>) -> String {
    let mut by: BTreeMap<(usize, InstId, &str), BTreeSet<u32>> = BTreeMap::new();
    for c in cells.iter().filter_map(|i| body.cells.get(*i)) {
        by.entry((ix.order(c.inst), c.inst, &c.role))
            .or_default()
            .insert(c.index);
    }
    let mut out = Vec::new();
    for ((_, inst, role), indices) in by {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for i in indices {
            match runs.last_mut() {
                Some((_, end)) if end.checked_add(1) == Some(i) => *end = i,
                _ => runs.push((i, i)),
            }
        }
        let runs: Vec<String> = runs
            .iter()
            .map(|(a, b)| {
                if a == b {
                    a.to_string()
                } else {
                    format!("{a} to {b}")
                }
            })
            .collect();
        out.push(format!("{} {role} {}", ix.name(inst), runs.join(", ")));
    }
    out.join("; ")
}

/// The path a certificate states (12.1): each step joins a component to another by a real contact.
fn path_is_true(ix: &Index, graph: &Graph, table: &Table, body: &BodyRow) -> Result<(), Fail> {
    let reject = |why: String| Err(Fail::Undecided(format!("certificate rejected: {why}")));
    for c in ix.certificates(ObligationClass::S1, &[body.id]) {
        let Certificate::Path(steps) = c else {
            continue;
        };
        for (from, to, contact) in steps {
            for c in [from, to] {
                if graph.component(CellAddr::Body(c.0, c.1)) != Some(*c) {
                    return reject(format!("{c:?} is not the lowest cell of a component"));
                }
            }
            let ends = match table.get(*contact) {
                Some(Ok(p)) if p.holds() => (graph.component(p.a), graph.component(p.b)),
                Some(Ok(_)) => return reject(format!("contact {contact} is less than 0.25 cm²")),
                Some(Err(why)) => return reject(format!("contact {contact}: {why}")),
                None => return reject(format!("there is no contact {contact}")),
            };
            let (from, to) = (Some(*from), Some(*to));
            if ends != (from, to) && ends != (to, from) {
                return reject(format!(
                    "contact {contact} does not join {from:?} and {to:?}"
                ));
            }
        }
    }
    Ok(())
}

/// S1 for every body that [`owes`] it, by its position in the bundle.
pub fn supported(ix: &Index, meet: &Meetings, table: &Table) -> Vec<(usize, Result<String, Fail>)> {
    let graph = Graph::new(ix, meet);
    let mut ground: BTreeMap<CompRef, Ground> = BTreeMap::new();
    for (i, body) in ix.bundle.bodies.iter().enumerate() {
        for (c, own) in graph.of_body(i) {
            let own = own.iter().filter_map(|k| body.cells.get(*k));
            ground.insert(c, standing(ix, own));
        }
    }
    if !ground.values().any(|g| *g == Ground::Root) {
        for (c, g) in ground.iter_mut().filter(|(_, g)| **g == Ground::Plain) {
            let low = ix.bodies.get(c.0 as usize).is_some_and(|b| {
                b.cells
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| graph.component(CellAddr::Body(c.0, *k as u32)) == Some(*c))
                    .flat_map(|(_, cell)| &cell.pts)
                    .any(|p| p.z <= ix.bundle.ground + T_VTX)
            });
            if low {
                *g = Ground::Root;
            }
        }
    }
    let edges: Vec<Edge> = table
        .valid()
        .filter(|p| p.holds())
        .filter_map(|p| Some((graph.component(p.a)?, graph.component(p.b)?)))
        .collect();
    let held = reached(&ground, &edges);
    // What the contact table leaves floating, the checker measures for itself before it calls it that.
    let truly = if ground
        .iter()
        .all(|(c, g)| held.contains(c) || *g != Ground::Plain)
    {
        held.clone()
    } else {
        let mut all = edges;
        for (a, b, _) in meet.between.values().flatten() {
            if touch(ix, *a, *b).is_some_and(|p| p.holds()) {
                all.extend(graph.component(*a).zip(graph.component(*b)));
            }
        }
        reached(&ground, &all)
    };
    let mut out = Vec::new();
    for (i, body) in ix.bundle.bodies.iter().enumerate() {
        if !owes(ix, body) {
            continue;
        }
        let parts = graph.of_body(i);
        let loose = |held: &BTreeSet<CompRef>| -> BTreeSet<usize> {
            parts
                .iter()
                .filter(|(c, _)| !held.contains(c) && ground.get(c) != Some(&Ground::Water))
                .flat_map(|(_, cells)| cells.iter().copied())
                .collect()
        };
        let (unshown, floating) = (loose(&held), loose(&truly));
        let result = if !floating.is_empty() {
            Err(Fail::Refuted(format!(
                "floating: {}",
                describe(ix, body, &floating)
            )))
        } else if !unshown.is_empty() {
            Err(Fail::Undecided(format!(
                "no row of the contact table supports {}",
                describe(ix, body, &unshown)
            )))
        } else {
            path_is_true(ix, &graph, table, body)
                .map(|()| format!("{} components reach the ground", parts.len()))
        };
        out.push((i, result));
    }
    out
}
