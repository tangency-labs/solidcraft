//! The crease of a round with a bore square to it that reaches only just past the round's
//! rail (not upstream, #32233), in closed form.
//!
//! The round is the cylinder of radius `R` about an axis `a`, the bore the cylinder of radius
//! `r` about an axis `w` square to it, opening on the plane the round is tangent to at its
//! rail. With `s` the distance from the rail towards the round, the round lies
//! `h(s) = R - sqrt(R^2 - s^2)` under that plane. A bore reaching `g` past the rail meets it
//! only at `0 <= s <= g`, so the whole crease is within `h(g)` (about `g^2 / 2R`) of the
//! bore's rim: 6e-13 for `g = 1e-4` on a round of 8000. The general intersection follows such
//! a crease only in part, and a sheet not cut all along it has no boundary there.
//!
//! The crease is exact in every direction but the depth, where `h = s^2 / 2R + h^2 / 2R`: with
//! `s^2 / 2R` for the depth it is a rational quartic on the bore, off the round by `h^2 / 2R`.
//! The frame and the control points are computed in world coordinates, so their rounding grows
//! with the pair's distance from the origin; it counts against the same fit ([`rounding`]).
//!
//! Deviations: none (not a port). No recursion.

use super::ContinuedWall;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::gamma;
use crate::surface::implicit::Implicit;

/// The product of two quadratic Bezier polynomials, as a quartic's coefficients.
fn product(f: [f64; 3], g: [f64; 3]) -> [f64; 5] {
    let ([f0, f1, f2], [g0, g1, g2]) = (f, g);
    [
        f0 * g0,
        (f0 * g1 + f1 * g0) * 0.5,
        (f0 * g2 + 4.0 * f1 * g1 + f2 * g0) / 6.0,
        (f1 * g2 + f2 * g1) * 0.5,
        f2 * g2,
    ]
}

/// A bound, rounded outward, on how far rounding moves a control point of the crease. `size`
/// is the 1-norms of the two axis points plus both radii, the scale of every term of the frame
/// and of a control point. `gamma(128)` of it covers a component's chain (the round's axis
/// point, the unit directions, the base and the point itself), and 2 covers the three
/// components' `sqrt(3)`.
fn rounding(size: f64) -> f64 {
    2.0 * gamma(128) * size * (1.0 + gamma(8))
}

/// The 1-norm, at least the length.
fn one_norm(v: Vec3) -> f64 {
    v.x.abs() + v.y.abs() + v.z.abs()
}

