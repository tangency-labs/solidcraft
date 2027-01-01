//! Three beads of one fillet round the outside of a box's vertex, where three plates stand edge to edge
//! (B42-3): their straight prisms end there with a hole between them. They run on until they meet, each cut
//! in the planes it meets the others in, at full throat; with the finish Flat one flat facet closes the hole
//! instead, thinner in its middle and told; raised faces end in one dome and hollow ones in one dish, part of a
//! ball through the beads' end arcs; with blended toes the beads run on, their ridges and tip rounded (AlexanderMech,
//! 24 Dec 2026). Beads that are not alike run on as they are, told. The geometry is [`cad_geom::box_vertex`]'s.

use cad_geom::box_vertex::cap::{Cap, CapCurve, CapSurface, Seat};
use cad_geom::box_vertex::{BoxVertex, CornerJoint, RunOn, VertexFill};
use cad_geom::vec_geom::Vec3Geom as _;
use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::{Loop2, Plane, Vec3, faces};
use solidcraft_kernel::{Body, BoolOp};

use super::{
    CORNER_OPEN, END_FIT, StraightCorner, TOUCH, WeldNotice, arr, box_beyond, corner_with_openings, corners, direct, extrude_planar_regions, foot,
    joint_faces, toe_runs,
};
use crate::weld_fillet::{FilletFace, FilletPick, FilletSize};

/// Told where a finish that shapes the bead's face ends at the vertex.
const NOT_SHAPED: &str =
    "Three beads meet at an outside corner here and run on until they meet: the finish is not shaped over that corner, they meet in sharp lines.";
/// Told where Flat was asked and the beads' toes end at no three points.
const NO_FACET: &str = "Three beads of different sizes meet at an outside corner here: no one flat face closes it, so they run on until they meet.";

/// A vertex three of a fillet's joints meet at round the outside, and which of its picks they are.
pub(super) struct Vertex {
    joints: [usize; 3],
    at: BoxVertex,
}

/// The vertices the joints of `picks` meet at in threes.
pub(super) fn vertices(picks: &[FilletPick], parts: &[(&str, &Body)]) -> Vec<Vertex> {
    if picks.len() < 3 {
        return Vec::new();
    }
    let joint = |pick: &FilletPick| {
        let (pair, on) = joint_faces(pick, parts)?;
        let flat = on.iter().all(|&(part, face, _)| parts[part].1.planar_face(face).is_some());
        flat.then(|| CornerJoint { on: pair.map(Vec3::from), faces: on.map(|(part, _, n)| (part, Vec3::from(n))) })
    };
    let joints: Vec<(usize, CornerJoint)> = picks.iter().enumerate().filter_map(|(i, pick)| Some((i, joint(pick)?))).collect();
    let mut found: Vec<Vertex> = Vec::new();
    for (x, (i, a)) in joints.iter().enumerate() {
        for (y, (j, b)) in joints.iter().enumerate().skip(x + 1) {
            if a.crossing(b).is_none() {
                continue;
            }
            let more = joints.iter().skip(y + 1);
            found.extend(more.filter_map(|(k, c)| Some(Vertex { joints: [*i, *j, *k], at: BoxVertex::of([*a, *b, *c])? })));
        }
    }
    // (more than three beads at one place is no vertex of a box)
    let alone: Vec<bool> = found.iter().map(|v| found.iter().filter(|w| v.at.same_place(&w.at)).count() == 1).collect();
    found.into_iter().zip(alone).filter_map(|(vertex, alone)| alone.then_some(vertex)).collect()
}

/// The beads of a fillet with its vertices filled.
pub(super) struct Boxed {
    /// Those that meet at a vertex in one body each group, the others as they were.
    pub bodies: Vec<Body>,
    /// Each joint's bead alone, square-ended, and the share of the size it has: `made`, with the ones no
    /// prism was made of because a leg comes onto its face only past a slanting edge at the vertex.
    pub beads: Vec<Option<(Body, f64)>>,
    pub notices: Vec<WeldNotice>,
}

/// A filled vertex: its joints, and the pieces over it where the beads end there, each touching one before it.
struct Filled {
    joints: [usize; 3],
    pieces: Vec<Body>,
}

/// What closes a vertex its beads end at, and what is told of it.
struct Over {
    pieces: Vec<Body>,
    told: Option<String>,
}

