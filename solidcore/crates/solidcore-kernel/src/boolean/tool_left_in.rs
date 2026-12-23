//! Not upstream (tangency-labs/solidcraft#38044): the check that a difference left none of its
//! tool's screw-swept walls inside itself.
//!
//! No point of the tool's boundary lies strictly inside the material of `A - B`: every
//! neighbourhood of such a point holds points of `B`, which the difference does not hold. A
//! point of a tool's face found well inside the result therefore shows that the two met and the
//! merge did not take what the tool holds: a ring sector with a screwed groove, cut by a disc
//! screwed along the groove's wall a hair wider than the groove, came back with the groove's
//! face kept inside the disc and its volume unchanged. A right difference has no such point, so
//! the check refuses none.
//!
//! Only the tool's screw-swept walls are asked, where the fault was measured. Their points are a
//! grid over each wall, so an overlap that lies between the grid's points is not found.

use crate::error::Result;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::math::{Point2, Point3};
use crate::query::brep::BrepClassifier;
use crate::query::face::p1::point_inside_face;
use crate::surface::procedural_sweep::ProceduralSweep;
use crate::topology::face::p2 as face;
use crate::topology::{Brep, FaceId};
use crate::EntityRef;

/// The points asked along each direction of a wall.
const GRID: u32 = 8;

/// How far inside the result a point must lie, in the result's zone tolerances: walls the merge
/// takes for one surface lie within a few tolerances of each other.
const MARGIN: f64 = 100.0;

/// The points of a difference's tool that its result is asked about.
pub struct ToolSkin {
    /// A copy of the tool, which the Boolean consumes.
    tool: Brep,
    /// Each point, with the face whose surface it was read from.
    points: Vec<(FaceId, Point3)>,
}

impl ToolSkin {
    /// The points of `tool`'s screw-swept walls; `None` for a tool with no such wall, which pays
    /// nothing more.
    ///
    /// # Errors
    ///
    /// A stale id, a cancelled evaluation, or those of copying `tool`.
    pub fn of(k: &Kernel, tool: &Brep) -> Result<Option<Self>> {
        let mut points = Vec::new();
        for f in tool.faces().ids() {
            let Some(surface) = face::surface(tool, f)? else {
                continue;
            };
            if surface
                .kept_sweep()
                .and_then(ProceduralSweep::screw)
                .is_none()
            {
                continue;
            }
            let domain = face::uv_domain(tool, f)?;
            let at = |n: u32| (f64::from(n) + 0.5) / f64::from(GRID);
            for i in 0..GRID {
                for j in 0..GRID {
                    let uv = Point2::new(
                        domain.u_min() + at(i) * (domain.u_max() - domain.u_min()),
                        domain.v_min() + at(j) * (domain.v_max() - domain.v_min()),
                    );
                    match surface.evaluate_point(k, uv) {
                        Ok(p) => points.push((f, p)),
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => {}
                    }
                }
            }
        }
        if points.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            tool: tool.clone_for_trial_keeping_definitions()?,
            points,
        }))
    }

    /// A point of the tool's walls, on its face, strictly inside the material of `result`; `None`
    /// where no point of the grid is. A point the classification cannot place is passed over.
    ///
    /// # Errors
    ///
    /// A cancelled classification.
    pub fn left_inside(&mut self, k: &Kernel, result: &Brep) -> Result<Option<Point3>> {
        let margin = MARGIN * brep_zone_tol_3d(k, result, SmallTopoType::NormalSize);
        let on_face = brep_zone_tol_3d(k, &self.tool, SmallTopoType::NormalSize);
        let mut classifier = BrepClassifier::of_brep(result);
        for &(f, p) in &self.points {
            let pc = match classifier.point_3d_classify(k, p, margin, true) {
                Ok(pc) => pc,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => continue,
            };
            let (PointClassType::Region, Some(EntityRef::Region(r))) =
                (pc.point_class(), pc.object())
            else {
                continue;
            };
            // (a point past the face's trim is no point of the tool's boundary)
            if matches!(region_material(classifier.brep(), r), Ok(true)) {
                match point_inside_face(k, &mut self.tool, f, p, on_face) {
                    Ok(true) => return Ok(Some(p)),
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Ok(false) | Err(_) => {}
                }
            }
        }
        Ok(None)
    }
}
