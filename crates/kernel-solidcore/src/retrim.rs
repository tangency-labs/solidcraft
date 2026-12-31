//! A record's face given other edges: the trims (pcurves) its uses have none of yet, on the face's
//! own surface. Shared by the repairs that change edges and leave every surface as it is
//! ([`crate::closed_slits`], [`crate::meeting_edges`]).
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::pcurve::{TrimEdge, TrimFace, TrimUse, Trims};
use solidcore_record::brep::{self as b, Brep, Curve2};

use crate::Result as KernelResult;

/// The most times a repair of several faults checks a body again to find the faults that spoil it.
const MOST_CHECKS: usize = 40;

/// Why a fault is left when the checks ran out before it was tried without the others.
const NOT_TRIED: &str = "the part has too many of them to try each on its own";

/// A repair of several faults: the best it came to, and each fault left, with why.
pub(crate) struct Repaired<T> {
    pub(crate) best: Option<T>,
    pub(crate) left: Vec<(usize, String)>,
}

/// The faults `0..count` repaired together, and where that is not better, without those that spoil
/// it: a group that fails is tried again in halves on top of what is kept, so few bad ones among
/// many good ones take few checks. `attempt` repairs the faults given and says how many tests of
/// the check then fail, or why it cannot; a group is kept when fewer fail than before it.
///
/// # Errors
/// What `attempt` could not run for.
pub(crate) fn most_repaired<T>(
    count: usize,
    mut attempt: impl FnMut(&[usize]) -> KernelResult<Result<(T, usize), String>>,
) -> KernelResult<Repaired<T>> {
    let mut stack = if count > 0 { vec![(0..count).collect::<Vec<_>>()] } else { Vec::new() };
    let mut kept: Vec<usize> = Vec::new();
    let mut best: Option<(T, usize)> = None;
    let mut left = Vec::new();
    let mut checks = MOST_CHECKS;
    while let Some(mut group) = stack.pop() {
        if checks == 0 {
            left.extend(group.into_iter().map(|k| (k, NOT_TRIED.to_owned())));
            continue;
        }
        checks -= 1;
        let mut with = kept.clone();
        with.extend(&group);
        with.sort_unstable();
        let why = match attempt(&with)? {
            Ok(tried) if best.as_ref().is_none_or(|b| tried.1 < b.1) => {
                best = Some(tried);
                kept = with;
                continue;
            }
            Ok(_) => "the part is no better with it repaired".to_owned(),
            Err(why) => why,
        };
        if let [one] = *group {
            left.push((one, why));
        } else {
            let back = group.split_off(group.len() / 2);
            stack.push(back);
            stack.push(group);
        }
    }
    left.sort_unstable();
    Ok(Repaired { best: best.map(|(t, _)| t), left })
}

/// The point halfway along `edge` in its parameter.
pub(crate) fn middle(edge: &b::Edge) -> Option<[f64; 3]> {
    let [t0, t1] = edge.interval;
    Some(ExactCurve::read(edge.parameters()).ok()?.point(0.5 * (t0 + t1))?.into())
}

/// Where a fault is, for a message: a user finds a place on the part, not an edge's number.
pub(crate) fn place(p: [f64; 3]) -> String {
    let [x, y, z] = p.map(|c| if c.abs() < 5e-4 { 0.0 } else { c });
    format!("({x:.3}, {y:.3}, {z:.3}) mm")
}

/// One use of an edge of a record by a face's loop, with its trim where it is known.
pub(crate) struct NewUse {
    pub(crate) edge: u32,
    pub(crate) forward: bool,
    pub(crate) pcurve: Option<Curve2>,
}

impl NewUse {
    /// The use as the record has it, trim and all.
    pub(crate) fn kept(u: &b::OrientedEdge) -> NewUse {
        NewUse { edge: u.edge, forward: u.forward, pcurve: Some((*u.pcurve).clone()) }
    }
}

pub(crate) fn sub(p: [f64; 3], q: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| p[k] - q[k])
}

pub(crate) fn dot(p: [f64; 3], q: [f64; 3]) -> f64 {
    p[0] * q[0] + p[1] * q[1] + p[2] * q[2]
}

pub(crate) fn cross(p: [f64; 3], q: [f64; 3]) -> [f64; 3] {
    [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]]
}

pub(crate) fn distance(p: [f64; 3], q: [f64; 3]) -> f64 {
    let d = sub(p, q);
    dot(d, d).sqrt()
}

/// The trim of `edge` on the plane through `origin` along `axes`, dropped onto it: exact, as a
/// projection onto a plane keeps a spline's knots and weights. `None` for a curve that is no
/// line or spline.
fn on_plane(edge: &b::Edge, origin: [f64; 3], axes: [[f64; 3]; 2]) -> Option<Curve2> {
    let [xx, yy, xy] = [dot(axes[0], axes[0]), dot(axes[1], axes[1]), dot(axes[0], axes[1])];
    let det = xx * yy - xy * xy;
    if !(det > 0.0) {
        return None;
    }
    let drop = |p: [f64; 3]| {
        let d = sub(p, origin);
        let [x, y] = [dot(d, axes[0]), dot(d, axes[1])];
        [(x * yy - y * xy) / det, (y * xx - x * xy) / det]
    };
    match edge.parameters() {
        b::Curve::Line { start, end } => {
            let at = |t: f64| std::array::from_fn(|k| start[k] + t * (end[k] - start[k]));
            let [t0, t1] = edge.interval;
            Some(crate::surfaces::uv_line(drop(at(t0)), drop(at(t1)), [t0, t1]))
        }
        b::Curve::Spline { knots, points } => Some(Curve2::Spline { knots: knots.clone(), points: points.iter().map(|&p| drop(p)).collect() }),
        b::Curve::RationalSpline { knots, homogeneous } => {
            let mut out = Vec::with_capacity(homogeneous.len());
            for h in homogeneous {
                let w = h[3];
                if !(w > 0.0) {
                    return None;
                }
                let [u, v] = drop([h[0] / w, h[1] / w, h[2] / w]);
                out.push([u * w, v * w, w]);
            }
            Some(Curve2::RationalSpline { knots: knots.clone(), homogeneous: out })
        }
        _ => None,
    }
}

