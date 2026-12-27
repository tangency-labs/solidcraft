//! (not in the fork, #32349) Plain pockets opening on a face that a draft closes off, filled
//! before the draft and cut again after it.
//!
//! A draft replaces each drafted face by its drafted plane and extends or trims the faces
//! around it ([`local_operation_simple`](crate::offset::offset_executive::p2::local_operation_simple)).
//! A face beside the drafted faces that also bounds a pocket, such as the top of a shelled
//! box's walls, is trimmed towards the pocket's mouth as the drafted sides lean in. Where they
//! lean in as far as the pocket's walls, the face's outer loop meets its inner loop, which the
//! local operation refuses as walls meeting along a line; past them, the outer loop crosses to
//! the inside of the inner loop and the face comes out inside out, which the local operation's
//! check refuses. What should happen there is that the face goes, and the drafted faces cut the
//! pocket's walls instead, below the face: a change of topology the local operation does not
//! make.
//!
//! The part as modelled is the draft made before the pocket was cut: the body with the pocket
//! filled (its mouth capped with the face it opens on), drafted, and the pocket cut again
//! along the same walls from the same floor up past the face. As sets, with `O` the filled
//! body, `P` the pocket (`B = O - P`) and `W` what the draft takes away (leaning in) or adds
//! (leaning out): `W` lies between the drafted faces' old and new planes, bounded by the faces
//! around them, which `B` and `O` share but for the face the pocket opens on, whose plane
//! is the same in both. So `(O - W) - P = B - W`, and `(O + W) - P = B + W` since `W` lies
//! outside `O` and `P` inside it.
//!
//! Only after the draft refuses, and only for a plain pocket ([`pocket_from`]): walls that
//! are planes or cylinders along the normal of the face it opens on, one flat floor below
//! that face and facing the same way, the floor bounded only by the walls and the walls only
//! by the floor, one another and the face, the pocket touching no other face, not even at a
//! vertex; and no face of the body over the pocket's mouth within the cut's reach
//! ([`clear_above`]). Any failure on the way leaves the draft's first refusal standing.

use super::{
    face_across, face_edges, holes, FollowedBlendMark, OffsetFacesExecutive, OffsetFacesRefusal,
    MARK_MOVED,
};
use crate::blend::feature_executive::{defeature_and_rebuild, remove_patch_rims, RebuildBrepType};
use crate::boolean::api_brep::boolean_difference;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::leans_within;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::offset::offset_executive::consumed;
use crate::surface::surface::Surface;
use crate::topology::{vertex, Brep, FaceId};
use solidcore_kernel::sort::SliceSort as _;

/// The accuracy of the volumes that check the cut ([`brep_volume_default`]).
///
/// [`brep_volume_default`]: crate::mass::integrator::properties::brep_volume_default
const VOLUME_ACCURACY: f64 = 1e-9;

/// A plain pocket, as found before it is filled: its faces, and the prism that cuts it again.
pub(super) struct Pocket {
    /// Its walls and its floor.
    faces: Vec<FaceId>,
    /// The floor's loop, each edge's curve over the edge, in the loop's order.
    floor: Vec<Curve>,
    /// The floor's box.
    floor_box: Extent3d,
    /// The outward unit normal of the face the pocket opens on.
    normal: Vec3,
    /// The floor's depth below that face, along its normal.
    depth: f64,
}

/// How far `a` turns from `b` (unit vectors), as the sine of the angle between them.
fn sine(a: Vec3, b: Vec3) -> f64 {
    a.cross(b).length()
}

/// Whether face `f` is a wall of a pocket opening on a face with outward unit normal
/// `normal`, `depth` deep: a plane through the normal, or a cylinder along it, near enough
/// that over the depth it stands off the prism the floor's loop sweeps by at most `tol`
/// ([`leans_within`]).
fn is_wall(k: &Kernel, b: &Brep, f: FaceId, normal: Vec3, depth: f64, tol: f64) -> Result<bool> {
    if let Some(p) = consumed::plane(b, f)? {
        return Ok(leans_within(p.normal.dot(normal), depth, tol));
    }
    Ok(holes::cylinder_of(k, b, f, tol)?
        .is_some_and(|c| leans_within(sine(c.axis, normal), depth, tol)))
}

