//! (not upstream) The plan of a convex round whose edge ends on a wall made of two faces that
//! run into one another smoothly, where the face the round rolls on is a hollow cylinder: an
//! inside corner of a part cut by a rail that has a round of its own along its top edge.
//!
//! The round's end lies partly on the rail's round G and partly on the rail's flat face H
//! below it. The executive's End holds one end face, so it refuses the round ("an end across
//! both faces is not built yet"). With the rail out of the way the round needs no such End:
//! [`plan`] measures the solids with which an application moves it back and returns it.
//!
//! 1. The wall is moved back: its material inside the hollow cylinder F, from H to a plane
//!    parallel to H behind it, is cut ([`EndAcrossWall::pocket`]), and so is what stands over
//!    the blended edge's other face T behind its vertex ([`EndAcrossWall::over`]). F and T now run on
//!    under the wall, past the picked edge's vertex.
//! 2. The edges are blended up to that vertex, where the edge now runs on smoothly. The balls
//!    that touch F and T further on lie behind the wall: from F, a hollow, and from T, level
//!    or rising behind H, their insides are further back than the edge.
//!    Where the changed part has no vertex there (the wall's round within a hair of T), a
//!    block higher than T behind that plane ([`EndAcrossWall::block`]) ends the round
//!    instead, and is cut off again.
//! 3. The part's own material behind G and H ([`EndAcrossWall::behind`]) is given back. It
//!    holds all that the first step took.
//!
//! In front of G and H the result is the round run on until it meets them; behind them it is
//! the part as it was.
//!
//! | Rust              | What                                                      |
//! |-------------------|-----------------------------------------------------------|
//! | [`plan`]          | each end of the picked edges on such a wall, measured     |
//! | [`EndAcrossWall`] | the outlines of the solids of one end and how far they go |

use crate::blend::fill_past_rim::{exact_ruling, Ruling, SQUARE};
use crate::blend::fillet_overflow::outward_plane;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::round_into_wall::{WallPiece, ABOVE, REACH};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::query::api_queries::{brep_bounding_box, face_normal_at_point};
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId, VertexId};

/// How near the hollow cylinder's lowest ruling behind H the wall's own round may reach, as a
/// part of that depth: past it no room is left between the two for the edge to run on.
const DEEPEST: f64 = 0.95;

/// How many points along the picked edge are given ([`EndAcrossWall::run`]).
const RUN: u32 = 16;

/// The solids that build a round ending on a wall of two smoothly joined faces (the module
/// docs), each an outline of pieces end to end and the vector it is swept along.
#[derive(Debug, Clone, PartialEq)]
pub struct EndAcrossWall {
    /// The hollow cylinder's inside between H and the plane behind it, swept along its axis.
    pub pocket: Vec<WallPiece>,
    /// [`Self::pocket`]'s sweep.
    pub pocket_sweep: Vec3,
    /// What lies over T from the vertex back, swept by [`Self::sweep`]: a wall a hair higher
    /// than T leaves no step beside the edge.
    pub over: Vec<WallPiece>,
    /// A block behind that plane, higher than T, swept by [`Self::sweep`].
    pub block: Vec<WallPiece>,
    /// All that lies behind H and G, swept by [`Self::sweep`].
    pub behind: Vec<WallPiece>,
    /// The sweep of the outlines square to it, along G's axis.
    pub sweep: Vec3,
    /// Points along the picked edge from in front of H to its vertex, where F and T meet: the
    /// steps can part the edge between them.
    pub run: Vec<Point3>,
    /// The picked edge's vertex. The round must run on at least to here: the balls that touch
    /// F and T further on lie behind H and G.
    pub vertex: Point3,
    /// Where F, T and the plane behind H meet.
    pub runs_to: Point3,
    /// How near an edge of the changed part is to a point to be the edge through it.
    pub tolerance: f64,
}

/// The faces at one end of a picked edge, as [`plan`] reads them.
struct Faces {
    vertex: VertexId,
    far: VertexId,
    hollow: FaceId,
    top: FaceId,
    round: FaceId,
    flat: FaceId,
}