/// The creases of a round with a bore square to it that reaches past the round's rail by so
/// little that the whole crease lies within `tol` of the plane the round is tangent to there:
/// from where the bore's rim leaves the rail to where it comes back, cut at the bore's seam
/// (through `seam`) where that lies between. Each lies on the bore and within `fit` of the
/// round, the rounding of its construction included.
///
/// `round` is the sheet face's surface and `edge_points` a point inside each of its edges,
/// which tell the rail beside the bore from the rest of the cylinder.
///
/// `None` for anything else, left to the general intersection: other surfaces, a wall with
/// its material inside, axes not square to `fit`, a bore that reaches no further than `tol`
/// past the rail or past the sheet's far side, one whose axis is not short of the rail, a
/// pair so far from the origin that rounding leaves no room within `fit`, and a seam within
/// `tol` of a crease's end.
///
/// # Errors
///
/// Those of the B-spline's construction.
pub fn shallow_bore_creases(
    round: &Implicit,
    edge_points: &[Point3],
    wall: &ContinuedWall,
    seam: Point3,
    tol: f64,
    fit: f64,
) -> Result<Option<Vec<Curve>>> {
    let (
        Implicit::Cone {
            origin: on_axis,
            axis: a,
            radius: big_r,
            tan_angle: 0.0,
        },
        ContinuedWall::Cone {
            origin: bore,
            axis: w,
            radius: r,
            tan_angle: 0.0,
            material_inside: false,
            ..
        },
    ) = (*round, *wall)
    else {
        return Ok(None);
    };
    // the frame: `w` along the bore, `ahat` along the round, `e` across it
    let lean = a.dot(w);
    let Ok(ahat) = (a - w * lean).unitize() else {
        return Ok(None);
    };
    let Ok(across) = w.cross(ahat).unitize() else {
        return Ok(None);
    };
    // the point of the round's axis beside the bore's
    let along = a.dot(ahat);
    if along <= 0.5 {
        return Ok(None);
    }
    let foot = on_axis + a * ((bore - on_axis).dot(ahat) / along);

    // the rail (the round's tangent plane square to `w`), and which way the round runs from it
    let mut side = 0.0_f64;
    let mut far = 0.0_f64;
    for &p in edge_points {
        let v = p - foot;
        let (s, z) = (v.dot(across), v.dot(w));
        if s.abs() > far.abs() {
            far = s;
        }
        if s.abs() <= tol && (z.abs() - big_r).abs() <= tol {
            let here = z.signum();
            if side != 0.0 && side != here {
                return Ok(None);
            }
            side = here;
        }
    }
    if side == 0.0 || far.abs() <= tol {
        return Ok(None);
    }
    let e = across * far.signum();
    if edge_points.iter().any(|&p| (p - foot).dot(e) < -tol) {
        return Ok(None);
    }

    // the bore's axis is `-c` short of the rail and its rim reaches `reach` past it, the two
    // crossings `half` either side of the axis
    let c = (bore - foot).dot(e);
    let reach = c + r;
    let crosses = c < 0.0 && reach > tol && reach < far.abs() && reach < big_r;
    if !crosses {
        return Ok(None);
    }
    let half = (reach * (r - c)).sqrt();
    let depth = reach * reach / (big_r + (big_r * big_r - reach * reach).sqrt());
    // the quartic's depth, and the axes' departure from square over the crease's extent
    let off = depth * depth / (2.0 * big_r) + 2.0 * lean.abs() * (half + big_r);
    let size = one_norm(on_axis) + one_norm(bore) + big_r + r;
    let bound = (off + rounding(size)) * (1.0 + gamma(2));
    let shallow = depth <= tol && bound <= fit;
    if !shallow {
        return Ok(None);
    }

    // the unit directions from the bore's axis, in `(e, ahat)`, each with its `s`
    let first = ([-c / r, -half / r], 0.0);
    let last = ([-c / r, half / r], 0.0);
    let mut stops = vec![first];
    let v = seam - bore;
    let (se, sa) = (v.dot(e), v.dot(ahat));
    let length = (se * se + sa * sa).sqrt();
    if length <= 0.0 {
        return Ok(None);
    }
    let (se, sa) = (se / length, sa / length);
    if se > 0.0 {
        if (sa.abs() * r - half).abs() <= tol {
            return Ok(None);
        }
        if sa.abs() * r < half {
            stops.push(([se, sa], c + r * se));
        }
    }
    stops.push(last);

    let base = bore + w * (side * big_r - (bore - foot).dot(w));
    let mut out = Vec::new();
    for (&from, &to) in stops.iter().zip(stops.iter().skip(1)) {
        let arc = Arc { r, c, from, to };
        out.push(arc.crease(base, [e, ahat], w * (side / (2.0 * big_r)))?);
    }
    Ok(Some(out))
}

/// An arc of the bore's rim, under half a turn, in the frame of [`shallow_bore_creases`].
struct Arc {
    /// The bore's radius.
    r: f64,
    /// The bore's axis, from the rail towards the round.
    c: f64,
    /// Its start: the unit direction from the axis and the distance past the rail.
    from: ([f64; 2], f64),
    /// Its end.
    to: ([f64; 2], f64),
}

