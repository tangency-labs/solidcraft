//! A blended revolve: a closed planar profile turned about an axis while it changes into a
//! second profile, the section at the start the first profile and at the end the second. A
//! revolve whose section grows or shrinks round its turn (a weld that wraps round an outside
//! corner from one bead's section to another's, a rim that thickens round a bend).
//!
//! Upstream: none (not in SMLib). The walls and caps are made and stitched as the screw sweep's
//! are ([`crate::sweep::screw`]).
//!
//! | Rust                | Upstream |
//! |---------------------|----------|
//! | [`blended_revolve`] | (none)   |
//!
//! **The definition.** Curve `i` of the first profile pairs with curve `i` of the second: the
//! same degree (the lower one is raised) and the same knots, read on each curve's own interval
//! scaled to `[0, 1]`. Each control point is read in its profile's half-plane through the axis:
//! its distance `r` out from the axis, its height `h` along it, and its weight `w` over its
//! curve's first weight (a rational curve's weights scaled alike are the same curve). The wall of
//! a pair is the tensor product of the curve (across) and a turn of rational quadratic arcs
//! (along), each arc at most a quarter turn (`n` spans of half angle `a`): its control column
//! `j` (of `2 n + 1`) is at the turn `j a`, its `r`, `h` and `w` the first profile's moved
//! `j / 2n` of the way to the second's, the middle column of each span `r / cos(a)` out with its
//! weight times `cos(a)`, and each joint of two spans the homogeneous midpoint of its two middle
//! neighbours (weighted by their weights), so the wall stays tangent-continuous there where the
//! weights change round the turn. The first and the last columns are the two profiles' own
//! control points, so the walls end exactly on the caps. Where the two profiles are the same the
//! wall is the revolve of the curve exactly; otherwise it is this surface, a definition, not an
//! approximation of another.
//!
//! Two walls meet along the turn of the vertex their curves share. Each curve's first weight is
//! 1, so the turn of a curve's first point is the same whatever the curve; that of its last
//! point is the same where its last weight over its first is the same in both profiles, which is
//! asked of every pair (a pair whose end weights keep different ratios would sweep its last
//! point on another turn than the curve after it, and the walls would part along the seam).
//!
//! A pair whose control points all lie on the axis (to rounding) sweeps a stretch of the axis
//! and makes no wall (as the screw sweep's, #23809): the stitch joins the walls and caps beside
//! it along the axis.
//!
//! **Refused** as invalid input: no curves or profiles of different counts, an axis without a
//! usable length or whose point is out of the coordinates' range (1e9 mm), a turn not within `(0, 2 pi)`, a pair that does not pair up (another knot
//! layout, end weights in another ratio, or a curve with no B-spline form), a profile that is not within the caller's
//! tolerance of one half-plane through the axis (each turned to the half-plane at its end of the
//! turn) or that lies on the axis. A result that is not a closed manifold solid is
//! [`SweepFailure::SweptBodyNotManifoldSolid`].

use std::f64::consts::{FRAC_PI_2, TAU};

use crate::curve::curve::{Curve, CurveKind};
use crate::error::sweep::SweepFailure;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, KnotType};
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData};
use crate::surface::surface::Surface;
use crate::topology::brep::p8::{self, FaceBuildEnv};
use crate::topology::{Brep, FaceId};

const OP: &str = "sweep::blended_revolve";

/// The most control points of one wall (a curve's control points times `2 n + 1`).
const MAX_NET_POINTS: usize = 1_000_000;

/// A coordinate no larger than this (mm, 1000 km), as the screw sweep's.
const MAX_COORD: f64 = 1e9;

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// A profile curve's NURBS, its knots scaled to `[0, 1]`.
struct Nurbs {
    degree: usize,
    points: Vec<Point3>,
    weights: Vec<f64>,
    unique: Vec<f64>,
    mult: Vec<usize>,
}

impl Nurbs {
    /// Control point `i`'s weight over the first's (1 where the curve has none).
    fn weight(&self, i: usize) -> f64 {
        let raw = |i: usize| {
            self.weights
                .get(i)
                .copied()
                .filter(|w| *w > 0.0)
                .unwrap_or(1.0)
        };
        raw(i) / raw(0)
    }

