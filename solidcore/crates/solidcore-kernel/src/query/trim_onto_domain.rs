//! A proved bound on how far a surface's point under a UV trim moves when the trim is put back on
//! a domain it runs a little past (not upstream, solidcraft#32235): what tells a boundary that is
//! on a side of its surface to the rounding of its coordinates from one that runs past it.

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::nurbs::math::{CPoint, NOW};
use crate::query::curve_surface_gap::NetSurface;
use crate::surface::surface::Surface;
use cad_geom::interval::next_up;

/// How far a trim is from a domain ([`trim_onto_domain`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OntoDomain {
    /// At most how far the surface's point under the trim moves, at any parameter, when each of
    /// the trim's points is put on the nearest point of the domain; 0 for a trim on it.
    pub shift: f64,
    /// Whether the trim's control points leave the domain along u and along v.
    pub past: [bool; 2],
}

/// The [`OntoDomain`] of `trim` on `surface`, which reaches past `domain` wherever the trim does.
///
/// A polynomial B-spline is, on each knot span, a convex combination of the span's `p + 1`
/// control points. So a point of it there lies in their box, and past each side of the domain by
/// no more than they do: put on the domain it moves along u by at most their largest overrun,
/// at a v of the box, and then along v by at most theirs, at a u of the box put on the domain.
/// Each move stays in the strip between the side and the box's own, and moves the surface by at
/// most its length times the largest first partial over the strip, enclosed in interval
/// arithmetic ([`NetSurface::partials_about`]). A span's bound is the sum over the sides it passes, and
/// the trim's the largest of its spans'. Taking the spans apart matters beside a pole, where a
/// length is many more parameters along the side that is the pole than away from it.
///
/// `None` where nothing is proved: a trim that is no polynomial B-spline, a surface that is not
/// its exact net, or a strip whose partials are not enclosed.
///
/// # Errors
///
/// Those of reading the surface's net, and a cancelled kernel.
pub fn trim_onto_domain(
    k: &Kernel,
    surface: &Surface,
    trim: &Curve,
    domain: &Extent2d,
) -> Result<Option<OntoDomain>> {
    k.check_cancelled("query::trim_onto_domain")?;
    let Some(nurb) = trim.b_spline_base().and_then(|base| base.gw_nurb()) else {
        return Ok(None);
    };
    let points = nurb.cpts();
    if points
        .iter()
        .any(|c| c.w != NOW || !c.x.is_finite() || !c.y.is_finite())
    {
        return Ok(None);
    }
    let (u, v) = (domain.u_interval(), domain.v_interval());
    let (u_side, v_side) = ([u.min(), u.max()], [v.min(), v.max()]);
    let past = |[lo, hi]: [f64; 2], of: fn(&CPoint) -> f64| {
        points.iter().map(of).any(|x| x < lo || x > hi)
    };
    let mut onto = OntoDomain {
        shift: 0.0,
        past: [past(u_side, |c| c.x), past(v_side, |c| c.y)],
    };
    if onto.past == [false; 2] {
        return Ok(Some(onto));
    }
    let probe = [Point2::new(u.min(), v.min()), Point2::new(u.max(), v.max())];
    let Some(net) = NetSurface::of_exact(k, surface, &probe)? else {
        return Ok(None);
    };
    // At most how far the surface moves when the points whose range in parameter `d` is `[from, to]`,
    // and in the other `across`, go onto `[lo, hi]` along `d`
    let moved = |d: Along, [from, to]: [f64; 2], [lo, hi]: [f64; 2], across: [f64; 2]| {
        let mut shift = Ivl::from(0.0);
        for [a, b] in [[from, lo], [hi, to]] {
            if a < b {
                let Some(speed) = largest_partial(k, surface, &net, d, [a, b], across)? else {
                    return Ok(None);
                };
                shift = shift + (Ivl::from(b) - Ivl::from(a)) * Ivl::from(speed);
            }
        }
        Result::Ok(Some(shift))
    };
    let (degree, knots) = (nurb.degree(), nurb.knots());
    let spans = knots.iter().zip(knots.iter().skip(1)).skip(degree);
    let nets = (0..).map_while(|i| points.get(i..=i + degree));
    for (span, (start, end)) in nets.zip(spans) {
        if start >= end {
            continue;
        }
        let over = |of: fn(&CPoint) -> f64| {
            span.iter()
                .map(of)
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| {
                    [lo.min(x), hi.max(x)]
                })
        };
        let (us, vs) = (over(|c| c.x), over(|c| c.y));
        let [lo, hi] = u_side;
        let us_on = us.map(|x| x.max(lo).min(hi));
        let (Some(along_u), Some(along_v)) = (
            moved(Along::U, us, u_side, vs)?,
            moved(Along::V, vs, v_side, us_on)?,
        ) else {
            return Ok(None);
        };
        onto.shift = onto.shift.max((along_u + along_v).hi);
    }
    Ok(onto.shift.is_finite().then_some(onto))
}

