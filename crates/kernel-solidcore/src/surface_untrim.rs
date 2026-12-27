//! Untrim (Surface › Untrim): a face restored towards the surface it lies on. Picked inner
//! loops (holes), or all of them, are taken away; optionally the outer boundary goes back to
//! the surface's natural parameter bounds: a free-form surface's own parameter box, and for an
//! analytic surface (a plane, cylinder, cone, sphere or torus, which has no natural bounds of
//! its own, or bounds that go all the way round) the box of the face's own span. Asked for the
//! full boundary ([`UntrimOuter::Full`], #34053), a surface of revolution (a cylinder, cone,
//! sphere or torus) goes past that span to its full turn, and to its poles, wherever it closes
//! (solidcore's `closed_whole`); a direction that doesn't close keeps the span. The restored
//! boundary runs along the surface's parameter lines.
//!
//! SMLib does it (`smlib_untrim_face`): holes are deleted from the face, the outer boundary is
//! the face SMLib makes from the surface over that box, the holes kept rebuilt in it from their
//! own edges. The body goes to SMLib tagged as operand 0, so the result's history comes from
//! SMLib's tags: the untrimmed face is the face it was, trimmed differently.

use solidcore_ops::untrim::{CLOSED_IN_PLACE, SOLID_IN_PLACE};
use solidcore_record::Vec3;
use solidcraft_smlib::history::Order;
use solidcraft_smlib::trim::{Holes, Outer};

use crate::body::Body;
use crate::history::{Change, FaceOrigin};
use crate::native::{body_from_smlib_ordered, smlib_body_ordered, smlib_operand_ordered};
use crate::{KernelError, Result};

/// Most hole picks.
const MAX_PICKS: usize = 10_000;

/// The inner loops Untrim takes away (kernel-api's, so a held kernel is asked with them).
pub use solidcraft_kernel_api::UntrimHoles;

/// What Untrim does with the face's outer boundary (kernel-api's; `true` and `false` convert).
pub use solidcraft_kernel_api::op_values::UntrimOuter;

/// Face `face` of `body` (in its face order) untrimmed: the inner loops `holes` names taken
/// away and the outer boundary as `outer` says ([`UntrimOuter`]): kept, restored to the
/// surface's natural bounds (an analytic surface's: the face's own span), or full (a surface of
/// revolution grown to its full turn and poles where it closes). The result is a surface body: the untrimmed face on
/// its own, or, with `in_place` and a surface `body`, the body with that face untrimmed (a
/// solid's face is always copied out). Its history is over `[body]`: the untrimmed face is the
/// face it came from, trimmed differently, so it keeps that face's name.
pub fn untrim(body: &Body, face: usize, holes: UntrimHoles, outer: impl Into<UntrimOuter>, in_place: bool) -> Result<Body> {
    untrim_noted(body, face, holes, outer, in_place, true).map(|(b, _)| b)
}

/// [`untrim`], with the faces of `body` (in its face order, ascending) the untrim left with free
/// edges (#34054). In place, a face sewn into a hole taken away is with `merge_sewn` merged into the
/// untrimmed face where it lies on its surface (the kernel finds the edge between them a redundant
/// join), and keeps its edges, now free, where it does not or without `merge_sewn`: that face is
/// named here. So is a face sewn along a boundary the untrim rebuilds (a kept hole or the outer
/// boundary, restored). Copied out, none.
pub fn untrim_noted(
    body: &Body,
    face: usize,
    holes: UntrimHoles,
    outer: impl Into<UntrimOuter>,
    in_place: bool,
    merge_sewn: bool,
) -> Result<(Body, Vec<usize>)> {
    body.require_brep("untrim")?;
    let outer = outer.into();
    let restores = outer != UntrimOuter::Kept;
    if let UntrimHoles::At(points) = holes {
        if points.len() > MAX_PICKS {
            return Err(KernelError::Invalid("too many holes picked".into()));
        }
        if points.iter().any(|p| !p.is_finite()) {
            return Err(KernelError::Invalid("a hole point is not finite".into()));
        }
    }
    let record = crate::native::shared_brep_record(body)?;
    let f = record.faces.get(face).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
    let inner = f.loops.len().saturating_sub(1);
    let removes = match holes {
        UntrimHoles::All => inner > 0,
        UntrimHoles::At(points) => !points.is_empty(),
    };
    if !restores && !removes {
        return Err(KernelError::Invalid(if inner == 0 {
            "the face has no holes to remove (restore its outer boundary instead)".into()
        } else {
            "nothing to untrim: pick holes to remove or restore the outer boundary".into()
        }));
    }
    if matches!(holes, UntrimHoles::At(p) if !p.is_empty()) && inner == 0 {
        return Err(KernelError::Invalid("the face has no holes".into()));
    }
    let size = body.size().max(1e-6);
    let picks: Vec<[f64; 3]> = match holes {
        UntrimHoles::All => Vec::new(),
        UntrimHoles::At(points) => points.iter().map(|p| [p.x, p.y, p.z]).collect(),
    };
    let which = match holes {
        UntrimHoles::All => Holes::All,
        UntrimHoles::At(_) => Holes::At(&picks),
    };
    let in_place = in_place && body.is_surface();
    let (sb, ob) = smlib_operand_ordered(body)?;
    let tagged = sb.tagged(0).map_err(|e| failed("tag", e))?;
    // The face goes to SMLib by its index, never by a point of it: another face may lie on it there
    // (one whose restored outer boundary covers it, #34052). A hole is picked within a twentieth of
    // the body's size of its edges.
    let at = smlib_face(ob.as_ref(), face);
    let reach = size * 0.05 + 1e-6;
    let outer = match outer {
        UntrimOuter::Kept => Outer::Kept,
        UntrimOuter::Span => Outer::Span,
        UntrimOuter::Full => Outer::Full,
    };
    let (r, freed) = tagged.untrim_face_noted(at, reach, which, outer, in_place, merge_sewn).map_err(|e| match e {
        solidcraft_smlib::Error::NoMatch { .. } => KernelError::Invalid("no hole of the face at a picked point".into()),
        // a hole that can't be taken away for what is sewn into it: said where that is (#34054)
        solidcraft_smlib::Error::Unported(why) if why == SOLID_IN_PLACE || why == CLOSED_IN_PLACE => {
            KernelError::Failed(format!("not supported yet: {why}{}", sewn_into_holes(body, &record, face)))
        }
        // ops' reason: what about this face it cannot untrim
        solidcraft_smlib::Error::Unported(why) => KernelError::Failed(format!("not supported yet: {why}")),
        solidcraft_smlib::Error::Unsupported => KernelError::Failed("not supported yet: untrimming this face".into()),
        e => failed("untrim", e),
    })?;
    // SMLib's faces are the body's in `ob`'s order (as `face_point` reads them)
    let mut freed: Vec<usize> = freed
        .into_iter()
        .map(|i| match &ob {
            Some(order) if !order.faces.is_empty() => order.faces.get(i).copied().unwrap_or(i),
            _ => i,
        })
        .collect();
    freed.sort_unstable();
    freed.dedup();
    let (out, order) = body_from_smlib_ordered(&r)?;
    let history = match (ob, order) {
        (Some(ob), Some(or)) => r.history().map_err(|e| failed("history", e))?.history(&[ob], &or).ok().map(|mut h| {
            // The untrimmed face is the face it was, bounded differently.
            for p in &mut h.faces {
                if p.origins.contains(&FaceOrigin::Face { operand: 0, face }) {
                    p.change = Change::Modified;
                }
            }
            h
        }),
        _ => None,
    };
    Ok((out.with_checked_history(history, &crate::record::counts(&[body])), freed))
}

