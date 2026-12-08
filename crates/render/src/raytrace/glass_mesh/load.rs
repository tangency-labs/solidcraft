use super::{Face, Stage, Task, invalid, memory};
use crate::optical_boundary::{opposite, predicate_domain, project, projection};
use crate::{
    ProductScene,
    job::{self, DielectricBoundary, RaytraceOptions},
    raytrace::Triangle,
};
use cad_values::Vec3;
use robust::orient2d;

impl Task {
    pub(super) fn step_index(&mut self, scene: &ProductScene, options: &RaytraceOptions) -> job::Result<()> {
        if let Some(body) = scene.meshes.get(self.medium) {
            for (index, input) in options.dielectrics.iter().enumerate() {
                if input.body_index == self.medium {
                    let region = self.regions.get_mut(index).ok_or_else(|| invalid("CPU glass primitive range"))?;
                    region.primitive_begin = self.i;
                    region.primitive_end = self.i.checked_add(body.mesh.triangles.len()).ok_or_else(memory)?;
                    match input.boundary {
                        // Path sheets use this task's charged planar/manifold proof.
                        DielectricBoundary::ThinSheet => {}
                        DielectricBoundary::ClosedBox => {
                            if !(12..=crate::raytrace::dielectric::MAX_BOX_TRIANGLES).contains(&body.mesh.triangles.len()) {
                                return Err(invalid("unsupported dielectric boundary tessellation"));
                            }
                        }
                        DielectricBoundary::ClosedMesh => {}
                    }
                }
            }
            self.i = self.i.checked_add(body.mesh.triangles.len()).ok_or_else(memory)?;
            self.medium += 1;
        } else {
            self.i = 0;
            self.medium = 0;
            self.stage = Stage::Load;
        }
        Ok(())
    }

    pub(super) fn step_load(&mut self, scene: &ProductScene, options: &RaytraceOptions) -> job::Result<()> {
        let Some(input) = options.dielectrics.get(self.medium) else {
            self.i = 0;
            self.stage =
                if options.dielectrics.iter().any(|input| input.boundary == DielectricBoundary::ClosedBox) { Stage::BoxAxes } else { Stage::Edges };
            return Ok(());
        };
        let body = scene.meshes.get(input.body_index).filter(|b| b.name == input.body_name).ok_or_else(|| invalid("CPU glass target changed"))?;
        let region = self.regions.get_mut(self.medium).ok_or_else(|| invalid("CPU glass region index"))?;
        if self.triangle == 0 {
            region.begin = self.faces.len();
        }
        let Some(indices) = body.mesh.triangles.get(self.triangle) else {
            region.end = self.faces.len();
            if region.end == region.begin {
                return Err(invalid("CPU glass boundary has no triangles"));
            }
            self.medium += 1;
            self.triangle = 0;
            return Ok(());
        };
        let mut p = [Vec3::ZERO; 3];
        for (v, index) in p.iter_mut().zip(indices) {
            *v = *body.mesh.positions.get(*index as usize).ok_or_else(|| invalid("CPU glass vertex index"))?;
        }
        predicate_domain(&p)?;
        if Triangle::new(p).map_err(crate::raytrace::image::error)?.geometric_normal().is_none() {
            return Err(invalid("CPU glass boundary contains a degenerate triangle"));
        }
        region.bounds = region.bounds.include(Triangle::new(p).map_err(crate::raytrace::image::error)?.bounds());
        if input.boundary == DielectricBoundary::ThinSheet
            && let Some(first) = self.faces.get(region.begin)
        {
            if !super::same_plane(first.p, p) {
                return Err(invalid("CPU thin sheet must have one exact planar boundary"));
            }
            let drop = projection(first.p);
            let a = first.p.map(|p| project(p, drop));
            let b = p.map(|p| project(p, drop));
            let winding = orient2d(b[0], b[1], b[2]);
            if winding == 0.0 || opposite(orient2d(a[0], a[1], a[2]), winding) {
                return Err(invalid("CPU thin sheet triangles must have consistent winding"));
            }
        }
        if self.faces.len() == self.faces.capacity() {
            return Err(memory());
        }
        self.parents.push(self.faces.len());
        self.ranks.push(0);
        self.faces.push(Face { p, medium: self.medium });
        self.triangle += 1;
        Ok(())
    }

    pub(super) fn step_box_axes(&mut self, options: &RaytraceOptions) -> job::Result<()> {
        if let Some(face) = self.faces.get(self.i) {
            let input = options.dielectrics.get(face.medium).ok_or_else(|| invalid("CPU box plane target"))?;
            if input.boundary == DielectricBoundary::ClosedBox {
                let normal = Triangle::new(face.p).map_err(crate::raytrace::image::error)?.geometric_normal().ok_or_else(|| invalid("box normal"))?;
                let axis = if normal.x.abs() == 1.0 {
                    0
                } else if normal.y.abs() == 1.0 {
                    1
                } else if normal.z.abs() == 1.0 {
                    2
                } else {
                    return Err(invalid("box face is not axis aligned"));
                };
                let bounds = self.regions.get(face.medium).ok_or_else(|| invalid("CPU box plane bounds"))?.bounds;
                let positive = crate::raytrace::component(normal, axis) > 0.0;
                // Region bounds union Triangle::bounds, whose finite extrema
                // each take exactly one outward representable step. Undo
                // only that padding for the raw face-plane comparison;
                // keep the stored bounds and raw endpoint edge keys intact.
                // The inverse is value-exact, including subnormals. ±0
                // compare equally here; signed-zero topology still uses
                // the original referenced coordinates' unchanged bits.
                let padded = crate::raytrace::component(if positive { bounds.max() } else { bounds.min() }, axis);
                let plane = if positive { padded.next_down() } else { padded.next_up() };
                if face.p.iter().any(|p| crate::raytrace::component(*p, axis) != plane) {
                    return Err(invalid("box winding or face plane"));
                }
                self.i += 1;
            } else {
                self.i = self.regions.get(face.medium).ok_or_else(|| invalid("CPU box skip region"))?.end;
            }
        } else {
            self.i = 0;
            self.stage = Stage::Edges;
        }
        Ok(())
    }
}
