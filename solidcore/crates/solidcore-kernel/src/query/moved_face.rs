//! Whether a face moved off its surface would run through the rest of its body.

use crate::error::{Result, SolidError};
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::knots::Side;
use crate::nurbs::srf_basic::Surface;
use crate::query::brep::{face_hits_kept, KeptRays, Ray};
use crate::topology::Brep;

const OP: &str = "query::moved_face_meets";

/// The most points along each parameter whose way is followed.
const MOST: usize = 40;

/// Whether the face of `b` on `from`, moved to `to` (a surface on the same box), meets any face of
/// `b` on its way: it would run through another side of the body, or touch it.
///
/// Each point goes straight from its place on `from` to its place on `to`, and the way is followed
/// as a ray ([`face_hits_kept`]) against every face. `points` along each parameter are looked at,
/// in at most [`MOST`] by [`MOST`] blocks, and the ray is that of the point of the block that goes
/// farthest: where the face reaches deepest. It is a sample, not a proof: a part of the body
/// narrower than a block, between two of the ways, is not seen.
///
/// # Errors
/// `Cancelled` when `k` is cancelled; those of the evaluation and of the rays.
pub fn moved_face_meets(
    k: &Kernel,
    b: &mut Brep,
    from: &Surface,
    to: &Surface,
    points: [usize; 2],
) -> Result<bool> {
    let clearance = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let number = |n: usize| {
        u32::try_from(n)
            .map(f64::from)
            .map_err(|_| SolidError::invalid_input(OP, "a count past the kernel's"))
    };
    let [nu, nv] = points;
    let (fu, fv) = (number(nu.max(1))?, number(nv.max(1))?);
    let place = |s: &Surface, a: f64, c: f64| {
        let at = s.parameter_bounds();
        s.eval(
            at.ul + (at.ur - at.ul) * a,
            at.vb + (at.vt - at.vb) * c,
            Side::Left,
            Side::Left,
        )
    };
    let block = |n: usize| n.div_ceil(MOST).max(1);
    let (bu, bv) = (block(nu), block(nv));
    let mut kept = KeptRays::default();
    for i0 in (0..nu).step_by(bu) {
        for j0 in (0..nv).step_by(bv) {
            k.check_cancelled(OP)?;
            let mut deepest: Option<(Vec3, Vec3, f64)> = None;
            for i in i0..(i0 + bu).min(nu) {
                for j in j0..(j0 + bv).min(nv) {
                    // the middles of a grid of cells: never on the face's sides
                    let (a, c) = ((number(i)? + 0.5) / fu, (number(j)? + 0.5) / fv);
                    let p = place(from, a, c)?;
                    let way = place(to, a, c)? - p;
                    let far = way.length();
                    if deepest.is_none_or(|(_, _, d)| far > d) {
                        deepest = Some((p, way, far));
                    }
                }
            }
            let Some((p, way, far)) = deepest.filter(|(_, _, far)| *far > clearance) else {
                continue;
            };
            let hits = face_hits_kept(k, b, Ray::new(p, way)?, &mut kept)?;
            if hits
                .iter()
                .any(|h| h.distance > clearance && h.distance <= far + clearance)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
