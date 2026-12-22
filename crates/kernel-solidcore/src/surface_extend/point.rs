//! Extend up to a point (#34040): the point is taken as the plane through it square to the
//! direction the extension leaves the picked edge in, and the extension goes up to that plane by
//! the one up-to-target path ([`super::extend_surface_noted`] with [`super::ExtendLimit::UpTo`]):
//! the same search, refusals and cut back as up to any plane. Only the plane is worked out here,
//! and what is to be said where the new edge does not pass through the point.
//!
//! The direction is read at the point of the picked edges nearest the target point, on the edge
//! that point lies on: the surface's tangent direction square to the edge, away from the face
//! (a face lies left of its loop about its surface's own normal, so away is the loop's tangent
//! crossed with that normal, as [`crate::surface_ruled`] and [`crate::offset_curve`] read it). A
//! law strip leaves the edge at its angle to that, turned toward the face's normal: its ruling
//! there ([`solidcore_ops::ruled_strip::ruling_angle`], measured from the face's normal).
//!
//! On a flat extension the new edge passes through the point, or its foot where it lies off the
//! extension (the plane holds the edge's direction and the normal). A curved one stops where it
//! first meets the plane: through a point on it that it reaches before turning back on itself.
//! Past that (a point more than a quarter turn round a cylinder from the edge) it would stop short,
//! and is refused; a point off a curved extension is said ([`ExtendNote::PassesPointBy`]).

use std::f64::consts::TAU;

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::{ExactSurface, Form};
use solidcore_ops::ruled_strip::ruling_angle;
use solidcore_record::{Plane, Vec3, brep};

use super::{ExtendLimit, ExtendMode, ExtendNote, ExtendOptions, extend_surface_noted, in_outer_loop, picked_edges, record_edge};
use crate::body::{Body, ops_failure};
use crate::{KernelError, Result, SplitTool};

/// The places read between the edge and the point, on the surface, for one past the plane.
const PATH_SAMPLES: u32 = 64;

/// How the extension leaves the picked edge nearest the point.
struct Leaving {
    /// The edge's point nearest the target.
    at: Vec3,
    /// The unit direction the extension leaves the edge in there.
    direction: Vec3,
    /// The surface of the edge's face.
    surface: ExactSurface,
}

/// `body`'s boundary edges picked by `at` extended up to `point` (`mode`, `neighbours`, and for a
/// law strip its `angle` in radians, as [`ExtendOptions`] give them): up to the plane through
/// `point` square to the direction the extension leaves the edge nearest `point` in (see the
/// module notes), with what the caller may want to say about the extension.
///
/// # Errors
/// [`KernelError::Invalid`] for a point not finite or out of range, a point behind the edge or on
/// it (not past it by more than the body's tolerance in that direction: a plane there would trim
/// the face back, and a point target only ever extends), a point on the surface that a natural
/// extension meets the plane before reaching, and an edge with no direction or a face with no
/// normal at that point; and [`super::extend_surface`]'s, up to that plane.
pub fn extend_up_to_point(body: &Body, at: &[Vec3], point: Vec3, mode: ExtendMode, neighbours: bool, angle: f64) -> Result<(Body, Vec<ExtendNote>)> {
    body.require_brep("extend")?;
    let (plane, leaving) = up_to_point_plane(body, at, point, mode, angle)?;
    let tool = SplitTool::Plane(plane);
    let (out, mut notes) = extend_surface_noted(body, at, &ExtendOptions { mode, limit: ExtendLimit::UpTo(&tool), neighbours, angle })?;
    if matches!(leaving.surface.form(), Form::Plane { .. }) {
        return Ok((out, notes));
    }
    let on = body.tolerance().max(body.size() * 1e-6);
    // The result holds the sheet, so the point is no farther from it than from the edge.
    let reach = leaving.at.dist(point) * (1.0 + 1e-9) + on;
    let Some((distance, _)) = out.face_and_dist_at(point, reach) else {
        log::debug!("Surface Extend: the point's distance from the extension could not be read");
        return Ok((out, notes));
    };
    if distance > on {
        if mode == ExtendMode::Natural && meets_the_plane_first(&leaving, point, on) {
            return Err(KernelError::Invalid(
                "the extension would stop short of the point: the surface turns back on itself before it gets there (pick a nearer point first, or give a distance)".into(),
            ));
        }
        notes.push(ExtendNote::PassesPointBy { distance });
    }
    Ok((out, notes))
}

