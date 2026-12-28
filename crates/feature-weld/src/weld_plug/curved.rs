//! Plug welds in a curved plate (B24-9): a hole through a tube's wall, a sleeve or a rolled plate, one
//! of whose two ends at least is no flat face, over the part it lies on. The fill is the plate healed
//! over the hole ([`solidcraft_kernel::delete_faces`]) less the plate itself, so its two ends run on in
//! the plate's own faces, whatever their shape and the hole's walls.
//!
//! Built flush and to the full depth: a dome needs a flat face, and a partial depth a flat bottom.

use solidcraft_kernel::{Body, BoolOp, affine, datum, exact_cylinder_face};

use super::{PlugHole, PlugRefusal, Result, edge_faces, face_loops, hits_below, v3};

/// A hole through a curved plate, over the part below.
pub(super) struct CurvedHole {
    pub(super) hole: PlugHole,
    /// The middle of its mouth, level with the highest point of its rim there.
    pub(super) mouth: [f64; 3],
    /// How far the part below lies under its rim, along the hole.
    pub(super) gap: f64,
    /// The face of the part below under its middle, and whether that part reaches under all of its rim.
    pub(super) floor: usize,
    pub(super) reaches: bool,
}

/// A hole read from the plate alone: its faces, and the two faces it opens onto with its rim on each.
struct Walls {
    faces: Vec<usize>,
    ends: [(usize, Vec<usize>); 2],
}

/// A hole of a curved plate as the plate alone shows it.
pub struct CurvedOpening {
    /// Its walls.
    pub faces: Vec<usize>,
    /// The two faces it opens onto.
    pub ends: [usize; 2],
    /// A point of its rim on each.
    pub rims: [[f64; 3]; 2],
}

/// The holes of `t` that open onto a face that is not flat, whatever lies under them.
///
/// # Errors
/// The errors of the kernel calls.
pub fn openings(t: &Body) -> Result<Vec<CurvedOpening>> {
    let mut out = Vec::new();
    for w in all_walls(t)? {
        let [(a, one), (z, other)] = &w.ends;
        let (Some(&one), Some(&other)) = (one.first(), other.first()) else { continue };
        out.push(CurvedOpening { ends: [*a, *z], rims: [super::edge_middle(t, one)?, super::edge_middle(t, other)?], faces: w.faces });
    }
    Ok(out)
}

/// The holes of `t` that open onto a face that is not flat, each once.
fn all_walls(t: &Body) -> Result<Vec<Walls>> {
    let loops: Vec<Vec<Vec<usize>>> = (0..t.face_count()).map(|f| outer_first(t, f)).collect();
    let mut found: Vec<Walls> = Vec::new();
    for (end, own) in loops.iter().enumerate() {
        if own.len() < 2 || t.face_plane_normal(end)?.is_some() {
            continue;
        }
        for rim in own.iter().skip(1) {
            if let Some(w) = walls(t, &loops, end, rim)
                && !found.iter().any(|o| o.faces == w.faces)
            {
                found.push(w);
            }
        }
    }
    Ok(found)
}

/// The holes of `t` over `b` that open onto a face that is not flat, each once.
pub(super) fn holes(t: &Body, b: &Body, tol: f64) -> Result<Vec<CurvedHole>> {
    let found = all_walls(t)?;
    let mut out = Vec::new();
    for w in &found {
        // (a counterbored hole read from its narrow end stops at the step: the whole one is there too)
        if found.iter().any(|o| part_of(w, o)) {
            continue;
        }
        let [a, z] = &w.ends;
        let mut best: Option<CurvedHole> = None;
        for (top, bottom) in [(a, z), (z, a)] {
            if let Some(h) = over(t, b, &w.faces, top, bottom, tol)?
                && best.as_ref().is_none_or(|k| h.gap < k.gap)
            {
                best = Some(h);
            }
        }
        out.extend(best);
    }
    Ok(out)
}

fn part_of(w: &Walls, o: &Walls) -> bool {
    o.faces.len() > w.faces.len() && w.faces.iter().all(|f| o.faces.contains(f))
}

