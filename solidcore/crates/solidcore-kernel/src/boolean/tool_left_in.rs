//! Not upstream (tangency-labs/solidcraft#38044): the check that a difference left none of its
//! tool's screw-swept walls inside itself.
//!
//! No point inside `B` lies in `A - B`. A point found inside `A`, inside `B` and inside the
//! result therefore shows that the two met and the merge did not take what the tool holds: a
//! ring sector with a screwed groove, cut by a disc screwed along the groove's wall a hair wider
//! than the groove, came back with the groove's face kept inside the disc and its volume
//! unchanged.
//!
//! Each point is proved inside `A` and inside `B` before the Boolean, clear of every face of both
//! by `MARGIN` zone tolerances, so in a right difference it lies as far from every face of the
//! result and is never a point on its boundary. A point on the tool's own wall is not asked: in
//! a right difference it can lie on a face of the result, where the answer rests on that face
//! being found, and right cuts were refused so. A point that cannot be placed is passed over.
//!
//! Classifying the points costs about as much as a thread cut itself, so they are worked out and
//! asked only where the difference's volume is its first operand's, within what the two
//! integrations are asked to hold: a cut that lost the whole of an intersection. A wrong cut
//! that takes a part of what it should is not looked at. The faces of a result do not tell: a
//! lost cut can keep slivers of the tool's wall among all of the body's own faces.
//!
//! The points lie just off the tool's screw-swept walls, where the fault was measured, over a
//! grid of each wall. An overlap that lies between them, or is thinner than three margins, is
//! not found.

use crate::error::Result;
use crate::geom::attribute::{AttributeStore, ObjectKey};
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::{brep_volume, region_material, PropertyAttributes};
use crate::math::{Point2, Point3};
use crate::nurbs::knots::Side;
use crate::query::brep::BrepClassifier;
use crate::surface::procedural_sweep::ProceduralSweep;
use crate::topology::face::p2 as face;
use crate::topology::{Brep, FaceId};
use crate::EntityRef;

/// The points asked along each direction of a wall.
const GRID: u32 = 8;

/// How far a point must lie from every face, in zone tolerances: walls the merge takes for one
/// surface lie within a few tolerances of each other.
const MARGIN: f64 = 100.0;

/// The relative accuracy the two volumes are integrated to.
const VOLUME_ACCURACY: f64 = 1e-6;

/// Copies of a difference's operands, which it consumes, to check its result against.
pub struct ToolSkin {
    body: Brep,
    tool: Brep,
}

impl ToolSkin {
    /// Copies of `body` and `tool` where `tool` has a screw-swept wall; `None` where it has
    /// none, and then nothing more is paid.
    ///
    /// # Errors
    ///
    /// A stale id, or those of the copies.
    pub fn of(body: &Brep, tool: &Brep) -> Result<Option<Self>> {
        for f in tool.faces().ids() {
            if screwed(tool, f)? {
                return Ok(Some(Self {
                    body: body.clone_for_trial_keeping_definitions()?,
                    tool: tool.clone_for_trial_keeping_definitions()?,
                }));
            }
        }
        Ok(None)
    }

    /// Where `result` holds the volume the first operand did, one of the tool's points that
    /// lies strictly inside its material; `None` where none does, or the volume changed.
    ///
    /// # Errors
    ///
    /// A stale id or a cancelled evaluation, integration or classification.
    pub fn left_inside(mut self, k: &Kernel, result: &Brep) -> Result<Option<Point3>> {
        // integrating makes trim curves, so on a copy of the result
        let mut measured = result.clone_for_trial_keeping_definitions()?;
        if let (Some(before), Some(after)) = (volume(k, &mut self.body)?, volume(k, &mut measured)?)
        {
            if (before - after).abs() > VOLUME_ACCURACY * (before.abs() + after.abs()) {
                return Ok(None);
            }
        }
        let points = self.points(k)?;
        let clear = MARGIN * brep_zone_tol_3d(k, result, SmallTopoType::NormalSize);
        let mut classifier = BrepClassifier::of_brep(result);
        for p in points {
            if well_inside(k, &mut classifier, p, clear)? {
                return Ok(Some(p));
            }
        }
        Ok(None)
    }

    /// Points just inside the tool's screw-swept walls that lie inside the body too, each
    /// clear of every face of both.
    fn points(&self, k: &Kernel) -> Result<Vec<Point3>> {
        let (body, tool) = (&self.body, &self.tool);
        let clear = MARGIN
            * brep_zone_tol_3d(k, body, SmallTopoType::NormalSize).max(brep_zone_tol_3d(
                k,
                tool,
                SmallTopoType::NormalSize,
            ));
        let mut in_tool = BrepClassifier::of_brep(tool);
        let mut in_body = BrepClassifier::of_brep(body);
        let mut points = Vec::new();
        for f in tool.faces().ids() {
            if !screwed(tool, f)? {
                continue;
            }
            let Some(surface) = face::surface(tool, f)? else {
                continue;
            };
            let domain = face::uv_domain(tool, f)?;
            let at = |n: u32| (f64::from(n) + 0.5) / f64::from(GRID);
            for i in 0..GRID {
                for j in 0..GRID {
                    let uv = Point2::new(
                        domain.u_min() + at(i) * (domain.u_max() - domain.u_min()),
                        domain.v_min() + at(j) * (domain.v_max() - domain.v_min()),
                    );
                    let on_wall = surface.evaluate_point(k, uv).and_then(|p| {
                        let normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
                        Ok((p, normal.unitize()?))
                    });
                    let (p, normal) = match on_wall {
                        Ok(found) => found,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => continue,
                    };
                    // one side of the wall or the other is the tool's inside
                    for depth in [2.0 * clear, -2.0 * clear] {
                        let q = p + normal * depth;
                        if well_inside(k, &mut in_tool, q, clear)? {
                            if well_inside(k, &mut in_body, q, clear)? {
                                points.push(q);
                            }
                            break;
                        }
                    }
                }
            }
        }
        Ok(points)
    }
}

/// Whether face `f`'s surface keeps a screw sweep's definition.
fn screwed(b: &Brep, f: FaceId) -> Result<bool> {
    Ok(face::surface(b, f)?
        .is_some_and(|s| s.kept_sweep().and_then(ProceduralSweep::screw).is_some()))
}

/// The volume `b` encloses; `None` where it cannot be integrated.
fn volume(k: &Kernel, b: &mut Brep) -> Result<Option<f64>> {
    let store = AttributeStore::default();
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    match brep_volume(k, b, VOLUME_ACCURACY, &attributes) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Whether `p` is in a material region of the classifier's body and farther than `clear` from
/// its boundary; `false` where the classification cannot tell.
fn well_inside(
    k: &Kernel,
    classifier: &mut BrepClassifier<'_, '_>,
    p: Point3,
    clear: f64,
) -> Result<bool> {
    k.work_counters.add_tool_skin_point();
    let pc = match classifier.point_3d_classify(k, p, clear, true) {
        Ok(pc) => pc,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    let (PointClassType::Region, Some(EntityRef::Region(r))) = (pc.point_class(), pc.object())
    else {
        return Ok(false);
    };
    Ok(matches!(region_material(classifier.brep(), r), Ok(true)))
}
