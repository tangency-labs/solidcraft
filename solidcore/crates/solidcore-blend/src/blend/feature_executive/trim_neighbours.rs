//! Whole-neighbour reconstruction for single-loop `ExtendSurface` defeaturing when one or more
//! faces bordering the removed feature shrink (for example, an oblique face flared out by a
//! concave root round).
//!
//! Standard `ext_surface_rebuild` subtracts each neighbour face from its extended surface
//! (`manifold_xor(extended, face)`), which punches a hole out of any shrinking neighbour so
//! adjacent extended faces leak through it and the overhanging flare on the base is never
//! trimmed away. Merging each neighbour's full extended surface with its original face
//! (`piecewise_merge`), merging the neighbours together, peeling faces with lamina edges off the
//! untouched outer rim, and stitching the surviving neighbour shell back onto the untouched base
//! handles both growing and shrinking neighbours in one pass without splitting untouched base
//! faces.

use super::{
    bp1, copy_faces_carrying, edge_curves, extension_distance, face_edges, manifold_xor, new_brep,
    on_loop_curve, piecewise_merge, point_in_face, remove_faces, stitch_and_orient, Feature,
    RebuildBrepType,
};
use crate::error::{EntityRef, Result};
use crate::geom::tol::{self, SmallTopoType};
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume_default;
use crate::query::api_queries::brep_is_manifold_solid;
use crate::surface::extend::Continuity;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::plane::Plane;
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;
use crate::topology::brep::validation::assert_valid;
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, Brep, EdgeId, FaceId};
use std::collections::BTreeSet;

