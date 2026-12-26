//! Work package: foundation. Implements the static index of records by kind behind `Cx::instances` (3.2, "Finding other
//! blocks"). The search itself is `Run::find` in `nodes.rs`.

use crate::eval::query::Sought;
use crate::eval::run::Run;
use crate::eval::{Eval, Query};
use crate::ids::{InstId, KindRef, Sym};
use crate::kinds::PlanRole;
use crate::num::Aabb;

/// Which blocks are wanted. `flag` is the name of a field of `KindFlags`, or `encloses` or `bounds` for its `plan`. `near`
/// is compared with the bounds of the nominal extent in the world.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Filter {
    pub kind: Option<KindRef>,
    pub class: Option<Sym>,
    pub flag: Option<Sym>,
    pub near: Option<Aabb>,
}

impl Run<'_> {
    pub fn instances(&self, filter: &Filter) -> Eval<Vec<InstId>> {
        let sought = Sought {
            kind: filter.kind.clone(),
            class: filter.class.clone(),
            flag: filter.flag.clone(),
        };
        let mut all = self.get::<Vec<InstId>>(Query::Find(sought))?.to_vec();
        let role = match filter.flag.as_deref() {
            Some("encloses") => Some(PlanRole::Encloses),
            Some("bounds") => Some(PlanRole::Bounds),
            _ => None,
        };
        if let Some(role) = role {
            // A mass says itself what it is in plan. One that cannot say it is in no plan.
            all.retain(|i| self.plan_role(*i).is_ok_and(|r| r == role));
        }
        let Some(near) = &filter.near else {
            return Ok(all);
        };
        let mut found = Vec::new();
        for i in all.iter() {
            // A block without an extent is near nothing. One whose top is not known reaches as high as it may.
            let (Ok(frame), Ok(r), Ok((base, top))) = (self.plan_frame(*i), self.extent(*i), self.vertical(*i)) else {
                continue;
            };
            if r.is_empty() {
                continue;
            }
            let top = top.unwrap_or(f64::INFINITY);
            let corners = [(r.min.x, r.min.y), (r.max.x, r.min.y), (r.max.x, r.max.y), (r.min.x, r.max.y)];
            let place = |(x, y)| frame.point(crate::num::V3::new(x, y, 0.0));
            let mut bounds = Aabb::from_points(corners.map(place));
            bounds.min.z = base;
            bounds.max.z = top;
            if bounds.overlaps(near) {
                found.push(*i);
            }
        }
        Ok(found)
    }
}