/// The beads `made` along `picks` (each with the share of the size it has) with the `vertices` filled that take
/// it. `sized`: a joint's size and face at a share of the size. `flat`: the finish Flat asked. `None` where no
/// vertex is filled, or the kernel joins no one body there.
pub(super) fn filled(
    vertices: &[Vertex],
    picks: &[FilletPick],
    parts: &[(&str, &Body)],
    made: &[Option<(Body, f64)>],
    sized: impl Fn(&FilletPick, f64) -> (FilletSize, FilletFace),
    run_out: Option<f64>,
    flat: bool,
) -> Option<Boxed> {
    if vertices.is_empty() {
        return None;
    }
    let _span = solidcraft_profile::span("weld", "fillet_box_corner");
    let finish = run_out.is_some() || picks.iter().any(|pick| sized(pick, 1.0).1 != FilletFace::Flat);
    // (where the kernel does not take the finish's own shape there, the beads run on)
    let with = |shape: bool| filled_with(vertices, picks, parts, made, &sized, run_out, flat, shape);
    with(finish).or_else(|| if finish { with(false) } else { None })
}

/// [`filled`]; `shape`: with the shape of its own that a raised, hollow or blended face has over a vertex.
#[allow(clippy::too_many_arguments)]
fn filled_with(
    vertices: &[Vertex],
    picks: &[FilletPick],
    parts: &[(&str, &Body)],
    made: &[Option<(Body, f64)>],
    sized: &impl Fn(&FilletPick, f64) -> (FilletSize, FilletFace),
    run_out: Option<f64>,
    flat: bool,
    shape: bool,
) -> Option<Boxed> {
    let mut beads = made.to_vec();
    let mut runs: Vec<Option<StraightCorner>> = picks.iter().map(|_| None).collect();
    let mut faces = vec![FilletFace::Flat; picks.len()];
    let (mut shaped, mut short) = (run_out.is_some(), Vec::new());
    for i in vertices.iter().flat_map(|vertex| vertex.joints) {
        if runs[i].is_some() {
            continue;
        }
        let (pair, on) = joint_faces(&picks[i], parts)?;
        let (size, face) = sized(&picks[i], made[i].as_ref().map_or(1.0, |(_, share)| *share));
        faces[i] = face;
        shaped |= face != FilletFace::Flat;
        let late = made[i].is_none();
        let Some(run) = corner_with_openings(pair, on, parts, size, face, run_out, late) else { continue };
        if late {
            let bodies = [parts[on[0].0].1, parts[on[1].0].1];
            if !direct::held_along(bodies, &run, [direct::BESIDE; 2], [run.from, run.to]) {
                continue;
            }
            beads[i] = run.prisms(&run.region).map(|bead| (bead, 1.0));
            short.push(i);
        }
        runs[i] = Some(run);
    }
    // each vertex's fill, and how each of its beads ends there: how far before it, in which planes
    let (mut fills, mut notices): (Vec<Filled>, Vec<WeldNotice>) = (Vec::new(), Vec::new());
    let mut ends: Vec<(usize, bool, f64, Vec<Plane>)> = Vec::new();
    for vertex in vertices {
        let [Some(a), Some(b), Some(c)] = vertex.joints.map(|i| runs[i].as_ref()) else { continue };
        let Some(fill) = vertex.at.fill([a, b, c].map(|run| run.toes.map(|toe| Vec3::from(toe).len()))) else { continue };
        // (faces that are not flat meet in one line only where the beads are alike)
        let one_face = vertex.joints.iter().all(|&i| faces[i] == faces[vertex.joints[0]]);
        let alike = fill.even && one_face && [a, b, c].iter().all(|run| run.run_outs.iter().all(|out| *out == a.run_outs[0]));
        if in_a_part(&fill, parts) {
            continue;
        }
        let rows = [a, b, c];
        // (how each bead ends there: `square` in the plane between the parts' edges, else where it meets the others)
        let ends_there = |square: bool| {
            let mut own = Vec::new();
            for (k, (run, on)) in rows.into_iter().zip(&fill.runs).enumerate() {
                own.extend(end_at(&vertex.at, k, run, on, square).map(|(starts, from, planes)| (vertex.joints[k], starts, from, planes)));
            }
            (own.len() == 3).then_some(own)
        };
        if ends_there(true).is_none() {
            continue;
        }
        let over = if let Some(facet) = fill.facet.filter(|_| flat && !shaped) {
            let piece = solidcraft_kernel::loft_to_point(&facet.plane, &Loop2::polygon(&facet.outline), vertex.at.at).ok()?;
            Some(Over { pieces: vec![piece], told: Some(thinner("flat face", facet.throat, fill.throat)) })
        } else if shaped {
            let own_shape = if shape {
                let own_faces = vertex.joints.map(|i| faces[i]);
                ball_over(&vertex.at, &fill, rows, own_faces).or_else(|| ridges_over(&vertex.at, &fill, rows, own_faces))
            } else {
                None
            };
            let over = own_shape.or_else(|| if alike { None } else { shared_over(&vertex.at, &fill, rows) });
            if over.is_none() && !alike {
                continue;
            }
            over
        } else {
            None
        };
        let Some(own) = ends_there(over.is_some()) else { continue };
        let (pieces, told) = match over {
            Some(Over { pieces, told }) => (pieces, told),
            None if shaped => (Vec::new(), Some(NOT_SHAPED.to_owned())),
            None => (Vec::new(), flat.then(|| NO_FACET.to_owned())),
        };
        notices.extend(told.map(WeldNotice::Curved));
        ends.extend(own);
        fills.push(Filled { joints: vertex.joints, pieces });
    }
    if fills.is_empty() {
        return None;
    }
    notices.dedup();
    // a bead stopped short at its other end, where that is no vertex
    let stopped = |i: usize| ends.iter().filter(|end| end.0 == i).count() < 2 && runs[i].as_ref().is_some_and(|run| short_of_its_end(run, &ends, i));
    if short.iter().any(|&i| stopped(i)) {
        notices.push(WeldNotice::Curved(foot::STOPS_SHORT.to_owned()));
    }
    // the beads on past their vertices, cut there
    let mut cut: Vec<Option<Body>> = beads.iter().map(|bead| bead.as_ref().map(|(bead, _)| bead.clone())).collect();
    for (i, run) in runs.iter_mut().enumerate() {
        let Some(run) = run else { continue };
        let mut planes: Vec<Plane> = Vec::new();
        for (_, starts, from, own) in ends.iter().filter(|end| end.0 == i) {
            let at = if *starts { run.runs.first_mut().map(|run| &mut run[0]) } else { run.runs.last_mut().map(|run| &mut run[1]) };
            *at? = *from;
            planes.extend(own);
        }
        if !planes.is_empty() {
            cut[i] = Some(solidcraft_kernel::behind_planes(&run.prisms(&run.region)?, &planes).ok()?.0?);
        }
    }
    // (runs that meet at another corner, which stays open)
    let laid: Vec<(usize, &Body)> = beads.iter().enumerate().filter_map(|(i, bead)| Some((i, &bead.as_ref()?.0))).collect();
    let meeting = corners::meeting(&laid.iter().map(|(_, bead)| *bead).collect::<Vec<_>>()).corners;
    let closed = |[a, b]: [usize; 2]| fills.iter().any(|fill| fill.joints.contains(&a) && fill.joints.contains(&b));
    // (a vertex that not all three joints go up to, a hole there, is no corner of theirs)
    let met = vertices.iter().filter(|vertex| vertex.joints.iter().enumerate().all(|(k, &i)| goes_up_to(&vertex.at, k, runs[i].as_ref()))).count();
    if fills.len() < met || meeting.into_iter().any(|pair| !closed(pair.map(|k| laid[k].0))) {
        notices.push(WeldNotice::Curved(CORNER_OPEN.to_owned()));
    }
    Some(Boxed { bodies: joined(cut, &fills)?, beads, notices })
}

