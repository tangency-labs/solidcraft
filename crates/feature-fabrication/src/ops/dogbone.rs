//! Dogbone reliefs: the recipe that finds the inside corners of a body a router's round bit
//! cannot cut sharp, and the relief each gets, from the kernel's [`crate::dogbone`]
//! primitive (which computes every point, direction and length).
//!
//! [`plan`] reads the body's topology and exact geometry: each straight edge picked (or each straight edge along a
//! picked planar face's normal that meets the face, such as the walls of a pocket on its floor)
//! between two planar faces, with the faces' planes, the wall edges beside it and the faces at
//! its ends; the kernel says whether it is an inside corner and, if so, the cylinder that
//! relieves it. A relief runs the edge's length, past an end only where the faces there face on
//! along the edge (open: the top of a pocket or both ends of a slot through the plate), so it
//! never cuts below a blind pocket's floor. The application cuts the cylinders from the body;
//! [`plan`] says which edges it skipped and why. [`faces_at`] says which face a picked point
//! means, on the exact faces.

use crate::dogbone as k;
use crate::{Refused, Result};
use std::cell::OnceCell;

use solidcraft_kernel::Body;
use solidcraft_kernel::api::body_values::EdgeCurveKind;
use solidcraft_kernel::api::topology::{BodyTopology, TopoLoop, TopoShell};
use solidcraft_math::Vec3;

const OP: &str = "dogbone";

pub use crate::dogbone::{Options, Side, Skip, Style};

/// How far (radians) an edge may lean from the bit's axis and still run along it.
pub const AXIS_TOLERANCE: f64 = 1.0e-6;

/// Most edges and faces one plan takes.
pub const MAX_PICKS: usize = 10_000;

/// What a body's reliefs are cut with, and which edges get one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyOptions {
    /// The bit and the style.
    pub relief: Options,
    /// The bit's axis: a picked edge not along it is skipped, unless a picked face takes it as a
    /// corner. `None`: any direction. A picked face's corners are always along its normal.
    pub along: Option<[f64; 3]>,
}

/// Why an edge or a face gets no relief.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// The kernel's reason for the corner ([`Skip`]): convex, too open, ….
    Corner(Skip),
    /// The faces on either side continue each other: no corner.
    Smooth,
    /// The edge is not a straight line.
    NotStraight,
    /// The edge is not between exactly two faces of the body (a sheet's edge, a seam).
    NotTwoFaces,
    /// A face at the edge (or the picked face) is not planar.
    NotPlanar,
    /// The edge does not run along the bit's axis.
    NotAlong,
    /// The picked face has no straight edge along its normal at its corners.
    NoCorners,
}

/// The cylinder a relief is cut with ([`k::ReliefCylinder`]), in the record's points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cylinder {
    /// The centre of its base circle.
    pub base: [f64; 3],
    /// Its unit axis, from the base.
    pub axis: [f64; 3],
    /// Its radius: the bit's.
    pub radius: f64,
    /// Its length along the axis.
    pub height: f64,
}

/// A relief to cut: where its edge is and the cylinder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tool {
    /// The middle of the record edge relieved.
    pub at: [f64; 3],
    /// The cylinder to cut.
    pub cylinder: Cylinder,
}

/// An edge or a picked face that got no relief.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skipped {
    /// The record edge, for an edge.
    pub edge: Option<usize>,
    /// The record face, for a picked face with no corners.
    pub face: Option<usize>,
    /// A point on it: an edge's middle, a face's first vertex.
    pub at: [f64; 3],
    /// Why.
    pub why: Why,
}

/// The reliefs of a body: what to cut, and what was skipped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The cylinders to cut, one per relieved edge, in the order the edges were taken.
    pub tools: Vec<Tool>,
    /// The edges and faces skipped, and why.
    pub skipped: Vec<Skipped>,
}

/// The reliefs of `body` at its edges `edges` and at the corners of its faces `faces` (canonical
/// indices, the record's for a body solidcore holds), each edge once.
///
/// # Errors
/// [`Refused::argument(OP)`] for an index past the body's edges or faces, more than [`MAX_PICKS`]
/// of either, or options the kernel refuses; the kernel's refusal of a point that is not finite.
pub fn plan(body: &Body, edges: &[usize], faces: &[usize], options: &BodyOptions) -> Result<Plan> {
    options.relief.checked().map_err(|_| Refused::argument(OP))?;
    if edges.len() > MAX_PICKS || faces.len() > MAX_PICKS {
        return Err(Refused::argument(OP));
    }
    plan_read(&Read::of(body), edges, faces, options)
}