/// Face `f` of `r` with `loops` for its own, each trim they lack made on the face's surface: a
/// line or a spline on a plane exactly, any other by SMLib's trims. The surface stays as it is.
///
/// # Errors
/// Why a trim could not be made, which includes an edge off the surface by more than its
/// tolerance.
pub(crate) fn with_loops(r: &Brep, f: usize, loops: Vec<Vec<NewUse>>) -> Result<b::Face, String> {
    let face = r.faces.get(f).ok_or("no such face")?;
    let edge_of = |e: u32| r.edges.get(e as usize).ok_or_else(|| format!("no edge {e}"));
    let plane = match (face.parameters(), &face.surface) {
        (b::Surface::Plane { origin, u_axis, v_axis }, _) => Some((*origin, [*u_axis, *v_axis])),
        _ => None,
    };
    let mut loops = loops;
    if let Some((origin, axes)) = plane {
        for u in loops.iter_mut().flatten().filter(|u| u.pcurve.is_none()) {
            u.pcurve = on_plane(edge_of(u.edge)?, origin, axes);
        }
    }
    if loops.iter().flatten().any(|u| u.pcurve.is_none()) {
        smlib_trims(r, face, &mut loops)?;
    }
    let mut out = face.clone();
    let mut vertex_loops: Vec<b::Loop> = face.loops.iter().filter(|l| matches!(l, b::Loop::Vertex { .. })).cloned().collect();
    out.loops = Vec::with_capacity(loops.len());
    for l in loops {
        let mut edges = Vec::with_capacity(l.len());
        for u in l {
            edges.push(b::OrientedEdge { edge: u.edge, forward: u.forward, pcurve: u.pcurve.ok_or("a use without a trim")?.into() });
        }
        out.loops.push(b::Loop::Edges { edges });
    }
    out.loops.append(&mut vertex_loops);
    if plane.is_some() {
        widen(&mut out);
    }
    Ok(out)
}

/// A plane's box made to hold every trim on it.
fn widen(face: &mut b::Face) {
    let mut domain = face.domain;
    for l in &face.loops {
        let b::Loop::Edges { edges } = l else { continue };
        for u in edges {
            let mut take = |p: [f64; 2]| {
                for (d, x) in domain.iter_mut().zip(p) {
                    *d = [d[0].min(x), d[1].max(x)];
                }
            };
            match &*u.pcurve {
                Curve2::Spline { points, .. } => points.iter().for_each(|&p| take(p)),
                Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().for_each(|h| take([h[0] / h[2], h[1] / h[2]])),
            }
        }
    }
    face.domain = domain;
}

/// The trims missing in `loops` of `face`, made by SMLib with the known ones kept.
fn smlib_trims(r: &Brep, face: &b::Face, loops: &mut [Vec<NewUse>]) -> Result<(), String> {
    let mut edges: Vec<u32> = loops.iter().flatten().map(|u| u.edge).collect();
    edges.sort_unstable();
    edges.dedup();
    let mut vertices: Vec<u32> = Vec::new();
    for &e in &edges {
        vertices.extend(r.edges.get(e as usize).ok_or("no such edge")?.vertices);
    }
    vertices.sort_unstable();
    vertices.dedup();
    let place = |list: &[u32], x: u32| list.binary_search(&x).ok().and_then(|k| u32::try_from(k).ok()).ok_or("an item of the face lost");
    let mut trim_edges = Vec::with_capacity(edges.len());
    for &e in &edges {
        let edge = r.edges.get(e as usize).ok_or("no such edge")?;
        trim_edges.push(TrimEdge {
            curve: &edge.curve,
            nurbs: edge.nurbs.as_deref(),
            interval: edge.interval,
            vertices: [place(&vertices, edge.vertices[0])?, place(&vertices, edge.vertices[1])?],
            tolerance: edge.tolerance,
        });
    }
    let mut points = Vec::with_capacity(vertices.len());
    for &v in &vertices {
        points.push(r.vertices.get(v as usize).ok_or("no such vertex")?.point);
    }
    let mut trim_loops = Vec::with_capacity(loops.len());
    for l in loops.iter() {
        let mut uses = Vec::with_capacity(l.len());
        for u in l {
            uses.push(TrimUse { edge: place(&edges, u.edge)?, forward: u.forward, pcurve: u.pcurve.clone() });
        }
        trim_loops.push(uses);
    }
    let made = solidcraft_smlib::pcurves::SmlibTrims.trims(&TrimFace {
        surface: &face.surface,
        nurbs: face.nurbs.as_deref(),
        domain: face.domain,
        edges: trim_edges,
        vertices: points,
        vertex_tolerances: Vec::new(),
        loops: trim_loops,
        tolerance: r.tolerance,
    })?;
    for (u, pc) in loops.iter_mut().flatten().zip(made.into_iter().flatten()) {
        u.pcurve.get_or_insert(pc);
    }
    Ok(())
}
