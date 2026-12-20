//! A sharp convex edge as a rolling ball's support: the pipe of the ball's radius about the
//! edge over the fan between its two faces' normals, moved in by that radius.

use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det::atan2;
use crate::nurbs::knots::Side;
use crate::surface::cone::Cone;
use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use crate::surface::surface::Surface;
use crate::surface::torus::{Torus, TorusOptions};

const OP: &str = "blend::edge_support";

/// The samples that check a curve is a line.
pub(crate) const LINE_SAMPLES: u64 = 3;

/// The samples that check a curve is a circle.
const ARC_SAMPLES: u64 = 5;

/// The distance within which a curve is taken as a line or a circle.
pub(crate) const CURVE_TOL: f64 = 1.0e-8;

/// A sharp convex edge as a rolling ball's support: its curve, held as the pipe of the ball's
/// radius about it, over the fan between its two faces' normals, moved in by that radius.
pub struct EdgeSupport {
    /// `OffsetSurface(-sigma r, pipe)`: its point is the edge's point; its normal is the pipe's.
    pub surface: Surface,
    /// The offset that gives the pipe back (`sigma r`): the solver's signed offset on this side.
    pub offset: f64,
    /// The parameter of `surface` that runs over the fan between the faces' normals.
    pub fan: FanParameter,
}

/// The parameter of an edge support that runs over its fan: `U` for a line's bounded cylinder,
/// `V` for a circle's torus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanParameter {
    /// The bounded cylinder's angle parameter.
    U,
    /// The torus's tube-angle parameter.
    V,
}

/// The spine the pipe runs about.
enum Spine {
    Circle { frame: Axis2Placement, radius: f64 },
    Line { point: Point3, dir: Vec3 },
}

impl Spine {
    /// The spine's point nearest to `q`.
    ///
    /// # Errors
    /// `q` on a circle's axis, which has no nearest point.
    fn nearest(&self, q: Point3) -> Result<Point3> {
        Ok(match self {
            Self::Circle { frame, radius } => {
                let c = frame.origin();
                let z = frame.z_axis();
                let d = q - c;
                let planar = d - z * d.dot(z);
                let n = planar.length();
                if n <= 0.0 {
                    return Err(SolidError::invalid_input(
                        OP,
                        "a point on the circle's axis has no nearest point on it",
                    ));
                }
                c + planar * (radius / n)
            }
            Self::Line { point, dir } => *point + *dir * (q - *point).dot(*dir),
        })
    }
}

/// The components `(n . rho, n . z)` of the unit normal `n` at the circle's point `p`, `rho` the
/// unit radial at `p`: the normal in the plane of the pipe's tube.
fn tube_components(frame: &Axis2Placement, p: Point3, n: Vec3) -> Result<(f64, f64)> {
    let z = frame.z_axis();
    let d = p - frame.origin();
    let rho = (d - z * d.dot(z)).unitize()?;
    Ok((n.dot(rho), n.dot(z)))
}

/// The tube angles `[lo, hi]` (degrees, `lo < hi`, `lo` in `(-180, 180]`) clipped to where the
/// pipe does not fold through the axis (`major + radius cos a = 0`): the fan's part inside the
/// fold. `None` where none is inside or the fan has two such parts.
fn clip_at_fold(major: f64, radius: f64, lo: f64, hi: f64) -> Option<(f64, f64)> {
    if radius <= major {
        return Some((lo, hi));
    }
    let fold = atan2((radius * radius - major * major).sqrt(), -major).to_degrees();
    // the angles inside the fold, as intervals of the unwrapped angle that `[lo, hi]` can reach
    let mut parts = [(-fold, fold), (360.0 - fold, 360.0 + fold)]
        .into_iter()
        .map(|(a, b)| (lo.max(a), hi.min(b)))
        .filter(|(a, b)| a < b);
    match (parts.next(), parts.next()) {
        (Some(part), None) => Some(part),
        _ => None,
    }
}

