use super::{Stage, Task, invalid, refused};
use crate::job::{self, DielectricBoundary, RaytraceOptions};
use crate::raytrace::Triangle;

impl Task {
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
                    return Err(refused("box face is not axis aligned", input));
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
                    return Err(refused("box winding or face plane", input));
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