/// The plane an extension of `body`'s edges picked by `at` goes up to so that it reaches `point`,
/// and how it leaves the edge nearest `point`. Of edges equally near (two that meet at the corner
/// nearest `point`), the one `point` lies farthest past.
fn up_to_point_plane(body: &Body, at: &[Vec3], point: Vec3, mode: ExtendMode, angle: f64) -> Result<(Plane, Leaving)> {
    if !point.is_finite() {
        return Err(KernelError::Invalid("the point to extend up to is not finite".into()));
    }
    if at.is_empty() || at.len() > super::MAX_PICKS || at.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("pick the edges to extend".into()));
    }
    let r = crate::native::brep_record(body)?;
    let tol = (body.size() * 1e-9).max(1e-12);
    // Each picked edge's point nearest the target: how far, and its parameter.
    let mut near: Vec<(f64, usize, usize, f64)> = Vec::new();
    for (e, f) in picked_edges(&r, body.size(), at)? {
        let edge = record_edge(&r, e)?;
        let found = solidcore_ops::curve::closest_point_over(edge.parameters(), edge.interval, [point.x, point.y, point.z], tol)
            .map_err(|err| ops_failure("the picked edge's point nearest the point to extend up to", err))?;
        near.extend(found.map(|c| (c.distance, e, f, c.parameter)));
    }
    let least = near.iter().map(|n| n.0).fold(f64::INFINITY, f64::min);
    let mut best: Option<(f64, Leaving)> = None;
    for &(_, e, f, t) in near.iter().filter(|n| n.0 <= least + tol) {
        let leaving = leaving(&r, body, (e, f), t, mode, angle)?;
        let past = (point - leaving.at).dot(leaving.direction);
        if best.as_ref().is_none_or(|(b, _)| past > *b) {
            best = Some((past, leaving));
        }
    }
    let (past, leaving) = best.ok_or_else(|| KernelError::Invalid("no point of the picked edges is nearest the point to extend up to".into()))?;
    if past <= body.tolerance() {
        return Err(KernelError::Invalid(
            "the point to extend up to lies behind the picked edge or on it: it must lie past the edge, the way the extension runs".into(),
        ));
    }
    let plane = Plane::from_normal(point, leaving.direction)
        .ok_or_else(|| KernelError::Invalid("the extension has no direction at the picked edge".into()))?;
    Ok((plane, leaving))
}

/// How the extension leaves edge `e` of face `f` at the edge's parameter `t`.
fn leaving(r: &brep::Brep, body: &Body, (e, f): (usize, usize), t: f64, mode: ExtendMode, angle: f64) -> Result<Leaving> {
    let edge = record_edge(r, e)?;
    let curve = ExactCurve::read(edge.parameters()).map_err(|err| KernelError::Failed(format!("extend: edge {e}'s curve: {err}")))?;
    let [t0, t1] = edge.interval;
    let fraction = if t1 == t0 { 0.0 } else { ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) };
    let (at, along) = curve.at(edge.interval, fraction).ok_or_else(|| KernelError::Invalid("the picked edge can't be evaluated there".into()))?;
    // The edge's tangent the way the face's outer loop runs it.
    let (loop_edges, i) = in_outer_loop(r, f, e)?;
    let forward = loop_edges.get(i).is_some_and(|u| u.forward);
    let tangent = if forward { along } else { along * -1.0 };
    let face = r.faces.get(f).ok_or_else(|| KernelError::Failed(format!("extend: no face {f}")))?;
    let surface = ExactSurface::new(face.parameters()).map_err(|err| KernelError::Failed(format!("extend: face {f}'s surface: {err}")))?;
    let normal =
        surface
            .project(at, None, f64::INFINITY)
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
    Ok(Leaving { at, direction, surface })
}

