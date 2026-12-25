//! A body swept or lofted from an outline that came out facing in, because the outline crosses
//! itself a hair beside a corner, turned to face out (#39380).
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`face_outward`] | (none) |
//!
//! Deviations: none (new code).

use crate::curve::curve::{Curve, CurveKind};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::mass::enclosure::{volume_sign_within_cells, VolumeSign};
use crate::topology::brep::p1::{faces, swap_reflection_shells};
use crate::topology::brep::p3::brep_copy;
use crate::topology::Brep;
use crate::Result;

/// Why a closed body swept or lofted from an outline is refused where its faces face in and it
/// can't be turned ([`face_outward`]; SMLib's own sweeps refuse it with the same words).
pub const CROSSES_ITSELF: &str = "the profile crosses itself beside a corner";

/// Most cells [`face_outward`] reads a body's volume in.
const SWEPT_SIGN_CELLS: usize = 1 << 12;

/// A curve turns tightly at its end where its radius of curvature there is below this much of the
/// curve's size.
const TIGHT_END: f64 = 1e-3;

/// Two curve ends of an outline no farther apart than this are one corner of it.
const ONE_CORNER: f64 = 1e-4;

/// Turns the closed `body`, swept or lofted in `k` from the outline (or outlines) `profile`, to
/// face out where it is proved to have a negative volume. An outline that crosses itself a hair beside a corner gives
/// walls that, read there, face the wrong way: the space inside is then taken for the space
/// outside, and the body has no volume, though it is a closed manifold and passes the validity
/// check, which reads the walls at the same place (tangency-labs/solidcraft#39380). Its walls are
/// the right ones: each face's two uses trade shells ([`swap_reflection_shells`], as a mirror
/// turns a body round), and it encloses the outline's volume. It is turned only where that is then
/// proved positive. Cut from, joined to or intersected with another body it then gives the right
/// one. The validity check, which still reads its walls at the crossing, refuses it as a body of its own.
///
/// The volume is read only where the outline may cross itself so ([`may_cross_at_a_corner`]), as
/// it can take as long as the sweep, and on a copy, as reading it makes the trims a face lacks,
/// which can widen the body's tolerances. A body whose sign is not proved within
/// [`SWEPT_SIGN_CELLS`] is left as it is.
///
/// `false` for a body that is proved to face in and can't be turned: it is no solid to go on with,
/// and may be left half turned.
///
/// # Errors
/// The kernel's cancellation, and a curve's failure to give its control points.
pub fn face_outward(k: &mut Kernel, body: &mut Brep, profile: &[Curve]) -> Result<bool> {
    if !may_cross_at_a_corner(profile)?
        || !matches!(sign_of(k, body)?, Some(VolumeSign::Negative(_)))
    {
        return Ok(true);
    }
    let turned = faces(body, None)?
        .into_iter()
        .try_for_each(|f| swap_reflection_shells(body, f));
    body.refresh_cached_topology();
    Ok(turned.is_ok() && matches!(sign_of(k, body)?, Some(VolumeSign::Positive(_))))
}