/// Most faces [`sewn_into_holes`] gives a point of.
const MAX_SEWN_SAID: usize = 5;

/// Where the faces sewn into the holes of `body`'s face `face` are, for a refusal: a point inside
/// each, the first [`MAX_SEWN_SAID`] in face order (nothing for a face the kernel gives no point of).
fn sewn_into_holes(body: &Body, record: &solidcore_record::brep::Brep, face: usize) -> String {
    use solidcore_record::brep::Loop;
    let edges = record.faces.get(face).into_iter().flat_map(|f| f.loops.iter().skip(1)).flat_map(|l| match l {
        Loop::Edges { edges } => edges.as_slice(),
        Loop::Vertex { .. } => &[],
    });
    let mut sewn: Vec<usize> =
        edges.filter_map(|u| record.edges.get(u.edge as usize)).flat_map(|e| &e.uses).map(|u| u.face as usize).filter(|&f| f != face).collect();
    sewn.sort_unstable();
    sewn.dedup();
    let more = sewn.len().saturating_sub(MAX_SEWN_SAID);
    let at: Vec<String> = sewn.iter().take(MAX_SEWN_SAID).filter_map(|&f| face_point(body, f).ok()).map(crate::text::point_text).collect();
    match at.as_slice() {
        [] => String::new(),
        [one] if more == 0 => format!(": the face at {one} is sewn into its hole"),
        _ if more > 0 => format!(": the faces at {} and {more} more are sewn into its holes", at.join(", ")),
        _ => format!(": the faces at {} are sewn into its holes", at.join(", ")),
    }
}

fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    crate::smlib_error(format!("SMLib untrim: {what}"), e)
}

/// SMLib's index of the body's face `face`, in a body numbered by `order`.
fn smlib_face(order: Option<&Order>, face: usize) -> usize {
    order.and_then(|o| o.faces.iter().position(|&f| f == face)).unwrap_or(face)
}

/// A point inside face `face` of `body`: computed directly from SMLib's exact face internal point.
pub(crate) fn face_point(body: &Body, face: usize) -> Result<Vec3> {
    let (sb, ob) = smlib_body_ordered(body)?;
    let pts = sb.face_points().map_err(|e| failed("face_points", e))?;
    let p =
        pts.get(smlib_face(ob.as_ref(), face)).copied().ok_or_else(|| KernelError::Failed(format!("untrim: face {face} has no internal point")))?;
    Ok(Vec3::new(p[0], p[1], p[2]))
}

