//! The strips of two parallel cylinder walls that overlap past touching by a hair, merged by
//! their proved distance (not upstream, SolidCraft #18235).
//!
//! Two parallel cylinders whose walls overlap past touching by `δ = r₁ + r₂ − d` (`d` the
//! distance between their axes) cross in two lines `2√(2δ r₁ r₂ / (r₁ + r₂))` apart, and
//! between them each wall lies inside the other cylinder, within `δ` of its wall, along a thin
//! strip (docs/booleans.md §6, "Circles a hair less than tangent"). Up to the contact tolerance
//! ([`contact_tol_3d`]) the walls touch along one line and there is no strip. Past it and up to
//! the intersection tolerance ([`xsect_tol_3d`], twice it) the walls cross, the strips are
//! imprinted, and every point the classification of the remaining faces takes on a strip's
//! edges (the crossing lines on the other wall, the rim arcs on the other's end faces) lies on
//! the other operand's boundary, which gives no class (`classify_remaining`, `merge/p4.rs`,
//! #6472), and the radial sector at a crossing line, stepped off it within the tolerance of
//! the other wall, reads either side (`classify_edge_faces`, at 1.99e-5): the strips were kept
//! or dropped as the flood left them, and the union was not a closed solid. The overlap past the contact tolerance is a real overlap, so the strips are
//! merged: each is classified as what lies just inside the other wall, where the other
//! operand's material is (a union drops both strips and joins the walls along the crossing
//! lines into one solid; a difference keeps the tool's strip as the groove's floor).
//!
//! **The proof** ([`strip_witness`]). The strip is merged only where the distance between it
//! and the other wall is proved within the intersection tolerance over the whole strip, from
//! the definitions, not from samples. Let face `f` lie on the cylinder of radius `r₁` about an
//! axis, and the other operand's face `g` on a cylinder of radius `r₂` about a parallel axis at
//! distance `d`. A point of `f`'s cylinder at angle `φ` from the direction towards `g`'s axis
//! lies at distance `ρ(φ) = √(d² + r₁² − 2 d r₁ cos φ)` from `g`'s axis, increasing in `|φ|`
//! on `[0, π]`; so every point of `f`'s cylinder lies at least `d − r₁ = r₂ − δ` from it, within
//! `δ` inside `g`'s wall. `f`'s edges must be lines along the axis (rulings) and circles on
//! `f`'s cylinder (cross sections), and each end and the middle of each edge must lie within
//! `r₂ + t` of `g`'s axis, `t` the intersection tolerance, read as every contact site reads a
//! distance ([`within_contact_tol`]). Those points lie in the window `|φ| ≤ α`,
//! `cos α = (d² + r₁² − (r₂ + t)²) / (2 d r₁)`, and `α` must be under `π / 4`: an arc whose
//! ends and middle lie in such a window lies in it (one that left it through `φ = π` would turn
//! more than `2π − 2α`, and its middle would lie more than `π − 2α > α` from the window's
//! middle), and so does a ruling, and so does the face they bound (its rims are its edges).
//! Over the face, then, `r₂ − δ ≤ ρ ≤ r₂ + t`: within `max(δ, t)` of `g`'s wall, both sides
//! proved. The face's rulings must lie on `g`'s wall (the crossing lines) and its heights
//! within `g`'s, so `g` is the wall the strip lies along, not one beyond its ends.
//!
//! **The class.** The strip lies within the tolerance of `g`'s wall on the side of `g`'s axis,
//! so it takes the class of the point `w` a hundred intersection tolerances (and under half
//! `r₂`) further in from the strip's middle, clear of `g`'s boundary; the caller
//! (`strip_region`, `merge/p4.rs`) classifies `w` against the other operand with the boundary
//! solve, as it classifies the edge points, before the radial sector at a common edge and
//! before the edge points of a remaining face. A face that is no such strip is classified as
//! before.
//!
//! | Rust | What |
//! |------|------|
//! | [`strip_witness`] | where a face is such a strip of a wall of the other operand, the point whose class it takes |
//!
//! Deviations: not upstream. The cylinders only (not cones), from outside each other (two
//! bosses, two holes or a boss and a hole crossing by a hair, not one cylinder inside another).