/// The holes of `t` that open onto a face that is not flat, whatever lies under them, each once: its top the end
/// nearer `from`, and the middle of its mouth there. A tube's bore that ends on a curved face is none of them.
pub(super) fn through(t: &Body, from: Option<[f64; 3]>, tol: f64) -> Result<Vec<(PlugHole, [f64; 3])>> {
    let found = all_walls(t)?;
    let mut out = Vec::new();
    for w in found.iter().filter(|w| !found.iter().any(|o| part_of(w, o))) {
        let [a, z] = &w.ends;
        let mut best: Option<(f64, PlugHole, [f64; 3])> = None;
        for (top, bottom) in [(a, z), (z, a)] {
            let Some(Run { low, from: foot, up, mouth }) = run(t, &w.faces, top, bottom, tol)? else { continue };
            let Some(&at) = low.first() else { continue };
            if is_wall(t, &w.faces, top.0, dot(between(foot, mouth), up))? {
                continue;
            }
            let off = from.map_or(0.0, |q| dot(between(q, mouth), up).abs());
            if best.as_ref().is_none_or(|(least, ..)| off < least - tol) {
                best = Some((off, PlugHole { faces: w.faces.clone(), ends: [top.0, bottom.0], up, at, standing: false }, mouth));
            }
        }
        out.extend(best.map(|(_, hole, mouth)| (hole, mouth)));
    }
    Ok(out)
}

/// Whether the part is a wall all round the hole with walls `faces`, thinner than the hole is `deep`, by the outline of
/// face `end` it opens onto: a tube's bore, as [`super::is_bore`] tells it by a flat end.
fn is_wall(t: &Body, faces: &[usize], end: usize, deep: f64) -> Result<bool> {
    let outline: Vec<usize> = face_loops(t, end).concat().into_iter().filter(|&e| !edge_faces(t, e).iter().any(|f| faces.contains(f))).collect();
    let thin = |p: [f64; 3]| t.closest_to_point(faces, &[], p).ok().flatten().is_some_and(|c| c.distance < deep);
    Ok(!outline.is_empty() && along(t, &outline)?.into_iter().all(thin))
}

/// The hole that face `picked` of `t` is a wall of, if it is one of [`holes`].
pub(super) fn hole(t: &Body, b: &Body, picked: usize, tol: f64) -> Result<Option<CurvedHole>> {
    Ok(holes(t, b, tol)?.into_iter().find(|h| h.hole.faces.contains(&picked)))
}

/// The fill of `h`, flush and full, its ends the plate's own faces run on over it.
pub(super) fn fill(t: &Body, h: &CurvedHole) -> Result<Body> {
    healed(t, &h.hole.faces)
}

/// [`fill`] of the hole with walls `faces`.
pub(super) fn healed(t: &Body, faces: &[usize]) -> Result<Body> {
    // (the kernel's words on a heal that fails name faces of the plate: no help to the user)
    let closed = solidcraft_kernel::delete_faces(t, faces).map_err(|_| PlugRefusal::NotClosed)?;
    solidcraft_kernel::boolean(&closed, t, BoolOp::Cut)?.ok_or(PlugRefusal::NotClosed)
}

/// The loops of face `f`, the outer one first: on a face closed round a tube that is the loop with the
/// seam in it, an edge with the face on both sides.
fn outer_first(t: &Body, f: usize) -> Vec<Vec<usize>> {
    let mut loops = face_loops(t, f);
    if let Some(k) = loops.iter().position(|l| l.iter().any(|&e| edge_faces(t, e).iter().all(|&g| g == f))) {
        loops.swap(0, k);
    }
    loops
}

/// The walls of the hole whose rim on face `end` is `rim`, an inner loop of it, and the one other face
/// it opens onto. `None`: it runs out at a side of the part, is blind, or branches.
fn walls(t: &Body, loops: &[Vec<Vec<usize>>], end: usize, rim: &[usize]) -> Option<Walls> {
    let mut faces: Vec<usize> = Vec::new();
    let mut far: Option<(usize, Vec<usize>)> = None;
    let mut edges = rim.to_vec();
    while let Some(e) = edges.pop() {
        for f in edge_faces(t, e) {
            if faces.contains(&f) || (f == end && rim.contains(&e)) {
                continue;
            }
            if f == end {
                return None;
            }
            let own = loops.get(f)?;
            // a face met at an inner loop is one the hole opens onto; any other is a wall of it
            let Some(opens) = own.iter().skip(1).find(|l| l.contains(&e)) else {
                faces.push(f);
                edges.extend(own.iter().flatten());
                continue;
            };
            match far.as_ref().map(|(g, l)| *g == f && l.contains(&e)) {
                None => far = Some((f, opens.clone())),
                Some(true) => {}
                Some(false) => return None,
            }
        }
    }
    faces.sort_unstable();
    Some(Walls { faces, ends: [(end, rim.to_vec()), far?] })
}

