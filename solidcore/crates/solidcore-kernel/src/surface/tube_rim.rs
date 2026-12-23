//! The circle along which a ring torus touches the cylinder of its tube, in closed form.
//!
//! A tube bent round a circle and the straight tube that carries on from it (a round that runs
//! from a curved edge into a straight one, a ring slid square to its axis) are a torus of radii
//! `R > r` and a cylinder of radius `r` whose axis is tangent to the torus's centre circle.
//! With `x` the distance from the cylinder's axis away from the torus's centre, `y` along the
//! torus's axis and `z` along the cylinder's, all from the point where the two centre lines
//! touch, a point of the cylinder has `x² + y² = r²`, and it is on the torus where
//! `(√((R + x)² + z²) − R)² = x²`. As `R + x > 0`, that is
//!
//! - `z = 0`: the whole circle of the tube at the touching point, along which the two surfaces'
//!   normals agree (the *rim*), or
//! - `z² = −4 R x`: an *arch* either way along the cylinder, on the half of the cylinder nearest
//!   the torus's axis (`x ≤ 0`) and, as `√((R + x)² + z²) − R = −x`, on the half of the torus
//!   farthest from it.
//!
//! Where one of the two domains leaves no room for an arch, the rim is all there is, and
//! [`rim_contact`] gives it as circles. The general intersector finds the same circles by
//! marching along a contact where `n₁ × n₂ = 0`.

use crate::curve::curve::Curve;
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::error::Result;
use crate::geom::axis2_placement::{axes_are_orthonormal, Axis2Placement};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::math::gamma;
use crate::surface::cone::Cone;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surf_of_revolution::Revolved;
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};
use crate::surface::torus::Torus;

/// The frame of the rim of a torus and a cylinder of its tube's radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TubeRim {
    /// The rim's centre, where the cylinder's axis touches the torus's centre circle.
    pub(crate) origin: Point3,
    /// The unit direction from the torus's centre to [`Self::origin`].
    pub(crate) radial: Vec3,
    /// The torus's unit axis.
    pub(crate) around: Vec3,
    /// The cylinder's unit axis.
    pub(crate) axial: Vec3,
    /// The torus's major radius.
    pub(crate) major: f64,
    /// The torus's tube radius.
    pub(crate) minor: f64,
    /// The cylinder's radius, the tube's within [`Self::rounding`].
    pub(crate) radius: f64,
    /// How far rounding can have moved the two surfaces from where they are taken to be.
    pub(crate) rounding: f64,
}

impl TubeRim {
    /// The rim of `a` and `b`, a torus and a cylinder in either order: `None` unless the axes
    /// are square, the cylinder's is tangent to the torus's centre circle and the two radii are
    /// one, each to rounding, and rounding is below `tol`.
    pub(crate) fn of(
        a: Option<AnalyticSupport>,
        b: Option<AnalyticSupport>,
        tol: f64,
    ) -> Option<Self> {
        use AnalyticSupport::{Cylinder, Torus};
        let (cyl, torus) = if matches!(a, Some(Torus { .. })) {
            (b, a)
        } else {
            (a, b)
        };
        let (
            Some(Cylinder {
                placement: c,
                radius: r,
            }),
            Some(Torus {
                placement: t,
                major_radius: major,
                minor_radius: minor,
            }),
        ) = (cyl, torus)
        else {
            return None;
        };
        let (axial, around) = (c.z_axis(), t.z_axis());
        let centres = t.origin() - c.origin();
        let from_torus = axial * centres.dot(axial) - centres;
        let separation = from_torus.length();
        let rounding = gamma(64) * (1.0 + major + r + c.origin().length() + t.origin().length());
        (major > rounding
            && r > rounding
            && rounding < tol
            && separation > rounding
            && axes_are_orthonormal(c.x_axis(), c.y_axis())
            && axes_are_orthonormal(t.x_axis(), t.y_axis())
            && axial.dot(around).abs() <= gamma(32)
            && from_torus.dot(around).abs() <= rounding
            && (separation - major).abs() <= rounding
            && (r - minor).abs() <= rounding)
            .then(|| Self {
                origin: t.origin() + from_torus,
                radial: from_torus / separation,
                around,
                axial,
                major,
                minor,
                radius: r,
                rounding,
            })
    }