    /// The last control point's weight over the first's.
    fn end_ratio(&self) -> f64 {
        self.weight(self.points.len().saturating_sub(1))
    }
}

/// The B-spline form of a profile curve.
fn bspline_of(curve: &Curve) -> Result<BSplineCurve> {
    match curve.clone().into_kind() {
        CurveKind::BSpline(b) => Ok(b),
        CurveKind::Line(l) => Ok(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) => Ok(e.base().clone()),
        CurveKind::Hyperbola(h) => Ok(h.base().clone()),
        CurveKind::Parabola(p) => Ok(p.base().clone()),
        _ => Err(bad("a profile curve has no B-spline form")),
    }
}

/// `b` at `degree` (raised when below it), its knots scaled to `[0, 1]`.
fn nurbs_at(mut b: BSplineCurve, degree: usize) -> Result<Nurbs> {
    if b.degree()? < degree {
        b.degree_elevate(degree)?;
    }
    let c = b.canonical()?;
    if c.dim != 3 {
        return Err(bad("a profile curve is not three-dimensional"));
    }
    if c.control_points
        .iter()
        .any(|p| !(p.x.abs() <= MAX_COORD && p.y.abs() <= MAX_COORD && p.z.abs() <= MAX_COORD))
    {
        return Err(bad("a profile control point is not finite or out of range"));
    }
    let (Some(&t0), Some(&t1)) = (c.knots.first(), c.knots.last()) else {
        return Err(bad("a profile curve has no knots"));
    };
    if t0.is_nan() || t1.is_nan() || t1 <= t0 {
        return Err(bad("a profile curve has no parameter range"));
    }
    let unique = c.knots.iter().map(|t| (t - t0) / (t1 - t0)).collect();
    Ok(Nurbs {
        degree: c.degree,
        points: c.control_points,
        weights: c.weights,
        unique,
        mult: c.knot_multiplicities,
    })
}

/// The two curves of a pair as NURBS on one layout: the same degree and knots.
fn pair(a: &Curve, b: &Curve) -> Result<(Nurbs, Nurbs)> {
    let (ba, bb) = (bspline_of(a)?, bspline_of(b)?);
    let degree = ba.degree()?.max(bb.degree()?);
    let (na, nb) = (nurbs_at(ba, degree)?, nurbs_at(bb, degree)?);
    let same = na.points.len() == nb.points.len()
        && na.mult == nb.mult
        && na.unique.len() == nb.unique.len()
        && na
            .unique
            .iter()
            .zip(&nb.unique)
            .all(|(s, t)| (s - t).abs() <= 1e-12);
    if !same {
        return Err(bad("two paired profile curves have different knots"));
    }
    // the last point's turn is its neighbour's only where both profiles keep one ratio (module)
    let (ra, rb) = (na.end_ratio(), nb.end_ratio());
    if (ra - rb).abs() > 1e-12 * ra.max(rb) {
        return Err(bad(
            "two paired profile curves' end weights are in different ratios",
        ));
    }
    Ok((na, nb))
}

/// `p` in the half-plane through the axis (`o`, unit `k`) along the unit `e`: its distance out
/// along `e` and its height along `k`. `None` where it lies off that plane, or behind the axis,
/// past `slack`.
fn in_half_plane(p: Point3, o: Point3, k: Vec3, e: Vec3, slack: f64) -> Option<(f64, f64)> {
    let v = p - o;
    let (r, h, off) = (v.dot(e), v.dot(k), v.dot(k.cross(e)));
    (off.abs() <= slack && r >= -slack).then_some((r, h))
}

/// Whether every control point of `n` lies within `rounding` of the axis (`o`, unit `k`).
fn on_axis(n: &Nurbs, o: Point3, k: Vec3, rounding: f64) -> bool {
    n.points.iter().all(|&p| {
        let mut v = p - o;
        v -= k * v.dot(k);
        v.length() <= rounding
    })
}

