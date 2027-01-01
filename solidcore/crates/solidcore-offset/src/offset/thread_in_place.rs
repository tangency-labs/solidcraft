//! (not upstream) A whole screw thread moved with its faces, edges and vertices kept: each gets
//! new geometry in place, and no two faces are intersected to find where they meet.
//!
//! [`thread_extension_reach`] proves that the moved thread has the boundary complex it had: two
//! flanks between two lands, both flats open, its ends apart and clear of the rest. What is left
//! is where that boundary lies, and each part of it is explicit:
//!
//! | Part | From |
//! |---|---|
//! | flank/land edge | the flank's net at the one profile parameter with the land's radius |
//! | flank/end edge | one turn for each profile parameter, between those two parameters |
//! | corner | an end of that curve |
//! | other vertex on a helix | the turn at which the helix has the vertex's angle |
//! | edge and vertex between lands, chamfers and flat ends | the crossing of two lines of the meridian |
//!
//! A vertex that is no corner is an end of a surface's parameterisation, so it keeps its angle. A
//! corner slides along its helix, and may leave the piece it bounds: every edge must keep its
//! direction and more than the tolerances' length, and may not run over a seam it has no vertex
//! on. Whatever is not of this kind is left to the general move, as `false`; the body is then as
//! it came in. The body made is held to the local operation's own final check.
//!
//! Deviations: new construction; all walks are bounded by the thread's edges.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};

