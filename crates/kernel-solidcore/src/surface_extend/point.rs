//! Extend up to a point (#34040): the point is taken as the plane through it square to the
//! direction the extension leaves the picked edge in, and the extension goes up to that plane by
//! the one up-to-target path ([`super::extend_meeting`] with [`super::ExtendLimit::UpTo`]): the
//! same search, refusals and cut back as up to any plane, but the sheet as it was stays whole where
//! that plane crosses it too ([`super::Crossed::Kept`]: more than half a turn of a cylinder does).
//! Only the plane is worked out here, and what is to be said where the new edge does not pass
//! through the point.
//!
//! The direction is read at the point of the picked edges nearest the target point, on the edge
//! that point lies on: across the surface square to the edge, away from the face, or an Angle strip's
//! ruling there ([`ExactSurface::leaving_direction`]).
//!
//! On a flat extension the new edge passes through the point, or its foot where it lies off the
//! extension (the plane holds the edge's direction and the normal). A curved one (an
//! Angle strip off a flat face's arc is one too) stops where it first meets the plane: through a
//! point on it that it reaches before turning back on itself. Past that (a point more than a quarter turn round a cylinder from the edge) it would stop short,
//! and is refused; a point off a curved extension is said ([`ExtendNote::PassesPointBy`]). Both
//! are read on the faces the extension grew or added, not on the rest of the body.

use std::collections::BTreeSet;

use solidcraft_geom::prelude::*;

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::{ExactSurface, Form, Ruling};
use solidcore_ops::ruled_strip::ruling_angle;
use solidcore_record::{Plane, Vec3, brep};

use super::{
    Crossed, ExtendLimit, ExtendMode, ExtendNote, ExtendOptions, extend_meeting, failed, grown, in_outer_loop, off_seams, picked_edges, record_edge,
};
use crate::body::{Body, ops_failure};
use crate::history::FaceOrigin;
use crate::{KernelError, Result, SplitTool};

/// How the extension leaves the picked edge nearest the point.
struct Leaving {
    /// The edge, of the body.
    edge: usize,
    /// Its point nearest the target.
    at: Vec3,
    /// The unit direction the extension leaves the edge in there.
    direction: Vec3,
    /// The surface of the edge's face by its own form (a cylinder, though the face's parameters
    /// may be on a spline of it), or that spline where it has no other to evaluate.
    surface: ExactSurface,
}

/// The edge an extension up to a point is measured from.
struct Nearest {
    leaving: Leaving,
    /// How far the target point is from it.
    distance: f64,
    /// The faces of the body that grow, or that a strip is built off.
    faces: BTreeSet<usize>,
}

/// `body`'s boundary edges picked by `at` extended up to `point` (`mode`, `neighbours`, and for an
/// Angle strip its `angle` in radians, as [`ExtendOptions`] give them): up to the plane through
/// `point` square to the direction the extension leaves the edge nearest `point` in (see the
/// module notes), with what the caller may want to say about the extension.
///
/// # Errors
/// [`KernelError::Invalid`] for a point not finite or out of range, a point behind the edge or on
/// it (not past it by more than the body's tolerance in that direction: a plane there would trim
/// the face back, and a point target only ever extends), a plane that crosses a picked edge itself, or the
/// surface where the extension can't end at it without cutting that, a point on the surface that a natural
/// extension meets the plane before reaching, and an edge with no direction or a face with no
/// normal at that point; [`KernelError::Failed`] where the point's distance from a curved
/// extension could not be measured; and [`super::extend_surface`]'s, up to that plane.
pub fn extend_up_to_point(body: &Body, at: &[Vec3], point: Vec3, mode: ExtendMode, neighbours: bool, angle: f64) -> Result<(Body, Vec<ExtendNote>)> {
    body.require_brep("extend")?;
    let (plane, nearest) = up_to_point_plane(body, at, point, mode, angle)?;
    let tool = SplitTool::Plane(plane);
    let mut notes = Vec::new();
    let (out, _) =
        extend_meeting(body, at, &ExtendOptions { mode, limit: ExtendLimit::UpTo(&tool), neighbours, angle }, None, Crossed::Kept, &mut notes)?;
    if !matches!(nearest.leaving.surface.form(), Form::Plane { .. }) || (mode == ExtendMode::Law && !flat_strip(&out, nearest.leaving.edge)) {
        // A tangent extension runs off flat and an Angle strip along its rulings, but for a
        // tangent one that had to grow along the surface.
        let follows = matches!(mode, ExtendMode::Natural | ExtendMode::Curvature) || notes.contains(&ExtendNote::TangentFollowsSurface);
        notes.extend(passes_point_by(body, &out, &nearest, point, follows)?);
    }
    Ok((out, notes))
}

/// Whether the Angle strip of `out` built off the body's edge `edge` is flat: a flat face's strip is
/// off a straight edge, or in the face's own plane. Off an arc at any other angle it is a cone.
fn flat_strip(out: &Body, edge: usize) -> bool {
    let Some(h) = out.history() else { return true };
    let off = |o: &FaceOrigin| matches!(o, FaceOrigin::Edge { edge: e, .. } if *e == edge);
    let mut strips = h.faces.iter().enumerate().filter(|(_, f)| f.origins.iter().any(off)).map(|(i, _)| i).peekable();
    strips.peek().is_some() && strips.all(|i| out.planar_face(i).is_some())
}

/// What is to be said of `out`, `body` extended off a curved face, or by a curved strip, from the
/// edge `nearest`, where the extension passes `point` by more than the bodies' tolerance; `None`
/// where it reaches it. Only one that `follows` the surface can turn back with it before the point:
/// a straight one can lie within the tolerance of where the surface would (just past the edge) and
/// still go on.
///
/// # Errors
/// [`KernelError::Invalid`] where it stops short of a point on its surface, and
/// [`KernelError::Failed`] where the point's distance from it could not be measured.
fn passes_point_by(body: &Body, out: &Body, nearest: &Nearest, point: Vec3, follows: bool) -> Result<Option<ExtendNote>> {
    let on = body.tolerance().max(out.tolerance());
    let extended = extended_faces(out, &nearest.faces)?;
    let from_extended = |p: Vec3, reach: f64| -> Result<Option<f64>> {
        let near = out.faces_within(p, reach)?.into_iter().filter(|(f, _)| extended.contains(f));
        Ok(near.map(|(_, d)| d).min_by(f64::total_cmp))
    };
    // The extended faces hold the edge's point, so `point` is no farther from them than from
    // there: none within that reach is a distance that could not be measured, and whether the
    // extension stops short of the point is then not known.
    let Some(distance) = from_extended(point, nearest.distance * (1.0 + 1e-9) + on)? else {
        return Err(KernelError::Failed("extend: whether the extension reaches the point could not be measured".into()));
    };
    // A point the face held before it grew says nothing of how far the extension got.
    let held = || Ok::<_, KernelError>(body.faces_within(point, on)?.iter().any(|(f, _)| nearest.faces.contains(f)));
    if distance <= on && !held()? {
        return Ok(None);
    }
    // Where the extension follows the surface (it holds the surface's points up to the plane),
    // which turns back before the point.
    let leaving = &nearest.leaving;
    if follows
        && let Some(before) = leaving.surface.meets_plane_before(leaving.at, point, leaving.direction, on)
        && from_extended(before, on)?.is_some()
    {
        return Err(KernelError::Invalid(
            "the extension would stop short of the point: the surface turns back on itself before it gets there (pick a nearer point first, or give a distance)".into(),
        ));
    }
    Ok((distance > on).then_some(ExtendNote::PassesPointBy { distance }))
}

