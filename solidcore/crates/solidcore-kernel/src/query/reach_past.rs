//! How far one body's boundary reaches past the faces of another that it nearly touches
//! ([`reaches_past_at_most`]): a ring a hair out of the ball or the tube round it.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::query::api_queries::{closest_to_members, Probe};
use crate::query::contact::faces_clear_of;
use crate::query::farthest_point::{farthest_from_axis, farthest_point};
use crate::surface::implicit::AnalyticSupport;
use crate::topology::brep::p3::brep_copy;
use crate::topology::{Brep, BrepId, FaceId};

/// Whether `other`'s boundary is shown to reach past no face of `of` by more than `depth`, measured
/// on the exact geometry: from the centre of a ball's face or the axis of a cylinder's to `other`'s
/// farthest point and to its nearest. A face of another kind, or one `other` reaches further past,
/// has to lie clear of it ([`faces_clear_of`]).
///
/// It does not tell the side: that `other` lies all outside a ball, but for so much, is a yes as
/// that it lies all inside. Both bodies are read through copies, and left as they are.
///
/// # Errors
///
/// Those of the measures, also of a face or an edge that can't be measured; a cancellation.
pub fn reaches_past_at_most(k: &mut Kernel, of: &Brep, other: &Brep, depth: f64) -> Result<bool> {
    let (mut of, mut other) = (brep_copy(k, of)?, brep_copy(k, other)?);
    let others = other.face_list().to_vec();
    let mut near = Vec::new();
    for f in of.face_list().to_vec() {
        let support = of.face(f)?.surface.as_ref().and_then(AnalyticSupport::of);
        let within = match support {
            Some(AnalyticSupport::Sphere { placement, radius }) => {
                let (centre, radius) = (placement.origin(), radius.abs());
                farthest_point(k, &mut other, centre)?.distance <= radius + depth
                    || nearest(k, &mut other, &others, Probe::Point(centre))? >= radius - depth
            }
            Some(AnalyticSupport::Cylinder { placement, radius }) => {
                let (origin, axis) = (placement.origin(), placement.z_axis());
                let radius = radius.abs();
                farthest_from_axis(k, &mut other, origin, axis)?.distance <= radius + depth || {
                    // the stretch of the axis that `other` lies beside
                    let reach = farthest_point(k, &mut other, origin)?.distance;
                    let along = axis.unitize_or_z() * reach;
                    let curve = Curve::from(Line::from_points(origin - along, origin + along, 3));
                    let interval = curve.natural_interval();
                    let curve = &curve;
                    let axis = Probe::Curve { curve, interval };
                    nearest(k, &mut other, &others, axis)? >= radius - depth
                }
            }
            _ => false,
        };
        if !within {
            near.push(f);
        }
    }
    Ok(near.is_empty() || faces_clear_of(k, &mut of, &near, &mut other, depth)?)
}

/// How near `faces`, all those of `b`, come to the point or the curve of `probe`.
fn nearest(k: &mut Kernel, b: &mut Brep, faces: &[FaceId], probe: Probe<'_>) -> Result<f64> {
    Ok(closest_to_members(k, b, BrepId::from_index(0), faces, &[], probe)?.distance)
}