/// [`plan`] on what `body` reads.
fn plan_read(body: &Read, edges: &[usize], faces: &[usize], options: &BodyOptions) -> Result<Plan> {
    let relief = options.relief.checked().map_err(|_| Refused::argument(OP))?;
    if edges.len() > MAX_PICKS || faces.len() > MAX_PICKS {
        return Err(Refused::argument(OP));
    }
    if edges.iter().any(|e| *e >= body.edge_count()) || faces.iter().any(|f| *f >= body.face_count()) {
        return Err(Refused::argument(OP));
    }
    let along = options.along.map(Vec3::from);
    let mut out = Plan::default();
    let mut seen: Vec<usize> = Vec::new();
    // Picked edges off the bit's axis: a picked face may still take one as a corner along its
    // own normal, so they are left to the faces and reported only if no face takes them.
    let mut off_axis: Vec<usize> = Vec::new();
    for e in edges {
        if seen.contains(e) || off_axis.contains(e) {
            continue;
        }
        let before = out.skipped.len();
        relieve(body, *e, along, &relief, &mut out)?;
        if out.skipped.iter().skip(before).any(|s| s.why == Why::NotAlong) {
            off_axis.push(*e);
        } else {
            seen.push(*e);
        }
    }
    for f in faces {
        let Some(axis) = face_outward(body, *f)? else {
            out.skipped.push(Skipped { edge: None, face: Some(*f), at: face_point(body, *f), why: Why::NotPlanar });
            continue;
        };
        let corners = face_corners(body, *f, axis)?;
        if corners.is_empty() {
            out.skipped.push(Skipped { edge: None, face: Some(*f), at: face_point(body, *f), why: Why::NoCorners });
        }
        for e in corners {
            if seen.contains(&e) {
                continue;
            }
            seen.push(e);
            relieve(body, e, Some(axis), &relief, &mut out)?;
        }
    }
    out.skipped.retain(|s| !(s.why == Why::NotAlong && s.edge.is_some_and(|e| seen.contains(&e))));
    Ok(out)
}

/// What [`plan`] reads of a body: its topology ([`Body::topology`]), each face's loops and the
/// shells read once, and the exact curves, surfaces and points it asks the body for
/// ([`Body::edge_curve_kind`], [`Body::edge_exact`], [`Body::face_exact`],
/// [`Body::vertex_point`]); no record.
struct Read<'a> {
    body: Exact<'a>,
    topology: BodyTopology<'a>,
    /// Each face's loops, in stored order.
    loops: Vec<Vec<TopoLoop>>,
    /// The body's shells, in order.
    shells: Vec<TopoShell>,
    /// Each face's outward unit normal once asked ([`face_outward`]).
    outward: Vec<OnceCell<Option<Vec3>>>,
}

impl<'a> Read<'a> {
    fn of(body: &'a Body) -> Self {
        let topology = body.topology();
        let loops: Vec<Vec<TopoLoop>> = (0..topology.face_count()).map(|f| topology.face_loops(f).unwrap_or_default()).collect();
        let outward = (0..loops.len()).map(|_| OnceCell::new()).collect();
        Read { body: Exact::Body(body), topology, shells: topology.shells(), loops, outward }
    }

    /// [`Read::of`] a record's own topology and geometry, for tests that alter a record in ways
    /// a body would not take (an edge with one use, a seam).
    #[cfg(test)]
    fn of_record(record: &'a solidcraft_kernel::api::record::brep::Brep) -> Self {
        let topology = BodyTopology::Record(record);
        let loops: Vec<Vec<TopoLoop>> = (0..topology.face_count()).map(|f| topology.face_loops(f).unwrap_or_default()).collect();
        let outward = (0..loops.len()).map(|_| OnceCell::new()).collect();
        Read { body: Exact::Record(record), topology, shells: topology.shells(), loops, outward }
    }

    fn edge_count(&self) -> usize {
        self.topology.edge_count()
    }