/// The support of the edge `curve` over `ivl` between the faces with outward unit `normals` at
/// the parameter `at`, for a ball of `radius`: the pipe about the edge over the fan from the
/// first normal to the second, moved in by its radius toward the centre. `None` where the curve
/// is neither a line nor a circle, the normals are parallel or span 180 degrees or more, or the
/// radius is not positive and finite.
pub fn edge_support(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    normals: [Vec3; 2],
    at: f64,
    radius: f64,
) -> Result<Option<EdgeSupport>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(None);
    }
    let p = curve.evaluate_point(k, at)?;
    if let Some((frame, major, _, _)) = curve.is_arc(k, ARC_SAMPLES, CURVE_TOL)? {
        let (r0, z0) = tube_components(&frame, p, normals[0])?;
        let (r1, z1) = tube_components(&frame, p, normals[1])?;
        // the signed angle from the first normal to the second in the tube's plane: it does not
        // wrap where the two angles straddle 180 degrees
        let sweep = atan2(r0 * z1 - z0 * r1, r0 * r1 + z0 * z1).to_degrees();
        if sweep.abs() >= 180.0 || sweep == 0.0 {
            return Ok(None);
        }
        let first = atan2(z0, r0).to_degrees();
        let start = if sweep > 0.0 { first } else { first + sweep };
        let lo = if start <= -180.0 {
            start + 360.0
        } else {
            start
        };
        let Some((lo, hi)) = clip_at_fold(major, radius, lo, lo + sweep.abs()) else {
            return Ok(None);
        };
        let domain = Extent2d::from_bounds(0.0, lo, 360.0, hi);
        let torus = Torus::create_canonical(
            k,
            &frame,
            major,
            radius,
            TorusOptions::default(),
            Some(&domain),
        )?;
        let pipe: Surface = torus.into();
        return finish(
            k,
            pipe,
            &Spine::Circle {
                frame,
                radius: major,
            },
            radius,
            FanParameter::V,
        )
        .map(Some);
    }
    if curve.is_line(k, LINE_SAMPLES, CURVE_TOL)?.is_some() {
        // the pipe runs along the edge from its start to its end, its axis the edge's direction
        let p0 = curve.evaluate_point(k, ivl.min())?;
        let p1 = curve.evaluate_point(k, ivl.max())?;
        let chord = p1 - p0;
        let height = chord.length();
        let dir = chord.unitize()?;
        let n0 = normals[0];
        let n1 = normals[1];
        let x0 = (n0 - dir * n0.dot(dir)).unitize()?;
        let n1_flat = n1 - dir * n1.dot(dir);
        let e = atan2(n1_flat.dot(dir.cross(x0)), n1_flat.dot(x0));
        if e.abs().to_degrees() >= 180.0 || e == 0.0 {
            return Ok(None);
        }
        // the sweep runs from the first normal to the second about `dir`: a negative sweep
        // starts from the second normal, so the frame's y never flips
        let x = if e > 0.0 { x0 } else { n1_flat.unitize()? };
        let y = dir.cross(x);
        let frame = Axis2Placement::new(p0, x, y);
        let cylinder = Cone::create_canonical_bounded_cylinder(
            k,
            &frame,
            radius,
            0.0,
            e.abs().to_degrees(),
            height,
        )?;
        let pipe: Surface = cylinder.into();
        return finish(
            k,
            pipe,
            &Spine::Line { point: p0, dir },
            radius,
            FanParameter::U,
        )
        .map(Some);
    }
    Ok(None)
}

