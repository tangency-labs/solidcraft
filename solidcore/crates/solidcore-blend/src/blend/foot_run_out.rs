//! The plan of a round or chamfer of a round post's foot (or a round socket's floor edge) that runs
//! past a corner of the opening its edge ends at (tangency-labs/solidcraft#43894). For an
//! application that turns the blend's section about the post's axis and keeps what the floor,
//! carried on up, stands behind.
//!
//! Not upstream (solidcore's). The foot is an arc between a plane square to its axis and a
//! cylinder about it, concave. A hole cut through both beside the post ends the arc. Where the
//! hole's outline turns a corner nearer the arc's end than the blend reaches, the contact line
//! leaves the floor across the edge past that corner, before the arc's end: the executives take
//! it for a run off a cliff between the ends and refuse. The straight foot's answer is
//! [`crate::blend::run_out`]: its section carried past the ends, and ended where the part's walls
//! there, carried on past the floor, close it. This is the same construction about an axis.
//!
//! With the part a uniform prism along the axis just below the floor ([`FootRunOut::below`]) and
//! just above it round the post ([`FootRunOut::above`]), both over the blend's reach, the part
//! below moved up by its depth is the floor's outline carried on, each wall on its own surface.
//! What the turned section has in common with it is the fill, ended by every wall where that
//! wall stands and nowhere else: a plane of the opening at one end of the arc takes nothing
//! from the blend at the other end, as the plane carried on whole would. It is exact: the
//! blend's face is a cone or a torus, the others are the part's own.
//!
//! A plan is made only where every wall at the arc's ends runs along the axis both below the
//! floor and above it, as the walls of an opening cut through the floor and the post do. A slot
//! in the post alone, or a pocket in the floor alone, gets none.

use crate::blend::chamfer_side::outward;
use crate::blend::fill_past_rim::exact_ruling;
use crate::blend::fillet_executive::session::fit_size::{circle_of, support_of, Support};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::run_out::{
    one, BackingSlab, RevolveAxis, RunOut, RunOutKind, RunOutSection, SectionPiece,
};
use crate::blend::straight_wedge::StraightWedge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The greatest sine between two directions for them to be taken as one.
const SAME_AXIS: f64 = 1e-9;

/// How deep the slabs are, in reaches of the blend: moved by its depth, the lower one still
/// covers the section.
const DEPTH: f64 = 1.1;

/// How far off the floor the slabs start, in reaches of the blend.
const GAP: f64 = 1e-3;

/// A foot's blend turned about its axis.
#[derive(Debug, Clone, PartialEq)]
pub struct FootRunOut {
    /// The section, turned a whole turn ([`RunOut::about`]).
    pub run: RunOut,
    /// Just below the floor: the part within it, moved by its shift, stands behind the fill.
    pub below: BackingSlab,
    /// Just above the floor, round the post: the part within it is to be a uniform prism too.
    pub above: BackingSlab,
    /// A point within the blend beside the middle of each arc asked for.
    pub asked: Vec<Point3>,
    /// The same beside every other concave arc on the same circle: a piece of the fill holding
    /// one would blend an edge nobody asked for.
    pub others: Vec<Point3>,
    /// For a round, the section of the strip its section keeps behind the two faces
    /// ([`RunOutSection::Round`]), closed through the edge: air in it stays air.
    pub strip: Option<Vec<SectionPiece>>,
}

/// An arc of the foot's circle.
struct Arc {
    edge: EdgeId,
    /// Its middle.
    at: Point3,
    /// The unit direction out from the axis there.
    radial: Vec3,
    floor: FaceId,
    /// The outward normals there, the floor's and the post's.
    normals: [Vec3; 2],
    post: FaceId,
    ends: [VertexId; 2],
}

/// The foot's circle.
struct Circle {
    centre: Point3,
    axis: Vec3,
    radius: f64,
}

