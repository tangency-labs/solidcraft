//! Extend up to a point or a vertex (#34040): the point is taken as the plane through it square to
//! the direction the extension leaves the picked edge in, and the extension goes up to that plane
//! by the one up-to-target path ([`super::extend_surface`] with [`super::ExtendLimit::UpTo`]): the
//! same search, refusals and cut back as up to any plane. Only the plane is worked out here.
//!
//! The direction is read at the point of the picked edges nearest the target point, on the edge
//! that point lies on: the surface's tangent direction square to the edge, away from the face
//! (a face lies left of its loop about its surface's own normal, so away is the loop's tangent
//! crossed with that normal, as [`crate::surface_ruled`] and [`crate::offset_curve`] read it). A
//! law strip leaves the edge at its angle to that, turned toward the face's normal: its ruling
//! there ([`solidcore_ops::ruled_strip::ruling_angle`], measured from the face's normal). So the
//! new edge passes through the point wherever the point lies on the extension; off it, through
//! the point's foot on a flat extension (the plane holds the edge's direction and the normal).

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_ops::ruled_strip::ruling_angle;
use solidcore_record::{Plane, Vec3};

use super::{ExtendMode, in_outer_loop, picked_edges, record_edge};
use crate::body::Body;
use crate::{KernelError, Result};

/// How near a vertex a pick must lie, in sizes of the body it picks on: the reach of an edge pick
/// ([`picked_edges`]), 5 % of the body's size.
const VERTEX_REACH: f64 = 0.05;

/// The plane an extension of `body`'s edges picked by `at` goes up to so that it reaches `point`
/// (`mode`, and for a law strip its `angle` in radians, as [`super::ExtendOptions`] give them):
/// through `point`, square to the direction the extension leaves the edge nearest `point` in, at
/// that edge's point nearest it (see the module notes).
///
/// # Errors
/// [`KernelError::Invalid`] for a point not finite, a pick at no boundary edge (as Extend refuses
/// it), a law angle out of range, a point behind the edge or on it (not past it by more than the
/// body's tolerance in that direction: a plane there would trim the face back, and a point target
/// only ever extends), and an edge with no direction or a face with no normal at that point.
pub fn up_to_point_plane(body: &Body, at: &[Vec3], point: Vec3, mode: ExtendMode, angle: f64) -> Result<Plane> {
    if !point.is_finite() {
        return Err(KernelError::Invalid("the point to extend up to is not finite".into()));
    }
    if at.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("an edge point is not finite".into()));
    }
    let r = crate::native::brep_record(body)?;
    let picked = picked_edges(&r, body.size(), at)?;
    // The picked edge nearest the point, and its point nearest it.
    let tol = (body.size() * 1e-9).max(1e-12);
    let mut nearest: Option<(f64, usize, usize, f64)> = None;
    for &(e, f) in &picked {
        let edge = record_edge(&r, e)?;
        let found = solidcore_ops::curve::closest_point_over(edge.parameters(), edge.interval, [point.x, point.y, point.z], tol)
            .map_err(|err| KernelError::Failed(format!("extend: the point of edge {e} nearest the target: {err:?}")))?;
        if let Some(c) = found
            && nearest.is_none_or(|(d, ..)| c.distance < d)
        {
            nearest = Some((c.distance, e, f, c.parameter));
        }
    }
    let (_, e, f, t) = nearest.ok_or_else(|| KernelError::Invalid("no point of the picked edges is nearest the target point".into()))?;
    let edge = record_edge(&r, e)?;
    let curve = ExactCurve::read(edge.parameters()).map_err(|err| KernelError::Failed(format!("extend: edge {e}'s curve: {err}")))?;
    let [t0, t1] = edge.interval;
    let fraction = if t1 == t0 { 0.0 } else { ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) };
    let (q, along) = curve.at(edge.interval, fraction).ok_or_else(|| KernelError::Invalid("the picked edge can't be evaluated there".into()))?;
    // The edge's tangent the way the face's outer loop runs it.
    let (loop_edges, i) = in_outer_loop(&r, f, e)?;
    let forward = loop_edges.get(i).is_some_and(|u| u.forward);
    let tangent = if forward { along } else { along * -1.0 };
    let face = r.faces.get(f).ok_or_else(|| KernelError::Failed(format!("extend: no face {f}")))?;
    let surface = ExactSurface::new(face.parameters()).map_err(|err| KernelError::Failed(format!("extend: face {f}'s surface: {err}")))?;
    let normal = surface
        .project(q, None, f64::INFINITY)
        .and_then(|[u, v]| surface.derivs(u, v))
        .and_then(|(_, su, sv)| su.cross(sv).normalized())
        .ok_or_else(|| KernelError::Invalid("the face has no normal where the picked edge is nearest the point: not supported yet".into()))?;
    // Away from the face, across the surface: the face lies left of its loop about this normal.
    let out = tangent
        .cross(normal)
        .normalized()
        .ok_or_else(|| KernelError::Invalid("the picked edge has no direction where it is nearest the point".into()))?;
    let direction = match mode {
        ExtendMode::Law => {
            // The law strip's ruling: `ruling` from the face's normal, toward `out`.
            let ruling = ruling_angle(angle).ok_or_else(|| KernelError::Invalid("the law extension's angle must lie between -90° and 90°".into()))?;
            let face_normal = if body.face_forward(f) { normal } else { normal * -1.0 };
            face_normal * ruling.det_cos() + out * ruling.det_sin()
        }
        _ => out,
    };
    if (point - q).dot(direction) <= body.tolerance() {
        return Err(KernelError::Invalid(
            "the point to extend up to lies behind the picked edge or on it: it must lie past the edge, the way the extension runs".into(),
        ));
    }
    Plane::from_normal(point, direction).ok_or_else(|| KernelError::Invalid("the extension has no direction at the picked edge".into()))
}