/// The parameter a point moves along.
#[derive(Clone, Copy)]
enum Along {
    U,
    V,
}

/// At most `|dS/du|` or `|dS/dv|`, the partial along `d`, over the parameter box of `along` in `d`
/// and `across` in the other parameter, `None` where it is not enclosed. The net is taken about the
/// surface's own point at the middle of the box, so the enclosure's width follows the box's
/// size, not the distance from the origin: a rational net's partial is a difference of terms as
/// large as its coordinates.
///
/// # Errors
///
/// Those of evaluating the surface.
fn largest_partial(
    k: &Kernel,
    surface: &Surface,
    net: &NetSurface<'_>,
    d: Along,
    along: [f64; 2],
    across: [f64; 2],
) -> Result<Option<f64>> {
    let (over_u, over_v) = match d {
        Along::U => (along, across),
        Along::V => (across, along),
    };
    let middle = |[lo, hi]: [f64; 2]| lo + 0.5 * (hi - lo);
    let about = surface.evaluate_point(k, Point2::new(middle(over_u), middle(over_v)))?;
    let [x, y] = [over_u, over_v].map(|[lo, hi]| Ivl { lo, hi });
    let z = Ivl::from(0.0);
    let Ok((partials, slack)) =
        net.partials_about(&[V3 { x, y, z }], 1, 0, [about.x, about.y, about.z])
    else {
        return Ok(None);
    };
    let partial = match d {
        Along::U => partials.at(1, 0),
        Along::V => partials.at(0, 1),
    };
    let size = (partial.x * partial.x + partial.y * partial.y + partial.z * partial.z).hi;
    // (slack: a box past the net's own range, over which the partials alone do not hold; the
    // root's rounding is one part in 2^53)
    Ok((slack == 0.0 && size.is_finite())
        .then(|| next_up(crate::geom::vector3d::sqrt(size) * (1.0 + 2.0 * f64::EPSILON))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::crv_basic::Curve as Nurb;
    use crate::nurbs::math::NOZ;
    use crate::nurbs::srf_basic::Surface as Net;

    /// `S(u, v) = (100000 + u, -200000 + v, 50000 + 100 (u^2 - 1) v (1 - v))` over
    /// `[0, 2] x [0, 1]`: on `u = 1` it is a straight line, and past it by `e` the middle of the
    /// line rises by `50 e` while its ends do not.
    fn arched() -> Surface {
        let z = [-100.0, -100.0, 300.0];
        let rows = z.iter().zip([0.0, 1.0, 2.0]).map(|(&z, u)| {
            let at = |v: f64, z: f64| CPoint::new(1e5 + u, -2e5 + v, 5e4 + z, NOW);
            vec![at(0.0, 0.0), at(0.5, 0.5 * z), at(1.0, 0.0)]
        });
        let ends = |t: f64| vec![0.0, 0.0, 0.0, t, t, t];
        let net = Net::new(rows.collect(), 2, 2, ends(2.0), ends(1.0)).unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&net))
    }

    fn line(from: [f64; 2], to: [f64; 2]) -> Curve {
        let points = [from, to].map(|p| CPoint::new(p[0], p[1], NOZ, NOW));
        let nurb = Nurb::new(points.to_vec(), 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        Curve::from(BSplineCurve::from_nurb(nurb, 2, false))
    }

    /// A trim along `u = 1 + 1e-10`, with the domain ending at 1: at its two control points the
    /// surface is 1e-10 from the side, and at the middle 5e-9. The bound is of the middle.
    #[test]
    fn the_shift_onto_a_domain_covers_a_trim_between_its_control_points() {
        let (k, s) = (Kernel::default(), arched());
        let domain = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let at = |u: f64, v: f64| s.evaluate_point(&k, Point2::new(u, v)).unwrap();
        let e = 1e-10;
        let ends = (at(1.0 + e, 0.0) - at(1.0, 0.0)).length();
        assert!(ends < 1.5e-10, "{ends:e}");
        let past = line([1.0 + e, 0.0], [1.0 + e, 1.0]);
        let onto = trim_onto_domain(&k, &s, &past, &domain).unwrap().unwrap();
        assert_eq!(onto.past, [true, false]);
        assert!(onto.shift >= 5e-9 && onto.shift < 2.1e-8, "{onto:?}");
        // on the domain nothing moves
        let on = line([1.0, 0.0], [1.0, 1.0]);
        let onto = trim_onto_domain(&k, &s, &on, &domain).unwrap().unwrap();
        assert_eq!((onto.shift, onto.past), (0.0, [false; 2]));
        // past v = 1 the surface itself ends, so nothing is proved there
        let beyond = line([0.5, 0.9], [0.5, 1.0 + e]);
        assert_eq!(trim_onto_domain(&k, &s, &beyond, &domain).unwrap(), None);
    }
}
