//! Non-neighbour face breakthrough detection and oriented winding-number region selection
//! for local operations (`Offset Face`, `Draft`) (#32412).
//!
//! A local operation runs unmerged by default, stitching only the edges its faces already
//! share. When a moved face (such as a growing spherical pocket or closed cavity) breaks
//! out through the interior of a non-neighbour face without crossing any loop edge, the
//! unmerged stitch leaves that wall closed and the body self-intersecting. Detecting a
//! transversal interior crossing lets the executive merge the offset sheets and select the
//! solid's material regions by their exact oriented winding number `W(R) > 0` from the
//! infinite region (`W = 0`).

use std::collections::{BTreeMap, BTreeSet};

use crate::error::{ignored, EntityRef, Result};
use crate::geom::attribute::{ids, Attribute, Behavior};
use crate::geom::extent3d::Extent3d;
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::PI;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::api_queries::{face_bounding_box, face_classify_uv};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p1 as bp1;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face_p2;
use crate::topology::{Brep, FaceId, RegionId};

use super::p1::OffsetExecutive;
use super::p2::OffsetNotifications;

/// Whether any moved face in `exec.offset_brep()` transversally crosses the interior of a
/// non-edge-adjacent face of the offset.
///
/// # Errors
/// Propagates cancellation, unported dependencies, and unexpected topology read errors.
pub(super) fn moved_breaks_through_non_neighbour(
    exec: &mut OffsetExecutive,
    kernel: &mut Kernel,
    original: &Brep,
) -> Result<bool> {
    if exec.moved_faces.is_empty() {
        return Ok(false);
    }
    let Some(mut built) = exec.take_offset_brep() else {
        return Ok(false);
    };
    let check = detect_breakthrough(exec, kernel, original, &mut built);
    exec.set_offset_brep(built);
    check
}