/// The vertex of `body` nearest `p`, wherever it is: where a vertex target of an extension is
/// found again as the body is now (a vertex reference follows its vertex, as a construction
/// point's does).
///
/// # Errors
/// [`KernelError::Invalid`] for a point not finite or a body with no vertex (a mesh too).
pub fn nearest_vertex(body: &Body, p: Vec3) -> Result<Vec3> {
    if !p.is_finite() {
        return Err(KernelError::Invalid("the vertex point is not finite".into()));
    }
    body.require_brep("a vertex to extend up to")?;
    let (_, at) = solidcore_ops::datum::nearest_vertex(body.record(), [p.x, p.y, p.z])
        .map_err(|_| KernelError::Invalid("the body has no vertex to extend up to".into()))?;
    Ok(Vec3::from(at))
}

/// [`nearest_vertex`], where `p` lies within [`VERTEX_REACH`] of the body's size of it: a vertex
/// picked by a point at it, as a new vertex target is.
///
/// # Errors
/// Those of [`nearest_vertex`], and [`KernelError::Invalid`] for a point farther than that from
/// every vertex.
pub fn vertex_near(body: &Body, p: Vec3) -> Result<Vec3> {
    let at = nearest_vertex(body, p)?;
    if at.dist(p) > body.size() * VERTEX_REACH + 1e-6 {
        return Err(KernelError::Invalid(format!("no vertex at [{}, {}, {}]", p.x, p.y, p.z)));
    }
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::super::{ExtendLimit, ExtendOptions, extend_surface};
    use super::*;
    use crate::{SplitTool, measure, patch_region};
    use solidcore_record::{Loop2, Region2, Seg2, Vec2};
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI};

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }
    fn area(b: &Body) -> f64 {
        measure(b).unwrap().area
    }
    /// The issue's sheet: the 20 × 20 square on XY, corners (0, 0) and (20, 20).
    fn sheet() -> Body {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![],
        };
        patch_region(&Plane::XY, &r).unwrap()
    }
    /// The extension of `body`'s edges at `at` up to `point`, as `surface.extend` makes it.
    fn up_to(body: &Body, at: &[Vec3], point: Vec3, mode: ExtendMode, angle: f64) -> Result<Body> {
        let plane = up_to_point_plane(body, at, point, mode, angle)?;
        let tool = SplitTool::Plane(plane);
        extend_surface(body, at, &ExtendOptions { mode, limit: ExtendLimit::UpTo(&tool), neighbours: true, angle })
    }

    /// The issue's example: the edge x = 20 up to (27, 5, 0) leaves along +x, so the plane is
    /// x = 27 and the sheet 27 × 20 = 540 in natural, tangent and curvature modes alike (a plane
    /// continued flat in each). A point off the sheet, (27, 5, 3), or beside the edge's span,
    /// (27, 30, 0) (nearest the corner (20, 20, 0), where the edge still runs along y), is the
    /// same plane: 540 again. Each new edge lies at x = 27.
    #[test]
    fn a_sheet_extended_up_to_a_point_reaches_the_plane_through_it() {
        let s = sheet();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        for p in [Vec3::new(27.0, 5.0, 0.0), Vec3::new(27.0, 5.0, 3.0), Vec3::new(27.0, 30.0, 0.0)] {
            let plane = up_to_point_plane(&s, &at, p, ExtendMode::Natural, 0.0).unwrap();
            assert!((plane.normal() - Vec3::X).len() < 1e-12, "{p:?}: {:?}", plane.normal());
            for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
                let out = up_to(&s, &at, p, mode, 0.0).unwrap();
                assert!(rel(area(&out), 540.0) < 1e-9, "{p:?} {mode:?}: {}", area(&out));
                assert!((measure(&out).unwrap().bbox.max.x - 27.0).abs() < 1e-9, "{p:?} {mode:?}");
            }
        }
    }

    /// A law strip leaves the edge x = 20 at its angle: at 0° flat, the plane x = 27 again, 540;
    /// at 30° its ruling is (cos 30°, 0, sin 30°), so the plane through (27, 5, 0) square to it
    /// meets the strip (20 wide) 7 · cos 30° from the edge, the foot of the point on the strip:
    /// 400 + 20 · 7 · cos 30° = 521.24…, its far edge at height 7 · cos 30° · sin 30°.
    #[test]
    fn a_law_strip_up_to_a_point_stops_square_to_its_ruling() {
        let s = sheet();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let p = Vec3::new(27.0, 5.0, 0.0);
        let flat = up_to(&s, &at, p, ExtendMode::Law, 0.0).unwrap();
        assert!(rel(area(&flat), 540.0) < 1e-9, "{}", area(&flat));
        let tilted = up_to(&s, &at, p, ExtendMode::Law, FRAC_PI_6).unwrap();
        let reach = 7.0 * FRAC_PI_6.det_cos();
        assert!(rel(area(&tilted), 400.0 + 20.0 * reach) < 1e-9, "{}", area(&tilted));
        assert!((measure(&tilted).unwrap().bbox.max.z - reach * FRAC_PI_6.det_sin()).abs() < 1e-9);
    }

    /// A point behind the edge (x = 15) or on its line (x = 20) is refused: a plane there would
    /// trim the sheet back (up to the plane x = 15 leaves 15 × 20), and a point target only
    /// extends. A pick at no edge is refused as Extend refuses it.
    #[test]
    fn a_point_behind_the_edge_is_refused() {
        let s = sheet();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        for p in [Vec3::new(15.0, 5.0, 0.0), Vec3::new(20.0, 5.0, 0.0)] {
            let e = up_to_point_plane(&s, &at, p, ExtendMode::Natural, 0.0).unwrap_err().to_string();
            assert!(e.contains("behind the picked edge"), "{p:?}: {e}");
        }
        let e = up_to_point_plane(&s, &[Vec3::new(10.0, 10.0, 0.0)], Vec3::new(27.0, 5.0, 0.0), ExtendMode::Natural, 0.0).unwrap_err();
        assert!(e.to_string().contains("no edge at"), "{e}");
        let e = up_to_point_plane(&s, &at, Vec3::new(f64::NAN, 0.0, 0.0), ExtendMode::Natural, 0.0).unwrap_err();
        assert!(e.to_string().contains("not finite"), "{e}");
    }

    /// A cylinder strip (radius 10 about Z, angles 0…π/2, heights 0…20), its straight edge at
    /// angle π/2 extended round up to the point at angle 2π/3, (−5, 5√3, 10): the edge leaves
    /// along −x, the plane is x = −5, which the cylinder continued meets at 2π/3 first, so the
    /// strip runs 0…2π/3: 10 · 2π/3 · 20. Up to (0, 10, 26) from its top arc: the arc leaves
    /// along +z, the plane z = 26, 10 · π/2 · 26.
    #[test]
    fn a_cylinder_strip_extended_up_to_a_point_on_it() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 }];
        let c = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let side = [Vec3::new(0.0, 10.0, 10.0)];
        let p = Vec3::new(-5.0, 5.0 * 3f64.sqrt(), 10.0);
        let plane = up_to_point_plane(&c, &side, p, ExtendMode::Natural, 0.0).unwrap();
        assert!((plane.normal() + Vec3::X).len() < 1e-9, "{:?}", plane.normal());
        let round = up_to(&c, &side, p, ExtendMode::Natural, 0.0).unwrap();
        let want = 10.0 * (2.0 * PI / 3.0) * 20.0;
        assert!(rel(area(&round), want) < 1e-3, "{} vs {want}", area(&round)); // (measured on meshes)
        assert!((measure(&round).unwrap().bbox.min.x + 5.0).abs() < 1e-6);
        let top = [Vec3::new(10.0 * std::f64::consts::FRAC_PI_4.det_cos(), 10.0 * std::f64::consts::FRAC_PI_4.det_sin(), 20.0)];
        let up = up_to(&c, &top, Vec3::new(0.0, 10.0, 26.0), ExtendMode::Natural, 0.0).unwrap();
        let want = 10.0 * FRAC_PI_2 * 26.0;
        assert!(rel(area(&up), want) < 1e-3, "{} vs {want}", area(&up)); // (measured on meshes)
        assert!((measure(&up).unwrap().bbox.max.z - 26.0).abs() < 1e-6);
    }

    /// A vertex is picked within 5 % of the body's size (the 20 × 20 sheet's size is its
    /// diagonal, 28.3, so 1.41): (20.5, 20.5, 0) picks the corner (20, 20, 0); (25, 25, 0), 7.1
    /// from it, picks none, though the corner is still the vertex nearest it, as a saved target
    /// finds it again.
    #[test]
    fn a_vertex_is_found_near_its_pick() {
        let s = sheet();
        assert_eq!(vertex_near(&s, Vec3::new(20.5, 20.5, 0.0)).unwrap(), Vec3::new(20.0, 20.0, 0.0));
        let e = vertex_near(&s, Vec3::new(25.0, 25.0, 0.0)).unwrap_err();
        assert!(e.to_string().contains("no vertex at"), "{e}");
        assert_eq!(nearest_vertex(&s, Vec3::new(25.0, 25.0, 0.0)).unwrap(), Vec3::new(20.0, 20.0, 0.0));
    }
}
