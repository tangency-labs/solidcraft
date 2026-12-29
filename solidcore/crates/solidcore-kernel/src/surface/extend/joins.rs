//! The joins of a surface that was extended before, written with no more knots than they need
//! ([`with_plain_joins`]).
//!
//! Not upstream. An extension is joined to its source at a knot as many times over as the degree
//! ([`Surface::extended_by_distance`]), so that the source's points stay as they are. A spline is
//! continuous there and no more for any points; that this surface is C1 (Tangent) or C2
//! (Curvature, Natural) across the join is in its points alone, in how each row lies to the
//! two beside it. Tangent and Curvature mirror every row in a plane of its own, which does not keep
//! that (Natural and Ruled treat all rows alike, and do): carried on so past the side beside the
//! first, the surface is creased along the join.
//!
//! With the join's knot `p - 2` times (once below degree 4) the spline is C2 there (at degree 2
//! C1) for any points, so the surface stays as smooth across the join wherever its rows go. The
//! knots taken out are those the surface does not need: the points move by their rounding
//! ([`ROUNDINGS`]). A knot it needs (a crease, or a surface only C1 there) stays, also where it says
//! less than the modelling tolerance: an extension keeps its source.
//!
//! No recursion.

use crate::error::Result;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::srf_basic::Direction;
use crate::nurbs::srf_tool::p2::remove_knot_conditional_with_status;
use crate::surface::surface::{Surface, SurfaceKind};

/// How far a knot taken out may move a point of the net, in units of rounding (`f64::EPSILON`) of the
/// net's point farthest from the origin. What the removal of a join's knots finds on a cubic row grows
/// with how many times longer the span before the join is than the extension: worked out apart in
/// doubles, one to two units each time, 1500 for a span a thousand times as long. Past what this takes
/// in the knot stays, and with it the surface as it was. It is that measurement with some room, not a
/// bound counted from the operations. What holds either way is how far a point may move: 9.1e-13 of
/// the net's size a knot, so a crease lower than that goes as rounding does. The points are rounded in
/// proportion to how far out they are, so this grows with that; the part does not, so [`SMALL`] holds it.
const ROUNDINGS: f64 = 4096.0;

/// The most a knot taken out may move a point by, as a part of the modelling tolerance, however far
/// from the origin the net is: past 1e5 at a tolerance of 1e-6, where [`ROUNDINGS`] would say more.
const SMALL: f64 = 0.1;

/// `s` with every interior knot it has more than `max(1, p - 2)` times (`p` the degree in its
/// direction) taken out down to that, one at a time as long as each moves the surface by no more
/// than its rounding ([`ROUNDINGS`]) and than [`SMALL`] of the tolerance `tol`: the same parameters,
/// the same box. `None` where nothing is taken out, and for any kind but a B-spline (every other keeps
/// its definition).
///
/// # Errors
///
/// Those of the knot removal.
pub(crate) fn with_plain_joins(s: &Surface, tol: f64) -> Result<Option<Surface>> {
    let SurfaceKind::BSpline(spline) = s.kind() else {
        return Ok(None);
    };
    let Some(net) = spline.gw_nurb() else {
        return Ok(None);
    };
    let rounding = ROUNDINGS * f64::EPSILON * net.min_max_weight_pos_vectors().pmax;
    let within = rounding.min(SMALL * tol);
    let mut plain = None;
    for (dir, degree, knots) in [
        (Direction::U, net.p(), net.u_knots()),
        (Direction::V, net.q(), net.v_knots()),
    ] {
        for (knot, spare) in spare_knots(knots, degree) {
            // One removal a call: it works on each row of the net in turn, and one refused at a later
            // row leaves the rows before it moved. What it gives back then is dropped.
            for _ in 0..spare {
                // (a search for a basis maximum that fails takes 1 for it, more than it can be: the
                // removal is held to a stricter bound, not to none)
                let from = plain.as_ref().unwrap_or(net);
                let (out, _) = remove_knot_conditional_with_status(from, knot, 1, within, dir)?;
                if out.removed == 0 {
                    break;
                }
                plain = Some(out.surface);
            }
        }
    }
    Ok(plain.map(|net| Surface::from(BSplineSurface::keeping_knots(&net))))
}

