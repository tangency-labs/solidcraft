//! An End whose end face runs on smoothly into the next face before the round's rail ends.
//!
//! A slot cut through a plate and the wall on it, its upright edge rounded, leaves such an end: the
//! straight rim of the slot is rounded, and the round ends on the upright's round F, which runs on
//! into the wall H across a smooth seam. The rim's face S narrows to a point there, between the rim
//! and F's foot on S. A small round's rail on S ends on that foot. A larger one passes the foot's
//! far end W and ends on H's foot, so no one face holds the End.
//!
//! F and H are one smooth surface along the seam, and both run on past W under S. The round cuts
//! the seam's line, run on past W, at S': the rib runs on F to S' and on H from there, and the cap
//! is one face on each, split along the line from S' to W ([`SeamEnd`]). Its edge on S is in two
//! pieces, on F's foot and on H's, meeting at W ([`cap_edges_past`]). That is the Roll-over's End
//! across the cliff's tangent seam ([`crate::blend::blend_corner::rollover::seam_end`]), with a
//! round's cylinder in place of its torus.
//!
//! S' is in closed form: the round of a straight edge between two planes is a cylinder, and a line
//! meets a cylinder in a quadratic. A chamfer there is the plane through its two contacts, which a
//! line meets in a linear equation; all else is the same for both, and "round" below is either.
//! Which End is built is read off the geometry before the trace:
//! W lies on the strip of S that the round takes off ([`run_on_seam`]), and the rail on the round's
//! other face G stays on G up to F run on ([`rail_stays_on_face`]). Where G stops short of that, at
//! the inner corner of a narrow slot, the round has no such End and is as before.
//!
//! Not upstream. No recursion.

use super::{cylinder_of, tangent_leaving, turned_back_vertex, TurnedBack};
use crate::blend::blend_corner::end::side_edgeuse_across_end_face_run_on;
use crate::blend::blend_corner::rollover::SeamEnd;
use crate::blend::fillet_geom::p1::{FilletBrep, FilletCornerId, FilletEdgeType};
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSurfaceGenerator, FilletSurfaceGeneratorType,
};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::fillet_tangent_rollover::planar_section;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "blend::fillet_corner::topology::nx1_end::run_on";

/// The section of a [`Round`] between its contacts.
enum Profile {
    /// A round's: the arc of this radius about the centre.
    Arc(f64),
    /// A chamfer's: the chord.
    Chord,
}

/// The round or the chamfer of a straight edge between two planes, as the cylinder or the plane it
/// lies on.
struct Round {
    /// A point of the axis.
    centre: Point3,
    /// The axis's unit direction, the edge's.
    axis: Vec3,
    profile: Profile,
    /// The round's contacts on the two faces, in the section through `centre`: S's first.
    contacts: [Point3; 2],
}

impl Round {
    /// `v` without its part along the axis.
    fn across(&self, v: Vec3) -> Vec3 {
        v - self.axis * v.dot(self.axis)
    }

    /// How far `p`, a point of the first contact's face, lies from the rail there towards the
    /// round's edge, `edge_point` a point of that edge; `None` where the edge is on the rail.
    fn inside_rail(&self, p: Point3, edge_point: Point3) -> Option<f64> {
        let [rail, _] = self.contacts;
        let towards_edge = self.across(edge_point - rail).unitize().ok()?;
        Some((p - rail).dot(towards_edge))
    }

    /// Whether `p` lies on the strip of the first contact's face that the round takes off, by
    /// more than `tol`.
    fn takes_off(&self, p: Point3, edge_point: Point3, tol: f64) -> bool {
        self.inside_rail(p, edge_point).is_some_and(|d| d > tol)
    }

    /// Whether `p` lies past the rail on what the round leaves of that face, by more than `tol`.
    fn leaves(&self, p: Point3, edge_point: Point3, tol: f64) -> bool {
        self.inside_rail(p, edge_point).is_some_and(|d| d < -tol)
    }

    /// How far along the unit `along` the line from `from`, a point outside the round, first meets
    /// the cylinder or the plane the round lies on; `None` where it does not.
    fn distance_along(&self, from: Point3, along: Vec3) -> Option<f64> {
        match self.profile {
            Profile::Arc(radius) => self.distance_to_cylinder(radius, from, along),
            Profile::Chord => {
                let [first, second] = self.contacts;
                let normal = self.axis.cross(second - first);
                Some((first - from).dot(normal) / along.dot(normal))
            }
        }
    }