/// The faces round the end `v` of the picked edge `e`, where `e` is the only picked edge there
/// and one of its faces (`hollow`, a cylinder) meets a third face (`round`) in a concave edge from `v`,
/// past whose far end `round` is followed by `flat`, which bounds `hollow` too.
fn faces_at(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    e: EdgeId,
    v: VertexId,
) -> Result<Option<Faces>> {
    let around = vertex::edges(b, v, None)?;
    if around.iter().filter(|x| picked.contains(x)).count() != 1 {
        return Ok(None);
    }
    let &[f0, f1] = edge::faces(b, e, None)?.as_slice() else {
        return Ok(None);
    };
    for (hollow, top) in [(f0, f1), (f1, f0)] {
        // a level top meets the wall's round smoothly, which can read as a concave edge too
        if !matches!(exact_ruling(k, b, hollow)?, Some(Ruling::Axis { .. })) {
            continue;
        }
        for &side in &around {
            let faces = edge::faces(b, side, None)?;
            let &[s0, s1] = faces.as_slice() else {
                continue;
            };
            if side == e || !faces.contains(&hollow) {
                continue;
            }
            let round = if s0 == hollow { s1 } else { s0 };
            if round == top || round == hollow || !is_concave_edge(k, b, side)? {
                continue;
            }
            let ends = [edge::start_vertex(b, side)?, edge::end_vertex(b, side)?];
            let [Some(p), Some(q)] = ends else {
                continue;
            };
            let far = if p == v { q } else { p };
            let beyond: Vec<FaceId> = vertex::faces(b, far)?
                .into_iter()
                .filter(|x| *x != hollow && *x != round)
                .collect();
            let &[flat] = beyond.as_slice() else {
                continue;
            };
            if far != v && flat != top {
                return Ok(Some(Faces {
                    vertex: v,
                    far,
                    hollow,
                    top,
                    round,
                    flat,
                }));
            }
        }
    }
    Ok(None)
}

