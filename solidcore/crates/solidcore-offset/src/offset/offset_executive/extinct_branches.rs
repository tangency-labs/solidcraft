//! Extinction of convex planar branches and their attachments in a mitred inward offset.
//!
//! An attachment can disappear while both branches survive. Where an edge enters
//! and leaves a curved wall, its two faces cut a lens out of that wall. Once their
//! inset line misses the inset wall, the merge closes those faces against each
//! other. The wall must lose just its inner loop. Keeping the obsolete cuts leaves
//! an open sheet that manifold extraction discards, losing the entire cavity.
//!
//! Upstream: none. A branch is a connected component of faces cut off by one inner
//! loop of a planar support. Its straight-edged faces and the attachment polygon
//! bound a convex polyhedron on the support's outward side. If two opposite exposed
//! supporting planes have crossed in the offset, their material halfspaces have
//! empty intersection, or meet only on one plane (inset by exactly half the branch's
//! width), where their common part has no volume. No cavity reaches the branch: its
//! offset faces AND its attachment loop disappear. Removing only the faces would leave
//! a hole.
//!
//! This is a halfspace contradiction certificate, not a winding/area test: reversing
//! two dimensions preserves a loop's orientation. It implements the empty-cell event
//! of the mitred construction (Rossignac and Requicha, 1986, solid offsetting as a set
//! operation; see docs/offset-and-shell.md). It does not approximate ball erosion.
//! Opposite normals must agree within the angular tolerance; the source cell is
//! reconstructed from exact plane intersections, and the crossing is a Farkas certificate on
//! that cell, decided exactly from the actual offset definitions (each sheet's stored origin
//! and axes), so a branch turned by a rotation whose cosines round is decided as it is
//! unturned. An unproved certificate makes no topology decision.
//! A branch that is not convex but is made of columns along one direction (every face, and
//! the support, facing along it or running along it: a stepped pad) is certified the same way
//! on the hull of its vertices, pairing only the faces that face along that direction
//! (`columns_are_empty`).
//! General infeasible cells without an opposite-plane certificate remain open work.
//!
//! Deviations: no recursion; component walks visit each source face at most once.

mod cell;

use std::collections::BTreeSet;

use super::p1::{forget_seconds, OffsetExecutive, OffsetOperation};
use super::p2::OffsetNotifications;
use crate::curve::curve::CurveKind;
use crate::error::offset::OffsetFailure;
use crate::error::{Failure, Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_DEG};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::api_queries::brep_is_manifold_solid;
use crate::surface::plane::Plane;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p3::{delete_face_with_body_identity, DeleteFaceOptions};
use crate::topology::edge::{self, NotificationStores, NotifyState};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::{p1 as face1, p2 as face, p4 as face4};
use crate::topology::{loopuse, Brep, EdgeuseId, FaceId, LoopId};

const OP: &str = "offset::offset_executive::extinct_branches";

fn missing(what: &'static str) -> SolidError {
    SolidError::invalid_input(OP, what)
}

#[derive(Clone, Copy)]
struct Halfspace {
    origin: Point3,
    outward: Vec3,
}