/// Runs `body` with a face-construction environment over an arena-only notification store,
/// as the kernel's primitives build their faces.
fn with_face_env<T>(
    k: &mut Kernel,
    b: &mut Brep,
    body: impl FnOnce(&mut Kernel, &mut Brep, &mut FaceBuildEnv<'_, '_>) -> Result<T>,
) -> Result<T> {
    let mut state = crate::topology::brep::p2::ArenaNotifyState::new(b);
    let mut env = state.env(None);
    let mut marks = crate::topology::topology_traverser::Marks::default();
    let this_face = |f: FaceId| crate::topology::loopuse::notify_ref(EntityRef::Face(f));
    let mut fenv = FaceBuildEnv {
        env: &mut env,
        marks: &mut marks,
        this_face: &this_face,
    };
    body(k, b, &mut fenv)
}

/// Stitches and orients the B-rep under the identities its faces were made with.
fn stitch(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    use crate::query::brep::BrepIdentity;
    use crate::topology::brep::p5::{stitch_and_orient_with_identity, StitchAndOrientOptions};
    let key_of: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef =
        &crate::topology::loopuse::notify_ref;
    let keys = |object| crate::topology::brep::p2::caller_cache_key(key_of, object);
    stitch_and_orient_with_identity(
        k,
        b,
        &StitchAndOrientOptions::default(),
        Some(BrepIdentity {
            keys: &keys,
            ..BrepIdentity::default()
        }),
    )
}

