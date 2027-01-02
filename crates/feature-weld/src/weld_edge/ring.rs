//! An edge weld's cap round a whole circle on a flat top: a tube or a disc let in flush, W403.

use std::f64::consts::TAU;

use solidcraft_kernel::{Body, affine, profiles};

use super::{EdgeFace, EdgeRefusal, Part, Result, Section, Shape, bad, cap_shape};
use crate::weld_seam::{add, scale};

/// The cap round the circle of `radius` about `centre`, on the plane square to `normal` (out of the
/// ends), its toes `inner` and `outer` from the circle (outwards positive). An inner toe at the
/// middle or past it leaves no hole: the cap covers the whole round end, one dome out to the outer toe.
///
/// # Errors
/// [`EdgeRefusal::Invalid`] for toes, a radius or a face that is no size; [`EdgeRefusal::ConcaveTooDeep`];
/// the kernel's failure.
pub(crate) fn ring_weld(centre: [f64; 3], normal: [f64; 3], radius: f64, [inner, outer]: [f64; 2], face: EdgeFace) -> Result<Body> {
    let tol = profiles::zone_tolerance()?;
    let reach = radius + outer;
    if !(radius > tol && inner.is_finite() && outer - inner > tol && reach > tol && reach <= profiles::MAX_COORD) {
        return bad("an edge weld round a circle whose toes are not finite or not apart");
    }
    let (height, shape) = cap_shape(face)?;
    let [n, out] = affine::orthonormal_axes(normal, [1.0, 0.0, 0.0])?;
    let (at, [lo, hi], part) =
        if radius + inner <= tol { (centre, [-reach, reach], Part::Left) } else { (add(centre, scale(out, radius)), [inner, outer], Part::Whole) };
    if let Shape::Concave { dip } = shape
        && dip > (hi - lo) / 2.0
    {
        return Err(EdgeRefusal::ConcaveTooDeep { depth: dip, fits: (hi - lo) / 2.0 });
    }
    let Some(profile) = (Section { n, lo, hi, height, shape, tol }).part_at(at, out, part)? else {
        return bad("an edge weld cap thinner than the zone tolerance");
    };
    // the section's left lies outwards: turned about the way in, as an arc that turns right
    Ok(profiles::revolve_curves(&profile, centre, scale(n, -1.0), TAU, true, None)?)
}