/// `e` as a concave arc of `c` between a plane square to the axis and a cylinder about it.
fn arc_on(k: &Kernel, b: &mut Brep, e: EdgeId, c: &Circle, zone: f64) -> Result<Option<Arc>> {
    let Some((centre, axis, radius)) = edge::curve(b, e)?.and_then(circle_of) else {
        return Ok(None);
    };
    if axis.cross(c.axis).length() > SAME_AXIS
        || (centre - c.centre).length() > zone
        || (radius - c.radius).abs() > zone
        || !edge::is_manifold(b, e)?
    {
        return Ok(None);
    }
    let (Some(start), Some(end)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(None);
    };
    let mid = b.edge(e)?.interval.evaluate(0.5);
    let (f0, n0) = outward(k, b, u0, mid)?;
    let (f1, n1) = outward(k, b, u1, mid)?;
    let mut floor = None;
    let mut post = None;
    for (f, n) in [(f0, n0), (f1, n1)] {
        match support_of(b, f)? {
            Some(Support::Plane(_, pn)) if pn.cross(c.axis).length() <= SAME_AXIS => {
                floor = Some((f, n));
            }
            Some(Support::Cylinder(o, ax, r))
                if ax.cross(c.axis).length() <= SAME_AXIS
                    && (o - c.centre).cross(c.axis).length() <= zone
                    && (r - c.radius).abs() <= zone =>
            {
                post = Some((f, n));
            }
            _ => return Ok(None),
        }
    }
    let (Some((floor, up)), Some((post, out))) = (floor, post) else {
        return Ok(None);
    };
    if !is_concave_edge(k, b, e)? {
        return Ok(None);
    }
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let at = curve.evaluate_point(k, mid)?;
    let Some((_, radial)) = (at - c.centre).length_and_unit() else {
        return Ok(None);
    };
    Ok(Some(Arc {
        edge: e,
        at,
        radial,
        floor,
        normals: [up, out],
        post,
        ends: [start, end],
    }))
}

/// Whether the walls at vertex `v` of the foot, its faces but `floor` and `post`, all run along
/// the axis and reach from `depth` below the floor's level to `depth` above it (`up` the floor's
/// outward normal), and there is one: the opening goes through the floor and the post.
fn opening_through(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    [floor, post]: [&[FaceId]; 2],
    up: Vec3,
    depth: f64,
) -> Result<bool> {
    let at = vertex::point(b, v)?;
    let mut any = false;
    for f in vertex::faces(b, v)? {
        if floor.contains(&f) || post.contains(&f) {
            continue;
        }
        if !exact_ruling(k, b, f)?.is_some_and(|r| r.holds(up)) {
            return Ok(false);
        }
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        for e in face_edges(b, f)? {
            for w in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
                .into_iter()
                .flatten()
            {
                let level = (vertex::point(b, w)? - at).dot(up);
                low = low.min(level);
                high = high.max(level);
            }
        }
        if !(low <= -depth && high >= depth) {
            return Ok(false);
        }
        any = true;
    }
    Ok(any)
}

