//! Whole-neighbour reconstruction for single-loop `ExtendSurface` defeaturing when one or more
//! faces bordering the removed feature shrink (for example, an oblique face flared out by a
//! concave root round).
//!
//! Standard `ext_surface_rebuild` subtracts each neighbour face from its extended surface
//! (`manifold_xor(extended, face)`), which punches a hole out of any shrinking neighbour so
//! adjacent extended faces leak through it and the overhanging flare on the base is never
//! trimmed away. [`has_shrinking_neighbour`] detects that geometric condition upfront (an exact
//! 3-plane corner of three planar neighbours lying strictly inside a shared side edge incident to
//! the feature loop), so [`remove`] is selected directly from the geometry instead of falling back
//! after patch failure. Where the corner lies past that edge's end on the loop, in a face's
//! material, [`remove`] is tried first and the patch builder after it ([`Shrinks`]). Merging each neighbour's full extended surface with its original face
//! (`piecewise_merge`), merging the neighbours together, peeling faces with lamina edges off the
//! untouched outer rim, and stitching the surviving neighbour shell back onto the untouched base
//! handles both growing and shrinking neighbours in one pass without splitting untouched base
//! faces.
//!
//! A ring of rounds between two loops, all the way round a wall's foot, can do the same: on a
//! curved floor the rounds along two sides of the wall end at other heights, and one wall runs on
//! past the corner beside the higher round ([`ring_has_shrinking_neighbour`]). There the floor
//! meets the ring on an inner loop, and what is inside that loop is added to it, in place of an
//! extension.

use super::{
    bp1, copy_faces_carrying, copy_filled_loop, edge_curves, extension_distance, face_edges,
    manifold_xor, new_brep, on_loop_curve, piecewise_merge, point_in_face, remove_faces,
    stitch_and_orient, Feature, RebuildBrepType,
};
use crate::error::{EntityRef, Result};
use crate::geom::tol::{self, SmallTopoType};
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume_default;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::brep_is_manifold_solid;
use crate::surface::extend::Continuity;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::plane::Plane;
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;
use crate::topology::brep::validation::assert_valid;
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};
use solidcore_kernel::sort::CollectBTree as _;
use std::collections::{BTreeMap, BTreeSet};

/// Whether a planar neighbour of a feature must shrink when it is removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shrinks {
    /// None is seen to.
    No,
    /// The neighbours meet inside a side edge: only [`remove`] can cut the face back.
    InsideEdge,
    /// Their planes meet past a side edge's end, in a face's material. Another neighbour may
    /// close the gap before they do, so the patches are still tried where [`remove`] fails.
    PastEnd,
}