fn detect_breakthrough(
    exec: &OffsetExecutive,
    kernel: &mut Kernel,
    original: &Brep,
    built: &mut Brep,
) -> Result<bool> {
    let mut orig_of: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
    let mut moved_offset: BTreeSet<FaceId> = BTreeSet::new();
    for orig_fu in exec.faceuse_to_faces.all_firsts() {
        let Some(orig_face) = original.faceuse(orig_fu)?.face else {
            continue;
        };
        let is_moved = exec.moved_faces.contains(&orig_face);
        for off_face in exec.faceuse_to_faces.seconds(orig_fu) {
            orig_of.entry(off_face).or_default().push(orig_face);
            if is_moved {
                moved_offset.insert(off_face);
            }
        }
    }
    if moved_offset.is_empty() {
        return Ok(false);
    }

    // Two original faces are edge-adjacent if they share any edge in `original`.
    let mut adjacent: BTreeSet<(FaceId, FaceId)> = BTreeSet::new();
    for e in bp1::edges(original, None)? {
        let mut incident: Vec<FaceId> = Vec::new();
        for u in edge::edgeuses(original, e, None, None)? {
            if let Some(f) = eu::face(original, u)? {
                if !incident.contains(&f) {
                    incident.push(f);
                }
            }
        }
        for (i, &a) in incident.iter().enumerate() {
            for &b in incident.iter().skip(i + 1) {
                adjacent.insert((a, b));
                adjacent.insert((b, a));
            }
        }
    }

    let all_built = bp1::faces(built, None)?;
    let mut bboxes: BTreeMap<FaceId, Extent3d> = BTreeMap::new();
    for &f in &all_built {
        if let Some(bx) = ignored(face_bounding_box(kernel, built, f, false))? {
            bboxes.insert(f, bx);
        }
    }

    let tol = original.tolerance().max(built.tolerance());
    for &m in &moved_offset {
        let Some(bm) = bboxes.get(&m) else { continue };
        let orig_ms = orig_of.get(&m).map_or(&[][..], Vec::as_slice);
        for &u in &all_built {
            if u == m || (moved_offset.contains(&u) && u < m) {
                continue;
            }
            let orig_us = orig_of.get(&u).map_or(&[][..], Vec::as_slice);
            let is_neighbour = orig_ms.iter().any(|&om| {
                orig_us
                    .iter()
                    .any(|&ou| om == ou || adjacent.contains(&(om, ou)))
            });
            if is_neighbour {
                continue;
            }
            let Some(bu) = bboxes.get(&u) else { continue };
            if !boxes_overlap(bm, bu, tol) {
                continue;
            }
            if faces_cross_transversally_inside(kernel, built, m, u, tol)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn boxes_overlap(a: &Extent3d, b: &Extent3d, tol: f64) -> bool {
    let (amin, amax) = (a.min(), a.max());
    let (bmin, bmax) = (b.min(), b.max());
    let valid = |lo: crate::math::Point3, hi: crate::math::Point3| {
        lo.x.is_finite()
            && lo.y.is_finite()
            && lo.z.is_finite()
            && hi.x.is_finite()
            && hi.y.is_finite()
            && hi.z.is_finite()
            && lo.x <= hi.x
            && lo.y <= hi.y
            && lo.z <= hi.z
    };
    valid(amin, amax)
        && valid(bmin, bmax)
        && amin.x <= bmax.x + tol
        && bmin.x <= amax.x + tol
        && amin.y <= bmax.y + tol
        && bmin.y <= amax.y + tol
        && amin.z <= bmax.z + tol
        && bmin.z <= amax.z + tol
}

fn faces_cross_transversally_inside(
    kernel: &Kernel,
    built: &mut Brep,
    m: FaceId,
    u: FaceId,
    tol: f64,
) -> Result<bool> {
    let (s1, dom1) = {
        let f = built.face(m)?;
        let Some(s) = f.surface.as_ref() else {
            return Ok(false);
        };
        (s.clone(), f.uv_domain)
    };
    let (s2, dom2) = {
        let f = built.face(u)?;
        let Some(s) = f.surface.as_ref() else {
            return Ok(false);
        };
        (s.clone(), f.uv_domain)
    };
    let angle_tol = 20.0 * PI / 180.0;
    let Some(ssi) = ignored(s1.global_surface_intersect(
        kernel,
        &dom1,
        &s2,
        &dom2,
        [false, false],
        Some(tol),
        Some(angle_tol),
    ))?
    else {
        return Ok(false);
    };

    for (idx, curve) in ssi.curves_3d.iter().enumerate() {
        let ivl = curve.natural_interval();
        let mut prev = None;
        let mut approx_len = 0.0;
        let mut pts_ok = true;
        for step in 0..=4u8 {
            let t = ivl.evaluate(f64::from(step) / 4.0);
            let Some(p) = ignored(curve.evaluate_point(kernel, t))? else {
                pts_ok = false;
                break;
            };
            if let Some(q) = prev {
                approx_len += p.distance(q);
            }
            prev = Some(p);
        }
        if !pts_ok || !approx_len.is_finite() || approx_len <= 2.0 * tol {
            continue;
        }
        let uv_c1 = ssi.surface1_uv_curves.get(idx).and_then(Option::as_ref);
        let uv_c2 = ssi.surface2_uv_curves.get(idx).and_then(Option::as_ref);
        // Non-cardinal fractions avoid landing directly on a periodic sphere/cylinder seam.
        for frac in [0.17_f64, 0.37, 0.61, 0.83] {
            let t = ivl.evaluate(frac);
            let Some(p3) = ignored(curve.evaluate_point(kernel, t))? else {
                continue;
            };
            let Some(uv1) = curve_uv(kernel, uv_c1, &s1, &dom1, t, p3)? else {
                continue;
            };
            let Some(uv2) = curve_uv(kernel, uv_c2, &s2, &dom2, t, p3)? else {
                continue;
            };
            let (Some(n1), Some(n2)) = (
                ignored(s1.evaluate_normal(kernel, uv1, Side::Left, Side::Left))?,
                ignored(s2.evaluate_normal(kernel, uv2, Side::Left, Side::Left))?,
            ) else {
                continue;
            };
            if n1.cross(n2).length() <= 1.0e-3 {
                continue;
            }
            let c1 = ignored(face_classify_uv(kernel, built, m, uv1))?;
            if c1 != Some(PointClassType::Face) {
                continue;
            }
            let c2 = ignored(face_classify_uv(kernel, built, u, uv2))?;
            if c2 == Some(PointClassType::Face) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn curve_uv(
    kernel: &Kernel,
    uv_curve: Option<&crate::curve::curve::Curve>,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    t: f64,
    p3: crate::math::Point3,
) -> Result<Option<Point2>> {
    if let Some(c) = uv_curve {
        if let Some(p) = ignored(c.evaluate_point(kernel, t))? {
            return Ok(Some(Point2::new(p.x, p.y)));
        }
    }
    let Some(dropped) =
        ignored(surface.drop_point::<NoObject>(kernel, p3, domain, &DropPointOptions::default()))?
    else {
        return Ok(None);
    };
    Ok(dropped.success.then_some(dropped.result_uv))
}

/// Tags every live offset face in `notifications.attributes` with the void-side
/// [`OrientType`] of its source face use in `original` (`+1` for `Same`, `-1` for
/// `Opposite`) using `Behavior::Copy`, so every split piece produced by `PiecewiseMerge`
/// inherits it.
pub(super) fn mark_void_side_orientations(
    exec: &OffsetExecutive,
    original: &Brep,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let Some(offset) = exec.offset_brep() else {
        return Ok(());
    };
    clear_void_side_orientations(offset, notifications)?;
    let live: BTreeSet<FaceId> = offset.face_list().iter().copied().collect();
    let mut marked: BTreeSet<FaceId> = BTreeSet::new();
    for orig_fu in exec.faceuse_to_faces.all_firsts() {
        let orient = eu::faceuse_orientation(original, orig_fu)?;
        let value = if orient == OrientType::Same { 1 } else { -1 };
        for off_face in exec.faceuse_to_faces.seconds(orig_fu) {
            if live.contains(&off_face) && marked.insert(off_face) {
                let key = (notifications.result_key_of)(EntityRef::Face(off_face)).key;
                let attr = Attribute::long(ids::OFFSET_VOID_ORIENT, value, Behavior::Copy);
                let handle = notifications.attributes.insert(attr)?;
                notifications.attributes.add_attribute(key, handle)?;
            }
        }
    }
    Ok(())
}

/// Removes all temporary [`ids::OFFSET_VOID_ORIENT`] attributes from the live faces of `brep` in
/// `notifications.attributes`.
pub(super) fn clear_void_side_orientations(
    brep: &Brep,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    for &f in brep.face_list() {
        let key = (notifications.result_key_of)(EntityRef::Face(f)).key;
        while let Some(h) = notifications
            .attributes
            .find_attribute(key, ids::OFFSET_VOID_ORIENT)
        {
            notifications.attributes.remove_attribute(key, h, false)?;
        }
    }
    Ok(())
}

/// Computes the exact integer winding number `W(R)` of every region of `result` from
/// `infinite_region` (`W = 0`) using each face's carried [`ids::OFFSET_VOID_ORIENT`] tag, and
/// returns the regions with `W(R) > 0` (material). Returns `Ok(None)` if any face lacks
/// its tag, bounds one region on both sides, or gives conflicting winding numbers.
pub(super) fn material_regions_by_winding(
    result: &Brep,
    notifications: &OffsetNotifications<'_>,
) -> Result<Option<Vec<RegionId>>> {
    let Some(infinite) = result.infinite_region() else {
        return Ok(None);
    };
    let mut edges: BTreeMap<RegionId, Vec<(RegionId, i32)>> = BTreeMap::new();
    for f in bp1::faces(result, None)? {
        let key = (notifications.result_key_of)(EntityRef::Face(f)).key;
        let Some(handle) = notifications
            .attributes
            .find_attribute(key, ids::OFFSET_VOID_ORIENT)
        else {
            return Ok(None);
        };
        let Some(val) = notifications
            .attributes
            .get(handle)
            .and_then(Attribute::long_value)
        else {
            return Ok(None);
        };
        let void_orient = if val > 0 {
            OrientType::Same
        } else {
            OrientType::Opposite
        };
        let (Some(fu_a), Some(fu_b)) = face_p2::faceuses(result, f)? else {
            return Ok(None);
        };
        let (Some(sh_a), Some(sh_b)) = (result.faceuse(fu_a)?.shell, result.faceuse(fu_b)?.shell)
        else {
            return Ok(None);
        };
        let (Some(r_a), Some(r_b)) = (result.shell(sh_a)?.region, result.shell(sh_b)?.region)
        else {
            return Ok(None);
        };
        if r_a == r_b {
            return Ok(None);
        }
        let a_void = result.faceuse(fu_a)?.orientation == void_orient;
        let b_void = result.faceuse(fu_b)?.orientation == void_orient;
        let (r_void, r_mat) = match (a_void, b_void) {
            (true, false) => (r_a, r_b),
            (false, true) => (r_b, r_a),
            _ => return Ok(None),
        };
        edges.entry(r_void).or_default().push((r_mat, 1));
        edges.entry(r_mat).or_default().push((r_void, -1));
    }

    let mut winding: BTreeMap<RegionId, i32> = BTreeMap::from([(infinite, 0)]);
    let mut stack = vec![infinite];
    while let Some(r) = stack.pop() {
        let Some(&w) = winding.get(&r) else { continue };
        for &(next, delta) in edges.get(&r).map_or(&[][..], Vec::as_slice) {
            let want = w + delta;
            match winding.get(&next) {
                Some(&seen) if seen != want => return Ok(None),
                Some(_) => {}
                None => {
                    winding.insert(next, want);
                    stack.push(next);
                }
            }
        }
    }

    let kept: Vec<RegionId> = winding
        .into_iter()
        .filter(|&(_, w)| w > 0)
        .map(|(r, _)| r)
        .collect();
    Ok(Some(kept))
}