/// What is told where the `what` over a vertex is thinner there than the beads beside it.
fn thinner(what: &str, there: f64, beads: f64) -> String {
    format!("The {what} over the outside corner where three beads meet is {there:.2} mm thick at the corner, not {beads:.2} mm as the beads are.")
}

/// The dome or the dish over a vertex between the beads `rows` with the raised or hollow `faces`: part of the ball
/// their end arcs lie on. `None` where they lie on no one ball.
fn ball_over(vertex: &BoxVertex, fill: &VertexFill, rows: [&StraightCorner; 3], faces: [FilletFace; 3]) -> Option<Over> {
    if rows.iter().any(|run| run.run_outs != [None; 2]) {
        return None;
    }
    let cap = vertex.ball(
        fill,
        faces.map(|face| match face {
            FilletFace::Flat => 0.0,
            FilletFace::Convex { height } => height,
            FilletFace::Concave { depth } => -depth,
        }),
    )?;
    // (a hollow face's throat is asked under its deepest point)
    let (what, beads) = if let FilletFace::Concave { depth } = faces[0] { ("dish", fill.throat - depth) } else { ("dome", fill.throat) };
    let told = (cap.throat < beads - END_FIT).then(|| thinner(what, cap.throat, beads));
    Some(Over { pieces: vec![solid(&cap)?], told })
}

