//! The mitre of two offset faces along an edge whose faces are tangent at its ends (not
//! upstream).
//!
//! A loft's faces share their tangent planes where the loft passes a section and meet at a small
//! angle between. Offset by `d`, two such faces still meet along the edge, about `d θ / 2` to the
//! side of the edge's own offsets for faces `θ` apart there, but their intersection has a second
//! branch wherever they curve differently, about `θ / (k1 - k2)` away, and the two branches run
//! into each other where `θ` vanishes. A marched intersection starts at the edge's ends, in that
//! node, and can come back with the other branch, or with scraps of the right one. The mitre
//! itself is smooth through every such point: at each station of the edge it is the root of the
//! two offsets next to the edge's own two offset points, which are on both faces already where
//! `θ` is zero. So it is solved from the edge, one station at a time.
//!
//! What is made here is an offer: its caller installs it only where the curve lifted from it is
//! proved on both offsets.

use super::{ignore_soft, Curve, EvaluateFlags, Kernel, Point2, Point3, Result, Surface, Vec3};
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_fit::p1::ParamMethod;

/// The most steps one station takes; the steps converge quadratically, so a station that needs
/// more is at no simple crossing.
const MAX_STEPS: usize = 16;

/// How many spans the mitre is interpolated over: the first of these whose curve passes the
/// stations halfway between its own.
const SPANS: [usize; 3] = [32, 128, 512];

/// How far the mitre may pass a station along both offsets, in the tolerances it is off them by
/// at most. Where the offsets are nearly tangent between the edge's ends, as two sides of a loft are
/// where they turn from meeting outward to meeting inward, the
/// place of their crossing across the edge is only as certain as their own points over the small
/// angle between them (at 0.002 it was 8e-5 mm to the side and 2e-7 off either), and any place
/// there is as good.
pub(super) const ALONG: f64 = 1000.0;

/// A surface's point, partial derivatives and unit normal at one parameter pair.
struct Frame {
    point: Point3,
    du: Vec3,
    dv: Vec3,
    normal: Vec3,
}

impl Frame {
    /// `None` where the surface has no normal.
    fn at(k: &Kernel, surface: &Surface, uv: Point2) -> Result<Option<Self>> {
        let Some(d) = ignore_soft(surface.evaluate(k, uv, 1, 1, EvaluateFlags::default()))? else {
            return Ok(None);
        };
        let of = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
        let (Some(point), Some(du), Some(dv)) = (of(0, 0), of(1, 0), of(0, 1)) else {
            return Ok(None);
        };
        Ok(du.cross(dv).unitize().ok().map(|normal| Self {
            point,
            du,
            dv,
            normal,
        }))
    }

    /// The step in the parameters whose image in the tangent plane is nearest `by`.
    fn step(&self, by: Vec3) -> Option<Point2> {
        let (uu, uv, vv) = (
            self.du.dot(self.du),
            self.du.dot(self.dv),
            self.dv.dot(self.dv),
        );
        let det = uu * vv - uv * uv;
        let (a, b) = (by.dot(self.du), by.dot(self.dv));
        (det > 0.0).then(|| Point2::new((a * vv - b * uv) / det, (b * uu - a * uv) / det))
    }
}

/// The parameters, on the first surface, of the point both `surfaces` share next to their points
/// at `uv`, in the plane through the middle of those two points across `along`. `None` where the
/// steps do not settle there: the crossing they lead to is another one, or there is none. The
/// crossing is between the two offset points, to within `tol`.
///
/// Each step goes to the point the two tangent planes and the station's plane share, solved from
/// the sum and the difference of the normals: these stay apart as the normals come together, and
/// the difference's side of the equations vanishes with it.
fn station(
    k: &Kernel,
    surfaces: [&Surface; 2],
    uv: [Point2; 2],
    along: Vec3,
    tol: f64,
) -> Result<Option<Point2>> {
    let [mut a, mut b] = uv;
    let mut start: Option<(Point3, f64)> = None;
    for _ in 0..MAX_STEPS {
        let (Some(fa), Some(fb)) = (Frame::at(k, surfaces[0], a)?, Frame::at(k, surfaces[1], b)?)
        else {
            return Ok(None);
        };
        let half = (fa.point - fb.point) * 0.5;
        let middle = fb.point + half;
        let apart = 2.0 * half.length();
        let (centre, reach) = *start.get_or_insert((middle, apart));
        if apart <= EFF_ZERO {
            // the mitre is between the two offset points; the other branch is not
            return Ok((middle.distance(centre) <= reach + tol).then_some(a));
        }
        let (sum, difference) = (fa.normal + fb.normal, fa.normal - fb.normal);
        let across = [
            sum.cross(difference),
            difference.cross(along),
            along.cross(sum),
        ];
        let volume = along.dot(across[0]);
        if volume == 0.0 || !volume.is_finite() {
            return Ok(None);
        }
        let to = (across[0] * along.dot(centre - middle)
            + across[1] * difference.dot(half)
            + across[2] * sum.dot(half))
            * (1.0 / volume);
        let (Some(da), Some(db)) = (fa.step(to - half), fb.step(to + half)) else {
            return Ok(None);
        };
        a = Point2::new(a.x + da.x, a.y + da.y);
        b = Point2::new(b.x + db.x, b.y + db.y);
        if ![a.x, a.y, b.x, b.y].iter().all(|x| x.is_finite()) {
            return Ok(None);
        }
    }
    Ok(None)
}