/// The interior knots of `knots` there are more than `max(1, degree - 2)` times, each with how many
/// there are over that.
fn spare_knots(knots: &[f64], degree: usize) -> Vec<(f64, usize)> {
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return Vec::new();
    };
    let needed = degree.saturating_sub(2).max(1);
    let mut counted: Vec<(f64, usize)> = Vec::new();
    for &t in knots.iter().filter(|&&t| t > lo && t < hi) {
        match counted.last_mut() {
            Some((last, times)) if *last == t => *times += 1,
            _ => counted.push((t, 1)),
        }
    }
    counted
        .into_iter()
        .filter(|&(_, times)| times > needed)
        .map(|(t, times)| (t, times - needed))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector2d::Point2;
    use crate::kernel::Kernel;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as Net;
    use crate::nurbs::srf_tool::p1::insert_knots;
    use crate::surface::extend::Continuity;
    use crate::surface::side::BoxSide;

    const TOL: f64 = 1e-6;

    fn kernel() -> Kernel {
        Kernel::default()
    }

    fn knots(s: &Surface) -> [Vec<f64>; 2] {
        let SurfaceKind::BSpline(s) = s.kind() else {
            panic!("a B-spline")
        };
        let net = s.gw_nurb().expect("a net");
        [net.u_knots().to_vec(), net.v_knots().to_vec()]
    }

    fn times(knots: &[f64], t: f64) -> usize {
        knots.iter().filter(|&&x| x == t).count()
    }

    /// The largest distance between two surfaces of one box at 21 by 21 parameters.
    fn apart(a: &Surface, b: &Surface) -> f64 {
        let k = kernel();
        let on = a.natural_uv_domain_with_nurb(&k).expect("a box");
        assert_eq!(on, b.natural_uv_domain_with_nurb(&k).expect("a box"));
        let (lo, hi) = (on.min(), on.max());
        let mut most = 0.0_f64;
        for i in 0..=20 {
            for j in 0..=20 {
                let (s, t) = (f64::from(i) / 20.0, f64::from(j) / 20.0);
                let uv = Point2::new(lo.x + s * (hi.x - lo.x), lo.y + t * (hi.y - lo.y));
                let [p, q] = [a, b].map(|s| s.evaluate_point(&k, uv).expect("a point"));
                most = most.max((p - q).length());
            }
        }
        most
    }

    /// The bicubic patch with `x = 10 i`, `y = 10 j` and heights that no two rows share.
    fn patch() -> Net {
        let heights = [
            [0.0, 4.0, -3.0, 1.0],
            [2.0, 9.0, -8.0, 0.0],
            [-1.0, -7.0, 6.0, 3.0],
            [0.0, 5.0, -4.0, 2.0],
        ];
        let net = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| CPoint::new(10.0 * i as f64, 10.0 * j as f64, heights[i][j], NOW))
                    .collect()
            })
            .collect();
        let one = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        Net::new(net, 3, 3, one.clone(), one).expect("a patch")
    }

    fn surface(net: Net) -> Surface {
        Surface::from(BSplineSurface::from_nurb(net, false))
    }

    /// How far the surface's direction along v turns across `v = at`, as the sine: the largest at
    /// 21 places along u, read 1e-7 to either side (where the smooth surface turns by about that).
    fn turn(s: &Surface, at: f64) -> f64 {
        let k = kernel();
        let on = s.natural_uv_domain_with_nurb(&k).expect("a box");
        let (lo, hi) = (on.min(), on.max());
        let along = |u: f64, v: f64| {
            let h = 1e-7;
            let p = |v: f64| s.evaluate_point(&k, Point2::new(u, v)).expect("a point");
            let d = p(v + h) - p(v);
            d * (1.0 / d.length())
        };
        (0..=20)
            .map(|i| lo.x + f64::from(i) / 20.0 * (hi.x - lo.x))
            .map(|u| along(u, at - 1e-7).cross(along(u, at)).length())
            .fold(0.0, f64::max)
    }

    /// A patch carried on past its high v side Curvature and then past its high u side, the
    /// distances 5 and 5: joined at a knot three times over the second one creases it along the
    /// first join, by more than a degree (a sine of 0.0175; 14 degrees worked out apart); with the join's knot there once it
    /// does not, and the surface is the one it was to its rounding.
    #[test]
    fn a_surface_is_not_creased_along_an_earlier_join() {
        let k = kernel();
        let past = |s: &Surface, side| {
            let dom = s.natural_uv_domain_with_nurb(&k).expect("a box");
            s.extended_by_distance(&k, &dom, side, Continuity::Curvature, 5.0)
                .expect("an extension")
                .expect("one longer than nothing")
                .surface
        };
        let one = past(&surface(patch()), BoxSide::VMax);
        assert_eq!(times(&knots(&one)[1], 1.0), 3);
        let plain = with_plain_joins(&one, TOL)
            .expect("a removal")
            .expect("a plain join");
        assert_eq!(times(&knots(&plain)[1], 1.0), 1);
        assert_eq!(knots(&plain)[0], knots(&one)[0]);
        assert!(apart(&one, &plain) < 1e-11, "{}", apart(&one, &plain));
        let creased = turn(&past(&one, BoxSide::UMax), 1.0);
        let smooth = turn(&past(&plain, BoxSide::UMax), 1.0);
        assert!(creased > 0.0175 && smooth < 1e-5, "{creased} {smooth}");
    }

    /// Knots put into a surface at 0.5 three times in u, and at 0.25 once in v: two of the three
    /// come out, the others stay. A crease made there (one point of the middle row moved) stays
    /// whole, and a surface of single knots is left as it is.
    #[test]
    fn only_knots_that_say_nothing_are_taken_out() {
        let net = insert_knots(&patch(), &[0.5, 0.5, 0.5], Direction::U).expect("knots");
        let net = insert_knots(&net, &[0.25], Direction::V).expect("a knot");
        let whole = surface(net.clone());
        let plain = with_plain_joins(&whole, TOL)
            .expect("a removal")
            .expect("fewer knots");
        let [u, v] = knots(&plain);
        assert_eq!((times(&u, 0.5), times(&v, 0.25)), (1, 1));
        assert!(apart(&whole, &plain) < 1e-11);
        assert!(with_plain_joins(&plain, TOL)
            .expect("nothing to do")
            .is_none());

        // rows 0 to 6: the one on the crease is row 3
        let mut points = net.cpts();
        for c in &mut points[3] {
            c.z += 1.0;
        }
        let (u, v) = (net.u_knots().to_vec(), net.v_knots().to_vec());
        let creased = surface(Net::new(points, 3, 3, u, v).expect("a creased patch"));
        assert!(with_plain_joins(&creased, TOL)
            .expect("a refusal")
            .is_none());
    }

    /// A crease a billionth high, far below the modelling tolerance and far above the rounding of a net
    /// 30 across, is part of the surface: none of its knots is taken out.
    #[test]
    fn a_crease_below_the_tolerance_keeps_its_knots() {
        let net = insert_knots(&patch(), &[0.5, 0.5, 0.5], Direction::U).expect("knots");
        let mut points = net.cpts();
        for c in &mut points[3] {
            c.z += 1e-9;
        }
        let (u, v) = (net.u_knots().to_vec(), net.v_knots().to_vec());
        let creased = surface(Net::new(points, 3, 3, u, v).expect("a creased patch"));
        assert!(with_plain_joins(&creased, TOL)
            .expect("a refusal")
            .is_none());
    }

    /// A crease 1e-12 high on that net, less than the 3.9e-11 its rounding is taken as, is not told from
    /// one: the two spare knots go, and the surface is where it was to that.
    #[test]
    fn a_crease_within_the_rounding_goes_and_moves_nothing_farther() {
        let net = insert_knots(&patch(), &[0.5, 0.5, 0.5], Direction::U).expect("knots");
        let mut points = net.cpts();
        for c in &mut points[3] {
            c.z += 1e-12;
        }
        let (u, v) = (net.u_knots().to_vec(), net.v_knots().to_vec());
        let creased = surface(Net::new(points, 3, 3, u, v).expect("a creased patch"));
        let plain = with_plain_joins(&creased, TOL)
            .expect("a removal")
            .expect("fewer knots");
        assert_eq!(times(&knots(&plain)[0], 0.5), 1);
        assert!(apart(&creased, &plain) < 1e-11);
    }

    /// A crease 1e-5 high, ten times the tolerance, on that net a billion from the origin, where
    /// [`ROUNDINGS`] of its size would be 9e-4: the surface keeps it, whole.
    #[test]
    fn a_crease_past_the_tolerance_keeps_its_knots_far_from_the_origin() {
        let net = insert_knots(&patch(), &[0.5, 0.5, 0.5], Direction::U).expect("knots");
        let mut points = net.cpts();
        for c in points.iter_mut().flatten() {
            c.x += 1e9;
        }
        for c in &mut points[3] {
            c.z += 1e-5;
        }
        let (u, v) = (net.u_knots().to_vec(), net.v_knots().to_vec());
        let creased = surface(Net::new(points, 3, 3, u, v).expect("a creased patch"));
        assert!(with_plain_joins(&creased, TOL)
            .expect("a refusal")
            .is_none());
    }

    /// Degree 3 by 1, `x = i / 2`, `y = j`, and a height only at `j = 1` from the sixth row on, over
    /// the knot 0.5 three times: the two rows of points along v allow different numbers of removals.
    /// The first is flat and loses the spare knots; the second does not, and the surface stays where
    /// it was: at (0.75, 0.5) `N3 .. N6` of the Bezier span are 1/8, 3/8, 3/8, 1/8, so
    /// `x = (3 + 12 + 15 + 6) / 16`, that is 2.25, and the height is half of 3/8 + 1/8.
    #[test]
    fn a_removal_one_row_refuses_moves_no_other_row() {
        let net = (0..7)
            .map(|i| {
                (0..2)
                    .map(|j| {
                        let z = if i >= 5 { f64::from(j) } else { 0.0 };
                        CPoint::new(0.5 * f64::from(i), f64::from(j), z, NOW)
                    })
                    .collect()
            })
            .collect();
        let u = vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
        let whole = surface(Net::new(net, 3, 1, u, vec![0.0, 0.0, 1.0, 1.0]).expect("a net"));
        let plain = with_plain_joins(&whole, TOL).expect("a removal");
        let s = plain.as_ref().unwrap_or(&whole);
        let p = s
            .evaluate_point(&kernel(), Point2::new(0.75, 0.5))
            .expect("a point");
        let off = (p - crate::math::Point3::new(2.25, 0.5, 0.25)).length();
        assert!(off < 1e-11, "{p:?}");
        assert!(apart(&whole, s) < 1e-11, "{}", apart(&whole, s));
    }
}
