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
//! the chain is not closed (the window would run into the recess's floor); another face that ends
//! F's rim, a flat down the side for one, is not proved clear of the window and of the rim
//! beside it ([`reach::band_within`]), or the new rim no longer reaches it; S's seam ends in the
//! recess, or the ruling between two faces that a seam split S's cone into does (the local
//! operation turns the seam clear, the two faces joined, and tries again); a corner of F away from
//! S, or a hole in F, is not proved to stay inside S's circle; any other surface.
//!
//! A move it takes on and that does not come out as a sound body is refused as if it had declined:
//! the local operation makes it again without this event and reports that refusal.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::covered_recess::{
    arc_through, edges_across, edges_with, ends_2d, orient_along, outward_normal, whole_period,
};
use super::open_lens::{ends, Slot};
use super::p1::OffsetExecutive;
use super::p2::OffsetNotifications;
use super::reach::{self, SectionsApart};
use super::step_gaps::is_no_section;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::intersect::api_intersectors::intersect_surfaces_within;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::cone::Cone;
use crate::surface::surface::Surface;
use crate::topology::brep::seam_turn::control_points;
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
    /// The corners of F, S and W: no image.
    corners: Vec<VertexId>,
    /// The other faces round F that S's circle in the new plane has left, or cuts a corner off.
    parted: Vec<FaceId>,
    /// W's own seam.
    seam: EdgeId,
    /// The closed curve in which S's surface and W's meet, from W's seam round to it.
    curve: Curve,
}

/// The kernel's fault: an offset loop or face this kernel made is not as the event it proved
/// has it (see the module notes).
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    SolidError::offset(OP, OffsetFailure::Defect { why })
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
        let Some(&next) = links.iter().find(|&&(s, t)| s == at || t == at) else {
            return Ok(None);
        };
        let mut taken = false;
        links.retain(|&link| {
            taken || {
                taken = link == next;
                !taken
            }
        });
        let (s, t) = next;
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
        return Err(defect("no piece of the rim beside a recess left behind, though the two pieces were just read from the side's offset loop"));
    };
    let Some((frame, radius, _, _)) = first.curve.is_arc(k, 10, tol)? else {
        return Err(defect("a piece of the rim is not round, though it lies where a plane cuts a cone square to it"));
    };
    // the frame turns the way the first piece's curve runs, the loop the way its slot does
    let along = first.orientation;
    let (start, _) = ends(k, &first.curve, along)?;
    let (_, end) = ends(k, &last.curve, last.orientation)?;
    let (from, to) = match along {
        OrientType::Same => (start, end),
        _ => (end, start),
    };
    let curve = arc_through(&frame, radius, from, to, tol)?;
    let sources: Vec<EdgeuseId> = chain.into_iter().flat_map(|s| s.sources).collect();
    let mut edges = Vec::new();
    for &u in &sources {
        edges.extend(crate::topology::edgeuse::p1::edge(original, u)?);
    }
    joined.push((edges, curve.copy(k)?));
    Ok(slot(curve, None, along, sources))
}