/// The sign of `body`'s volume, read on a copy; `None` where it can't be read.
fn sign_of(k: &mut Kernel, body: &Brep) -> Result<Option<VolumeSign>> {
    let sign = brep_copy(k, body)
        .and_then(|mut copy| volume_sign_within_cells(k, &mut copy, SWEPT_SIGN_CELLS));
    match sign {
        Ok(sign) => Ok(Some(sign)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Whether two curves of `profile` that meet at a corner are not proved to meet nowhere else, or
/// one turns there within a hair ([`TIGHT_END`]), where its wall read there can face either way.
///
/// A B-spline with positive weights lies in the convex hull of its control points, so in the
/// convex cone they span from its end. Where a plane through the corner has one curve's other
/// control points on one side and the other curve's on the other, the cones share the corner
/// alone. The plane tried is square to the difference of the two cones' mean directions; where it
/// does not part them (a sharp corner, a curve that bends far round) nothing is proved.
///
/// The radius at the end of a B-spline whose first two legs are `a` and `b` is of the order of
/// `|a|³ / |a x b|`.
///
/// # Errors
/// A curve's failure to give its control points.
fn may_cross_at_a_corner(profile: &[Curve]) -> Result<bool> {
    // each curve end, with the unit directions from it to the curve's other control points
    let mut ends: Vec<(Point3, Vec<Vec3>)> = Vec::new();
    for c in profile {
        let points = match c.kind() {
            CurveKind::Line(l) => l.base_with_nurb()?.control_polygon()?.0,
            CurveKind::BSpline(b) => b.control_polygon()?.0,
            CurveKind::Ellipse(e) => e.base().control_polygon()?.0,
            _ => return Ok(true),
        };
        let (Some(&start), Some(&end)) = (points.first(), points.last()) else {
            return Ok(true);
        };
        // a whole circle or ellipse meets itself smoothly and nowhere else
        if matches!(c.kind(), CurveKind::Ellipse(_)) && (end - start).length() <= ONE_CORNER {
            continue;
        }
        let size = points
            .iter()
            .fold(0.0, |far, p| (*p - start).length().max(far));
        let tight = |p: Point3, q: Point3, r: Point3| {
            let (a, b) = (q - p, r - q);
            // (a leg of no length counts)
            a.length() * a.length() * a.length() <= TIGHT_END * size * a.cross(b).length()
        };
        let turns = match points.as_slice() {
            [p, q, r, ..] if tight(*p, *q, *r) => true,
            [.., r, q, p] => tight(*p, *q, *r),
            _ => false,
        };
        if turns {
            return Ok(true);
        }
        if closes_smoothly(&points) {
            continue;
        }
        for at in [start, end] {
            let out = points.iter().map(|p| *p - at);
            let out = out.filter(|d| d.length() > 0.0).map(|d| d / d.length());
            ends.push((at, out.collect()));
        }
    }
    ends.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    let mean = |d: &[Vec3]| d.iter().fold(Vec3::ZERO, |sum, d| sum + *d) / d.len().max(1) as f64;
    for (i, (at, one)) in ends.iter().enumerate() {
        let near = ends.iter().skip(i + 1);
        for (other_at, other) in near.take_while(|e| e.0.x - at.x <= ONE_CORNER) {
            if (*other_at - *at).length() > ONE_CORNER {
                continue;
            }
            let across = mean(one) - mean(other);
            let apart = one.iter().all(|d| d.dot(across) > 1e-9)
                && other.iter().all(|d| d.dot(across) < -1e-9);
            if !apart {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the curve with these control points ends where it starts and runs on there in the same
/// direction, as a circle written as one B-spline does: its seam is no corner of the outline.
fn closes_smoothly(points: &[Point3]) -> bool {
    let [start, after, .., before, end] = points else {
        return false;
    };
    let (out, back) = (*after - *start, *before - *end);
    (*end - *start).length() <= ONE_CORNER
        && out.dot(back) < 0.0
        && out.cross(back).length() <= 1e-9 * out.length() * back.length()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::Line;
    use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};

    fn line(a: [f64; 2], b: [f64; 2]) -> Curve {
        let at = |p: [f64; 2]| Point3::new(p[0], p[1], 0.0);
        Curve::from(Line::create_line_segment(3, at(a), at(b), None).unwrap())
    }

    fn cubic(points: [[f64; 2]; 4]) -> Curve {
        let points = points.map(|p| Point3::new(p[0], p[1], 0.0));
        let data = CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[4, 4],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        };
        Curve::from(BSplineCurve::create_canonical(&data).unwrap())
    }

    /// The corners of a square, and of a bow whose handles leave its chord to one side, are
    /// parted. A handle past the next curve (it crosses that line beside the corner) is not, nor
    /// are two curves that leave a corner in one direction.
    #[test]
    fn only_corners_whose_curves_are_parted_are_cleared() {
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let square: Vec<Curve> = (0..4)
            .map(|i| line(square[i], square[(i + 1) % 4]))
            .collect();
        assert!(!may_cross_at_a_corner(&square).unwrap());

        let closed = |handle: [f64; 2]| {
            let bow = cubic([[0.0, 0.0], handle, [3.0, 2.0], [4.0, 0.0]]);
            let (left, right) = (line([4.0, 0.0], [2.0, -4.0]), line([2.0, -4.0], [0.0, 0.0]));
            [bow, left, right]
        };
        assert!(!may_cross_at_a_corner(&closed([1.0, 2.0])).unwrap());
        // one closed curve: its seam at (0, 0) runs straight on, then turns by a right angle
        let loop_of = |last| cubic([[0.0, 0.0], [3.0, 0.0], last, [0.0, 0.0]]);
        assert!(!may_cross_at_a_corner(&[loop_of([-3.0, 0.0])]).unwrap());
        assert!(may_cross_at_a_corner(&[loop_of([0.0, 3.0])]).unwrap());
        assert!(may_cross_at_a_corner(&closed([0.01, -0.05])).unwrap());
        // parted, but turning within a hair of the corner
        assert!(may_cross_at_a_corner(&closed([-0.001, 0.003])).unwrap());
        assert!(may_cross_at_a_corner(&[
            line([0.0, 0.0], [4.0, 0.0]),
            line([0.0, 0.0], [5.0, 0.0])
        ])
        .unwrap());
    }
}
