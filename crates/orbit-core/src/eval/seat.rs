//! Work package: foundation. "Site blocks yield, and that is the only rule between a site block and a building block"
//! (4.5 rule 6): the seat of what enters the ground, and the room over a floor that is set into it.

use serde::Serialize;

use crate::eval::cap::{grown_by, prism_of};
use crate::eval::run::Run;
use crate::eval::{Eval, Filter};
use crate::ids::InstId;
use crate::kernel::{Cell, ConvexRegion};
use crate::kinds::{Claim, VoidRole};
use crate::num::{Plane, T_ON, TOL, V3};

/// "2.7 m where there is none."
const ROOM: f64 = 2.7;

/// A site block that yields to a block.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub(crate) struct Seat {
    pub site: InstId,
    /// it loses the block's passage
    entered: bool,
    /// it loses the room over it, up to this elevation
    head: Option<f64>,
}

impl Run<'_> {
    /// The site blocks that yield to this one, by plan and elevation.
    pub fn seats(&self, inst: InstId) -> Eval<Vec<Seat>> {
        let mut found: Vec<Seat> = Vec::new();
        let schema = self.schema(inst)?;
        let all = self.instances(&Filter { flag: Some("site".into()), ..Filter::default() })?;
        // One that is made of others is seated with them.
        if all.is_empty() || !schema.flags.physical || self.is_composed(inst)? {
            return Ok(found);
        }
        let (mine, group) = (schema.flags.site, self.get::<Vec<InstId>>(crate::eval::Query::BodyOf(inst))?);
        let declared = self.declared_cuts(inst)?;
        let place = |i: InstId| all.iter().position(|s| *s == i);
        let (base, top) = (self.base(inst)?, self.top(inst)?);
        let floor = &*schema.class == "floor";
        let head = if floor { Some(self.head_over(top)?) } else { None };
        // Whether it touches the ground anywhere: a floor that hangs clear of the site makes no room in it.
        let mut seated = false;
        for s in &all {
            if group.contains(s) || !self.overlap(inst, *s) {
                continue;
            }
            // "Among site blocks water yields to terrain, and otherwise the later yields to the earlier."
            if mine {
                let first = match (self.is_kind(inst, "water")?, self.is_kind(*s, "water")?) {
                    (false, true) => true,
                    (true, false) => false,
                    _ => place(inst) < place(*s),
                };
                if !first {
                    continue;
                }
            }
            // "A site block that names a building block in `through` … reverses the direction for that pair", and so does the
            // building block that is `cut_by` it.
            if self.declared_cuts(*s).is_ok_and(|cuts| cuts.iter().any(|(b, _)| *b == inst)) {
                continue;
            }
            let (Ok(low), Ok(high)) = (self.base(*s), self.top(*s)) else { continue };
            seated |= low <= top + TOL && high >= base - TOL;
            let named = declared.iter().any(|(b, _)| b == s);
            let entered = low < top - TOL && high > base + TOL && !named;
            let head = head.filter(|z| high > top + TOL && low < z - TOL);
            if entered || head.is_some() {
                found.push(Seat { site: *s, entered, head });
            }
        }
        if !seated {
            found.iter_mut().for_each(|s| s.head = None);
            found.retain(|s| s.entered);
        }
        Ok(found)
    }

    /// "The prism of the floor's outline up to the next storey level (2.7 m where there is none)": the next one over the level
    /// that the floor belongs to (4.1), which one that lies a step below its level is not cut off by.
    fn head_over(&self, top: f64) -> Eval<f64> {
        let levels = self.storeys_known()?.0;
        let mut above = levels.iter().map(|(z, _)| *z).filter(|z| *z >= top - T_ON);
        above.next();
        Ok(above.next().unwrap_or(top + ROOM))
    }

    /// The claims of a block on the site: role `Seat`, and `Headspace` over a floor.
    pub fn seat_claims(&self, inst: InstId, cells: &[&Cell], seats: &[Seat]) -> Eval<Vec<Claim>> {
        let mut all = Vec::new();
        for s in seats {
            if s.entered {
                let region = self.passage(inst, cells, 0.0)?;
                all.push(Claim { target: s.site, region, role: VoidRole::Seat, face: None });
            }
            if let Some(z) = s.head {
                let region = cells.iter().map(|c| room_over(c, z)).collect();
                all.push(Claim { target: s.site, region, role: VoidRole::Headspace, face: None });
            }
        }
        Ok(all)
    }
}

/// What is over a cell of a floor, up to `z`.
fn room_over(cell: &Cell, z: f64) -> ConvexRegion {
    let mut region = prism_of(&grown_by(cell, 0.0));
    region.planes.extend(cell.sides().map(|(_, p)| p).filter(|p| p.n.z > 1.0e-9).map(Plane::flipped));
    region.planes.push(Plane { n: V3::Z, d: z });
    region
}
