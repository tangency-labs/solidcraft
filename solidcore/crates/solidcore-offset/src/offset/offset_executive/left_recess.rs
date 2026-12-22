//! Not upstream (solidcraft#29693): a recess in a moved face's rim that the move leaves
//! behind, closed into a window of the side beside it.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`OffsetExecutive::find_left_recesses`] | none |
//! | [`OffsetExecutive::rebuild_left_recesses`] | none |
//!
//! **The event.** A moved plane face F, a kept side S beside it on a cone square to it, and
//! a recess cut down through their edge: a wall W on a cylinder square to F, which meets F
//! and S along one closed chain of edges round the cylinder (a hole drilled into a cone's
//! top through its rim: the side cuts the hole's wall open from the rim down). F moves out
//! onto its new plane F', S narrows on the way, and in F' its circle and W's lie apart. Then
//! the recess ends in the side below F': the corners of F, S and W and F's edges with W have
//! no image, S and W meet in one closed curve (a window in the side), and F' is bounded by
//! S's circle alone. This is the "loops touch or cross" event of a move
//! (`docs/offset-and-shell.md` §5.1), the mirror of [`super::covered_recess`], where the
//! moved face is the side and closes the recess.
//!
//! **How it is decided.** From the topology and the move alone, before any reach is taken:
//! the faces as above, S's material on the axis' side of it and W's outside its cylinder,
//! and the two circles in the old plane and the new one ([`reach::sections_apart`]). With
//! `d` the distance between the axes they cross in the old plane, `|rs - rw| < d < rs + rw`,
//! and lie apart in the new one by more than the tolerance, `d - rs' - rw > tol`, where S
//! still has a radius over the tolerance. S's radius is linear in the height, so they part
//! once and stay apart. Each ruling of W meets S once, as S's radius takes each value at one
//! height; so the window goes once round W, and as the chain is closed it lies above
//! whatever else bounds W. The corners ask for no reach ([`reach::EdgeBounds::cover`]).
//!
//! The window, the closed curve in which S's surface and W's meet from W's seam round to it, is
//! found then too ([`window`]): without it as one curve the event is not this one.
//!
//! **What is built.** Once every edge is mated (`rebuild_left_recesses`), for all of a side's
//! recesses at once:
//! - S's offset rebuilt with each window an inner loop, and its edges with F either side of
//!   a recess one edge;
//! - F's offset rebuilt with that edge, without its edges with W;
//! - W's offset rebuilt with the window in the chain's place, its seam run on to it.
//!
//! **Where it declines** (the move is refused at the corner, as before, naming how far it
//! can go): the circles touch in the new plane or lie apart by no more than the tolerance;
//! the chain is not closed (the window would run into the recess's floor); S's seam ends in
//! the recess (the local operation turns it clear and tries again); any other surface.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::covered_recess::{edges_across, ends_2d, orient_along, outward_normal, whole_period};
use super::open_lens::{ends, Slot};
use super::p1::OffsetExecutive;
use super::p2::OffsetNotifications;
use super::reach::{self, SectionsApart};
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::intersect::api_intersectors::intersect_surfaces_within;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::cone::Cone;
use crate::surface::surface::Surface;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::left_recess";

/// A recess the move leaves behind (see the module notes).
#[derive(Debug)]
pub(crate) struct LeftRecess {
    /// F: the moved face the recess opened in.
    moved: FaceId,
    /// S: the kept side it opened in.
    side: FaceId,
    /// W: the recess's wall, on a cylinder.
    wall: FaceId,
    /// F's edges with W: no image.
    arcs: Vec<EdgeId>,
    /// S's edges with W: the window's part below the old plane.
    window: Vec<EdgeId>,
    /// W's own seam.
    seam: EdgeId,
    /// The closed curve in which S's surface and W's meet, from W's seam round to it.
    curve: Curve,
}