/// Decide from the pre-partition geometry whether `feature` is a single-loop `ExtendSurface`
/// feature whose removal must shrink at least one planar neighbour face.
///
/// A planar neighbour `p3` must shrink when two planar neighbours `(p1, p3)` share a side edge
/// `e_side` incident to a vertex of `feature`'s loop and a third planar neighbour `p2` meets them
/// at an exact 3-plane corner `C = plane(p1) ∩ plane(p2) ∩ plane(p3)` lying strictly in the
/// interior of `e_side` (away from both endpoints by more than tolerance). It must also shrink
/// where that corner lies on `e_side`'s line past its end on the loop and the line runs on from
/// there through `p1`'s material, as the end walls of a groove do when its floor is taken out
/// and its sides meet below it. Every neighbour must also border the feature on its outer loop
/// and have a supported planar or ruled conical surface.
pub(super) fn has_shrinking_neighbour(
    k: &mut Kernel,
    base: &mut Brep,
    feature: &Feature,
) -> Result<Shrinks> {
    let [the_loop] = feature.loops.as_slice() else {
        return Ok(Shrinks::No);
    };
    if the_loop.base_rb_type != RebuildBrepType::ExtendSurface
        || feature.faces.is_empty()
        || the_loop.base_edges.is_empty()
    {
        return Ok(Shrinks::No);
    }

    let feature_set: BTreeSet<FaceId> = feature.faces.iter().copied().collect_btree_set();
    let loop_set: BTreeSet<EdgeId> = the_loop.base_edges.iter().copied().collect_btree_set();
    let mut neighbours: Vec<FaceId> = Vec::new();
    let mut loop_verts: BTreeSet<VertexId> = BTreeSet::new();
    for &e in &the_loop.base_edges {
        for f in edge::faces(base, e, None)? {
            if !feature_set.contains(&f) && !neighbours.contains(&f) {
                neighbours.push(f);
            }
        }
        let (va, vb) = edge::start_end_vertices(base, e)?;
        if let Some(v) = va {
            loop_verts.insert(v);
        }
        if let Some(v) = vb {
            loop_verts.insert(v);
        }
    }
    if neighbours.len() < 3 {
        return Ok(Shrinks::No);
    }

    let mut planar: Vec<(FaceId, Vec3, f64)> = Vec::new();
    for &n in &neighbours {
        let outer = face_edges(base, n, true)?;
        if !the_loop.base_edges.iter().any(|e| outer.contains(e)) {
            return Ok(Shrinks::No);
        }
        let Some(surface) = base.face(n)?.surface.as_ref() else {
            return Ok(Shrinks::No);
        };
        if extension_sides(k, surface)?.is_none() {
            return Ok(Shrinks::No);
        }
        if let Some(AnalyticSupport::Plane { placement, .. }) = AnalyticSupport::of(surface) {
            let normal = placement.z_axis();
            let offset = normal.dot(placement.origin());
            if normal.x.is_finite()
                && normal.y.is_finite()
                && normal.z.is_finite()
                && offset.is_finite()
            {
                planar.push((n, normal, offset));
            }
        }
    }
    if planar.len() < 3 {
        return Ok(Shrinks::No);
    }

    let tol = tol::brep_zone_tol_3d(k, base, SmallTopoType::default());
    let margin = tol.max(1e-5);
    let planar_set: BTreeSet<FaceId> = planar.iter().map(|&(f, _, _)| f).collect_btree_set();

    let mut past_end = false;
    for &(p1, n1, d1) in &planar {
        for e_side in face_edges(base, p1, false)? {
            if loop_set.contains(&e_side) {
                continue;
            }
            let (Some(va), Some(vb)) = edge::start_end_vertices(base, e_side)? else {
                continue;
            };
            if !loop_verts.contains(&va) && !loop_verts.contains(&vb) {
                continue;
            }
            let ef = edge::faces(base, e_side, None)?;
            let Some(&p3) = ef.iter().find(|&&f| f != p1 && planar_set.contains(&f)) else {
                continue;
            };
            let Some(&(_, n3, d3)) = planar.iter().find(|&&(f, _, _)| f == p3) else {
                continue;
            };
            let pa = base.vertex(va)?.point;
            let pb = base.vertex(vb)?.point;
            let seg = pb - pa;
            let len = seg.length();
            if !len.is_finite() || len <= 2.0 * margin {
                continue;
            }
            for &(p2, n2, d2) in &planar {
                if p2 == p1 || p2 == p3 {
                    continue;
                }
                let n2xn3 = n2.cross(n3);
                let det = n1.dot(n2xn3);
                if !det.is_finite() || det.abs() <= 1e-6 {
                    continue;
                }
                let c_vec = (n2xn3 * d1 + n3.cross(n1) * d2 + n1.cross(n2) * d3) / det;
                let c = Point3::new(c_vec.x, c_vec.y, c_vec.z);
                if !c.x.is_finite() || !c.y.is_finite() || !c.z.is_finite() {
                    continue;
                }
                let rel = c - pa;
                let line_dist = rel.cross(seg).length() / len;
                let s = rel.dot(seg) / len;
                if line_dist > margin {
                    continue;
                }
                if s > margin && (len - s) > margin {
                    return Ok(Shrinks::InsideEdge);
                }
                if past_end {
                    continue;
                }
                let end = if s < -margin && loop_verts.contains(&va) {
                    pa
                } else if s > len + margin && loop_verts.contains(&vb) {
                    pb
                } else {
                    continue;
                };
                // half way from the edge's end to the corner: inside `p1`, the face covers
                // ground its neighbour's extension takes
                if point_in_face(k, base, p1, end + (c - end) * 0.5, tol, None)? {
                    past_end = true;
                }
            }
        }
    }
    Ok(if past_end {
        Shrinks::PastEnd
    } else {
        Shrinks::No
    })
}

/// The unit normal and offset of a planar face; `None` for any other.
fn face_plane(base: &Brep, f: FaceId) -> Result<Option<(Vec3, f64)>> {
    let Some(surface) = base.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(AnalyticSupport::Plane { placement, .. }) = AnalyticSupport::of(surface) else {
        return Ok(None);
    };
    let normal = placement.z_axis();
    let offset = normal.dot(placement.origin());
    Ok(offset.is_finite().then_some((normal, offset)))
}