/// Try to remove `feature` from `base` (which must be in its pre-partition state) by rebuilding
/// the faces bordering its single `ExtendSurface` loop from their extended surfaces and trimming
/// both growing and shrinking neighbours together.
///
/// Returns `Ok(true)` and replaces `*base` only when the rebuilt body is a valid, positive-volume
/// closed manifold solid; returns `Ok(false)` (leaving `base` unchanged) otherwise.
pub(super) fn try_remove(
    k: &mut Kernel,
    base: &mut Brep,
    feature_faces: &[FaceId],
    feature: &mut Feature,
) -> Result<bool> {
    let [the_loop] = feature.loops.as_slice() else {
        return Ok(false);
    };
    if the_loop.base_rb_type != RebuildBrepType::ExtendSurface || feature_faces.is_empty() {
        return Ok(false);
    }

    let loop_edges = the_loop.base_edges.clone();
    if loop_edges.is_empty() {
        return Ok(false);
    }

    let feature_set: BTreeSet<FaceId> = feature_faces.iter().copied().collect();
    let mut neighbours: Vec<FaceId> = Vec::new();
    for &e in &loop_edges {
        for f in edge::faces(base, e, None)? {
            if !feature_set.contains(&f) && !neighbours.contains(&f) {
                neighbours.push(f);
            }
        }
    }
    if neighbours.len() < 2 {
        return Ok(false);
    }

    // Only apply when every neighbour meets the feature loop on its outer loop (an inner-loop
    // hole is already handled by standard `ext_surface_rebuild`).
    for &n in &neighbours {
        let outer = face_edges(base, n, true)?;
        if !loop_edges.iter().any(|e| outer.contains(e)) {
            return Ok(false);
        }
    }

    let neighbour_set: BTreeSet<FaceId> = neighbours.iter().copied().collect();
    let all_faces = bp1::faces(base, None)?;
    let keep_faces: Vec<FaceId> = all_faces
        .iter()
        .copied()
        .filter(|f| !feature_set.contains(f) && !neighbour_set.contains(f))
        .collect();
    if keep_faces.is_empty() {
        return Ok(false);
    }

    // Outer rim edges: edges between `keep_faces` and `neighbours`. These never change and anchor
    // the rebuilt neighbour shell back onto the untouched part of the base.
    let mut rim_edges: Vec<EdgeId> = Vec::new();
    for &n in &neighbours {
        for e in face_edges(base, n, false)? {
            let ef = edge::faces(base, e, None)?;
            let touches_keep = ef
                .iter()
                .any(|f| !feature_set.contains(f) && !neighbour_set.contains(f));
            if touches_keep && !rim_edges.contains(&e) {
                rim_edges.push(e);
            }
        }
    }
    if rim_edges.is_empty() {
        return Ok(false);
    }

    let tol = tol::brep_zone_tol_3d(k, base, SmallTopoType::default());
    let rim_curves = edge_curves(base, &rim_edges)?;
    let loop_curves = edge_curves(base, &loop_edges)?;
    let ext = extension_distance(k, base, &loop_edges, the_loop.base_ext_dist);

    // 1. Build each neighbour's extended surface carrying all of the neighbour's copyable
    //    attributes, then merge all neighbour sheets together in one `piecewise_merge`.
    //    - Planar neighbours extend on all four sides and are partitioned into their original face
    //      plus its disjoint exterior (`manifold_xor(extended, original)`) so every outer rim edge
    //      is imprinted without touching `keep_faces`.
    //    - Ruled curved neighbours (such as a cylindrical root round mitred against the removed
    //      round) extend only along their linear ruling direction so their curved rails stay exact
    //      and unsplit; non-ruled curved neighbours decline cleanly.
    let mut temp_patch = new_brep(k)?;
    crate::topology::brep::p2::set_tolerance(k, &mut temp_patch, tol, true, true)?;
    for &n in &neighbours {
        let Some(surface) = base.face(n)?.surface.clone() else {
            return Ok(false);
        };
        let Some((sides, split_original)) = extension_sides(k, &surface)? else {
            return Ok(false);
        };
        let new_surf = match surface.extended_sides(k, sides, Continuity::Tangent, ext) {
            Ok(e) => e.surface,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };

        let mut ext_face_brep = new_brep(k)?;
        crate::topology::brep::p2::set_tolerance(k, &mut ext_face_brep, tol, true, true)?;
        ext_face_brep.set_editing_enabled(true);
        let new_face = match crate::blend::fillet_executive::api::create_face_from_surface(
            k,
            &mut ext_face_brep,
            &new_surf,
        ) {
            Ok(f) => f,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
        copy_copyable_attributes(
            base,
            EntityRef::Face(n),
            &mut ext_face_brep,
            EntityRef::Face(new_face),
        )?;

        if split_original {
            let mut remove_brep = new_brep(k)?;
            crate::topology::brep::p2::set_tolerance(k, &mut remove_brep, tol, true, true)?;
            if copy_faces_carrying(k, base, &[n], &mut remove_brep, true).is_err() {
                return Ok(false);
            }
            let mut ext_ring = match manifold_xor(k, ext_face_brep, remove_brep) {
                Ok(b) => b,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(false),
            };
            let ring_faces = bp1::faces(&ext_ring, None)?;
            if copy_faces_carrying(k, &mut ext_ring, &ring_faces, &mut temp_patch, true).is_err() {
                return Ok(false);
            }
            if copy_faces_carrying(k, base, &[n], &mut temp_patch, true).is_err() {
                return Ok(false);
            }
        } else if copy_faces_carrying(k, &mut ext_face_brep, &[new_face], &mut temp_patch, true)
            .is_err()
        {
            return Ok(false);
        }
    }

    let empty = new_brep(k)?;
    let (mut merged_neighbours, _, stat) = piecewise_merge(k, empty, temp_patch, tol)?;
    if let Err(e) = stat {
        if e.is_unported_or_cancelled() {
            return Err(e);
        }
        return Ok(false);
    }
    let _ = stitch_and_orient(k, &mut merged_neighbours);
    merged_neighbours.refresh_cached_topology();

    // 2. Drop extension pieces that neither border the feature loop nor belong to any original
    //    neighbour face (for example, an extended base plane capping the interior footprint of a
    //    gusset), then iteratively peel faces that carry a lamina edge not lying on the untouched
    //    outer rim. Pass 1 removes the outer extension sheets; subsequent passes remove any
    //    shrinking overhanging flares whose feature-loop edges are now exposed as lamina edges.
    merged_neighbours.set_editing_enabled(true);
    {
        let mut extraneous = Vec::new();
        for f in bp1::faces(&merged_neighbours, None)? {
            let mut touches_loop = false;
            for e in face_edges(&merged_neighbours, f, false)? {
                if on_loop_curve(k, &merged_neighbours, e, &loop_curves, tol)? {
                    touches_loop = true;
                    break;
                }
            }
            if touches_loop {
                continue;
            }
            let in_original =
                match crate::topology::face::p2::points_in_face(k, &mut merged_neighbours, f, 1) {
                    Ok(pts) => {
                        if let (Some(&uv), Some(&pt)) = (pts.uv.first(), pts.pv.first()) {
                            let mut found = false;
                            for &n in &neighbours {
                                if point_in_face(k, base, n, pt, tol, uv)? {
                                    found = true;
                                    break;
                                }
                            }
                            found
                        } else {
                            false
                        }
                    }
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => false,
                };
            if !in_original {
                extraneous.push(f);
            }
        }
        if !extraneous.is_empty() {
            if let Err(e) = remove_faces(k, &mut merged_neighbours, &extraneous) {
                if e.is_unported_or_cancelled() {
                    return Err(e);
                }
                return Ok(false);
            }
            merged_neighbours.refresh_cached_topology();
        }
    }
    loop {
        let current = bp1::faces(&merged_neighbours, None)?;
        let mut to_peel = Vec::new();
        for &f in &current {
            let mut exposed = false;
            for e in face_edges(&merged_neighbours, f, false)? {
                if edge_is_lamina(&merged_neighbours, e)?
                    && !on_loop_curve(k, &merged_neighbours, e, &rim_curves, tol)?
                {
                    exposed = true;
                    break;
                }
            }
            if exposed {
                to_peel.push(f);
            }
        }
        if to_peel.is_empty() {
            break;
        }
        if let Err(e) = remove_faces(k, &mut merged_neighbours, &to_peel) {
            if e.is_unported_or_cancelled() {
                return Err(e);
            }
            return Ok(false);
        }
        merged_neighbours.refresh_cached_topology();
        if bp1::faces(&merged_neighbours, None)?.len() >= current.len() {
            return Ok(false);
        }
    }

    let kept_neighbour_faces = bp1::faces(&merged_neighbours, None)?;
    if kept_neighbour_faces.is_empty() {
        return Ok(false);
    }

    // Every non-rim edge inside the rebuilt neighbour shell must be manifold (2 faces).
    for e in bp1::edges(&merged_neighbours, None)? {
        let ef = edge::faces(&merged_neighbours, e, None)?;
        if ef.len() > 2 {
            return Ok(false);
        }
    }

    // Coalesce internal redundant edges between coplanar/same-surface pieces of the same
    // neighbour (for example, old feature-loop seams or split lines where an extended face
    // crossed a neighbour) before stitching onto the untouched base.
    if let Err(e) = crate::topology::brep::p5::remove_topological_edges_and_vertices(
        k,
        &mut merged_neighbours,
        None,
        None,
    ) {
        if e.is_unported_or_cancelled() {
            return Err(e);
        }
    }
    merged_neighbours.refresh_cached_topology();
    let kept_neighbour_faces = bp1::faces(&merged_neighbours, None)?;
    if kept_neighbour_faces.is_empty() {
        return Ok(false);
    }

    // 3. Copy the untouched base faces (`keep_faces`) and the rebuilt neighbour shell into a
    //    candidate B-rep, stitch and orient, shrink surfaces, and validate thoroughly.
    let mut candidate = new_brep(k)?;
    crate::topology::brep::p2::set_tolerance(k, &mut candidate, tol, true, true)?;
    candidate.set_editing_enabled(true);
    if let Err(e) = copy_faces_carrying(k, base, &keep_faces, &mut candidate, true) {
        if e.is_unported_or_cancelled() {
            return Err(e);
        }
        return Ok(false);
    }
    if let Err(e) = copy_faces_carrying(
        k,
        &mut merged_neighbours,
        &kept_neighbour_faces,
        &mut candidate,
        true,
    ) {
        if e.is_unported_or_cancelled() {
            return Err(e);
        }
        return Ok(false);
    }

    if let Err(e) = stitch_and_orient(k, &mut candidate) {
        if e.is_unported_or_cancelled() {
            return Err(e);
        }
        return Ok(false);
    }
    candidate.refresh_cached_topology();
    if let Err(e) = crate::topology::brep::p4::shrink_geometry(k, &mut candidate) {
        if e.is_unported_or_cancelled() {
            return Err(e);
        }
    }
    candidate.refresh_cached_topology();

    if !brep_is_manifold_solid(&candidate)? {
        return Ok(false);
    }
    let valid = {
        let naming = candidate.naming();
        let recorded = candidate.geometry_owner_keys().clone();
        let keys =
            |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
        assert_valid(k, &mut candidate, None, 2, true, &keys)?
    };
    if !valid {
        return Ok(false);
    }
    match brep_volume_default(k, &mut candidate, tol.max(1e-6)) {
        Ok(v) if v.is_finite() && v > 0.0 => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(_) | Err(_) => return Ok(false),
    }

    candidate.set_editing_enabled(base.editing_enabled());
    *base = candidate;
    feature.is_partitioned = true;
    feature.base_rebuilt = true;
    feature.base_was_applied = true;
    feature.can_restore = false;
    Ok(true)
}

fn extension_sides(k: &Kernel, surface: &Surface) -> Result<Option<(&'static [BoxSide], bool)>> {
    if surface.is_kind_of(Plane::TYPE)? {
        return Ok(Some((&BoxSide::ALL, true)));
    }
    let Some(support) = AnalyticSupport::of(surface) else {
        return Ok(None);
    };
    if !matches!(support.implicit(), Implicit::Cone { .. }) {
        return Ok(None);
    }
    let dom = surface.natural_uv_domain_with_nurb(k)?;
    let (u0, um, u1) = (dom.min().x, 0.5 * (dom.min().x + dom.max().x), dom.max().x);
    let (v0, vm, v1) = (dom.min().y, 0.5 * (dom.min().y + dom.max().y), dom.max().y);
    let pu0 = surface.evaluate_point(k, Point2::new(u0, vm))?;
    let pum = surface.evaluate_point(k, Point2::new(um, vm))?;
    let pu1 = surface.evaluate_point(k, Point2::new(u1, vm))?;
    let pv0 = surface.evaluate_point(k, Point2::new(um, v0))?;
    let pv1 = surface.evaluate_point(k, Point2::new(um, v1))?;
    let bend_u = ((pu0 + pu1) * 0.5).distance(pum);
    let bend_v = ((pv0 + pv1) * 0.5).distance(pum);
    if !bend_u.is_finite() || !bend_v.is_finite() {
        return Ok(None);
    }
    if bend_v > 0.0 && bend_u < bend_v * 1e-6 {
        Ok(Some((&[BoxSide::UMin, BoxSide::UMax], false)))
    } else if bend_u > 0.0 && bend_v < bend_u * 1e-6 {
        Ok(Some((&[BoxSide::VMin, BoxSide::VMax], false)))
    } else {
        Ok(None)
    }
}

fn copy_copyable_attributes(
    src: &Brep,
    from: EntityRef,
    dst: &mut Brep,
    to: EntityRef,
) -> Result<()> {
    for (_, attr) in src.entity_attributes(from) {
        if attr.behavior().is_copy() {
            dst.add_attribute(to, attr.make_copy())?;
        }
    }
    Ok(())
}
