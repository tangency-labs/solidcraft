//! A circular edge: the circle its curve lies on, and which way along the circle's axis is out
//! of the body the edge bounds. What a pick of a hole's or a boss's rim stands for.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`edge_circle`]          | (none)   |
//! | [`axis_out_of_material`] | (none)   |
//! | [`flat_support`]         | (none)   |
//! | [`joined_support_rim`]   | (none)   |
//!
//! Deviations: no upstream counterpart.

use crate::curve::curve::CurveKind;
use crate::curve::ellipse::Ellipse;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::math::MODEL_TOL;
use crate::topology::{edge, Brep, EdgeId};

const OP: &str = "query::circle_edge";

/// The circle an edge's curve lies on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeCircle {
    /// The circle's centre.
    pub center: Point3,
    /// The unit normal of the circle's plane (its axis), in the curve's own sense.
    pub axis: Vec3,
    /// The circle's radius.
    pub radius: f64,
}

/// The circle edge `e`'s curve lies on, read from the exact curve: a circle, or a rational
/// quadratic spline that is one ([`Ellipse::is_nurb_curve_circle`]). `None` for any other curve
/// and for an edge without a curve.
///
/// # Errors
///
/// A dangling edge; those of [`Ellipse::is_nurb_curve_circle`].
pub fn edge_circle(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<EdgeCircle>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let circle = match curve.kind() {
        CurveKind::Ellipse(c) if c.is_circle_class() => Some(c.copy(k)?),
        CurveKind::BSpline(_) => Ellipse::is_nurb_curve_circle(k, curve, None)?,
        _ => None,
    };
    Ok(circle.map(|c| {
        let c = c.canonical();
        EdgeCircle {
            center: c.position.origin(),
            axis: c.position.z_axis(),
            radius: c.radius_x,
        }
    }))
}

/// A circle's `axis` signed to point out of the material the circle bounds, from the outward
/// unit normals of the faces along its edge, each with its proved bound: the way their sum leans
/// along the axis. A cap across the axis leans along it fully, a wall around it not at all, so a
/// hole's or a boss's rim points out of its cap. `None` when the sum leans neither way by more
/// than the bounds and the model tolerance (a rim between two walls).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an axis of no length or a value that is not finite.
pub fn axis_out_of_material(axis: Vec3, normals: &[(Vec3, f64)]) -> Result<Option<Vec3>> {
    let axis = axis.unitize()?;
    let (mut lean, mut bound) = (0.0, MODEL_TOL);
    for &(n, b) in normals {
        lean += n.dot(axis);
        bound += b;
    }
    if !(lean.is_finite() && bound.is_finite()) {
        return Err(SolidError::invalid_input(
            OP,
            "a normal or its bound is not finite",
        ));
    }
    Ok(if lean > bound {
        Some(axis)
    } else if lean < -bound {
        Some(-axis)
    } else {
        None
    })
}

/// A whole circular rim measured from an exact boundary edge.
#[derive(Clone, Copy, Debug)]
pub struct SupportRim {
    /// The boundary edge's index.
    pub edge: usize,
    /// A point on the rim.
    pub point: Point3,
    /// The circle's centre.
    pub center: Point3,
    /// The circle's radius.
    pub radius: f64,
}

/// A measured circle whose boundary edge closes within the body's tolerance.
pub fn whole_support_rim(
    edge: usize,
    start: Point3,
    end: Point3,
    center: Point3,
    radius: f64,
    tolerance: f64,
) -> Option<SupportRim> {
    (start.distance(end) <= tolerance).then_some(SupportRim {
        edge,
        point: start,
        center,
        radius,
    })
}

/// One of the boundary edges a rim is cut into, measured as an arc of a circle.
#[derive(Clone, Copy, Debug)]
pub struct SupportArc {
    /// Where the edge starts.
    pub start: Point3,
    /// The circle's centre.
    pub center: Point3,
    /// The circle's radius.
    pub radius: f64,
    /// The angle the edge spans, radians.
    pub angle: f64,
}

/// The rim that `arcs`, edges that follow on from each other, make together: a bore and a cone
/// whose seams end at different places on the rim they share cut it in two. The rim is whole when
/// the arcs lie on one circle and their angles add up to a full turn, both within `tolerance` (the
/// turn measured along the circle). It is named by `edge`, and its point is the first arc's start.
/// `None` for no arcs, arcs of different circles and a rim with a gap in it.
pub fn joined_support_rim(edge: usize, arcs: &[SupportArc], tolerance: f64) -> Option<SupportRim> {
    let first = arcs.first()?;
    let one_circle = arcs.iter().all(|a| {
        a.center.distance(first.center) <= tolerance && (a.radius - first.radius).abs() <= tolerance
    });
    let turn: f64 = arcs.iter().map(|a| a.angle).sum();
    let gap = (std::f64::consts::TAU - turn).abs() * first.radius;
    (one_circle && gap <= tolerance).then_some(SupportRim {
        edge,
        point: first.start,
        center: first.center,
        radius: first.radius,
    })
}