/// Whether `feature` is an `ExtendSurface` ring between two loops beside which a planar face must
/// shrink: at the end of a side edge it shares with another planar face, its edge on the ring runs
/// on across that face's plane, away from the rest of the face. With the ring gone the two meet in
/// the side edge's line, and the piece past it goes.
pub(super) fn ring_has_shrinking_neighbour(
    k: &Kernel,
    base: &Brep,
    feature: &Feature,
) -> Result<bool> {
    if feature.loops.len() != 2
        || feature
            .loops
            .iter()
            .any(|l| l.base_rb_type != RebuildBrepType::ExtendSurface)
    {
        return Ok(false);
    }
    let margin = tol::brep_zone_tol_3d(k, base, SmallTopoType::default()).max(1e-5);
    let feature_set: BTreeSet<FaceId> = feature.faces.iter().copied().collect();
    let ends = |e: EdgeId| -> Result<Option<(VertexId, VertexId)>> {
        let (a, b) = edge::start_end_vertices(base, e)?;
        Ok(a.zip(b))
    };
    for l in &feature.loops {
        for &e in &l.base_edges {
            let Some((va, vb)) = ends(e)? else { continue };
            let Some(f) = edge::faces(base, e, None)?
                .into_iter()
                .find(|f| !feature_set.contains(f))
            else {
                continue;
            };
            if face_plane(base, f)?.is_none() {
                continue;
            }
            let edges = face_edges(base, f, false)?;
            for &side in edges.iter().filter(|s| !l.base_edges.contains(s)) {
                let Some((sa, sb)) = ends(side)? else {
                    continue;
                };
                let far = if va == sa || va == sb {
                    vb
                } else if vb == sa || vb == sb {
                    va
                } else {
                    continue;
                };
                let Some(other) = edge::faces(base, side, None)?.into_iter().find(|g| *g != f)
                else {
                    continue;
                };
                let Some((normal, offset)) = face_plane(base, other)? else {
                    continue;
                };
                let over = |v: VertexId| -> Result<f64> {
                    let p = base.vertex(v)?.point;
                    Ok(normal.x * p.x + normal.y * p.y + normal.z * p.z - offset)
                };
                // the side of the other's plane the face is on: that of its farthest corner
                let mut rest = 0.0_f64;
                for &e in &edges {
                    if let Some((a, b)) = ends(e)? {
                        for d in [over(a)?, over(b)?] {
                            if d.abs() > rest.abs() {
                                rest = d;
                            }
                        }
                    }
                }
                let past = over(far)?;
                if past.abs() > margin && past * rest < 0.0 {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Remove `feature` from `base` (in its pre-partition state) by rebuilding the faces bordering its
/// `ExtendSurface` loops from their extended surfaces and trimming both growing and shrinking
/// neighbours together. A feature of one loop is bordered by the outer loops of its neighbours
/// alone; beside a ring, of two loops, a neighbour may have it on an inner loop, which is filled.
///
/// When `pending` features follow in the same batch, every pending feature must lie wholly on
/// untouched `keep_faces` (disjoint from `feature` and its rebuilt neighbours); its face and
/// loop-edge IDs are translated into the rebuilt base before `*base` is replaced.
///
/// Returns `Ok(true)` and replaces `*base` only when the rebuilt body is a valid, positive-volume
/// closed manifold solid (and all pending features translate cleanly); returns `Ok(false)` leaving
/// `base` and `pending` unchanged otherwise.
pub(super) fn remove(
    k: &mut Kernel,
    base: &mut Brep,
    feature: &mut Feature,
    pending: &mut [Feature],
) -> Result<bool> {
    let ring = feature.loops.len() == 2;
    let Some(the_loop) = feature.loops.first() else {
        return Ok(false);
    };
    if feature.loops.len() > 2
        || feature
            .loops
            .iter()
            .any(|l| l.base_rb_type != RebuildBrepType::ExtendSurface)
        || feature.faces.is_empty()
    {
        return Ok(false);
    }

    let loop_edges: Vec<EdgeId> = feature
        .loops
        .iter()
        .flat_map(|l| l.base_edges.iter().copied())
        .collect();
    if loop_edges.is_empty() {
        return Ok(false);
    }

    let feature_set: BTreeSet<FaceId> = feature.faces.iter().copied().collect_btree_set();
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

    // Only apply when every neighbour meets the feature loop on its outer loop, or a ring on one
    // inner loop: by the edge there.
    let mut filled: BTreeMap<FaceId, EdgeId> = BTreeMap::new();
    for &n in &neighbours {
        let outer = face_edges(base, n, true)?;
        if loop_edges.iter().any(|e| outer.contains(e)) {
            continue;
        }
        let all = face_edges(base, n, false)?;
        match loop_edges.iter().find(|e| all.contains(e)) {
            Some(&inner) if ring => filled.insert(n, inner),
            _ => return Ok(false),
        };
    }

    let neighbour_set: BTreeSet<FaceId> = neighbours.iter().copied().collect_btree_set();
    let all_faces = bp1::faces(base, None)?;
    let keep_faces: Vec<FaceId> = all_faces
        .iter()
        .copied()
        .filter(|f| !feature_set.contains(f) && !neighbour_set.contains(f))
        .collect();
    if keep_faces.is_empty() {
        return Ok(false);
    }
    let keep_set: BTreeSet<FaceId> = keep_faces.iter().copied().collect_btree_set();

    // Pending features in the same batch must be wholly disjoint from the removed feature and its
    // rebuilt neighbours so their references can be translated cleanly via `keep_faces`.
    let mut pending_edge_keys: Vec<Vec<Vec<(FaceId, Point3, Point3)>>> = Vec::new();
    for pf in pending.iter() {
        if pf.faces.iter().any(|f| !keep_set.contains(f)) {
            return Ok(false);
        }
        let mut loop_keys = Vec::new();
        for l in &pf.loops {
            let mut edge_keys = Vec::new();
            for &e in &l.base_edges {
                let ef = edge::faces(base, e, None)?;
                let Some(&host_face) = ef.iter().find(|f| keep_set.contains(f)) else {
                    return Ok(false);
                };
                if ef.iter().any(|f| !keep_set.contains(f)) {
                    return Ok(false);
                }
                let (Some(va), Some(vb)) = edge::start_end_vertices(base, e)? else {
                    return Ok(false);
                };
                edge_keys.push((host_face, base.vertex(va)?.point, base.vertex(vb)?.point));
            }
            loop_keys.push(edge_keys);
        }
        pending_edge_keys.push(loop_keys);
    }

    // Outer rim edges: edges between `keep_faces` and `neighbours`. These never change and anchor
    // the rebuilt neighbour shell back onto the untouched part of the base.
    let mut rim_edges: Vec<EdgeId> = Vec::new();
    for &n in &neighbours {
        for e in face_edges(base, n, false)? {
            let ef = edge::faces(base, e, None)?;
            let touches_keep = ef.iter().any(|f| keep_set.contains(f));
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
    let mut temp_patch = new_brep(k)?;
    crate::topology::brep::p2::set_tolerance(k, &mut temp_patch, tol, true, true)?;
    for &n in &neighbours {
        if let Some(&inner) = filled.get(&n) {
            // the face as it is, and what its surface has inside the ring's loop
            match copy_filled_loop(k, base, n, inner, &mut temp_patch)? {
                Ok(true) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(false) | Err(_) => return Ok(false),
            }
            match copy_faces_carrying(k, base, &[n], &mut temp_patch, true) {
                Ok((_, true)) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok((_, false)) | Err(_) => return Ok(false),
            }
            continue;
        }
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
            match copy_faces_carrying(k, base, &[n], &mut remove_brep, true) {
                Ok((_, true)) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok((_, false)) | Err(_) => return Ok(false),
            }
            let mut ext_ring = match manifold_xor(k, ext_face_brep, remove_brep) {
                Ok(b) => b,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(false),
            };
            let ring_faces = bp1::faces(&ext_ring, None)?;
            match copy_faces_carrying(k, &mut ext_ring, &ring_faces, &mut temp_patch, true) {
                Ok((_, true)) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok((_, false)) | Err(_) => return Ok(false),
            }
            match copy_faces_carrying(k, base, &[n], &mut temp_patch, true) {
                Ok((_, true)) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok((_, false)) | Err(_) => return Ok(false),
            }
        } else {
            match copy_faces_carrying(k, &mut ext_face_brep, &[new_face], &mut temp_patch, true) {
                Ok((_, true)) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok((_, false)) | Err(_) => return Ok(false),
            }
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
    // Stitch coincident edges on the merged (not yet peeled, potentially non-manifold) neighbour
    // sheets; orientation runs on the closed manifold `candidate` below after peeling.
    if let Err(e) =
        crate::topology::brep::p4::stitch_faces(k, &mut merged_neighbours, tol, None, false)
    {
        if e.is_unported_or_cancelled() {
            return Err(e);
        }
        return Ok(false);
    }
    merged_neighbours.refresh_cached_topology();

    // 2. Drop extension pieces that neither border the feature loop nor belong to any original
    //    neighbour face, then iteratively peel faces that carry a lamina edge not lying on the
    //    untouched outer rim.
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
            let pts =
                match crate::topology::face::p2::points_in_face(k, &mut merged_neighbours, f, 1) {
                    Ok(pts) => pts,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    // Do not delete a face whose interior point query failed.
                    Err(_) => return Ok(false),
                };
            let (Some(&uv), Some(&pt)) = (pts.uv.first(), pts.pv.first()) else {
                return Ok(false);
            };
            let mut in_original = false;
            for &n in &neighbours {
                if point_in_face(k, base, n, pt, tol, Some(uv))? {
                    in_original = true;
                    break;
                }
            }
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

    for e in bp1::edges(&merged_neighbours, None)? {
        let ef = edge::faces(&merged_neighbours, e, None)?;
        if ef.len() > 2 {
            return Ok(false);
        }
    }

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

    // 3. Copy untouched `keep_faces` and the rebuilt neighbour shell into `candidate`, stitch and
    //    orient, shrink geometry, validate, and translate any disjoint pending batch features.
    let mut candidate = new_brep(k)?;
    crate::topology::brep::p2::set_tolerance(k, &mut candidate, tol, true, true)?;
    candidate.set_editing_enabled(true);
    let copied_keep = match copy_faces_carrying(k, base, &keep_faces, &mut candidate, true) {
        Ok((copied, true)) if copied.len() == keep_faces.len() => copied,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(_) | Err(_) => return Ok(false),
    };
    let keep_face_map: BTreeMap<FaceId, FaceId> = keep_faces
        .iter()
        .copied()
        .zip(copied_keep.iter().copied())
        .collect_btree_map();
    match copy_faces_carrying(
        k,
        &mut merged_neighbours,
        &kept_neighbour_faces,
        &mut candidate,
        true,
    ) {
        Ok((_, true)) => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok((_, false)) | Err(_) => return Ok(false),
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

    // Translate all disjoint pending features into `candidate` before committing the replacement.
    let match_tol = tol.max(1e-5);
    let mut translated_pending: Vec<(Vec<FaceId>, Vec<Vec<EdgeId>>)> = Vec::new();
    for (pf, loop_keys) in pending.iter().zip(pending_edge_keys.iter()) {
        let mut new_faces = Vec::new();
        for old_f in &pf.faces {
            let Some(&new_f) = keep_face_map.get(old_f) else {
                return Ok(false);
            };
            new_faces.push(new_f);
        }
        let mut new_loops = Vec::new();
        for edge_keys in loop_keys {
            let mut new_edges = Vec::new();
            for &(old_host, pa, pb) in edge_keys {
                let Some(&new_host) = keep_face_map.get(&old_host) else {
                    return Ok(false);
                };
                let mut matched: Option<EdgeId> = None;
                for ce in face_edges(&candidate, new_host, false)? {
                    let (Some(cva), Some(cvb)) = edge::start_end_vertices(&candidate, ce)? else {
                        continue;
                    };
                    let ca = candidate.vertex(cva)?.point;
                    let cb = candidate.vertex(cvb)?.point;
                    let same = (ca.distance(pa) <= match_tol && cb.distance(pb) <= match_tol)
                        || (ca.distance(pb) <= match_tol && cb.distance(pa) <= match_tol);
                    if same {
                        if matched.is_some() {
                            return Ok(false);
                        }
                        matched = Some(ce);
                    }
                }
                let Some(ce) = matched else {
                    return Ok(false);
                };
                new_edges.push(ce);
            }
            new_loops.push(new_edges);
        }
        translated_pending.push((new_faces, new_loops));
    }

    candidate.set_editing_enabled(base.editing_enabled());
    *base = candidate;
    for (pf, (new_faces, new_loops)) in pending.iter_mut().zip(translated_pending) {
        pf.faces = new_faces;
        for (l, new_edges) in pf.loops.iter_mut().zip(new_loops) {
            l.base_edges = new_edges;
        }
    }
    feature.fbrep = None;
    feature.is_partitioned = true;
    feature.base_rebuilt = true;
    feature.base_was_applied = true;
    feature.feat_rebuilt = false;
    feature.feat_was_applied = false;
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