/// Eight points of each edge of `rim`.
fn along(t: &Body, rim: &[usize]) -> Result<Vec<[f64; 3]>> {
    let mut out = Vec::new();
    for &e in rim {
        for k in 0..8 {
            out.push(datum::point_along_edge(t, e, f64::from(k) / 8.0)?.0.into());
        }
    }
    Ok(out)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn between(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| b[i] - a[i])
}

fn middle(points: &[[f64; 3]]) -> [f64; 3] {
    std::array::from_fn(|i| points.iter().map(|p| p[i]).sum::<f64>() / points.len() as f64)
}

/// How a hole runs: points of its rim at the bottom, the middle of them, the way up, and the middle of its mouth, level
/// with the highest point of the rim there.
struct Run {
    low: Vec<[f64; 3]>,
    from: [f64; 3],
    up: [f64; 3],
    mouth: [f64; 3],
}

/// How the hole with walls `faces` runs from `bottom` up to `top`. None where its two rims have one middle.
fn run(t: &Body, faces: &[usize], top: &(usize, Vec<usize>), bottom: &(usize, Vec<usize>), tol: f64) -> Result<Option<Run>> {
    let (high, low) = (along(t, &top.1)?, along(t, &bottom.1)?);
    let (mut from, to) = (middle(&low), middle(&high));
    let across = between(from, to);
    if dot(across, across).sqrt() <= tol {
        return Ok(None);
    }
    let [mut up, _] = affine::orthonormal_axes(across, [1.0, 0.0, 0.0])?;
    // a drilled hole's own axis, where it has one: the middles of its rims are read at a few points
    // (a rounded rim's axis runs across the hole, not along it)
    if let Some(drilled) = faces.iter().find_map(|&f| exact_cylinder_face(t, f)) {
        let (axis, on): ([f64; 3], [f64; 3]) = ((*drilled.axis).into(), drilled.axis_point.into());
        let with = dot(axis, up);
        if with.abs() > std::f64::consts::FRAC_1_SQRT_2 {
            up = if with > 0.0 { axis } else { axis.map(|v| -v) };
            // (a slot's round end has its axis beside the middle)
            if faces.len() == 1 {
                let along = dot(between(on, from), up);
                from = std::array::from_fn(|i| on[i] + up[i] * along);
            }
        }
    }
    let level = |p: &[f64; 3]| dot(between(from, *p), up);
    let crest = high.iter().map(level).fold(f64::MIN, f64::max);
    let mouth: [f64; 3] = std::array::from_fn(|i| from[i] + up[i] * crest);
    Ok(Some(Run { low, from, up, mouth }))
}

/// The hole with walls `faces` read with its mouth at `top`, where `b` lies under its other end: a
/// line down its middle meets `b` first from outside, on a face looking up. A bar or branch standing in
/// the hole is met from inside or not at all, so it is no part below.
fn over(t: &Body, b: &Body, faces: &[usize], top: &(usize, Vec<usize>), bottom: &(usize, Vec<usize>), tol: f64) -> Result<Option<CurvedHole>> {
    let Some(Run { low, from, up, mouth }) = run(t, faces, top, bottom, tol)? else { return Ok(None) };
    let level = |p: &[f64; 3]| dot(between(from, *p), up);
    let hits = b.face_hits_by_ray(mouth, up.map(|v| -v))?;
    let Some(first) = hits.first() else { return Ok(None) };
    let looks_up = b.face_normal_at(first.face, v3(first.point))?.is_some_and(|n| dot(n.into(), up) > 0.0);
    if !looks_up {
        return Ok(None);
    }
    let mut under: Vec<Option<f64>> = Vec::new();
    for &p in &low {
        under.push(hits_below(b, p, up, tol)?.first().map(|h| h.distance));
    }
    let nearest = low.iter().zip(&under).filter_map(|(p, d)| Some((*p, (*d)?))).min_by(|a, b| a.1.total_cmp(&b.1));
    let Some((at, gap)) = nearest else { return Ok(None) };
    // the part below may curve otherwise than the rim does: it falls away under the rim by no more
    // than the rim itself rises and half the hole's width; farther down is past its edge, or the far
    // wall of a tube seen through a hole of its own
    let levels = || low.iter().map(level);
    let rises = levels().fold(f64::MIN, f64::max) - levels().fold(f64::MAX, f64::min);
    let half = low.iter().map(|p| between(from, *p)).map(|v| dot(v, v).sqrt()).fold(0.0, f64::max);
    let reaches = under.iter().all(|d| d.is_some_and(|d| d <= gap + rises + half));
    let hole = PlugHole { faces: faces.to_vec(), ends: [top.0, bottom.0], up, at, standing: false };
    Ok(Some(CurvedHole { hole, mouth, gap, floor: first.face, reaches }))
}