impl Arc {
    /// The crease over the arc: the arc at `base`, `axes` its plane's directions, moved
    /// against `per_square` by it times `s^2`. The arc is the rational quadratic of its end
    /// tangents; over its squared weight the crease is a quartic.
    fn crease(&self, base: Point3, axes: [Vec3; 2], per_square: Vec3) -> Result<Curve> {
        let (([x0, y0], s0), ([x2, y2], s2)) = (self.from, self.to);
        let (r, c) = (self.r, self.c);
        // the tangents meet along the chord's bisector, at `r / w1`
        let bisector = [x0 + x2, y0 + y2];
        let [bx, by] = bisector;
        let length = (bx * bx + by * by).sqrt();
        let w1 = 0.5 * length;
        let (x1, y1) = (bx / length, by / length);
        // homogeneous: the weight, the arc in its plane, and the distance past the rail
        let weight = [1.0, w1, 1.0];
        let x = [r * x0, r * x1, r * x2];
        let y = [r * y0, r * y1, r * y2];
        let s = [s0, c * w1 + r * x1, s2];

        let [e, ahat] = axes;
        let weights = product(weight, weight);
        let (px, py, ps) = (product(x, weight), product(y, weight), product(s, s));
        let mut points = Vec::new();
        for (((&q, &xq), &yq), &sq) in weights.iter().zip(&px).zip(&py).zip(&ps) {
            points.push(base + e * (xq / q) + ahat * (yq / q) - per_square * (sq / q));
        }
        Ok(Curve::from(BSplineCurve::create_canonical(
            &CanonicalData {
                dim: 3,
                degree: 4,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[5, 5],
                knots: &[0.0, 1.0],
                knot_type: KnotType::PiecewiseBezierKnots,
                weights: Some(&weights),
                trim: None,
            },
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::Kernel;

    const R: f64 = 8000.0;
    const BORE: f64 = 5000.0;

    /// #32233's round (rail at x = 52000 on z = 0, axis at z = 8000) and hole, whose rim
    /// reaches `g` past the rail, its seam towards `seam` from its axis.
    fn creases_of(g: f64, seam: Vec3, tol: f64) -> Option<Vec<Curve>> {
        creases_moved(g, seam, tol, Vec3::new(0.0, 0.0, 0.0))
    }

    /// [`creases_of`] with the whole pair moved by `by`.
    fn creases_moved(g: f64, seam: Vec3, tol: f64, by: Vec3) -> Option<Vec<Curve>> {
        let round = Implicit::Cone {
            origin: Vec3::new(52000.0, 0.0, R) + by,
            axis: Vec3::new(0.0, 1.0, 0.0),
            radius: R,
            tan_angle: 0.0,
        };
        let bore = Point3::new(47000.0 + g, 12500.0, 0.0) + by;
        let wall = ContinuedWall::Cone {
            origin: bore,
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: BORE,
            tan_angle: 0.0,
            material_inside: false,
            sector: None,
        };
        // inside its two rails and its two end arcs
        let edges = [
            Point3::new(52000.0, 12500.0, 0.0),
            Point3::new(60000.0, 12500.0, R),
            Point3::new(57656.854249492, 0.0, 2343.145750508),
            Point3::new(57656.854249492, 25000.0, 2343.145750508),
        ]
        .map(|p| p + by);
        shallow_bore_creases(&round, &edges, &wall, bore + seam * BORE, tol, 1e-8).unwrap()
    }

    /// The creases run from one crossing of the rim with the rail to the other, at
    /// `sqrt(g (2 r - g))` either side of the hole's axis, without a gap, on both cylinders.
    #[test]
    fn a_shallow_crease_runs_from_rail_to_rail_on_both_cylinders() {
        let k = Kernel::default();
        for g in [0.0001, 0.001, 0.01, 0.1] {
            for (seam, count) in [(1.0, 2), (-1.0, 1)] {
                let curves = creases_of(g, Vec3::new(seam, 0.0, 0.0), 4e-5).unwrap();
                assert_eq!(curves.len(), count);
                let half = (g * (2.0 * BORE - g)).sqrt();
                let mut at = Point3::new(52000.0, 12500.0 - half, 0.0);
                for curve in &curves {
                    let ivl = curve.natural_interval();
                    assert!(curve.evaluate_point(&k, ivl.min()).unwrap().distance(at) < 1e-7);
                    at = curve.evaluate_point(&k, ivl.max()).unwrap();
                    for i in 0..=16 {
                        let p = curve
                            .evaluate_point(&k, ivl.evaluate(f64::from(i) / 16.0))
                            .unwrap();
                        let (dx, dy) = (p.x - 47000.0 - g, p.y - 12500.0);
                        assert!(((dx * dx + dy * dy).sqrt() - BORE).abs() < 1e-9, "{p:?}");
                        let (dx, dz) = (p.x - 52000.0, p.z - R);
                        assert!(((dx * dx + dz * dz).sqrt() - R).abs() < 1e-9, "{p:?}");
                    }
                }
                assert!(at.distance(Point3::new(52000.0, 12500.0 + half, 0.0)) < 1e-7);
            }
        }
    }

    /// The same pair with the hole's axis near the origin and `2^30` from it along each axis.
    /// Near, the coordinates and radii sum to under `5e4`, whose rounding bound
    /// (`256 u` of it, `u = 2^-53`) is under `2e-9`, within the fit of `1e-8`. Far, they sum
    /// to over `6e9`, the bound is over `1e-4` and even one unit in the last place of a
    /// coordinate, `2^-22`, exceeds the fit.
    #[test]
    fn a_pair_far_from_the_origin_is_left_to_the_general_intersection() {
        let seam = Vec3::new(1.0, 0.0, 0.0);
        let near = Vec3::new(-47000.0, -12500.0, 0.0);
        assert_eq!(creases_moved(0.01, seam, 4e-5, near).unwrap().len(), 2);
        let far = Vec3::new(1_073_741_824.0, 1_073_741_824.0, 1_073_741_824.0);
        assert!(creases_moved(0.01, seam, 4e-5, far).is_none());
    }

    /// Deeper than the tolerance (`1^2 / 16000 = 6.25e-5`), within it of the rail, or short of
    /// the rail: the general intersection's.
    #[test]
    fn other_reaches_are_left_to_the_general_intersection() {
        for g in [1.0, 1e-5, -1.0] {
            assert!(creases_of(g, Vec3::new(1.0, 0.0, 0.0), 4e-5).is_none());
        }
    }
}