    fn face_count(&self) -> usize {
        self.loops.len()
    }

    /// Edge `e`'s start and end vertices.
    fn vertices(&self, e: usize) -> Option<[u32; 2]> {
        self.topology.edge_vertices(e)
    }

    /// Where vertex `v` is.
    fn point(&self, v: u32) -> Option<Vec3> {
        match self.body {
            Exact::Body(b) => b.vertex_point(v as usize),
            #[cfg(test)]
            Exact::Record(r) => r.vertices.get(v as usize).map(|x| Vec3::from(x.point)),
        }
    }

    /// Whether edge `e` runs on a line.
    fn on_line(&self, e: usize) -> bool {
        match self.body {
            Exact::Body(b) => b.edge_curve_kind(e) == EdgeCurveKind::Line,
            #[cfg(test)]
            Exact::Record(r) => r.edges.get(e).is_some_and(|x| matches!(x.curve, solidcraft_kernel::api::record::brep::Curve::Line { .. })),
        }
    }

    /// Whether edge `e` runs on a line and takes its parameter on it, not on a B-spline form.
    fn straight(&self, e: usize) -> bool {
        self.on_line(e) && self.edge_exact(e).is_some_and(|x| x.form.is_none())
    }

    fn edge_exact(&self, e: usize) -> Option<solidcraft_kernel::EdgeExact> {
        match self.body {
            Exact::Body(b) => b.edge_exact(e),
            #[cfg(test)]
            Exact::Record(r) => r.edges.get(e).map(|x| solidcraft_kernel::EdgeExact {
                curve: x.curve.clone(),
                form: x.nurbs.as_deref().cloned(),
                interval: x.interval,
            }),
        }
    }

    fn face_exact(&self, f: usize) -> Option<solidcraft_kernel::FaceExact> {
        match self.body {
            Exact::Body(b) => b.face_exact(f),
            #[cfg(test)]
            Exact::Record(r) => {
                r.faces.get(f).map(|x| solidcraft_kernel::FaceExact { surface: x.surface.clone(), form: x.nurbs.as_deref().cloned() })
            }
        }
    }
}