/// The mitre of the offset faces `surfaces` along the edge whose UV curves on them are `uv`, as a
/// UV curve on the first with that one's parameters. The offsets are to meet at the edge's ends,
/// which are kept. The curve runs through evenly spaced stations, of a number at which it is within
/// `tol` of both offsets at the stations halfway between them too ([`SPANS`]), and next to these
/// ([`ALONG`]). `None` where a station has no crossing next to the edge, or no such number is
/// enough.
///
/// # Errors
///
/// Those of the evaluations that cannot be ignored, and of the interpolation.
pub(super) fn mitre_uv_curve(
    k: &Kernel,
    surfaces: [&Surface; 2],
    uv: [&Curve; 2],
    tol: f64,
) -> Result<Option<BSplineCurve>> {
    let [first, second] = uv;
    let over = first.natural_interval();
    let at = |uv: &Curve, f: f64| -> Result<(Point2, Vec3)> {
        let d = uv.evaluate(k, uv.natural_interval().evaluate(f), 1, true, true)?;
        let get = |i: usize| d.get(i).copied().unwrap_or(Vec3::ZERO);
        Ok((Point2::new(get(0).x, get(0).y), get(1)))
    };
    // the second face's UV curve may run the other way
    let image = |f: f64| -> Result<Point3> { surfaces[1].evaluate_point(k, at(second, f)?.0) };
    let start = surfaces[0].evaluate_point(k, at(first, 0.0)?.0)?;
    let reversed = start.distance(image(1.0)?) < start.distance(image(0.0)?);
    let solve = |f: f64| -> Result<Option<Point2>> {
        let (a, da) = at(first, f)?;
        if f <= 0.0 || f >= 1.0 {
            return Ok(Some(a));
        }
        let (b, _) = at(second, if reversed { 1.0 - f } else { f })?;
        let Some(frame) = Frame::at(k, surfaces[0], a)? else {
            return Ok(None);
        };
        let Ok(along) = (frame.du * da.x + frame.dv * da.y).unitize() else {
            return Ok(None);
        };
        station(k, surfaces, [a, b], along, tol)
    };
    'spans: for spans in SPANS {
        let (mut params, mut points) = (Vec::new(), Vec::new());
        for i in 0..=spans {
            let f = i as f64 / spans as f64;
            let Some(found) = solve(f)? else {
                return Ok(None);
            };
            params.push(over.evaluate(f));
            points.push(Point3::new(found.x, found.y, 0.0));
        }
        let curve = BSplineCurve::create_interpolating_curve_with_params(
            ParamMethod::ChordLength,
            2,
            3,
            &points,
            &[],
            None,
            false,
            Some(&params),
        )?;
        let offered = Curve::from(curve.clone());
        for i in 0..spans {
            let f = (i as f64 + 0.5) / spans as f64;
            let Some(found) = solve(f)? else {
                return Ok(None);
            };
            let p = offered.evaluate_point(k, over.evaluate(f))?;
            let on = surfaces[0].evaluate_point(k, Point2::new(p.x, p.y))?;
            let by = on - surfaces[0].evaluate_point(k, found)?;
            // (the normal of the second offset beside the station: `by` is along the first)
            let (b, _) = at(second, if reversed { 1.0 - f } else { f })?;
            let Some(other) = Frame::at(k, surfaces[1], b)? else {
                return Ok(None);
            };
            let near = by.dot(other.normal).abs() <= tol && by.length() <= ALONG * tol;
            if !near {
                continue 'spans;
            }
        }
        return Ok(Some(curve));
    }
    Ok(None)
}