/// Whether the surface the extension follows, a surface round an axis, meets the plane through
/// `point` before it reaches `point` on it (within `on`): along the straight way between the two
/// in its parameters, the shorter way round, it comes to `point` from past the plane (read from
/// the surface's derivatives there), or is past it somewhere between. False for any other
/// surface, and for a point off it.
fn meets_the_plane_first(leaving: &Leaving, point: Vec3, on: f64) -> bool {
    let surface = &leaving.surface;
    // Every one of them turns in u; a torus in v too.
    let v_turns = match surface.form() {
        Form::Cylinder { .. } | Form::Cone { .. } | Form::Sphere { .. } => false,
        Form::Torus { .. } => true,
        _ => return false,
    };
    let (Some([u0, v0]), Some([u1, v1])) = (surface.project(leaving.at, None, f64::INFINITY), surface.project(point, None, f64::INFINITY)) else {
        return false;
    };
    if surface.point([u1, v1]).is_none_or(|q| q.dist(point) > on) {
        return false;
    }
    let shorter_way = |d: f64| d - TAU * (d / TAU).round();
    let (du, dv) = (shorter_way(u1 - u0), if v_turns { shorter_way(v1 - v0) } else { v1 - v0 });
    let ends_from_past = surface.derivs(u1, v1).is_some_and(|(_, su, sv)| {
        let onward = su * du + sv * dv;
        onward.dot(leaving.direction) < -1e-9 * onward.len()
    });
    ends_from_past
        || (1..PATH_SAMPLES).any(|k| {
            let s = f64::from(k) / f64::from(PATH_SAMPLES);
            surface.point([u0 + s * du, v0 + s * dv]).is_some_and(|q| (q - point).dot(leaving.direction) > on)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{measure, patch_region};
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
        extend_up_to_point(body, at, point, mode, true, angle).map(|(out, _)| out)
    }
    /// The plane it goes up to.
    fn plane_of(body: &Body, at: &[Vec3], point: Vec3, mode: ExtendMode, angle: f64) -> Result<Plane> {
        up_to_point_plane(body, at, point, mode, angle).map(|(plane, _)| plane)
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
            let plane = plane_of(&s, &at, p, ExtendMode::Natural, 0.0).unwrap();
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
            let e = plane_of(&s, &at, p, ExtendMode::Natural, 0.0).unwrap_err().to_string();
            assert!(e.contains("behind the picked edge"), "{p:?}: {e}");
        }
        let e = plane_of(&s, &[Vec3::new(10.0, 10.0, 0.0)], Vec3::new(27.0, 5.0, 0.0), ExtendMode::Natural, 0.0).unwrap_err();
        assert!(e.to_string().contains("no edge at"), "{e}");
        let e = plane_of(&s, &at, Vec3::new(f64::NAN, 0.0, 0.0), ExtendMode::Natural, 0.0).unwrap_err();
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
        let plane = plane_of(&c, &side, p, ExtendMode::Natural, 0.0).unwrap();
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

    /// The cylinder strip of `a_cylinder_strip_extended_up_to_a_point_on_it` extended from its
    /// edge at 90° up to a point on the cylinder at 170°, x = −10 cos 10°: 80° past
    /// the edge, the plane met first there, so the strip runs 0…170°, through the point. At 200° the plane
    /// x = −10 cos 20° is met first at 160°, 2 · 10 sin 20° = 6.84 short of the point: refused, not
    /// built short. Just past a quarter turn from the edge, at 180.5°, the same (met at 179.5°). A point off the
    /// cylinder, (−5, 5√3 + 3, 10), still stops the strip at x = −5, 120°, and says how far it is
    /// from it: it lies at angle atan2(5√3 + 3, −5) = 113.2°, over the strip, so straight out along
    /// the radius, hypot(5, 5√3 + 3) − 10 = 2.687.
    #[test]
    fn a_point_the_cylinder_turns_back_before_is_refused_and_one_off_it_is_said() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 }];
        let c = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let side = [Vec3::new(0.0, 10.0, 10.0)];
        let on = |deg: f64| Vec3::new(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), 10.0);
        let (far, notes) = extend_up_to_point(&c, &side, on(170.0), ExtendMode::Natural, true, 0.0).unwrap();
        let want = 10.0 * 170f64.to_radians() * 20.0;
        assert!(rel(area(&far), want) < 1e-3, "{} vs {want}", area(&far)); // (measured on meshes)
        assert!(notes.is_empty(), "the edge passes through the point: {notes:?}");
        for deg in [180.5, 200.0, 250.0] {
            let e = up_to(&c, &side, on(deg), ExtendMode::Natural, 0.0).unwrap_err().to_string();
            assert!(e.contains("stop short of the point"), "{deg}: {e}");
        }
        let y = 5.0 * 3f64.sqrt() + 3.0;
        let (out, notes) = extend_up_to_point(&c, &side, Vec3::new(-5.0, y, 10.0), ExtendMode::Natural, true, 0.0).unwrap();
        assert!((measure(&out).unwrap().bbox.min.x + 5.0).abs() < 1e-6);
        let off = (25.0 + y * y).sqrt() - 10.0;
        assert!(matches!(notes.as_slice(), [ExtendNote::PassesPointBy { distance }] if (distance - off).abs() < 1e-6), "{notes:?} vs {off}");
    }

    /// Two edges meeting at the corner nearest the point, (20, 20, 0): (27, 23, 0) lies 7 past the
    /// edge x = 20 and 3 past y = 20, so the plane is x = 27 whichever edge was picked first.
    #[test]
    fn a_point_nearest_a_corner_is_past_the_edge_it_lies_farthest_past() {
        let s = sheet();
        let (x, y) = (Vec3::new(20.0, 10.0, 0.0), Vec3::new(10.0, 20.0, 0.0));
        for at in [[x, y], [y, x]] {
            let plane = plane_of(&s, &at, Vec3::new(27.0, 23.0, 0.0), ExtendMode::Natural, 0.0).unwrap();
            assert!((plane.normal() - Vec3::X).len() < 1e-12, "{at:?}: {:?}", plane.normal());
        }
    }
}