/// Moves the pipe in by its radius on the side the pipe's normal faces away from the spine.
fn finish(
    k: &Kernel,
    pipe: Surface,
    spine: &Spine,
    radius: f64,
    fan: FanParameter,
) -> Result<EdgeSupport> {
    let domain = pipe.natural_uv_domain_with_nurb(k)?;
    let mid = Point2::new(
        0.5 * (domain.min().x + domain.max().x),
        0.5 * (domain.min().y + domain.max().y),
    );
    let q = pipe.evaluate_point(k, mid)?;
    let n = pipe.evaluate_normal(k, mid, Side::Left, Side::Left)?;
    let outward = q - spine.nearest(q)?;
    let sigma = if n.dot(outward) >= 0.0 { 1.0 } else { -1.0 };
    let moved = OffsetSurface::new(k, -sigma * radius, pipe, true, SS_UNKNOWN)?;
    Ok(EdgeSupport {
        surface: moved.into(),
        offset: sigma * radius,
        fan,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::ellipse::Ellipse;
    use crate::curve::line::Line;
    use crate::math::det;

    fn k() -> Kernel {
        Kernel::default()
    }

    #[test]
    fn a_fold_boundary_touch_has_no_width() {
        let fold = atan2(3.0_f64.sqrt(), -1.0).to_degrees();
        assert_eq!(clip_at_fold(1.0, 2.0, fold, 180.0), None);
    }

    #[test]
    fn a_wrapped_fold_touch_does_not_hide_a_valid_interval() {
        let major: f64 = 1.0;
        let radius: f64 = 1.01;
        let fold = atan2((radius * radius - major * major).sqrt(), -major).to_degrees();
        let part = clip_at_fold(major, radius, 50.0, 360.0 - fold);
        assert_eq!(part, Some((50.0, fold)));
    }

    /// The support's point at each of 9 parameter pairs and its offset pipe's point, with the
    /// pipe's distance from the edge (`radius` for the pipe).
    fn check_support(
        k: &Kernel,
        e: &EdgeSupport,
        radius: f64,
        dist: impl Fn(Point3) -> f64,
        in_fan: impl Fn(Point3) -> bool,
    ) {
        let surf = &e.surface;
        let d = surf.natural_uv_domain_with_nurb(k).unwrap();
        let pipe = OffsetSurface::new(
            k,
            e.offset,
            surf.clone_for_evaluation().unwrap(),
            false,
            SS_UNKNOWN,
        )
        .unwrap();
        for i in 0..3 {
            for j in 0..3 {
                let f = |lo: f64, hi: f64, s: usize| lo + (hi - lo) * (s as f64) / 2.0;
                let uv = Point2::new(f(d.min().x, d.max().x, i), f(d.min().y, d.max().y, j));
                let on_edge = surf.evaluate_point(k, uv).unwrap();
                assert!(dist(on_edge) < 1e-12);
                let p = pipe.evaluate_point(k, uv).unwrap();
                assert!((dist(p) - radius).abs() < 1e-12);
                assert!(in_fan(p));
            }
        }
    }

    #[test]
    fn circle_support_is_the_pipe_over_the_fan() {
        let k = k();
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let ivl = Extent1d::from_min_max(0.0, 360.0);
        let normals = [Vec3::Z, Vec3::X];
        let e = edge_support(&k, &curve, ivl, normals, 0.0, 10.0)
            .unwrap()
            .unwrap();
        let dist = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            (det::powi(rho - 7.0, 2) + det::powi(q.z - 10.0, 2)).sqrt()
        };
        let in_fan = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            q.z >= 10.0 - 1e-12 && rho >= 7.0 - 1e-12
        };
        check_support(&k, &e, 10.0, dist, in_fan);
    }

    #[test]
    fn line_support_is_the_pipe_over_the_fan() {
        let k = k();
        let curve: Curve = Line::create_canonical(Point3::new(1.5, 0.0, 0.0), Vec3::Z).into();
        let ivl = Extent1d::from_min_max(0.0, 20.0);
        let normals = [Vec3::Y, Vec3::X];
        let e = edge_support(&k, &curve, ivl, normals, 5.0, 3.0)
            .unwrap()
            .unwrap();
        let dist = |q: Point3| (det::powi(q.x - 1.5, 2) + q.y * q.y).sqrt();
        let in_fan = |q: Point3| q.x >= 1.5 - 1e-12 && q.y >= -1e-12;
        check_support(&k, &e, 3.0, dist, in_fan);
    }

    /// A line support's domain corners lie along the edge, over its whole length.
    #[test]
    fn line_support_runs_along_the_edge() {
        let k = k();
        let curve: Curve = Line::create_canonical(Point3::new(1.5, 0.0, 0.0), Vec3::Z).into();
        let ivl = Extent1d::from_min_max(0.0, 20.0);
        let normals = [Vec3::Y, Vec3::X];
        let e = edge_support(&k, &curve, ivl, normals, 5.0, 3.0)
            .unwrap()
            .unwrap();
        let domain = e.surface.natural_uv_domain_with_nurb(&k).unwrap();
        for u in [domain.min().x, domain.max().x] {
            for v in [domain.min().y, domain.max().y] {
                let q = e.surface.evaluate_point(&k, Point2::new(u, v)).unwrap();
                assert!(
                    q.z >= -1e-9 && q.z <= 20.0 + 1e-9,
                    "corner ({u}, {v}) at z {}",
                    q.z
                );
            }
        }
    }

    #[test]
    fn ellipse_arc_has_no_support() {
        let k = k();
        let frame = Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical(
            &k,
            &frame,
            3.0,
            2.0,
            Some(&Extent1d::from_min_max(0.0, 90.0)),
            None,
        )
        .unwrap()
        .into();
        let r = edge_support(
            &k,
            &curve,
            Extent1d::from_min_max(0.0, 90.0),
            [Vec3::Z, Vec3::X],
            45.0,
            1.0,
        )
        .unwrap();
        assert!(r.is_none());
    }

    /// A fan past the pipe's fold is clipped at the fold: its support stays on the edge and its pipe does not pass the axis.
    #[test]
    fn a_fan_past_the_pipe_s_fold_is_clipped_there() {
        let k = k();
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let normals = [Vec3::Z, Vec3::new(-1.0, 0.0, 0.0)];
        let e = edge_support(
            &k,
            &curve,
            Extent1d::from_min_max(0.0, 360.0),
            normals,
            0.0,
            10.0,
        )
        .unwrap()
        .unwrap();
        let dist = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            (det::powi(rho - 7.0, 2) + det::powi(q.z - 10.0, 2)).sqrt()
        };
        check_support(&k, &e, 10.0, dist, |q: Point3| q.z >= 10.0 - 1e-12);
        let d = e.surface.natural_uv_domain_with_nurb(&k).unwrap();
        for v in [d.min().y, d.max().y] {
            assert!(7.0 + 10.0 * det::cos(v.to_radians()) >= -1e-9);
        }
    }

    /// A fan wholly past the pipe's fold has no support.
    #[test]
    fn a_fan_wholly_past_the_fold_has_no_support() {
        let k = k();
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let normals = [Vec3::new(-0.8, 0.0, 0.6), Vec3::new(-1.0, 0.0, 0.0)];
        let r = edge_support(
            &k,
            &curve,
            Extent1d::from_min_max(0.0, 360.0),
            normals,
            0.0,
            10.0,
        )
        .unwrap();
        assert!(r.is_none());
    }

    /// A fan straddling 180 degrees keeps its short arc (the ends' angles 170 and -170 span 20).
    #[test]
    fn a_fan_across_180_degrees_is_the_short_arc() {
        let k = k();
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let (c, s) = (
            det::cos(10.0_f64.to_radians()),
            det::sin(10.0_f64.to_radians()),
        );
        let normals = [Vec3::new(-c, 0.0, s), Vec3::new(-c, 0.0, -s)];
        let e = edge_support(
            &k,
            &curve,
            Extent1d::from_min_max(0.0, 360.0),
            normals,
            0.0,
            3.0,
        )
        .unwrap()
        .unwrap();
        let dist = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            (det::powi(rho - 7.0, 2) + det::powi(q.z - 10.0, 2)).sqrt()
        };
        let in_fan = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            rho <= 7.0 - 3.0 * c + 1e-12 && (q.z - 10.0).abs() <= 3.0 * s + 1e-12
        };
        check_support(&k, &e, 3.0, dist, in_fan);
    }
}
