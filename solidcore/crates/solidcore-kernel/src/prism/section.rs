//! A body's section by a plane as closed regions of the plane's frame.
//!
//! Not upstream: SolidCraft's planar sections, the geometric steps moved into the kernel
//! (docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::profile::{axes, on_seg, to_world, Loop2, Region2, Seg2};
use super::read::{planar_pieces, Run};
use super::section_sides::{bounding_curves, edges_in_plane, Candidate};
use super::sheet::{boundary_in_plane, canonical, planar_face_regions, READ_WORK};
use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::{Failure, Reason, Result, Site, SolidError, OPEN_SECTION};
use crate::eval::Frame;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Vec3, EFF_ZERO};
use crate::query::pull_side::normal_at;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1::regions;
use crate::topology::brep::planar_section::{
    create_planar_section_curves, PlanarSectionOptions, SectionOutputs,
};
use crate::topology::face::p2 as fp2;
use crate::topology::{Brep, FaceId};

const OP: &str = "prism::section::plane_section_regions";

/// The cosine of the angle between a curved face's normal and the plane's from which the face may
/// only touch the plane there. It only says where the two sides of the curve are looked at.
const MAY_TOUCH: f64 = 0.999;

fn refused(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// The refusal of a section whose loop stays open at `at` (in `frame`'s plane):
/// [`IntersectFailure::SectionNotClosed`], sited at `at` in model space, caused by the `Unsupported` it is.
fn open_section(frame: &Frame, at: Point2) -> SolidError {
    Failure::new(OP, Reason::Intersect(IntersectFailure::SectionNotClosed))
        .or_at(Site::point(to_world(frame, at, 0.0)))
        .caused_by(refused(OPEN_SECTION))
        .into_error()
}

/// Whether the curved face `face` of `b` may only touch the plane of normal `n` at `curve`: its
/// own normal at the curve's middle runs nearly along `n`.
fn may_touch(k: &Kernel, b: &mut Brep, face: FaceId, curve: &Curve, n: Vec3) -> Result<bool> {
    let flat = fp2::surface(b, face)?.is_none_or(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
    if flat {
        return Ok(false);
    }
    let iv = curve.natural_interval();
    let middle = curve.evaluate_point(k, iv.min() + (iv.max() - iv.min()) * 0.5)?;
    let normal = normal_at(k, b, face, middle)?;
    Ok(normal.is_some_and(|m| m.dot(n).abs() >= MAY_TOUCH * n.length()))
}

/// `b`'s section by the plane of `frame`, as regions of the frame: the closed set of the plane's
/// points in `b`, less what of it has no area. The section is the kernel's
/// own ([`create_planar_section_curves`], each face's section trimmed to the face) on a scratch copy
/// of `b` (the section takes the B-rep mutably; `b` is not changed and no boolean runs). Each
/// section curve is read exactly ([`planar_pieces`]), the curves are joined end to end (within
/// `tol`) into closed loops, and a loop inside an odd number of others is a hole of the smallest
/// loop holding it.
///
/// A planar face of `b` lying in the plane ([`boundary_in_plane`]) is a part of the section, and
/// so is the material the plane crosses beside it: an edge of the face bounds the section only
/// where there is no material beyond it ([`bounding_curves`]). In the same way an edge of `b` in
/// the plane, or a curve along which a curved face touches the plane, bounds the section only
/// where one of its sides is material, and a single point the plane touches bounds nothing. A
/// section curve given twice (the plane through a blend's tangent seam gives the seam from both
/// faces) is taken once.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for `tol` not positive and finite; `Unsupported` for a section
/// curve not read exactly in the frame, an edge of a face in the plane whose far side is not
/// decided, or a loop whose turning or place is not decided;
/// [`SolidError::Failed`] ([`IntersectFailure::SectionNotClosed`]) for a section that does not close, sited at the
/// point in model space where its loop stays open and caused by the `Unsupported` it is; those of
/// the section and of the read of the faces in the plane.
pub fn plane_section_regions(
    k: &Kernel,
    b: &Brep,
    frame: &Frame,
    tol: f64,
) -> Result<Vec<Region2>> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "tol must be positive and finite",
        });
    }
    let (origin, _, _, n) = axes(frame);
    let unit = n
        .unitize()
        .map_err(|_| refused("a plane without a normal"))?;
    let mut scratch = b.clone_standing_for_self()?;
    let section = create_planar_section_curves(
        k,
        &mut scratch,
        origin,
        unit,
        &PlanarSectionOptions {
            outputs: SectionOutputs {
                curves_3d: true,
                faces: true,
                ..SectionOutputs::default()
            },
            ..PlanarSectionOptions::default()
        },
    )?;
    let curves = section.curves_3d.unwrap_or_default();
    let curve_faces = section.faces.unwrap_or_default();
    // a body without material (a sheet) has no side of a curve to tell from the other
    let mut solid = false;
    for r in regions(b, None)? {
        solid |= b.region(r)?.is_void() == 0;
    }
    let mut touching: Vec<bool> = Vec::new();
    let mut work = READ_WORK;
    let mut runs: Vec<Vec<Seg2>> = Vec::new();
    for (i, curve) in curves.iter().enumerate() {
        // a point the plane touches has no area
        if curve.is_degenerate(k, EFF_ZERO, None)? {
            continue;
        }
        let iv = curve.natural_interval();
        let ends = [
            curve.evaluate_point(k, iv.min())?,
            curve.evaluate_point(k, iv.max())?,
        ];
        let run = Run {
            curve,
            interval: iv,
            forward: true,
            ends,
        };
        let pieces = planar_pieces(k, &run, frame, tol, &mut work, true)
            .ok_or_else(|| refused("a section curve not read exactly in the plane"))?;
        if !pieces.is_empty() {
            runs.push(pieces);
            touching.push(match curve_faces.get(i) {
                Some(&face) if solid => may_touch(k, &mut scratch, face, curve, unit)?,
                _ => false,
            });
        }
    }
    // Where the plane crosses every face at an angle, each curve bounds the section. Where it
    // holds a face or an edge of b, or touches a curved face, the sides of those curves tell.
    let in_plane = planar_face_regions(k, b, frame, tol, |face, normal| {
        Ok(normal.is_some() && boundary_in_plane(k, b, face, frame, tol)?)
    })?
    .regions;
    let edges = if solid {
        edges_in_plane(k, b, frame, tol)?
    } else {
        Vec::new()
    };
    let mut whole: Vec<Region2> = Vec::new();
    if !in_plane.is_empty() || !edges.is_empty() || touching.contains(&true) {
        let candidates: Vec<Candidate> = runs
            .iter()
            .zip(&touching)
            .flat_map(|(run, &in_doubt)| run.iter().map(move |&seg| Candidate { seg, in_doubt }))
            .collect();
        let (bounding, kept) = bounding_curves(
            k,
            (b, &mut scratch),
            frame,
            tol,
            &candidates,
            in_plane,
            &edges,
        )?;
        runs = bounding.into_iter().map(|seg| vec![seg]).collect();
        whole = kept;
    }
    let near = |a: Point2, b: Point2| det::hypot(a.x - b.x, a.y - b.y) <= tol;
    let start = |r: &[Seg2]| r.first().map(|s| s.point_at(0.0));
    let end = |r: &[Seg2]| r.last().map(|s| s.point_at(1.0));
    // The plane touching a curved face along a line (through a fillet's tangent seam) gives that
    // line twice: from the flat face it bounds and from the curved face it touches. The copy
    // adds no area and would leave its loop open; one copy is kept.
    let same_run = |a: &[Seg2], b: &[Seg2]| {
        let (Some(sa), Some(ea), Some(sb), Some(eb)) = (start(a), end(a), start(b), end(b)) else {
            return false;
        };
        ((near(sa, sb) && near(ea, eb)) || (near(sa, eb) && near(ea, sb)))
            && a.iter()
                .all(|s| b.iter().any(|o| on_seg(o, s.point_at(0.5), tol)))
            && b.iter()
                .all(|s| a.iter().any(|o| on_seg(o, s.point_at(0.5), tol)))
    };
    let mut kept: Vec<Vec<Seg2>> = Vec::new();
    for r in runs {
        if !kept.iter().any(|have| same_run(have, &r)) {
            kept.push(r);
        }
    }
    let mut runs = kept;
    // join the curves end to end into closed loops
    let mut loops: Vec<Loop2> = Vec::new();
    while let Some(first) = runs.pop() {
        let begin = start(first.as_slice()).ok_or_else(|| refused("an empty section curve"))?;
        let mut segs = first;
        loop {
            let at = end(segs.as_slice()).ok_or_else(|| refused("an empty section curve"))?;
            if segs.len() > 1 && near(at, begin) {
                break;
            }
            let next = runs.iter().position(|r| {
                start(r.as_slice()).is_some_and(|p| near(p, at))
                    || end(r.as_slice()).is_some_and(|p| near(p, at))
            });
            let Some(i) = next else {
                if near(at, begin) {
                    break;
                }
                return Err(open_section(frame, at));
            };
            // `swap_remove(i)` without a panic path: the last run takes the place of run i
            let Some(last) = runs.pop() else {
                return Err(open_section(frame, at));
            };
            let run = match runs.get_mut(i) {
                Some(slot) => std::mem::replace(slot, last),
                None => last,
            };
            if start(run.as_slice()).is_some_and(|p| near(p, at)) {
                segs.extend(run);
            } else {
                segs.extend(run.iter().rev().map(Seg2::reversed));
            }
        }
        let lp = Loop2 { segs };
        // every loop counter-clockwise; holes are turned once their place is known
        loops.push(match lp.signed_area()?.sign() {
            Some(true) => lp,
            Some(false) => lp.reversed(),
            None => return Err(refused("a section loop whose turning is not decided")),
        });
    }
    let mid = |lp: &Loop2| {
        lp.segs
            .first()
            .map(|s| s.point_at(0.5))
            .ok_or_else(|| refused("an empty loop"))
    };
    let mut holders: Vec<Vec<usize>> = Vec::new();
    for (i, lp) in loops.iter().enumerate() {
        let p = mid(lp)?;
        let mut held_by = Vec::new();
        for (j, other) in loops.iter().enumerate() {
            if i != j
                && other
                    .holds(p)
                    .ok_or_else(|| refused("a section loop whose place is not decided"))?
            {
                held_by.push(j);
            }
        }
        holders.push(held_by);
    }
    let mut regions: Vec<Option<Region2>> = Vec::new();
    for (lp, held_by) in loops.iter().zip(&holders) {
        regions.push((held_by.len() % 2 == 0).then(|| Region2 {
            outer: lp.clone(),
            holes: Vec::new(),
        }));
    }
    for (lp, held_by) in loops.iter().zip(&holders) {
        if held_by.len() % 2 == 0 {
            continue;
        }
        let mut best: Option<(f64, usize)> = None;
        for &j in held_by {
            if let Some(Some(r)) = regions.get(j) {
                let area = r.outer.signed_area()?.value;
                if best.is_none_or(|(a, _)| area < a) {
                    best = Some((area, j));
                }
            }
        }
        let hole = best
            .and_then(|(_, j)| regions.get_mut(j))
            .and_then(Option::as_mut)
            .ok_or_else(|| refused("a hole outside the section's material"))?;
        hole.holes.push(lp.reversed());
    }
    let mut out: Vec<Region2> = regions.into_iter().flatten().collect();
    out.extend(whole);
    canonical(&mut out, tol)?;
    Ok(out)
}