fn missing(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// Whether `edges` are one closed chain that passes each of its vertices once; its vertices.
fn closed_chain(b: &Brep, edges: &[EdgeId]) -> Result<Option<Vec<VertexId>>> {
    let mut links = Vec::new();
    for &e in edges {
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        links.push((s, t));
    }
    let Some((first, mut at)) = links.pop() else {
        return Ok(None);
    };
    let mut passed = vec![first];
    while at != first {
        if passed.contains(&at) {
            return Ok(None);
        }
        passed.push(at);
        let Some(i) = links.iter().position(|&(s, t)| s == at || t == at) else {
            return Ok(None);
        };
        let (s, t) = links.swap_remove(i);
        at = if s == at { t } else { s };
    }
    Ok(links.is_empty().then_some(passed))
}

/// A slot of a rebuilt loop.
fn slot(curve: Curve, uv: Option<Curve>, orientation: OrientType, sources: Vec<EdgeuseId>) -> Slot {
    Slot {
        curve,
        uv,
        orientation,
        sources,
        chain: false,
        near: None,
        whole: None,
        vertices: None,
    }
}

/// The arc of `a`'s circle from where `a`'s slot starts to where `b`'s ends, the way `a` runs:
/// the whole circle where the two are one point.
fn arc_through(k: &Kernel, a: &Slot, b: &Slot, tol: f64) -> Result<Curve> {
    let Some((frame, radius, _, _)) = a.curve.is_arc(k, 10, tol)? else {
        return Err(missing("a rim's piece is not round"));
    };
    let (start, _) = ends(k, &a.curve, a.orientation)?;
    let (_, end) = ends(k, &b.curve, b.orientation)?;
    // the frame's angles, taken the way the loop runs
    let middle = a
        .curve
        .evaluate(k, a.curve.natural_interval().evaluate(0.5), 1, true, true)?;
    let (Some(&at), Some(&along)) = (middle.first(), middle.get(1)) else {
        return Err(missing("a rim's piece has no tangent"));
    };
    let along = if a.orientation == OrientType::Same {
        along
    } else {
        along * -1.0
    };
    let (o, x) = (frame.origin(), frame.x_axis());
    let y = if (at - o).cross(along).dot(frame.z_axis()) > 0.0 {
        frame.y_axis()
    } else {
        frame.y_axis() * -1.0
    };
    let angle = |p: Point3| crate::math::det::atan2((p - o).dot(y), (p - o).dot(x)).to_degrees();
    let from = angle(start);
    let mut to = angle(end);
    if start.distance(end) <= tol {
        to = from + 360.0;
    } else if to <= from {
        to += 360.0;
    }
    Ok(Curve::from(BSplineCurve::create_circle_segment(
        3,
        &Axis2Placement::new(o, x, y),
        radius,
        from,
        to,
        NurbCircleParam::Quadratic,
    )?))
}

/// The rim's pieces `chain`, in the loop's order with a recess left behind between each two, as
/// one edge, added to `joined` with the input's edges it stands for.
fn join(
    k: &Kernel,
    original: &Brep,
    chain: Vec<Slot>,
    tol: f64,
    joined: &mut Vec<(Vec<EdgeId>, Curve)>,
) -> Result<Slot> {
    let (Some(first), Some(last)) = (chain.first(), chain.last()) else {
        return Err(missing("no piece of the rim beside a recess"));
    };
    let curve = arc_through(k, first, last, tol)?;
    let sources: Vec<EdgeuseId> = chain.into_iter().flat_map(|s| s.sources).collect();
    let mut edges = Vec::new();
    for &u in &sources {
        edges.extend(crate::topology::edgeuse::p1::edge(original, u)?);
    }
    joined.push((edges, curve.copy(k)?));
    Ok(slot(curve, None, OrientType::Same, sources))
}

/// The closed curve in which the cone and the cylinder of `at` meet below the new plane, from the
/// cylinder's ruling through `from` round to it. The cone's radius is `d + r` at its lowest
/// point and `d - r` at its highest, `d` the distance between the axes and `r` the cylinder's
/// radius, so both surfaces are taken between those heights and a margin beyond that keeps the
/// cone off its tip. `None` where their intersection does not come out as that one curve.
///
/// # Errors
///
/// A cancelled or unported intersection; those of the surfaces.
fn window(k: &Kernel, at: &SectionsApart, from: Point3, tol: f64) -> Result<Option<Curve>> {
    let up = at.up;
    let flat = |v: Vec3| v - up * v.dot(up);
    let ((side, radius, slope), (wall, r)) = (at.side, at.wall);
    let between = flat(wall - side);
    let d = between.length();
    let height = |radius_there: f64| (radius_there - radius) / slope;
    let margin = (0.5 * (r - d) / slope).min(r);
    let (low, high) = (height(d + r) - margin, height(d - r) + margin);
    // the cone's seam across its axis from the cylinder, the cylinder's through `from`
    let frame = |centre: Point3, x: Vec3| -> Result<Axis2Placement> {
        let x = x.unitize()?;
        Ok(Axis2Placement::new(centre + up * low, x, up.cross(x)))
    };
    let cone = Surface::from(Cone::create_canonical(
        k,
        &frame(side, between * -1.0)?,
        radius + slope * low,
        radius + slope * high,
        high - low,
        false,
        false,
    )?);
    let cylinder = Surface::from(Cone::create_canonical(
        k,
        &frame(wall, flat(from - wall))?,
        r,
        r,
        high - low,
        false,
        false,
    )?);
    let (curves, status) = intersect_surfaces_within(k, &cone, &cylinder, Some(0.25 * tol));
    match status {
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
        Ok(()) => {}
    }
    let Ok([curve]) = <[Curve; 1]>::try_from(curves) else {
        return Ok(None);
    };
    let (start, end) = ends(k, &curve, OrientType::Same)?;
    let seam = flat(from - wall) - flat(start - wall);
    Ok((start.distance(end) <= tol && seam.length() <= tol).then_some(curve))
}

impl OffsetExecutive {
    /// Finds the recesses the move leaves behind (see the module notes) and notes their
    /// corners as without an image for the reach. Run once the local surfaces are set, before
    /// any face is offset.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the normals and the surfaces' exact classes.
    pub(super) fn find_left_recesses(&mut self, k: &Kernel, original: &Brep) -> Result<()> {
        self.left_recesses.clear();
        let mut found: Vec<LeftRecess> = Vec::new();
        for (&f, new) in self.local_faces.iter().zip(&self.local_surfaces) {
            if !self.moved_faces.contains(&f) {
                continue;
            }
            for (_, across) in edges_across(original, f)? {
                let &[w] = across.as_slice() else {
                    continue;
                };
                if found.iter().any(|r| r.wall == w) {
                    continue;
                }
                if let Some((recess, corners)) = self.left_recess(k, original, f, new, w)? {
                    self.edge_bounds.cover([], corners);
                    found.push(recess);
                }
            }
        }
        self.left_recesses = found;
        Ok(())
    }

    /// The recess with wall `w` in the rim of moved face `f`, where the move onto `new` leaves
    /// it behind, and its corners with F and S; `None` otherwise.
    fn left_recess(
        &self,
        k: &Kernel,
        original: &Brep,
        f: FaceId,
        new: &Surface,
        w: FaceId,
    ) -> Result<Option<(LeftRecess, Vec<VertexId>)>> {
        let stays = |g: FaceId| !self.moved_faces.contains(&g) && !self.shell_faces().contains(&g);
        // W's edges: with F, with one side S that both F and W meet, and its own seam
        let w_edges = edges_across(original, w)?;
        let f_edges = edges_across(original, f)?;
        let mut arcs = Vec::new();
        let mut seams = Vec::new();
        let mut side = None;
        for (e, across) in &w_edges {
            match across.as_slice() {
                [] => seams.push(*e),
                [g] if *g == f => arcs.push(*e),
                [g] if f_edges.iter().any(|(_, a)| a.as_slice() == [*g]) => {
                    if side.is_some_and(|s| s != *g) {
                        return Ok(None);
                    }
                    side = Some(*g);
                }
                _ => {}
            }
        }
        let (Some(s), &[seam]) = (side, seams.as_slice()) else {
            return Ok(None);
        };
        if !stays(w) || !stays(s) {
            return Ok(None);
        }
        let below: Vec<EdgeId> = w_edges
            .iter()
            .filter(|(_, a)| a.as_slice() == [s])
            .map(|(e, _)| *e)
            .collect();
        let chain: Vec<EdgeId> = arcs.iter().chain(&below).copied().collect();
        let Some(passed) = closed_chain(original, &chain)? else {
            return Ok(None);
        };
        let s_edges = edges_across(original, s)?;
        let mut corners = Vec::new();
        for v in passed {
            // S's own seam ends in the recess
            for (e, across) in &s_edges {
                let (from, to) = edge::start_end_vertices(original, *e)?;
                if across.is_empty() && (from == Some(v) || to == Some(v)) {
                    return Ok(None);
                }
            }
            let mut on_arc = false;
            let mut on_window = false;
            for &e in &chain {
                let (from, to) = edge::start_end_vertices(original, e)?;
                if from == Some(v) || to == Some(v) {
                    on_arc |= arcs.contains(&e);
                    on_window |= below.contains(&e);
                }
            }
            if on_arc && on_window {
                corners.push(v);
            }
        }
        // the circles in the old plane and the new one
        let tol = original.tolerance();
        let surface = |g: FaceId| -> Result<&Surface> {
            face2::surface(original, g)?.ok_or_else(|| missing("face without surface"))
        };
        let Some(sections) =
            reach::sections_apart(k, [surface(f)?, new], surface(s)?, surface(w)?, tol)?
        else {
            return Ok(None);
        };
        // F moves out, S's material lies inside its cone and W's outside its cylinder
        let (Some((_, out)), Some(on_s), Some(on_w)) = (
            outward_normal(k, original, f)?,
            outward_normal(k, original, s)?,
            outward_normal(k, original, w)?,
        ) else {
            return Ok(None);
        };
        let up = sections.up;
        let away = |(at, normal): (Vec3, Vec3), centre: Point3| {
            let r = at - centre;
            (r - up * r.dot(up)).dot(normal)
        };
        if out.dot(up) <= 0.0
            || away(on_s, sections.side.0) <= 0.0
            || away(on_w, sections.wall.0) >= 0.0
        {
            return Ok(None);
        }
        let (Some(foot), _) = edge::start_end_vertices(original, seam)? else {
            return Ok(None);
        };
        let from = crate::topology::vertex::point(original, foot)?;
        let Some(curve) = window(k, &sections, from, tol)? else {
            return Ok(None);
        };
        let recess = LeftRecess {
            moved: f,
            side: s,
            wall: w,
            arcs,
            window: below,
            seam,
            curve,
        };
        Ok(Some((recess, corners)))
    }

    /// Rebuilds the offsets round every recess the move leaves behind (see the module notes),
    /// all of a face's recesses at once: a loop closes only without any of them. Run once
    /// every edge is mated, before the loop gaps are closed.
    ///
    /// # Errors
    ///
    /// Those of the face builds, the drops and the deletions; [`SolidError::InvalidInput`] where
    /// an offset loop is not as the event has it.
    pub(super) fn rebuild_left_recesses(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let recesses = std::mem::take(&mut self.left_recesses);
        let mut sides: Vec<FaceId> = Vec::new();
        let mut tops: Vec<FaceId> = Vec::new();
        for r in &recesses {
            if !sides.contains(&r.side) {
                sides.push(r.side);
            }
            if !tops.contains(&r.moved) {
                tops.push(r.moved);
            }
        }
        let mut joined = Vec::new();
        for side in sides {
            let of_side: Vec<&LeftRecess> = recesses.iter().filter(|r| r.side == side).collect();
            joined.extend(self.rebuild_left_side(
                kernel,
                original,
                side,
                &of_side,
                notifications,
            )?);
        }
        for top in tops {
            let arcs: Vec<EdgeId> = recesses.iter().flat_map(|r| &r.arcs).copied().collect();
            self.rebuild_left_top(kernel, original, top, &arcs, &joined, notifications)?;
        }
        for r in &recesses {
            self.rebuild_left_wall(kernel, original, r, notifications)?;
        }
        Ok(())
    }

    /// S's offset rebuilt: each recess's window an inner loop, and the rim's pieces either side
    /// of a recess one edge. Returns those edges, each with the input's it stands for.
    fn rebuild_left_side(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        side: FaceId,
        recesses: &[&LeftRecess],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Vec<(Vec<EdgeId>, Curve)>> {
        let tol = original.tolerance();
        let face = self.offset_face_of(original, side)?;
        let recess_of = |e: &Option<EdgeId>| {
            recesses
                .iter()
                .position(|r| e.is_some_and(|e| r.window.contains(&e)))
        };
        let mut holes: Vec<Option<Slot>> = recesses.iter().map(|_| None).collect();
        let mut joined = Vec::new();
        let mut loops = Vec::new();
        for mut slots in self.offset_loops(kernel, original, face)? {
            if !slots.iter().any(|(_, e)| recess_of(e).is_some()) {
                loops.push(slots.into_iter().map(|(s, _)| s).collect());
                continue;
            }
            // from an edge that does not follow a recess: S's seam, as the rim is a closed one
            let follows = |i: usize| {
                let before = i.checked_sub(1).unwrap_or(slots.len() - 1);
                slots
                    .get(before)
                    .is_some_and(|(_, e)| recess_of(e).is_some())
            };
            let start = (0..slots.len()).find(|&i| !follows(i));
            let start = start.ok_or_else(|| missing("a side with a recess has no seam"))?;
            slots.rotate_left(start);
            // the pieces either side of a recess in one chain, every other edge in its own
            let mut chains: Vec<Vec<Slot>> = Vec::new();
            let mut after_recess = false;
            for (old, e) in slots {
                let of = recess_of(&e).and_then(|i| recesses.get(i).zip(holes.get_mut(i)));
                if let Some((r, hole)) = of {
                    after_recess = true;
                    if let Some(hole) = hole {
                        hole.sources.extend(old.sources);
                    } else {
                        let along = orient_along(kernel, &r.curve, &old)?;
                        *hole = Some(slot(r.curve.copy(kernel)?, None, along, old.sources));
                    }
                    continue;
                }
                match chains.last_mut() {
                    Some(chain) if after_recess => chain.push(old),
                    _ => chains.push(vec![old]),
                }
                after_recess = false;
            }
            let mut kept: Vec<Slot> = Vec::new();
            for chain in chains {
                match <[Slot; 1]>::try_from(chain) {
                    Ok([one]) => kept.push(one),
                    Err(pieces) => kept.push(join(kernel, original, pieces, tol, &mut joined)?),
                }
            }
            loops.push(kept);
        }
        for hole in holes {
            loops.push(vec![hole.ok_or_else(|| {
                missing("the side's offset has no edge along a recess")
            })?]);
        }
        let on = self.extended(kernel, face, notifications)?;
        self.replace_offset_face_on(kernel, face, Some(on), loops, notifications)?;
        Ok(joined)
    }

    /// F's offset rebuilt without its edges `arcs` with the recesses, the pieces of its rim
    /// either side of one the edge of `joined` that the side has there.
    fn rebuild_left_top(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        top: FaceId,
        arcs: &[EdgeId],
        joined: &[(Vec<EdgeId>, Curve)],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let face = self.offset_face_of(original, top)?;
        let mut loops = Vec::new();
        for slots in self.offset_loops(kernel, original, face)? {
            let mut kept: Vec<Slot> = Vec::new();
            let mut placed: Vec<Option<usize>> = joined.iter().map(|_| None).collect();
            for (old, e) in slots {
                if e.is_some_and(|e| arcs.contains(&e)) {
                    continue;
                }
                let of = joined
                    .iter()
                    .zip(&mut placed)
                    .find(|((edges, _), _)| e.is_some_and(|e| edges.contains(&e)));
                let Some(((_, curve), at)) = of else {
                    kept.push(old);
                    continue;
                };
                if let Some(one) = at.and_then(|i| kept.get_mut(i)) {
                    one.sources.extend(old.sources);
                } else {
                    let along = orient_along(kernel, curve, &old)?;
                    *at = Some(kept.len());
                    kept.push(slot(curve.copy(kernel)?, None, along, old.sources));
                }
            }
            loops.push(kept);
        }
        let on = self.extended(kernel, face, notifications)?;
        self.replace_offset_face_on(kernel, face, Some(on), loops, notifications)?;
        Ok(())
    }

    /// The surface of offset face `f` extended as far as its neighbours reach on it, on its own
    /// parameters, and its domain: the face's own still ends where its input face did.
    fn extended(
        &mut self,
        kernel: &mut Kernel,
        f: FaceId,
        notifications: &OffsetNotifications<'_>,
    ) -> Result<(Surface, Extent2d)> {
        let key = (notifications.result_key_of)(EntityRef::Face(f)).key.0;
        let margin = self.offset_extension_margin(f);
        let own = self
            .offset_brep_mut()
            .ok_or_else(|| missing("no offset B-rep"))?
            .face(f)?
            .surface
            .as_ref()
            .ok_or_else(|| missing("offset face without surface"))?
            .copy(kernel)?;
        let surface = self
            .get_create_extended_surface(kernel, key, &own, margin)?
            .copy(kernel)?;
        let domain = surface.natural_uv_domain_with_nurb(kernel)?;
        Ok((surface, domain))
    }

    /// W's offset rebuilt with the window in place of its edges with F and S, its seam run on
    /// to where the window starts.
    fn rebuild_left_wall(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        r: &LeftRecess,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let tol = original.tolerance();
        let w_face = self.offset_face_of(original, r.wall)?;
        let window = &r.curve;
        let on = self.extended(kernel, w_face, notifications)?;
        let start = window.evaluate_point(kernel, window.natural_interval().min())?;
        let mut loops = Vec::new();
        for slots in self.offset_loops(kernel, original, w_face)? {
            let old = slots
                .iter()
                .find(|(_, e)| e.is_some_and(|e| r.window.contains(&e)));
            let Some((old, _)) = old else {
                loops.push(slots.into_iter().map(|(s, _)| s).collect());
                continue;
            };
            let along = orient_along(kernel, window, old)?;
            let uv = whole_period(kernel, &on.0, &on.1, window, along, tol)?;
            let (uv_from, uv_to) = ends_2d(kernel, &uv, along)?;
            let mut new = Some(slot(window.copy(kernel)?, Some(uv), along, Vec::new()));
            let mut at = None;
            let mut sources = Vec::new();
            let mut kept: Vec<Slot> = Vec::new();
            let count = slots.len();
            let goes = |e: &Option<EdgeId>| {
                e.is_some_and(|e| r.window.contains(&e) || r.arcs.contains(&e))
            };
            let before: Vec<bool> = (0..count)
                .map(|i| {
                    let next = if i + 1 == count { 0 } else { i + 1 };
                    slots.get(next).is_some_and(|(_, e)| goes(e))
                })
                .collect();
            for ((old, e), up) in slots.into_iter().zip(before) {
                if goes(&e) {
                    if e.is_some_and(|e| r.window.contains(&e)) {
                        sources.extend(old.sources);
                    }
                    if let Some(new) = new.take() {
                        at = Some(kept.len());
                        kept.push(new);
                    }
                    continue;
                }
                if e != Some(r.seam) {
                    kept.push(old);
                    continue;
                }
                // the seam's use that runs up to the window, or the one back down from it
                let uv = old
                    .uv
                    .as_ref()
                    .ok_or_else(|| missing("seam without UV curve"))?;
                let (from, to) = ends(kernel, &old.curve, old.orientation)?;
                let (low, high) = ends_2d(kernel, uv, old.orientation)?;
                let (points, uvs) = if up {
                    ((from, start), (low, uv_from))
                } else {
                    ((start, to), (uv_to, high))
                };
                let flat = |p: Point2| Point3::new(p.x, p.y, 0.0);
                kept.push(slot(
                    Curve::from(BSplineCurve::create_line_segment(3, points.0, points.1)?),
                    Some(Curve::from(BSplineCurve::create_line_segment(
                        2,
                        flat(uvs.0),
                        flat(uvs.1),
                    )?)),
                    OrientType::Same,
                    old.sources,
                ));
            }
            if let Some(new) = at.and_then(|i| kept.get_mut(i)) {
                new.sources = sources;
            }
            loops.push(kept);
        }
        self.replace_offset_face_on(kernel, w_face, Some(on), loops, notifications)
            .map(|_| ())
    }
}
