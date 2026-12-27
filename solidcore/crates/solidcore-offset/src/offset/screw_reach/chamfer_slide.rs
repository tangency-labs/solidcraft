//! The corners of a thread on its ends, and what they slide past. An end is a chamfer, or a
//! plane across the thread; both are called the chamfer below.
//!
//! A flank and a land meet on a helix, and a chamfer cuts it at a corner. The helix rises a
//! pitch in a turn, so a small move of the chamfer or the flank takes the corner a long way
//! round: about twenty times as far as it moves up. A stored thread is cut into pieces at fixed
//! angles, where its lands were made in parts and where a land's or a chamfer's own seam runs.
//! A corner that passes such an angle leaves its piece: the piece's edge closes, or runs on over
//! a seam with no vertex there. The angles stay where they are, as the pieces' surfaces only
//! change radius or move along the axis.
//!
//! A piece's ends are the surface's parameterisation, not features of the body, so the pieces
//! can be joined, and a seam turned, before the move ([`ChamferSlides::rechart`]).
//! Deviations: new construction; all walks are bounded by the thread's edges.

use super::{Result, Surface};
use crate::curve::curve::CurveKind;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{det, Vec3};
use crate::query::face::p1::surface_comparison_extent;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::seam_turn::{
    cone_seam_in_vertex_gap, join_across_seam, ruling_split, turn_seam,
};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};
use solidcore_kernel::blend::fillet_section::interval::Ivl;
use std::collections::BTreeMap;
use std::f64::consts::TAU;

/// The angles a corner takes about the screw axis during the move, from where it stands.
#[derive(Clone, Copy, Debug)]
pub(super) struct Slide {
    from: f64,
    to: f64,
}

impl Slide {
    /// A corner that ends `across` from where it starts, having turned by at most `travel` in
    /// all: what it turns beyond `across` it turns there and back, so it is never farther
    /// outside the two ends than half of that.
    pub(super) fn new(across: Ivl, travel: f64) -> Self {
        let beyond = (0.5 * (travel - across.mig())).max(0.0);
        Self {
            from: across.lo.min(0.0) - beyond,
            to: across.hi.max(0.0) + beyond,
        }
    }

    /// Whether the corner may come within `margin` of an angle `offset` from where it stands.
    fn reaches(self, offset: f64, margin: f64) -> bool {
        !(offset < self.from - margin || offset > self.to + margin)
    }

    /// [`Self::reaches`] for an angle met again every turn.
    fn reaches_seam(self, offset: f64, margin: f64) -> bool {
        self.to - self.from >= TAU
            || [offset - TAU, offset, offset + TAU]
                .into_iter()
                .any(|offset| self.reaches(offset, margin))
    }
}

/// What the corners on a thread's chamfers may slide past.
#[derive(Debug, Default)]
pub(in crate::offset) struct ChamferSlides {
    /// Edges between two pieces of one land.
    splits: Vec<EdgeId>,
    /// Lands and chamfers whose own seam is passed.
    seams: Vec<FaceId>,
    /// A corner passes something else.
    blocked: bool,
}

fn add<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// The angle about `axis` from `from` to `to`, both measured from the axis, in (-pi, pi].
fn angle_between(axis: Vec3, from: Vec3, to: Vec3) -> f64 {
    let across = |v: Vec3| v - axis * v.dot(axis);
    let (from, to) = (across(from), across(to));
    det::atan2(axis.dot(from.cross(to)), from.dot(to))
}