/// The plain pocket whose walls hold `start`, opening on the plane face `host` (outward plane
/// `plane`) and reaching none of the moved faces `moved`, or `None` for anything else (a boss, a slot through a side, a pocket with a
/// round or a step in it, walls not along the normal, a floor across it).
///
/// The walls are the faces reached from `start` without crossing `host` or the floor; the
/// floor is the one face among those reached that is a plane facing out along `plane`'s
/// normal. The depth decides how near the normal a wall must run ([`is_wall`]), so it is read
/// first, from the floor, and the walls are checked after.
///
/// # Errors
///
/// Those of the topology queries, the face boxes and the curves.
pub(super) fn pocket_from(
    k: &Kernel,
    b: &Brep,
    start: FaceId,
    host: FaceId,
    plane: consumed::Plane,
    moved: &[FaceId],
    tol: f64,
) -> Result<Option<Pocket>> {
    // the faces reached without crossing the host, and the floor among them
    let mut faces = vec![start];
    let mut floor: Option<(FaceId, consumed::Plane)> = None;
    let mut ii = 0usize;
    while let Some(&f) = faces.get(ii) {
        ii += 1;
        if floor.is_some_and(|(g, _)| g == f) {
            continue;
        }
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                // a cylinder wall's own seam; any other edge that is not manifold is no pocket
                if crate::topology::edge::faces(b, e, None)?
                    .iter()
                    .all(|&x| x == f)
                {
                    continue;
                }
                return Ok(None);
            };
            if g == host || faces.contains(&g) {
                continue;
            }
            // a pocket reaches no moved face: past one, this is the body's outside
            if moved.contains(&g) {
                return Ok(None);
            }
            match consumed::plane(b, g)? {
                // a plane facing out along the host's normal: the floor, the only one
                Some(p) if p.normal.dot(plane.normal) > 0.5 => {
                    if floor.is_some() {
                        return Ok(None);
                    }
                    floor = Some((g, p));
                    faces.push(g);
                }
                // anything else is a wall, checked once the depth is known
                _ => faces.push(g),
            }
        }
    }
    let Some((floor, floor_plane)) = floor else {
        return Ok(None);
    };
    let depth = plane.normal.dot(plane.origin - floor_plane.origin);
    if depth.is_nan() || depth <= tol {
        return Ok(None);
    }
    // the floor parallel to the host to `tol` across its own extent
    let extent = crate::query::api_queries::face_bounding_box(k, b, floor, false)?;
    if sine(floor_plane.normal, plane.normal) * extent.max_length() > tol {
        return Ok(None);
    }
    let walls: Vec<FaceId> = faces.iter().copied().filter(|&f| f != floor).collect();
    for &w in &walls {
        if !is_wall(k, b, w, plane.normal, depth, tol)? {
            return Ok(None);
        }
        // a wall bounded by the host, the floor and the other walls only
        for e in face_edges(b, w)? {
            match face_across(b, e, w)? {
                Some(g) if g == host || faces.contains(&g) => {}
                Some(_) => return Ok(None),
                None => {}
            }
        }
    }
    // the floor bounded by the walls alone (an island would stand on it with a top facing
    // out, a second floor, refused above)
    let mut curves = Vec::new();
    for e in face_edges(b, floor)? {
        match face_across(b, e, floor)? {
            Some(g) if walls.contains(&g) => {}
            _ => return Ok(None),
        }
        curves.push(crate::blend::fillet_overflow::edge_curve(k, b, e)?);
    }
    // touching nothing but the host, not even at a vertex
    for &f in &faces {
        for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
            if vertex::faces(b, v)?
                .iter()
                .any(|g| *g != host && !faces.contains(g))
            {
                return Ok(None);
            }
        }
    }
    // the walls in the order of their edges round the mouth, then the floor: taking the
    // pocket off reads its rim from its faces' edges in this order, as one loop
    let rim = face_edges(b, host)?;
    let mut ordered: Vec<(usize, FaceId)> = Vec::new();
    for w in walls {
        let at = face_edges(b, w)?
            .iter()
            .filter_map(|e| rim.iter().position(|r| r == e))
            .min()
            .unwrap_or(usize::MAX);
        ordered.push((at, w));
    }
    ordered.sort_by_key_erased(|&(at, _)| at);
    let mut faces: Vec<FaceId> = ordered.into_iter().map(|(_, w)| w).collect();
    faces.push(floor);
    Ok(Some(Pocket {
        faces,
        floor: curves,
        floor_box: extent,
        normal: plane.normal,
        depth,
    }))
}