/// The flat beads `rows` with blended toes run on over a vertex, their ridges and tip rounded with the toes' run-out,
/// or with the most that fits between them, told.
fn ridges_over(vertex: &BoxVertex, fill: &VertexFill, rows: [&StraightCorner; 3], faces: [FilletFace; 3]) -> Option<Over> {
    let run_out = rows[0].run_outs[0]?;
    if faces != [FilletFace::Flat; 3] || rows.iter().any(|run| run.run_outs != [Some(run_out); 2]) {
        return None;
    }
    let radius = toe_runs::longest(run_out, |radius| vertex.rounded(fill, run_out, radius).is_some())?;
    let rounded = vertex.rounded(fill, run_out, radius)?;
    let mut pieces = vec![solid(&rounded.cap)?];
    // over the run-outs the beads go on as they are: past each floor the two that meet there
    let beads = [
        past_vertex(vertex, 0, rows[0], &fill.runs[0])?,
        past_vertex(vertex, 1, rows[1], &fill.runs[1])?,
        past_vertex(vertex, 2, rows[2], &fill.runs[2])?,
    ];
    for (k, floor) in rounded.floors.iter().enumerate() {
        for (bead, side) in [(k, 0), ((k + 1) % 3, 1)] {
            let on = &fill.runs[bead];
            let planes = [Plane::from_normal(vertex.at, -on.end)?, Plane::from_normal(vertex.at, on.meets[side])?, *floor];
            pieces.push(solidcraft_kernel::behind_planes(&beads[bead], &planes).ok()?.0?);
        }
    }
    let told = (radius < run_out).then(|| {
        format!("The ridges where three beads meet at an outside corner are rounded {radius:.2} mm there, not {run_out:.2} mm, the most that fits.")
    });
    Some(Over { pieces, told })
}

/// The beads `rows` run on over a vertex where they are not each other's mirror images: what all three have there.
fn shared_over(vertex: &BoxVertex, fill: &VertexFill, rows: [&StraightCorner; 3]) -> Option<Over> {
    let mut all: Option<Body> = None;
    for (k, run) in rows.into_iter().enumerate() {
        let bead = past_vertex(vertex, k, run, &fill.runs[k])?;
        all = Some(match all {
            Some(before) => solidcraft_kernel::boolean(&before, &bead, BoolOp::Intersect).ok()??,
            None => bead,
        });
    }
    let planes = fill.runs.iter().map(|on| Plane::from_normal(vertex.at, -on.end)).collect::<Option<Vec<Plane>>>()?;
    let piece = solidcraft_kernel::behind_planes(&all?, &planes).ok()?.0?;
    Some(Over { pieces: vec![piece], told: Some(NOT_SHAPED.to_owned()) })
}

/// The bead `run`, the `k`th at `vertex`, on both sides of it as far as the fill goes.
fn past_vertex(vertex: &BoxVertex, k: usize, run: &StraightCorner, on: &RunOn) -> Option<Body> {
    let (at, _) = vertex.place(k, run.root.into(), run.along.into())?;
    let reach = on.before + run.run_outs.iter().flatten().fold(0.0, |most: f64, out| most.max(*out));
    extrude_planar_regions(&run.frame, std::slice::from_ref(&run.region), at - reach, at + reach).ok()
}

/// `cap` as a body.
fn solid(cap: &Cap) -> Option<Body> {
    let frame = |seat: &Seat| faces::Frame { origin: arr(seat.at), axis: arr(seat.axis), ref_dir: arr(seat.from) };
    let edge = |&([start, end], curve): &([usize; 2], CapCurve)| {
        let curve = match curve {
            CapCurve::Line { way, long } => faces::Curve::Line { origin: arr(*cap.points.get(start)?), dir: arr(way), length: long },
            CapCurve::Arc { seat, radius } => faces::Curve::Circle { frame: frame(&seat), radius },
        };
        Some(faces::Edge { start, end, curve })
    };
    let surface = |surface: &CapSurface| match surface {
        CapSurface::Flat(seat) => faces::Surface::Plane { frame: frame(seat) },
        CapSurface::Cone { seat, radius, half_angle } => faces::Surface::Cone { frame: frame(seat), radius: *radius, half_angle: *half_angle },
        CapSurface::Ball { seat, radius } => faces::Surface::Sphere { frame: frame(seat), radius: *radius },
    };
    let made = faces::Solid {
        // (its curves and faces are exact)
        tolerance: 1e-6,
        vertices: cap.points.iter().map(|p| arr(*p)).collect(),
        edges: cap.edges.iter().map(edge).collect::<Option<_>>()?,
        faces: cap
            .faces
            .iter()
            .map(|face| faces::Face { surface: surface(&face.surface), same_sense: face.outward, loops: vec![face.edges.clone()] })
            .collect(),
    };
    solidcraft_kernel::solid_from_faces(&made).ok()
}