/// Where [`Read`] takes points, curves and surfaces from.
#[derive(Clone, Copy)]
enum Exact<'a> {
    /// The body's queries.
    Body(&'a Body),
    /// A record's own, in tests.
    #[cfg(test)]
    Record(&'a solidcraft_kernel::api::record::brep::Brep),
}

/// The record face of `body` that each of `points`
/// picks: the face nearest the point as trimmed, on the exact geometry
/// ([`Body::faces_within`]), when it is no farther than `reach`; `None` where no face is that
/// near. Of faces equally near (a point on the edge between two), the first in record order.
///
/// # Errors
/// [`Refused::argument(OP)`] for more than [`MAX_PICKS`] points, a point that is not finite, or a
/// `reach` that is not finite or is negative; any other kernel error.
pub fn faces_at(body: &Body, points: &[[f64; 3]], reach: f64) -> Result<Vec<Option<usize>>> {
    if points.len() > MAX_PICKS || !(reach.is_finite() && reach >= 0.0) {
        return Err(Refused::argument(OP));
    }
    if points.iter().any(|p| !p.iter().all(|x| x.is_finite())) {
        return Err(Refused::argument(OP));
    }
    let mut out = Vec::with_capacity(points.len());
    for p in points {
        let near = body.faces_within(Vec3::from(*p), reach).map_err(|e| Refused::from_kernel(OP, e))?;
        let mut best: Option<(f64, usize)> = None;
        for (f, d) in near {
            if d <= reach && best.is_none_or(|(x, _)| d < x) {
                best = Some((d, f));
            }
        }
        out.push(best.map(|(_, f)| f));
    }
    Ok(out)
}

/// The relief of edge `e`, or why none, added to `out`: the body read here, the corner and
/// its cylinder decided by the kernel ([`k::edge_relief`]).
fn relieve(body: &Read, e: usize, along: Option<Vec3>, options: &Options, out: &mut Plan) -> Result<()> {
    let Some(line) = ends(body, e) else {
        return Err(Refused::argument(OP));
    };
    let at = <[f64; 3]>::from(line.middle());
    let skip = |why: Why, out: &mut Plan| {
        out.skipped.push(Skipped { edge: Some(e), face: None, at, why });
    };
    let Some([v0, v1]) = body.vertices(e) else {
        return Err(Refused::argument(OP));
    };
    if !body.straight(e) {
        skip(Why::NotStraight, out);
        return Ok(());
    }
    if let Some(axis) = along
        && line.lean(axis)? > AXIS_TOLERANCE
    {
        skip(Why::NotAlong, out);
        return Ok(());
    }
    let [first, second] = match body.topology.edge_face_pair(e) {
        Some([a, b]) if a != b => [a as usize, b as usize],
        _ => {
            skip(Why::NotTwoFaces, out);
            return Ok(());
        }
    };
    let (sides_a, sides_b) = (wall_sides(body, first, e), wall_sides(body, second, e));
    let (Some(wa), Some(wb)) = (wall(body, first, e, &sides_a)?, wall(body, second, e, &sides_b)?) else {
        skip(Why::NotPlanar, out);
        return Ok(());
    };
    let at_start = end_faces(body, v0 as usize, [first, second])?;
    let at_end = end_faces(body, v1 as usize, [first, second])?;
    let at_ends = [at_start.as_slice(), at_end.as_slice()];
    match k::edge_relief(&line, &[wa, wb], at_ends, options)? {
        k::EdgeRelief::Relief(c) => out.tools.push(Tool {
            at,
            cylinder: Cylinder { base: <[f64; 3]>::from(c.base), axis: <[f64; 3]>::from(c.axis), radius: c.radius, height: c.height },
        }),
        k::EdgeRelief::Smooth => skip(Why::Smooth, out),
        k::EdgeRelief::Skipped(why) => skip(Why::Corner(why), out),
    }
    Ok(())
}

/// Edge `e` from its start vertex's point to its end vertex's.
fn ends(body: &Read, e: usize) -> Option<k::Edge> {
    let [a, b] = body.vertices(e)?;
    Some(k::Edge { start: body.point(a)?, end: body.point(b)? })
}

/// Face `f` as a wall of edge `e` beside its straight edges `sides` ([`k::Wall`]); `None` when
/// it is not planar or not used once by one shell.
fn wall<'a>(body: &Read, f: usize, e: usize, sides: &'a [k::Edge]) -> Result<Option<k::Wall<'a>>> {
    let Some(outward) = face_outward(body, f)? else {
        return Ok(None);
    };
    let (Some(shell_forward), Some(loop_forward)) = (shell_sense(body, f), loop_sense(body, f, e)) else {
        return Ok(None);
    };
    // Loops run counter-clockwise about the natural normal, the face on their left; the outward
    // normal is the natural one when the shell uses the face forward.
    Ok(Some(k::Wall { outward, left: loop_forward == shell_forward, sides }))
}

/// Face `f`'s outward unit normal ([`k::outward`]), if it is planar (its surface exact, with no
/// B-spline form of its own) and one shell uses it once.
fn face_outward(body: &Read, f: usize) -> Result<Option<Vec3>> {
    let Some(cell) = body.outward.get(f) else {
        return Err(Refused::argument(OP));
    };
    Ok(*cell.get_or_init(|| {
        let exact = body.face_exact(f)?;
        if exact.form.is_some() {
            return None;
        }
        k::outward(&exact.surface, shell_sense(body, f)?)
    }))
}

/// Whether the one shell using face `f` uses it along its natural normal; `None` when no shell,
/// or more than one use, has it.
fn shell_sense(body: &Read, f: usize) -> Option<bool> {
    let mut found = None;
    for shell in &body.shells {
        if let TopoShell::Faces { faces, .. } = shell {
            for (_, forward) in faces.iter().filter(|(face, _)| *face as usize == f) {
                if found.is_some() {
                    return None;
                }
                found = Some(*forward);
            }
        }
    }
    found
}

/// Whether face `f`'s loop runs along edge `e` from its start to its end; `None` when the face
/// doesn't use it, or uses it twice (a seam).
fn loop_sense(body: &Read, f: usize, e: usize) -> Option<bool> {
    let loops = body.loops.get(f)?;
    let mut found = None;
    for lp in loops {
        if let TopoLoop::Edges(edges) = lp {
            for (_, forward) in edges.iter().filter(|(edge, _)| *edge as usize == e) {
                if found.is_some() {
                    return None;
                }
                found = Some(*forward);
            }
        }
    }
    found
}