/// The solid swept by the closed planar profile `from` turned `angle` (radians, in `(0, 2 pi)`,
/// positive about `axis`) about the axis through `origin` along `axis`, its section changing
/// into the profile `to` round the turn (see the module): `from` the start cap, `to` the end cap,
/// curve `i` of `from` blending into curve `i` of `to`. `from` lies in a half-plane through the
/// axis, `to` in that half-plane turned by `angle`, each within `tolerance` (`>= 0`) of its
/// half-plane (the caps are the curves as given). The callers' curves are copied, never changed.
///
/// # Errors
///
/// The refusals of the module, as invalid input; [`SweepFailure::SweptBodyNotManifoldSolid`] for
/// a result that is not a closed manifold solid; those of the faces and the stitch.
pub fn blended_revolve(
    k: &mut Kernel,
    from: &[Curve],
    to: &[Curve],
    origin: Point3,
    axis: Vec3,
    angle: f64,
    tolerance: f64,
) -> Result<Brep> {
    if from.is_empty() || from.len() != to.len() {
        return Err(bad(
            "a blended revolve takes two profiles of as many curves",
        ));
    }
    let axis = axis
        .unitize()
        .map_err(|_| bad("the axis has no usable length"))?;
    if !(angle > 0.0 && angle < TAU) {
        return Err(bad("the turn is not within (0, 2 pi)"));
    }
    if !(0.0..=MAX_COORD).contains(&tolerance) {
        return Err(bad("the tolerance is not a length"));
    }
    // the axis's point within the coordinates' range, as every control point: the rounding
    // below then stays at the coordinates' own (a point far out along the axis would make it
    // larger than a thin profile's distance from the axis)
    if !(origin.x.abs() <= MAX_COORD && origin.y.abs() <= MAX_COORD && origin.z.abs() <= MAX_COORD)
    {
        return Err(bad("the axis's point is not finite or out of range"));
    }
    let pairs = from
        .iter()
        .zip(to)
        .map(|(a, b)| pair(a, b))
        .collect::<Result<Vec<_>>>()?;
    // the first profile's half-plane, along its farthest control point from the axis
    let (mut reach, mut farthest) = (0.0_f64, Vec3::ZERO);
    for (a, _) in &pairs {
        for &p in &a.points {
            let mut v = p - origin;
            v -= axis * v.dot(axis);
            if v.length() > reach {
                reach = v.length();
                farthest = v;
            }
        }
    }
    if reach.is_nan() || reach <= 1e-6 {
        return Err(bad("the profile lies on the axis"));
    }
    let e0 = farthest * (1.0 / reach);
    let side = axis.cross(e0);
    let (sin, cos) = det::sin_cos(angle);
    let e1 = e0 * cos + side * sin;
    // rounding: a pair on the axis to it makes no wall; the half-plane holds to the tolerance.
    // In the profiles' own frame: their reach off the axis, and the rounding of taking their
    // coordinates from the axis's point, `16 eps` of the largest coordinate. Every coordinate
    // is within `MAX_COORD` (checked above), so that term is at most a few 1e-6 mm, whatever
    // the axis point's distance along the axis.
    let far = pairs
        .iter()
        .flat_map(|(a, b)| a.points.iter().chain(&b.points))
        .map(|&p| (p - Point3::ZERO).length())
        .fold((origin - Point3::ZERO).length(), f64::max);
    let rounding = 1e-9 * (1.0 + reach) + 16.0 * f64::EPSILON * far;
    let slack = rounding.max(tolerance);
    let spans = (angle / FRAC_PI_2).ceil().max(1.0);
    let half = 0.5 * angle / spans;
    let spans = spans as usize;
    let columns = 2 * spans + 1;
    let (vknots, vmult): (Vec<f64>, Vec<usize>) = (0..=spans)
        .map(|i| {
            (
                i as f64 / spans as f64,
                if i == 0 || i == spans { 3 } else { 2 },
            )
        })
        .unzip();
    let mut brep = crate::topology::brep::p3::new_brep(
        k,
        crate::geom::tol::USE_DEFAULT,
        crate::geom::tol::USE_DEFAULT,
    )?;
    for (a, b) in &pairs {
        k.check_cancelled(OP)?;
        let mut cyl = Vec::new();
        for (&p, &q) in a.points.iter().zip(&b.points) {
            let pa = in_half_plane(p, origin, axis, e0, slack).ok_or_else(|| {
                bad("the first profile is not within one half-plane through the axis")
            })?;
            let pb = in_half_plane(q, origin, axis, e1, slack).ok_or_else(|| {
                bad("the second profile is not within the first's half-plane turned")
            })?;
            cyl.push((pa, pb));
        }
        if on_axis(a, origin, axis, rounding) && on_axis(b, origin, axis, rounding) {
            continue;
        }
        a.points
            .len()
            .checked_mul(columns)
            .filter(|&n| n <= MAX_NET_POINTS)
            .ok_or_else(|| bad("a wall's control net is too large"))?;
        let (mut net, mut weights) = (Vec::new(), Vec::new());
        for (i, (&((ra, ha), (rb, hb)), (&p, &q))) in
            cyl.iter().zip(a.points.iter().zip(&b.points)).enumerate()
        {
            let (wa, wb) = (a.weight(i), b.weight(i));
            let weight = |j: usize| wa + (wb - wa) * (j as f64 / (columns - 1) as f64);
            for j in 0..columns {
                let w = weight(j);
                if j == 0 {
                    net.push(p);
                    weights.push(w);
                    continue;
                }
                if j + 1 == columns {
                    net.push(q);
                    weights.push(w);
                    continue;
                }
                // An odd column is its span's middle control point; an interior even column, the
                // joint of two spans, is the homogeneous midpoint of its odd neighbours (each
                // weighted by its weight, the joint's weight `w`): every row's three points are
                // then one ratio of their homogeneous sum, the same in every row, so the surface
                // stays tangent-continuous across the double knot even where the radius, the
                // height or the weights blend (with one section that is exactly the circle's
                // point, the neighbours' weights equal).
                let odd = |i: usize| {
                    let s = i as f64 / (columns - 1) as f64;
                    let (r, h) = (ra + (rb - ra) * s, ha + (hb - ha) * s);
                    let (sn, cs) = det::sin_cos(i as f64 * half);
                    origin + axis * h + (e0 * cs + side * sn) * (r / det::cos(half))
                };
                if j % 2 == 1 {
                    net.push(odd(j));
                    weights.push(w * det::cos(half));
                } else {
                    let (before, after) = (odd(j - 1), odd(j + 1));
                    let (w0, w1) = (weight(j - 1), weight(j + 1));
                    net.push(before + (after - before) * (w1 / (w0 + w1)));
                    weights.push(w);
                }
            }
        }
        let surface = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: a.degree,
            v_degree: 2,
            control_points: &net,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &a.mult,
            v_multiplicities: &vmult,
            u_knots: &a.unique,
            v_knots: &vknots,
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            uv_domain: None,
        })?;
        let domain: Extent2d = surface.natural_uv_domain();
        with_face_env(k, &mut brep, |k, brep, fenv| {
            p8::create_face_from_surface(k, brep, Some(Surface::from(surface)), &domain, fenv)
        })?;
    }
    for profile in [from, to] {
        let cap = profile
            .iter()
            .map(|c| c.copy(k))
            .collect::<Result<Vec<_>>>()?;
        with_face_env(k, &mut brep, |k, brep, fenv| {
            let tol = brep.tolerance();
            let region = brep.infinite_region();
            p8::create_planar_faces_with_3d_curves(k, brep, region, &cap, tol, fenv)
        })?;
    }
    stitch(k, &mut brep)?;
    brep.refresh_cached_topology();
    if crate::topology::brep::p1::faces(&brep, None)?.is_empty()
        || !crate::topology::brep::p2::is_manifold_solid(&brep)?
    {
        return Err(SolidError::sweep(
            OP,
            SweepFailure::SweptBodyNotManifoldSolid,
        ));
    }
    Ok(brep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::Line;
    use crate::mass::integrator::properties::brep_volume_default;
    use std::f64::consts::PI;

    /// The closed polygon through `points` in the plane `y = 0`, `(x, z)` each.
    fn polygon(points: &[(f64, f64)]) -> Vec<Curve> {
        (0..points.len())
            .map(|i| {
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                Curve::from(
                    Line::create_line_segment(
                        3,
                        Point3::new(a.0, 0.0, a.1),
                        Point3::new(b.0, 0.0, b.1),
                        None,
                    )
                    .unwrap(),
                )
            })
            .collect()
    }

    /// `profile` turned `angle` about z, as the second profile.
    fn turned(profile: &[Curve], angle: f64) -> Vec<Curve> {
        let k = Kernel::default();
        let (s, c) = det::sin_cos(angle);
        let place = crate::geom::axis2_placement::Axis2Placement::new(
            Point3::ZERO,
            Vec3::new(c, s, 0.0),
            Vec3::new(-s, c, 0.0),
        );
        profile
            .iter()
            .map(|curve| {
                let mut moved = curve.copy(&k).unwrap();
                moved.transform(&k, &place, None).unwrap();
                moved
            })
            .collect()
    }

    fn revolve(from: &[Curve], to: &[Curve], angle: f64) -> (Kernel, Brep) {
        let mut k = Kernel::default();
        let b = blended_revolve(
            &mut k,
            from,
            to,
            Point3::ZERO,
            Vec3::new(0.0, 0.0, 1.0),
            angle,
            0.0,
        )
        .unwrap();
        (k, b)
    }

    /// The same profile at both ends is the plain revolve: a right triangle with a leg on the
    /// axis (legs `l` out and up), Pappus's `angle l^2 h / 6`, at a quarter and at 150 degrees
    /// (two spans).
    #[test]
    fn the_same_profile_at_both_ends_is_the_revolve() {
        let (l, h) = (5.0, 3.0);
        let profile = polygon(&[(0.0, 0.0), (l, 0.0), (0.0, h)]);
        for angle in [0.5 * PI, 150.0_f64.to_radians()] {
            let (k, mut b) = revolve(&profile, &turned(&profile, angle), angle);
            let got = brep_volume_default(&k, &mut b, 1e-10).unwrap();
            let want = angle * l * l * h / 6.0;
            assert!((got - want).abs() < 1e-8 * want, "{angle}: {got} {want}");
        }
    }

    /// A rectangle off the axis, `r` from 2 to 6, whose height grows from 1 to 4 round a
    /// quarter turn: the inner and outer walls are exact cylinders, and the top's height less
    /// the mean height is odd about the middle of the turn (the arcs' weights and the heights'
    /// steps are symmetric), so the volume is the mean height's, `angle (6^2 - 2^2) / 2 * 2.5`.
    #[test]
    fn a_height_that_blends_keeps_the_mean_height_s_volume() {
        let angle = 0.5 * PI;
        let from = polygon(&[(2.0, 0.0), (6.0, 0.0), (6.0, 1.0), (2.0, 1.0)]);
        let to = turned(
            &polygon(&[(2.0, 0.0), (6.0, 0.0), (6.0, 4.0), (2.0, 4.0)]),
            angle,
        );
        let (k, mut b) = revolve(&from, &to, angle);
        let got = brep_volume_default(&k, &mut b, 1e-10).unwrap();
        let want = angle * (36.0 - 4.0) / 2.0 * 2.5;
        assert!((got - want).abs() < 1e-8 * want, "{got} {want}");
    }

    /// A triangle on the axis that grows from legs 5 to legs 8 round a quarter turn: a closed
    /// solid whose volume lies between the two triangles' revolves, and is the same turned the
    /// other way from the larger to the smaller (the mirror body).
    #[test]
    fn a_section_that_grows_lies_between_its_two_revolves() {
        let angle = 0.5 * PI;
        let small = polygon(&[(0.0, 0.0), (5.0, 0.0), (0.0, 5.0)]);
        let large = polygon(&[(0.0, 0.0), (8.0, 0.0), (0.0, 8.0)]);
        let (k, mut b) = revolve(&small, &turned(&large, angle), angle);
        let got = brep_volume_default(&k, &mut b, 1e-10).unwrap();
        let (low, high) = (angle * 125.0 / 6.0, angle * 512.0 / 6.0);
        assert!(got > low && got < high, "{low} {got} {high}");
        let (k, mut back) = revolve(&large, &turned(&small, angle), angle);
        let mirror = brep_volume_default(&k, &mut back, 1e-10).unwrap();
        assert!((got - mirror).abs() < 1e-8 * got, "{got} {mirror}");
    }

    /// A quarter disc of radius 4 about `(2, 0)` in the plane `y = 0`: a line out along the
    /// bottom, a rational quadratic arc from `(6, 0)` to `(2, 4)` with `weights` (`[s, s cos
    /// 45, s]` the quarter circle) and a line back down to the start.
    fn quarter_disc(weights: [f64; 3]) -> Vec<Curve> {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData};
        let line = |a: (f64, f64), b: (f64, f64)| {
            Curve::from(
                Line::create_line_segment(
                    3,
                    Point3::new(a.0, 0.0, a.1),
                    Point3::new(b.0, 0.0, b.1),
                    None,
                )
                .unwrap(),
            )
        };
        let arc = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &[
                Point3::new(6.0, 0.0, 0.0),
                Point3::new(6.0, 0.0, 4.0),
                Point3::new(2.0, 0.0, 4.0),
            ],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            trim: None,
        })
        .unwrap();
        vec![
            line((2.0, 0.0), (6.0, 0.0)),
            Curve::from(arc),
            line((2.0, 4.0), (2.0, 0.0)),
        ]
    }

    /// A rational curve's weights scaled alike are the same curve, and turn the same body: a
    /// quarter disc at both ends, the second's arc's weights tripled, is still the plain
    /// revolve, Pappus's `angle 4 pi (2 + 16 / (3 pi))` (the disc's area and its centroid's
    /// distance from the axis). The arc's wall and its lines' walls meet along one turn of each
    /// shared vertex, whatever the weights' scale.
    #[test]
    fn a_rational_curve_s_weights_scaled_alike_turn_the_same_body() {
        let angle = 0.5 * PI;
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let from = quarter_disc([1.0, c, 1.0]);
        let want = angle * 4.0 * PI * (2.0 + 16.0 / (3.0 * PI));
        for s in [1.0, 3.0] {
            let to = turned(&quarter_disc([s, s * c, s]), angle);
            let (k, mut b) = revolve(&from, &to, angle);
            let got = brep_volume_default(&k, &mut b, 1e-10).unwrap();
            assert!((got - want).abs() < 1e-8 * want, "{s}: {got} {want}");
        }
    }

    /// #26921 review: an arc whose middle weight changes round the turn (0.3 to 1.5, the ends'
    /// 1), turned 150 degrees (two spans): every wall has one tangent plane on either side of
    /// the spans' joint (the joint the homogeneous midpoint; the plain midpoint creases there
    /// where the weights change). Read from points `h` either side of the joint, the normals
    /// agree to `1e-4`.
    #[test]
    fn a_wall_whose_weights_change_round_the_turn_has_no_crease_at_its_spans_joint() {
        use crate::surface::surface::SurfaceKind;
        let angle = 150.0_f64.to_radians();
        let from = quarter_disc([1.0, 0.3, 1.0]);
        let to = turned(&quarter_disc([1.0, 1.5, 1.0]), angle);
        let (k, b) = revolve(&from, &to, angle);
        let h = 1e-6;
        let mut walls = 0;
        for &f in b.face_list() {
            let Some(s) = b.face(f).unwrap().surface.clone() else {
                continue;
            };
            if !matches!(s.kind(), SurfaceKind::BSpline(_)) {
                continue;
            }
            walls += 1;
            let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
            let at = |u: f64, v: f64| s.evaluate_point(&k, dom.evaluate(u, v)).unwrap();
            for i in 1..10_u32 {
                let u = f64::from(i) / 10.0;
                let across = at(u + h, 0.5) - at(u - h, 0.5);
                let before = at(u, 0.5) - at(u, 0.5 - h);
                let after = at(u, 0.5 + h) - at(u, 0.5);
                let n0 = across.cross(before).unitize().unwrap();
                let n1 = across.cross(after).unitize().unwrap();
                assert!(
                    n0.cross(n1).length() < 1e-4,
                    "wall {walls}, u {u}: {n0:?} {n1:?}"
                );
            }
        }
        assert!(walls >= 3, "{walls} walls");
    }

    /// #26921 review: the axis's point far along the axis (1e9 mm up it) does not size the
    /// rounding that drops a wall lying on the axis: a ring from `r` 0.25 to 3 keeps its inner
    /// wall, Pappus's `angle (3^2 - 0.25^2) / 2`. A point past the coordinates' range (1e14)
    /// is refused as invalid input, not built without its inner wall.
    #[test]
    fn a_thin_ring_turns_about_an_axis_whose_point_lies_far_along_it() {
        let angle = 0.5 * PI;
        let z = Vec3::new(0.0, 0.0, 1.0);
        let ring = polygon(&[(0.25, 0.0), (3.0, 0.0), (3.0, 1.0), (0.25, 1.0)]);
        let to = turned(&ring, angle);
        let mut k = Kernel::default();
        let far = Point3::new(0.0, 0.0, 1e9);
        let mut b = blended_revolve(&mut k, &ring, &to, far, z, angle, 0.0).unwrap();
        let got = brep_volume_default(&k, &mut b, 1e-10).unwrap();
        let want = angle * (9.0 - 0.0625) / 2.0;
        assert!((got - want).abs() < 1e-6 * want, "{got} {want}");
        let past = Point3::new(0.0, 0.0, 1e14);
        let err = blended_revolve(&mut k, &ring, &to, past, z, angle, 0.0).unwrap_err();
        assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
    }

    /// Profiles of different counts, a profile across the axis and a second profile off the
    /// first's half-plane turned are refused as invalid input.
    #[test]
    fn profiles_that_do_not_pair_or_cross_the_axis_are_refused() {
        let mut k = Kernel::default();
        let z = Vec3::new(0.0, 0.0, 1.0);
        let tri = polygon(&[(0.0, 0.0), (5.0, 0.0), (0.0, 5.0)]);
        let quad = polygon(&[(1.0, 0.0), (5.0, 0.0), (5.0, 1.0), (1.0, 1.0)]);
        let across = polygon(&[(-1.0, 0.0), (5.0, 0.0), (0.0, 5.0)]);
        let cases = [
            (tri.clone(), turned(&quad, 1.0)),
            (across.clone(), turned(&across, 1.0)),
            (tri.clone(), turned(&tri, 1.2)),
        ];
        for (from, to) in cases {
            let err = blended_revolve(&mut k, &from, &to, Point3::ZERO, z, 1.0, 0.0).unwrap_err();
            assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
        }
    }
}