fn plane_of(b: &Brep, f: FaceId) -> Result<Option<Halfspace>> {
    let Some(SurfaceKind::Plane(plane)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    let fu = face::outer_faceuse(b, f)?.ok_or_else(|| missing("face without outer use"))?;
    // This first construction treats branches on the exterior shell only.
    let Some(shell) = b.faceuse(fu)?.shell else {
        return Ok(None);
    };
    let Some(infinite) = b.infinite_region() else {
        return Ok(None);
    };
    if b.shell(shell)?.region != Some(infinite) {
        return Ok(None);
    }
    let scale = plane.uv_scale();
    if ![scale.x, scale.y]
        .into_iter()
        .all(|v| v.is_finite() && v != 0.0)
    {
        return Ok(None);
    }
    let origin = plane.position().origin();
    let normal = plane.evaluate_normal();
    if ![origin.x, origin.y, origin.z, normal.x, normal.y, normal.z]
        .into_iter()
        .all(f64::is_finite)
    {
        return Ok(None);
    }
    // Not upstream (#25012): the stored normal is the plane's own where it lies along the axes'
    // normal within the angular tolerance and on the same side. A face whose frame was rounded
    // (turned by a rotation whose cosines round, or the cap of a cylinder at some sizes) has a
    // normal that is not exactly square to its axes; the exact test left its branch out of the
    // certificate at some sizes and places and not at others. The crossing itself is still
    // decided exactly from the offset sheets ([`cell::Cell::separates`]).
    let axes = plane.position().x_axis().cross(plane.position().y_axis());
    if !(normal.is_parallel_to(axes, EFF_ZERO_DEG) && normal.dot(axes) > 0.0) {
        return Ok(None);
    }
    let sign = match eu::faceuse_orientation(b, fu)? {
        OrientType::Same => 1.0,
        OrientType::Opposite => -1.0,
        OrientType::Unknown => return Ok(None),
    };
    Ok(Some(Halfspace {
        origin,
        outward: normal * sign,
    }))
}

/// The component on the other side of `attachment`, after cutting at `support`.
/// All boundary edges must be precisely that loop; reaching the outer loop, another
/// hole, or an opening is not a branch attached through this one polygon.
fn component(
    kernel: &Kernel,
    b: &Brep,
    support: FaceId,
    attachment: LoopId,
) -> Result<BTreeSet<FaceId>> {
    let mut boundary = BTreeSet::new();
    let mut pending = Vec::new();
    for e in loopuse::loop_edges(b, attachment)? {
        let e = e.ok_or_else(|| missing("attachment without edge"))?;
        boundary.insert(e);
        pending.extend(
            edge::faces(b, e, None)?
                .into_iter()
                .filter(|&f| f != support),
        );
    }
    let mut faces = BTreeSet::new();
    let mut found_boundary = BTreeSet::new();
    while let Some(f) = pending.pop() {
        kernel.check_cancelled(OP)?;
        if !faces.insert(f) {
            continue;
        }
        for e in face4::edges(b, f, None, false, None)? {
            for neighbour in edge::faces(b, e, None)? {
                if neighbour == support {
                    found_boundary.insert(e);
                } else if !faces.contains(&neighbour) {
                    pending.push(neighbour);
                }
            }
        }
    }
    if boundary != found_boundary {
        faces.clear();
    }
    Ok(faces)
}

/// A line definition or a nonrational degree-one B-spline with just two controls
/// bounds a straight segment. Higher degree curves and rational definitions are
/// outside this first polyhedral certificate, even if they look straight.
fn straight(b: &Brep, f: FaceId) -> Result<bool> {
    for e in face4::edges(b, f, None, false, None)? {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            return Ok(false);
        };
        match curve.kind() {
            CurveKind::Line(_) => {}
            CurveKind::BSpline(c)
                if c.degree()? == 1 && c.number_control_points()? == 2 && !c.is_rational()? => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// The offset sheet of a branch face whose source outward normal is `outward`, when its
/// definition is a finite plane parallel to the source within the angular tolerance.
fn offset_sheet(p: &Plane, outward: Vec3) -> Option<cell::Sheet> {
    let scale = p.uv_scale();
    let (origin, x, y) = p.position().canonical();
    let finite = [scale.x, scale.y]
        .into_iter()
        .all(|v| v.is_finite() && v != 0.0)
        && [origin.x, origin.y, origin.z, x.x, x.y, x.z, y.x, y.y, y.z]
            .into_iter()
            .all(f64::is_finite);
    (finite && p.evaluate_normal().is_parallel_to(outward, EFF_ZERO_DEG)).then_some(cell::Sheet {
        origin,
        x,
        y,
        outward,
    })
}

struct Extinction {
    support: FaceId,
    attachment: LoopId,
    faces: BTreeSet<FaceId>,
    /// The offset edges to squeeze on neighbouring faces that survive.
    cuts: Vec<EdgeuseId>,
}

impl OffsetExecutive {
    /// Consume certified empty branch cells before any neighbour offsets are mated.
    /// The source remains intact for the shell difference and for provenance. Returns
    /// the source faces of the branches removed: their offsets hold no cavity, so walls
    /// meeting across them are not a refusal.
    pub(super) fn remove_extinct_branches(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<BTreeSet<FaceId>> {
        if !self.inset()
            || !self.merge_results()
            || !self.local_faces.is_empty()
            || self.operation() != OffsetOperation::SolidOffset
            || !brep_is_manifold_solid(original)?
        {
            return Ok(BTreeSet::new());
        }
        let mut events = Vec::new();
        for support in bp1::faces(original, None)? {
            if self.shell_faces().contains(&support) {
                continue;
            }
            let Some(base) = plane_of(original, support)? else {
                continue;
            };
            for attachment in face::loops(original, support, false, None)?
                .into_iter()
                .skip(1)
            {
                kernel.check_cancelled(OP)?;
                let faces = component(kernel, original, support, attachment)?;
                if self.branch_is_empty(kernel, original, attachment, base, &faces)? {
                    events.push(Extinction {
                        support,
                        attachment,
                        faces,
                        cuts: Vec::new(),
                    });
                }
            }
        }
        self.remove_attachments(kernel, original, &events, notifications)?;
        Ok(events.into_iter().flat_map(|e| e.faces).collect())
    }

    /// After mating, remove an attachment whose two sides no longer meet.
    /// A split trim can reach the image of an artificial seam vertex even
    /// when neither real corner survives. Decide separation on the surfaces
    /// and use the trims only to detect a rim that cannot be left in place.
    pub(super) fn remove_empty_attachments(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        if !self.inset() || !self.shell_cavity || !self.merge_results() {
            return Ok(());
        }
        let mut events = Vec::new();
        for support in bp1::faces(original, None)? {
            if self.shell_faces().contains(&support) || self.is_collapsed_face(support) {
                continue;
            }
            if crate::offset::thin_features::boss_cylinder(kernel, original, support)?.is_none() {
                continue;
            }
            for attachment in face::loops(original, support, false, None)? {
                kernel.check_cancelled(OP)?;
                if let Some(cuts) =
                    self.empty_attachment_cuts(kernel, original, support, attachment)?
                {
                    events.push(Extinction {
                        support,
                        attachment,
                        faces: BTreeSet::new(),
                        cuts,
                    });
                }
            }
        }
        self.remove_attachments(kernel, original, &events, notifications)
    }

    fn empty_attachment_cuts(
        &self,
        kernel: &Kernel,
        original: &Brep,
        support: FaceId,
        attachment: LoopId,
    ) -> Result<Option<Vec<EdgeuseId>>> {
        let outer = loopuse::is_outer_loop(original, attachment)?;
        let mut rim = Vec::new();
        let mut unreached = true;
        let mut seam = false;
        for u in loopuse::loop_edgeuses(original, attachment)? {
            let Some((e, n)) = super::eliminated_strip::neighbour(original, support, u)? else {
                if outer {
                    // Two uses of each seam, and one closed edge per cap,
                    // accompany the interrupted rim on the outer loop.
                    seam = true;
                    continue;
                }
                return Ok(None);
            };
            if outer && edge::start_vertex(original, e)? == edge::end_vertex(original, e)? {
                continue;
            }
            if self.is_collapsed_face(n) {
                return Ok(None);
            }
            unreached &= self.unreached(original, e)?;
            rim.push((e, n));
        }
        if outer && !seam {
            return Ok(None);
        }
        let Some([a, b]) =
            crate::offset::shell_seams::rim_planes(original, support, rim.iter().map(|&(e, _)| e))?
        else {
            return Ok(None);
        };
        // An unreached rim leaves an open sheet. Extraction can discard
        // that entire cavity and still return a manifold solid. Only an
        // isolated inner loop with a proved separation can be removed.
        let uncertified = || {
            Failure::new(
                OP,
                OffsetFailure::LoopGapUncertified {
                    face: Some(support),
                },
            )
            .into_error()
        };
        let unresolved = || {
            if unreached {
                Err(uncertified())
            } else {
                Ok(None)
            }
        };
        let (Some(pa), Some(pb)) = (plane_of(original, a)?, plane_of(original, b)?) else {
            return unresolved();
        };
        let outward = [pa.outward, pb.outward];
        if !super::reach::convex_ridge(original, attachment, a, b, outward)? {
            return unresolved();
        }
        let result = self
            .offset_brep()
            .ok_or_else(|| missing("no offset body"))?;
        let inset = |f| {
            if self.shell_faces().contains(&f) {
                face::surface(original, f)
            } else {
                face::surface(result, self.single_offset_face(original, f)?)
            }
        };
        let (Some(wall), Some(a), Some(b)) = (inset(support)?, inset(a)?, inset(b)?) else {
            return unresolved();
        };
        if !super::reach::ridge_misses_wall(kernel, wall, a, b, outward, original.tolerance())? {
            return unresolved();
        }
        if outer {
            return Err(uncertified());
        }
        let mut cuts = Vec::new();
        for (e, n) in rim {
            let (_, cut) = self.offset_side(original, e, n)?.ok_or_else(uncertified)?;
            cuts.push(cut);
        }
        Ok(Some(cuts))
    }

    /// Remove the offset of each attachment loop and any faces that vanish with it.
    fn remove_attachments(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        events: &[Extinction],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let mut result = self
            .take_offset_brep()
            .ok_or_else(|| missing("no offset body"))?;
        let status = self.remove_branches_in(kernel, original, &mut result, events, notifications);
        self.set_offset_brep(result);
        status
    }

    fn branch_is_empty(
        &self,
        kernel: &Kernel,
        original: &Brep,
        attachment: LoopId,
        base: Halfspace,
        faces: &BTreeSet<FaceId>,
    ) -> Result<bool> {
        if faces.is_empty() {
            return Ok(false);
        }
        let mut planes = Vec::new();
        let mut facets = Vec::new();
        for &f in faces {
            kernel.check_cancelled(OP)?;
            if self.shell_faces().contains(&f)
                || face::loops(original, f, false, None)?.len() != 1
                || !straight(original, f)?
            {
                return Ok(false);
            }
            let Some(plane) = plane_of(original, f)? else {
                return Ok(false);
            };
            planes.push((f, plane));
            let loops = face::loops(original, f, false, None)?;
            let Some(&l) = loops.first() else {
                return Ok(false);
            };
            facets.push((l, plane));
        }
        let Some(cell) = cell::convex(kernel, original, attachment, base, facets)? else {
            return self.columns_are_empty(kernel, original, attachment, base, &planes);
        };
        // Use the actual offset definitions: each sheet's plane through its stored
        // origin and spanned by its stored axes, decided exactly. Source normals that
        // are opposite only within the angular tolerance (a branch turned by a
        // rotation, whose cosines round) still pair; the crossing is then certified
        // on the cell itself rather than from bit-equal normals.
        let result = self
            .offset_brep()
            .ok_or_else(|| missing("no offset body"))?;
        for (i, &(a, pa)) in planes.iter().enumerate() {
            kernel.check_cancelled(OP)?;
            for &(b, pb) in planes.iter().skip(i + 1) {
                if pa.outward.parallel_sense(pb.outward, EFF_ZERO_DEG) != (true, Some(true)) {
                    continue;
                }
                let sheet = |f: FaceId, outward: Vec3| -> Result<Option<cell::Sheet>> {
                    let f = self.single_offset_face(original, f)?;
                    let Some(SurfaceKind::Plane(p)) =
                        result.face(f)?.surface.as_ref().map(Surface::kind)
                    else {
                        return Err(missing("planar branch lost its plane"));
                    };
                    Ok(offset_sheet(p, outward))
                };
                let (Some(sa), Some(sb)) = (sheet(a, pa.outward)?, sheet(b, pb.outward)?) else {
                    continue;
                };
                if cell.separates(&sa, &sb, original.tolerance()) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Not upstream (#25010): the empty-cell event for a branch that is not convex but is
    /// made of columns along one direction `n`, standing on its support (a protrusion, not a
    /// recess): every face of the branch, and the support,
    /// either faces along `±n` or runs along `n` (its normal square to `n`), within the
    /// angular tolerance. A stepped pad (two pads side by side, one taller) is one: its
    /// tops and step run along its sides' normal. The line along `n` through any point of
    /// the branch runs along every face it meets but those facing `±n`, so it leaves the
    /// branch through a face facing `+n` and one facing `-n`, each at the point's distance
    /// from that face's plane. A point of the mitred inset lies at least the wall from every
    /// face (the mitred inset lies inside the ball erosion: at a concave edge its corner is
    /// sharp where the erosion's is round), so it lies in both those faces' material
    /// halfspaces. Where every pair of a face facing `+n` and one facing `-n` is separated on
    /// the hull of the branch's vertices ([`cell::Cell::separates`]: the same Farkas
    /// certificate as a convex cell's, decided exactly from the offset sheets), no point of
    /// the branch with any volume around it is in the inset: the branch is empty. Every such
    /// pair must separate (whichever two faces a column leaves by), so where the faces facing
    /// `+n` stand on different planes the widest pair decides.
    fn columns_are_empty(
        &self,
        kernel: &Kernel,
        original: &Brep,
        attachment: LoopId,
        base: Halfspace,
        planes: &[(FaceId, Halfspace)],
    ) -> Result<bool> {
        let result = self
            .offset_brep()
            .ok_or_else(|| missing("no offset body"))?;
        let sheet = |f: FaceId, outward: Vec3| -> Result<Option<cell::Sheet>> {
            let f = self.single_offset_face(original, f)?;
            let Some(SurfaceKind::Plane(p)) = result.face(f)?.surface.as_ref().map(Surface::kind)
            else {
                return Err(missing("planar branch lost its plane"));
            };
            Ok(offset_sheet(p, outward))
        };
        // the branch's vertices: its faces' and its attachment's
        let mut vertices = BTreeSet::new();
        let loops = planes
            .iter()
            .map(|&(f, _)| face::loops(original, f, false, None))
            .collect::<Result<Vec<_>>>()?;
        for l in loops
            .into_iter()
            .flatten()
            .chain(std::iter::once(attachment))
        {
            for v in loopuse::loop_vertices(original, l)? {
                vertices.insert(v.ok_or_else(|| missing("branch loop without vertex"))?);
            }
        }
        let points = vertices
            .into_iter()
            .map(|v| crate::topology::vertex::point(original, v))
            .collect::<Result<Vec<_>>>()?;
        // a protrusion: the branch stands on the support's outward side (every vertex on or
        // above its plane within the body's tolerance). A recess cut into the support bounds
        // void, not material, and its columns are the cavity's own.
        let tolerance = original.tolerance();
        let above = |p: &Point3| (*p - base.origin).dot(base.outward) >= -tolerance;
        if !points.iter().all(above) {
            return Ok(false);
        }
        let Some(hull) = cell::Cell::hull_of(&points) else {
            return Ok(false);
        };
        for &(_, axis) in planes {
            kernel.check_cancelled(OP)?;
            let n = axis.outward;
            if !base.outward.is_perpendicular_to(n, EFF_ZERO_DEG) {
                continue;
            }
            let (mut plus, mut minus) = (Vec::new(), Vec::new());
            let mut columns = true;
            for &(f, p) in planes {
                match p.outward.parallel_sense(n, EFF_ZERO_DEG) {
                    (true, Some(false)) => plus.push((f, p)),
                    (true, Some(true)) => minus.push((f, p)),
                    _ if p.outward.is_perpendicular_to(n, EFF_ZERO_DEG) => {}
                    _ => {
                        columns = false;
                        break;
                    }
                }
            }
            if !columns || plus.is_empty() || minus.is_empty() {
                continue;
            }
            let mut separated = true;
            'pairs: for &(a, pa) in &plus {
                for &(b, pb) in &minus {
                    kernel.check_cancelled(OP)?;
                    let (Some(sa), Some(sb)) = (sheet(a, pa.outward)?, sheet(b, pb.outward)?)
                    else {
                        separated = false;
                        break 'pairs;
                    };
                    if !hull.separates(&sa, &sb, original.tolerance()) {
                        separated = false;
                        break 'pairs;
                    }
                }
            }
            if separated {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn single_offset_face(&self, original: &Brep, f: FaceId) -> Result<FaceId> {
        let mut found = BTreeSet::new();
        let (a, b) = face::faceuses(original, f)?;
        for fu in [a, b].into_iter().flatten() {
            found.extend(self.faceuse_to_faces.seconds(fu));
        }
        match (found.len(), found.first()) {
            (1, Some(f)) => Ok(*f),
            _ => Err(missing("branch face has no unique offset")),
        }
    }

    fn remove_branches_in(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        result: &mut Brep,
        events: &[Extinction],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let mut gone = BTreeSet::new();
        for event in events {
            kernel.check_cancelled(OP)?;
            let support = self.single_offset_face(original, event.support)?;
            let (lu, mate) = loopuse::loop_loopuses(original, event.attachment)?;
            let mut loops = BTreeSet::new();
            for lu in std::iter::once(lu).chain(mate) {
                for u in eu::loopuse_edgeuses(original, lu)? {
                    for mapped in self.edgeuse_to_edgeuses.seconds(u) {
                        if eu::face(result, mapped)? == Some(support) {
                            let lu = eu::loopuse(result, mapped)?
                                .ok_or_else(|| missing("offset edge without loop"))?;
                            loops.insert(
                                result
                                    .loopuse(lu)?
                                    .loop_
                                    .ok_or_else(|| missing("offset loop use without loop"))?,
                            );
                        }
                    }
                }
            }
            let attachment = match (loops.len(), loops.first()) {
                (1, Some(l)) => *l,
                _ => return Err(missing("attachment has no unique offset loop")),
            };
            for &f in &event.faces {
                let f = self.single_offset_face(original, f)?;
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                };
                NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
                    kernel,
                    |kernel, env| {
                        delete_face_with_body_identity(
                            kernel,
                            result,
                            env,
                            f,
                            DeleteFaceOptions {
                                delete_edges_vertices: true,
                                ..DeleteFaceOptions::default()
                            },
                            notifications.result_brep,
                        )
                    },
                )?;
                gone.insert(f);
            }
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of: notifications.result_key_of,
            };
            NotifyState::from_kernel_stores(&mut stores)
                .with_kernel_env(kernel, |kernel, env| {
                    face1::delete_inner_loop(kernel, result, env, support, attachment)
                })?;
            for &cut in &event.cuts {
                squeeze_cut(kernel, result, cut, &mut stores)?;
            }
        }
        self.forget_faces(&gone)?;
        let live = result.edgeuses().ids().collect();
        forget_seconds(&mut self.edgeuse_to_edgeuses, &BTreeSet::new(), Some(&live))
    }
}

/// The intersection with the curved wall has gone. Remove its trim on the
/// plane too, keeping the preceding curve's endpoint at the shared vertex.
/// For a split trim this leaves the same endpoint after the whole run goes.
/// The ordinary loop gap pass then joins the two ends along the planes'
/// common line. Left in, the trims cut zero-area loops back into the wall.
fn squeeze_cut(
    kernel: &mut Kernel,
    result: &mut Brep,
    cut: EdgeuseId,
    stores: &mut NotificationStores<'_>,
) -> Result<()> {
    let e = eu::edge(result, cut)?.ok_or_else(|| missing("attachment without edge"))?;
    let keep = if eu::orientation(result, cut)? == OrientType::Same {
        edge::start_vertex(result, e)?
    } else {
        edge::end_vertex(result, e)?
    }
    .ok_or_else(|| missing("attachment without vertex"))?;
    let prev =
        eu::cw_edgeuse(result, cut)?.ok_or_else(|| missing("attachment without preceding edge"))?;
    let end = crate::topology::edgeuse::p3::normalized_evaluate(
        kernel, result, prev, 1.0, false, false, true,
    )?
    .point;
    result.vertex_mut(keep)?.point = end;
    NotifyState::from_kernel_stores(stores).with_kernel_env(kernel, |kernel, env| {
        crate::topology::brep::p3::squeeze_edge(kernel, result, env, e, keep)
    })
}