    /// [`Round::distance_along`] to the cylinder of `radius`.
    ///
    /// With `w` and `a` the parts of `from - centre` and `along` square to the axis, the line's
    /// point at `t` is on the cylinder where `|w + t a| = radius`. `from` is outside it, so the
    /// first root ahead is the nearer one, taken in the form without cancellation.
    fn distance_to_cylinder(&self, radius: f64, from: Point3, along: Vec3) -> Option<f64> {
        let (w, a) = (self.across(from - self.centre), self.across(along));
        let (aa, half_b) = (a.dot(a), w.dot(a));
        // (as a product: near a rail the squares' difference would lose the gap)
        let gap = w.length() - radius;
        let c = gap * (gap + 2.0 * radius);
        // ahead of `from`, outside and towards the axis
        let closing = c > 0.0 && half_b < 0.0;
        if !closing {
            return None;
        }
        let disc = half_b * half_b - aa * c;
        if disc.is_nan() || disc <= 0.0 {
            return None;
        }
        Some(c / (disc.sqrt() - half_b))
    }

    /// Where the line from `from` along the unit `along` first meets the round, strictly between
    /// its rails by more than `tol`; `None` where it does not, or only within `tol` of `from`.
    fn first_crossing(&self, from: Point3, along: Vec3, tol: f64) -> Option<Point3> {
        let t = self.distance_along(from, along)?;
        if !(t > tol && t.is_finite()) {
            return None;
        }
        let at = from + along * t;
        let [first, second] = self.contacts.map(|p| self.across(p - self.centre));
        let q = self.across(at - self.centre);
        let n = first.cross(second);
        let between = first.cross(q).dot(n) > 0.0
            && q.cross(second).dot(n) > 0.0
            && q.distance(first) > tol
            && q.distance(second) > tol;
        between.then_some(at)
    }
}

/// An End split across the seam its end face runs on over ([`run_on_seam`]).
#[derive(Debug, Clone, Copy)]
pub(super) struct RunOn {
    /// The seam's far end W on S, the next face H and the split S'.
    pub(super) seam: SeamEnd,
    /// The edge between S and H, which the rail on S ends on.
    pub(super) foot: EdgeId,
}

/// The two edges of the cap along S, from `ends[0]` to `ends[1]` through W: each on one of the
/// part's edges `originals`, whose other faces are `faces`, in the same order. The first of them
/// ends at W, where the cap is split.
///
/// # Errors
/// Those of the fillet B-rep's records.
pub(super) fn cap_edges_past(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: FilletCornerId,
    far: VertexId,
    ends: [VertexId; 2],
    originals: [EdgeId; 2],
    faces: [FaceId; 2],
) -> Result<(VertexId, [EdgeId; 2])> {
    let ([from, to], [first, second], [on_first, on_second]) = (ends, originals, faces);
    let at_far = TurnedBack {
        far,
        edge: first,
        face: on_first,
    };
    let middle = turned_back_vertex(k, pseudo, corner, at_far)?;
    let mut piece = |from, to, original, face| -> Result<EdgeId> {
        let e = pseudo.make_fillet_edge(Some(from), Some(to), Some(corner))?;
        let record = pseudo.fillet_edge_mut(e)?;
        record.set_fillet_edge_type(FilletEdgeType::OnEdge);
        record.set_original_edge(Some(original));
        record.set_original_face(Some(face));
        Ok(e)
    };
    let pieces = [
        piece(from, middle, first, on_first)?,
        piece(middle, to, second, on_second)?,
    ];
    Ok((middle, pieces))
}