use crate::curve::curve::CurveKind;
use crate::error::Result;
use crate::geom::tol::{contact_tol_3d, within_contact_tol, xsect_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, Brep, FaceId};

/// The length of the cross product of two unit axes, or of a unit axis and a ruling's unit
/// direction, within which they are parallel.
const PARALLEL: f64 = 1.0e-9;

/// How far in from the strip the witness lies, in intersection tolerances.
const WITNESS_STEP: f64 = 100.0;

/// A face's cylinder: a point of its axis, its unit axis and its radius.
#[derive(Clone, Copy)]
struct Cylinder {
    origin: Point3,
    axis: Vec3,
    radius: f64,
}

impl Cylinder {
    /// The distance of `p` from the axis.
    fn off_axis(&self, p: Point3) -> f64 {
        let v = p - self.origin;
        (v - v.dot(self.axis) * self.axis).length()
    }

    /// The height of `p` along the axis.
    fn height(&self, p: Point3) -> f64 {
        (p - self.origin).dot(self.axis)
    }
}

/// What the edges of a face on a cylinder are: the ends and middles of all of them, and the
/// ends of its rulings.
struct Boundary {
    points: Vec<Point3>,
    rulings: Vec<Point3>,
}

/// Where face `f` of `source` is a strip of a wall of `opposite` (the module's proof): the
/// point whose class it takes, a hundred intersection tolerances inside that wall from the
/// strip's middle; `None` where it is not proved to be one.
///
/// # Errors
///
/// Those of the queries of the faces, edges, vertices and curves.
pub(crate) fn strip_witness(
    k: &Kernel,
    source: &Brep,
    f: FaceId,
    opposite: &Brep,
) -> Result<Option<Point3>> {
    let Some(own) = cylinder(source, f)? else {
        return Ok(None);
    };
    let contact = contact_tol_3d(k);
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    // the candidate walls first, from the surfaces alone (a face of another kind, or a wall
    // not parallel, or not crossing within twice the intersection tolerance, costs no edge
    // evaluation); the band is read exactly below
    let mut walls = Vec::new();
    for g in bp1::faces(opposite, None)? {
        let Some(wall) = cylinder(opposite, g)? else {
            continue;
        };
        if own.axis.cross(wall.axis).length() > PARALLEL {
            continue;
        }
        let distance = wall.off_axis(own.origin);
        let overlap = own.radius + wall.radius - distance;
        if distance > 0.0 && overlap > 0.0 && overlap <= 2.0 * reach {
            walls.push((g, wall, distance, overlap));
        }
    }
    if walls.is_empty() {
        return Ok(None);
    }
    let Some(boundary) = boundary(k, source, f, &own)? else {
        return Ok(None);
    };
    for (g, wall, distance, overlap) in walls {
        let size = boundary
            .points
            .iter()
            .fold(own.origin.max_dimension(), |m, p| m.max(p.max_dimension()))
            .max(wall.origin.max_dimension())
            + own.radius.max(wall.radius);
        if within_contact_tol(overlap, contact, size) || !within_contact_tol(overlap, reach, size) {
            continue;
        }
        // the window the edges' points must lie in is under a quarter turn
        let far = wall.radius + reach;
        let cos_window = (distance * distance + own.radius * own.radius - far * far)
            / (2.0 * distance * own.radius);
        // (a NaN window is no window)
        if cos_window.is_nan() || cos_window < core::f64::consts::FRAC_1_SQRT_2 {
            continue;
        }
        let inside = |p: &Point3| {
            let rho = wall.off_axis(*p);
            rho <= wall.radius || within_contact_tol(rho - wall.radius, reach, size)
        };
        let on_wall =
            |p: &Point3| within_contact_tol((wall.off_axis(*p) - wall.radius).abs(), reach, size);
        if !boundary.points.iter().all(inside) || !boundary.rulings.iter().all(on_wall) {
            continue;
        }
        let Some((low, high)) = vertex_heights(opposite, g, &wall)? else {
            continue;
        };
        if !boundary.points.iter().all(|p| {
            let h = wall.height(*p);
            h >= low - reach && h <= high + reach
        }) {
            continue;
        }
        // the witness: from the strip's middle, towards `g`'s axis
        let gap = wall.origin - own.origin;
        let towards = (gap - gap.dot(own.axis) * own.axis) / distance;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in &boundary.points {
            let h = own.height(*p);
            lo = lo.min(h);
            hi = hi.max(h);
        }
        let step = (WITNESS_STEP * reach).min(0.5 * wall.radius);
        let middle = own.origin + (0.5 * (lo + hi)) * own.axis;
        return Ok(Some(middle + (own.radius + step) * towards));
    }
    Ok(None)
}

