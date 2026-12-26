//! Work package: foundation. The vertical extent of a block: its base and, unless it is automatic, its top (2.2, 4.2).
//! What an automatic top resolves to is in `cover.rs`.

use crate::diag::codes;
use crate::eval::faces::{rise, Rise};
use crate::eval::param::metres;
use crate::eval::place::upright;
use crate::eval::run::Run;
use crate::eval::{AnchorRef, Blocked, Eval, Query};
use crate::ids::InstId;
use crate::kinds::PlanRole;
use crate::num::{MIN_FEATURE, TOL};
use crate::value::Value;

impl Run<'_> {
    pub fn vertical(&self, inst: InstId) -> Eval<(f64, Option<f64>)> {
        Ok(*self.get::<(f64, Option<f64>)>(Query::Vertical(inst))?)
    }

    pub fn base(&self, inst: InstId) -> Eval<f64> {
        Ok(self.vertical(inst)?.0)
    }

    pub fn top(&self, inst: InstId) -> Eval<f64> {
        Ok(*self.get::<f64>(Query::Top(inst))?)
    }

    /// The elevation of what the block stands on: a level, a place on a slope, or the top of a block, which has to be level.
    fn standing(&self, inst: InstId) -> Eval<Option<f64>> {
        match self.param_if(inst, "on")? {
            // "The one exception: a block `on` a sloped face" reads its own place (3.2).
            Some(Value::Anchor(a)) if &*a.name != "top_face" => Ok(Some(self.plan_frame(inst)?.origin.z)),
            Some(Value::Block(b)) if matches!(self.is_kind(b, "level"), Ok(true)) => Ok(Some(self.level_elev(b)?)),
            Some(Value::Block(on) | Value::Anchor(AnchorRef { owner: on, .. })) => Ok(Some(self.level_support(inst, on)?)),
            Some(Value::List(_)) => {
                let mut found: Option<(f64, InstId)> = None;
                for on in self.supports(inst)? {
                    let top = self.level_support(inst, on)?;
                    match found {
                        Some((z, first)) if (z - top).abs() > TOL => {
                            let message = format!(
                                "`{}` ends at {} and `{}` at {}: this cannot stand level on both",
                                self.path_of(first),
                                metres(z),
                                self.path_of(on),
                                metres(top)
                            );
                            return Err(self.field_diag(inst, "on", codes::E_ON_UNEVEN, message));
                        }
                        Some(_) => {}
                        None => found = Some((top, on)),
                    }
                }
                Ok(found.map(|(z, _)| z))
            }
            _ => Ok(None),
        }
    }

    /// "A support whose top is not level (a capped wall, a roof) cannot be stood on by name" (4.2).
    fn level_support(&self, inst: InstId, on: InstId) -> Eval<f64> {
        let level = if self.lean(on)?.is_some() { None } else { self.level_top(on)? };
        level.ok_or_else(|| {
            let name = self.path_of(on);
            let message = format!("the top of `{name}` is not level: name a face of it to stand on");
            self.field_diag(inst, "on", codes::E_ON_UNEVEN, message)
        })
    }

    /// The elevation of a hosted block (4.4): its `sill`, "measured from the base line of the host face", or the height up
    /// the face that its position gives.
    fn hosted_vertical(&self, inst: InstId, face: &AnchorRef) -> Eval<(f64, Option<f64>)> {
        if !upright(&self.face_plan(face)?.own) {
            // Its place up the slope is its height.
            let base = self.plan_frame(inst)?.origin.z;
            let up = self.anchor(face.owner, &face.name)?.frame.y.z;
            let h = self.length_up(inst, face)?;
            return Ok((base, Some(base + h * up)));
        }
        let line = self.base_line(face)?;
        let up = |v: Option<Value>, from: f64| match v {
            Some(Value::Elev(z)) => Some(z),
            Some(Value::Length(h)) => Some(from + h),
            _ => None,
        };
        let rise = match self.param_if(inst, "at")? {
            Some(Value::Pos(p)) => rise(&p),
            _ => None,
        };
        let head = up(self.param_if(inst, "head")?, line);
        if head.is_some() && self.is_given(inst, "height")? {
            let message = "`head` and `height` both give the top: keep one".into();
            return Err(self.field_diag(inst, "head", codes::E_PARAM_BOTH, message));
        }
        let full = matches!(self.param_if(inst, "height")?, Some(Value::Word(w)) if &*w == "full");
        let height = if head.is_some() { None } else { self.length_if(inst, "height")? };
        let face_height = || self.face_height(face);
        let base = match rise {
            Some(v) => {
                if self.is_given(inst, "sill")? {
                    let message = "`sill` and the second part of `at` both give the height on the face: keep one";
                    return Err(self.field_diag(inst, "sill", codes::E_PARAM_BOTH, message.into()));
                }
                let v = match v {
                    Rise::By(v) => v,
                    share => share.of(face_height()?),
                };
                // "`v` is the guest's centre up the face"; that of a written profile is its origin.
                let own = if self.param_if(inst, "profile")?.is_some() { Some(0.0) } else { height };
                let Some(own) = own else {
                    let message = "a position up the face is that of the middle, which needs a `height`".into();
                    return Err(self.field_diag(inst, "at", codes::E_TYPE, message));
                };
                line + v - own / 2.0
            }
            None => match up(self.param_if(inst, "sill")?, line) {
                Some(z) => z,
                None if self.has_param(inst, "sill")? => self.floor_below(face.owner)?,
                None => line,
            },
        };
        let top = match (head, height) {
            (Some(z), _) => z,
            (None, Some(h)) => base + h,
            (None, None) if full => line + face_height()?,
            (None, None) => match self.own_outline(inst, "profile")? {
                Some(p) => base + p.pts.iter().map(|v| v.y).fold(0.0, f64::max),
                None => return Err(self.no_height()),
            },
        };
        self.above(base, top)
    }

    /// "`auto`: the floor. That is the base of the host, or, when the host itself stands `on` another wall-like block, the
    /// base of the lowest block of that chain" (4.4).
    fn floor_below(&self, host: InstId) -> Eval<f64> {
        let mut at = host;
        for _ in 0..self.limits.chain {
            match self.support(at)? {
                Some(below) if self.plan_role(below)? != PlanRole::None => at = below,
                _ => break,
            }
        }
        self.base(at)
    }

    fn no_height(&self) -> Blocked {
        self.fail(codes::E_TYPE, "this has no height: give it a `height` or a `top`".into())
    }

    fn above(&self, base: f64, top: f64) -> Eval<(f64, Option<f64>)> {
        if top - base < MIN_FEATURE {
            let message = format!("the top of this, {}, is not above its base, {}", metres(top), metres(base));
            return Err(self.fail(codes::E_RANGE, message));
        }
        Ok((base, Some(top)))
    }

    /// The base by `base`, `from` and what the block stands on.
    pub fn standing_base(&self, inst: InstId) -> Eval<f64> {
        // `from` a point or a face is a matter of plan.
        let from = if self.rises(inst)? { self.param_if(inst, "from")? } else { None };
        Ok(match self.param_if(inst, "base")?.or(from) {
            Some(Value::Elev(z)) => z,
            // A length is measured up from where the block would stand without it.
            Some(Value::Length(h)) => self.standing(inst)?.map_or_else(|| self.datum(inst), Ok)? + h,
            _ => self.standing(inst)?.map_or_else(|| self.datum(inst), Ok)?,
        })
    }

    /// The underside of a cover over a block that hangs from it. That of a slab is its base wherever the block is, and heights
    /// never read plan positions (3.2); only under a roof or a leaning solid does the place count.
    pub fn underside(&self, cover: InstId, under: InstId) -> Eval<f64> {
        let leans = &*self.schema(cover)?.class == "roof" || self.lean(cover)?.is_some() || self.is_kind(cover, "solid")?;
        if !leans {
            return self.base(cover);
        }
        let name = self.path_of(cover);
        match *self.get::<Option<(f64, f64)>>(Query::Soffit(cover, under))? {
            Some((low, high)) if high - low <= TOL => Ok(low),
            Some((low, high)) => {
                let message = format!(
                    "the underside of `{name}` is not level over this: it runs from {} to {}",
                    metres(low),
                    metres(high)
                );
                Err(self.field_diag(under, "under", codes::E_UNDER_SLOPED, message))
            }
            None => Err(self.field_diag(under, "under", codes::E_ON_NOWHERE, format!("`{name}` does not lie over this"))),
        }
    }

    /// "The default reads `on`, `base`, `from … to`, `height`, `top`, `size`" (2.7).
    pub fn standard_vertical(&self, inst: InstId) -> Eval<(f64, Option<f64>)> {
        if let Some(face) = self.face_named(inst, "in")? {
            return self.hosted_vertical(inst, &face);
        }
        let height = |name: &str| self.param_if(inst, name);
        let rises = self.rises(inst)?;
        let base = self.standing_base(inst)?;
        if self.is_given(inst, "height")? && height("top")?.is_some() && self.is_given(inst, "top")? {
            let message = "`height` and `top` both give the top: keep one".into();
            return Err(self.field_diag(inst, "top", codes::E_PARAM_BOTH, message));
        }
        let up = |v: Option<Value>| match v {
            Some(Value::Elev(z)) => Some(z),
            Some(Value::Length(h)) => Some(base + h),
            _ => None,
        };
        let to = if rises { up(height("to")?) } else { None };
        let mut top = match to {
            Some(z) => Some(z),
            None => up(height("top")?),
        };
        if top.is_none() {
            top = self.length_if(inst, "height")?.map(|h| base + h);
        }
        if top.is_none() && self.has_param(inst, "size")? {
            if let Value::Length(h) = &*self.get::<Value>(Query::ParamPart(inst, "size".into(), 2))? {
                top = Some(base + h);
            }
        }
        let Some(z) = top else {
            if self.schema(inst)?.auto_top.is_some() {
                return Ok((base, None));
            }
            return Err(self.no_height());
        };
        self.above(base, z)
    }

    /// "A block with none of the three stands at the datum, elevation 0" (4.2); inside a group that states a `base`, there; and
    /// inside an instance of a definition, at its base.
    fn datum(&self, inst: InstId) -> Eval<f64> {
        let mut at = self.parent_of(inst);
        while let Some(g) = at {
            if let Some(kind) = self.defined_kind(g)? {
                // Its blocks stand where it does. Its own extent may be a matter of theirs, so only its base is read.
                return if kind.hosted { self.base(g) } else { self.standing_base(g) };
            }
            match self.param_if(g, "base")? {
                Some(Value::Elev(z)) => return Ok(z),
                Some(Value::Length(h)) => return Ok(self.datum(g)? + h),
                _ => at = self.parent_of(g),
            }
        }
        Ok(0.0)
    }

    /// The vertical extent of a group: that of the blocks in it. A blocked child is left out, so that one mistake does not
    /// take its neighbours away.
    pub fn union_vertical(&self, group: InstId) -> Eval<(f64, Option<f64>)> {
        let mut found: Option<(f64, f64)> = None;
        for child in self.children_of(group)?.iter() {
            if !self.is_placed(*child)? {
                continue;
            }
            let (Ok(base), Ok(top)) = (self.base(*child), self.top(*child)) else { continue };
            found = Some(match found {
                Some((a, b)) => (a.min(base), b.max(top)),
                None => (base, top),
            });
        }
        let own = match self.param_if(group, "base")? {
            Some(Value::Elev(z)) => Some(z),
            Some(Value::Length(h)) => Some(self.datum(group)? + h),
            _ => None,
        };
        let (low, high) = match found {
            Some(f) => f,
            None => {
                let z = own.map_or_else(|| self.datum(group), Ok)?;
                (z, z)
            }
        };
        Ok((own.unwrap_or(low), Some(high)))
    }
}