/// Whether an edge between two pieces of the flank `walls` ends at `at`.
fn cuts_flank(body: &Brep, at: VertexId, walls: &[FaceId]) -> Result<bool> {
    for edge in vertex::edges(body, at, None)? {
        let faces = edge::faces(body, edge, None)?;
        if faces.len() == 2 && faces.iter().all(|face| walls.contains(face)) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl ChamferSlides {
    pub(in crate::offset) fn is_empty(&self) -> bool {
        self.splits.is_empty() && self.seams.is_empty() && !self.blocked
    }

    /// Notes what the corners of the flank `walls` on the chamfer `chamfer` slide past.
    /// `labels` names the lands' pieces 0 and 1, the inner and the outer; `corners` is each
    /// land's slide in that order; `rise` the axial rise per radian; `sway` how far a section
    /// of the flank itself may turn, its points moving off the station they are cut at.
    #[allow(clippy::too_many_arguments)] // the thread, one of its ends and the slides there
    pub(super) fn note(
        &mut self,
        body: &Brep,
        walls: &[FaceId],
        chamfer: FaceId,
        labels: &BTreeMap<FaceId, usize>,
        [origin, axis]: [Vec3; 2],
        [rise, sway]: [f64; 2],
        corners: &[Slide],
    ) -> Result<()> {
        let axis = axis.unitize()?;
        // a height off by the tolerances turns the corner by that over the rise
        let margin = 8.0 * body.tolerance() / rise.abs();
        for &wall in walls {
            let edges = face_edges(body, wall)?;
            for &end in &edges {
                if !edge::faces(body, end, None)?.contains(&chamfer) {
                    continue;
                }
                let (a, b) = edge::start_end_vertices(body, end)?;
                for corner in [a, b].into_iter().flatten() {
                    let land = vertex::faces(body, corner)?.into_iter().find_map(|face| {
                        let slide = labels.get(&face).and_then(|&label| corners.get(label))?;
                        Some((face, *slide))
                    });
                    // (a vertex where the chamfer's seam cuts the edge is no corner)
                    let Some((land, slide)) = land else {
                        continue;
                    };
                    let at = vertex::point(body, corner)?;
                    for face in [land, chamfer] {
                        let cone = match body.face(face)?.surface.as_ref().map(Surface::kind) {
                            Some(SurfaceKind::Cone(cone)) => cone,
                            // (an end plane has no seam)
                            Some(SurfaceKind::Plane(_)) if face == chamfer => continue,
                            _ => {
                                self.blocked = true;
                                continue;
                            }
                        };
                        let frame = cone.rev().position();
                        let (sin, cos) = det::sin_cos(cone.rev().start_angle_deg().to_radians());
                        let seam = frame.x_axis() * cos + frame.y_axis() * sin;
                        if slide.reaches_seam(angle_between(axis, at - origin, seam), margin) {
                            add(&mut self.seams, face);
                        }
                    }
                    // Where the flank is cut in pieces, the cut runs across its curve on the
                    // chamfer too, at the angle it has on the land.
                    let cut = [a, b].into_iter().flatten().find(|v| *v != corner);
                    if let Some(cut) = cut {
                        let to = vertex::point(body, cut)? - origin;
                        if cuts_flank(body, cut, walls)?
                            && slide
                                .reaches_seam(angle_between(axis, at - origin, to), margin + sway)
                        {
                            self.blocked = true;
                        }
                    }
                    for &rail in &edges {
                        let (a, b) = edge::start_end_vertices(body, rail)?;
                        if rail == end
                            || ![a, b].contains(&Some(corner))
                            || !edge::faces(body, rail, None)?.contains(&land)
                        {
                            continue;
                        }
                        let Some(other) = [a, b].into_iter().flatten().find(|v| *v != corner)
                        else {
                            self.blocked = true;
                            continue;
                        };
                        let turn = (vertex::point(body, other)? - at).dot(axis) / rise;
                        if cuts_flank(body, other, walls)? {
                            self.blocked |= slide.reaches(turn, margin + sway);
                        } else if slide.reaches(turn, margin) {
                            self.note_split(body, other, land, labels)?;
                        }
                    }
                    // The other way round the corner eats into the land's arc on the chamfer,
                    // which may end at a split of the land too. (Its end at the other flank is
                    // that flank's corner: the flats are proved to stay open.)
                    for arc in face_edges(body, land)? {
                        let (a, b) = edge::start_end_vertices(body, arc)?;
                        if ![a, b].contains(&Some(corner))
                            || !edge::faces(body, arc, None)?.contains(&chamfer)
                        {
                            continue;
                        }
                        let Some(other) = [a, b].into_iter().flatten().find(|v| *v != corner)
                        else {
                            continue;
                        };
                        let Some(split) = land_split_at(body, other, land, labels)? else {
                            continue;
                        };
                        let to = vertex::point(body, other)? - origin;
                        if slide.reaches_seam(angle_between(axis, at - origin, to), margin) {
                            add(&mut self.splits, split);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Joins the pieces and turns the seams the corners slide past, on the same surfaces.
    /// `false` where one cannot be; the caller works on a copy.
    ///
    /// # Errors
    /// Those of the joins and the turns.
    pub(in crate::offset) fn rechart(self, k: &mut Kernel, body: &mut Brep) -> Result<bool> {
        if self.blocked {
            return Ok(false);
        }
        let mut joined = Vec::new();
        for edge in self.splits {
            let Some(faces) = join_pieces(k, body, edge)? else {
                return Ok(false);
            };
            joined.extend(faces);
        }
        for face in self.seams {
            // (the joined pieces' seam was put clear of every corner)
            if joined.contains(&face) {
                continue;
            }
            let Some(surface) = body.face(face).ok().and_then(|face| face.surface.clone()) else {
                continue;
            };
            let Some(turned) = cone_seam_in_vertex_gap(k, body, &[face], &surface)? else {
                return Ok(false);
            };
            turn_seam(k, body, face, turned)?;
        }
        Ok(true)
    }

    /// The end `at` of a land's edge is passed: the edge there between two pieces of the land.
    /// A seam of the land's own is noted as one.
    fn note_split(
        &mut self,
        body: &Brep,
        at: VertexId,
        land: FaceId,
        labels: &BTreeMap<FaceId, usize>,
    ) -> Result<()> {
        if let Some(split) = land_split_at(body, at, land, labels)? {
            add(&mut self.splits, split);
            return Ok(());
        }
        for edge in vertex::edges(body, at, None)? {
            if edge::faces(body, edge, None)?.as_slice() == [land] {
                add(&mut self.seams, land);
                return Ok(());
            }
        }
        self.blocked = true;
        Ok(())
    }
}

/// The edge at `at` between two pieces of the land that `land` is one of.
fn land_split_at(
    body: &Brep,
    at: VertexId,
    land: FaceId,
    labels: &BTreeMap<FaceId, usize>,
) -> Result<Option<EdgeId>> {
    let label = labels.get(&land);
    for edge in vertex::edges(body, at, None)? {
        if let [a, b] = *edge::faces(body, edge, None)?.as_slice() {
            if a != b && labels.get(&a) == label && labels.get(&b) == label {
                return Ok(Some(edge));
            }
        }
    }
    Ok(None)
}

/// Whether `edge` runs straight between its vertices `ends`: a line, or a spline whose control
/// points all lie on one, as the seam that joining faces completes on a wall is.
fn is_straight(k: &Kernel, body: &Brep, edge: EdgeId, ends: [VertexId; 2]) -> Result<bool> {
    let spline = match edge::curve(body, edge)?.map(crate::curve::curve::Curve::kind) {
        Some(CurveKind::Line(_)) => return Ok(true),
        Some(CurveKind::BSpline(spline)) if !spline.is_rational()? => spline,
        _ => return Ok(false),
    };
    let from = vertex::point(body, ends[0])?;
    let along = (vertex::point(body, ends[1])? - from).unitize()?;
    Ok(spline.control_points()?.iter().all(|p| {
        let off = Vec3::new(p.x, p.y, p.z) - from;
        off.cross(along).length() <= k.tolerances.zone_tol_3d
    }))
}

/// Joins the two pieces of a land across `edge` into one face, and says which two they were.
/// `None` where they are not one cylinder split along a ruling.
///
/// # Errors
/// Those of the queries, the turns and the join.
fn join_pieces(k: &mut Kernel, body: &mut Brep, edge: EdgeId) -> Result<Option<[FaceId; 2]>> {
    if let Some(split) = ruling_split(k, body, edge, &[])? {
        join_across_seam(k, body, split.edge, split.faces, split.ends, &split.turned)?;
        return Ok(Some(split.faces));
    }
    // Pieces that go all the way round leave no gap for the seam. It then crosses the joined
    // piece where no vertex lies, as it crosses any land longer than a turn.
    let faces = edge::faces(body, edge, None)?;
    let (&[f, g], (Some(s), Some(z))) = (faces.as_slice(), edge::start_end_vertices(body, edge)?)
    else {
        return Ok(None);
    };
    if f == g || s == z || !is_straight(k, body, edge, [s, z])? {
        return Ok(None);
    }
    for other in face_edges(body, f)? {
        if other != edge && edge::faces(body, other, None)?.contains(&g) {
            return Ok(None);
        }
    }
    let (Some(first), Some(second)) = (
        body.face(f)?.surface.as_ref(),
        body.face(g)?.surface.as_ref(),
    ) else {
        return Ok(None);
    };
    let (SurfaceKind::Cone(cone), SurfaceKind::Cone(next)) = (first.kind(), second.kind()) else {
        return Ok(None);
    };
    let (_, region) = surface_comparison_extent(k, body, f, body, g)?;
    let (at, there) = (cone.rev().position(), next.rev().position());
    if !cone.is_cylinder()
        || !next.is_cylinder()
        || cone.inside_out() != next.inside_out()
        || at.z_axis().dot(there.z_axis()) <= 0.0
        || first.same_analytic_surface(second, k.tolerances.zone_tol_3d, &region) != Some(true)
    {
        return Ok(None);
    }
    // the first piece's cylinder, as high as both
    let up = (there.origin() - at.origin()).dot(at.z_axis());
    let (own, theirs) = (cone.rev().step_uv_domain(), next.rev().step_uv_domain());
    let mut closed = (**cone).clone();
    closed.adjust_step_uv_domain(
        k,
        &Extent2d::from_bounds(
            own.u_min(),
            own.v_min().min(theirs.v_min() + up),
            own.u_max(),
            own.v_max().max(theirs.v_max() + up),
        ),
    )?;
    let Some(turned) = cone_seam_in_vertex_gap(k, body, &[f, g], &Surface::from(closed))? else {
        return Ok(None);
    };
    join_across_seam(k, body, edge, [f, g], [s, z], &turned)?;
    Ok(Some([f, g]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The turns of the M10x1.5 hole of ten millimetres in degrees, its root corner 11.52 from
    /// the split it moves towards: moved by 0.05 it turns 11.91 and passes, by 0.04 it does not.
    #[test]
    fn a_corner_passes_the_split_ahead_and_not_the_one_behind() {
        let degrees = |x: f64| x.to_radians();
        let turned = |x: f64| Slide::new(Ivl::from(degrees(x)), degrees(x.abs() + 0.1));
        let margin = degrees(0.01);
        assert!(turned(-11.91).reaches(degrees(-11.52), margin));
        assert!(!turned(-9.53).reaches(degrees(-11.52), margin));
        assert!(!turned(11.91).reaches(degrees(-11.52), margin));
        // a seam a hair short of a turn ahead is a hair behind
        assert!(turned(-11.91).reaches_seam(degrees(350.0), margin));
        assert!(!turned(-11.91).reaches_seam(degrees(340.0), margin));
        // a corner that turns more than it ends up may have been past either end
        let wandering = Slide::new(Ivl::from(degrees(10.0)), degrees(30.0));
        assert!(wandering.reaches(degrees(-9.9), 0.0));
        assert!(!wandering.reaches(degrees(-10.1), 0.0));
    }

    #[test]
    fn an_angle_is_measured_about_the_axis_and_signed_by_it() {
        let from = Vec3::new(2.0, 0.0, 7.0);
        let to = Vec3::new(0.0, 3.0, -1.0);
        let quarter = std::f64::consts::FRAC_PI_2;
        assert!((angle_between(Vec3::Z, from, to) - quarter).abs() < 1e-15);
        assert!((angle_between(-Vec3::Z, from, to) + quarter).abs() < 1e-15);
    }
}