/// The run-out of the blend `kind` of size `size` of the round foot's arcs `edges` ([`self`]).
/// `None` where they are not all concave arcs of one circle between a plane square to its axis and
/// a cylinder about it, where the arcs close into the whole circle (the executives' own), where
/// a wall at an end does not run through ([`opening_through`]), or where the section reaches the
/// axis.
///
/// # Errors
/// The kernel's errors from the topology walks, the faces' normals and the bounding box.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    size: f64,
) -> Result<Option<FootRunOut>> {
    let Some(&first) = edges.first() else {
        return Ok(None);
    };
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let Some((centre, axis, radius)) = edge::curve(b, first)?.and_then(circle_of) else {
        return Ok(None);
    };
    let circle = Circle {
        centre,
        axis,
        radius,
    };
    let part = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(part > 0.0 && part.is_finite()) {
        return Ok(None);
    }
    let tolerance = (part * 1e-9).max(1e-9);
    // the foot's own size, not the part's: a longer plate makes no two circles one
    let zone = (radius * 1e-7).max(1e-7);
    let mut asked = Vec::new();
    let mut others = Vec::new();
    for e in b.edge_list().to_vec() {
        let picked = edges.contains(&e);
        match arc_on(k, b, e, &circle, zone)? {
            Some(arc) if picked => asked.push(arc),
            Some(arc) => others.push(arc),
            None if picked => return Ok(None),
            None => {}
        }
    }
    let Some(arc) = asked.first() else {
        return Ok(None);
    };
    let [up, out] = arc.normals;
    // every arc on one side of one floor
    if asked.iter().chain(&others).any(|a| {
        a.normals[0].dot(up) <= 0.0 || a.normals[1].dot(a.radial) * out.dot(arc.radial) <= 0.0
    }) {
        return Ok(None);
    }
    let into_floor = if out.dot(arc.radial) > 0.0 {
        arc.radial
    } else {
        arc.radial * -1.0
    };
    let wedge = StraightWedge {
        edge: arc.edge,
        start: arc.at,
        end: arc.at,
        along: circle.axis.cross(arc.radial),
        into: [into_floor, up],
        normals: [up, out],
        faces: [arc.floor, arc.post],
        vertices: arc.ends,
        concave: true,
    };
    let Some(mut run) = one(&wedge, kind, size, part, tolerance) else {
        return Ok(None);
    };
    run.about = Some(RevolveAxis {
        origin: circle.centre,
        direction: circle.axis,
    });
    // a socket's section runs in towards the axis: clear of it
    if into_floor.dot(arc.radial) < 0.0 && run.reach >= circle.radius - zone {
        return Ok(None);
    }
    // the ends: the vertices one arc alone meets
    let depth = DEPTH * run.reach;
    let mut floors = Vec::new();
    let mut posts = Vec::new();
    for a in asked.iter().chain(&others) {
        floors.push(a.floor);
        posts.push(a.post);
    }
    let mut met: Vec<(VertexId, usize)> = Vec::new();
    for v in asked.iter().flat_map(|a| a.ends) {
        match met.iter_mut().find(|(w, _)| *w == v) {
            Some((_, n)) => *n += 1,
            None => met.push((v, 1)),
        }
    }
    let ends: Vec<VertexId> = met.iter().filter(|(_, n)| *n == 1).map(|m| m.0).collect();
    if ends.is_empty() {
        return Ok(None);
    }
    for v in ends {
        if !opening_through(k, b, v, [&floors, &posts], up, depth)? {
            return Ok(None);
        }
    }
    // a point of the section beside another arc's middle
    let beside = |a: &Arc| {
        let off = run.inside - arc.at;
        a.at + a.radial * off.dot(arc.radial) + up * off.dot(up)
    };
    let x = arc.radial;
    let slab = |origin: Point3, half: f64, levels: [f64; 2]| BackingSlab {
        origin,
        x,
        y: up.cross(x),
        rect: [[-half, -half], [half, -half], [half, half], [-half, half]],
        levels,
        shift: up * depth,
    };
    let gap = GAP * run.reach;
    // both slabs hold the whole turned section, and no more of the part than round it
    let half = circle.radius + 2.0 * run.reach;
    let strip = match run.section {
        RunOutSection::Round { t0, t1, behind, .. } => {
            let [b0, b1, b2] = behind;
            let ring =
                [t0, [0.0, 0.0], t1, b0, b1, b2].map(|p| run.origin + run.x * p[0] + run.y * p[1]);
            Some(
                ring.iter()
                    .zip(ring.iter().cycle().skip(1))
                    .map(|(&start, &end)| SectionPiece::Line { start, end })
                    .collect(),
            )
        }
        _ => None,
    };
    Ok(Some(FootRunOut {
        run,
        below: slab(circle.centre - up * gap, half, [-depth, 0.0]),
        above: slab(circle.centre + up * gap, half, [0.0, depth]),
        asked: asked.iter().map(beside).collect(),
        others: others.iter().map(beside).collect(),
        strip,
    }))
}
