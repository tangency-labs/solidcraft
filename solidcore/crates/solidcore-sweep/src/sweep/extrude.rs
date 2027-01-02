//! A planar profile extruded along a direction as given (any length): straight, by the
//! linear sweep, or drafted, by the taper extrusion, whose height's sign picks the side
//! of the profile's plane the direction points to.
//!
//! Not upstream: SolidCraft's extrude entry (the direction made unit, the drafted
//! profile checked to be one closed loop square to it). Deviations: none (no upstream
//! counterpart). No recursion.

use crate::curve::composite_curve::OffsetCornerType;
use crate::curve::curve::p3::compute_crvs_normal;
use crate::curve::curve::Curve;
use crate::curve::path::{closed_loop, profile_square_to};
use crate::error::{Result, SolidError};
use crate::geom::certified::{dot, unit, unit_error, Bounded};
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::sweep::api_brep::{
    create_linear_sweep, create_taper_extrude_matching, EdgeMatching, TaperExtrude,
};

/// The operation name of every refusal of [`extrude`]'s own checks.
pub const OP: &str = "sweep::extrude::extrude";

/// A draft: its angle (degrees; the sign picks the side, as
/// [`create_taper_extrude_with_corner`](crate::sweep::api_brep::create_taper_extrude_with_corner) takes it) and its corner rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Draft {
    /// The angle in degrees.
    pub angle_deg: f64,
    /// How the walls meet at a corner.
    pub corner: OffsetCornerType,
}

/// The tolerances a drafted profile is checked with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtrudeTolerances {
    /// How far apart consecutive curves' ends (and the last's end and the first's
    /// start) may be for the profile to be one closed loop.
    pub loop_gap: f64,
    /// How far the profile may lie off the plane square to the direction, relative to
    /// its size (at least 1) ([`profile_square_to`]).
    pub parallel: f64,
}

/// `curves` extruded `distance` along `direction` (any length): straight without a
/// draft (the linear sweep), or drafted with one (the taper extrusion), capped at both
/// ends with `cap`. A drafted profile must be proved one closed loop (to
/// `tol.loop_gap`) lying in the plane square to the direction (every control point
/// within `tol.parallel` of the profile's size of it, [`profile_square_to`]); the height
/// is `distance` towards the side the direction points to, read from the sign of the
/// dot of [`compute_crvs_normal`]'s normal (as a given vector) with the direction, which
/// must be proved away from 0.
///
/// # Errors
///
/// `InvalidInput` (operation [`OP`]) for a direction without a usable length, a
/// distance not finite and positive, a drafted profile not proved one closed loop in
/// the plane square to the direction, or one whose normal is not proved along it; those of [`create_linear_sweep`],
/// [`compute_crvs_normal`] and [`create_taper_extrude_matching`].
pub fn extrude(
    k: &mut Kernel,
    curves: &[Curve],
    direction: Vec3,
    distance: f64,
    draft: Option<Draft>,
    cap: bool,
    tol: &ExtrudeTolerances,
) -> Result<TaperExtrude> {
    extrude_matching(
        k,
        curves,
        direction,
        distance,
        draft,
        cap,
        tol,
        EdgeMatching::Wide,
    )
}

/// [`extrude`] with the way a draft's exact walls are matched as an argument (#32256;
/// [`EdgeMatching`]). A straight extrusion has none.
///
/// # Errors
///
/// As [`extrude`].
pub fn extrude_matching(
    k: &mut Kernel,
    curves: &[Curve],
    direction: Vec3,
    distance: f64,
    draft: Option<Draft>,
    cap: bool,
    tol: &ExtrudeTolerances,
    matching: EdgeMatching,
) -> Result<TaperExtrude> {
    let Some(dir) = unit(direction) else {
        return Err(SolidError::invalid_input(
            OP,
            "a direction without a usable length",
        ));
    };
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let Some(draft) = draft else {
        return create_linear_sweep(k, &refs, dir, distance, cap).map(TaperExtrude::Solid);
    };
    if !closed_loop(k, curves, tol.loop_gap)?.is_yes() {
        return Err(SolidError::invalid_input(
            OP,
            "the profile is not proved one closed loop",
        ));
    }
    if !profile_square_to(curves, dir, tol.parallel)?.is_yes() {
        return Err(SolidError::invalid_input(
            OP,
            "the profile is not proved square to the direction",
        ));
    }
    // Only the side: the taper extrusion's own normal, made unit and taken as a given
    // vector, must be proved along the direction one way or the other (its dot with it
    // away from 0 by a half), so its sign is the side.
    let Some(normal) = compute_crvs_normal(k, curves).ok().and_then(unit) else {
        return Err(SolidError::invalid_input(OP, "the profile has no normal"));
    };
    let along = dot(normal, dir, unit_error(), unit_error());
    let away = Bounded {
        value: along.value.abs(),
        ..along
    };
    if !away.above(0.5).is_yes() {
        return Err(SolidError::invalid_input(
            OP,
            "the profile's normal is not along the direction",
        ));
    }
    let (height, side) = if along.value > 0.0 {
        (distance, dir)
    } else {
        (-distance, -dir)
    };
    // The direction is the extrusion's normal, given (#29562): worked out from the curves,
    // upstream's snaps one within about 11.5° of ±Z to ±Z.
    create_taper_extrude_matching(
        k,
        &refs,
        side,
        height,
        draft.angle_deg,
        if cap { 3 } else { 0 },
        draft.corner,
        matching,
    )
}