/// The faces of `out` an extension made or grew: the strips built off picked edges, or, where it
/// has none, the faces that come from those of `grew`, the body's own faces that grow. By `out`'s
/// history; a body of one face needs none.
fn extended_faces(out: &Body, grew: &BTreeSet<usize>) -> Result<BTreeSet<usize>> {
    if out.face_count() == 1 {
        return Ok(BTreeSet::from([0]));
    }
    let h = out.history().ok_or_else(|| failed("up to a point", "the result has no history"))?;
    let which = |of: &dyn Fn(&FaceOrigin) -> bool| -> BTreeSet<usize> {
        h.faces.iter().enumerate().filter(|(_, f)| f.origins.iter().any(of)).map(|(i, _)| i).collect()
    };
    let strips = which(&|o| matches!(o, FaceOrigin::Edge { .. }));
    if !strips.is_empty() {
        return Ok(strips);
    }
    Ok(which(&|o| matches!(o, FaceOrigin::Face { operand: 0, face } if grew.contains(face))))
}

/// The plane an extension of `body`'s edges picked by `at` goes up to so that it reaches `point`,
/// and how it leaves the edge nearest `point`. Of edges equally near (two that meet at the corner
/// nearest `point`), the one `point` lies farthest past.
fn up_to_point_plane(body: &Body, at: &[Vec3], point: Vec3, mode: ExtendMode, angle: f64) -> Result<(Plane, Nearest)> {
    if !point.is_finite() {
        return Err(KernelError::Invalid("the point to extend up to is not finite".into()));
    }
    if at.is_empty() || at.len() > super::MAX_PICKS || at.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("pick the edges to extend".into()));
    }
    let r = crate::native::brep_record(body)?;
    // A pick where a seam meets the rim is the rim's, as the extension itself reads it.
    let at = &off_seams(&r, body.size(), at)?;
    let tol = (body.size() * 1e-9).max(1e-12);
    // Each picked edge's point nearest the target: how far, and its parameter.
    let mut near: Vec<(f64, usize, usize, f64)> = Vec::new();
    let picked = picked_edges(&r, body.size(), at)?;
    for &(e, f) in &picked {
        let edge = record_edge(&r, e)?;
        let found = solidcore_ops::curve::closest_point_over(edge.parameters(), edge.interval, [point.x, point.y, point.z], tol)
            .map_err(|err| ops_failure("the picked edge's point nearest the point to extend up to", err))?;
        near.extend(found.map(|c| (c.distance, e, f, c.parameter)));
    }
    let least = near.iter().map(|n| n.0).fold(f64::INFINITY, f64::min);
    let mut best: Option<(f64, f64, Leaving)> = None;
    for &(distance, e, f, t) in near.iter().filter(|n| n.0 <= least + tol) {
        let leaving = leaving(&r, body, (e, f), t, mode, angle)?;
        let past = solidcore_ops::cylinder_wall::height_along(xyz(point), xyz(leaving.at), xyz(leaving.direction));
        if best.as_ref().is_none_or(|(b, ..)| past > *b) {
            best = Some((past, distance, leaving));
        }
    }
    let (past, distance, leaving) =
        best.ok_or_else(|| KernelError::Invalid("no point of the picked edges is nearest the point to extend up to".into()))?;
    if past <= body.tolerance() {
        return Err(KernelError::Invalid(
            "the point to extend up to lies behind the picked edge or on it: it must lie past the edge, the way the extension runs".into(),
        ));
    }
    let plane = Plane::from_normal(point, leaving.direction)
        .ok_or_else(|| KernelError::Invalid("the extension has no direction at the picked edge".into()))?;
    not_across(&r, &picked, &plane, leaving.direction, body.tolerance())?;
    // Those picked and, but for an Angle strip, the ones that grow with them. Where those can't,
    // the extension is a strip as well, or was refused.
    let mut faces: BTreeSet<usize> = picked.iter().map(|(_, f)| *f).collect();
    if mode != ExtendMode::Law {
        match grown(body, &r, &picked) {
            Ok(grown) => faces.extend(grown.faces.into_keys()),
            Err(KernelError::Invalid(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok((plane, Nearest { leaving, distance, faces }))
}

/// Refuses `plane`, square to `direction`, where it crosses one of the edges `picked` itself: the
/// edge has points farther than `tol` on both its sides. Near the crossing the sheet lies along the
/// edge on both sides of the plane, so no extension of it ends there. An edge is read by its two
/// ends and where it turns back along `direction`, among which its least and greatest reach that way
/// are ([`ExactCurve::turns_along`]); one whose turns are not known is left to the extension.
///
/// # Errors
/// [`KernelError::Invalid`] where it crosses one, and [`KernelError::Failed`] for an edge that can't be read.
fn not_across(r: &brep::Brep, picked: &[(usize, usize)], plane: &Plane, direction: Vec3, tol: f64) -> Result<()> {
    for &(e, _) in picked {
        let edge = record_edge(r, e)?;
        let curve = ExactCurve::read(edge.parameters()).map_err(|err| KernelError::Failed(format!("extend: edge {e}'s curve: {err}")))?;
        let [a, b] = edge.interval;
        let Some(turns) = curve.turns_along([a.min(b), a.max(b)], direction) else { continue };
        let (mut before, mut past) = (false, false);
        for p in [a, b].into_iter().chain(turns).filter_map(|t| curve.point(t)) {
            let height = solidcore_ops::cylinder_wall::height_along(xyz(p), xyz(plane.origin), xyz(direction));
            before |= height < -tol;
            past |= height > tol;
        }
        if before && past {
            return Err(KernelError::Invalid(
                "the plane through the point crosses the picked edge itself: part of that edge already lies past it, so the extension can't end there. Pick a point past the whole edge, or give a distance"
                    .into(),
            ));
        }
    }
    Ok(())
}

fn xyz(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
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
    let ruling = match mode {
        ExtendMode::Law => {
            let from_normal =
                ruling_angle(angle).ok_or_else(|| KernelError::Invalid("the Angle extension's angle must lie between -90° and 90°".into()))?;
            Some(Ruling { from_normal, forward: body.face_forward(f) })
        }
        _ => None,
    };
    let direction = surface.leaving_direction(at, tangent, ruling).ok_or_else(|| {
        KernelError::Invalid("the face has no normal, or the picked edge no direction, where the edge is nearest the point: not supported yet".into())
    })?;
    Ok(Leaving { edge: e, at, direction, surface: ExactSurface::new(&face.surface).unwrap_or(surface) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{measure, patch_region};
    use cad_geom::det::DetMath;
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

    /// An Angle strip leaves the edge x = 20 at its angle: at 0° flat, the plane x = 27 again, 540;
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

    /// Off a flat face's arc an Angle strip is a cone, and a point it passes by is said. The quarter
    /// disc of radius 8 up to the point 10 from its centre at 45°, at 30°: the ruling there reaches
    /// the plane 2 cos 30° up it, at radius 8 + 2 cos² 30° = 9.5 and height 2 cos 30° sin 30° = √3/2,
    /// the foot of the point, √(0.5² + 3/4) = 1 from it. At 0° the strip is flat, and passes through it.
    #[test]
    fn a_cone_off_a_flat_faces_arc_says_how_far_it_passes_the_point_by() {
        let r8 = |deg: f64| Vec2::new(8.0 * deg.to_radians().det_cos(), 8.0 * deg.to_radians().det_sin());
        let segs = vec![
            Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(8.0, 0.0) },
            Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 8.0, start: 0.0, sweep: FRAC_PI_2 },
            Seg2::Line { a: r8(90.0), b: Vec2::new(0.0, 0.0) },
        ];
        let disc = patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap();
        let rim = [Vec3::new(r8(45.0).x, r8(45.0).y, 0.0)];
        let p = Vec3::new(1.25 * rim[0].x, 1.25 * rim[0].y, 0.0);
        let (_, notes) = extend_up_to_point(&disc, &rim, p, ExtendMode::Law, true, FRAC_PI_6).unwrap();
        assert!(matches!(notes.as_slice(), [ExtendNote::PassesPointBy { distance }] if (distance - 1.0).abs() < 1e-6), "{notes:?}");
        let (_, notes) = extend_up_to_point(&disc, &rim, p, ExtendMode::Law, true, 0.0).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        // Off a straight edge the strip is flat too, and ends at the point's foot: nothing to say.
        let (_, notes) =
            extend_up_to_point(&sheet(), &[Vec3::new(20.0, 10.0, 0.0)], Vec3::new(27.0, 5.0, 0.0), ExtendMode::Law, true, FRAC_PI_6).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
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
        // A tangent strip runs off flat along x at y = 10, so it does not turn back: it stops at
        // x = −10 cos 20° and says how far below its edge the point is, 10 + 10 sin 20° = 13.42.
        let (_, notes) = extend_up_to_point(&c, &side, on(200.0), ExtendMode::Tangent, true, 0.0).unwrap();
        let below = 10.0 * (1.0 + 20f64.to_radians().det_sin());
        assert!(matches!(notes.as_slice(), [ExtendNote::PassesPointBy { distance }] if (distance - below).abs() < 1e-6), "{notes:?} vs {below}");
        let y = 5.0 * 3f64.sqrt() + 3.0;
        let (out, notes) = extend_up_to_point(&c, &side, Vec3::new(-5.0, y, 10.0), ExtendMode::Natural, true, 0.0).unwrap();
        assert!((measure(&out).unwrap().bbox.min.x + 5.0).abs() < 1e-6);
        let off = (25.0 + y * y).sqrt() - 10.0;
        assert!(matches!(notes.as_slice(), [ExtendNote::PassesPointBy { distance }] if (distance - off).abs() < 1e-6), "{notes:?} vs {off}");
    }

    /// The strip of the last test, and a square of its own, 2 x 2 about (−5, 12, 10) on the plane
    /// y = 12. The strip up to (−5, 12, 10) stops at x = −5, 120°, and the point, over the strip at
    /// atan2(12, −5) = 112.6°, is hypot(5, 12) − 10 = 3 off it: the square, which holds the point
    /// and does not grow, is not where the extension got to.
    #[test]
    fn a_point_on_a_part_that_does_not_grow_is_still_passed_by() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 }];
        let c = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let line = vec![Seg2::Line { a: Vec2::new(-6.0, 12.0), b: Vec2::new(-4.0, 12.0) }];
        let square = crate::extrude_sheet(&Plane::XY, &[line], 9.0, 11.0).unwrap();
        let pieces = [&c, &square]
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let kept = (0..b.face_count()).map(|f| crate::record::from_face(i, f, crate::history::Change::Kept)).collect();
                (b.record().clone(), kept)
            })
            .collect();
        let both = crate::surfaces::sheet_of(pieces, false, &[&c, &square]).unwrap();
        assert_eq!(both.face_count(), 2);
        let p = Vec3::new(-5.0, 12.0, 10.0);
        for body in [&c, &both] {
            let (out, notes) = extend_up_to_point(body, &[Vec3::new(0.0, 10.0, 10.0)], p, ExtendMode::Natural, true, 0.0).unwrap();
            assert_eq!(out.face_count(), body.face_count());
            assert!(matches!(notes.as_slice(), [ExtendNote::PassesPointBy { distance }] if (distance - 3.0).abs() < 1e-6), "{notes:?}");
        }
    }

    /// Whether the point is reached is asked at the bodies' tolerance, however tall the strip is.
    /// 100 000 high, its edge at 90° is to go to a point at 180.25°, and the strip that stops where
    /// it first meets the plane there, at 179.75°, is 2 · 10 sin 0.25° = 0.087 short of it: less than
    /// a millionth of the height, and refused as on a short strip.
    #[test]
    fn a_tall_strip_that_stops_just_short_of_the_point_is_refused() {
        let strip = |degrees: f64| {
            let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: degrees.to_radians() }];
            crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 100_000.0).unwrap()
        };
        let (quarter, turn) = (strip(90.0), 180.25f64.to_radians());
        let p = Vec3::new(10.0 * turn.det_cos(), 10.0 * turn.det_sin(), 10.0);
        let (_, nearest) = up_to_point_plane(&quarter, &[Vec3::new(0.0, 10.0, 10.0)], p, ExtendMode::Natural, 0.0).unwrap();
        let e = passes_point_by(&quarter, &strip(179.75), &nearest, p, true).unwrap_err().to_string();
        assert!(e.contains("stop short of the point"), "{e}");
    }

    /// A point the strip holds already is not reached by growing it. The strip runs 0…200°, and its
    /// edge at 200° is left along (sin 20°, −cos 20°): the point at 10°, 170° on round the cylinder,
    /// lies 10 sin 170° = 1.74 past the edge that way, and its plane is met first at 210°, so the
    /// extension would stop there, 160° short of the point the long way round.
    #[test]
    fn a_point_the_strip_already_holds_is_refused_where_the_extension_stops_short_of_it() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 200f64.to_radians() }];
        let c = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let on = |deg: f64| Vec3::new(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), 10.0);
        let e = up_to(&c, &[on(200.0)], on(10.0), ExtendMode::Natural, 0.0).unwrap_err().to_string();
        assert!(e.contains("stop short of the point"), "{e}");
    }

    /// The arc of `sweep` degrees from (10, 0) round z, 10 high.
    fn round(sweep: f64) -> Body {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: sweep.to_radians() }];
        crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 10.0).unwrap()
    }
    /// The point of radius 10 at `deg` degrees, at height `z`.
    fn on_round(deg: f64, z: f64) -> Vec3 {
        Vec3::new(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), z)
    }
    /// What an extension is refused with where a part of it never gets as far as the plane.
    const NEVER_THERE: &str = "never ends at the plane through the point all along the edge";
    /// `out` is a refusal in the user's words, with `why` in them.
    fn refused(out: Result<Body>, why: &str, what: &str) {
        match out {
            Err(KernelError::Invalid(m)) => assert!(m.contains(why), "{what}: {m}"),
            Err(e) => panic!("{what}: not a refusal: {e:?}"),
            Ok(out) => panic!("{what}: built, {}", area(&out)),
        }
    }
    /// The open chains of straight walls through `chains`' points, 20 high, one body.
    fn walls(chains: &[&[(f64, f64)]]) -> Body {
        let p = |(x, y): (f64, f64)| Vec2::new(x, y);
        let chains: Vec<Vec<Seg2>> =
            chains.iter().map(|c| c.iter().zip(c.iter().skip(1)).map(|(a, b)| Seg2::Line { a: p(*a), b: p(*b) }).collect()).collect();
        crate::extrude_sheet(&Plane::XY, &chains, 0.0, 20.0).unwrap()
    }
    /// The flat sheet inside `corners`, with `holes` in it.
    fn flat(corners: &[(f64, f64)], holes: Vec<Loop2>) -> Body {
        let outer = Loop2::polygon(&corners.iter().map(|(x, y)| Vec2::new(*x, *y)).collect::<Vec<_>>());
        patch_region(&Plane::XY, &Region2 { outer, holes }).unwrap()
    }
    /// Whether `out` reaches `p`.
    fn holds(out: &Body, p: Vec3) -> bool {
        !out.faces_within(p, 1e-6).unwrap().is_empty()
    }

    /// The plane through the point `d` further than an arc's edge, square to the way the edge is left,
    /// is `10 sin d` past it, and the cylinder is there again `180° + d` before the edge: on an arc of
    /// more than that, the plane crosses the arc as it was drawn. The arc stays whole: `10 · 10 · (sweep +
    /// d)` in radians, one face of four edges, its first edge still at (10, 0). A plane there would
    /// leave 200° of 270° + 10° (#38413). 90° + 80° goes most of the way to where the cylinder turns
    /// back, 270° + 85° to where it nearly closes. Tangent runs `10 sin d` flat instead.
    #[test]
    fn an_arc_the_plane_crosses_again_keeps_its_start() {
        for (sweep, d) in
            [(90.0, 80.0), (170.0, 10.0), (200.0, 10.0), (200.0, 30.0), (270.0, 10.0), (270.0, 85.0), (350.0, 5.0), (350.0, 9.0), (355.0, 3.0)]
        {
            let s = round(sweep);
            let (at, p) = ([on_round(sweep, 5.0)], on_round(sweep + d, 5.0));
            let drawn = 100.0 * f64::to_radians(sweep);
            for (mode, grown) in [
                (ExtendMode::Natural, 100.0 * f64::to_radians(d)),
                (ExtendMode::Curvature, 100.0 * f64::to_radians(d)),
                (ExtendMode::Tangent, 100.0 * f64::to_radians(d).det_sin()),
            ] {
                // Curvature leaves the cylinder the farther it goes, and is told apart from it here.
                if mode == ExtendMode::Curvature && d > 10.0 {
                    continue;
                }
                let what = format!("{sweep} + {d}, {mode:?}");
                let (out, notes) = extend_up_to_point(&s, &at, p, mode, true, 0.0).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(rel(area(&out), drawn + grown) < 1e-5, "{what}: {} vs {}", area(&out), drawn + grown);
                assert_eq!((out.face_count(), out.edge_count()), (1, 4), "{what}");
                for z in [0.0, 5.0, 10.0] {
                    assert!(holds(&out, on_round(0.0, z)), "{what}: its first edge");
                }
                if mode == ExtendMode::Natural {
                    assert!(notes.is_empty(), "{what}: the edge passes through the point: {notes:?}");
                    assert!(holds(&out, p) && !holds(&out, on_round(sweep + d + 0.5, 5.0)), "{what}: it ends at the point");
                }
                // No line was left where the plane crosses the arc, nor one said to be drawn there.
                assert!(out.split_lines().is_none() && !out.regularization_protected, "{what}");
            }
        }
    }

    /// Picked at its other edge, (10, 0), an arc of 270° goes on backwards: up to -10° it is 280° again,
    /// and its end at 270° stays.
    #[test]
    fn an_arc_extended_from_its_start_keeps_its_end() {
        let (s, p) = (round(270.0), on_round(-10.0, 5.0));
        let out = up_to(&s, &[on_round(0.0, 5.0)], p, ExtendMode::Natural, 0.0).unwrap();
        assert!(rel(area(&out), 100.0 * 280f64.to_radians()) < 1e-6, "{}", area(&out));
        assert!(holds(&out, p) && holds(&out, on_round(270.0, 5.0)));
    }

    /// A closed tube, 10 high, goes up from its rim to a point 15 high: 2π · 10 · 15. An arc of 270°
    /// goes up from its top edge the same, nothing round it cut.
    #[test]
    fn a_closed_tube_goes_up_to_a_point_past_its_rim() {
        for sweep in [360.0, 270.0] {
            let out = up_to(&round(sweep), &[on_round(90.0, 10.0)], on_round(135.0, 15.0), ExtendMode::Natural, 0.0).unwrap();
            assert!(rel(area(&out), 150.0 * f64::to_radians(sweep)) < 1e-6, "{sweep}: {}", area(&out));
        }
    }

    /// An arc of 270° and a square of its own beside it, in one body, up to 280°: the square is as it
    /// was, 2 x 2, though the plane x = 10 sin 10° crosses it.
    #[test]
    fn a_part_that_does_not_grow_stays_whole_beside_a_crossed_arc() {
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(2.0, 0.0) }];
        let (s, square) = (round(270.0), crate::extrude_sheet(&Plane::XY, &[line], 4.0, 6.0).unwrap());
        let kept = |i: usize| vec![crate::record::from_face(i, 0, crate::history::Change::Kept)];
        let pieces = vec![(s.record().clone(), kept(0)), (square.record().clone(), kept(1))];
        let both = crate::surfaces::sheet_of(pieces, false, &[&s, &square]).unwrap();
        let out = up_to(&both, &[on_round(270.0, 5.0)], on_round(280.0, 5.0), ExtendMode::Natural, 0.0).unwrap();
        assert_eq!(out.face_count(), 2);
        assert!(rel(area(&out), 100.0 * 280f64.to_radians() + 4.0) < 1e-6, "{}", area(&out));
    }

    /// Two walls of an arc of 270°, 0 to 100° and 100° to 270°, sewn at 100°, up to 280°: the plane
    /// crosses the first wall at 80°, a face that does not grow, and it stays whole.
    #[test]
    fn a_face_beside_the_extended_one_stays_whole() {
        let wall = |start: f64, sweep: f64| {
            let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: start.to_radians(), sweep: sweep.to_radians() };
            crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 10.0).unwrap()
        };
        let both = crate::stitch(&[&wall(0.0, 100.0), &wall(100.0, 170.0)], 1e-6).unwrap();
        assert_eq!(both.face_count(), 2);
        let out = up_to(&both, &[on_round(270.0, 5.0)], on_round(280.0, 5.0), ExtendMode::Natural, 0.0).unwrap();
        assert_eq!(out.face_count(), 2);
        assert!(rel(area(&out), 100.0 * 280f64.to_radians()) < 1e-6, "{}", area(&out));
        assert!(holds(&out, on_round(0.0, 5.0)));
    }

    /// A C of three flat walls, 20 high: lips of 20 and 30 on a back of 10, 1200. The short lip up to
    /// x = 25 grows by 5 x 20: 1300. The plane x = 25 crosses the long lip, which stays 30 long.
    #[test]
    fn the_other_lip_of_a_c_stays_whole() {
        let c = walls(&[&[(20.0, 0.0), (0.0, 0.0), (0.0, 10.0), (30.0, 10.0)]]);
        for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
            let out = up_to(&c, &[Vec3::new(20.0, 0.0, 10.0)], Vec3::new(25.0, 0.0, 5.0), mode, 0.0).unwrap();
            assert!(rel(area(&out), 1300.0) < 1e-9, "{mode:?}: {}", area(&out));
            assert_eq!(out.face_count(), 3, "{mode:?}");
        }
    }

    /// That C with a long lip that ends 0.0001 or 0.0003 past the plane x = 25, about as near as the points of
    /// a face are told apart. The sliver past the plane is the sheet's own and stays: 20 x (25 + 10 + 25.0001) =
    /// 1200.002, and 1200.006.
    #[test]
    fn a_lip_that_ends_level_with_the_point_stays_whole() {
        for past in [1e-4, 3e-4] {
            let c = walls(&[&[(20.0, 0.0), (0.0, 0.0), (0.0, 10.0), (25.0 + past, 10.0)]]);
            for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
                let out = up_to(&c, &[Vec3::new(20.0, 0.0, 10.0)], Vec3::new(25.0, 0.0, 10.0), mode, 0.0);
                let out = out.unwrap_or_else(|e| panic!("{past}, {mode:?}: {e}"));
                assert!(rel(area(&out), 1200.0 + 20.0 * past) < 1e-9, "{past}, {mode:?}: {}", area(&out));
            }
        }
    }

    /// That C with a long lip of 40, and in the same body a sheet facing the short lip, in its plane,
    /// from x = 22 to `end`. The lip goes up to x = 22, where the facing sheet starts: 20 x (22 + 10 + 40) =
    /// 1440 and the facing sheet, whole. What is cut off the lip lay on the facing sheet, wholly
    /// or past its other end. With an upper lip of 15 the plane crosses nothing drawn: 940 and the same.
    #[test]
    fn a_gap_closes_up_to_a_sheet_facing_the_edge() {
        for end in [22.5, 26.0, 40.0] {
            for (lip, want) in [(40.0, 1440.0), (15.0, 940.0)] {
                let both = walls(&[&[(20.0, 0.0), (0.0, 0.0), (0.0, 10.0), (lip, 10.0)], &[(22.0, 0.0), (end, 0.0)]]);
                for mode in [ExtendMode::Natural, ExtendMode::Tangent] {
                    let what = format!("to {end}, lip {lip}, {mode:?}");
                    let out = up_to(&both, &[Vec3::new(20.0, 0.0, 10.0)], Vec3::new(22.0, 0.0, 5.0), mode, 0.0);
                    let out = out.unwrap_or_else(|e| panic!("{what}: {e}"));
                    let want = want + 20.0 * (end - 22.0);
                    assert!(rel(area(&out), want) < 1e-9, "{what}: {} for {want}", area(&out));
                    assert_eq!(out.face_count(), 4, "{what}");
                }
            }
        }
    }

    /// The same C, and a facing sheet narrower than the lip's edge: 10 high, z = 5 to 15, from x = 22 to
    /// `end`. The lip still goes up to x = 22 over its whole height: 1440 (940 with the upper lip of 15)
    /// and the facing sheet, 10 x (`end` - 22).
    #[test]
    fn a_gap_closes_up_to_a_sheet_narrower_than_the_edge() {
        for end in [22.5, 26.0, 40.0, 80.0] {
            for (lip, want) in [(40.0, 1440.0), (15.0, 940.0)] {
                let c = walls(&[&[(20.0, 0.0), (0.0, 0.0), (0.0, 10.0), (lip, 10.0)]]);
                let foot = Seg2::Line { a: Vec2::new(22.0, 0.0), b: Vec2::new(end, 0.0) };
                let facing = crate::extrude_sheet(&Plane::XY, &[vec![foot]], 5.0, 15.0).unwrap();
                let both = crate::stitch(&[&c, &facing], 0.0).unwrap();
                assert_eq!(both.face_count(), 4);
                for mode in [ExtendMode::Natural, ExtendMode::Tangent] {
                    let what = format!("to {end}, lip {lip}, {mode:?}");
                    let out = up_to(&both, &[Vec3::new(20.0, 0.0, 10.0)], Vec3::new(22.0, 0.0, 5.0), mode, 0.0);
                    let out = out.unwrap_or_else(|e| panic!("{what}: {e}"));
                    let want = want + 10.0 * (end - 22.0);
                    assert!(rel(area(&out), want) < 1e-9, "{what}: {} for {want}", area(&out));
                    assert_eq!(out.face_count(), 4, "{what}");
                }
            }
        }
    }

    /// A flat comb: a back of 50 x 5 with three teeth 5 wide, up to y = 10, 10 and 20, 375. The two short
    /// ones up to y = 15 grow by 5 x 5 each: 425, the long one whole. Both cuts are on the one face.
    #[test]
    fn two_teeth_of_a_comb_go_up_past_a_third() {
        let corners = [
            (0.0, 0.0),
            (50.0, 0.0),
            (50.0, 20.0),
            (45.0, 20.0),
            (45.0, 5.0),
            (30.0, 5.0),
            (30.0, 10.0),
            (25.0, 10.0),
            (25.0, 5.0),
            (5.0, 5.0),
            (5.0, 10.0),
            (0.0, 10.0),
        ];
        let out = up_to(
            &flat(&corners, vec![]),
            &[Vec3::new(2.5, 10.0, 0.0), Vec3::new(27.5, 10.0, 0.0)],
            Vec3::new(2.0, 15.0, 0.0),
            ExtendMode::Natural,
            0.0,
        )
        .unwrap();
        assert!(rel(area(&out), 425.0) < 1e-9, "{}", area(&out));
        assert_eq!((out.face_count(), out.edge_count()), (1, 12));
    }

    /// A disc of radius 10 has one edge all round. Up to (15, 0, 0) it goes on every way, and the plane
    /// x = 15 is met on one side only: refused, not a disc of over a metre with a bit cut off.
    #[test]
    fn a_disc_never_ends_at_a_plane() {
        let rim = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI };
        let disc = patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs: vec![rim] }, holes: vec![] }).unwrap();
        for mode in [ExtendMode::Natural, ExtendMode::Tangent] {
            let out = up_to(&disc, &[Vec3::new(10.0, 0.0, 0.0)], Vec3::new(15.0, 0.0, 0.0), mode, 0.0);
            refused(out, NEVER_THERE, &format!("{mode:?}"));
        }
    }

    /// An arc of 350° up to 9.995° further would leave a gap of 0.0009 mm to its own start: refused, as
    /// closing round on itself. Up to 9.9° it leaves 0.017 mm, and is built: 100 x 359.9° in radians. What
    /// counts as closed is told by the turn, not by the sheet's size: on one ten times as high, up to
    /// 9° further leaves 0.17 mm and is built as well.
    #[test]
    fn a_point_that_leaves_no_gap_to_a_full_turn_is_refused() {
        let at = [on_round(350.0, 5.0)];
        refused(up_to(&round(350.0), &at, on_round(359.995, 5.0), ExtendMode::Natural, 0.0), "a full turn", "350 + 9.995");
        let out = up_to(&round(350.0), &at, on_round(359.9, 5.0), ExtendMode::Natural, 0.0).unwrap();
        assert!(rel(area(&out), 100.0 * 359.9f64.to_radians()) < 1e-6, "{}", area(&out));
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 350f64.to_radians() };
        let tall = crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 100.0).unwrap();
        let out = up_to(&tall, &at, on_round(359.0, 5.0), ExtendMode::Natural, 0.0).unwrap();
        assert!(rel(area(&out), 1000.0 * 359f64.to_radians()) < 1e-6, "{}", area(&out));
    }

    /// A flat U: 20 x 5 at the foot, a left leg to y = 10 and a right one to y = 20, both 5 wide, 200. The
    /// left leg up to a point at y = 15 grows by 5 x 5; the plane y = 15 crosses the right leg, which
    /// stays. One face still, of eight edges. The same with a hole of radius 1 in the right leg, which
    /// the plane goes through the middle of: less π.
    #[test]
    fn the_other_leg_of_a_u_stays_whole() {
        let corners = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (15.0, 20.0), (15.0, 5.0), (5.0, 5.0), (5.0, 10.0), (0.0, 10.0)];
        let hole = Seg2::Arc { center: Vec2::new(17.5, 15.0), radius: 1.0, start: 0.0, sweep: -2.0 * PI };
        for (holes, want) in [(vec![], 225.0), (vec![Loop2 { segs: vec![hole] }], 225.0 - PI)] {
            let (n, u) = (holes.len(), flat(&corners, holes));
            for mode in [ExtendMode::Natural, ExtendMode::Tangent] {
                let out = up_to(&u, &[Vec3::new(2.5, 10.0, 0.0)], Vec3::new(2.0, 15.0, 0.0), mode, 0.0).unwrap();
                assert!(rel(area(&out), want) < 1e-9, "{mode:?}: {} for {want}", area(&out));
                assert_eq!(out.face_count(), 1, "{mode:?}");
                assert!(n > 0 || out.edge_count() == 8, "{mode:?}: {} edges", out.edge_count());
            }
        }
    }

    /// The square with a notch, a half disc of radius 5 about (20, 10), cut out of its edge x = 20. From the
    /// notch's bottom, (15, 10), the extension leaves along +x, and the plane x = 17 through the point
    /// crosses the notch's own edge: past it lies the square itself. Ending there would cut the
    /// square, so it is refused, before anything is grown.
    #[test]
    fn a_plane_across_the_picked_edge_is_refused() {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let notch = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 5.0, start: -FRAC_PI_2, sweep: -PI };
        let segs = vec![
            line((0.0, 0.0), (20.0, 0.0)),
            line((20.0, 0.0), (20.0, 5.0)),
            notch,
            line((20.0, 15.0), (20.0, 20.0)),
            line((20.0, 20.0), (0.0, 20.0)),
            line((0.0, 20.0), (0.0, 0.0)),
        ];
        let s = patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap();
        assert!(rel(area(&s), 400.0 - 12.5 * PI) < 1e-9, "{}", area(&s));
        let e = up_to(&s, &[Vec3::new(15.0, 10.0, 0.0)], Vec3::new(17.0, 10.0, 0.0), ExtendMode::Natural, 0.0);
        refused(e, "crosses the picked edge itself", "the notch");
    }

    /// The same notch, up to x = 20, level with its two ends: they lie on the plane and none of the edge past
    /// it. That is not a crossing, and (15, 10) as the nearest point still leaves along +x.
    #[test]
    fn an_edge_that_only_touches_the_plane_is_not_across_it() {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let notch = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 5.0, start: -FRAC_PI_2, sweep: -PI };
        let segs = vec![
            line((0.0, 0.0), (20.0, 0.0)),
            line((20.0, 0.0), (20.0, 5.0)),
            notch,
            line((20.0, 15.0), (20.0, 20.0)),
            line((20.0, 20.0), (0.0, 20.0)),
            line((0.0, 20.0), (0.0, 0.0)),
        ];
        let s = patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap();
        let r = crate::native::brep_record(&s).unwrap();
        let picked = picked_edges(&r, s.size(), &[Vec3::new(15.0, 10.0, 0.0)]).unwrap();
        for (x, across) in [(14.0, false), (15.0, false), (15.1, true), (17.0, true), (19.9, true), (20.0, false), (22.0, false)] {
            let plane = Plane::from_normal(Vec3::new(x, 10.0, 0.0), Vec3::X).unwrap();
            assert_eq!(not_across(&r, &picked, &plane, Vec3::X, s.tolerance()).is_err(), across, "x = {x}");
        }
    }

    /// A curvature extension of a cylinder is the cylinder, and the kernel lets it run on past the
    /// sheet's own start: a length that gets there is too long, and a shorter one is found. The first one
    /// comes from the distance to the point, not from the sheet's size: a tenth of a sheet 100 high is 10,
    /// 573° of a radius of 1. The area is radius x height x angle at any size, from either end, as it is
    /// for a natural extension; past a full turn there is none to find.
    #[test]
    fn a_curvature_extension_stops_short_of_the_sheets_own_start() {
        for (radius, height) in [(10.0, 10.0), (0.1, 0.1), (1000.0, 1000.0), (10.0, 100.0), (1.0, 100.0)] {
            for (sweep, d) in [(20.0, 5.0), (90.0, 20.0), (330.0, 25.0), (340.0, 15.0), (350.0, 2.0), (350.0, 5.0), (350.0, 8.0), (355.0, 3.0)] {
                let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius, start: 0.0, sweep: f64::to_radians(sweep) };
                let s = crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, height).unwrap();
                let on = |deg: f64| Vec3::new(radius * deg.to_radians().det_cos(), radius * deg.to_radians().det_sin(), 0.5 * height);
                let want = radius * height * f64::to_radians(sweep + d);
                let ends = [(sweep, sweep + d), (0.0, -d)];
                for ((at, to), mode) in ends.into_iter().flat_map(|e| [(e, ExtendMode::Natural), (e, ExtendMode::Curvature)]) {
                    let what = format!("radius {radius}, height {height}, {sweep}: {at} to {to}, {mode:?}");
                    let out = up_to(&s, &[on(at)], on(to), mode, 0.0).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert!(rel(area(&out), want) < 1e-6, "{what}: {} vs {want}", area(&out));
                    assert_eq!((out.face_count(), out.edge_count()), (1, 4), "{what}");
                }
            }
        }
        for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
            let out = up_to(&round(350.0), &[on_round(350.0, 5.0)], on_round(365.0, 5.0), mode, 0.0);
            refused(out, "a full turn", &format!("350 + 15, {mode:?}"));
        }
    }

    /// 350° up to its own start edge, 10° further, or 0.0005° and 0.001° past it (0.00009 and 0.00017): a
    /// far edge that lies on the start is on the sheet, though its corners are where the sheet's own are.
    #[test]
    fn an_extension_up_to_the_sheets_own_start_is_refused() {
        for to in [360.0, 360.0005, 360.001] {
            for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
                let out = up_to(&round(350.0), &[on_round(350.0, 5.0)], on_round(to, 5.0), mode, 0.0);
                refused(out, "a full turn", &format!("350 to {to}, {mode:?}"));
            }
        }
    }

    /// A quarter round a radius of 1, 10000 high, up to 5° further: 10000 x 95° in radians. The first length
    /// is a ten-thousandth of the sheet's size, 57° here; a thousandth is more than the kernel builds.
    #[test]
    fn a_very_tall_narrow_sheet_is_extended() {
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 1.0, start: 0.0, sweep: 90f64.to_radians() };
        let s = crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 10_000.0).unwrap();
        let on = |deg: f64| Vec3::new(deg.to_radians().det_cos(), deg.to_radians().det_sin(), 5000.0);
        for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
            let out = up_to(&s, &[on(90.0)], on(95.0), mode, 0.0).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            assert!(rel(area(&out), 10_000.0 * 95f64.to_radians()) < 1e-6, "{mode:?}: {}", area(&out));
        }
    }

    /// A quarter of a cone about z, radius 20 at the foot and 8 at the top, 20 along its side (12 in,
    /// 16 up), 439.82. Its edge at 90° is left along −x, and at radius `r` the cone continued meets the plane x =
    /// −c at asin(c / r) past the edge, so the strip added is (20 / 12) ∫ r asin(c / r) dr from 8 to 20, of which
    /// r² / 2 asin(c / r) + c / 2 √(r² − c²) is the integral. Up to the point 20° further at radius
    /// 19.25, c = 6.584: 578.77 in all.
    ///
    /// 45° further, c = 13.61: the narrow end never gets that far from the edge's own plane, so the
    /// plane cuts only the wide end of whatever is built. That is so from asin(8 / 19.25) = 24.6° on.
    /// No new edge from foot to top lies on it: refused, and
    /// not the whole cone but for the bit beyond the plane (1543.57). Nor where only 30° are left open
    /// and the point is 26° further (c = 8.44).
    #[test]
    fn a_cone_ends_at_the_plane_or_is_refused() {
        let line = vec![Seg2::Line { a: Vec2::new(20.0, 0.0), b: Vec2::new(8.0, 16.0) }];
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let cone = crate::revolve_sheet(&xz, &[line], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, FRAC_PI_2).unwrap();
        let b = measure(&cone).unwrap().bbox;
        // Which way round it was turned: to y = 20, or to y = −20.
        let side = if b.max.y > 1.0 { 1.0 } else { -1.0 };
        let on = |deg: f64| Vec3::new(19.25 * deg.to_radians().det_cos(), side * 19.25 * deg.to_radians().det_sin(), 1.0);
        let c = 19.25 * 20f64.to_radians().det_sin();
        let part = |r: f64| 0.5 * r * r * (c / r).det_asin() + 0.5 * c * (r * r - c * c).sqrt();
        let want = 140.0 * PI + (part(20.0) - part(8.0)) * 20.0 / 12.0;
        assert!((want - 578.77).abs() < 0.01, "{want}");
        let out = up_to(&cone, &[on(90.0)], on(110.0), ExtendMode::Natural, 0.0).unwrap();
        assert!(rel(area(&out), want) < 1e-5, "{} vs {want}", area(&out));
        for deg in [125.0, 135.0, 150.0] {
            refused(up_to(&cone, &[on(90.0)], on(deg), ExtendMode::Natural, 0.0), NEVER_THERE, &format!("{deg}"));
        }
        let line = vec![Seg2::Line { a: Vec2::new(20.0, 0.0), b: Vec2::new(8.0, 16.0) }];
        let open = crate::revolve_sheet(&xz, &[line], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, 330f64.to_radians()).unwrap();
        refused(up_to(&open, &[on(330.0)], on(356.0), ExtendMode::Natural, 0.0), NEVER_THERE, "330 + 26");
    }

    /// The same cone, three quarters of the turn. The plane up to 290° crosses it again
    /// between 0° and 90°, nearer its start the narrower it is. Whole, it has what the quarter gained and 270° of
    /// the cone, 420π.
    #[test]
    fn a_crossed_cone_keeps_its_start() {
        let line = vec![Seg2::Line { a: Vec2::new(20.0, 0.0), b: Vec2::new(8.0, 16.0) }];
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let cone = crate::revolve_sheet(&xz, &[line], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, 3.0 * FRAC_PI_2).unwrap();
        // Which way round it was turned: the middle of the quarter it leaves open is off it.
        let side = if holds(&cone, Vec3::new(0.0, 19.25, 1.0)) && holds(&cone, Vec3::new(10.0, 10.0 * 3f64.sqrt(), 0.0)) { 1.0 } else { -1.0 };
        let on = |deg: f64| Vec3::new(19.25 * deg.to_radians().det_cos(), side * 19.25 * deg.to_radians().det_sin(), 1.0);
        let c = 19.25 * 20f64.to_radians().det_sin();
        let part = |r: f64| 0.5 * r * r * (c / r).det_asin() + 0.5 * c * (r * r - c * c).sqrt();
        let want = 420.0 * PI + (part(20.0) - part(8.0)) * 20.0 / 12.0;
        let out = up_to(&cone, &[on(270.0)], on(290.0), ExtendMode::Natural, 0.0).unwrap();
        assert!(rel(area(&out), want) < 1e-5, "{} vs {want}", area(&out));
        assert_eq!((out.face_count(), out.edge_count()), (1, 4));
        assert!(holds(&out, on(0.0)));
    }

    /// The cone again, nearly closed, where the new edge runs aslant: its narrow end goes farther round
    /// than the wide one, asin(c / 8) to asin(c / 20). From 345° up to 350° it ends at 357.1° and 349.8°,
    /// from 350° up to 353° at 357.2° and 352.9°: short of a full turn, so they are built, a
    /// curvature extension as a natural one. 280 x 2π x sweep / 360 is the cone as drawn.
    #[test]
    fn a_nearly_closed_cone_ends_aslant_short_of_its_start() {
        for (sweep, d) in [(345.0, 5.0), (350.0, 3.0)] {
            let line = vec![Seg2::Line { a: Vec2::new(20.0, 0.0), b: Vec2::new(8.0, 16.0) }];
            let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
            let cone = crate::revolve_sheet(&xz, &[line], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, f64::to_radians(sweep)).unwrap();
            // Which way round it was turned: the middle of the gap it leaves open is off it.
            let gap = 0.5 * (sweep + 360.0);
            let at = |side: f64, deg: f64| Vec3::new(19.25 * deg.to_radians().det_cos(), side * 19.25 * deg.to_radians().det_sin(), 1.0);
            let side = if holds(&cone, at(1.0, gap)) { -1.0 } else { 1.0 };
            let c = 19.25 * f64::to_radians(d).det_sin();
            let part = |r: f64| 0.5 * r * r * (c / r).det_asin() + 0.5 * c * (r * r - c * c).sqrt();
            let want = 280.0 * f64::to_radians(sweep) + (part(20.0) - part(8.0)) * 20.0 / 12.0;
            for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
                let what = format!("{sweep} + {d}, {mode:?}");
                let out = up_to(&cone, &[at(side, sweep)], at(side, sweep + d), mode, 0.0).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(rel(area(&out), want) < 1e-5, "{what}: {} vs {want}", area(&out));
                assert_eq!((out.face_count(), out.edge_count()), (1, 4), "{what}");
            }
        }
    }

    /// A narrow cone, radius 1 at the foot and 0.4 at 100 up, extended from either end up to a point at
    /// radius 0.7, `d` further round. Drawn it is π (1 + 0.4) x side x sweep / 360; the strip added is
    /// side / 0.6 ∫ r asin(c / r) dr from 0.4 to 1, c = 0.7 sin d, as for the quarter of a cone above. At
    /// 350° + 5° the narrow end ends at 358.8°.
    #[test]
    fn a_narrow_cone_extended_from_either_end() {
        let part = |r: f64, c: f64| 0.5 * r * r * (c / r).det_asin() + 0.5 * c * (r * r - c * c).sqrt();
        let side = 0.6f64.det_hypot(100.0);
        for (sweep, d) in [(90.0, 20.0), (30.0, 5.0), (350.0, 5.0)] {
            let line = vec![Seg2::Line { a: Vec2::new(1.0, 0.0), b: Vec2::new(0.4, 100.0) }];
            let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
            let cone = crate::revolve_sheet(&xz, &[line], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, f64::to_radians(sweep)).unwrap();
            let at = |way: f64, deg: f64| Vec3::new(0.7 * deg.to_radians().det_cos(), way * 0.7 * deg.to_radians().det_sin(), 50.0);
            // Which way round it was turned: a point 1° inside its end is on it.
            let way = if holds(&cone, at(1.0, sweep - 1.0)) && holds(&cone, at(1.0, 1.0)) { 1.0 } else { -1.0 };
            let c = 0.7 * f64::to_radians(d).det_sin();
            let want = 0.7 * side * f64::to_radians(sweep) + (part(1.0, c) - part(0.4, c)) * side / 0.6;
            for (from, to) in [(sweep, sweep + d), (0.0, -d)] {
                for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
                    let what = format!("{sweep}: {from} to {to}, {mode:?}");
                    let out = up_to(&cone, &[at(way, from)], at(way, to), mode, 0.0).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert!(rel(area(&out), want) < 1e-5, "{what}: {} vs {want}", area(&out));
                    assert_eq!((out.face_count(), out.edge_count()), (1, 4), "{what}");
                }
            }
        }
    }

    /// A Tangent strip never turns back, however near the edge the plane lies. The edge at 90° up to
    /// the point at 269.5°, x = −10 sin 0.5° = −0.087: the strip runs flat at y = 10 to there. What
    /// it holds nearest the point is its other edge, (10, 0), hypot(10 + 0.087, 10 cos 0.5°) =
    /// 14.2 from it. The Natural one would stop at 90.5°: refused.
    #[test]
    fn a_tangent_strip_up_to_a_plane_just_past_the_edge_is_built_and_says_how_far() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 }];
        let c = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let side = [Vec3::new(0.0, 10.0, 10.0)];
        let half = 0.5f64.to_radians();
        let p = Vec3::new(-10.0 * half.det_sin(), -10.0 * half.det_cos(), 10.0);
        let (_, notes) = extend_up_to_point(&c, &side, p, ExtendMode::Tangent, true, 0.0).unwrap();
        let far = (10.0 + 10.0 * half.det_sin()).det_hypot(10.0 * half.det_cos());
        assert!(matches!(notes.as_slice(), [ExtendNote::PassesPointBy { distance }] if (distance - far).abs() < 1e-6), "{notes:?}");
        let e = up_to(&c, &side, p, ExtendMode::Natural, 0.0).unwrap_err().to_string();
        assert!(e.contains("stop short of the point"), "{e}");
    }

    /// So near the edge that the flat strip lies within the body's tolerance of the cylinder
    /// where the plane meets it, a straight strip is still not taken for one that turns back.
    /// The strip of the last test with a tolerance of 1e-5, up to the cylinder's point below
    /// x = −0.01, y = −√(100 − 1e-4): the cylinder is met at x = −0.01 only 10 − √(100 − 1e-4) =
    /// 5e-6 under the strip's y = 10. Tangent and an Angle strip at 0° are built and say how far
    /// they pass the point by: the first as in the last test, hypot(10 + 0.01, √(100 − 1e-4)) from
    /// the edge (10, 0); the second from the strip alone, straight over the point, 10 + √(100 − 1e-4).
    /// Natural follows the cylinder: refused.
    #[test]
    fn a_straight_strip_within_tolerance_of_the_turning_surface_is_built() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 }];
        let mut record = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap().record().clone();
        record.tolerance = 1e-5;
        let c = Body::from_record(record).unwrap();
        let side = [Vec3::new(0.0, 10.0, 10.0)];
        let below = (100.0f64 - 1e-4).sqrt();
        let p = Vec3::new(-0.01, -below, 10.0);
        for (mode, far) in [(ExtendMode::Tangent, 10.01f64.det_hypot(below)), (ExtendMode::Law, 10.0 + below)] {
            let (_, notes) = extend_up_to_point(&c, &side, p, mode, true, 0.0).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            assert!(
                matches!(notes.as_slice(), [ExtendNote::PassesPointBy { distance }] if (distance - far).abs() < 1e-4),
                "{mode:?}: {notes:?} vs {far}"
            );
        }
        let e = up_to(&c, &side, p, ExtendMode::Natural, 0.0).unwrap_err().to_string();
        assert!(e.contains("stop short of the point"), "{e}");
    }

    /// A tube of radius 5 about z, 10 high, its seam at x = 5: a pick where the seam meets the top
    /// rim, (5, 0, 10), extends the rim up to a point as it does up to a plane. Up to (0, 5, 15), on
    /// the tube continued, it is 15 high, 2π · 5 · 15, and passes through the point.
    #[test]
    fn a_pick_where_a_seam_meets_the_rim_goes_up_to_a_point() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        let p = Vec3::new(0.0, 5.0, 15.0);
        let (out, notes) = extend_up_to_point(&tube, &[Vec3::new(5.0, 0.0, 10.0)], p, ExtendMode::Natural, true, 0.0).unwrap();
        assert!(rel(area(&out), 150.0 * PI) < 1e-6, "{}", area(&out));
        assert!(notes.is_empty(), "{notes:?}");
    }

    /// A sheet the point's distance can't be read from is refused, not given back unchecked: asked
    /// of a sheet 1000 away, where the cylinder strip's own extension would hold the edge.
    #[test]
    fn an_extension_the_point_cannot_be_measured_from_is_refused() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 }];
        let c = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let p = Vec3::new(-5.0, 5.0 * 3f64.sqrt(), 10.0);
        let (_, nearest) = up_to_point_plane(&c, &[Vec3::new(0.0, 10.0, 10.0)], p, ExtendMode::Natural, 0.0).unwrap();
        let far = Plane { origin: Vec3::new(0.0, 0.0, 1000.0), ..Plane::XY };
        let square = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![],
        };
        let e = passes_point_by(&c, &patch_region(&far, &square).unwrap(), &nearest, p, true).unwrap_err();
        assert!(matches!(&e, KernelError::Failed(why) if why.contains("could not be measured")), "{e}");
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