/// The solids of a round of `size` on the picked edge `e` ending on `at`'s faces; `None` where
/// they are not the shapes of the module docs, or where another edge of `picked` runs behind the
/// wall so near that the material given back there ([`EndAcrossWall::behind`]) would undo its round.
#[allow(clippy::many_single_char_names)] // the frame's axes and the section's lengths
fn measure(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    e: EdgeId,
    at: &Faces,
    size: f64,
) -> Result<Option<EndAcrossWall>> {
    let (
        Some(Ruling::Axis {
            origin: of,
            axis: af,
            radius: rho,
        }),
        Some(Ruling::Axis {
            origin: og,
            axis: ag,
            radius: g,
        }),
    ) = (
        exact_ruling(k, b, at.hollow)?,
        exact_ruling(k, b, at.round)?,
    )
    else {
        return Ok(None);
    };
    let (Ok((oh, h)), Ok((_, n))) = (outward_plane(k, b, at.flat), outward_plane(k, b, at.top))
    else {
        return Ok(None);
    };
    let tolerance = vertex::corner::xsect_tol_3d_of_brep(k, b).max(1e-6 * size.max(1.0));
    // the frame: `a` up F's axis to T's outside, `h` out of the wall, `d` along the wall
    let a = if n.dot(af) < 0.0 { -af } else { af };
    let d = h.cross(a);
    if a.dot(h).abs() > SQUARE
        || d.cross(ag).length() > SQUARE
        || n.dot(d).abs() > SQUARE
        || n.dot(a) < 0.1
        // T level or rising behind H: under T the balls then reach no further forward
        || n.dot(h) < -SQUARE
    {
        return Ok(None);
    }
    // F hollow: its outward normal looks at its axis
    let mid = {
        let ivl = b.edge(e)?.interval;
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        curve.evaluate_point(k, ivl.evaluate(0.5))?
    };
    let Some(outer) = face::p2::outer_faceuse(b, at.hollow)? else {
        return Ok(None);
    };
    let Some(out) = face_normal_at_point(k, b, at.hollow, mid, tolerance, outer)? else {
        return Ok(None);
    };
    let to_axis = of - mid;
    if out.value.dot(to_axis - a * to_axis.dot(a)) <= 0.0 {
        return Ok(None);
    }
    // coordinates: `u` along `d` from F's axis, `v` along `h` from H, `w` along `a`
    let front = (of - oh).dot(h);
    let base = of - h * front;
    let read = |p: Point3| {
        let q = p - base;
        (q.dot(d), q.dot(h), q.dot(a))
    };
    let point = |u: f64, v: f64, w: f64| base + d * u + h * v + a * w;
    let (end_u, end_v, end_w) = read(vertex::point(b, at.vertex)?);
    let (_, far_v, far_w) = read(vertex::point(b, at.far)?);
    let (_, round_v, round_w) = read(og);
    // G runs into H at the far vertex, its material behind it
    if front <= 0.0
        || (round_v + g).abs() > tolerance
        || far_v.abs() > tolerance
        || (far_w - round_w).abs() > tolerance
    {
        return Ok(None);
    }
    // the vertex lies on G
    if (det::hypot(end_v - round_v, end_w - round_w) - g).abs() > tolerance {
        return Ok(None);
    }
    // where the picked edge's other end lies, in front of H or behind
    let mut start_v = f64::NEG_INFINITY;
    for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
        .into_iter()
        .flatten()
    {
        start_v = start_v.max(read(vertex::point(b, v)?).1);
    }
    let depth = -end_v;
    let deepest = rho - front;
    if depth <= tolerance || depth >= DEEPEST * deepest {
        return Ok(None);
    }
    let turn = det::atan2(end_w - round_w, end_v - round_v);
    if turn <= 0.0 {
        return Ok(None);
    }
    let back = 0.5 * (depth + deepest);
    let thick = back + REACH * size;
    let top_at = |v: f64| end_w - (v - end_v) * n.dot(h) / n.dot(a);
    let floor = top_at(0.0).min(top_at(-back)).min(round_w) - ABOVE * size;
    let ceiling = brep_bounding_box(k, b, false)?
        .corners()
        .iter()
        .map(|&c| read(c).2)
        .fold(end_w.max(top_at(-thick)), f64::max)
        + size;
    let wide = rho + REACH * size;
    // another picked edge behind the wall, its round's reach about it
    let reach = REACH * size;
    for &q in picked.iter().filter(|&&q| q != e) {
        let ivl = b.edge(q)?.interval;
        let Some(curve) = edge::curve(b, q)?.cloned() else {
            return Ok(None);
        };
        for i in 0..=2 * RUN {
            let t = f64::from(i) / f64::from(2 * RUN);
            let (u, v, w) = read(curve.evaluate_point(k, ivl.evaluate(t))?);
            if v < -tolerance
                && v > -thick - reach
                && u.abs() < wide + reach
                && w > floor - reach
                && w < ceiling + reach
            {
                return Ok(None);
            }
        }
    }
    // F's inside from H to the plane behind it: an arc of F either side, a line at each depth
    let half = |v: f64| (rho * rho - (front - v) * (front - v)).sqrt();
    let (near_u, back_u) = (half(0.0), half(-back));
    let sweep = det::atan2(front + back, back_u) - det::atan2(front, near_u);
    let arc = |u: f64, v: f64| WallPiece::Arc {
        center: point(0.0, front, floor),
        axis: a,
        reference: (d * u + h * (v - front)) / rho,
        radius: rho,
        sweep,
    };
    let across = |from: f64, to: f64, v: f64| WallPiece::Line {
        a: point(from, v, floor),
        b: point(to, v, floor),
    };
    let pocket = vec![
        arc(-near_u, 0.0),
        across(-back_u, back_u, -back),
        arc(back_u, -back),
        across(near_u, -near_u, 0.0),
    ];
    let line = |p: (f64, f64), q: (f64, f64)| WallPiece::Line {
        a: point(-wide, p.0, p.1),
        b: point(-wide, q.0, q.1),
    };
    let ring = |points: &[(f64, f64)]| -> Vec<WallPiece> {
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&p, &q)| line(p, q))
            .collect()
    };
    let behind = vec![
        line((-thick, floor), (0.0, floor)),
        line((0.0, floor), (0.0, round_w)),
        WallPiece::Arc {
            center: point(-wide, -g, round_w),
            axis: d,
            reference: h,
            radius: g,
            sweep: turn,
        },
        line((end_v, end_w), (end_v, ceiling)),
        line((end_v, ceiling), (-thick, ceiling)),
        line((-thick, ceiling), (-thick, floor)),
    ];
    Ok(Some(EndAcrossWall {
        pocket,
        pocket_sweep: a * (ceiling - floor),
        over: ring(&[
            (-thick, top_at(-thick)),
            (end_v, end_w),
            (end_v, ceiling),
            (-thick, ceiling),
        ]),
        block: ring(&[
            (-thick, floor),
            (-back, floor),
            (-back, ceiling),
            (-thick, ceiling),
        ]),
        behind,
        sweep: d * (2.0 * wide),
        run: (0..RUN)
            .map(|i| {
                // the middles of equal steps from as far in front of H as the vertex is behind
                let v = depth * (1.0 - 2.0 * (f64::from(i) + 0.5) / f64::from(RUN));
                (v, point(half(v).copysign(end_u), v, top_at(v)))
            })
            .filter(|&(v, _)| v < start_v.min(front))
            .map(|(_, p)| p)
            .collect(),
        vertex: vertex::point(b, at.vertex)?,
        runs_to: point(back_u.copysign(end_u), -back, top_at(-back)),
        tolerance,
    }))
}