/// A point inside each face of `body`, in face order ([`face_point`] for every face, with SMLib's
/// face points read once for the whole body).
pub(crate) fn face_points(body: &Body) -> Result<Vec<Vec3>> {
    let (sb, ob) = smlib_body_ordered(body)?;
    let pts = sb.face_points().map_err(|e| failed("face_points", e))?;
    // SMLib's index of each body face, as `face_point` finds it.
    let mut smlib: Vec<usize> = (0..body.face_count()).collect();
    if let Some(order) = ob.as_ref().filter(|o| !o.faces.is_empty()) {
        for (i, &f) in order.faces.iter().enumerate().rev() {
            if let Some(slot) = smlib.get_mut(f) {
                *slot = i;
            }
        }
    }
    smlib
        .iter()
        .enumerate()
        .map(|(face, &at)| {
            let p = pts.get(at).copied().ok_or_else(|| KernelError::Failed(format!("untrim: face {face} has no internal point")))?;
            Ok(Vec3::new(p[0], p[1], p[2]))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{extrude, measure};
    use cad_geom::det::DetMath;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    use solidcraft_geom::prelude::*;
    use std::f64::consts::PI;

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }

    fn inner_loops(b: &Body) -> usize {
        crate::native::brep_record(b).unwrap().faces.iter().map(|f| f.loops.len().saturating_sub(1)).sum()
    }

    /// A 40 × 20 × 2 plate with three holes of radius 2 at x = 10, 20, 30 on y = 10.
    fn plate() -> Body {
        let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(0.0, 20.0)]);
        let holes = [10.0, 20.0, 30.0].iter().map(|x| Loop2::circle(Vec2::new(*x, 10.0), 2.0).reversed()).collect();
        extrude(&Plane::XY, &[Region2 { outer, holes }], 0.0, 2.0).unwrap().pop().unwrap()
    }

    fn face_at(b: &Body, p: Vec3) -> usize {
        crate::surfaces::nearest_face(b, p).unwrap()
    }

    /// The plate's top with every hole taken away is the whole 40 × 20 rectangle, one face with
    /// no inner loops; one hole taken away leaves two (area 800 − 2 · 4π); the face's own loops
    /// are kept by identity. Nothing to take away is refused.
    #[test]
    fn plate_with_three_holes_untrimmed_to_its_rectangle() {
        let b = plate();
        let top = face_at(&b, Vec3::new(5.0, 5.0, 2.0));
        let all = untrim(&b, top, UntrimHoles::All, false, false).unwrap();
        assert!(all.is_surface() && all.face_count() == 1 && inner_loops(&all) == 0);
        assert!(rel(measure(&all).unwrap().area, 800.0) < 1e-9, "{}", measure(&all).unwrap().area);
        let one = untrim(&b, top, UntrimHoles::At(&[Vec3::new(22.0, 10.0, 2.0)]), false, false).unwrap();
        assert_eq!(inner_loops(&one), 2);
        let want = 800.0 - 2.0 * 4.0 * PI;
        assert!(rel(measure(&one).unwrap().area, want) < 1e-3, "{} vs {want}", measure(&one).unwrap().area); // (measured on meshes)
        // The plate is untouched (three holes through its top and bottom); the history says the
        // face is the top, trimmed differently.
        assert_eq!(inner_loops(&b), 6);
        let h = all.history().unwrap();
        assert_eq!(h.faces.first().map(|f| f.change), Some(crate::history::Change::Modified));
        // Nothing to do: a face without holes, a point on no hole, an empty pick.
        let side = crate::native::brep_record(&b).unwrap().faces.iter().position(|f| f.loops.len() == 1).unwrap();
        assert!(untrim(&b, side, UntrimHoles::All, false, false).is_err());
        assert!(untrim(&b, top, UntrimHoles::At(&[Vec3::new(5.0, 5.0, 2.0)]), false, false).is_err());
        assert!(untrim(&b, top, UntrimHoles::At(&[]), false, false).is_err());
        assert!(untrim(&b, 99, UntrimHoles::All, false, false).is_err());
    }

    /// A half cylinder sheet (radius 10, angles 0…π, height 20) trimmed by the slanted plane
    /// z = 15 − y/2: its top edge runs from 15 down to 10 and back, its area ∫ (15 − 5 sin θ) r dθ
    /// = 150π − 100. Restored, it fills its own span again, angles 0…π and heights 0…15: 150π,
    /// on the same cylinder.
    #[test]
    fn a_trimmed_cylinder_face_is_restored_to_its_full_span() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let tool = crate::SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::new(0.0, 0.5, 1.0)).unwrap());
        let cut = crate::trim(&sheet, &tool, Vec3::new(0.0, 10.0, 1.0)).unwrap();
        assert_eq!(cut.face_count(), 1);
        let trimmed = measure(&cut).unwrap().area;
        assert!(rel(trimmed, 150.0 * PI - 100.0) < 1e-3, "{trimmed}"); // (measured on meshes)
        // Nothing to take away and the outer boundary kept: nothing to do.
        assert!(untrim(&cut, 0, UntrimHoles::All, false, false).is_err());
        let restored = untrim(&cut, 0, UntrimHoles::All, true, false).unwrap();
        assert!(restored.face_count() == 1 && inner_loops(&restored) == 0);
        let a = measure(&restored).unwrap().area;
        assert!(rel(a, 150.0 * PI) < 1e-3, "{a} vs {}", 150.0 * PI); // (measured on meshes)
        let bb = measure(&restored).unwrap().bbox;
        assert!(bb.min.z.abs() < 1e-9 && (bb.max.z - 15.0).abs() < 1e-6, "{bb:?}");
        assert!(matches!(
            crate::face_surface(&restored, 0),
            Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6
        ));
    }

    /// A revolved face: the cone frustum swept by the line from radius 5 at z = 0 to radius 10
    /// at z = −10 (slant √125), one face over angles 0…1, trimmed by the plane z = −8 + y/2.
    /// The cut reaches lowest (profile parameter 0.8) at angle 0, so the face's own span is
    /// angles 0…1 by parameters 0…0.8, restored with arcs about the axis and straight sides:
    /// 1 · √125 · ∫₀^0.8 (5 + 5t) dt = √125 · 5.6.
    #[test]
    fn a_trimmed_cone_face_is_restored_to_its_span() {
        let line = vec![Seg2::Line { a: Vec2::new(5.0, 0.0), b: Vec2::new(10.0, 10.0) }];
        let sheet = crate::revolve_sheet(&Plane::XZ, &[line], Vec2::ZERO, Vec2::Y, 0.0, 1.0).unwrap();
        let tool = crate::SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, -8.0), Vec3::new(0.0, -0.5, 1.0)).unwrap());
        let (c, s) = (0.25f64.det_cos(), 0.25f64.det_sin());
        let cut = crate::trim(&sheet, &tool, Vec3::new(5.0 * c, 5.0 * s, 0.0)).unwrap();
        let face = face_at(&cut, Vec3::new(5.5 * c, 5.5 * s, -1.0));
        let restored = untrim(&cut, face, UntrimHoles::All, true, false).unwrap();
        let want = 125f64.sqrt() * 5.6;
        let a = measure(&restored).unwrap().area;
        assert!(rel(a, want) < 1e-3, "{a} vs {want}"); // (measured on meshes)
        let bb = measure(&restored).unwrap().bbox;
        assert!((bb.min.z + 8.0).abs() < 1e-6 && bb.max.z.abs() < 1e-6, "{bb:?}");
        assert!(matches!(crate::face_surface(&restored, 0), Some(crate::FaceSurface::Cone { .. })));
    }

    /// A torus face with a piece of its outer equator cut off by the plane x = 12: the cut
    /// touches one side of the face only, so its span is the face's whole span and the restored
    /// face is the face as it was before the cut.
    #[test]
    fn a_torus_face_cut_at_one_side_is_restored_whole() {
        let torus = crate::torus(Vec3::ZERO, 10.0, 3.0).unwrap();
        let face = crate::copy_faces(&torus, &[Vec3::new(13.0, 0.0, 0.0)]).unwrap();
        let before = measure(&face).unwrap().area;
        let tool = crate::SplitTool::Plane(Plane::from_normal(Vec3::new(12.0, 0.0, 0.0), Vec3::X).unwrap());
        let cut = crate::trim(&face, &tool, Vec3::new(0.0, 13.0, 0.0)).unwrap();
        let trimmed = measure(&cut).unwrap().area;
        assert!(trimmed < before * 0.99, "{trimmed} vs {before}");
        let restored = untrim(&cut, 0, UntrimHoles::All, true, false).unwrap();
        let a = measure(&restored).unwrap().area;
        assert!(rel(a, before) < 1e-3, "{a} vs {before}"); // (measured on meshes)
        assert!(matches!(
            crate::face_surface(&restored, 0),
            Some(crate::FaceSurface::Torus { major, minor, .. }) if (major - 10.0).abs() < 1e-6 && (minor - 3.0).abs() < 1e-6
        ));
    }

    /// A free-form face goes back to its surface's own parameter box: the saddle z = x y / 10
    /// over 0…10 × 0…10 (ruled between two straight lines, sketched on planes y = 0 and 10 whose sketch y is −z: a
    /// bilinear patch), cut at x = 5 and
    /// restored to the whole patch: x and y 0…10, z 0…10.
    #[test]
    fn a_free_form_face_is_restored_to_its_surfaces_bounds() {
        let front = (Plane::XZ, vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }]);
        let back = (Plane { origin: Vec3::new(0.0, 10.0, 0.0), ..Plane::XZ }, vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, -10.0) }]);
        let saddle = crate::loft_sheet(&[front, back]).unwrap();
        let tool = crate::SplitTool::Plane(Plane::from_normal(Vec3::new(5.0, 0.0, 0.0), Vec3::X).unwrap());
        let half = crate::trim(&saddle, &tool, Vec3::new(1.0, 5.0, 0.5)).unwrap();
        assert!(crate::face_surface(&half, 0).is_none(), "not analytic");
        assert!((measure(&half).unwrap().bbox.max.x - 5.0).abs() < 1e-9);
        let whole = untrim(&half, 0, UntrimHoles::All, true, false).unwrap();
        let bb = measure(&whole).unwrap().bbox;
        assert!(bb.min.x.abs() < 1e-9 && bb.min.y.abs() < 1e-9 && bb.min.z.abs() < 1e-9, "{bb:?}");
        assert!((bb.max.x - 10.0).abs() < 1e-9 && (bb.max.y - 10.0).abs() < 1e-9 && (bb.max.z - 10.0).abs() < 1e-9, "{bb:?}");
        let record = crate::native::brep_record(&whole).unwrap();
        assert!(
            matches!(record.faces.first().and_then(|f| f.loops.first()), Some(solidcore_record::brep::Loop::Edges { edges }) if edges.len() == 4)
        );
    }

    /// The plate exported to STEP and read back: its imported top face untrims to the whole
    /// rectangle as the plate's own did.
    #[test]
    fn an_imported_step_face_is_untrimmed() {
        let text = crate::step_export(&[&plate()], "untrim test").unwrap();
        let imported = crate::step_import(&text).unwrap();
        let b = &imported.bodies.first().unwrap().body;
        let top = face_at(b, Vec3::new(5.0, 5.0, 2.0));
        assert_eq!(crate::native::brep_record(b).unwrap().faces.get(top).unwrap().loops.len(), 4);
        let all = untrim(b, top, UntrimHoles::All, false, false).unwrap();
        assert!(all.face_count() == 1 && inner_loops(&all) == 0);
        assert!(rel(measure(&all).unwrap().area, 800.0) < 1e-9);
        let restored = untrim(b, top, UntrimHoles::All, true, false).unwrap();
        assert!(rel(measure(&restored).unwrap().area, 800.0) < 1e-9);
    }

    /// In place: a surface body of the plate's top and bottom keeps its bottom (and its three
    /// holes), the top replaced by the whole rectangle: 800 + 800 − 3 · 4π. A solid's face is
    /// copied out whatever `in_place` says.
    #[test]
    fn in_place_untrims_a_surface_and_copies_a_solids_face() {
        let b = plate();
        let top = face_at(&b, Vec3::new(5.0, 5.0, 2.0));
        let copied = untrim(&b, top, UntrimHoles::All, false, true).unwrap();
        assert_eq!(copied.face_count(), 1);
        let sheet = crate::copy_faces(&b, &[Vec3::new(5.0, 5.0, 2.0), Vec3::new(5.0, 5.0, 0.0)]).unwrap();
        assert!(sheet.is_surface() && sheet.face_count() == 2 && inner_loops(&sheet) == 6);
        let top = face_at(&sheet, Vec3::new(5.0, 5.0, 2.0));
        let whole = untrim(&sheet, top, UntrimHoles::All, false, true).unwrap();
        assert!(whole.is_surface());
        assert_eq!((whole.face_count(), inner_loops(&whole)), (2, 3));
        let want = 1600.0 - 3.0 * 4.0 * PI;
        assert!(rel(measure(&whole).unwrap().area, want) < 1e-3, "{} vs {want}", measure(&whole).unwrap().area); // (measured on meshes)
    }

    /// #34052: the face asked for is the one untrimmed where another lies on it. Triangle A, (0, 0)
    /// (20, 0) (20, 20), and triangle B, (0, 0) (20, 20) (-6, 20), sewn along their diagonal, with a
    /// wall 5 high on B's side from (0, 0) to (-6, 20), √436 long. Restored, A is the square 20 · 20
    /// = 400 and lies over most of B, B's own inside point included; B's span is 26 · 20 = 520. Each
    /// is asked for in turn, followed by the history: 920 + 5√436 in either order, with a hole of
    /// radius 1 in A, in B, in both and in none (the holes change the order of the faces), and the
    /// second copied out alone is its own span. Found by its inside point, B gave A's 400 again.
    #[test]
    fn a_face_another_lies_on_is_the_one_untrimmed() {
        let holed = |outer: &[Vec2], hole: Option<Vec2>| {
            let holes = hole.iter().map(|&c| Loop2::circle(c, 1.0).reversed()).collect();
            crate::patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(outer), holes }).unwrap()
        };
        let foot = [Vec2::ZERO, Vec2::new(-6.0, 20.0)];
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: foot[0], b: foot[1] }]], 0.0, 5.0).unwrap();
        for (in_a, in_b) in [(false, false), (true, false), (false, true), (true, true)] {
            let a = holed(&[Vec2::ZERO, Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0)], in_a.then_some(Vec2::new(17.0, 4.0)));
            let b = holed(&[Vec2::ZERO, Vec2::new(20.0, 20.0), foot[1]], in_b.then_some(Vec2::new(4.0, 17.0)));
            let sheet = crate::stitch(&[&a, &b, &wall], 1e-3).unwrap();
            assert_eq!((sheet.is_surface(), sheet.face_count()), (true, 3));
            let (fa, fb) = (face_at(&sheet, Vec3::new(15.0, 5.0, 0.0)), face_at(&sheet, Vec3::new(-4.0, 19.0, 0.0)));
            assert_ne!(fa, fb);
            for (first, second, span) in [(fa, fb, 520.0), (fb, fa, 400.0)] {
                let case = format!("holes in A {in_a}, in B {in_b}, face {first} first");
                let once = untrim(&sheet, first, UntrimHoles::All, true, true).unwrap();
                let from = FaceOrigin::Face { operand: 0, face: second };
                let now: Vec<usize> =
                    once.history().unwrap().faces.iter().enumerate().filter(|(_, p)| p.origins.contains(&from)).map(|(k, _)| k).collect();
                assert_eq!(now.len(), 1, "{case}");
                let copy = untrim(&once, now[0], UntrimHoles::All, true, false).unwrap();
                assert!(rel(measure(&copy).unwrap().area, span) < 1e-9, "{case}: copied out {}", measure(&copy).unwrap().area);
                let both = untrim(&once, now[0], UntrimHoles::All, true, true).unwrap();
                assert_eq!((both.face_count(), inner_loops(&both)), (3, 0), "{case}");
                let area = measure(&both).unwrap().area;
                assert!(rel(area, 920.0 + 5.0 * 436f64.sqrt()) < 1e-9, "{case}: {area}");
            }
        }
    }

    /// The issue's quarter cylinder (radius 10, angles 0…π/2, height 20: area 100π) with its
    /// outer boundary full: the cylinder closes round its axis, so the face goes all the way
    /// round, its height kept: 2π · 10 · 20 = 400π, on the same cylinder, closed on its seam.
    /// Its span (`true`) is the quarter as before.
    #[test]
    fn a_quarter_cylinder_untrims_to_the_full_cylinder() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI / 2.0 }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let span = untrim(&sheet, 0, UntrimHoles::All, true, true).unwrap();
        assert!(rel(measure(&span).unwrap().area, 100.0 * PI) < 1e-3, "{}", measure(&span).unwrap().area); // (measured on meshes)
        let full = untrim(&sheet, 0, UntrimHoles::All, UntrimOuter::Full, true).unwrap();
        assert_eq!(full.face_count(), 1);
        let m = measure(&full).unwrap();
        assert!(rel(m.area, 400.0 * PI) < 1e-3, "{} vs {}", m.area, 400.0 * PI); // (measured on meshes)
        assert!((m.bbox.min.x + 10.0).abs() < 1e-6 && (m.bbox.min.y + 10.0).abs() < 1e-6, "{:?}", m.bbox);
        assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 20.0).abs() < 1e-9, "{:?}", m.bbox);
        assert!(matches!(
            crate::face_surface(&full, 0),
            Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-9
        ));
        assert_eq!(full.history().unwrap().faces.first().map(|f| f.change), Some(crate::history::Change::Modified));
    }

    /// The cone frustum of `a_trimmed_cone_face_is_restored_to_its_span` (radius 5 at z = 0 to 10
    /// at z = −10, slant √125, angles 0…1) full: all the way round, its length along the
    /// generator kept (an apex is a point on one side only): the frustum's lateral area
    /// π (5 + 10) √125.
    #[test]
    fn a_cone_piece_untrims_to_its_full_frustum() {
        let line = vec![Seg2::Line { a: Vec2::new(5.0, 0.0), b: Vec2::new(10.0, 10.0) }];
        let sheet = crate::revolve_sheet(&Plane::XZ, &[line], Vec2::ZERO, Vec2::Y, 0.0, 1.0).unwrap();
        let full = untrim(&sheet, 0, UntrimHoles::All, UntrimOuter::Full, false).unwrap();
        let want = PI * 15.0 * 125f64.sqrt();
        let m = measure(&full).unwrap();
        assert!(rel(m.area, want) < 1e-3, "{} vs {want}", m.area); // (measured on meshes)
        assert!((m.bbox.min.z + 10.0).abs() < 1e-6 && m.bbox.max.z.abs() < 1e-6, "{:?}", m.bbox);
        assert!(matches!(crate::face_surface(&full, 0), Some(crate::FaceSurface::Cone { .. })));
    }

    /// A sphere's face (radius 10) cut to its half y > 0 and then below z = 5: full, it closes
    /// round its axis and runs to both poles: the whole sphere, 4π · 10² = 400π.
    #[test]
    fn a_sphere_piece_untrims_to_the_whole_sphere() {
        let ball = crate::sphere(Vec3::ZERO, 10.0).unwrap();
        let face = crate::copy_faces(&ball, &[Vec3::new(0.0, 10.0, 0.0)]).unwrap();
        let half = crate::trim(&face, &crate::SplitTool::Plane(Plane::from_normal(Vec3::ZERO, Vec3::Y).unwrap()), Vec3::new(0.0, 10.0, 0.0)).unwrap();
        let tool = crate::SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 5.0), Vec3::Z).unwrap());
        let piece = crate::trim(&half, &tool, Vec3::new(0.0, 10.0, 0.0)).unwrap();
        assert!(measure(&piece).unwrap().area < 200.0 * PI);
        let at = Vec3::new(0.0, 10.0, 0.0);
        let full = untrim(&piece, face_at(&piece, at), UntrimHoles::All, UntrimOuter::Full, false).unwrap();
        let m = measure(&full).unwrap();
        assert!(rel(m.area, 400.0 * PI) < 1e-3, "{} vs {}", m.area, 400.0 * PI); // (measured on meshes)
        assert!(matches!(crate::face_surface(&full, 0), Some(crate::FaceSurface::Sphere { .. })));
    }

    /// A torus's face (major 10, minor 3) cut to y > 0 and below z = 1: full, it closes round
    /// its axis and round its tube: the whole torus, 4π² · 10 · 3 = 120π².
    #[test]
    fn a_torus_piece_untrims_to_the_whole_torus() {
        let torus = crate::torus(Vec3::ZERO, 10.0, 3.0).unwrap();
        let face = crate::copy_faces(&torus, &[Vec3::new(0.0, 13.0, 0.0)]).unwrap();
        let half = crate::trim(&face, &crate::SplitTool::Plane(Plane::from_normal(Vec3::ZERO, Vec3::Y).unwrap()), Vec3::new(0.0, 13.0, 0.0)).unwrap();
        let tool = crate::SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 1.0), Vec3::Z).unwrap());
        let piece = crate::trim(&half, &tool, Vec3::new(0.0, 13.0, 0.0)).unwrap();
        let at = Vec3::new(0.0, 13.0, 0.0);
        let full = untrim(&piece, face_at(&piece, at), UntrimHoles::All, UntrimOuter::Full, false).unwrap();
        let want = 120.0 * PI * PI;
        let m = measure(&full).unwrap();
        assert!(rel(m.area, want) < 1e-3, "{} vs {want}", m.area); // (measured on meshes)
        assert!(matches!(crate::face_surface(&full, 0), Some(crate::FaceSurface::Torus { .. })));
    }

    /// A plane never closes: the plate's top, full, is its 40 × 20 rectangle as the span is.
    #[test]
    fn a_planes_full_boundary_is_its_span() {
        let b = plate();
        let top = face_at(&b, Vec3::new(5.0, 5.0, 2.0));
        let full = untrim(&b, top, UntrimHoles::All, UntrimOuter::Full, false).unwrap();
        assert!(rel(measure(&full).unwrap().area, 800.0) < 1e-9);
    }

    /// The step-conformance cylinder (r 10, z 0…30, written by another system) with its surface's
    /// axis `axis` and its angles counted from `from`, as read back: a solid, its seam edges
    /// where its circles' vertices are (+x).
    fn imported_cylinder(axis: &str, from: &str) -> Body {
        let text = include_str!("../../../tests/step-conformance/cylinder.step");
        let (axis_was, from_was) = ("#44=DIRECTION('',(0.0,0.0,1.0));", "#45=DIRECTION('',(1.0,0.0,0.0));");
        assert!(text.contains(axis_was) && text.contains(from_was));
        let text = text.replace(axis_was, &format!("#44=DIRECTION('',({axis}));")).replace(from_was, &format!("#45=DIRECTION('',({from}));"));
        let imported = crate::step_import(&text).unwrap();
        let solid = imported.bodies.into_iter().next().unwrap().body;
        assert!(rel(measure(&solid).unwrap().volume, 3000.0 * PI) < 1e-3); // (measured on meshes)
        solid
    }

    /// The angle of each edge of `b` along the whole cylinder's height (length 30, z 0…30): its
    /// seam on a face all the way round, the sides of a piece.
    fn seams(b: &Body) -> Vec<f64> {
        let edges = b.edges(1e-3).unwrap();
        let along = edges.iter().filter(|e| (e.length - 30.0).abs() < 1e-6 && (e.mid.z - 15.0).abs() < 1e-6);
        along.map(|e| e.mid.y.det_atan2(e.mid.x)).collect()
    }

    /// `a` and `b` the same angle.
    fn same_angle(a: f64, b: f64) -> bool {
        let d = (a - b).rem_euclid(2.0 * PI);
        d.min(2.0 * PI - d) < 1e-6
    }

    /// A face whose span crosses its surface's angle 0: the imported cylinder (r 10, 30 high, its
    /// seam edge on +x) with its surface's angles counted from +y, its side cut to y > 5 (surface
    /// angles −60°…60°, i.e. 300° round to 60°: a third, (2π/3) · 10 · 30 = 200π) with a hole cut by
    /// the bore r 2 at surface angle 30° (world (−5, 8.66), half way up). Untrimmed full, the
    /// cylinder closes round its axis: all of it, 2π · 10 · 30 = 600π. The full turn starts where
    /// the face's span starts (surface angle −60°, world (8.66, 5), angle 30°), so the face closes
    /// on a seam there, on the face's own boundary and clear of the hole. Kept, the hole is
    /// rebuilt in the full face and takes away what it takes from the span (the span's area less
    /// the span with the hole kept). Each result is one valid face on the same cylinder.
    #[test]
    fn a_face_across_angle_0_untrims_full_with_its_hole() {
        let solid = imported_cylinder("0.0,0.0,1.0", "0.0,1.0,0.0");
        let deg = |d: f64| d.to_radians();
        let at = |angle: f64, r: f64, z: f64| Vec3::new(r * angle.det_cos(), r * angle.det_sin(), z);
        let on = at(deg(60.0), 10.0, 15.0);
        let side = crate::copy_faces(&solid, &[on]).unwrap();
        assert!(matches!(seams(&side)[..], [s] if same_angle(s, 0.0)), "{:?}", seams(&side));
        let tool = crate::SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 5.0, 0.0), Vec3::Y).unwrap());
        let piece = crate::trim(&side, &tool, on).unwrap();
        let hole = deg(120.0);
        let bore = crate::cylinder(at(hole, 0.0, 15.0), at(hole, 1.0, 0.0), 2.0, 15.0).unwrap();
        let bore_side = face_at(&bore, at(hole, 12.0, 17.0));
        let piece = crate::trim(&piece, &crate::SplitTool::Face { body: &bore, face: bore_side }, on).unwrap();
        assert_eq!((piece.face_count(), inner_loops(&piece)), (1, 1));
        // its sides are the cut lines at 30° and 150°; no seam edge at 0° splits it
        let sides = seams(&piece);
        assert!(sides.len() == 2 && sides.iter().all(|&a| same_angle(a, deg(30.0)) || same_angle(a, deg(150.0))), "{sides:?}");
        let span = untrim(&piece, 0, UntrimHoles::All, true, false).unwrap();
        let span_area = measure(&span).unwrap().area;
        assert!(rel(span_area, 200.0 * PI) < 1e-3, "{span_area}"); // (measured on meshes)
        let span_holed = measure(&untrim(&piece, 0, UntrimHoles::At(&[]), true, false).unwrap()).unwrap().area;
        let full = untrim(&piece, 0, UntrimHoles::All, UntrimOuter::Full, false).unwrap();
        let held = untrim(&piece, 0, UntrimHoles::At(&[]), UntrimOuter::Full, false).unwrap();
        for (what, b, want, holes) in [("full", &full, 600.0 * PI, 0), ("full, hole kept", &held, 600.0 * PI - (span_area - span_holed), 1)] {
            assert!(crate::validity(b).ok(), "{what}: {:?}", crate::validity(b));
            assert_eq!((b.face_count(), inner_loops(b)), (1, holes), "{what}");
            let m = measure(b).unwrap();
            assert!(rel(m.area, want) < 1e-3, "{what}: {} vs {want}", m.area); // (measured on meshes)
            assert!((m.bbox.min.x + 10.0).abs() < 1e-6 && (m.bbox.max.y - 10.0).abs() < 1e-6, "{what}: {:?}", m.bbox);
            assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 30.0).abs() < 1e-9, "{what}: {:?}", m.bbox);
            assert!(matches!(seams(b)[..], [s] if same_angle(s, deg(30.0))), "{what}: seams at {:?}", seams(b));
            assert!(matches!(
                crate::face_surface(b, 0),
                Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-9
            ));
        }
    }

    /// A cylinder from another system's STEP, parametrised unlike ours: the step-conformance
    /// cylinder (r 10, 30 high) with its surface's axis turned to −z and its angles counted from
    /// +y (clockwise seen from above). Its side cut to y > 5 is the piece at angles −60°…60° of
    /// that surface (a third: 600π/3 = 200π). Full, it is the whole side, 2π · 10 · 30 = 600π,
    /// on the same cylinder, z 0…30.
    #[test]
    fn an_imported_cylinder_piece_untrims_full() {
        let solid = imported_cylinder("0.0,0.0,-1.0", "0.0,1.0,0.0");
        let on = Vec3::new(0.0, 10.0, 15.0);
        let side = crate::copy_faces(&solid, &[on]).unwrap();
        let tool = crate::SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 5.0, 0.0), Vec3::Y).unwrap());
        let piece = crate::trim(&side, &tool, on).unwrap();
        assert_eq!(piece.face_count(), 1);
        let span = measure(&untrim(&piece, 0, UntrimHoles::All, true, false).unwrap()).unwrap().area;
        assert!(rel(span, 200.0 * PI) < 1e-3, "{span}"); // (measured on meshes)
        let full = untrim(&piece, 0, UntrimHoles::All, UntrimOuter::Full, false).unwrap();
        assert!(crate::validity(&full).ok(), "{:?}", crate::validity(&full));
        assert_eq!(full.face_count(), 1);
        let m = measure(&full).unwrap();
        assert!(rel(m.area, 600.0 * PI) < 1e-3, "{} vs {}", m.area, 600.0 * PI); // (measured on meshes)
        assert!((m.bbox.min.y + 10.0).abs() < 1e-6 && (m.bbox.max.y - 10.0).abs() < 1e-6, "{:?}", m.bbox);
        assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 30.0).abs() < 1e-9, "{:?}", m.bbox);
        assert!(matches!(
            crate::face_surface(&full, 0),
            Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-9
        ));
    }

    /// Points that are not finite and too many picks are refused, never panic.
    #[test]
    fn hostile_inputs_are_refused() {
        let b = plate();
        let top = face_at(&b, Vec3::new(5.0, 5.0, 2.0));
        assert!(untrim(&b, top, UntrimHoles::At(&[Vec3::new(f64::NAN, 0.0, 0.0)]), false, false).is_err());
        let many = vec![Vec3::ZERO; MAX_PICKS + 1];
        assert!(untrim(&b, top, UntrimHoles::At(&many), false, false).is_err());
    }

    /// The issue's sheet (#34054): the 20 × 20 square in the XY plane with a hole of diameter 10
    /// round (10, 10), and `filler` sewn into the hole: one surface body.
    fn sewn(filler: &Body) -> Body {
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]);
        let holed =
            crate::patch_region(&Plane::XY, &Region2 { outer: square, holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 5.0).reversed()] }).unwrap();
        let b = crate::stitch(&[&holed, filler], 1e-3).unwrap();
        assert!(b.is_surface(), "one sheet");
        b
    }

    /// The disc of diameter 10 the hole leaves, on the same plane.
    fn disc() -> Body {
        crate::patch_region(&Plane::XY, &Region2 { outer: Loop2::circle(Vec2::new(10.0, 10.0), 5.0), holes: vec![] }).unwrap()
    }

    /// A free (lamina) edge count: edges with one face.
    fn free_edges(b: &Body) -> usize {
        let r = crate::native::brep_record(b).unwrap();
        let mut uses = vec![0usize; r.edges.len()];
        let edge_uses = r.faces.iter().flat_map(|f| &f.loops).flat_map(|l| match l {
            solidcore_record::brep::Loop::Edges { edges } => edges.as_slice(),
            solidcore_record::brep::Loop::Vertex { .. } => &[],
        });
        for u in edge_uses {
            if let Some(n) = uses.get_mut(u.edge as usize) {
                *n += 1;
            }
        }
        uses.iter().filter(|&&n| n == 1).count()
    }

    /// The disc sewn into the hole lies on the square's plane: untrimmed in place, it merges into
    /// the square, which is whole again: one face of 20 · 20 = 400 mm², its four sides the only
    /// free edges, no face left free. So with the outer boundary restored (the square's span is the
    /// square itself). Asked not to merge there, the disc is left lying free over the square, as every
    /// release up to 0.73.0 left it: two faces, 400 + 25π, the square's sides and the disc's rim free,
    /// the disc named.
    #[test]
    fn a_disc_sewn_into_the_hole_on_its_plane_merges_in() {
        let b = sewn(&disc());
        let a = face_at(&b, Vec3::new(2.0, 2.0, 0.0));
        for outer in [UntrimOuter::Kept, UntrimOuter::Span] {
            let (out, freed) = untrim_noted(&b, a, UntrimHoles::All, outer, true, true).unwrap();
            assert_eq!(out.face_count(), 1, "{outer:?}: one face");
            assert_eq!(inner_loops(&out), 0, "{outer:?}: no hole");
            assert!(rel(measure(&out).unwrap().area, 400.0) < 1e-9, "{outer:?}: {}", measure(&out).unwrap().area);
            assert_eq!(free_edges(&out), 4, "{outer:?}: the square's sides");
            assert!(freed.is_empty(), "{outer:?}: {freed:?}");
        }
        let (out, freed) = untrim_noted(&b, a, UntrimHoles::All, UntrimOuter::Span, true, false).unwrap();
        assert_eq!((out.face_count(), inner_loops(&out), free_edges(&out)), (2, 0, 5), "not merged");
        let area = measure(&out).unwrap().area;
        assert!(rel(area, 400.0 + 25.0 * PI) < 1e-9, "not merged: {area}");
        assert_eq!(freed, vec![1 - a], "not merged: the disc");
        // The hole picked by a point on its edge does the same.
        let (out, _) = untrim_noted(&b, a, UntrimHoles::At(&[Vec3::new(15.0, 10.0, 0.0)]), UntrimOuter::Kept, true, true).unwrap();
        assert_eq!(out.face_count(), 1);
        assert!(rel(measure(&out).unwrap().area, 400.0) < 1e-9);
    }

    /// A tube of radius 5 and height 5 standing on the hole (its bottom edge sewn to the hole's) is
    /// not on the plane: the square is untrimmed (400) and the tube kept, 2π · 5 · 5 = 50π, its
    /// bottom edge free now beside its top: the body's free edges are the square's four sides, the
    /// tube's two rims. The tube is the face named as left free.
    #[test]
    fn a_tube_sewn_into_the_hole_is_left_free_and_named() {
        let tube = crate::extrude_sheet(
            &Plane::XY,
            &[vec![Seg2::Arc { center: Vec2::new(10.0, 10.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }]],
            0.0,
            5.0,
        )
        .unwrap();
        let b = sewn(&tube);
        let a = face_at(&b, Vec3::new(2.0, 2.0, 0.0));
        let wall = face_at(&b, Vec3::new(15.0, 10.0, 2.5));
        assert_ne!(a, wall);
        let (out, freed) = untrim_noted(&b, a, UntrimHoles::All, UntrimOuter::Kept, true, true).unwrap();
        assert_eq!(freed, vec![wall]);
        assert_eq!(out.face_count(), 2);
        assert_eq!(inner_loops(&out), 0);
        let want = 400.0 + 50.0 * PI;
        assert!(rel(measure(&out).unwrap().area, want) < 1e-3, "{} vs {want}", measure(&out).unwrap().area); // (measured on meshes)
        assert_eq!(free_edges(&out), 6);
        // Copied out, nothing is left free: the body is not changed.
        let (alone, freed) = untrim_noted(&b, a, UntrimHoles::All, UntrimOuter::Kept, false, true).unwrap();
        assert!(freed.is_empty() && alone.face_count() == 1);
    }

    /// A half ring (minor radius 3, bent at radius 10) whose two ends are sewn to two holes of a
    /// 40 × 20 plate: with one hole picked, only that hole goes, though the ring is sewn to both.
    /// The plate keeps the other hole (800 − 9π) and the ring its wall (π · 10 · 2π · 3 = 60π²):
    /// 1363.902. Free are the plate's four sides and the ring's end at the hole taken away; with
    /// the outer boundary restored, the hole kept is rebuilt too, so its rim and the ring's end
    /// there are free as well. The ring's face is the one named.
    #[test]
    fn a_tube_sewn_into_two_holes_leaves_the_hole_not_picked() {
        let ring = |x: f64, start: f64, sweep: f64| vec![Seg2::Arc { center: Vec2::new(x, 10.0), radius: 3.0, start, sweep }];
        let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(0.0, 20.0)]);
        // (each hole's circle starts where the ring's seam meets it: x = 7 and x = 33)
        let holes = vec![Loop2 { segs: ring(10.0, PI, -2.0 * PI) }, Loop2 { segs: ring(30.0, 0.0, -2.0 * PI) }];
        let plate = crate::patch_region(&Plane::XY, &Region2 { outer, holes }).unwrap();
        let axis = (Vec2::new(20.0, 0.0), Vec2::new(0.0, 1.0));
        let tube = crate::revolve_sheet(&Plane::XY, &[ring(30.0, 0.0, 2.0 * PI)], axis.0, axis.1, 0.0, PI).unwrap();
        let b = crate::stitch(&[&plate, &tube], 1e-3).unwrap();
        assert!(b.is_surface() && b.face_count() == 2);
        assert_eq!((inner_loops(&b), free_edges(&b)), (2, 4), "the ring is sewn to both holes");
        let a = face_at(&b, Vec3::new(2.0, 2.0, 0.0));
        let ring_wall = 60.0 * PI * PI;
        let want = 800.0 - 9.0 * PI + ring_wall;
        for (outer, free) in [(UntrimOuter::Kept, 5), (UntrimOuter::Span, 7)] {
            let (out, freed) = untrim_noted(&b, a, UntrimHoles::At(&[Vec3::new(10.0, 13.0, 0.0)]), outer, true, true).unwrap();
            assert_eq!(freed, vec![1 - a], "{outer:?}");
            assert_eq!((out.face_count(), inner_loops(&out), free_edges(&out)), (2, 1, free), "{outer:?}");
            let area = measure(&out).unwrap().area;
            assert!(rel(area, want) < 1e-3, "{outer:?}: {area} vs {want}"); // (measured on meshes)
        }
        // Every hole asked for: both go, 800 + 60π².
        let (out, freed) = untrim_noted(&b, a, UntrimHoles::All, UntrimOuter::Kept, true, true).unwrap();
        assert_eq!((freed, inner_loops(&out), free_edges(&out)), (vec![1 - a], 0, 6));
        assert!(rel(measure(&out).unwrap().area, 800.0 + ring_wall) < 1e-3);
    }

    /// The box 20 × 20 × 10, and a circle of diameter 10 round (10, 10).
    fn closed_box() -> (Body, Loop2) {
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]);
        let solid = extrude(&Plane::XY, &[Region2 { outer: square, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
        (solid, Loop2::circle(Vec2::new(10.0, 10.0), 5.0))
    }

    /// The box as a closed surface body, its top split by the circle into the holed square and a
    /// disc on the same plane: a closed sheet has a second region, empty space, and is no solid. The
    /// disc merges into the square: six faces, 2 · 400 + 4 · 200 = 1600 mm², no hole. With the outer
    /// boundary kept the body is as closed as before and no face is named. With it restored the
    /// square is on its own (8 free edges: its sides and what they were sewn to), the four walls
    /// named. Asked not to merge there, the disc is left lying free over it too, as in 0.73.0: seven
    /// faces, 1600 + 25π, one more free edge, and the disc named as well.
    #[test]
    fn a_disc_sewn_into_the_hole_of_a_closed_surface_merges_in() {
        let (solid, circle) = closed_box();
        let top = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]);
        let holed = crate::patch_region(&top, &Region2 { outer: square, holes: vec![circle.clone().reversed()] }).unwrap();
        let disc = crate::patch_region(&top, &Region2 { outer: circle, holes: vec![] }).unwrap();
        let walls = [(0.0, 10.0), (20.0, 10.0), (10.0, 0.0), (10.0, 20.0)].map(|(x, y)| Vec3::new(x, y, 5.0));
        let others = crate::copy_faces(&solid, &[walls.as_slice(), &[Vec3::new(2.0, 2.0, 0.0)]].concat()).unwrap();
        let b = crate::as_surface(&crate::stitch(&[&holed, &disc, &others], 1e-3).unwrap()).unwrap();
        assert_eq!((b.is_surface(), b.face_count(), free_edges(&b)), (true, 7, 0), "a closed surface");
        let a = face_at(&b, Vec3::new(2.0, 2.0, 10.0));
        let mut sides = walls.map(|p| face_at(&b, p)).to_vec();
        sides.sort_unstable();
        for (outer, free, named) in [(UntrimOuter::Kept, 0, vec![]), (UntrimOuter::Span, 8, sides)] {
            let (out, freed) = untrim_noted(&b, a, UntrimHoles::All, outer, true, true).unwrap();
            assert_eq!((out.is_surface(), out.face_count(), inner_loops(&out), free_edges(&out)), (true, 6, 0, free), "{outer:?}");
            assert!(rel(measure(&out).unwrap().area, 1600.0) < 1e-9, "{outer:?}: {}", measure(&out).unwrap().area);
            assert_eq!(freed, named, "{outer:?}");
            if outer == UntrimOuter::Kept {
                assert!(crate::validity(&out).ok(), "{:?}", crate::validity(&out));
            }
        }
        let (out, freed) = untrim_noted(&b, a, UntrimHoles::All, UntrimOuter::Span, true, false).unwrap();
        assert_eq!((out.is_surface(), out.face_count(), inner_loops(&out), free_edges(&out)), (true, 7, 0, 9), "not merged");
        let area = measure(&out).unwrap().area;
        assert!(rel(area, 1600.0 + 25.0 * PI) < 1e-9, "not merged: {area}");
        let mut named = walls.map(|p| face_at(&b, p)).to_vec();
        named.push(face_at(&b, Vec3::new(10.0, 10.0, 10.0)));
        named.sort_unstable();
        assert_eq!(freed, named, "not merged");
    }

    /// The box with a blind hole of diameter 10, 4 deep, as a closed surface body. The hole's wall is
    /// not on the top's plane, and the top made whole would leave it inside with a free edge:
    /// refused with the outer boundary kept (0.73.0 refused it too), saying where the wall is. With
    /// the outer boundary restored it builds as in 0.73.0: eight faces, 2 · 400 + 4 · 200 and the
    /// hole's wall and floor, 2π · 5 · 4 + 25π = 65π: 1804.204 mm². Free are the square's sides, the
    /// box walls' top edges and the hole's rim; the box walls and the hole's wall are named.
    #[test]
    fn a_blind_hole_in_a_closed_surface_is_refused_saying_where_or_left_free() {
        let (solid, circle) = closed_box();
        let pin = extrude(&Plane::XY, &[Region2 { outer: circle, holes: vec![] }], 6.0, 10.0).unwrap().pop().unwrap();
        let b = crate::as_surface(&crate::boolean(&solid, &pin, crate::BoolOp::Cut).unwrap().unwrap()).unwrap();
        assert_eq!((b.is_surface(), b.face_count(), free_edges(&b)), (true, 8, 0), "a closed surface");
        let a = face_at(&b, Vec3::new(2.0, 2.0, 10.0));
        let wall = face_at(&b, Vec3::new(15.0, 10.0, 8.0));
        let refused = untrim_noted(&b, a, UntrimHoles::All, UntrimOuter::Kept, true, true).unwrap_err().to_string();
        let at = crate::text::point_text(face_point(&b, wall).unwrap());
        assert!(refused.contains(&format!("not supported yet: {CLOSED_IN_PLACE}: the face at {at} is sewn into its hole")), "{refused}");
        let (out, freed) = untrim_noted(&b, a, UntrimHoles::All, UntrimOuter::Span, true, true).unwrap();
        assert_eq!((out.face_count(), inner_loops(&out), free_edges(&out)), (8, 0, 9));
        let mut named: Vec<usize> =
            [(0.0, 10.0), (20.0, 10.0), (10.0, 0.0), (10.0, 20.0)].iter().map(|&(x, y)| face_at(&b, Vec3::new(x, y, 5.0))).collect();
        named.push(wall);
        named.sort_unstable();
        assert_eq!(freed, named);
        let want = 1600.0 + 65.0 * PI;
        assert!(rel(measure(&out).unwrap().area, want) < 1e-3, "{} vs {want}", measure(&out).unwrap().area); // (measured on meshes)
    }

    /// Two half discs (y ≥ 10 and y ≤ 10) filling the hole, both on the plane, sewn to the square
    /// and to each other along the diameter: the hole picked by a point on its rim merges both and
    /// the diameter between them, one face of 400 mm² with no inner loop left (no slit), no face
    /// named.
    #[test]
    fn two_half_discs_filling_the_hole_merge_in() {
        let half = |start: f64| {
            let c = Vec2::new(10.0, 10.0);
            let from = Vec2::new(10.0 + 5.0 * (start + PI).det_cos(), 10.0 + 5.0 * (start + PI).det_sin());
            let to = Vec2::new(10.0 + 5.0 * start.det_cos(), 10.0 + 5.0 * start.det_sin());
            let outer = Loop2 { segs: vec![Seg2::Arc { center: c, radius: 5.0, start, sweep: PI }, Seg2::Line { a: from, b: to }] };
            crate::patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap()
        };
        let halves = crate::stitch(&[&half(0.0), &half(PI)], 1e-3).unwrap();
        let b = sewn(&halves);
        let a = face_at(&b, Vec3::new(2.0, 2.0, 0.0));
        let (out, freed) = untrim_noted(&b, a, UntrimHoles::At(&[Vec3::new(10.0, 15.0, 0.0)]), UntrimOuter::Kept, true, true).unwrap();
        assert_eq!(out.face_count(), 1);
        assert_eq!(inner_loops(&out), 0, "no slit left");
        assert!(rel(measure(&out).unwrap().area, 400.0) < 1e-9, "{}", measure(&out).unwrap().area);
        assert!(freed.is_empty(), "{freed:?}");
    }
}