use super::offset_executive::p2::{as_written, face_trims, put_trims_back};
use super::offset_executive::reach::extended_by_margin;
use super::screw_reach::{closes_a_flat, slides_onto, thread_extension_reach, ThreadReach};
use crate::curve::curve::Curve;
use crate::curve::ellipse::Ellipse;
use crate::curve::line::Line;
use crate::error::{ignored, EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
use crate::surface::surface::p2::SurfaceIntersection;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::sweep::screw::{continue_screw_support_with_lift, retained_screw_lift};
use crate::topology::brep::local_operation::{refuse_unsound_facing, InputStanding, Meridian};
use crate::topology::brep::p9::is_farthest_on_its_edges;
use crate::topology::brep::{p1 as brep1, p2 as brep2, p3 as brep3};
use crate::topology::edgeuse::p1::{self as edgeuse, set_uv_trim_curve, UvTrimCurveArg};
use crate::topology::face::p3::create_uv_trim_curves_notified;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "offset::thread_in_place";

/// Steps of a bracketed root (each halves the bracket) and of a turn found from its angle (each
/// leaves the net's own difference between turn and angle, under a thousandth, of the last).
const STEPS: usize = 100;

/// `work(i)` for every `i` under `n`, in order: on the kernel's workers beside each other, or here
/// one by one where those decline.
pub(super) fn each_beside<T: Send>(
    k: &Kernel,
    n: usize,
    work: impl Fn(&Kernel, usize) -> Result<T> + Sync,
) -> Result<Vec<T>> {
    match solidcore_kernel::work_out_beside(k, n, &work) {
        Some(made) => made.into_iter().map(|answer| answer.take(k)).collect(),
        None => (0..n).map(|i| work(k, i)).collect(),
    }
}

/// The angle in (-pi, pi].
fn wrapped(angle: f64) -> f64 {
    let turned = angle.rem_euclid(TAU);
    if turned > PI {
        turned - TAU
    } else {
        turned
    }
}

/// How far an edge now turns, whose ends turned by `ends` (its start, its end): `None` where it
/// closes or turns back within `margin`, or laps itself.
fn new_sweep(old: f64, ends: [f64; 2], margin: f64) -> Option<f64> {
    let sweep = old + ends[1] - ends[0];
    let kept = sweep * old > 0.0 && sweep.abs() > margin && sweep.abs() < TAU - margin;
    kept.then_some(sweep)
}

/// Whether an arc of `sweep` from the angle `from` runs over `seam`, more than `margin` from
/// both its ends.
fn runs_over(seam: f64, from: f64, sweep: f64, margin: f64) -> bool {
    let along = ((seam - from) * sweep.signum()).rem_euclid(TAU);
    along > margin && sweep.abs() - along > margin
}

/// Cylindrical coordinates about the screw's axis.
struct Frame {
    origin: Vec3,
    axis: Vec3,
    x: Vec3,
    y: Vec3,
    /// The rise per radian.
    rise: f64,
}

/// A point's distance from the axis, angle about it and height along it.
#[derive(Clone, Copy)]
struct Place {
    radius: f64,
    angle: f64,
    height: f64,
}

impl Frame {
    /// About the screw's axis, its zero angle through `beside`.
    fn new(motion: &ScrewMotion, beside: Vec3) -> Result<Self> {
        let axis = motion.axis().unitize()?;
        let from = beside - motion.origin();
        let x = (from - axis * from.dot(axis)).unitize()?;
        Ok(Self {
            origin: motion.origin(),
            axis,
            x,
            y: axis.cross(x),
            rise: motion.pitch() / TAU,
        })
    }

    fn place(&self, at: Vec3) -> Place {
        let from = at - self.origin;
        let (x, y) = (from.dot(self.x), from.dot(self.y));
        Place {
            radius: det::hypot(x, y),
            angle: det::atan2(y, x),
            height: from.dot(self.axis),
        }
    }

    fn towards(&self, angle: f64) -> Vec3 {
        let (sin, cos) = det::sin_cos(angle);
        self.x * cos + self.y * sin
    }

    fn point(&self, at: Place) -> Vec3 {
        self.origin + self.axis * at.height + self.towards(at.angle) * at.radius
    }
}

/// A moved flank, continued to its meetings, over the profile parameter `p` and the turn `q`.
struct Flank {
    surface: Surface,
    /// The surface's `u` is the turn.
    swapped: bool,
    p: [f64; 2],
    q: [f64; 2],
}

impl Flank {
    fn new(k: &Kernel, surface: Surface) -> Result<Option<Self>> {
        let Some((_, _, swapped)) = surface.kept_sweep().map(ProceduralSweep::definition_map)
        else {
            return Ok(None);
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let ([u0, v0], [u1, v1]) = (
            [domain.min().x, domain.min().y],
            [domain.max().x, domain.max().y],
        );
        let (p, q) = if swapped {
            ([v0, v1], [u0, u1])
        } else {
            ([u0, u1], [v0, v1])
        };
        Ok(Some(Self {
            surface,
            swapped,
            p,
            q,
        }))
    }

    /// The part between two profile parameters and two turns, each pair in either order.
    fn domain(&self, [p0, p1]: [f64; 2], [q0, q1]: [f64; 2]) -> Extent2d {
        let (p, q) = ([p0.min(p1), p0.max(p1)], [q0.min(q1), q0.max(q1)]);
        if self.swapped {
            Extent2d::from_bounds(q[0], p[0], q[1], p[1])
        } else {
            Extent2d::from_bounds(p[0], q[0], p[1], q[1])
        }
    }

    /// A point `(p, q)` of a trim on this flank.
    fn of_trim(&self, k: &Kernel, trim: &Curve, t: f64) -> Result<[f64; 2]> {
        let uv = trim.evaluate_point(k, t)?;
        Ok(if self.swapped {
            [uv.y, uv.x]
        } else {
            [uv.x, uv.y]
        })
    }

    fn at(&self, k: &Kernel, p: f64, q: f64) -> Result<Vec3> {
        let uv = if self.swapped {
            Point2::new(q, p)
        } else {
            Point2::new(p, q)
        };
        self.surface.evaluate_point(k, uv)
    }

    /// The profile parameter of the points `radius` from the axis. The radius does not change
    /// along the turn, and the reach proved that it runs one way along the profile.
    fn profile_at(&self, k: &Kernel, frame: &Frame, radius: f64) -> Result<Option<f64>> {
        let q = 0.5 * (self.q[0] + self.q[1]);
        let over = |p: f64| Ok::<_, SolidError>(frame.place(self.at(k, p, q)?).radius - radius);
        let [mut lo, mut hi] = self.p;
        let (at_lo, at_hi) = (over(lo)?, over(hi)?);
        let crosses = at_lo * at_hi < 0.0;
        if !crosses {
            return Ok(None);
        }
        for _ in 0..STEPS {
            let mid = 0.5 * (lo + hi);
            if !(lo < mid && mid < hi) {
                break;
            }
            if over(mid)? * at_lo > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Ok(Some(0.5 * (lo + hi)))
    }

    /// The turn at which the helix through `p` has the angle of `near`, on the turn nearest to
    /// its height.
    fn turn_at(&self, k: &Kernel, frame: &Frame, p: f64, near: Place) -> Result<Option<f64>> {
        let mut q = 0.5 * (self.q[0] + self.q[1]);
        let start = frame.place(self.at(k, p, q)?);
        let part = wrapped(near.angle - start.angle);
        let turns = (((near.height - start.height) / frame.rise - part) / TAU).round();
        q += turns * TAU + part;
        for _ in 0..STEPS {
            if !(self.q[0] <= q && q <= self.q[1]) {
                return Ok(None);
            }
            let off = wrapped(near.angle - frame.place(self.at(k, p, q)?).angle);
            q += off;
            if off.abs() <= 4.0 * f64::EPSILON * (1.0 + q.abs()) {
                return Ok((self.q[0] <= q && q <= self.q[1]).then_some(q));
            }
        }
        Ok(None)
    }
}

/// A land or a chamfer, continued to its meetings.
struct Round {
    /// What the face is given.
    surface: Surface,
    /// The same surface as the net the sections are certified on.
    net: Surface,
    /// The angle of its seam.
    seam: f64,
}

impl Round {
    /// `surface` continued by `margin`; `None` where it does not go all the way round.
    fn new(k: &Kernel, frame: &Frame, surface: &Surface, margin: f64) -> Result<Option<Self>> {
        let Some(support) = AnalyticSupport::of(surface) else {
            return Ok(None);
        };
        let mut net = extended_by_margin(k, surface, margin, &[])?;
        let _ = net.set_owner(None);
        let surface = match net.kind() {
            SurfaceKind::BSpline(form) => support.build(k, form.copy())?,
            _ => net.clone(),
        };
        let SurfaceKind::Cone(cone) = surface.kind() else {
            return Ok(None);
        };
        let turn = cone.rev().polar_curve().map(|circle| {
            let domain = circle.canonical().domain;
            domain.max() - domain.min()
        });
        if turn != Some(360.0) {
            return Ok(None);
        }
        let corner = surface.natural_uv_domain_with_nurb(k)?.min();
        let seam = frame.place(surface.evaluate_point(k, corner)?).angle;
        Ok(Some(Self { surface, net, seam }))
    }
}

/// An edge's new curve, from its start vertex to its end vertex, and the trims already known,
/// each with its certified distance.
struct Placed {
    curve: Curve,
    trims: Vec<(FaceId, Curve, f64)>,
}

/// The edges between a flank and one end, from the inner land to the outer, with the vertices
/// between them and the lands' radii.
struct Chain {
    wall: FaceId,
    end: FaceId,
    edges: Vec<EdgeId>,
    vertices: Vec<VertexId>,
    lands: [f64; 2],
}

/// The moved thread, before anything of the body is changed.
struct Thread<'a> {
    b: &'a Brep,
    frame: Frame,
    flanks: BTreeMap<FaceId, Flank>,
    rounds: BTreeMap<FaceId, Round>,
    /// The flat ends and the planes the chamfers end in, which stay.
    flats: BTreeMap<FaceId, Surface>,
    /// Those of the flat ends whose plane was stored short of the thread's disk, continued over it.
    grown: BTreeSet<FaceId>,
    /// The meridian of every face that is no flank.
    lines: BTreeMap<FaceId, Meridian>,
    /// Every edge of the flanks, lands and chamfers, with its faces.
    edges: BTreeMap<EdgeId, Vec<FaceId>>,
    points: BTreeMap<VertexId, Vec3>,
    /// The turn of each vertex on a flank's helices.
    turns: BTreeMap<(FaceId, VertexId), f64>,
    placed: BTreeMap<EdgeId, Placed>,
    tolerance: f64,
    /// The least length of an edge, or distance from a seam, that tells two points apart.
    apart: f64,
}

fn ends_of(b: &Brep, e: EdgeId) -> Result<Option<[VertexId; 2]>> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    Ok(start.zip(end).map(|(start, end)| [start, end]))
}

impl<'a> Thread<'a> {
    /// The thread's faces on their new surfaces, continued as `reach` says. `None` where a face
    /// that moves is no flank, land or chamfer, or one beside them is neither that nor a plane
    /// square to the axis that stays.
    fn new(
        k: &Kernel,
        b: &'a Brep,
        surfaces: &BTreeMap<FaceId, Surface>,
        moved: &BTreeSet<FaceId>,
        reach: &ThreadReach,
    ) -> Result<Option<Self>> {
        let tolerance = b.tolerance();
        let mut flanks = BTreeMap::new();
        let mut frame = None;
        let walls: Vec<_> = surfaces
            .iter()
            .filter_map(|(&face, surface)| {
                let sweep = surface.kept_sweep()?;
                sweep.normal_offset_source()?;
                Some((face, surface, sweep))
            })
            .collect();
        let continued = each_beside(k, walls.len(), |k, i| {
            let Some(&(face, surface, sweep)) = walls.get(i) else {
                return Ok(None);
            };
            let continued = continue_screw_support_with_lift(
                k,
                sweep,
                reach.margin(face),
                reach.turns,
                tolerance * 0.5,
                retained_screw_lift(surface, sweep),
            )?;
            Flank::new(k, continued)
        })?;
        for (&(face, _, sweep), flank) in walls.iter().zip(continued) {
            let Some(flank) = flank else {
                return Ok(None);
            };
            if let Some(motion) = sweep.screw().filter(|_| frame.is_none()) {
                frame = Some(Frame::new(motion, flank.at(k, flank.p[1], flank.q[0])?)?);
            }
            flanks.insert(face, flank);
        }
        let Some(frame) = frame else {
            return Ok(None);
        };

        let mut near = BTreeSet::new();
        let mut farthest = 0.0_f64;
        for &face in flanks.keys() {
            for e in face_edges(b, face)? {
                near.extend(edge::faces(b, e, None)?);
                for v in ends_of(b, e)?.into_iter().flatten() {
                    let at = frame.place(vertex::point(b, v)?);
                    farthest = farthest.max(at.radius + at.height.abs());
                }
            }
        }
        near.retain(|face| !flanks.contains_key(face));
        let coaxial = tolerance * 1e-3;
        let square = coaxial / (1.0 + 2.0 * farthest);
        let line =
            |surface: &Surface| Meridian::of(surface, frame.origin, frame.axis, coaxial, square);
        let mut rounds = BTreeMap::new();
        let mut flats = BTreeMap::new();
        let mut grown = BTreeSet::new();
        let mut lines = BTreeMap::new();
        for &face in &near {
            let Some(surface) = surfaces.get(&face) else {
                return Ok(None);
            };
            let Some(meridian) = line(surface) else {
                return Ok(None);
            };
            lines.insert(face, meridian);
            if let SurfaceKind::Plane(plane) = surface.kind() {
                // (a flat end that moves takes the body's sides with it)
                if moved.contains(&face) {
                    return Ok(None);
                }
                if reach.caps.iter().any(|&(cap, _)| cap == face) {
                    // (a plane goes on as a plane, its parameters kept)
                    let mut plane = plane.clone();
                    let (over, scale) = (plane.step_uv_domain(), plane.uv_scale());
                    let (du, dv) = (reach.margin(face) / scale.x, reach.margin(face) / scale.y);
                    let (low, high) = (over.min(), over.max());
                    plane.adjust_step_uv_domain(&Extent2d::from_bounds(
                        low.x - du,
                        low.y - dv,
                        high.x + du,
                        high.y + dv,
                    ))?;
                    let mut whole = Surface::from(plane);
                    let _ = whole.set_owner(None);
                    flats.insert(face, whole);
                    grown.insert(face);
                    continue;
                }
                flats.insert(face, surface.clone());
            } else {
                let Some(round) = Round::new(k, &frame, surface, reach.margin(face))? else {
                    return Ok(None);
                };
                rounds.insert(face, round);
            }
        }
        if moved
            .iter()
            .any(|face| !flanks.contains_key(face) && !rounds.contains_key(face))
        {
            return Ok(None);
        }

        let mut edges = BTreeMap::new();
        for &face in flanks.keys().chain(rounds.keys()) {
            for e in face_edges(b, face)? {
                if edges.contains_key(&e) {
                    continue;
                }
                let faces = edge::faces(b, e, None)?;
                if !edge::is_manifold(b, e)? || faces.is_empty() || faces.len() > 2 {
                    return Ok(None);
                }
                for &beside in &faces {
                    if flanks.contains_key(&beside) || lines.contains_key(&beside) {
                        continue;
                    }
                    let Some(surface) = surfaces
                        .get(&beside)
                        .filter(|surface| matches!(surface.kind(), SurfaceKind::Plane(_)))
                    else {
                        return Ok(None);
                    };
                    let Some(meridian) = line(surface) else {
                        return Ok(None);
                    };
                    lines.insert(beside, meridian);
                    flats.insert(beside, surface.clone());
                }
                edges.insert(e, faces);
            }
        }
        Ok(Some(Self {
            b,
            frame,
            flanks,
            rounds,
            flats,
            grown,
            lines,
            edges,
            points: BTreeMap::new(),
            turns: BTreeMap::new(),
            placed: BTreeMap::new(),
            tolerance,
            apart: 8.0 * tolerance,
        }))
    }

    /// The radius of a face that is a cylinder.
    fn land(&self, face: FaceId) -> Option<f64> {
        let line = self.lines.get(&face)?;
        (self.rounds.contains_key(&face) && line.n.1 == 0.0).then(|| line.c / line.n.0)
    }

    /// The radius of the land at a vertex.
    fn land_at(&self, v: VertexId) -> Result<Option<f64>> {
        let faces = vertex::faces(self.b, v)?;
        Ok(faces.into_iter().find_map(|face| self.land(face)))
    }

    fn was(&self, v: VertexId) -> Result<Place> {
        Ok(self.frame.place(vertex::point(self.b, v)?))
    }

    /// Where the vertex `v` now is.
    fn now(&self, v: VertexId) -> Option<Place> {
        self.points.get(&v).map(|&at| self.frame.place(at))
    }

    /// Gives the edge `e` the curve `curve`, which runs from `from` to `to`, turned to run as
    /// the edge does. `false` where its ends are not at those vertices' points.
    fn put(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        [from, to]: [VertexId; 2],
        mut curve: Curve,
        mut trims: Vec<(FaceId, Curve, f64)>,
    ) -> Result<bool> {
        let over = curve.natural_interval();
        for (v, t) in [(from, over.min()), (to, over.max())] {
            let Some(&at) = self.points.get(&v) else {
                return Ok(false);
            };
            let meets = curve.evaluate_point(k, t)?.distance(at) <= 0.01 * self.tolerance;
            if !meets {
                return Ok(false);
            }
        }
        let ends = ends_of(self.b, e)?;
        if ends != Some([from, to]) {
            if ends != Some([to, from]) {
                return Ok(false);
            }
            curve.reverse_parameterization(k, &over)?;
            for (_, trim, _) in &mut trims {
                let over = trim.natural_interval();
                trim.reverse_parameterization(k, &over)?;
            }
        }
        let over = curve.natural_interval();
        if trims
            .iter()
            .any(|(_, trim, _)| trim.natural_interval() != over)
        {
            return Ok(false);
        }
        Ok(self.placed.insert(e, Placed { curve, trims }).is_none())
    }

    /// The edges `edges` between a flank and one end, cut where the end's seam crosses them, as
    /// one chain from the inner land to the outer; `None` where they are none.
    fn chain(&self, wall: FaceId, end: FaceId, edges: Vec<EdgeId>) -> Result<Option<Chain>> {
        let mut found = BTreeSet::new();
        for &e in &edges {
            let Some(ends) = ends_of(self.b, e)? else {
                return Ok(None);
            };
            found.extend(ends);
        }
        let mut vertices = Vec::new();
        for v in found {
            vertices.push((self.was(v)?.radius, v));
        }
        vertices.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let vertices: Vec<VertexId> = vertices.into_iter().map(|(_, v)| v).collect();
        if vertices.len() != edges.len() + 1 {
            return Ok(None);
        }
        let mut lands = Vec::new();
        for &v in &vertices {
            lands.push(self.land_at(v)?);
        }
        let middle = lands.get(1..lands.len() - 1).unwrap_or_default();
        let (Some(&Some(low)), Some(&Some(high))) = (lands.first(), lands.last()) else {
            return Ok(None);
        };
        let apart = high - low > self.apart;
        if !apart || middle.iter().any(Option::is_some) {
            return Ok(None);
        }
        Ok(Some(Chain {
            wall,
            end,
            edges,
            vertices,
            lands: [low, high],
        }))
    }

    /// The farthest a new edge may lie from a face beside it: an edge's tolerance is at least twice
    /// that ([`set_uv_trim_curve`]), and none may grow ([`apply`]).
    fn most_gap(&self) -> f64 {
        self.tolerance / 2.0
    }

    /// The one curve in which the chain's flank and end meet between the lands, and whether the
    /// flank's profile runs inwards. Its ends are the corners.
    fn end_curve(&self, k: &Kernel, chain: &Chain) -> Result<Option<(bool, SurfaceIntersection)>> {
        let (Some(flank), [low, high]) = (self.flanks.get(&chain.wall), chain.lands) else {
            return Ok(None);
        };
        let (Some(from), Some(to)) = (
            flank.profile_at(k, &self.frame, low)?,
            flank.profile_at(k, &self.frame, high)?,
        ) else {
            return Ok(None);
        };
        // (as tight as the general move intersects them: a plane is met at a shallow angle)
        let (source, net, lift) = if let Some(round) = self.rounds.get(&chain.end) {
            (&round.surface, &round.net, self.tolerance / 4.0)
        } else if let Some(flat) = self.flats.get(&chain.end) {
            (flat, flat, self.tolerance / 256.0)
        } else {
            return Ok(None);
        };
        let section = flank.surface.offset_screw_end_section(
            k,
            &flank.domain([from, to], flank.q),
            source,
            net,
            &net.natural_uv_domain_with_nurb(k)?,
            [lift, self.most_gap()],
            true,
        )?;
        Ok(section.map(|section| (from > to, section)))
    }

    /// Gives the chain's edges the pieces of its curve.
    fn put_end(
        &mut self,
        k: &Kernel,
        chain: Chain,
        (inwards, section): (bool, SurfaceIntersection),
    ) -> Result<bool> {
        let Chain {
            wall,
            end,
            edges,
            mut vertices,
            ..
        } = chain;
        let (Some(&inner), Some(&outer), Some(flank)) =
            (vertices.first(), vertices.last(), self.flanks.get(&wall))
        else {
            return Ok(false);
        };
        let mut pieces = Vec::new();
        for (((curve, on_wall), on_end), gap) in section
            .curves_3d
            .into_iter()
            .zip(section.surface1_uv_curves)
            .zip(section.surface2_uv_curves)
            .zip(section.deviations)
        {
            let (Some(on_wall), Some(on_end)) = (on_wall, on_end) else {
                return Ok(false);
            };
            let over = on_wall.natural_interval();
            let ends = [
                flank.of_trim(k, &on_wall, over.min())?,
                flank.of_trim(k, &on_wall, over.max())?,
            ];
            pieces.push((ends, curve, on_wall, on_end, gap));
        }
        pieces.sort_by(|a, b| a.0[0][0].total_cmp(&b.0[0][0]));
        if pieces.len() != edges.len() {
            return Ok(false);
        }
        // the section runs up the profile, which may run in or out
        if inwards {
            vertices.reverse();
        }
        for (i, (ends, curve, on_wall, on_end, gap)) in pieces.into_iter().enumerate() {
            let (Some(&a), Some(&b)) = (vertices.get(i), vertices.get(i + 1)) else {
                return Ok(false);
            };
            let mut joining = None;
            for &e in &edges {
                let ends = ends_of(self.b, e)?;
                if ends == Some([a, b]) || ends == Some([b, a]) {
                    joining = Some(e);
                }
            }
            let Some(e) = joining else {
                return Ok(false);
            };
            let over = curve.natural_interval();
            for (v, t, [_, turn]) in [(a, over.min(), ends[0]), (b, over.max(), ends[1])] {
                let at = curve.evaluate_point(k, t)?;
                self.points.entry(v).or_insert(at);
                if v == inner || v == outer {
                    self.turns.insert((wall, v), turn);
                }
            }
            let trims = vec![(wall, on_wall, gap), (end, on_end, gap)];
            if !self.put(k, e, [a, b], curve, trims)? {
                return Ok(false);
            }
        }
        // a corner on a seam it was not on has no edge of the seam to end it
        for v in [inner, outer] {
            let Some(at) = self.now(v) else {
                return Ok(false);
            };
            let faces = vertex::faces(self.b, v)?;
            let on_seam = faces
                .iter()
                .filter_map(|face| self.rounds.get(face))
                .any(|round| wrapped(round.seam - at.angle).abs() * at.radius <= self.apart);
            if on_seam {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The vertices that are on no end of a flank: each keeps its angle, that of the seam it
    /// is on.
    fn put_vertices(&mut self, k: &Kernel) -> Result<bool> {
        let mut left = BTreeSet::new();
        for &e in self.edges.keys() {
            let Some(ends) = ends_of(self.b, e)? else {
                return Ok(false);
            };
            left.extend(ends);
        }
        for v in left {
            if vertex::edges(self.b, v, None)?
                .iter()
                .any(|e| !self.edges.contains_key(e))
            {
                return Ok(false);
            }
            if self.points.contains_key(&v) {
                continue;
            }
            let faces = vertex::faces(self.b, v)?;
            let mut near = self.was(v)?;
            for round in faces.iter().filter_map(|face| self.rounds.get(face)) {
                let off = wrapped(round.seam - near.angle);
                if off.abs() * near.radius <= self.apart {
                    near.angle = round.seam;
                    break;
                }
            }
            let walls: Vec<FaceId> = faces
                .iter()
                .copied()
                .filter(|face| self.flanks.contains_key(face))
                .collect();
            let at = match *walls.as_slice() {
                [] => {
                    let lines: Vec<Meridian> = faces
                        .iter()
                        .filter_map(|face| self.lines.get(face).copied())
                        .collect();
                    let crossing = lines.iter().enumerate().find_map(|(i, &line)| {
                        lines.iter().skip(i + 1).find_map(|&other| line.meet(other))
                    });
                    let Some((radius, height)) = crossing.filter(|&(r, _)| r > self.apart) else {
                        return Ok(false);
                    };
                    self.frame.point(Place {
                        radius,
                        angle: near.angle,
                        height,
                    })
                }
                [wall] => {
                    let lands: Option<Vec<f64>> = faces
                        .iter()
                        .filter(|&&face| face != wall)
                        .map(|&face| self.land(face))
                        .collect();
                    let radius = lands.and_then(|lands| lands.first().copied());
                    let (Some(radius), Some(flank)) = (radius, self.flanks.get(&wall)) else {
                        return Ok(false);
                    };
                    let Some(p) = flank.profile_at(k, &self.frame, radius)? else {
                        return Ok(false);
                    };
                    let Some(q) = flank.turn_at(k, &self.frame, p, near)? else {
                        return Ok(false);
                    };
                    let at = flank.at(k, p, q)?;
                    let risen = self.frame.place(at).height - near.height;
                    let near_turn = risen.abs() < 0.25 * TAU * self.frame.rise.abs();
                    if !near_turn {
                        return Ok(false);
                    }
                    self.turns.insert((wall, v), q);
                    at
                }
                _ => return Ok(false),
            };
            self.points.insert(v, at);
        }
        Ok(true)
    }

    /// The helix of an edge between a flank and a land: the flank's own, between the turns of the
    /// edge's ends.
    fn rail_curve(
        &self,
        k: &Kernel,
        &(e, wall, land): &(EdgeId, FaceId, FaceId),
    ) -> Result<Option<SurfaceIntersection>> {
        let Some([start, end]) = ends_of(self.b, e)? else {
            return Ok(None);
        };
        let (Some(&from), Some(&to)) =
            (self.turns.get(&(wall, start)), self.turns.get(&(wall, end)))
        else {
            return Ok(None);
        };
        let (Some(flank), Some(round), Some(radius)) = (
            self.flanks.get(&wall),
            self.rounds.get(&land),
            self.land(land),
        ) else {
            return Ok(None);
        };
        // the way it ran along the screw, and long enough
        let ran = (self.was(end)?.height - self.was(start)?.height) / self.frame.rise;
        if !(ran * (to - from) > 0.0 && (to - from).abs() * radius > self.apart) {
            return Ok(None);
        }
        // (a net's own distance from its definition counts, and grows with the thread and with each
        // move: one that leaves no room under a quarter of the tolerance is held to the most there is)
        for most in [self.tolerance / 4.0, self.most_gap()] {
            let section = flank.surface.offset_screw_cylinder_section(
                k,
                &flank.domain(flank.p, [from, to]),
                &round.surface,
                &round.net,
                &round.net.natural_uv_domain_with_nurb(k)?,
                most,
                true,
            )?;
            if section.is_some() {
                return Ok(section);
            }
        }
        Ok(None)
    }

    /// Gives an edge between a flank and a land its helix.
    fn put_rail(
        &mut self,
        k: &Kernel,
        (e, wall, land): (EdgeId, FaceId, FaceId),
        section: SurfaceIntersection,
    ) -> Result<bool> {
        let Some([start, end]) = ends_of(self.b, e)? else {
            return Ok(false);
        };
        let (Some(&from), Some(&to), Some(flank)) = (
            self.turns.get(&(wall, start)),
            self.turns.get(&(wall, end)),
            self.flanks.get(&wall),
        ) else {
            return Ok(false);
        };
        // (two pieces: the helix runs over the land's seam with no vertex there)
        let mut pieces = section
            .curves_3d
            .into_iter()
            .zip(section.surface1_uv_curves)
            .zip(section.surface2_uv_curves)
            .zip(section.deviations);
        let (Some((((curve, Some(on_wall)), Some(on_land)), gap)), None) =
            (pieces.next(), pieces.next())
        else {
            return Ok(false);
        };
        let [_, first] = flank.of_trim(k, &on_wall, on_wall.natural_interval().min())?;
        let ends = if (first - from).abs() < (first - to).abs() {
            [start, end]
        } else {
            [end, start]
        };
        let trims = vec![(wall, as_written(on_wall), gap), (land, on_land, gap)];
        self.put(k, e, ends, curve, trims)
    }

    /// An edge between two faces that are no flanks: along a ruling where they are one surface,
    /// else the circle their meridians cross in.
    fn put_round_edge(&mut self, k: &Kernel, e: EdgeId, faces: &[FaceId]) -> Result<bool> {
        let Some([start, end]) = ends_of(self.b, e)? else {
            return Ok(false);
        };
        let (Some(from), Some(to)) = (self.now(start), self.now(end)) else {
            return Ok(false);
        };
        let circle = match *faces {
            [_] => None,
            [a, b] => {
                let (Some(&a), Some(&b)) = (self.lines.get(&a), self.lines.get(&b)) else {
                    return Ok(false);
                };
                a.meet(b)
            }
            _ => return Ok(false),
        };
        let (was_from, was_to) = (self.was(start)?, self.was(end)?);
        let Some((radius, height)) = circle else {
            let ruling = |a: Place, b: Place| (b.radius - a.radius, b.height - a.height);
            let (old, new) = (ruling(was_from, was_to), ruling(from, to));
            let ran = old.0 * new.0 + old.1 * new.1;
            let across = wrapped(to.angle - from.angle).abs() * from.radius.max(to.radius);
            if !(ran > 0.0 && det::hypot(new.0, new.1) > self.apart && across <= self.tolerance) {
                return Ok(false);
            }
            let ends = [from, to].map(|at| self.frame.point(at));
            let line = Line::create_line_segment(3, ends[0], ends[1], None)?;
            return self.put(k, e, [start, end], Curve::from(line), Vec::new());
        };
        let open = radius > self.apart;
        if !open {
            return Ok(false);
        }

        // which way and how far the edge ran, by its middle
        let over = edge::interval(self.b, e)?;
        let Some(old) = edge::curve(self.b, e)? else {
            return Ok(false);
        };
        let middle = old.evaluate_point(k, 0.5 * over.min() + 0.5 * over.max())?;
        let to_middle = (self.frame.place(middle).angle - was_from.angle).rem_euclid(TAU);
        let closed = start == end;
        let to_end = if closed {
            TAU
        } else {
            (was_to.angle - was_from.angle).rem_euclid(TAU)
        };
        let margin = self.apart / radius;
        let sweep = if closed {
            // the middle of a circle does not tell which way it ran: its quarter does
            let quarter = old.evaluate_point(k, 0.75 * over.min() + 0.25 * over.max())?;
            let turned = wrapped(self.frame.place(quarter).angle - was_from.angle);
            TAU * turned.signum()
        } else {
            let old = if to_middle < to_end {
                to_end
            } else {
                to_end - TAU
            };
            // a corner turns by its rise over the lead, but for its flank's own small shift
            let turned = |was: Place, now: Place| {
                let rose = (now.height - was.height) / self.frame.rise;
                rose + wrapped(now.angle - was.angle - rose)
            };
            let mut turns = [0.0; 2];
            for (turn, (v, was, now)) in turns
                .iter_mut()
                .zip([(start, was_from, from), (end, was_to, to)])
            {
                let slides = self.turns.keys().any(|&(_, on)| on == v);
                *turn = if slides {
                    turned(was, now)
                } else {
                    wrapped(now.angle - was.angle)
                };
            }
            let Some(sweep) = new_sweep(old, turns, margin) else {
                return Ok(false);
            };
            sweep
        };
        let over_seam = faces
            .iter()
            .filter_map(|face| self.rounds.get(face))
            .any(|round| runs_over(round.seam, from.angle, sweep, margin));
        if over_seam {
            return Ok(false);
        }
        let x = self.frame.towards(from.angle);
        let y = self.frame.axis.cross(x) * sweep.signum();
        let centre = self.frame.origin + self.frame.axis * height;
        let degrees = if closed {
            360.0
        } else {
            sweep.abs().to_degrees()
        };
        let arc = Ellipse::create_canonical_circle(
            k,
            &Axis2Placement::new(centre, x, y),
            radius,
            Some(&Extent1d::from_min_max(0.0, degrees)),
            None,
        )?;
        self.put(k, e, [start, end], Curve::from(arc), Vec::new())
    }

    /// Every edge and vertex of the thread. `false` where one is not of a kind placed here, or
    /// the move changes what it bounds.
    fn place_all(&mut self, k: &Kernel) -> Result<bool> {
        let mut chains: BTreeMap<(FaceId, FaceId), Vec<EdgeId>> = BTreeMap::new();
        let mut rails = Vec::new();
        let mut rest = Vec::new();
        for (&e, faces) in &self.edges {
            let on_flank = |face: &FaceId| self.flanks.contains_key(face);
            match *faces.as_slice() {
                [a, b] if on_flank(&a) != on_flank(&b) => {
                    let (wall, other) = if on_flank(&a) { (a, b) } else { (b, a) };
                    if self.land(other).is_some() {
                        rails.push((e, wall, other));
                    } else {
                        chains.entry((wall, other)).or_default().push(e);
                    }
                }
                _ if faces.iter().any(on_flank) => return Ok(false),
                _ => rest.push((e, faces.clone())),
            }
        }
        // The curves depend on nothing but the surfaces and, for the helices, on the turns of
        // their ends: each kind is worked out beside each other, then given to the edges in order.
        let mut ends = Vec::new();
        for ((wall, end), edges) in chains {
            let Some(chain) = self.chain(wall, end, edges)? else {
                return Ok(false);
            };
            ends.push(chain);
        }
        let this = &*self;
        let curves = each_beside(k, ends.len(), |k, i| {
            k.check_cancelled(OP)?;
            ends.get(i)
                .map_or(Ok(None), |chain| this.end_curve(k, chain))
        })?;
        for (chain, curve) in ends.into_iter().zip(curves) {
            let Some(curve) = curve else {
                return Ok(false);
            };
            if !self.put_end(k, chain, curve)? {
                return Ok(false);
            }
        }
        if !self.put_vertices(k)? {
            return Ok(false);
        }
        let this = &*self;
        let curves = each_beside(k, rails.len(), |k, i| {
            k.check_cancelled(OP)?;
            rails
                .get(i)
                .map_or(Ok(None), |rail| this.rail_curve(k, rail))
        })?;
        for (rail, curve) in rails.into_iter().zip(curves) {
            let Some(curve) = curve else {
                return Ok(false);
            };
            if !self.put_rail(k, rail, curve)? {
                return Ok(false);
            }
        }
        for (e, faces) in rest {
            if !self.put_round_edge(k, e, &faces)? {
                return Ok(false);
            }
        }
        Ok(self.placed.len() == self.edges.len())
    }

    fn plan(mut self) -> Plan {
        let faces = self.edges.into_values().flatten().collect();
        let surfaces = self
            .flanks
            .into_iter()
            .map(|(face, flank)| (face, flank.surface))
            .chain(
                self.rounds
                    .into_iter()
                    .map(|(face, round)| (face, round.surface)),
            )
            .chain(
                self.grown
                    .into_iter()
                    .filter_map(|face| Some((face, self.flats.remove(&face)?))),
            )
            .collect();
        Plan {
            surfaces,
            faces,
            points: self.points,
            placed: self.placed,
            tolerance: self.tolerance,
        }
    }
}

/// What the body is given.
struct Plan {
    surfaces: Vec<(FaceId, Surface)>,
    /// The faces with a new edge.
    faces: BTreeSet<FaceId>,
    points: BTreeMap<VertexId, Vec3>,
    placed: BTreeMap<EdgeId, Placed>,
    tolerance: f64,
}

/// The plan for the thread whose faces `replacements` moves; `None` where it is not handled.
fn plan(
    k: &Kernel,
    b: &Brep,
    replacements: &[(FaceId, Surface)],
    moved: &[FaceId],
) -> Result<Option<Plan>> {
    let given: BTreeMap<FaceId, &Surface> = replacements.iter().map(|(f, s)| (*f, s)).collect();
    let faces = brep1::faces(b, None)?;
    let mut surfaces = Vec::new();
    for &face in &faces {
        let new = match given.get(&face) {
            Some(&new) => Some(new),
            None => b.face(face)?.surface.as_ref(),
        };
        let Some(mut surface) = new.cloned() else {
            return Ok(None);
        };
        let _ = surface.set_owner(None);
        surfaces.push(surface);
    }
    let Some(reach) = thread_extension_reach(k, b, &faces, &surfaces, moved)? else {
        return Ok(None);
    };
    let surfaces = faces.into_iter().zip(surfaces).collect();
    let moving = given.into_keys().collect();
    let Some(mut thread) = Thread::new(k, b, &surfaces, &moving, &reach)? else {
        return Ok(None);
    };
    Ok(thread.place_all(k)?.then(|| thread.plan()))
}

/// Gives the body its new geometry. `false` where a tolerance had to grow for it.
fn apply(k: &mut Kernel, b: &mut Brep, plan: Plan) -> Result<bool> {
    let Plan {
        surfaces,
        faces,
        points,
        placed,
        tolerance,
    } = plan;
    let edges: Vec<EdgeId> = placed.keys().copied().collect();
    let vertices: Vec<VertexId> = points.keys().copied().collect();
    // Replacing a surface drops all its face's trims. One continued with its parameters kept still
    // carries those of the edges that stay.
    let mut held = Vec::new();
    for (face, _) in &surfaces {
        for (eu, trim) in face_trims(b, *face, |_| true)? {
            let stays = edgeuse::edge(b, eu)?.is_some_and(|e| !placed.contains_key(&e));
            if stays {
                held.push((eu, trim));
            }
        }
    }
    brep3::edit_brep(k, b, |k, b, scope| {
        let key_of = scope.env.key_of;
        for (face, surface) in surfaces {
            let this = key_of(EntityRef::Face(face));
            brep2::replace_surface(
                k,
                b,
                scope.env,
                face,
                surface,
                this,
                brep2::OldSurface::Delete,
                false,
            )?;
        }
        put_trims_back(b, &held)?;
        for (v, at) in points {
            vertex::set_point(
                b,
                v,
                at,
                scope.env.records,
                scope.env.attributes,
                scope.env.context.as_deref_mut(),
                key_of(EntityRef::Vertex(v)),
                &|vu| key_of(EntityRef::Vertexuse(vu)),
            )?;
            vertex::set_tolerance(b, v, tolerance, false, true)?;
        }
        let mut trimmed = Vec::new();
        for (e, Placed { curve, trims }) in placed {
            // (this drops the edge's old trims on both its faces)
            edge::replace_3d_curve(b, e, Some(curve), scope.env)?;
            // A trim still to be made is fitted to its edge's tolerance, and the edge raised to
            // twice its distance: a quarter for the fit keeps the edge within the whole.
            let fit = if trims.is_empty() { 0.25 } else { 1.0 };
            edge::set_tolerance(b, e, fit * tolerance, false, false)?;
            trimmed.push((e, trims));
        }
        for (e, trims) in trimmed {
            for (face, trim, gap) in trims {
                let eu = edge::edgeuse_of_face(b, e, Some(face))?
                    .ok_or_else(|| SolidError::invalid_input(OP, "an edge left its face"))?;
                set_uv_trim_curve(b, eu, UvTrimCurveArg::New(Box::new(trim)), gap, true, None)?;
            }
        }
        for face in faces {
            create_uv_trim_curves_notified(k, b, face, true, None, Some(&mut *scope.env))?;
        }
        for &e in &edges {
            edge::set_tolerance(b, e, tolerance, true, false)?;
        }
        Ok(())
    })?;
    for e in edges {
        if edge::tolerance(b, e)? > tolerance {
            return Ok(false);
        }
    }
    for v in vertices {
        if vertex::tolerance(b, v)? > tolerance {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a flat face shows that `b` faces out: the whole body lies behind it, and its outer side
/// faces away. An edit in place turns no face over, so the body's volume is positive then, with no
/// integral over the thread. Within three times the largest tolerance of the body's parts: a curved
/// face's proved box is grown by twice its own, also where the face only touches the flat one. A
/// thread's own faces need no box ([`is_farthest_on_its_edges`]): that of a flank, over whole
/// turns and the whole profile, always reaches past the rod's ends.
fn faces_out(k: &Kernel, b: &Brep) -> Result<bool> {
    let mut tolerance = b.tolerance();
    let mut boxes = Vec::new();
    for e in brep1::edges(b, None)? {
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(false);
        };
        let Some(bounds) = curve.certified_bounding_box(k, &edge::interval(b, e)?)? else {
            return Ok(false);
        };
        boxes.push(bounds);
        tolerance = tolerance.max(edge::tolerance(b, e)?);
    }
    for v in brep1::vertices(b, None)? {
        tolerance = tolerance.max(vertex::tolerance(b, v)?);
    }
    let faces = brep1::faces(b, None)?;
    let mut flats = Vec::new();
    let mut curved = Vec::new();
    let mut scratch = None;
    for &face in &faces {
        tolerance = tolerance.max(b.face(face)?.tolerance);
        let Some(surface) = b.face(face)?.surface.as_ref() else {
            return Ok(false);
        };
        // (a flat face lies within its edges' box)
        if let SurfaceKind::Plane(plane) = surface.kind() {
            let Some(outer) = crate::topology::face::p2::outer_faceuse(b, face)? else {
                continue;
            };
            let side = match b.faceuse(outer)?.orientation {
                OrientType::Same => 1.0,
                OrientType::Opposite => -1.0,
                OrientType::Unknown => continue,
            };
            let at = plane.position();
            let turned = (plane.uv_scale().x * plane.uv_scale().y).signum();
            let normal = at.x_axis().cross(at.y_axis()) * turned;
            flats.push((at.origin(), normal * side));
            continue;
        }
        curved.push((face, surface));
    }
    let behind = |bounds: &Extent3d, origin: Vec3, out: Vec3| {
        let from = origin.to_array();
        let out = out.to_array();
        // the box's corner farthest out
        let most: f64 = (0..3)
            .map(|i| {
                let (lo, hi) = (bounds.min_at(i), bounds.max_at(i));
                let (Some(&o), Some(&n)) = (from.get(i), out.get(i)) else {
                    return f64::NAN;
                };
                ((lo - o) * n).max((hi - o) * n)
            })
            .sum();
        most <= 3.0 * tolerance
    };
    let mut proved = BTreeMap::new();
    for (origin, out) in flats {
        if !boxes.iter().all(|bounds| behind(bounds, origin, out)) {
            continue;
        }
        let mut all = true;
        for &(face, surface) in &curved {
            if is_farthest_on_its_edges(surface, out) {
                continue;
            }
            let bounds = match proved.entry(face) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(unknown) => unknown.insert(
                    crate::query::face::p1::proved_bounding_box(k, b, face, &mut scratch)?,
                ),
            };
            all = bounds
                .as_ref()
                .is_some_and(|bounds| behind(bounds, origin, out));
            if !all {
                break;
            }
        }
        if all {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Moves the thread of `b` onto `replacements` ([`super::screw_reach::prepare_offset`]'s, for the
/// picked faces `moved`) in place. `false`, and the body as it came in, where the thread or the
/// move is not of the kind handled here: the caller then moves it the general way.
///
/// # Errors
/// A cancellation, an unmet kernel dependency, or a flat of the thread that is proved to close on the way
/// ([`closes_a_flat`]): no other way keeps it. Anything else is `false`.
pub(super) fn offset(
    k: &mut Kernel,
    b: &mut Brep,
    replacements: &[(FaceId, Surface)],
    moved: &[FaceId],
) -> Result<bool> {
    let plan = match plan(k, b, replacements, moved) {
        Err(e) if closes_a_flat(&e) => return Err(e),
        plan => ignored(plan)?.flatten(),
    };
    let Some(plan) = plan else {
        return Ok(false);
    };
    let done = b.with_rollback(
        |b| {
            let mut input = InputStanding::of(b)?;
            if !apply(k, b, plan)? {
                return Ok(false);
            }
            let out = ignored(faces_out(k, b))?.unwrap_or(false);
            refuse_unsound_facing(k, b, &mut input, out)?;
            Ok(true)
        },
        |done| matches!(done, Ok(true)),
    );
    Ok(ignored(done)?.unwrap_or(false))
}

/// Carries the thread flank `face` of `b`, which an earlier offset moved, onto its own `surface`
/// moved along the axis, in place as [`offset`]. `false`, and the body as it came in, for any
/// other face or move: the caller then moves it the general way.
///
/// Where a corner on an end slides past the end of the piece it bounds, the pieces are joined and the
/// seams turned first, as Offset Face does it. The general way refuses such a move.
///
/// # Errors
/// Those of [`offset`].
pub(super) fn carry(k: &mut Kernel, b: &mut Brep, face: FaceId, surface: &Surface) -> Result<bool> {
    if surface
        .kept_sweep()
        .is_none_or(|definition| definition.normal_offset_source().is_none())
    {
        return Ok(false);
    }
    let moved = [(face, surface.clone())];
    if offset(k, b, &moved, &[face])? {
        return Ok(true);
    }
    let Some(slides) = ignored(slides_onto(k, b, face, surface))?.filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    let joined = b.with_rollback(
        |b| Ok(slides.rechart(k, b)? && offset(k, b, &moved, &[face])?),
        |done| matches!(done, Ok(true)),
    );
    Ok(ignored(joined)?.unwrap_or(false))
}

/// [`carry`] once the general way has refused the move too: the vertices that only split a rim of the
/// thread's ends or chamfers are joined first, as Offset Face does it last, so that no corner slides past
/// one. `false`, and the body as it came in, where there are none or that does not build either.
///
/// # Errors
/// Those of [`offset`].
pub(super) fn carry_past_splits(
    k: &mut Kernel,
    b: &mut Brep,
    face: FaceId,
    surface: &Surface,
) -> Result<bool> {
    if surface
        .kept_sweep()
        .is_none_or(|definition| definition.normal_offset_source().is_none())
    {
        return Ok(false);
    }
    let moved = [(face, surface.clone())];
    let splits = super::offset_faces::thread_rim_splits(b, &moved)?;
    if splits.is_empty() {
        return Ok(false);
    }
    let joined = b.with_rollback(
        |b| {
            crate::topology::brep::p5::remove_topological_joins_between_curves(k, b, &splits)?;
            carry(k, b, face, surface)
        },
        |done| matches!(done, Ok(true)),
    );
    Ok(ignored(joined)?.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rod's wall only touches the planes of its ends, so they show that it faces out; with every
    /// face flipped they do not.
    #[test]
    fn a_rods_ends_show_that_it_faces_out() {
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_cylinder;
        use crate::topology::face::p1::flip_face_orientation;
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        assert!(faces_out(&k, &b).unwrap());
        for f in b.face_list().to_vec() {
            flip_face_orientation(&mut b, f).unwrap();
        }
        assert!(!faces_out(&k, &b).unwrap());
    }

    /// The root corner of the M10x1.5 hole of ten millimetres, 11.52 degrees from the split it
    /// moves towards: 11.91 passes it, 9.53 does not, on the land's end arc as on its helix.
    #[test]
    fn an_edge_is_kept_only_while_its_corner_stays_on_it() {
        let turned = |x: f64| x.to_radians();
        let margin = turned(0.01);
        assert!(new_sweep(turned(11.52), [0.0, turned(-9.53)], margin).is_some());
        assert!(new_sweep(turned(11.52), [0.0, turned(-11.91)], margin).is_none());
        assert!(new_sweep(turned(11.52), [0.0, turned(-11.515)], margin).is_none());
        // the other way round, and by its start
        assert!(new_sweep(turned(-11.52), [turned(-9.53), 0.0], margin).is_some());
        assert!(new_sweep(turned(-11.52), [turned(-11.91), 0.0], margin).is_none());
        // an arc that would meet its own start
        assert!(new_sweep(turned(355.0), [0.0, turned(6.0)], margin).is_none());
    }

    #[test]
    fn an_arc_runs_over_a_seam_only_between_its_ends() {
        let turned = |x: f64| x.to_radians();
        let margin = turned(0.01);
        assert!(runs_over(0.0, turned(-10.0), turned(20.0), margin));
        assert!(!runs_over(0.0, turned(10.0), turned(20.0), margin));
        assert!(runs_over(0.0, turned(10.0), turned(-20.0), margin));
        // at an end, and all the way round from it
        assert!(!runs_over(0.0, 0.0, turned(20.0), margin));
        assert!(!runs_over(0.0, turned(-20.0), turned(20.0), margin));
        assert!(!runs_over(turned(30.0), turned(30.0), TAU, margin));
        assert!(!runs_over(turned(30.0), turned(30.0), -TAU, margin));
    }
}