/// Whether the edge `e` of a plane face of unit normal `normal` is proved to keep off the segment
/// `ends` of that plane by more than `tol`: along one direction of the plane, the points whose hull
/// holds the edge's curve ([`crate::curve::curve::Curve::piece_hull_points`], each with its error)
/// all lie before both ends or all past them, so the curve and the segment do too. The directions
/// tried are square to the edge's chord, square to and along the segment, and from the hull's middle
/// to the segment's. `false` where none tells them apart, and for a curve without such a hull.
///
/// # Errors
/// Those of the topology queries.
fn edge_keeps_off(
    target: &Brep,
    e: EdgeId,
    ends: [Point3; 2],
    normal: Vec3,
    tol: f64,
) -> Result<bool> {
    let ivl = edge::interval(target, e)?;
    let Some(hull) = edge::curve(target, e)?.and_then(|c| c.piece_hull_points(&ivl)) else {
        return Ok(false);
    };
    let (Some(&(first, _)), Some(&(last, _))) = (hull.first(), hull.last()) else {
        return Ok(false);
    };
    let [a, b] = ends;
    let size = hull
        .iter()
        .map(|&(p, _)| p)
        .chain(ends)
        .flat_map(|p| [p.x.abs(), p.y.abs(), p.z.abs()])
        .fold(0.0_f64, f64::max);
    let clear = tol + crate::nurbs::math::gamma(16) * size;
    // each hull point's offset from the first, so the middle's rounding is the hull's
    let count = f64::from(u32::try_from(hull.len()).unwrap_or(u32::MAX));
    let middle = hull
        .iter()
        .fold(Vec3::ZERO, |sum, &(p, _)| sum + (p - first) / count);
    let across = [normal.cross(last - first), normal.cross(b - a), b - a];
    let apart = (a - first) * 0.5 + (b - first) * 0.5 - middle;
    for direction in across.into_iter().chain([apart]) {
        let Ok(u) = direction.unitize() else {
            continue;
        };
        let (low, high) = hull
            .iter()
            .map(|&(p, error)| ((p - a).dot(u), error))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), (h, e)| {
                (low.min(h - e), high.max(h + e))
            });
        let far = (b - a).dot(u);
        if low > far.max(0.0) + clear || high < far.min(0.0) - clear {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the rail of `round` on the plane G (`face`) stays on G up to its end, where it meets the
/// line of the tangent seam `seam` between G and the end face run on past the corner's vertex
/// `vertex`: `end_face` holds that line up to there, and no edge of G is on the line from the vertex
/// to that end, or on the rail from the vertex's section to it where it runs past that, each proved
/// ([`edge_keeps_off`]).
/// Of G's two edges at the vertex, the round's own edge `blended` is a line there that the rail
/// is parallel to, and the seam lies behind the vertex. `false` where the rail does not meet the line
/// past the vertex, or a proof fails.
///
/// # Errors
/// Those of the topology queries and the evaluations; a cancellation.
#[allow(clippy::too_many_arguments)] // the round, its face and the corner there
fn rail_stays_on_face(
    k: &Kernel,
    target: &Brep,
    round: &Round,
    [face, end_face]: [FaceId; 2],
    [blended, seam]: [EdgeId; 2],
    vertex: VertexId,
    tol: f64,
) -> Result<bool> {
    let Some(Ok(past)) = tangent_leaving(k, target, seam, vertex)?.map(|t| (-t).unitize()) else {
        return Ok(false);
    };
    let from = target.vertex(vertex)?.point;
    // G holds the axis's direction, the rail and the seam: the seam's part square to the axis
    // is as far from the vertex at the rail's end as the rail is
    let [_, rail] = round.contacts;
    let (off, to_rail) = (round.across(past), round.across(rail - from));
    let reach = to_rail.dot(off) / off.dot(off);
    if !(reach > tol && reach.is_finite()) {
        return Ok(false);
    }
    let end = from + past * reach;
    let Ok(normal) = round.axis.cross(off).unitize() else {
        return Ok(false);
    };
    if !continuation_holds(target, end_face, from, end, tol)? {
        return Ok(false);
    }
    // on an end face that leans back over the edge the rail ends before the vertex's section, where
    // the rails' own judgement holds
    let Some(into) = tangent_leaving(k, target, blended, vertex)? else {
        return Ok(false);
    };
    let runs_past = (end - from).dot(into) < 0.0;
    let behind = edge::curve(target, seam)?
        .and_then(|c| c.piece_hull_points(&edge::interval(target, seam).ok()?))
        .is_some_and(|hull| {
            hull.iter()
                .all(|&(p, error)| (p - from).dot(past) - error <= tol)
        });
    if !behind {
        return Ok(false);
    }
    for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
        k.check_cancelled(OP)?;
        if e == blended || e == seam {
            continue;
        }
        if !edge_keeps_off(target, e, [from, end], normal, tol)?
            || (runs_past && !edge_keeps_off(target, e, [from + to_rail, end], normal, tol)?)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the surface of `face`, run on as itself, holds the segment from `a` to `b` within
/// `tol`: a plane that holds both ends, or a cylinder the segment is a ruling of.
fn continuation_holds(target: &Brep, face: FaceId, a: Point3, b: Point3, tol: f64) -> Result<bool> {
    let Some(surface) = target.face(face)?.surface.as_ref() else {
        return Ok(false);
    };
    if let SurfaceKind::Plane(plane) = surface.kind() {
        let (origin, normal, _) = plane.is_planar();
        let off = |p: Point3| (p - origin).dot(normal).abs();
        return Ok(off(a) <= tol && off(b) <= tol);
    }
    Ok(cylinder_of(surface).is_some_and(|c| c.holds_segment(a, b, tol)))
}

/// Where the End of the round of `filleted` at `vertex` is split, its rail on `side`'s face S
/// passing W, the far end of the side edge between S and the end face F ([`RunOn`], the
/// seam's wall the face H that F runs on into). `None` wherever the End is not that one:
/// - the blend is a round of one radius or a chamfer of a convex straight edge between two planes;
/// - three edges meet at W, F runs on smoothly into H across one, the seam, and S meets H at a
///   sharp edge ([`side_edgeuse_across_end_face_run_on`], which the rail's search follows), whose
///   other end the round leaves on S, so the rail ends on it;
/// - W is on the strip of S the round takes off, by more than `tol`: nearer, the rail ends
///   at W and the End is on F alone, and beyond, on the side edge;
/// - the round meets the seam's line past W between its rails, and F and H run on along it;
/// - the rail on the round's other face stays on that face up to its end, on the edge
///   `tangent_seam` between that face and F run on ([`rail_stays_on_face`]).
///
/// # Errors
/// Those of the topology walks, the convexity and tangency tests and the closed form's evaluations
/// and drops; a cancellation.
// one decision, its conditions in order
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn run_on_seam(
    k: &Kernel,
    target: &mut Brep,
    solver: &FilletSolver,
    filleted: EdgeuseId,
    vertex: VertexId,
    end_face: FaceId,
    tangent_seam: EdgeId,
    side: EdgeuseId,
    tangency_tol_deg: f64,
    tol: f64,
) -> Result<Option<RunOn>> {
    let section = solver
        .fsg
        .as_ref()
        .map(FilletSurfaceGenerator::fillet_surface_generator_type);
    let chamfer = section == Some(FilletSurfaceGeneratorType::Linear) && solver.chamfer.is_some();
    let round = section == Some(FilletSurfaceGeneratorType::Circular) || chamfer;
    let (Some(blended), Some(side_edge)) = (eu1::edge(target, filleted)?, eu1::edge(target, side)?)
    else {
        return Ok(None);
    };
    // a rail that rolled off its face is no contact of the ball between the two planes
    let rolled = solver.rolled_faces.iter().any(Option::is_some)
        || solver.rolled_edges.iter().any(Option::is_some);
    if !round
        || rolled
        || edge::is_closed(target, side_edge)?
        || is_concave_edge(k, target, blended)?
    {
        return Ok(None);
    }
    // S, the side edge's other face, one of the blend's two
    let side_faces = edge::faces(target, side_edge, None)?;
    let (Some(&rail_face), true) = (
        side_faces.iter().find(|&&f| f != end_face),
        side_faces.contains(&end_face),
    ) else {
        return Ok(None);
    };
    let [Some(u0), Some(u1)] = solver.edgeuses else {
        return Ok(None);
    };
    let (Some(f0), Some(f1)) = (eu1::face(target, u0)?, eu1::face(target, u1)?) else {
        return Ok(None);
    };
    let rail = match (f0 == rail_face, f1 == rail_face) {
        (true, false) => 0,
        (false, true) => 1,
        _ => return Ok(None),
    };
    // W, and H across the seam there
    let ends = edge::start_end_vertices(target, side_edge)?;
    let far = match ends {
        (Some(a), Some(b)) if a == vertex && b != vertex => b,
        (Some(a), Some(b)) if b == vertex && a != vertex => a,
        _ => return Ok(None),
    };
    let Some(foot) =
        side_edgeuse_across_end_face_run_on(k, target, side, far, rail_face, tangency_tol_deg)?
    else {
        return Ok(None);
    };
    let Some(foot_edge) = eu1::edge(target, foot)? else {
        return Ok(None);
    };
    let Some(wall) = eu1::radial(target, foot)?
        .map(|across| eu1::face(target, across))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let mut seam = None;
    for e in crate::topology::vertex::edges(target, far, None)? {
        let faces = edge::faces(target, e, None)?;
        if faces.contains(&end_face) && faces.contains(&wall) {
            seam = Some(e);
        }
    }
    let Some(seam) = seam else {
        return Ok(None);
    };
    let Some(Ok(past)) = tangent_leaving(k, target, seam, far)?.map(|t| (-t).unitize()) else {
        return Ok(None);
    };
    // the round, in closed form
    let mut offsets = [0.0; 2];
    for (i, offset) in offsets.iter_mut().enumerate() {
        let Some(slot) = solver.surface(i)? else {
            return Ok(None);
        };
        *offset = slot.surface.offset_distance();
    }
    // a chamfer's contacts are the feet of a ball of its own offset from either face
    let [a, b] = offsets.map(f64::abs);
    if (!chamfer && a.to_bits() != b.to_bits()) || ![a, b].iter().all(|&x| x > tol && x.is_finite())
    {
        return Ok(None);
    }
    let Some(section) = planar_section(k, target, blended, [f0, f1], offsets)? else {
        return Ok(None);
    };
    let [offset0, offset1] = offsets;
    let (Some(on0), Some(on1)) = (section.contact(0, offset0), section.contact(1, offset1)) else {
        return Ok(None);
    };
    let round = Round {
        centre: section.m + section.x * section.centre.0 + section.y * section.centre.1,
        axis: section.d,
        profile: if chamfer {
            Profile::Chord
        } else {
            Profile::Arc(a)
        },
        contacts: if rail == 0 { [on0, on1] } else { [on1, on0] },
    };
    let at = target.vertex(far)?.point;
    if !round.takes_off(at, section.m, tol) {
        return Ok(None);
    }
    // the rail crosses H's foot before that edge ends, so it ends on it
    let foot_end = match edge::start_end_vertices(target, foot_edge)? {
        (Some(a), Some(b)) if a == far && b != far => b,
        (Some(a), Some(b)) if b == far && a != far => a,
        _ => return Ok(None),
    };
    if !round.leaves(target.vertex(foot_end)?.point, section.m, tol) {
        return Ok(None);
    }
    let Some(split) = round.first_crossing(at, past, tol) else {
        return Ok(None);
    };
    let other = if rail == 0 { f1 } else { f0 };
    let held = continuation_holds(target, end_face, at, split, tol)?
        && continuation_holds(target, wall, at, split, tol)?
        && rail_stays_on_face(
            k,
            target,
            &round,
            [other, end_face],
            [blended, tangent_seam],
            vertex,
            tol,
        )?;
    Ok(held.then_some(RunOn {
        seam: SeamEnd {
            vertex: far,
            at,
            wall,
            split,
        },
        foot: foot_edge,
    }))
}

#[cfg(test)]
mod tests {
    use super::{Profile, Round};
    use crate::math::{Point3, Vec3};

    /// The round of radius 5 of the edge along x between z = 0 (material below) and y = 0
    /// (material behind, y > 0): its axis runs through (0, 5, -5), its contacts are 5 from the
    /// edge on either face.
    fn round() -> Round {
        Round {
            centre: Point3::new(0.0, 5.0, -5.0),
            axis: Vec3::new(1.0, 0.0, 0.0),
            profile: Profile::Arc(5.0),
            contacts: [Point3::new(0.0, 5.0, 0.0), Point3::new(0.0, 0.0, -5.0)],
        }
    }

    #[test]
    fn a_line_down_from_the_strip_meets_the_round_once_between_its_rails() {
        // from (7, 2, 0) straight down: 3 across from the axis, so 4 above it, z = -1
        let at = round()
            .first_crossing(Point3::new(7.0, 2.0, 0.0), Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .unwrap();
        assert!(at.distance(Point3::new(7.0, 2.0, -1.0)) < 1e-14, "{at:?}");
        // slanted along the axis as well (a 3-4-5 slope): the same place of the section
        let at = round()
            .first_crossing(Point3::new(7.0, 2.0, 0.0), Vec3::new(0.6, 0.0, -0.8), 1e-6)
            .unwrap();
        assert!(at.distance(Point3::new(7.75, 2.0, -1.0)) < 1e-14, "{at:?}");
    }

    #[test]
    fn a_line_that_leaves_the_round_or_ends_at_a_rail_has_no_crossing() {
        let (r, from) = (round(), Point3::new(0.0, 2.0, 0.0));
        assert!(r
            .first_crossing(from, Vec3::new(0.0, 0.0, 1.0), 1e-6)
            .is_none());
        assert!(r
            .first_crossing(from, Vec3::new(1.0, 0.0, 0.0), 1e-6)
            .is_none());
        // on the rail itself
        let rail = Point3::new(0.0, 5.0, 0.0);
        assert!(r
            .first_crossing(rail, Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .is_none());
    }

    #[test]
    fn a_crossing_just_inside_the_rail_of_a_large_round_is_found() {
        let r = 1.0e6;
        let large = Round {
            centre: Point3::new(0.0, r, -r),
            axis: Vec3::new(1.0, 0.0, 0.0),
            profile: Profile::Arc(r),
            contacts: [Point3::new(0.0, r, 0.0), Point3::new(0.0, 0.0, -r)],
        };
        let at = large
            .first_crossing(
                Point3::new(0.0, r - 1000.0, 0.0),
                Vec3::new(0.0, 0.0, -1.0),
                1e-6,
            )
            .unwrap();
        // 1000 inside: r - sqrt(r^2 - 1000^2) = 0.500000125
        assert!((at.z + 0.500_000_125).abs() < 1e-9, "{at:?}");
        // nothing finite comes of a point that is not
        let nowhere = Point3::new(f64::NAN, 0.0, 0.0);
        assert!(large
            .first_crossing(nowhere, Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .is_none());
        let too_far = Point3::new(0.0, 1.0e200, 0.0);
        assert!(large
            .first_crossing(too_far, Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .is_none());
    }

    /// The chamfer with the round's contacts is the plane z = y - 5: a line meets it where the
    /// difference is made up, and not where it runs along it or away.
    #[test]
    fn a_line_down_from_the_strip_meets_the_chamfer_on_its_flat() {
        let flat = Round {
            profile: Profile::Chord,
            ..round()
        };
        let from = Point3::new(7.0, 2.0, 0.0);
        let at = flat
            .first_crossing(from, Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .unwrap();
        assert!(at.distance(Point3::new(7.0, 2.0, -3.0)) < 1e-14, "{at:?}");
        let at = flat
            .first_crossing(from, Vec3::new(0.6, 0.0, -0.8), 1e-6)
            .unwrap();
        assert!(at.distance(Point3::new(9.25, 2.0, -3.0)) < 1e-14, "{at:?}");
        for along in [
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.6, 0.8), // away: the plane lies behind it
        ] {
            assert!(flat.first_crossing(from, along, 1e-6).is_none());
        }
        // on the rail itself
        let rail = Point3::new(0.0, 5.0, 0.0);
        assert!(flat
            .first_crossing(rail, Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .is_none());
    }

    #[test]
    fn the_strip_the_round_takes_off_ends_at_its_rail() {
        let (r, edge) = (round(), Point3::new(3.0, 0.0, 0.0));
        assert!(r.takes_off(Point3::new(-9.0, 4.99, 0.0), edge, 1e-6));
        assert!(!r.takes_off(Point3::new(-9.0, 5.0, 0.0), edge, 1e-6));
        assert!(!r.takes_off(Point3::new(-9.0, 5.01, 0.0), edge, 1e-6));
        assert!(r.leaves(Point3::new(-9.0, 5.01, 0.0), edge, 1e-6));
        assert!(!r.leaves(Point3::new(-9.0, 5.0, 0.0), edge, 1e-6));
    }
}
