use super::{Stage, Task, invalid, origin_crossing};
use crate::{
    job::{self, DielectricBoundary, RaytraceOptions},
    raytrace::Bounds,
};

impl Task {
    pub(super) fn step_volume(&mut self, options: &RaytraceOptions) -> job::Result<()> {
        let Some(input) = options.dielectrics.get(self.medium) else {
            self.stage = Stage::Parents;
            self.outer = 0;
            self.inner = 1;
            return Ok(());
        };
        let region = *self.regions.get(self.medium).ok_or_else(|| invalid("CPU exact glass volume region"))?;
        if input.boundary == DielectricBoundary::ThinSheet {
            self.medium += 1;
            return Ok(());
        }
        if self.vertex == 0 {
            self.i = region.begin;
            self.volume = Default::default();
            self.vertex = 1;
        }
        if self.i == region.end {
            if !self.volume.positive() {
                return Err(invalid("CPU glass must enclose positive exact outward-oriented volume"));
            }
            self.medium += 1;
            self.vertex = 0;
            return Ok(());
        }
        let p = self.faces.get(self.i).ok_or_else(|| invalid("CPU exact glass volume face"))?.p;
        self.volume.add_term(p, self.vertex - 1)?;
        self.vertex += 1;
        if self.vertex == 7 {
            self.vertex = 1;
            self.i += 1;
        }
        Ok(())
    }

    pub(super) fn step_parents(&mut self, options: &RaytraceOptions) -> job::Result<()> {
        if self.outer >= self.count {
            for child in 0..self.count {
                let mut parent = self.regions[child].parent;
                let mut depth = 1;
                while let Some(at) = parent {
                    depth += 1;
                    if depth > job::MAX_NESTED_MEDIA {
                        return Err(job::JobError::new(job::ErrorCode::LimitExceeded, "at most 16 nested dielectric layers are supported"));
                    }
                    parent = self.regions.get(at).ok_or_else(|| invalid("CPU glass parent identity"))?.parent;
                }
            }
            self.finish();
            return Ok(());
        }
        if self.inner >= self.count {
            self.outer += 1;
            self.inner = self.outer + 1;
            return Ok(());
        }
        let a = self.regions[self.outer];
        let b = self.regions[self.inner];
        if disjoint(a.bounds, b.bounds) {
            self.inner += 1;
            return Ok(());
        }
        let oa = options.dielectrics.get(self.outer).ok_or_else(|| invalid("CPU glass outer options"))?;
        let ob = options.dielectrics.get(self.inner).ok_or_else(|| invalid("CPU glass inner options"))?;
        if oa.boundary == DielectricBoundary::ThinSheet || ob.boundary == DielectricBoundary::ThinSheet {
            return Err(invalid("CPU thin sheets may not touch or overlap a closed medium's bounds"));
        }
        self.i = a.begin;
        self.winding = 0;
        self.stage = Stage::WindingA;
        Ok(())
    }

    pub(super) fn step_winding(&mut self, second: bool) -> job::Result<()> {
        let (container, sample) = if second { (self.inner, self.outer) } else { (self.outer, self.inner) };
        let region = self.regions[container];
        if self.i < region.end {
            let face = self.faces.get(self.i).ok_or_else(|| invalid("CPU glass winding face"))?;
            let point = self.faces.get(self.regions[sample].begin).ok_or_else(|| invalid("CPU glass winding sample"))?.p[0];
            self.winding += i32::from(origin_crossing(face.p, point)?);
            self.i += 1;
        } else {
            if !(0..=1).contains(&self.winding) {
                return Err(invalid("CPU glass boundary has ambiguous containment winding"));
            }
            if !second {
                self.inside_a = self.winding == 1;
                self.winding = 0;
                self.i = self.regions[self.inner].begin;
                self.stage = Stage::WindingB;
            } else {
                let inside_b = self.winding == 1;
                if self.inside_a && inside_b {
                    return Err(invalid("CPU glass containment cycle"));
                }
                let relation = if self.inside_a {
                    Some((self.outer, self.inner))
                } else if inside_b {
                    Some((self.inner, self.outer))
                } else {
                    None
                };
                if let Some((parent, child)) = relation {
                    if !contains(self.regions[parent].bounds, self.regions[child].bounds) {
                        return Err(invalid("CPU glass containment contradicts its certified bounds"));
                    }
                    let old = self.regions[child].parent;
                    if old.is_none_or(|old| contains(self.regions[old].bounds, self.regions[parent].bounds)) {
                        self.regions[child].parent = Some(parent);
                    }
                }
                self.inner += 1;
                self.stage = Stage::Parents;
            }
        }
        Ok(())
    }
}

fn disjoint(a: Bounds, b: Bounds) -> bool {
    let a0 = a.min();
    let a1 = a.max();
    let b0 = b.min();
    let b1 = b.max();
    a1.x < b0.x || b1.x < a0.x || a1.y < b0.y || b1.y < a0.y || a1.z < b0.z || b1.z < a0.z
}

fn contains(a: Bounds, b: Bounds) -> bool {
    let a0 = a.min();
    let a1 = a.max();
    let b0 = b.min();
    let b1 = b.max();
    a0.x <= b0.x && a0.y <= b0.y && a0.z <= b0.z && a1.x >= b1.x && a1.y >= b1.y && a1.z >= b1.z
}
