//! A convex round that ends on a step beside it at the very vertex where the face it rolls on
//! runs on, tangentially, into the next one: the wall carried on past the step.
//!
//! Not upstream (solidcore's). A convex round (one that takes material away) along the edge
//! where a flat wall meets a top ends where the wall steps back: at a vertex the edge shares
//! with a flat end face, the step. Where the top is one face there, the End is an ordinary one:
//! the two contact lines run to the step's plane, carried on into the part, and the round ends
//! on that plane. Where a smooth seam of the top starts at that same vertex (a flat top turning
//! into a hollow or a hump there), the contact line on the top crosses the seam at once and ends
//! on the step's plane from the face past it, and the round between the wall and that face has
//! no edge of the part to roll along: the wall stops at the vertex. No corner of the blend
//! executives covers an End across two faces, and the corner's edges are not computed.
//!
//! The round is the same one the executives build where the seam lies before the step, the wall
//! still beside it. [`plan`] decides where that applies and lays out what carries the wall on.
//! The application then:
//!
//! 1. builds the notch's column: the corner between the wall's plane and the step's plane, as
//!    far as the round reaches from the vertex ([`PastSeam::profile`], extruded along the line
//!    those two planes meet in, [`PastSeam::levels`]);
//! 2. clears the part past the column's far side ([`PastSeam::beyond`], [`PastSeam::clear`]),
//!    so that the round's end there meets one flat face and not the stepped wall, and joins to
//!    the part what lies in the column below the top's next face ([`PastSeam::support`]): the
//!    wall runs on past the step, and an edge with it between the wall and that face;
//! 3. rounds the picked edges and their run-on inside the columns on that body;
//! 4. takes off the part what that round took off the carried-on body, less the columns. The
//!    step's plane is a side of the column, so the round ends on it, and nothing of the fill
//!    and nothing past the step's plane is touched.
//!
//! On the part's side of the step's plane the carried-on body is the part, so what is taken off
//! is the round of the part's own faces.

use crate::blend::chamfer_side::outward;
use crate::blend::fill_past_rim::{frame_square_to, seen, Piece};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::past_opening::{support, Support};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::edge_turn::leaving;
use crate::surface::implicit::Implicit;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, SolidError, Vec3};

const OP: &str = "blend::past_seam::plan";

/// How far the column reaches into the part, in depths of the round's contact line on the top
/// behind the wall: past that line, so the round on the carried-on body has left the part's side
/// of the step's plane before the column ends.
const DEPTH: f64 = 1.25;

/// How much further along the wall than the contact line's end on the step's plane the column
/// reaches, in the same depths.
const PAST: f64 = 0.25;

/// How far the column reaches below the vertex, in lengths of the round's legs.
const BELOW: f64 = 2.0;

/// The sine of the angle two faces' normals may differ by on a smooth seam.
const SMOOTH: f64 = 1e-6;

/// The least sine of the angle between the wall, the step and the top for the corner between
/// them to be laid out.
const APART: f64 = 1e-2;

/// How near the picked edges' middles lie to the carried-on body's edges that carry them, in
/// sizes of the part.
const FIND: f64 = 1e-6;

/// Where a convex round's edge ends on a step at a smooth seam of its top, and what carries the
/// wall on past it (the module's steps).
#[derive(Debug, Clone, PartialEq)]
pub struct PastSeam {
    /// The flat face that stops at the vertex.
    pub wall: FaceId,
    /// The flat face the round ends on.
    pub step: FaceId,
    /// The top's face past the seam.
    pub run_on: FaceId,
    /// The column's frame, square to the line the wall's and the step's planes meet in: its
    /// origin (the vertex) and unit `x` and `y`, with `x` × `y` that line's direction out of
    /// the top.
    pub frame: [Vec3; 3],
    /// The column's outline in the frame, counter-clockwise: two of its sides lie in the wall's
    /// and the step's planes.
    pub profile: Vec<Vec<Piece>>,
    /// The column's extent along the direction from the vertex.
    pub levels: [f64; 2],
    /// The outline, in the frame, of what is cleared past the column's far side: a rectangle on
    /// that side, as deep as the column and as far out of the wall. It lies wholly past the
    /// step's plane.
    pub beyond: Vec<Vec<Piece>>,
    /// The cleared column's extent along the direction from the vertex.
    pub clear: [f64; 2],
    /// The material of the top's next face, carried on over the column.
    pub support: Support,
    /// The part's tolerance for finding the edges again
    /// ([`crate::blend::past_opening::edges_through`]).
    pub tolerance: f64,
}