/// The curve of an intersection that found just one; `None` where it found none or several.
///
/// # Errors
///
/// `status`'s, but for the typed empty result: an intersection that failed says nothing about
/// where the surfaces meet.
fn one_curve(curves: Vec<Curve>, status: Result<()>) -> Result<Option<Curve>> {
    match status {
        Ok(()) => Ok(<[Curve; 1]>::try_from(curves).ok().map(|[curve]| curve)),
        Err(e) if is_no_section(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The closed curve in which the cone and the cylinder of `at` meet below the new plane, from the
/// cylinder's ruling through `from` round to it. The cone's radius is `d + r` at its lowest
/// point and `d - r` at its highest, `d` the distance between the axes and `r` the cylinder's
/// radius, so both surfaces are taken between those heights and a margin beyond that keeps the
/// cone off its tip. `None` where their intersection does not come out as that one curve.
///
/// # Errors
///
/// Those of the surfaces and of their intersection, but for one that finds no section.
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
    let Some(curve) = one_curve(curves, status)? else {
        return Ok(None);
    };
    let (start, end) = ends(k, &curve, OrientType::Same)?;
    let seam = flat(from - wall) - flat(start - wall);
    Ok((start.distance(end) <= tol && seam.length() <= tol).then_some(curve))
}

/// The faces across F's edges, other than those of `side` (S and the faces that go on from it) and
/// the wall `w`, that have a corner on F away from the side not proved to stay inside S's circle in
/// the new plane. Past the circle the side cuts that corner off: a recess left behind loses its
/// corners so, any other face an end this event does not make. A corner keeps its place in the
/// plane where its faces run along the move; no other is decided. An edge without a corner, a
/// hole's rim, is taken by its control points.
///
/// # Errors
///
/// Those of the topology queries and the surfaces' exact classes.
fn corners_cut_off(
    k: &Kernel,
    original: &Brep,
    f: FaceId,
    w: FaceId,
    side: &[FaceId],
    sections: &SectionsApart,
) -> Result<Vec<FaceId>> {
    let (of_side, others): (Vec<_>, Vec<_>) = edges_across(original, f)?
        .into_iter()
        .partition(|(_, across)| across.iter().any(|g| side.contains(g)));
    let mut rim: Vec<VertexId> = Vec::new();
    for (e, _) in of_side {
        let (from, to) = edge::start_end_vertices(original, e)?;
        rim.extend([from, to].into_iter().flatten());
    }
    let (axis, radius, _) = sections.side;
    let up = sections.up;
    let tol = original.tolerance();
    let inside = |p: Vec3| {
        let r = p - axis;
        (r - up * r.dot(up)).length() < radius - tol
    };
    let mut cut_off = Vec::new();
    for (e, across) in others {
        let (from, to) = edge::start_end_vertices(original, e)?;
        let mut kept = true;
        if from == to {
            kept = control_points(k, original, e)?.is_some_and(|all| all.into_iter().all(inside));
        }
        for v in [from, to].into_iter().flatten() {
            kept &= rim.contains(&v) || inside(crate::topology::vertex::point(original, v)?);
        }
        let on_rim = [from, to].iter().flatten().all(|v| rim.contains(v));
        for g in across {
            if g == w || cut_off.contains(&g) {
                continue;
            }
            let stays = kept
                && (on_rim
                    || match face2::surface(original, g)? {
                        Some(surface) => reach::runs_along(k, surface, up, axis, tol)?,
                        None => false,
                    });
            if !stays {
                cut_off.push(g);
            }
        }
    }
    Ok(cut_off)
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
        if !self.close_recesses {
            return Ok(());
        }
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
                found.extend(self.left_recess(k, original, f, new, w)?);
            }
        }
        // a face the new rim no longer reaches is a recess left behind too, or the rim has lost
        // an end this event does not make
        loop {
            let walls: Vec<FaceId> = found.iter().map(|r| r.wall).collect();
            found.retain(|r| r.parted.iter().all(|g| walls.contains(g)));
            if found.len() == walls.len() {
                break;
            }
        }
        for r in &found {
            self.edge_bounds.cover([], r.corners.iter().copied());
        }
        self.closed_a_recess = !found.is_empty();
        self.left_recesses = found;
        Ok(())
    }

    /// The recess with wall `w` in the rim of moved face `f`, where the move onto `new` leaves
    /// it behind; `None` otherwise.
    fn left_recess(
        &self,
        k: &Kernel,
        original: &Brep,
        f: FaceId,
        new: &Surface,
        w: FaceId,
    ) -> Result<Option<LeftRecess>> {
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
        let below = edges_with(&w_edges, s);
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
            face2::surface(original, g)?
                .ok_or_else(|| SolidError::offset(OP, OffsetFailure::FaceHasNoSurface { face: g }))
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
        let Some(parted) = self.holds_window(k, original, [f, s, w], &corners, &sections)? else {
            return Ok(None);
        };
        let recess = LeftRecess {
            moved: f,
            side: s,
            wall: w,
            arcs,
            window: below,
            corners,
            parted,
            seam,
            curve,
        };
        Ok(Some(recess))
    }

    /// The faces that end F's rim beside S and that S's circle in the new plane has left, or only
    /// touches, and those that lose a corner of F to it ([`corners_cut_off`]); `None` where S,
    /// extended to the new plane, is not proved to hold the whole window. That takes, of every
    /// other face that ends F's rim (a flat down the side, another recess), that it stays and has
    /// within its material:
    /// - the recess's cylinder, from the old plane up to the window's top (the window's part below
    ///   the old plane is S's own edge already);
    /// - the new rim at the angles of the recess's `corners` about S's axis, so that the pieces of
    ///   the rim either side of the recess still run the way they did.
    ///
    /// A face beside S on S's own cone, the two split along a ruling (the cone's seam, where a
    /// flat has taken the rest of the turn), is more of the same side: the ruling is to pass clear
    /// of the same bands, and the faces that end the rim on that face's far side count as S's do.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the normals and the surfaces' exact classes.
    fn holds_window(
        &self,
        k: &Kernel,
        original: &Brep,
        [f, s, w]: [FaceId; 3],
        corners: &[VertexId],
        sections: &SectionsApart,
    ) -> Result<Option<Vec<FaceId>>> {
        let ((axis, radius, slope), (centre, r)) = (sections.side, sections.wall);
        let up = sections.up;
        let away = |p: Vec3| (p - axis) - up * (p - axis).dot(up);
        // each a cylinder about `up` and a stretch of heights over its centre
        let window_top = (away(centre).length() - r - radius) / slope;
        let mut bands = vec![(sections.wall, [-sections.rise, window_top])];
        for &v in corners {
            let towards = away(crate::topology::vertex::point(original, v)?).unitize()?;
            bands.push(((axis + towards * radius, 0.0), [0.0, 0.0]));
        }
        let tol = original.tolerance();
        let Some(own) = face2::surface(original, s)? else {
            return Ok(None);
        };
        let mut parted = Vec::new();
        // S and the faces that go on from it on its cone
        let mut side = vec![s];
        let mut next = 0;
        while let Some(&piece) = side.get(next) {
            next += 1;
            let edges = edges_across(original, piece)?;
            let mut rim: Vec<VertexId> = Vec::new();
            for (e, across) in &edges {
                if across.contains(&f) {
                    let (from, to) = edge::start_end_vertices(original, *e)?;
                    rim.extend([from, to].into_iter().flatten());
                }
            }
            for (e, across) in edges {
                let (from, to) = edge::start_end_vertices(original, e)?;
                let ends = [from, to];
                if !ends.iter().flatten().any(|v| rim.contains(v)) {
                    continue;
                }
                for g in across {
                    if g == f || g == w || side.contains(&g) {
                        continue;
                    }
                    let (Some(surface), Some(outward)) = (
                        face2::surface(original, g)?,
                        outward_normal(k, original, g)?,
                    ) else {
                        return Ok(None);
                    };
                    if self.moved_faces.contains(&g) {
                        return Ok(None);
                    }
                    let heights = [-sections.rise, 0.0];
                    if reach::one_cone(k, [own, surface], axis, up, heights, tol)? {
                        let straight = matches!(
                            edge::curve(original, e)?.map(Curve::kind),
                            Some(CurveKind::Line(_))
                        );
                        let mut clear = straight;
                        for v in ends.into_iter().flatten() {
                            // the half plane from the axis through the ruling
                            let along =
                                away(crate::topology::vertex::point(original, v)?).unitize()?;
                            clear &= bands.iter().all(|&((at, r), _)| {
                                let at = away(at);
                                let off = at - along * at.dot(along).max(0.0);
                                off.length() - r > tol
                            });
                        }
                        if !clear {
                            return Ok(None);
                        }
                        side.push(g);
                        continue;
                    }
                    for &(band, heights) in &bands {
                        if !reach::band_within(k, surface, outward, up, band, heights, tol)? {
                            return Ok(None);
                        }
                    }
                    let circle = (axis, radius);
                    if reach::band_within(k, surface, outward, up, circle, [0.0, 0.0], -tol)? {
                        parted.push(g);
                    }
                }
            }
        }
        parted.extend(corners_cut_off(k, original, f, w, &side, sections)?);
        Ok(Some(parted))
    }

    /// Rebuilds the offsets round every recess the move leaves behind (see the module notes),
    /// all of a face's recesses at once: a loop closes only without any of them. Run once
    /// every edge is mated, before the loop gaps are closed.
    ///
    /// # Errors
    ///
    /// Those of the face builds, the drops and the deletions; [`OffsetFailure::Defect`] where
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
        for slots in self.offset_loops(kernel, original, face)? {
            if !slots.iter().any(|(_, e)| recess_of(e).is_some()) {
                loops.push(slots.into_iter().map(|(s, _)| s).collect());
                continue;
            }
            // from an edge neither along a recess nor next after one: S's seam, as the rim is closed
            let mut after = slots.last().is_some_and(|(_, e)| recess_of(e).is_some());
            let start = slots.iter().position(|(_, e)| {
                let along = recess_of(e).is_some();
                let next_after = std::mem::replace(&mut after, along);
                !along && !next_after
            });
            let start = start.ok_or_else(|| defect("a side with a recess left behind has no edge but its rim, though a cone's side has a seam"))?;
            let (before, from): (Vec<_>, Vec<_>) =
                slots.into_iter().enumerate().partition(|&(i, _)| i < start);
            // the pieces either side of a recess in one chain, every other edge in its own
            let mut chains: Vec<Vec<Slot>> = Vec::new();
            let mut after_recess = false;
            for (_, (old, e)) in from.into_iter().chain(before) {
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
                defect("the side's offset has no edge along a recess left behind, though its input face has one and every edge is mated")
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
            .ok_or_else(|| defect("no offset body, though every edge of it is mated"))?
            .face(f)?
            .surface
            .as_ref()
            .ok_or_else(|| {
                defect("an offset face without a surface, though each is made from one")
            })?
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
                    .ok_or_else(|| defect("the wall's offset has a seam without a UV curve, though mating gives every edge use one"))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::intersect::IntersectFailure;

    /// The recess of `solidcore-ops`' `a_cones_top_rises_past_its_rim_notch` in the top raised to
    /// z = 58: the cone's circle there is r 7.6 and shrinks by 0.3 per unit up, the cylinder is
    /// r 1.2 about a line 10 out.
    fn apart() -> SectionsApart {
        SectionsApart {
            up: Vec3::new(0.0, 0.0, 1.0),
            rise: 8.0,
            side: (Vec3::new(0.0, 0.0, 58.0), 7.6, -0.3),
            wall: (Vec3::new(0.0, 10.0, 58.0), 1.2),
        }
    }

    /// The window starts where the cone's radius is that of the cylinder's ruling through `from`.
    #[test]
    fn the_window_starts_on_the_walls_seam() {
        let k = Kernel::default();
        let from = Point3::new(1.2, 10.0, 40.0);
        let found = window(&k, &apart(), from, 1e-5).unwrap().unwrap();
        let start = found
            .evaluate_point(&k, found.natural_interval().min())
            .unwrap();
        let height = (25.0 - crate::math::det::hypot(1.2, 10.0)) / 0.3;
        let want = Point3::new(1.2, 10.0, height);
        assert!(start.distance(want) < 1e-5, "{start:?}");
    }

    /// No section is a move without a window; an intersection that failed is passed on.
    #[test]
    fn a_failed_intersection_is_not_a_missing_window() {
        let none = SolidError::intersect(OP, IntersectFailure::NoIntersection);
        assert!(matches!(one_curve(Vec::new(), Err(none)), Ok(None)));
        let failed = one_curve(Vec::new(), Err(defect("a step of the intersection")));
        assert!(
            matches!(
                failed.as_ref().map_err(SolidError::offset_failure),
                Err(Some(OffsetFailure::Defect { .. }))
            ),
            "{failed:?}"
        );
    }

    /// A rim without its pieces is the kernel's fault, not the caller's.
    #[test]
    fn a_rim_without_pieces_is_a_defect() {
        let k = Kernel::default();
        let e = join(&k, &Brep::default(), Vec::new(), 1e-5, &mut Vec::new())
            .err()
            .unwrap();
        assert!(
            matches!(e.offset_failure(), Some(OffsetFailure::Defect { .. })),
            "{e:?}"
        );
    }
}
