//! Any number of closed meshes, each of which may touch or pass through itself, made one.

use super::clean::clean;
use super::{
    apart, area, covers, meet, pace, ray, read, split, stop, tree, view, write, Arc, BTreeSet,
    Bounds, Bvh, CombineError, Combined, Edge, HashMap, Key, Mesh, Point, Points, Result, Tri,
    Wide, Work, MEETING, P,
};

/// The mesh of all triangles, and the number of the given mesh each is of.
struct All {
    mesh: Mesh,
    of: Vec<usize>,
}

/// The surface of the space where `inside` holds of how often each mesh goes round it: 1 inside a
/// plain body, 0 outside it. Every triangle is split where another one meets it, whichever mesh
/// they are of, so each piece has one answer on each side; those with two answers are kept.
pub(super) fn arrange(
    meshes: &[(&[P], &[Tri])],
    inside: &dyn Fn(&[i32]) -> bool,
    work: &Arc<Work>,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Combined> {
    let mut points = Points::new(work);
    let mut all = gather(meshes, &mut points, cancel)?;
    stop(cancel)?;
    let tree = tree(&all.mesh, &points, cancel)?;
    let pairs = {
        let (all, points) = (&all.mesh, &points);
        let also = |i: u32, s: Tri, j: u32, t: Tri| -> Result<bool> {
            let (_, axis, _) = all.triangle(i)?;
            Ok(i < j && !neighbours(points, s, t, axis)?)
        };
        apart(all, tree.as_ref(), (all, points), cancel, &also)?
    };
    for (n, (i, j)) in pairs.into_iter().enumerate() {
        pace(n, cancel)?;
        points.spend(MEETING)?;
        let ((s, axis_s, _), (t, axis_t, _)) = (all.mesh.triangle(i)?, all.mesh.triangle(j)?);
        let Some(met) = meet(&mut points, (s, axis_s), (t, axis_t))? else {
            continue;
        };
        // A corner both have is no cut.
        if met.flush
            || met.lines.len() + met.at.len() > 1
            || !met.at.iter().all(|m| s.contains(&m.0) && t.contains(&m.0))
        {
            all.mesh.add(i, j, &met, false)?;
            all.mesh.add(j, i, &met, true)?;
        }
    }
    // Where several others meet one triangle, their lines can cross in it.
    for (i, cuts) in &mut all.mesh.cuts {
        let &(axis, _) = all
            .mesh
            .views
            .get(*i as usize)
            .ok_or(CombineError::Internal)?;
        cuts.points
            .extend(crossings(&mut points, &cuts.lines, axis, cancel)?);
    }
    let (pieces, mut lines) = split(&all.mesh, &points, cancel)?;
    stop(cancel)?;
    lines.sort_unstable();
    let kept = sort(
        &all,
        tree.as_ref(),
        &points,
        &pieces,
        &lines,
        meshes.len(),
        inside,
        cancel,
    )?;
    write(&points, &clean(&points, kept, cancel)?, cancel)
}

/// The triangles of all meshes that have an area. Those without go: the ones beside them are split
/// at their corners like at any others.
fn gather(
    meshes: &[(&[P], &[Tri])],
    points: &mut Points,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<All> {
    let mut numbers = HashMap::new();
    let mut all = All {
        mesh: Mesh::default(),
        of: Vec::new(),
    };
    let mut parts = Vec::new();
    for (n, given) in meshes.iter().enumerate() {
        parts.push(read(*given, n > 0, points, &mut numbers, cancel)?);
    }
    let coordinates = || points.near.iter().flatten();
    points.step = coordinates()
        .filter_map(|&x| Wide::step(x))
        .min()
        .unwrap_or(0);
    let largest = coordinates().fold(0.0, |m: f64, x| m.max(x.abs()));
    // Far wider than the last digits a rounded point is off, and far narrower than a triangle.
    points.cells = (largest > 0.0).then(|| (largest * 1.0e-12, HashMap::new()));
    for id in 0..points.near.len() {
        pace(id, cancel)?;
        points.file(u32::try_from(id).map_err(|_| CombineError::Internal)?)?;
    }
    for (n, part) in parts.into_iter().enumerate() {
        for (i, (t, source)) in part.triangles.into_iter().zip(part.sources).enumerate() {
            pace(i, cancel)?;
            if let Some(view) = view(t, points)? {
                all.mesh.triangles.push(t);
                all.mesh.sources.push(source);
                all.mesh.views.push(view);
                all.of.push(n);
            }
        }
    }
    Ok(all)
}

/// Whether `s` and `t` have an edge in common and nothing else, as two triangles side by side do.
pub(super) fn neighbours(points: &Points, s: Tri, t: Tri, axis: usize) -> Result<bool> {
    let shared = |x: &u32| t.contains(x);
    if s.iter().filter(|x| shared(x)).count() != 2 {
        return Ok(false);
    }
    let (Some(p), Some(q)) = (
        s.into_iter().find(|x| !t.contains(x)),
        t.into_iter().find(|x| !s.contains(x)),
    ) else {
        return Err(CombineError::Internal);
    };
    if points.side(s, q)? != 0 {
        return Ok(true);
    }
    let mut edge = s.into_iter().filter(shared);
    let (Some(u), Some(v)) = (edge.next(), edge.next()) else {
        return Err(CombineError::Internal);
    };
    Ok(points.turn(u, v, p, axis)? * points.turn(u, v, q, axis)? < 0)
}

/// The points where two of the `lines`, all in one triangle seen along `axis`, cross.
fn crossings(
    points: &mut Points,
    lines: &BTreeSet<Edge>,
    axis: usize,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Vec<u32>> {
    // More than the points are off by rounding.
    let slack = points.cells.as_ref().map_or(0.0, |(width, _)| *width);
    let mut boxed = Vec::new();
    for &[p, q] in lines {
        let ends = [points.near(p)?, points.near(q)?];
        let [a, b] = ends;
        boxed.push(([p, q], Bounds::triangle([a, b, a])));
    }
    let mut found = Vec::new();
    for (n, (e, around)) in boxed.iter().enumerate() {
        points.spend(boxed.len() - n)?;
        stop(cancel)?;
        for (k, (f, beside)) in boxed.iter().skip(n + 1).enumerate() {
            pace(k, cancel)?;
            let ([p, q], [u, v]) = (*e, *f);
            if p == u || p == v || q == u || q == v || !around.overlaps(*beside, slack) {
                continue;
            }
            let across = points.turn(p, q, u, axis)? * points.turn(p, q, v, axis)? < 0
                && points.turn(u, v, p, axis)? * points.turn(u, v, q, axis)? < 0;
            if !across {
                continue;
            }
            found.push(points.crossing(Key::Lines(*e, *f), |points| {
                let (p, q) = (points.exact(p)?, points.exact(q)?);
                let (u, v) = (points.exact(u)?, points.exact(v)?);
                let (dp, dq) = (area(&u, &v, &p, axis), area(&u, &v, &q, axis));
                Ok(Point::between(&p, &dp, &q, &dq))
            })?);
        }
    }
    Ok(found)
}

/// The pieces that part inside from outside, turned to face outside. Where triangles lie on each
/// other, the first of them speaks for all.
#[allow(clippy::too_many_arguments)]
fn sort(
    all: &All,
    tree: Option<&Bvh>,
    points: &Points,
    pieces: &[(Tri, u32)],
    lines: &[Edge],
    meshes: usize,
    inside: &dyn Fn(&[i32]) -> bool,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Vec<(Tri, (bool, u32))>> {
    // Pieces side by side, with no other at their edge, have the same space on each side.
    let mut group = super::groups(pieces, lines, |n| n == 2, cancel)?;
    // Per group: whether it is kept, and turned round.
    let mut answers: HashMap<usize, Option<bool>> = HashMap::new();
    let mut kept = Vec::new();
    for (n, &(t, i)) in pieces.iter().enumerate() {
        pace(n, cancel)?;
        let [p, q, r] = t;
        let middle = Point::middle([&points.exact(p)?, &points.exact(q)?, &points.exact(r)?]);
        let mut under = Vec::new();
        let flush = all.mesh.cuts.get(&i).map_or(&[][..], |c| &c.flush);
        points.spend(flush.len())?;
        for (k, &j) in flush.iter().enumerate() {
            pace(k, cancel)?;
            if covers(&all.mesh, j, points, &middle)? {
                under.push(j);
            }
        }
        if under.iter().any(|j| *j < i) {
            continue;
        }
        let first = super::root(&mut group, n);
        let answer = if let Some(answer) = answers.get(&first) {
            *answer
        } else {
            stop(cancel)?;
            under.push(i);
            let [above, below] = around(all, tree, points, i, &under, &middle, meshes, cancel)?;
            let (above, below) = (inside(&above), inside(&below));
            let answer = (above != below).then_some(above);
            answers.insert(first, answer);
            answer
        };
        if let Some(turned) = answer {
            let mesh = *all.of.get(i as usize).ok_or(CombineError::Internal)?;
            let source = *all
                .mesh
                .sources
                .get(i as usize)
                .ok_or(CombineError::Internal)?;
            kept.push((if turned { [p, r, q] } else { t }, (mesh > 0, source)));
        }
    }
    Ok(kept)
}

/// How often each mesh goes round the space above and below the triangle `i` at `middle`, where the
/// triangles `flush` lie on it, itself among them.
#[allow(clippy::too_many_arguments)]
fn around(
    all: &All,
    tree: Option<&Bvh>,
    points: &Points,
    i: u32,
    flush: &[u32],
    middle: &Point,
    meshes: usize,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<[Vec<i32>; 2]> {
    let (own @ [x, y, z], ..) = all.mesh.triangle(i)?;
    let mut turns = vec![0i32; meshes];
    let mut lost = false;
    let mut count = |j: u32, n: i32| {
        if flush.contains(&j) {
            return;
        }
        match all.of.get(j as usize).and_then(|m| turns.get_mut(*m)) {
            Some(slot) if n != 0 => *slot += n,
            _ => lost = true,
        }
    };
    ray(&all.mesh, tree, points, middle, cancel, &mut count)?;
    if lost {
        return Err(CombineError::Internal);
    }
    // What the triangles here add from above to below.
    let mut step = vec![0i32; meshes];
    for &j in flush {
        let (_, axis, sign) = all.mesh.triangle(j)?;
        let with = points.turn(x, y, z, axis)? == sign;
        let slot = all.of.get(j as usize).and_then(|m| step.get_mut(*m));
        *slot.ok_or(CombineError::Internal)? += if with { 1 } else { -1 };
    }
    let faces = super::shows(own, points)?;
    let other =
        |sign: i32| -> Vec<i32> { turns.iter().zip(&step).map(|(a, b)| a + sign * b).collect() };
    Ok(if faces > 0 {
        let below = other(1);
        [turns, below]
    } else {
        let above = other(-1);
        [above, turns]
    })
}