fn invalid(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// The outward unit normal of the face `f` at the end `v` of its edge `e`, with the edge use and
/// its parameter there.
fn normal_at(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    e: EdgeId,
    v: VertexId,
) -> Result<Option<(Vec3, crate::topology::EdgeuseId, f64)>> {
    let Some(u) = edge::edgeuse_of_face(b, e, Some(f))? else {
        return Ok(None);
    };
    let interval = b.edge(e)?.interval;
    let t = if edge::start_vertex(b, e)? == Some(v) {
        interval.evaluate(0.0)
    } else {
        interval.evaluate(1.0)
    };
    let (_, n) = outward(k, b, u, t)?;
    Ok(Some((n, u, t)))
}

/// The unit direction the edge `e` leaves its end `v` in.
fn leaves(k: &Kernel, b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<Vec3>> {
    Ok(leaving(k, b, e, v)?.and_then(|d| d.unitize().ok()))
}

/// The one edge at `v` between the faces `f` and `g`.
fn edge_between(b: &Brep, v: VertexId, f: FaceId, g: FaceId) -> Result<Option<EdgeId>> {
    let mut found = None;
    for e in vertex::edges(b, v, None)? {
        let faces = edge::faces(b, e, None)?;
        if faces.len() == 2 && faces.contains(&f) && faces.contains(&g) {
            if found.is_some() {
                return Ok(None);
            }
            found = Some(e);
        }
    }
    Ok(found)
}

/// The plan at the chain's end vertex `v` on its edge `e`; `None` where it does not apply.
fn plan_at(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    v: VertexId,
    radius: f64,
    near: f64,
) -> Result<Option<PastSeam>> {
    let own = edge::faces(b, e, None)?;
    let [s0, s1] = *own.as_slice() else {
        return Ok(None);
    };
    let around = vertex::faces(b, v)?;
    let others: Vec<FaceId> = around
        .iter()
        .copied()
        .filter(|f| *f != s0 && *f != s1)
        .collect();
    let [o0, o1] = *others.as_slice() else {
        return Ok(None);
    };
    if around.len() != 4 || s0 == s1 {
        return Ok(None);
    }
    let mut found = None;
    for (top, wall, run_on, step) in [
        (s0, s1, o0, o1),
        (s0, s1, o1, o0),
        (s1, s0, o0, o1),
        (s1, s0, o1, o0),
    ] {
        if let Some(p) = plan_around(k, b, e, v, [top, wall, run_on, step], radius, near)? {
            if found.is_some() {
                return Ok(None);
            }
            found = Some(p);
        }
    }
    Ok(found)
}

/// [`plan_at`] with the four faces at the vertex named: the `top` the seam lies on, the `wall`
/// that stops there, the top's next face `run_on` and the `step`.
fn plan_around(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    v: VertexId,
    [top, wall, run_on, step]: [FaceId; 4],
    radius: f64,
    near: f64,
) -> Result<Option<PastSeam>> {
    // the wall and the step stand on planes, and meet in an edge at the vertex, the seam in
    // another
    let plane = |f: FaceId| -> Result<bool> {
        Ok(matches!(
            crate::blend::fill_past_rim::exact_implicit_of(k, b, f)?,
            Some(Implicit::Plane { .. })
        ))
    };
    if !plane(wall)? || !plane(step)? {
        return Ok(None);
    }
    let (Some(seam), Some(upright)) = (
        edge_between(b, v, top, run_on)?,
        edge_between(b, v, wall, step)?,
    ) else {
        return Ok(None);
    };
    let (Some((top_out, ..)), Some((next_out, seam_use, seam_t))) = (
        normal_at(k, b, top, seam, v)?,
        normal_at(k, b, run_on, seam, v)?,
    ) else {
        return Ok(None);
    };
    if top_out.cross(next_out).length() > SMOOTH || top_out.dot(next_out) <= 0.0 {
        return Ok(None);
    }
    let (Some((wall_out, ..)), Some((step_out, ..))) = (
        normal_at(k, b, wall, upright, v)?,
        normal_at(k, b, step, upright, v)?,
    ) else {
        return Ok(None);
    };
    let (Some(back), Some(seam_dir)) = (leaves(k, b, e, v)?, leaves(k, b, seam, v)?) else {
        return Ok(None);
    };
    // the line the wall's and the step's planes meet in, out of the top
    let across = wall_out.cross(step_out);
    if across.length() < APART {
        return Ok(None);
    }
    let mut up = across.unitize()?;
    if up.dot(top_out) < 0.0 {
        up *= -1.0;
    }
    if up.dot(top_out) < APART {
        return Ok(None);
    }
    // seen along it: the wall's line on past the vertex, and the way into the part
    let along = (back - up * back.dot(up)) * -1.0;
    if along.length() < APART {
        return Ok(None);
    }
    let along = along.unitize()?;
    let into = wall_out * -1.0;
    // the part falls away at the step
    if along.dot(step_out) < APART {
        return Ok(None);
    }
    // how far along the wall a direction into the part runs for each unit of depth
    let run = |d: Vec3| -> Option<f64> {
        let depth = d.dot(into);
        (depth.abs() >= APART).then(|| d.dot(along) / depth)
    };
    let (Some(step_run), true) = (run(step_out.cross(up)), seam_dir.dot(into) >= APART) else {
        return Ok(None);
    };
    let Some(seam_run) = run(seam_dir) else {
        return Ok(None);
    };
    // the notch lies wholly past the seam: a step leaning back over it would have the top's
    // first face over part of the notch too
    if step_run < seam_run - SMOOTH {
        return Ok(None);
    }
    // the round's contact lines at the vertex: how far behind the wall the one on the top lies,
    // and the length of each leg
    let lean = wall_out.dot(top_out);
    if 1.0 - lean.abs() < APART {
        return Ok(None);
    }
    let depth = radius * (1.0 - lean);
    let leg = radius * ((1.0 - lean) / (1.0 + lean)).sqrt();
    let deep = DEPTH * depth;
    let far = DEPTH * depth * step_run.max(0.0) + PAST * depth;
    let end = vertex::point(b, v)?;
    let frame = frame_square_to(end, up)?;
    let corners = [
        end,
        end + along * far,
        end + along * far + into * deep,
        end + along * (deep * step_run) + into * deep,
    ]
    .map(|p| seen(&frame, p));
    let past = [
        end + along * far - into * deep,
        end + along * (far + deep) - into * deep,
        end + along * (far + deep) + into * deep,
        end + along * far + into * deep,
    ]
    .map(|p| seen(&frame, p));
    // counter-clockwise in the frame
    let turned = |ring: [[f64; 2]; 4]| {
        if into.dot(up.cross(along)) > 0.0 {
            ring
        } else {
            let [a, p, q, r] = ring;
            [a, r, q, p]
        }
    };
    let outline = |[a, p, q, r]: [[f64; 2]; 4]| {
        vec![[(a, p), (p, q), (q, r), (r, a)]
            .map(|(a, b)| Piece::Line { a, b })
            .to_vec()]
    };
    let ring = turned(corners);
    // the top may rise or fall over the notch by less than the notch is long
    let levels = [-(BELOW * leg + far.max(deep)), far.max(deep)];
    let [o, x, y] = frame;
    let around: Vec<Point3> = ring
        .iter()
        .flat_map(|q| levels.map(|h| o + x * q[0] + y * q[1] + up * h))
        .collect();
    let reach = 4.0 * (far + deep + leg + levels[1] - levels[0]);
    let Some(material) = support(k, b, run_on, seam_use, seam_t, &around, reach)? else {
        return Ok(None);
    };
    Ok(Some(PastSeam {
        wall,
        step,
        run_on,
        frame,
        profile: outline(ring),
        levels,
        beyond: outline(turned(past)),
        clear: [levels[0] - leg, 2.0 * (far + deep)],
        support: material,
        tolerance: near,
    }))
}

/// Where a convex round of `radius` along the chain `edges` ends on a step at a smooth seam of
/// its top, one plan per such end; `None` where no end of the chain does, or an edge of it is
/// not convex (the module docs).
///
/// # Errors
/// [`SolidError::InvalidInput`] for no edges or a radius not finite and positive; the kernel's
/// errors reading the faces, edges and surfaces.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radius: f64,
) -> Result<Option<Vec<PastSeam>>> {
    if edges.is_empty() {
        return Err(invalid("there is an edge"));
    }
    if !(radius.is_finite() && radius > 0.0) {
        return Err(invalid("the radius is finite and positive"));
    }
    // the chain's ends: the vertices one edge of it meets
    let mut met: Vec<(VertexId, EdgeId, usize)> = Vec::new();
    for &e in edges {
        for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
            .into_iter()
            .flatten()
        {
            match met.iter_mut().find(|(w, ..)| *w == v) {
                Some((.., n)) => *n += 1,
                None => met.push((v, e, 1)),
            }
        }
    }
    met.retain(|&(.., n)| n == 1);
    // the topology alone turns most parts away
    let mut four = false;
    for &(v, ..) in &met {
        four |= vertex::faces(b, v)?.len() == 4;
    }
    if !four {
        return Ok(None);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let mut plans = Vec::new();
    for (v, e, _) in met {
        if let Some(p) = plan_at(k, b, e, v, radius, size * FIND)? {
            plans.push(p);
        }
    }
    if plans.is_empty() {
        return Ok(None);
    }
    for &e in edges {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    Ok(Some(plans))
}