    /// How far a point of the rim's circle, of the torus's tube radius about [`Self::origin`],
    /// can be from either surface: [`Self::of`] takes the centre up to one `rounding` off the
    /// torus's centre circle in its plane and one off that plane, and the radii one apart. The
    /// fourth is for the frame's directions and the circle's own evaluation.
    fn deviation(&self) -> f64 {
        4.0 * self.rounding
    }
}

/// The angle of `v` in the frame of `x` and `y`, degrees.
fn angle_deg(v: Vec3, x: Vec3, y: Vec3) -> f64 {
    det::atan2(v.dot(y), v.dot(x)).to_degrees()
}

/// Whether `ivl` (degrees) lies in the half turn about `centre`, but for `slack` at its ends.
fn in_half_turn(ivl: Extent1d, centre: f64, slack: f64) -> bool {
    let mid = 0.5 * (ivl.min() + ivl.max());
    let nearest = centre + 360.0 * ((mid - centre) / 360.0).round();
    ivl.min() >= nearest - 90.0 - slack && ivl.max() <= nearest + 90.0 + slack
}

/// The whole contact of the torus `t` over `uv_domain` with the cylinder `c` over
/// `other_uv_domain` (NURB parameters), where it is their rim and nothing else: one circle arc
/// for each stretch of the rim in both domains, split at both surfaces' seams, each
/// `Tangent`, with no UV curves (as the other closed forms of a torus).
///
/// `None`, for the general intersector to decide, wherever that is not plain: a pair that
/// [`TubeRim::of`] does not take or whose rounding is not far below `tol`; a horn or spindle
/// torus; an arch that may lie in both domains; a rim off either domain (the surfaces stay
/// within a tolerance of each other some way past it), and arcs too short to tell from a
/// touching point; an end of either surface beside the rim but not on it, within the band about it
/// where the two are a tolerance apart (that end's own edge lies along the rim there, and the
/// marched contact is what the pieces were joined by before); and an arc open by less than a
/// circle's closing.
///
/// # Errors
///
/// Those of the domains' conversion and of the circles.
pub(crate) fn rim_contact(
    k: &Kernel,
    t: &Torus,
    uv_domain: &Extent2d,
    c: &Cone,
    other_uv_domain: &Extent2d,
    tol: f64,
) -> Result<Option<SurfaceIntersection>> {
    /// How far below the tolerance the rounding is to be, and how far above it an arc's length.
    const CLEAR: f64 = 100.0;
    /// How far below the tolerance an end that lies on the rim may be off it.
    const ON: f64 = 1e4;
    /// The least opening of an arc that is no whole circle, degrees: twice what
    /// [`Ellipse::new_circle`] closes.
    const OPEN_DEG: f64 = 0.02;
    if !(t.base().planar_generator && c.is_cylinder_class()) {
        return Ok(None);
    }
    let frame: [Axis2Placement; 2] = [t.base().position, c.rev().position];
    let [ring, tube] = frame;
    let Some(rim) = TubeRim::of(
        Some(AnalyticSupport::Torus {
            placement: ring,
            major_radius: t.major_radius(),
            minor_radius: t.minor_radius(),
        }),
        Some(AnalyticSupport::Cylinder {
            placement: tube,
            radius: c.base_radius(),
        }),
        tol / CLEAR,
    ) else {
        return Ok(None);
    };
    if rim.major - rim.minor <= CLEAR * tol {
        return Ok(None);
    }

    // the domains as angles in degrees and heights in millimetres
    let on_ring = t.convert_domain_from_nurbs_to_step(k, uv_domain)?;
    let on_tube = c.convert_domain_from_nurbs_to_step(k, other_uv_domain)?;
    let slack = (rim.rounding / rim.minor).to_degrees();

    // the rim's height on the cylinder and sweep angle on the torus, inside both domains
    let height = (rim.origin - tube.origin()).dot(rim.axial);
    let heights = on_tube.v_interval();
    if !(heights.min() <= height + rim.rounding && heights.max() >= height - rim.rounding) {
        return Ok(None);
    }
    let sweep = on_ring.u_interval();
    let at = angle_deg(rim.radial, ring.x_axis(), ring.y_axis());
    let at = at + 360.0 * ((sweep.min() - slack - at) / 360.0).ceil();
    if at.is_nan() || at > sweep.max() + slack {
        return Ok(None);
    }

    // each end on the rim or clear of the band about it where the two surfaces are within `tol`
    // of each other: `z` along the cylinder from the rim, their outermost points are
    // `z² / 2(R + r)` apart
    let beside = |end: f64| {
        let off = end.abs();
        off > rim.rounding.max(tol / ON) && off < (2.0 * (rim.major + rim.minor) * tol).sqrt()
    };
    let along_ring = |angle: f64| (angle - at).to_radians() * rim.major;
    if [heights.min() - height, heights.max() - height]
        .into_iter()
        .chain(
            [sweep.min(), sweep.max()]
                .into_iter()
                .flat_map(|e| [-360.0, 0.0, 360.0].map(|turn| along_ring(e + turn))),
        )
        .any(beside)
    {
        return Ok(None);
    }

    // the angle about the rim, from the radial direction towards the torus's axis: the torus's
    // own tube angle, and the cylinder's angle from where its zero lies, either way round
    let on_ring_tube = on_ring.v_interval();
    let zero = angle_deg(tube.x_axis(), rim.radial, rim.around);
    let turn = on_tube.u_interval();
    let on_cylinder = if rim.radial.cross(rim.around).dot(rim.axial) > 0.0 {
        Extent1d::from_min_max(zero + turn.min(), zero + turn.max())
    } else {
        Extent1d::from_min_max(zero - turn.max(), zero - turn.min())
    };

    // an arch has a point in both domains only on the cylinder's inner half, on the torus's
    // outer half, and with both going on from the rim to one side of it: less than a quarter
    // turn of the torus from it, as the arch's `tan = z / (R + x)`
    if !in_half_turn(on_cylinder, 0.0, slack) && !in_half_turn(on_ring_tube, 180.0, slack) {
        let (back, ahead) = (sweep.min() - at, sweep.max() - at);
        let ahead_of = ahead > slack || back + 360.0 < 90.0 - slack;
        let behind = back < -slack || ahead - 360.0 > slack - 90.0;
        let up = heights.max() > height + rim.rounding;
        let down = heights.min() < height - rim.rounding;
        let same = rim.around.cross(rim.radial).dot(rim.axial) > 0.0;
        let (with_up, with_down) = if same {
            (ahead_of, behind)
        } else {
            (behind, ahead_of)
        };
        if (up && with_up) || (down && with_down) {
            return Ok(None);
        }
    }

    // the stretches of the rim in both domains
    let clear = (CLEAR * tol / rim.minor).to_degrees();
    let mut arcs: Vec<Extent1d> = Vec::new();
    let mut points: Vec<f64> = Vec::new();
    let first = ((on_ring_tube.min() - on_cylinder.max()) / 360.0).floor();
    for i in 0..4 {
        let turns = 360.0 * (first + f64::from(i));
        let from = on_ring_tube.min().max(on_cylinder.min() + turns);
        let to = on_ring_tube.max().min(on_cylinder.max() + turns);
        if to - from >= 360.0 - slack {
            arcs.push(Extent1d::from_min_max(from, from + 360.0));
        } else if to - from > 360.0 - OPEN_DEG {
            return Ok(None);
        } else if to - from >= clear {
            arcs.push(Extent1d::from_min_max(from, to));
        } else if to - from > slack {
            return Ok(None);
        } else if to - from >= -slack {
            points.push(0.5 * (from + to));
        }
    }
    // the domains' ends can meet at a point too: a seam's when an arc ends there
    let ends_there = |p: f64| {
        arcs.iter().any(|a| {
            [a.min(), a.max()].into_iter().any(|e| {
                let apart = (p - e).abs() % 360.0;
                apart.min(360.0 - apart) <= 2.0 * slack
            })
        })
    };
    if arcs.is_empty() || !points.into_iter().all(ends_there) {
        return Ok(None);
    }

    let mut out = SurfaceIntersection::default();
    for arc in arcs {
        out.curves_3d.push(Curve::from(Ellipse::new_circle(
            k,
            rim.origin,
            rim.radial,
            rim.around,
            arc,
            rim.minor,
            &EllipseOptions::default(),
        )?));
        out.surface1_uv_curves.push(None);
        out.surface2_uv_curves.push(None);
        out.curve_types.push(TsectCurveType::Tangent);
        out.deviations.push(rim.deviation());
    }
    Ok(Some(out))
}

#[cfg(test)]
#[path = "tube_rim_tests.rs"]
mod tests;