/// The straight edges of face `f`'s loops, other than `e`, that meet `e` at a vertex (the wall's
/// edges along the floor and the top): the kernel takes the wall's length beside `e` from them.
fn wall_sides(body: &Read, f: usize, e: usize) -> Vec<k::Edge> {
    let mut out = Vec::new();
    let (Some(vertices), Some(loops)) = (body.vertices(e), body.loops.get(f)) else {
        return out;
    };
    for lp in loops {
        let TopoLoop::Edges(edges) = lp else { continue };
        for (other, _) in edges.iter().filter(|(other, _)| *other as usize != e) {
            let other = *other as usize;
            let Some(other_vertices) = body.vertices(other) else {
                continue;
            };
            let meets = other_vertices.iter().any(|v| vertices.contains(v));
            if !meets || !body.on_line(other) {
                continue;
            }
            if let Some(side) = ends(body, other) {
                out.push(side);
            }
        }
    }
    out
}

/// The outward normals of the faces at vertex `v` other than `walls` (`None` for a face that is
/// not planar): the kernel reads from them whether a relief runs on past `v` (open) or stops
/// there (blind, such as a pocket's floor).
fn end_faces(body: &Read, v: usize, walls: [usize; 2]) -> Result<Vec<Option<Vec3>>> {
    let mut out = Vec::new();
    for f in faces_at_vertex(body, v) {
        if !walls.contains(&f) {
            out.push(face_outward(body, f)?);
        }
    }
    Ok(out)
}

/// The faces with an edge ending at vertex `v`, each once.
fn faces_at_vertex(body: &Read, v: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, loops) in body.loops.iter().enumerate() {
        let touches = loops.iter().any(|lp| match lp {
            TopoLoop::Edges(edges) => {
                edges.iter().any(|(edge, _)| body.vertices(*edge as usize).is_some_and(|ends| ends.iter().any(|x| *x as usize == v)))
            }
            TopoLoop::Vertex(vertex) => *vertex as usize == v,
        });
        if touches {
            out.push(i);
        }
    }
    out
}

/// The straight edges along `axis` with a vertex on face `f`, not on it: the corners of a
/// pocket's walls on its floor, or of a slot's through a plate's face.
fn face_corners(body: &Read, f: usize, axis: Vec3) -> Result<Vec<usize>> {
    let Some(loops) = body.loops.get(f) else {
        return Err(Refused::argument(OP));
    };
    let mut own: Vec<u32> = Vec::new();
    let mut vertices: Vec<u32> = Vec::new();
    for lp in loops {
        match lp {
            TopoLoop::Edges(edges) => {
                for (edge, _) in edges {
                    own.push(*edge);
                    if let Some(ends) = body.vertices(*edge as usize) {
                        vertices.extend(ends);
                    }
                }
            }
            TopoLoop::Vertex(vertex) => vertices.push(*vertex),
        }
    }
    let mut out = Vec::new();
    for i in 0..body.edge_count() {
        let Some(ends_of) = body.vertices(i) else {
            continue;
        };
        if own.iter().any(|o| *o as usize == i) || !ends_of.iter().any(|v| vertices.contains(v)) {
            continue;
        }
        if !body.straight(i) {
            continue;
        }
        let Some(line) = ends(body, i) else {
            continue;
        };
        if line.lean(axis)? <= AXIS_TOLERANCE {
            out.push(i);
        }
    }
    Ok(out)
}

/// A point of face `f` to name it by: its first vertex's.
fn face_point(body: &Read, f: usize) -> [f64; 3] {
    let first = body.loops.get(f).and_then(|loops| {
        loops.iter().find_map(|lp| match lp {
            TopoLoop::Edges(edges) => edges.first().and_then(|(edge, _)| body.vertices(*edge as usize)).map(|[first, _]| first),
            TopoLoop::Vertex(vertex) => Some(*vertex),
        })
    });
    first.and_then(|v| body.point(v)).map_or([0.0; 3], <[f64; 3]>::from)
}

#[cfg(test)]
#[path = "dogbone_tests.rs"]
mod tests;