/// Whether a part stands in the space `fill` takes.
fn in_a_part(fill: &VertexFill, parts: &[(&str, &Body)]) -> bool {
    parts.iter().any(|(_, body)| fill.inside.iter().any(|&p| !box_beyond(body, arr(p), 0.0) && body.contains(p)))
}

/// How the bead `run`, the `k`th at `vertex`, ends there: whether it starts there, where its section then does,
/// and the planes it is cut in (one with a facet, the end its parts' edges make). `None` for a bead that stops
/// before the vertex.
fn end_at(vertex: &BoxVertex, k: usize, run: &StraightCorner, on: &RunOn, facet: bool) -> Option<(bool, f64, Vec<Plane>)> {
    let (at, starts) = vertex.place(k, run.root.into(), run.along.into())?;
    let (bead, joint) = if starts { (run.runs.first()?[0], run.ends[0]) } else { (run.runs.last()?[1], run.ends[1]) };
    if (joint - at).abs() > TOUCH || (bead - at).abs() > on.late + END_FIT {
        return None;
    }
    let planes = if facet { vec![on.end] } else { on.meets.to_vec() };
    let planes = planes.into_iter().map(|out| Plane::from_normal(vertex.at, out)).collect::<Option<Vec<Plane>>>()?;
    Some((starts, if starts { at - on.before } else { at + on.before }, planes))
}

/// Whether the joint of the bead `run`, the `k`th at `vertex`, goes up to it (one not read counts).
fn goes_up_to(vertex: &BoxVertex, k: usize, run: Option<&StraightCorner>) -> bool {
    let gap = run.and_then(|run| {
        let (at, starts) = vertex.place(k, run.root.into(), run.along.into())?;
        let end = if starts { run.ends[0] } else { run.ends[1] };
        Some((end - at).abs())
    });
    gap.is_none_or(|gap| gap <= TOUCH)
}

/// Whether the bead `i` along `run` stops short of the end of its joint that is at no vertex (`ends`).
fn short_of_its_end(run: &StraightCorner, ends: &[(usize, bool, f64, Vec<Plane>)], i: usize) -> bool {
    let filled = |start: bool| ends.iter().any(|end| end.0 == i && end.1 == start);
    (!filled(true) && run.from - run.ends[0] > END_FIT) || (!filled(false) && run.ends[1] - run.to > END_FIT)
}

/// The `beads` that meet at `fills` in one body for each group of them, the others as they are.
fn joined(mut beads: Vec<Option<Body>>, fills: &[Filled]) -> Option<Vec<Body>> {
    let mut out = Vec::new();
    let mut done = vec![false; fills.len()];
    for first in 0..beads.len() {
        let Some(mut body) = beads[first].take() else { continue };
        let mut waiting: Vec<usize> = Vec::new();
        // the pieces over a bead's vertex go on with it: without them the next bead would touch it along an edge only
        let mut ends_of = |bead: usize, body: &mut Body, waiting: &mut Vec<usize>| -> Option<()> {
            for (k, fill) in fills.iter().enumerate() {
                if fill.joints.contains(&bead) && !std::mem::replace(&mut done[k], true) {
                    for piece in &fill.pieces {
                        *body = united(body, piece)?;
                    }
                    waiting.push(k);
                }
            }
            Some(())
        };
        ends_of(first, &mut body, &mut waiting)?;
        while let Some(k) = waiting.pop() {
            for i in fills[k].joints {
                if let Some(bead) = beads[i].take() {
                    body = united(&body, &bead)?;
                    ends_of(i, &mut body, &mut waiting)?;
                }
            }
        }
        out.push(body);
    }
    Some(out)
}

/// `a` and `b`, which touch along a face, as one body. `None` where the kernel does not join them, or loses one
/// (K360).
fn united(a: &Body, b: &Body) -> Option<Body> {
    let one = solidcraft_kernel::boolean(a, b, BoolOp::Union).ok()??;
    let (x, y, all) = (a.volume_at(1e-9)?, b.volume_at(1e-9)?, one.volume_at(1e-9)?);
    (all > x.max(y) + 0.5 * x.min(y)).then_some(one)
}