/// A surface the outward walk can cross, measured with its material side.
#[derive(Clone, Copy, Debug)]
pub enum SupportSurface {
    /// An internal cone's unit axis, pointing in the direction it widens.
    WideningCone(Vec3),
    /// A plane's unit normal out of the material.
    Plane(Vec3),
}

/// The flat face reached from a cylindrical wall's rim, possibly across widening cones.
#[derive(Clone, Copy, Debug)]
pub struct FlatSupport {
    /// The flat face's index.
    pub face: usize,
    /// The rim on that face.
    pub rim: SupportRim,
    /// The direction out of the material.
    pub outward: Vec3,
    /// Whether the walk crossed any cone.
    pub widened: bool,
}

/// Walk from the whole rim of `wall` nearest `near`, over internal cones that widen, to a
/// flat face square to their axis. With no cone the wall's own rim is returned. The callbacks
/// supply exact topology and measured whole circles/surfaces; no mesh is read. A strictly
/// increasing radius and a visited-face check bound the walk even on malformed topology.
/// `None` for an interrupted rim, a narrowing cone or a non-planar/slanted support.
pub fn flat_support(
    wall: usize,
    near: Point3,
    tolerance: f64,
    rims: impl Fn(usize) -> Vec<SupportRim>,
    across: impl Fn(usize, usize) -> Option<usize>,
    surface: impl Fn(usize) -> Option<SupportSurface>,
) -> Option<FlatSupport> {
    let mut rim = rims(wall)
        .into_iter()
        .min_by(|a, b| a.center.distance(near).total_cmp(&b.center.distance(near)))?;
    let mut face = wall;
    let mut outward: Option<Vec3> = None;
    let mut visited = vec![wall];
    loop {
        let next = across(rim.edge, face)?;
        if visited.contains(&next) {
            return None;
        }
        visited.push(next);
        match surface(next)? {
            SupportSurface::Plane(normal) => {
                if outward.is_some_and(|axis| normal.distance(axis) > 1e-6) {
                    return None;
                }
                return Some(FlatSupport {
                    face: next,
                    rim,
                    outward: normal,
                    widened: outward.is_some(),
                });
            }
            SupportSurface::WideningCone(axis) => {
                let wide = rims(next)
                    .into_iter()
                    .max_by(|a, b| a.radius.total_cmp(&b.radius))?;
                if !wide.radius.is_finite() || wide.radius <= rim.radius + tolerance {
                    return None;
                }
                face = next;
                rim = wide;
                outward = Some(axis);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Topology with measured whole circles: wall r=3.3 ends at z=19, then two widening
    /// cones reach r=4.3 at z=20 and r=4.6 at z=20.3. The flat rim is therefore z=20.3.
    /// Without those cones, a thicker wall ends directly on the flat at z=28.
    #[test]
    fn a_flat_support_walk_crosses_widening_cones_or_ends_at_the_wall() {
        let ring = |edge, radius, z| SupportRim {
            edge,
            point: Point3::new(radius, 0.0, z),
            center: Point3::new(0.0, 0.0, z),
            radius,
        };
        let up = Vec3::new(0.0, 0.0, 1.0);
        let near = Point3::new(3.3, 0.0, 18.0);
        let walk = |second_radius, tilted| {
            flat_support(
                0,
                near,
                1e-6,
                |f| match f {
                    0 => vec![ring(0, 3.3, 0.0), ring(1, 3.3, 19.0)],
                    1 => vec![ring(1, 3.3, 19.0), ring(2, 4.3, 20.0)],
                    2 => vec![ring(2, 4.3, 20.0), ring(3, second_radius, 20.3)],
                    _ => Vec::new(),
                },
                |e, f| match (e, f) {
                    (1, 0) => Some(1),
                    (2, 1) => Some(2),
                    (3, 2) => Some(3),
                    _ => None,
                },
                |f| match f {
                    1 | 2 => Some(SupportSurface::WideningCone(up)),
                    3 => Some(SupportSurface::Plane(if tilted { -up } else { up })),
                    _ => None,
                },
            )
        };
        let support = walk(4.6, false).unwrap();
        assert_eq!(support.face, 3);
        assert_eq!(support.rim.center.z, 20.3);
        assert_eq!(support.rim.radius, 4.6);
        assert_eq!(support.outward, up);
        assert!(support.widened);
        assert!(
            walk(4.0, false).is_none(),
            "a narrowing cone is not a support"
        );
        assert!(
            walk(4.6, true).is_none(),
            "the flat must face out along the cone"
        );
        let plain = flat_support(
            0,
            near,
            1e-6,
            |_| vec![ring(0, 3.3, 0.0), ring(1, 3.3, 28.0)],
            |_, _| Some(3),
            |_| Some(SupportSurface::Plane(up)),
        )
        .unwrap();
        assert_eq!(plain.face, 3);
        assert_eq!(plain.rim.center.z, 28.0);
        assert!(!plain.widened);
        assert!(whole_support_rim(1, near, near + up, near, 3.3, 1e-6).is_none());
    }

    /// The rim r=3.3 at z=3 in two halves, and in a third and two thirds, is whole. With a tenth of
    /// a radian missing it has a gap of 0.33 mm; half of it with half of another circle (wider, or
    /// at z=2) is no rim.
    #[test]
    fn arcs_make_a_whole_rim_when_they_go_once_round_one_circle() {
        use std::f64::consts::{PI, TAU};
        let arc = |radius: f64, z: f64, [x, y]: [f64; 2], angle: f64| {
            let center = Point3::new(20.0, 15.0, z);
            let start = center + Vec3::new(x, y, 0.0) * radius;
            SupportArc {
                start,
                center,
                radius,
                angle,
            }
        };
        // Unit directions from the centre, 0, 120 and 180 degrees round.
        let (at_0, at_120, at_180) = ([1.0, 0.0], [-0.5, 0.75_f64.sqrt()], [-1.0, 0.0]);
        let half = arc(3.3, 3.0, at_0, PI);
        let whole = [
            [half, arc(3.3, 3.0, at_180, PI)],
            [
                arc(3.3, 3.0, at_0, TAU / 3.0),
                arc(3.3, 3.0, at_120, 2.0 * TAU / 3.0),
            ],
        ];
        for arcs in whole {
            let rim = joined_support_rim(7, &arcs, 1e-6).unwrap();
            assert_eq!((rim.edge, rim.radius), (7, 3.3));
            assert_eq!(rim.center, Point3::new(20.0, 15.0, 3.0));
            assert!(rim.point.distance(Point3::new(23.3, 15.0, 3.0)) < 1e-12);
        }
        for other in [
            arc(3.3, 3.0, at_180, PI - 0.1),
            arc(3.4, 3.0, at_180, PI),
            arc(3.3, 2.0, at_180, PI),
        ] {
            assert!(joined_support_rim(7, &[half, other], 1e-6).is_none());
        }
        assert!(joined_support_rim(7, &[half], 1e-6).is_none());
        assert!(joined_support_rim(7, &[], 1e-6).is_none());
    }

    /// A cylinder r 5, h 10 about +z from the origin: its two rims are circles of radius 5 about
    /// the z axis at z = 0 and z = 10; its seam is no circle.
    #[test]
    fn a_cylinder_rims_are_circles_about_its_axis() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0)
            .unwrap();
        let mut heights = Vec::new();
        let mut others = 0;
        for e in b.edge_list().iter().copied() {
            match edge_circle(&k, &b, e).unwrap() {
                Some(c) => {
                    assert!((c.radius - 5.0).abs() < 1e-9, "{c:?}");
                    assert!(c.center.x.abs() < 1e-9 && c.center.y.abs() < 1e-9, "{c:?}");
                    assert!((c.axis.z.abs() - 1.0).abs() < 1e-9, "{c:?}");
                    heights.push(c.center.z);
                }
                None => others += 1,
            }
        }
        heights.sort_by(f64::total_cmp);
        assert_eq!(heights.len(), 2, "{heights:?}");
        assert!(
            heights[0].abs() < 1e-9 && (heights[1] - 10.0).abs() < 1e-9,
            "{heights:?}"
        );
        assert_eq!(others, b.edge_list().len() - 2);
    }

    /// A rim on a cap leans with the cap's normal whichever way the axis is given; a rim between
    /// two walls (normals square to the axis) leans neither way; a cone's normal leans part way.
    #[test]
    fn a_circle_axis_points_out_of_its_cap() {
        let (up, down) = (Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, -1.0));
        let wall = (Vec3::new(1.0, 0.0, 0.0), 1e-15);
        assert_eq!(
            axis_out_of_material(up, &[(up, 1e-15), wall]).unwrap(),
            Some(up)
        );
        assert_eq!(
            axis_out_of_material(down * 3.0, &[(up, 1e-15), wall]).unwrap(),
            Some(up)
        );
        assert_eq!(
            axis_out_of_material(up, &[(down, 1e-15), wall]).unwrap(),
            Some(down)
        );
        assert_eq!(
            axis_out_of_material(up, &[wall, (Vec3::new(-1.0, 0.0, 0.0), 1e-15)]).unwrap(),
            None
        );
        let cone = (Vec3::new(0.6, 0.0, 0.8), 1e-15);
        assert_eq!(axis_out_of_material(down, &[cone, wall]).unwrap(), Some(up));
        assert!(axis_out_of_material(Vec3::ZERO, &[wall]).is_err());
        assert!(axis_out_of_material(up, &[(Vec3::new(f64::NAN, 0.0, 0.0), 0.0)]).is_err());
    }
}