/// Face `f`'s cylinder, where its surface is one (a cone of zero half angle) of a positive,
/// finite radius; `None` otherwise.
///
/// # Errors
///
/// Those of reading the face.
fn cylinder(b: &Brep, f: FaceId) -> Result<Option<Cylinder>> {
    let Some(SurfaceKind::Cone(cone)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    if !cone.is_cylinder() {
        return Ok(None);
    }
    let position = *cone.rev().position();
    let radius = cone.radius(0.0);
    Ok((radius.is_finite() && radius > 0.0).then_some(Cylinder {
        origin: position.origin(),
        axis: position.z_axis(),
        radius,
    }))
}

/// The ends and middles of face `f`'s edges and the ends of its rulings, where every edge is
/// a ruling of `own` (a line along its axis) or a cross section of it (a circle on it), and
/// there is a ruling; `None` otherwise.
///
/// # Errors
///
/// Those of the queries of the face's edges, their vertices and curves.
fn boundary(k: &Kernel, b: &Brep, f: FaceId, own: &Cylinder) -> Result<Option<Boundary>> {
    let mut out = Boundary {
        points: Vec::new(),
        rulings: Vec::new(),
    };
    for e in face4::edges(b, f, None, false, None)? {
        let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        let (s, z) = (b.vertex(s)?.point, b.vertex(z)?.point);
        let data = b.edge(e)?;
        let Some(curve) = data.curve.as_ref() else {
            return Ok(None);
        };
        let middle = curve.evaluate_point(k, data.interval.evaluate(0.5))?;
        match curve.kind() {
            CurveKind::Line(_) => {
                let along = z - s;
                let length = along.length();
                if length.is_nan()
                    || length <= 0.0
                    || along.cross(own.axis).length() > PARALLEL * length
                {
                    return Ok(None);
                }
                out.rulings.extend([s, z]);
            }
            CurveKind::Ellipse(ellipse) if ellipse.is_circle() => {
                // a circle on the cylinder is a cross section of it
                let on = |p: Point3| (own.off_axis(p) - own.radius).abs() <= PARALLEL * own.radius;
                if !(on(s) && on(z) && on(middle)) {
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        }
        out.points.extend([s, z, middle]);
    }
    Ok((!out.rulings.is_empty()).then_some(out))
}

/// The lowest and highest heights along `wall`'s axis of face `g`'s vertices; `None` for a
/// face without vertices.
///
/// # Errors
///
/// Those of the queries of the face's edges and vertices.
fn vertex_heights(b: &Brep, g: FaceId, wall: &Cylinder) -> Result<Option<(f64, f64)>> {
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for e in face4::edges(b, g, None, false, None)? {
        let (s, z) = edge::start_end_vertices(b, e)?;
        for v in [s, z].into_iter().flatten() {
            let h = wall.height(b.vertex(v)?.point);
            low = low.min(h);
            high = high.max(h);
        }
    }
    Ok((low.is_finite() && high.is_finite()).then_some((low, high)))
}