/// Each end of the convex edges `picked` where a round of `size` ends on a wall of two
/// smoothly joined faces (the module docs). Empty where there is none.
///
/// # Errors
/// The kernel's errors reading the faces, edges and surfaces.
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId], size: f64) -> Result<Vec<EndAcrossWall>> {
    let mut found = Vec::new();
    if !(size.is_finite() && size > 0.0) {
        return Ok(found);
    }
    for &e in picked {
        let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
        for v in ends.into_iter().flatten() {
            let Some(at) = faces_at(k, b, picked, e, v)? else {
                continue;
            };
            if let Some(end) = measure(k, b, picked, e, &at, size)? {
                found.push(end);
            }
        }
    }
    Ok(found)
}

/// The relative accuracy to which what is taken from the part must be given back ([`loses`]).
pub const LOST: f64 = 1e-6;

/// Whether `lost`, the volume of what [`EndAcrossWall::pocket`] takes that does not lie behind
/// the wall, is more than rounding of `taken`, the volume of all it takes.
#[must_use]
pub fn loses(lost: f64, taken: f64) -> bool {
    lost > LOST * taken
}

/// The unit direction and the length of `sweep`.
#[must_use]
pub fn direction(sweep: Vec3) -> (Vec3, f64) {
    let length = sweep.length();
    (sweep / length, length)
}

/// The vertices at which the edges `picked` leave off: each an end of an odd number of them.
///
/// # Errors
/// The kernel's errors reading the edges.
pub fn open_ends(b: &Brep, picked: &[EdgeId]) -> Result<Vec<VertexId>> {
    let mut open: Vec<VertexId> = Vec::new();
    for &e in picked {
        let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
        for v in ends.into_iter().flatten() {
            if let Some(i) = open.iter().position(|x| *x == v) {
                open.swap_remove(i);
            } else {
                open.push(v);
            }
        }
    }
    Ok(open)
}

/// Whether the edges `picked` of the changed part are the `open`-ended picked edges without a
/// gap, up to the old vertex of each of `ends`, or, with `block`, there or on to its block: they
/// leave off at as many vertices, and those are among them.
///
/// # Errors
/// The kernel's errors reading the edges.
pub fn runs_on(
    b: &Brep,
    picked: &[EdgeId],
    ends: &[EndAcrossWall],
    open: usize,
    block: bool,
) -> Result<bool> {
    let left = open_ends(b, picked)?;
    let mut at = Vec::with_capacity(left.len());
    for &v in &left {
        at.push(vertex::point(b, v)?);
    }
    let ends_at = |q: Point3, tol: f64| at.iter().any(|p| (*p - q).length() <= tol);
    Ok(left.len() == open
        && ends.iter().all(|end| {
            ends_at(end.vertex, end.tolerance) || (block && ends_at(end.runs_to, end.tolerance))
        }))
}