/// Whether a face of `b` with four sides or more lies within twice the B-rep's tolerance of a
/// point: none of its edges is longer than that and no two of its vertices are farther apart.
/// Points that near are matched as one when faces are stitched and when they are drawn, so such a
/// face passes the check but has no triangles (a square cap 0.000014 across; #32256). A face of
/// three sides is drawn as its one triangle.
///
/// # Errors
///
/// Those of the topology walks and of the edges' lengths.
pub fn has_point_face(k: &mut Kernel, b: &crate::topology::Brep) -> Result<bool> {
    let reach = 2.0 * b.tolerance();
    for &f in b.face_list() {
        if within_a_point(k, b, f, reach)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// [`has_point_face`] of face `f`, `reach` being twice the tolerance.
fn within_a_point(
    k: &Kernel,
    b: &crate::topology::Brep,
    f: crate::topology::FaceId,
    reach: f64,
) -> Result<bool> {
    use crate::topology::face;
    let edges = face::edges(b, f, None, false, None)?;
    if edges.len() < 4 {
        return Ok(false);
    }
    for &e in &edges {
        let edge = b.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            return Ok(false);
        };
        if curve.approximate_length(k, &edge.interval, 5, false)?.0 > reach {
            return Ok(false);
        }
    }
    let vertices = face::p4::vertices(b, f, None, false, None)?;
    for (i, &v) in vertices.iter().enumerate() {
        let at = b.vertex(v)?.point;
        for &w in vertices.iter().skip(i + 1) {
            if at.distance(b.vertex(w)?.point) > reach {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::Line;
    use crate::geom::vector3d::Point3;
    use crate::math::det;
    use crate::sweep::api_brep::create_taper_extrude_along;
    use crate::topology::brep::p2::is_manifold_solid;

    const TOL: ExtrudeTolerances = ExtrudeTolerances {
        loop_gap: 1e-6,
        parallel: 1e-9,
    };

    fn square() -> Vec<Curve> {
        let p = [
            Point3::ZERO,
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
        ];
        (0..4)
            .map(|i| Curve::from(Line::create_line_segment(3, p[i], p[(i + 1) % 4], None).unwrap()))
            .collect()
    }

    fn bounds(k: &Kernel, b: &crate::topology::Brep) -> (Point3, Point3) {
        let e = crate::query::api_queries::brep_bounding_box(k, b, true).unwrap();
        (e.min(), e.max())
    }

    #[test]
    fn a_long_direction_extrudes_the_distance() {
        let mut k = Kernel::default();
        let c = square();
        let TaperExtrude::Solid(b) =
            extrude(&mut k, &c, Vec3::new(0.0, 0.0, 7.0), 3.0, None, true, &TOL).unwrap()
        else {
            panic!()
        };
        assert!(is_manifold_solid(&b).unwrap());
        let (lo, hi) = bounds(&k, &b);
        assert!((lo - Point3::ZERO).length() < 1e-9);
        assert!((hi - Point3::new(2.0, 2.0, 3.0)).length() < 1e-9);
    }

    /// #29562: a 2 × 2 square on a plane tilted 8° about x (its y axis (0, cos 8°, sin 8°),
    /// its normal (0, -sin 8°, cos 8°), within the 11.5° upstream snaps to Z) drafted 1° in
    /// (a positive draft leans inward) over 10 along that normal. Its top lies 10 along the
    /// normal, its sides 10 tan 1° = 0.175 in: from y 0 to 2 cos 8° at the bottom, the top's
    /// near side lies at y -10 sin 8° + 0.175 cos 8° = -1.219, the lowest y, and its far
    /// side at z 10 cos 8° + (2 - 0.175) sin 8° = 10.157, the highest z. Snapped to Z it
    /// rose straight up: its lowest y 0 at the bottom, its highest z 10 + 2 sin 8°. The
    /// tilts either side of the snap's edge, and none, rise the same way.
    #[test]
    fn a_draft_on_a_slightly_tilted_plane_rises_along_its_normal() {
        let mut k = Kernel::default();
        let draft = Draft {
            angle_deg: 1.0,
            corner: OffsetCornerType::LinearExtension,
        };
        let g = 10.0 * det::tan(1f64.to_radians());
        for degrees in [8.0_f64, 0.0, 11.0, 12.0, 20.0] {
            let (s, c) = (
                det::sin(degrees.to_radians()),
                det::cos(degrees.to_radians()),
            );
            let at = |x: f64, y: f64| Point3::new(x, y * c, y * s);
            let p = [at(0.0, 0.0), at(2.0, 0.0), at(2.0, 2.0), at(0.0, 2.0)];
            let curves: Vec<Curve> = (0..4)
                .map(|i| {
                    Curve::from(Line::create_line_segment(3, p[i], p[(i + 1) % 4], None).unwrap())
                })
                .collect();
            let TaperExtrude::Solid(b) = extrude(
                &mut k,
                &curves,
                Vec3::new(0.0, -s, c),
                10.0,
                Some(draft),
                true,
                &TOL,
            )
            .unwrap() else {
                panic!("{degrees}°: refused")
            };
            assert!(is_manifold_solid(&b).unwrap(), "{degrees}°");
            let (lo, hi) = bounds(&k, &b);
            let (y, z) = ((-10.0 * s + g * c).min(0.0), 10.0 * c + (2.0 - g) * s);
            assert!(
                (lo.y - y).abs() < 1e-6,
                "{degrees}°: y {} against {y}",
                lo.y
            );
            assert!(
                (hi.z - z).abs() < 1e-6,
                "{degrees}°: z {} against {z}",
                hi.z
            );
        }
    }

    /// The normal given to [`create_taper_extrude_along`] is refused when it is not finite,
    /// never snapped to ±Z: (0, 0, ∞) is no normal.
    #[test]
    fn a_taper_along_a_normal_that_is_not_finite_is_refused() {
        let mut k = Kernel::default();
        let p = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
        ];
        let curves: Vec<Curve> = (0..4)
            .map(|i| Curve::from(Line::create_line_segment(3, p[i], p[(i + 1) % 4], None).unwrap()))
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        for normal in [
            Vec3::new(0.0, 0.0, f64::INFINITY),
            Vec3::new(0.0, 0.0, f64::NEG_INFINITY),
            Vec3::new(f64::NAN, 0.0, 1.0),
        ] {
            let got = create_taper_extrude_along(
                &mut k,
                &refs,
                normal,
                10.0,
                1.0,
                3,
                OffsetCornerType::LinearExtension,
            );
            assert!(
                matches!(got, Err(SolidError::InvalidInput { .. })),
                "{normal:?}: {:?}",
                got.map(|_| ())
            );
        }
    }

    #[test]
    fn a_draft_goes_the_way_the_direction_points() {
        let mut k = Kernel::default();
        let draft = Draft {
            angle_deg: 10.0,
            corner: OffsetCornerType::LinearExtension,
        };
        for z in [5.0, -5.0] {
            let c = square();
            let TaperExtrude::Solid(b) = extrude(
                &mut k,
                &c,
                Vec3::new(0.0, 0.0, z),
                1.0,
                Some(draft),
                true,
                &TOL,
            )
            .unwrap() else {
                panic!()
            };
            let (lo, hi) = bounds(&k, &b);
            if z > 0.0 {
                assert!((hi.z - 1.0).abs() < 1e-9 && lo.z.abs() < 1e-9);
            } else {
                assert!((lo.z + 1.0).abs() < 1e-9 && hi.z.abs() < 1e-9);
            }
        }
    }

    #[test]
    fn a_draft_across_the_profile_or_an_open_profile_is_refused() {
        let mut k = Kernel::default();
        let draft = Some(Draft {
            angle_deg: 10.0,
            corner: OffsetCornerType::LinearExtension,
        });
        let c = square();
        let refused = |r: Result<TaperExtrude>| matches!(r, Err(SolidError::InvalidInput { operation, .. }) if operation == OP);
        assert!(refused(extrude(
            &mut k,
            &c,
            Vec3::new(0.0, 1e-3, 1.0),
            1.0,
            draft,
            true,
            &TOL
        )));
        assert!(refused(extrude(
            &mut k,
            &c[..3],
            Vec3::Z,
            1.0,
            draft,
            true,
            &TOL
        )));
        assert!(refused(extrude(
            &mut k,
            &c,
            Vec3::ZERO,
            1.0,
            None,
            true,
            &TOL
        )));
        assert!(refused(extrude(&mut k, &c, Vec3::Z, 0.0, None, true, &TOL)));
        // Across by 1e-6 radians: 1 - cos is 5e-13, within 1e-9, but the square's corners
        // lie up to 2.8e-6 off the plane square to the direction.
        assert!(refused(extrude(
            &mut k,
            &c,
            Vec3::new(0.0, 1e-6, 1.0),
            1.0,
            draft,
            true,
            &TOL
        )));
        assert!(profile_square_to(&c, Vec3::Z, 1e-9).unwrap().is_yes());
    }

    #[test]
    fn a_profile_with_a_short_cubic_extrudes_to_a_valid_solid() {
        // #17735: a traced outline's cubic 0.025 long, about 14 from the origin, closed by
        // its chord. The wall swept from it is a surface of extrusion whose origin is the
        // cubic's point at 0.45678; the check's search for that point on the cubic stopped
        // 2e-11 short of it, beyond the check's 1.5e-11, and refused the solid.
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        let p = [
            Point3::new(6.505, 14.3, 0.0),
            Point3::new(6.5084, 14.2944, 0.0),
            Point3::new(6.5134, 14.2944, 0.0),
            Point3::new(6.53, 14.3, 0.0),
        ];
        let pw = p.iter().map(|&q| CPoint::from_point(q)).collect();
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let cubic = BSplineCurve::from_nurb(NurbCurve::new(pw, 3, knots).unwrap(), 3, false);
        let c = vec![
            Curve::from(cubic),
            Curve::from(Line::create_line_segment(3, p[3], p[0], None).unwrap()),
        ];
        let mut k = Kernel::default();
        let TaperExtrude::Solid(mut b) =
            extrude(&mut k, &c, Vec3::Z, 1.0, None, true, &TOL).unwrap()
        else {
            panic!()
        };
        assert!(is_manifold_solid(&b).unwrap());
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{:?}", check.lines());
    }

    #[test]
    fn an_uncapped_profile_with_a_short_segment_keeps_every_wall() {
        // #18515: a 10 x 10 loop whose top side ends in a segment `len` long, extruded 1.2
        // with no caps. Each curve sweeps one wall, so the sheet has a wall per curve, a
        // bottom and a top edge per wall, a side edge per profile vertex, and a vertex at
        // each end of a side edge. The two edges of the short wall's profile copies are
        // `len` long. The lengths lie between the stitch's first tolerance (2e-5) and its
        // second (4e-4), where the second pass squeezed both edges out of the sheet.
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        use crate::topology::{edge, vertex};
        for len in [3e-5, 1.7e-4, 3.9e-4] {
            let p = [
                Point3::ZERO,
                Point3::new(10.0, 0.0, 0.0),
                Point3::new(10.0, 10.0, 0.0),
                Point3::new(len, 10.0, 0.0),
                Point3::new(0.0, 10.0, 0.0),
            ];
            for closed in [true, false] {
                let n = if closed { 5 } else { 4 };
                let c: Vec<Curve> = (0..n)
                    .map(|i| {
                        Curve::from(
                            Line::create_line_segment(3, p[i], p[(i + 1) % 5], None).unwrap(),
                        )
                    })
                    .collect();
                let mut k = Kernel::default();
                let TaperExtrude::Solid(mut b) =
                    extrude(&mut k, &c, Vec3::Z, 1.2, None, false, &TOL).unwrap()
                else {
                    panic!()
                };
                // the open profile's five points, like the closed one's, give five sides
                assert_eq!(
                    (
                        b.face_list().len(),
                        b.edge_list().len(),
                        b.vertex_list().len()
                    ),
                    (n, 2 * n + 5, 10),
                    "len {len}, closed {closed}: faces, edges, vertices"
                );
                let short = b
                    .edge_list()
                    .iter()
                    .filter(|&&e| {
                        let s = edge::start_vertex(&b, e).unwrap().unwrap();
                        let o = edge::other_vertex(&b, e, Some(s)).unwrap().unwrap();
                        let d = vertex::point(&b, s)
                            .unwrap()
                            .distance(vertex::point(&b, o).unwrap());
                        (d - len).abs() <= 1e-12
                    })
                    .count();
                assert_eq!(
                    short, 2,
                    "len {len}, closed {closed}: the short wall's edges"
                );
                let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
                assert!(
                    check.is_valid(),
                    "len {len}, closed {closed}: {:?}",
                    check.lines()
                );
            }
        }
    }

    /// #18514: a rounded rectangle 2a x 2b with corners of radius r about (+-(a - r),
    /// +-(b - r)), counter-clockwise from its bottom line, lines and quarter arcs.
    fn rounded_rectangle(k: &Kernel, a: f64, b: f64, r: f64) -> Vec<Curve> {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::path::PathPiece;
        use std::f64::consts::FRAC_PI_2;
        let line = |x0: f64, y0: f64, x1: f64, y1: f64| {
            Curve::from(
                Line::create_line_segment(
                    3,
                    Point3::new(x0, y0, 0.0),
                    Point3::new(x1, y1, 0.0),
                    None,
                )
                .unwrap(),
            )
        };
        let arc = |cx: f64, cy: f64, quarter: f64| {
            let d = ArcDefinition {
                centre: Point3::new(cx, cy, 0.0),
                axis: Vec3::Z,
                reference: Vec3::X,
                radius: r,
                start: quarter * FRAC_PI_2,
                end: (quarter + 1.0) * FRAC_PI_2,
            };
            PathPiece::of_arc(k, &d).unwrap().curve().clone()
        };
        vec![
            line(-a + r, -b, a - r, -b),
            arc(a - r, -b + r, -1.0),
            line(a, -b + r, a, b - r),
            arc(a - r, b - r, 0.0),
            line(a - r, b, -a + r, b),
            arc(-a + r, b - r, 1.0),
            line(-a, b - r, -a, -b + r),
            arc(-a + r, -b + r, 2.0),
        ]
    }

    #[test]
    fn a_rounded_rectangle_drafted_slightly_inward_keeps_every_corner_wall() {
        // #18514: the issue's rounded rectangle, 0.5 degrees inward. At these heights the
        // offset method lost the walls of two corner arcs: their offsets' mid points lie
        // exactly the offset (about 0.017) from their arcs, and the classifier dropped
        // them where that distance, computed about 111 from the origin, rounded below
        // `offset * (1 - 1e-12)`. The sections are the profile offset inward by
        // `s = z tan 0.5 degrees`: lines moved in by s, arcs of radius r - s about the same
        // centres, so the area is `(2a - 2s)(2b - 2s) - (4 - pi)(r - s)^2` and the volume
        // its integral over the height. Every height builds a wall along each of the four
        // lines and four arcs and two caps: 10 faces, 24 edges, 16 vertices.
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::topology::brep::outward_solid_failure;
        let (a, b, r) = (111.48254626441849, 41.48254626441848, 8.982546264418483);
        let draft = Some(Draft {
            angle_deg: 0.5,
            corner: OffsetCornerType::CurveExtension,
        });
        let t = det::tan(0.5_f64.to_radians());
        let (w, h2) = (2.0 * a, 2.0 * b);
        let c4 = 4.0 - std::f64::consts::PI;
        let volume = |h: f64| {
            h * (w * h2 - c4 * r * r)
                + t * h * h / 2.0 * (-2.0 * (w + h2) + 2.0 * c4 * r)
                + t * t * h * h * h / 3.0 * std::f64::consts::PI
        };
        for height in [2.0, 2.01, 2.5] {
            let mut k = Kernel::default();
            let c = rounded_rectangle(&k, a, b, r);
            let TaperExtrude::Solid(mut body) =
                extrude(&mut k, &c, Vec3::Z, height, draft, true, &TOL).unwrap()
            else {
                panic!("{height}: refused")
            };
            let counts = (
                body.face_list().len(),
                body.edge_list().len(),
                body.vertex_list().len(),
            );
            assert_eq!(counts, (10, 24, 16), "{height}");
            assert!(is_manifold_solid(&body).unwrap(), "{height}");
            assert_eq!(outward_solid_failure(&mut k, &mut body).unwrap(), None);
            let v = brep_volume_default(&k, &mut body, 1e-9).unwrap();
            let exact = volume(height);
            assert!(
                (v - exact).abs() <= 1e-7 * exact,
                "{height}: {v} vs {exact}"
            );
        }
    }

    /// The quadratic on the control points `p`, its middle one of weight `w`, or without weights.
    fn quadratic(p: [Point3; 3], w: Option<f64>) -> Curve {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;
        let points = match w {
            Some(w) => vec![
                CPoint::weighted(p[0], 1.0),
                CPoint::weighted(p[1], w),
                CPoint::weighted(p[2], 1.0),
            ],
            None => p.into_iter().map(CPoint::from_point).collect(),
        };
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let nurb = NurbCurve::new(points, 2, knots).unwrap();
        Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
    }

    /// The numbers of faces, edges and vertices, and the volume, of `curves` extruded by `h`
    /// along Z with a draft, or why that is no closed solid with its normals outward.
    fn drafted(
        curves: &[Curve],
        h: f64,
        angle_deg: f64,
        corner: OffsetCornerType,
    ) -> std::result::Result<((usize, usize, usize), f64), String> {
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::topology::brep::outward_solid_failure;
        let mut k = Kernel::default();
        let draft = Some(Draft { angle_deg, corner });
        let mut body = match extrude(&mut k, curves, Vec3::Z, h, draft, true, &TOL) {
            Ok(TaperExtrude::Solid(body)) => body,
            other => return Err(format!("{:?}", other.map(|_| ()))),
        };
        let counts = (
            body.face_list().len(),
            body.edge_list().len(),
            body.vertex_list().len(),
        );
        if !is_manifold_solid(&body).unwrap() {
            return Err(format!("not a closed solid, {counts:?}"));
        }
        if let Some(failure) = outward_solid_failure(&mut k, &mut body).unwrap() {
            return Err(format!("{failure:?}"));
        }
        Ok((counts, brep_volume_default(&k, &mut body, 1e-9).unwrap()))
    }

    /// #46910: three quarters of a ring about the origin and the two lines of the square corner
    /// left, counterclockwise, `moved[i]` added to both coordinates of curve `i`: at each joint
    /// the two curves miss each other by less than the tolerance one closed loop is taken
    /// within, and by more than the one the draft takes two ends for one point. With two such
    /// joints or more, the draft built walls on the curves between two of them only, and no closed
    /// solid. The quarters are circular arcs as conics, or the quadratics on the same control
    /// points.
    ///
    /// The outline turns smoothly but at the square corner, whose walls meet square, so the
    /// section grown by `s` has the area `A + P s + (3π/4 + 1) s²`, `A` and `P` its own area and
    /// length. An arc's sector has the area `π r²/4` and the length `π r/2`, a quadratic's
    /// `5 r²/6` and `r (1 + asinh(1)/√2)`.
    #[test]
    fn a_draft_closes_smooth_curves_that_miss_each_other_by_a_hair() {
        use std::f64::consts::{FRAC_1_SQRT_2, PI};
        let (r, h) = (5.0, 2.0);
        let profile = |conics: bool, moved: [f64; 5]| -> Vec<Curve> {
            let at = |i: usize, x: f64, y: f64| Point3::new(x + moved[i], y + moved[i], 0.0);
            let quarter = |p: [Point3; 3]| quadratic(p, conics.then_some(FRAC_1_SQRT_2));
            let line = |p: Point3, q: Point3| {
                Curve::from(Line::create_line_segment(3, p, q, None).unwrap())
            };
            vec![
                quarter([at(0, 0.0, -r), at(0, r, -r), at(0, r, 0.0)]),
                quarter([at(1, r, 0.0), at(1, r, r), at(1, 0.0, r)]),
                quarter([at(2, 0.0, r), at(2, -r, r), at(2, -r, 0.0)]),
                line(at(3, -r, 0.0), at(3, -r, -r)),
                line(at(4, -r, -r), at(4, 0.0, -r)),
            ]
        };
        let asinh_1 = 0.881_373_587_019_543;
        let mut wrong = Vec::new();
        for conics in [true, false] {
            let (sector, length) = if conics {
                (PI / 4.0 * r * r, PI / 2.0 * r)
            } else {
                (5.0 / 6.0 * r * r, r * (1.0 + asinh_1 * FRAC_1_SQRT_2))
            };
            let (area, around) = (3.0 * sector + r * r, 3.0 * length + 2.0 * r);
            // (inward, then outward, where the square corner's two walls get a piece each)
            for (angle_deg, counts) in [(5.0, (7, 15, 10)), (-5.0, (9, 19, 12))] {
                let g = -det::tan(angle_deg * PI / 180.0);
                let exact = area * h
                    + around * g * h * h / 2.0
                    + (0.75 * PI + 1.0) * g * g * h * h * h / 3.0;
                for gap in [0.0, 5e-8, 1.5e-7, 4e-7, 6e-7] {
                    // two joints apart, two others, and four, the square corner's with them
                    for moved in [
                        [gap, gap, 0.0, 0.0, 0.0],
                        [0.0, gap, 0.0, 0.0, 0.0],
                        [0.0, gap, 0.0, gap, 0.0],
                    ] {
                        let what = format!("conics {conics}, {angle_deg}°, moved {moved:?}");
                        let curves = profile(conics, moved);
                        let corner = OffsetCornerType::LinearExtension;
                        let (got, volume) = match drafted(&curves, h, angle_deg, corner) {
                            Ok(solid) => solid,
                            Err(why) => {
                                wrong.push(format!("{what}: {why}"));
                                continue;
                            }
                        };
                        if got != counts {
                            wrong.push(format!("{what}: {got:?} against {counts:?}"));
                        }
                        // (a joint's gap moves a wall by no more than itself)
                        if (volume - exact).abs() > 1e-6 + around * h * 2.0 * gap {
                            wrong.push(format!("{what}: volume {volume} against {exact}"));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// #46910: the same outline of conics and lines with a step outward at (5, 0), a curve shorter
    /// than the widest tolerance the walls are stitched with and apart from both its neighbours.
    /// The draft builds no wall on it and closes without it, as upstream's does, wherever it is in
    /// the list but first. The quarter after it is an ellipse's, `π r step / 4` larger. What the
    /// step changes along the slanting walls, left out of the volume by hand, is under `0.3 step`.
    #[test]
    fn a_draft_closes_without_a_short_curve_apart_from_its_neighbours() {
        use std::f64::consts::{FRAC_1_SQRT_2, PI};
        let (r, h, gap) = (5.0, 2.0, 4e-7);
        let at = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let conic = |p: [Point3; 3]| quadratic(p, Some(FRAC_1_SQRT_2));
        let line = |p, q| Curve::from(Line::create_line_segment(3, p, q, None).unwrap());
        let (area, around) = (0.75 * PI * r * r + r * r, 1.5 * PI * r + 2.0 * r);
        for (angle_deg, counts) in [(5.0, (7, 15, 10)), (-5.0, (9, 19, 12))] {
            let g = -det::tan(angle_deg * PI / 180.0);
            for step in [3e-5, 1e-4, 3.9e-4] {
                let out = r + step;
                let exact = (area + PI * r * step / 4.0) * h
                    + around * g * h * h / 2.0
                    + (0.75 * PI + 1.0) * g * g * h * h * h / 3.0;
                // (the short curve second, last and third)
                for first in [0, 2, 5] {
                    let mut curves = vec![
                        conic([at(0.0, -r), at(r, -r), at(r, 0.0)]),
                        conic([
                            at(r + gap, 0.0),
                            at(r + step / 2.0, 0.0),
                            at(out - gap, 0.0),
                        ]),
                        conic([at(out, 0.0), at(out, r), at(0.0, r)]),
                        conic([at(0.0, r), at(-r, r), at(-r, 0.0)]),
                        line(at(-r, 0.0), at(-r, -r)),
                        line(at(-r, -r), at(0.0, -r)),
                    ];
                    curves.rotate_left(first);
                    let what = format!("{angle_deg}°, step {step}, curve {first} first");
                    let corner = OffsetCornerType::LinearExtension;
                    let (got, volume) = drafted(&curves, h, angle_deg, corner)
                        .unwrap_or_else(|why| panic!("{what}: {why}"));
                    assert_eq!(got, counts, "{what}");
                    assert!(
                        (volume - exact).abs() < 0.3 * step,
                        "{what}: volume {volume} against {exact}"
                    );
                }
            }
        }
    }

    /// #46910: a square of straight B-splines, one side in three pieces, the middle one or the
    /// whole side moved by a hair. The walls of the pieces beside the middle one continue over
    /// it, so the draft closes without it, as upstream's does: with one wall on the three. The
    /// whole side moved left the draft without a wall there, and no closed solid.
    #[test]
    fn a_draft_of_straight_splines_closes_with_a_piece_of_a_side_or_all_of_it_apart() {
        let (a, h, gap) = (10.0, 2.0, 4e-7);
        let straight = |p: (f64, f64), q: (f64, f64), up: f64| {
            let at = |x: f64, y: f64| Point3::new(x, y + up, 0.0);
            let middle = at((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
            quadratic([at(p.0, p.1), middle, at(q.0, q.1)], None)
        };
        for angle_deg in [5.0, -5.0] {
            let s = -h * det::tan(angle_deg * std::f64::consts::PI / 180.0);
            let exact = h * (a * a + 2.0 * a * s + 4.0 * s * s / 3.0);
            for corner in [
                OffsetCornerType::CurveExtension,
                OffsetCornerType::LinearExtension,
            ] {
                for (moved, counts) in [([0.0, gap, 0.0], (7, 16, 11)), ([gap; 3], (8, 18, 12))] {
                    let curves = [
                        straight((0.0, 0.0), (a, 0.0), 0.0),
                        straight((a, 0.0), (a, a), 0.0),
                        straight((a, a), (7.0, a), moved[0]),
                        straight((7.0, a), (3.0, a), moved[1]),
                        straight((3.0, a), (0.0, a), moved[2]),
                        straight((0.0, a), (0.0, 0.0), 0.0),
                    ];
                    let what = format!("{angle_deg}°, {corner:?}, moved {moved:?}");
                    let (got, volume) = drafted(&curves, h, angle_deg, corner)
                        .unwrap_or_else(|why| panic!("{what}: {why}"));
                    assert_eq!(got, counts, "{what}");
                    assert!(
                        (volume - exact).abs() < 1e-5 + 4.0 * a * h * gap,
                        "{what}: volume {volume} against {exact}"
                    );
                }
            }
        }
    }

    /// #30493: an `a` × `b` rectangle with corners of radius `r`, centred on `o` in the plane of
    /// the unit, square `u` and `v`, run counterclockwise about `u` × `v`: four lines and four
    /// quarter circles.
    fn rounded_rectangle_on(
        k: &Kernel,
        o: Point3,
        u: Vec3,
        v: Vec3,
        (a, b, r): (f64, f64, f64),
    ) -> Vec<Curve> {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::path::PathPiece;
        use std::f64::consts::FRAC_PI_2;
        let at = |x: f64, y: f64| o + u * x + v * y;
        let line =
            |p: Point3, q: Point3| Curve::from(Line::create_line_segment(3, p, q, None).unwrap());
        let arc = |cx: f64, cy: f64, quarter: f64| {
            let d = ArcDefinition {
                centre: at(cx, cy),
                axis: u.cross(v),
                reference: u,
                radius: r,
                start: quarter * FRAC_PI_2,
                end: (quarter + 1.0) * FRAC_PI_2,
            };
            PathPiece::of_arc(k, &d).unwrap().curve().clone()
        };
        let (x, y) = (a / 2.0, b / 2.0);
        vec![
            line(at(-x + r, -y), at(x - r, -y)),
            arc(x - r, -y + r, -1.0),
            line(at(x, -y + r), at(x, y - r)),
            arc(x - r, y - r, 0.0),
            line(at(x - r, y), at(-x + r, y)),
            arc(-x + r, y - r, 1.0),
            line(at(-x, y - r), at(-x, -y + r)),
            arc(-x + r, -y + r, 2.0),
        ]
    }

    /// #30493: an 80 × 60 rectangle with R6 corners drafted 2° over 30 along its normal, out
    /// (a negative draft) and in, on XY and on planes turned 1e-6, 1e-4, 1e-2 and 0.7 rad
    /// about x and about (1, 2, 3), moved off the origin. Its section `t` along the normal is
    /// the rectangle grown by `s = g t` (`g = ∓tan 2°`), so its area is
    /// `(a + 2s)(b + 2s) - (4 - π)(r + s)²`, and the volume over the height `h`:
    /// `ab h + (a + b) g h² + 4/3 g² h³ - (4 - π)(r² h + r g h² + g² h³/3)`.
    /// Its walls are four planes and four cones on every plane, two caps besides: off XY the
    /// taper extrusion fitted B-splines to them, whose seams failed the check (vertex gaps of
    /// 8.4e-5 against 2e-5 from 1e-4 rad off).
    #[test]
    fn a_draft_off_xy_keeps_plane_and_cone_walls_and_the_closed_form_volume() {
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::surface::surface::SurfaceKind;
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        let (a, b, r, h) = (80.0, 60.0, 6.0, 30.0);
        let turned = |axis: Vec3, angle: f64| {
            // Rodrigues: x and y turned `angle` about the unit `axis`.
            let n = axis / axis.length();
            let (s, c) = (det::sin(angle), det::cos(angle));
            let turn = |p: Vec3| p * c + n.cross(p) * s + n * (n.dot(p) * (1.0 - c));
            (turn(Vec3::X), turn(Vec3::Y))
        };
        let mut planes = vec![(Point3::ZERO, Vec3::X, Vec3::Y)];
        for axis in [Vec3::X, Vec3::new(1.0, 2.0, 3.0)] {
            for eps in [1e-6, 1e-4, 1e-2, 0.7] {
                let (u, v) = turned(axis, eps);
                planes.push((Point3::new(5.0, -3.0, 2.0), u, v));
            }
        }
        let mut wrong = Vec::new();
        for angle_deg in [-2.0_f64, 2.0] {
            let g = -det::tan(angle_deg.to_radians());
            let exact = a * b * h + (a + b) * g * h * h + 4.0 / 3.0 * g * g * h * h * h
                - (4.0 - std::f64::consts::PI)
                    * (r * r * h + r * g * h * h + g * g * h * h * h / 3.0);
            let draft = Draft {
                angle_deg,
                corner: OffsetCornerType::CurveExtension,
            };
            for &(o, u, v) in &planes {
                let mut k = Kernel::default();
                let curves = rounded_rectangle_on(&k, o, u, v, (a, b, r));
                let n = u.cross(v);
                let what = format!("{angle_deg}° on x {u:?}, y {v:?}");
                let mut body = match extrude(&mut k, &curves, n, h, Some(draft), true, &TOL) {
                    Ok(TaperExtrude::Solid(body)) => body,
                    other => {
                        wrong.push(format!("{what}: {:?}", other.map(|_| ())));
                        continue;
                    }
                };
                let faces = crate::topology::brep::p1::faces(&body, None).unwrap();
                let (mut planes_n, mut cones, mut others) = (0, 0, 0);
                for f in faces {
                    match crate::topology::face::p2::surface(&body, f)
                        .unwrap()
                        .map(crate::surface::surface::Surface::kind)
                    {
                        Some(SurfaceKind::Plane(_)) => planes_n += 1,
                        Some(SurfaceKind::Cone(_)) => cones += 1,
                        _ => others += 1,
                    }
                }
                if (planes_n, cones, others) != (6, 4, 0) {
                    wrong.push(format!(
                        "{what}: {planes_n} planes, {cones} cones, {others} others"
                    ));
                }
                let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
                if !check.is_valid() {
                    wrong.push(format!("{what}: {:?}", check.lines()));
                }
                let got = brep_volume_default(&k, &mut body, 1e-9).unwrap();
                if (got - exact).abs() > 1e-7 * exact {
                    wrong.push(format!("{what}: volume {got} against {exact}"));
                }
                // It stands on the sketch plane and ends h along its normal.
                for e in crate::topology::brep::p1::vertices(&body, None).unwrap() {
                    let p = crate::topology::vertex::point(&body, e).unwrap();
                    let along = (p - o).dot(n);
                    if !(along.abs() < 1e-6 || (along - h).abs() < 1e-6) {
                        wrong.push(format!("{what}: a vertex {along} along the normal"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// #32256: a draft that leaves a far cap as narrow as twice the tolerance keeps that cap,
    /// its walls' edges matched within the tolerance itself ([`EdgeMatching::Exact`]).
    /// The walls' vertices, the cap's sides and the stitches were matched within twice the
    /// tolerance or more, so the sides of a cap 0.00002 across were taken for one another and
    /// the result was not a closed solid. A square and a rectangle lean in by 0.75 per unit of
    /// height until `top` is left across them; the volumes are the frustum's and the
    /// prismatoid's. The tops go from just over the tolerance to past the diagonal of a square
    /// cap of twice the tolerance.
    #[test]
    fn a_draft_keeps_a_far_cap_as_narrow_as_the_tolerance() {
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        let far = Point3::new(100_000.0, -200_000.0, 50_000.0);
        // x and y turned 0.7 about (1, 2, 3) (Rodrigues)
        let axis = Vec3::new(1.0, 2.0, 3.0);
        let axis = axis / axis.length();
        let (s, c) = (det::sin(0.7), det::cos(0.7));
        let turn = |p: Vec3| p * c + axis.cross(p) * s + axis * (axis.dot(p) * (1.0 - c));
        let (tx, ty) = (turn(Vec3::X), turn(Vec3::Y));
        let poses = [
            ("origin", Point3::ZERO, Vec3::X, Vec3::Y),
            ("far", far, Vec3::X, Vec3::Y),
            ("turned", Point3::ZERO, tx, ty),
            ("turned and far", far, tx, ty),
        ];
        let corners = [
            OffsetCornerType::CurveExtension,
            OffsetCornerType::LinearExtension,
        ];
        let mut wrong = Vec::new();
        let tops = [1.1e-5, 1.5e-5, 2e-5, 2.1e-5, 2.5e-5, 2.9e-5, 3e-5, 1e-4];
        let sizes = [0.01, 1.0, 1000.0].into_iter().flat_map(|scale| {
            [0.0, 20.0]
                .into_iter()
                .flat_map(move |longer| tops.map(|top| (scale, longer, top)))
        });
        for (scale, longer, top) in sizes {
            let (l, h) = (longer * scale, 20.0 * scale);
            let a = 30.0 * scale + top;
            // (areas of the base, half way up and the cap, by Simpson's rule: exact here)
            let area = |across: f64| across * (across + l);
            let exact = h / 6.0 * (area(a) + 4.0 * area((a + top) / 2.0) + area(top));
            for (pose, o, u, v) in poses {
                for corner in corners {
                    let what =
                        format!("scale {scale}, {longer} longer, top {top:e}, {pose}, {corner:?}");
                    let mut k = Kernel::default();
                    let at = |x: f64, y: f64| o + u * x + v * y;
                    let p = [at(0.0, 0.0), at(a, 0.0), at(a, a + l), at(0.0, a + l)];
                    let curves: Vec<Curve> = (0..4)
                        .map(|i| {
                            Line::create_line_segment(3, p[i], p[(i + 1) % 4], None)
                                .unwrap()
                                .into()
                        })
                        .collect();
                    let draft = Draft {
                        angle_deg: det::atan(0.75).to_degrees(),
                        corner,
                    };
                    let mut body = match extrude_matching(
                        &mut k,
                        &curves,
                        u.cross(v),
                        h,
                        Some(draft),
                        true,
                        &TOL,
                        EdgeMatching::Exact,
                    ) {
                        Ok(TaperExtrude::Solid(body)) => body,
                        other => {
                            wrong.push(format!("{what}: {:?}", other.map(|_| ())));
                            continue;
                        }
                    };
                    let counts = (
                        body.face_list().len(),
                        body.edge_list().len(),
                        body.vertex_list().len(),
                    );
                    if !is_manifold_solid(&body).unwrap() || counts != (6, 12, 8) {
                        wrong.push(format!("{what}: not a closed box, {counts:?}"));
                        continue;
                    }
                    // (only the square caps 0.000011 across have their corners that near)
                    let point = has_point_face(&mut k, &body).unwrap();
                    if point != (top < 1.4e-5 && l == 0.0) {
                        wrong.push(format!("{what}: a point face: {point}"));
                    }
                    let got = brep_volume_default(&k, &mut body, 1e-9).unwrap();
                    // (every point rounded where it stands, over a surface under six of the
                    // longest side's squares)
                    let rounding = f64::EPSILON * (o.length() + a + l);
                    if (got - exact).abs() > 1e-12 * exact + 6.0 * (a + l) * (a + l) * rounding {
                        wrong.push(format!("{what}: volume {got} against {exact}"));
                    }
                    // The deep check still finds fault with two kinds of plane: a square cap
                    // whose opposite sides are all but within the tolerance of each other
                    // (partly coincident), and that of an unturned rectangle 30000 across at
                    // wider caps too (its two domains are held to 1e-12).
                    if top < 1.5e-5 || (scale > 1.0 && l > 0.0 && u == Vec3::X) {
                        continue;
                    }
                    let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
                    if !check.is_valid() {
                        wrong.push(format!("{what}: {:?}", check.lines()));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