/// The prism that cuts `pocket` again: its floor's loop swept along the host's normal from
/// the floor to the host's plane and on as far again, so the prism's end is clear of the
/// plane, where the draft leaves the face the pocket opened on.
fn prism(k: &mut Kernel, pocket: &Pocket) -> Result<Brep> {
    let refs: Vec<Option<&Curve>> = pocket.floor.iter().map(Some).collect();
    crate::sweep::api_brep::create_linear_sweep(k, &refs, pocket.normal, 2.0 * pocket.depth, true)
}

/// Whether no face of `b` but `pocket`'s and `host`'s reaches over the pocket's mouth within
/// the prism's reach past the host's plane: the box of the prism's part past the plane
/// (from `tol` past it, where faces ending on the plane stop) is apart from each face's box,
/// or the face's box lies wholly on the material side of the plane. Boxes are axis aligned,
/// so a turned body can be refused here that has nothing there; never the other way.
///
/// # Errors
///
/// Those of the boxes.
fn clear_above(
    k: &Kernel,
    b: &Brep,
    pocket: &Pocket,
    host: FaceId,
    plane: consumed::Plane,
    tol: f64,
) -> Result<bool> {
    let (from, to) = (pocket.depth + 2.0 * tol, 2.0 * pocket.depth);
    let corners = pocket.floor_box.corners();
    let mut above = Extent3d::from_points(
        corners[0] + pocket.normal * from,
        corners[0] + pocket.normal * to,
    );
    for p in corners {
        above.add_point(p + pocket.normal * from);
        above.add_point(p + pocket.normal * to);
    }
    for g in crate::topology::brep::p1::faces(b, None)? {
        if g == host || pocket.faces.contains(&g) {
            continue;
        }
        let gb = crate::query::api_queries::face_bounding_box(k, b, g, false)?;
        if gb.are_disjoint(&above, 0.0) {
            continue;
        }
        let [_, high] = gb.span_along(plane.origin, plane.normal);
        if high < 2.0 * tol {
            continue;
        }
        return Ok(false);
    }
    Ok(true)
}

impl OffsetFacesExecutive {
    /// (not in the fork, #32349) The plain pockets opening on a plane face beside one of the
    /// moved faces `moved` (a face sharing an edge with it, itself not moved), each once, with
    /// the face each opens on.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the boxes and the curves.
    pub(super) fn closed_pockets(
        k: &Kernel,
        b: &Brep,
        moved: &[FaceId],
        tol: f64,
    ) -> Result<Vec<(Pocket, FaceId)>> {
        let mut found: Vec<(Pocket, FaceId)> = Vec::new();
        for &m in moved {
            for e in face_edges(b, m)? {
                let Some(host) = face_across(b, e, m)? else {
                    continue;
                };
                if moved.contains(&host) || found.iter().any(|(_, h)| *h == host) {
                    continue;
                }
                let Some(plane) = consumed::plane(b, host)? else {
                    continue;
                };
                for he in face_edges(b, host)? {
                    let Some(start) = face_across(b, he, host)? else {
                        continue;
                    };
                    if moved.contains(&start) || found.iter().any(|(p, _)| p.faces.contains(&start))
                    {
                        continue;
                    }
                    if let Some(pocket) = pocket_from(k, b, start, host, plane, moved, tol)? {
                        if !clear_above(k, b, &pocket, host, plane, tol)? {
                            continue;
                        }
                        found.push((pocket, host));
                    }
                }
            }
        }
        Ok(found)
    }

