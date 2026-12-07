//! A whole torus offset past its hole (not upstream, tangency-labs/solidcore#3526).
//!
//! Every point within `t = r + d` of a torus's core circle (major radius `R`) is in its offset
//! by `d`. In each half-plane through the axis those points are the disk of radius `t` about
//! the core circle's point there, cut at the axis: the part of the disk past the axis lies in
//! the disk of the opposite half-plane already. Once `t > R` the offset is that section turned
//! about the axis: the arc of the disk's rim outside the axis and the axis segment inside it,
//! `sqrt(t^2 - R^2)` either side of the centre. The executive's offset face would be the whole
//! tube of radius `t`, running through the axis and overlapping itself there.

use crate::curve::curve::Curve;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use crate::surface::surface::SurfaceKind;
use crate::sweep::directed;
use crate::topology::brep::p1 as bp1;
use crate::topology::face::p2 as face;
use crate::topology::Brep;
use crate::Result;

/// `b` offset by `distance` when it is a whole torus (one face, on a torus) whose tube then
/// passes its axis: the section outside the axis turned a whole turn ([module](self)). `None`
/// for any other body or distance; a tube that reaches the axis exactly (a horn torus) is left
/// to the executive.
///
/// # Errors
///
/// Those of the face walk, the curves and the revolution.
pub fn torus_grown_past_its_hole(k: &mut Kernel, b: &Brep, distance: f64) -> Result<Option<Brep>> {
    let faces = bp1::faces(b, None)?;
    let [only] = faces.as_slice() else {
        return Ok(None);
    };
    let Some(surface) = face::surface(b, *only)? else {
        return Ok(None);
    };
    let SurfaceKind::Torus(torus) = surface.kind() else {
        return Ok(None);
    };
    let (big, tube) = (torus.major_radius(), torus.minor_radius() + distance);
    if !(big > 0.0 && tube > big && tube.is_finite()) {
        return Ok(None);
    }
    let frame = torus.base.position;
    let (o, x, z) = (frame.origin(), frame.x_axis(), frame.z_axis());
    let reach = (tube * tube - big * big).sqrt();
    // the rim from its point on the axis above the centre, round through the far side of the
    // tube, to its point below: from the direction s at the angle acos(-R/t) from x to the
    // same angle on the other side of x
    let half = det::acos(-big / tube);
    let start = (z * reach - x * big) / tube;
    let towards = (x * reach + z * big) / tube;
    let mut rim_frame = Axis2Placement::IDENTITY;
    rim_frame.set_canonical(o + x * big, start, towards)?;
    let rim = BSplineCurve::create_circle_segment(
        3,
        &rim_frame,
        tube,
        0.0,
        (2.0 * half).to_degrees(),
        NurbCircleParam::Quadratic,
    )?;
    let axis = directed::segment_apart(o - z * reach, o + z * reach, 1e-9)?;
    let section = [Curve::from(rim), Curve::from(axis)];
    let refs: Vec<Option<&Curve>> = section.iter().map(Some).collect();
    directed::revolve(k, &refs, o, z, 360.0, true).map(Some)
}