    /// (not in the fork, #32349) The draft of the faces `faces` onto `surfaces`, made with
    /// their closed pockets filled ([`Self::closed_pockets`]): each pocket taken off, its
    /// mouth capped with the face it opens on and the cap run into that face; the faces,
    /// found again by their marks, drafted ([`Self::move_draft_onto_once`]); and each pocket
    /// cut again by its prism, from its floor up past the face's plane.
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`] for no closed pocket, one that does
    /// not come off, whose cap does not run into its face or that leaves no closed solid, or a
    /// cut that removes no material or more than the pocket holds, or leaves no closed solid;
    /// the refusals and errors of the draft.
    pub(super) fn draft_without_pockets(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        surfaces: &[Surface],
        tol: f64,
    ) -> Result<()> {
        for (i, &f) in faces.iter().enumerate() {
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), MARK_MOVED)?;
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), super::onto_code(i))?;
        }
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let r = self.fill_draft_cut(k, b, surfaces, tol);
        b.set_editing_enabled(editing);
        b.refresh_cached_topology();
        r
    }

    fn fill_draft_cut(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        surfaces: &[Surface],
        tol: f64,
    ) -> Result<()> {
        let mut prisms: Vec<Pocket> = Vec::new();
        // each pocket found again once the one before is filled: filling can renumber faces
        let count = Self::closed_pockets(k, b, &super::marked_moved(b)?, tol)?.len();
        for _ in 0..count {
            let pockets = Self::closed_pockets(k, b, &super::marked_moved(b)?, tol)?;
            let Some((pocket, _)) = pockets.into_iter().next() else {
                break;
            };
            let before = crate::topology::brep::p1::faces(b, None)?;
            match defeature_and_rebuild(
                k,
                b,
                &pocket.faces,
                RebuildBrepType::ExtendSurface,
                RebuildBrepType::None,
            ) {
                Ok(_) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    return Err(self.refuse_after(
                        OffsetFacesRefusal::Unsupported,
                        "a pocket the draft closes off could not be filled",
                        None,
                        Some(e),
                    ));
                }
            }
            b.refresh_cached_topology();
            // the face run on across the pocket's mouth (the cap is a copy of the face with
            // the mouth as its outer loop): the cap's rim taken out
            let (caps, supports): (Vec<FaceId>, Vec<FaceId>) =
                crate::topology::brep::p1::faces(b, None)?
                    .into_iter()
                    .partition(|f| !before.contains(f) || pocket.faces.contains(f));
            remove_patch_rims(k, b, &supports, &caps)?;
            b.refresh_cached_topology();
            let left = crate::topology::brep::p1::faces(b, None)?;
            if left.len() + pocket.faces.len() != before.len() {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a pocket the draft closes off, filled, left its mouth apart from its face",
                    None,
                ));
            }
            if !crate::topology::brep::p2::is_manifold_solid(b)? {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a pocket the draft closes off, filled, left no closed solid",
                    None,
                ));
            }
            prisms.push(pocket);
        }
        if prisms.is_empty() {
            return Err(self.refuse(
                OffsetFacesRefusal::Unsupported,
                "no pocket the draft closes off to fill",
                None,
            ));
        }

        // the draft of the filled body, the drafted faces found again by their marks
        let mut moved = Vec::new();
        let mut onto = Vec::new();
        for f in crate::topology::brep::p1::faces(b, None)? {
            let e = Some(EntityRef::Face(f));
            if !FollowedBlendMark::has(b, e, MARK_MOVED) {
                continue;
            }
            let Some(surface) = surfaces
                .iter()
                .enumerate()
                .find(|(i, _)| FollowedBlendMark::has(b, e, super::onto_code(*i)))
                .map(|(_, s)| s.clone())
            else {
                return Err(super::defect(
                    super::MOVED_FACE_WITHOUT_SURFACE,
                    crate::error::SM_ERR,
                ));
            };
            moved.push(f);
            onto.push(surface);
        }
        FollowedBlendMark::remove_from_topology(b)?;
        b.refresh_cached_topology();
        self.move_draft_onto_once(k, b, &moved, onto)?;

        // each pocket cut again: it must take material, and no more than the pocket holds
        for pocket in prisms {
            let mut tool = prism(k, &pocket)?;
            let holds = crate::mass::integrator::properties::brep_volume_default(
                k,
                &mut tool,
                VOLUME_ACCURACY,
            )? / 2.0;
            let had =
                crate::mass::integrator::properties::brep_volume_default(k, b, VOLUME_ACCURACY)?;
            let body = std::mem::take(b);
            *b = match boolean_difference(k, body, tool) {
                Ok(cut) => cut,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    return Err(self.refuse_after(
                        OffsetFacesRefusal::Unsupported,
                        "a pocket the draft closes off could not be cut again",
                        None,
                        Some(e),
                    ));
                }
            };
            b.refresh_cached_topology();
            if !crate::topology::brep::p2::is_manifold_solid(b)? {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a pocket the draft closes off, cut again, left no closed solid",
                    None,
                ));
            }
            let has =
                crate::mass::integrator::properties::brep_volume_default(k, b, VOLUME_ACCURACY)?;
            let taken = had - has;
            let slack = 4.0 * VOLUME_ACCURACY * had.abs().max(holds.abs());
            if !(taken > slack && taken <= holds + slack) {
                return Err(self.refuse(
                    OffsetFacesRefusal::Unsupported,
                    "a pocket the draft closes off, cut again, took no material or more than \
                     the pocket holds",
                    None,
                ));
            }
        }
        Ok(())
    }
}
