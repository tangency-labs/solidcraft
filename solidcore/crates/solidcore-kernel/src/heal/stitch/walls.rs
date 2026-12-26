//! (Not upstream) Which faces of a loose body belong together where two solids share a whole
//! wall (#39035, #40899).
//!
//! The stitch pairs the free edges that lie on each other one edge at a time
//! ([`super::p2`]). Round a wall that two solids share, each edge has four faces: the wall of
//! the one, the wall of the other, and the next face of each. The two walls leave the edge in
//! the same direction, so nothing at that edge says which of them goes with which side, and
//! two edges of one wall can be paired differently. The result is then one closed shell through
//! both solids, one wall is lost, and the volume is the difference of the two.
//!
//! What one edge can't say, the whole shell does: a face goes with the faces of its own solid
//! along every one of its edges, and a closed shell has an even number of faces at each.
//! [`shells_apart`] follows the faces from the edges that leave no choice to those that do, so
//! each solid can be sewn alone. Solids that touch along part of a wall only (a longer tube
//! round a tube, a box flush in another's corner) share edges, or lie with a corner on the
//! other's edge, and are told apart the same way. A body of one shell, or of shells that don't
//! touch, costs one pass over its free edges and is left to the stitch as it is.

use std::collections::{BTreeMap, BTreeSet};

use crate::blend::fillet_section::station::as_b_spline;
use crate::boolean::merge::coincident_edges::analytic_surfaces_coincide;
use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::geom::tree::{NodeGeomType, Tree};
use crate::heal::stitch::p2::edge_box;
use crate::kernel::Kernel;
use crate::query::edge as query_edge;
use crate::query::face::p1::{point_inside_face, surface_comparison_extent};
use crate::surface::bspline_coincide::certify_nurbs_within_tolerance;
use crate::surface::offset_wall::kept_bound_proved;
use crate::topology::brep::p1 as bp1;
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::face::p2::interior_line_samples;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId};
use crate::Point3;

/// A free edge, with what is read of it once.
struct Rim {
    edge: EdgeId,
    /// Its one face, as an index into the body's faces.
    face: usize,
    closed: bool,
    ends: [Point3; 2],
    /// The middle of its ends; of a closed edge, the middle of four points a quarter apart, so
    /// that two circles agree wherever each starts.
    centre: Point3,
    /// The mean distance of those four points from it, which tells concentric circles apart; 0
    /// of an open edge.
    radius: f64,
}

/// A union-find over `0..n`.
struct Sets(Vec<usize>);

impl Sets {
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }

    fn root(&self, mut i: usize) -> usize {
        while let Some(&up) = self.0.get(i) {
            if up == i {
                break;
            }
            i = up;
        }
        i
    }

    /// Joins the sets of `a` and `b`; the smaller root stays, so the outcome does not depend on
    /// the order of the joins.
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if let Some(up) = self.0.get_mut(a.max(b)) {
            *up = a.min(b);
        }
    }
}

/// The faces of each of the closed shells among `b`'s loose faces, where there are two or more
/// and their free edges touch within `tolerance`. `None` where nothing touches, where the faces
/// don't say which shell each is of, and where a face is of no closed shell: `b` is then for the
/// stitch to sew as it is. `b` keeps its shape; the face queries may give its edge uses trim
/// curves.
///
/// # Errors
///
/// Those of the topology, curve and face queries.
pub fn shells_apart(k: &Kernel, b: &mut Brep, tolerance: f64) -> Result<Option<Vec<Vec<FaceId>>>> {
    let faces = bp1::faces(b, None)?;
    let index: BTreeMap<FaceId, usize> = faces.iter().enumerate().map(|(i, &f)| (f, i)).collect();
    let rims = rims(k, b, &index)?;
    if rims.is_empty() {
        return Ok(None);
    }
    // First by the ends and centres of the edges alone, which costs no solve: most bodies are
    // one shell and end here. Only then along the curves.
    for along in [false, true] {
        let clusters = clusters(k, b, &rims, tolerance, along)?;
        let Some(sets) = shells(k, b, &faces, &index, &rims, &clusters, tolerance)? else {
            return Ok(None);
        };
        let several = rims.iter().any(|r| sets.root(r.face) != sets.root(0));
        if !(several && touch(k, b, &rims, &clusters, &sets, tolerance)?) {
            return Ok(None);
        }
        if along {
            let mut lists: BTreeMap<usize, Vec<FaceId>> = BTreeMap::new();
            for (i, &f) in faces.iter().enumerate() {
                lists.entry(sets.root(i)).or_default().push(f);
            }
            return Ok(Some(lists.into_values().collect()));
        }
    }
    Ok(None)
}

/// The faces joined into closed shells by the free edges that lie on each other (`clusters`),
/// `None` where that leaves a face open or a wall undecided.
fn shells(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    index: &BTreeMap<FaceId, usize>,
    rims: &[Rim],
    clusters: &[Vec<usize>],
    tolerance: f64,
) -> Result<Option<Sets>> {
    // An edge with an odd number of faces is no closed shell's.
    if clusters.iter().any(|c| c.len() % 2 == 1) {
        return Ok(None);
    }
    let Some(twins) = twins(k, b, faces, rims, clusters, tolerance)? else {
        return Ok(None);
    };
    let mut sets = Sets::new(faces.len());
    for e in bp1::edges(b, None)? {
        let mut round = edge::faces(b, e, None)?
            .into_iter()
            .filter_map(|f| index.get(&f).copied());
        if let Some(first) = round.next() {
            round.for_each(|other| sets.join(first, other));
        }
    }
    let round_edges: Vec<Vec<usize>> = clusters
        .iter()
        .map(|c| {
            c.iter()
                .filter_map(|&r| rims.get(r))
                .map(|r| r.face)
                .collect()
        })
        .collect();
    let whole = sort_out(&mut sets, &round_edges, &twins)
        && twins.iter().all(|&[x, y]| sets.root(x) != sets.root(y))
        && round_edges
            .iter()
            .all(|round| lacking(&sets, round, &BTreeSet::new()).is_empty());
    Ok(whole.then_some(sets))
}

/// Whether two of the shells in `sets` touch at their free edges: an edge of each lies on the
/// other's, or an end of one's on the other's.
fn touch(
    k: &Kernel,
    b: &Brep,
    rims: &[Rim],
    clusters: &[Vec<usize>],
    sets: &Sets,
    tolerance: f64,
) -> Result<bool> {
    let shell = |r: usize| rims.get(r).map(|r| sets.root(r.face));
    if clusters.iter().any(|c| {
        c.iter()
            .any(|&r| shell(r) != c.first().and_then(|&r| shell(r)))
    }) {
        return Ok(true);
    }
    let mut all = Extent3d::new();
    let mut boxes = Vec::new();
    for rim in rims {
        let mut near = edge_box(k, b, rim.edge)?;
        near.expand_absolute(tolerance);
        all = all.union(&near);
        boxes.push(near);
    }
    let mut tree: Tree<usize> = Tree::new_spatial(&all);
    for (at, near) in boxes.iter().enumerate() {
        tree.add_to_spatial_tree(near, Some(at), NodeGeomType::default())?;
    }
    for rim in rims {
        for end in rim.ends {
            let near = Extent3d::from_points(end, end);
            for other in tree.objects_in_box(&near)?.into_iter().flatten() {
                let Some(other) = rims.get(other) else {
                    continue;
                };
                if sets.root(other.face) != sets.root(rim.face)
                    && query_edge::closest_point(k, b, other.edge, end)?
                        .is_some_and(|c| c.distance <= tolerance)
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether box `inner` lies in box `outer`, `tolerance` over: a shell can lie in another only
/// where its box does.
#[must_use]
pub fn box_within(inner: &Extent3d, outer: &Extent3d, tolerance: f64) -> bool {
    outer.contains_point(inner.min(), tolerance) && outer.contains_point(inner.max(), tolerance)
}

/// The free edges of `b` with a curve.
fn rims(k: &Kernel, b: &Brep, index: &BTreeMap<FaceId, usize>) -> Result<Vec<Rim>> {
    let mut rims = Vec::new();
    for e in bp1::edges(b, None)? {
        if !edge_is_lamina(b, e)? {
            continue;
        }
        let face = edge::faces(b, e, None)?
            .first()
            .and_then(|f| index.get(f))
            .copied();
        let (Some(face), Some(start), Some(end), Some(curve)) = (
            face,
            edge::start_vertex(b, e)?,
            edge::end_vertex(b, e)?,
            edge::curve(b, e)?,
        ) else {
            continue;
        };
        let ends = [vertex::point(b, start)?, vertex::point(b, end)?];
        let closed = start == end;
        let (centre, radius) = if closed {
            let span = edge::interval(b, e)?;
            let mut quarters = Vec::new();
            for t in [0.0, 0.25, 0.5, 0.75] {
                quarters.push(curve.evaluate_point(k, span.evaluate(t))?);
            }
            let centre = middle(&quarters);
            let radius = quarters.iter().map(|p| centre.distance(*p)).sum::<f64>() / 4.0;
            (centre, radius)
        } else {
            (middle(&ends), 0.0)
        };
        rims.push(Rim {
            edge: e,
            face,
            closed,
            ends,
            centre,
            radius,
        });
    }
    Ok(rims)
}

/// The mean of `points`.
fn middle(points: &[Point3]) -> Point3 {
    let (mut x, mut y, mut z, mut n) = (0.0, 0.0, 0.0, 0.0);
    for p in points {
        x += p.x;
        y += p.y;
        z += p.z;
        n += 1.0;
    }
    Point3::new(x / n, y / n, z / n)
}

/// The rims that lie on each other within `tolerance`, as lists of indices into `rims`, each rim
/// in one list. `along`: compared along their curves too, not by their ends and centres alone.
/// Sorted along one line, so only rims whose centres are near on it are compared.
fn clusters(
    k: &Kernel,
    b: &Brep,
    rims: &[Rim],
    tolerance: f64,
    along: bool,
) -> Result<Vec<Vec<usize>>> {
    let place = |r: &Rim| (r.centre.x + r.centre.y + r.centre.z) / 3.0_f64.sqrt();
    let mut order: Vec<(f64, usize)> = rims
        .iter()
        .enumerate()
        .map(|(i, r)| (place(r), i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut sets = Sets::new(rims.len());
    for (at, &(from, i)) in order.iter().enumerate() {
        for &(to, j) in order.iter().skip(at + 1) {
            if to - from > tolerance {
                break;
            }
            let (Some(x), Some(y)) = (rims.get(i), rims.get(j)) else {
                continue;
            };
            if same_ends(x, y, tolerance) && (!along || same_course(k, b, x, y, tolerance)?) {
                sets.join(i, j);
            }
        }
    }
    let mut lists: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..rims.len() {
        lists.entry(sets.root(i)).or_default().push(i);
    }
    Ok(lists.into_values().collect())
}

/// Whether two rims have the same centre and, both closed, the same size, else the same ends.
fn same_ends(x: &Rim, y: &Rim, tolerance: f64) -> bool {
    let near = |p: Point3, q: Point3| p.distance(q) <= tolerance;
    let ([a, b], [c, d]) = (x.ends, y.ends);
    near(x.centre, y.centre)
        && x.closed == y.closed
        && (x.radius - y.radius).abs() <= tolerance
        && (x.closed || (near(a, c) && near(b, d)) || (near(a, d) && near(b, c)))
}

/// Whether three points along `x` lie on `y`.
fn same_course(k: &Kernel, b: &Brep, x: &Rim, y: &Rim, tolerance: f64) -> Result<bool> {
    let Some(curve) = edge::curve(b, x.edge)? else {
        return Ok(false);
    };
    let span = edge::interval(b, x.edge)?;
    for t in [0.25, 0.5, 0.75] {
        let p = curve.evaluate_point(k, span.evaluate(t))?;
        let on = query_edge::closest_point(k, b, y.edge, p)?;
        if !on.is_some_and(|c| c.distance <= tolerance) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The pairs of faces that lie on each other: the same edges all round, none of them sewn yet,
/// and the inside of the one on the other (a disc and a dome on one circle, or the two halves of
/// a ball, have the same edges only). `None` where three or more faces lie on each other, and
/// where two seem to but are not proved one surface ([`one_surface`]): which of a pair goes to
/// which solid is free only while the two are the same wall.
fn twins(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    rims: &[Rim],
    clusters: &[Vec<usize>],
    tolerance: f64,
) -> Result<Option<Vec<[usize; 2]>>> {
    let mut round: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (c, list) in clusters.iter().enumerate() {
        for rim in list.iter().filter_map(|&r| rims.get(r)) {
            round.entry(rim.face).or_default().push(c);
        }
    }
    let mut alike: BTreeMap<Vec<usize>, Vec<usize>> = BTreeMap::new();
    for (face, edges) in round {
        alike.entry(edges).or_default().push(face);
    }
    let mut pairs = Vec::new();
    let mut paired = BTreeSet::new();
    for (edges, list) in alike.into_iter().filter(|(_, list)| list.len() > 1) {
        for (at, &x) in list.iter().enumerate() {
            for &y in list.iter().skip(at + 1) {
                let (Some(&fx), Some(&fy)) = (faces.get(x), faces.get(y)) else {
                    continue;
                };
                if !(all_free(b, fx, edges.len())?
                    && all_free(b, fy, edges.len())?
                    && lies_on(k, b, fx, fy, tolerance)?)
                {
                    continue;
                }
                if !one_surface(k, b, fx, fy, tolerance)? {
                    return Ok(None);
                }
                if !paired.insert(x) || !paired.insert(y) {
                    return Ok(None);
                }
                pairs.push([x, y]);
            }
        }
    }
    Ok(Some(pairs))
}

/// Whether face `f` has `free` free edges and no other but its own seams.
fn all_free(b: &Brep, f: FaceId, free: usize) -> Result<bool> {
    let mut found = 0_usize;
    for e in face_edges(b, f)? {
        if edge_is_lamina(b, e)? {
            found += 1;
        } else if edge::faces(b, e, None)?.iter().any(|&other| other != f) {
            return Ok(false);
        }
    }
    Ok(found == free)
}

/// Whether points inside face `x` lie inside face `y` within `tolerance`: the first, the middle
/// and the last of the points the kernel takes inside a face.
fn lies_on(k: &Kernel, b: &mut Brep, x: FaceId, y: FaceId, tolerance: f64) -> Result<bool> {
    let inside = interior_line_samples(k, b, x, 0.45)?;
    let picked = [inside.first(), inside.get(inside.len() >> 1), inside.last()];
    if inside.is_empty() {
        return Ok(false);
    }
    for &p in picked.into_iter().flatten() {
        if !point_inside_face(k, b, y, p, tolerance)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the surfaces of faces `x` and `y` are proved to lie within `tolerance` of each other,
/// by their definitions or, of free-form ones, by a bound on their control nets that holds between
/// any sample points: a bulge that is flat at a few points is not taken for a flat wall.
fn one_surface(k: &Kernel, b: &Brep, x: FaceId, y: FaceId, tolerance: f64) -> Result<bool> {
    let (Some(sx), Some(sy)) = (b.face(x)?.surface.as_ref(), b.face(y)?.surface.as_ref()) else {
        return Ok(false);
    };
    let (_, region) = surface_comparison_extent(k, b, x, b, y)?;
    if analytic_surfaces_coincide(sx, sy, tolerance, &region)? {
        return Ok(true);
    }
    // a net stands for its surface within the bound the surface keeps, where that is proved
    let left = tolerance - sx.certified_bound() - sy.certified_bound();
    if !(kept_bound_proved(sx) && kept_bound_proved(sy) && left > 0.0) {
        return Ok(false);
    }
    let (Some(nx), Some(ny)) = (as_b_spline(k, sx)?, as_b_spline(k, sy)?) else {
        return Ok(false);
    };
    let (Some(nx), Some(ny)) = (nx.gw_nurb(), ny.gw_nurb()) else {
        return Ok(false);
    };
    Ok(certify_nurbs_within_tolerance(nx, ny, left, false).is_some())
}

/// The sets with an odd number of faces in `round`, the faces round one place where free edges
/// lie on each other, those of `undecided` left out: a closed shell has an even number of faces
/// at every edge, so these still lack one there.
fn lacking(sets: &Sets, round: &[usize], undecided: &BTreeSet<usize>) -> BTreeSet<usize> {
    let mut odd = BTreeSet::new();
    for &face in round.iter().filter(|f| !undecided.contains(f)) {
        let root = sets.root(face);
        if !odd.remove(&root) {
            odd.insert(root);
        }
    }
    odd
}

/// The sets on the one side of a wall and those on the other, from the sets that lack a face at
/// each of its edges: two at one edge are on opposite sides. A ring's two flat faces, for one,
/// are joined by its walls alone, and are found to be of one solid because each lies opposite
/// the same other solid. `None` where the edges don't tie every set to one side; with `some`, the
/// sets the edges do tie to the first of them are enough.
fn two_sides(at_edges: &[Vec<usize>], some: bool) -> Option<[BTreeSet<usize>; 2]> {
    let mut opposite: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for lack in at_edges {
        match lack.as_slice() {
            [] => {}
            [one] => {
                opposite.entry(*one).or_default();
            }
            [one, other] => {
                opposite.entry(*one).or_default().insert(*other);
                opposite.entry(*other).or_default().insert(*one);
            }
            _ if some => {}
            _ => return None,
        }
    }
    let (&first, _) = opposite.iter().find(|(_, others)| !others.is_empty())?;
    let mut near = BTreeSet::from([first]);
    let mut far = BTreeSet::new();
    let mut ahead = vec![(first, true)];
    while let Some((solid, is_near)) = ahead.pop() {
        for &other in opposite.get(&solid)? {
            if if is_near { &mut far } else { &mut near }.insert(other) {
                ahead.push((other, !is_near));
            }
        }
    }
    let tied = near.is_disjoint(&far) && (some || near.len() + far.len() == opposite.len());
    tied.then_some([near, far])
}

/// Joins a set that lacks a face somewhere to the one other set that lacks one at each of the same
/// places, and says whether it found one. So a wall that lies against several smaller ones, or one
/// of those, goes to its own solid: the wall it lies against has an edge of its own somewhere, or
/// none at one of these. Where an undecided wall may be what is lacking, nothing is joined.
fn join_what_is_lacking(
    sets: &mut Sets,
    round_edges: &[Vec<usize>],
    undecided: &BTreeSet<usize>,
) -> bool {
    let mut open: BTreeMap<usize, Option<BTreeSet<usize>>> = BTreeMap::new();
    for round in round_edges {
        let here = lacking(sets, round, undecided);
        let unsure = round.iter().any(|f| undecided.contains(f));
        for solid in &here {
            let others = open
                .entry(*solid)
                .or_insert_with(|| Some(here.iter().filter(|o| *o != solid).copied().collect()));
            if unsure {
                *others = None;
            } else if let Some(others) = others {
                others.retain(|o| here.contains(o));
            }
        }
    }
    let found = open.iter().find_map(|(&solid, others)| {
        let mut others = others.as_ref()?.iter();
        others
            .next()
            .filter(|_| others.next().is_none())
            .map(|&other| (solid, other))
    });
    if let Some((solid, other)) = found {
        sets.join(solid, other);
    }
    found.is_some()
}

/// Joins the faces of each shell in `sets`, given the faces round each place where free edges
/// lie on each other and the pairs that lie on each other. Whether every pair found its shells.
///
/// Where no undecided wall is at an edge and two sets lack a face there, they are one shell.
/// Where one pair of walls is the only undecided thing at an edge, the sets that lack a face
/// there are of the two solids it lies between ([`two_sides`]). A wall whose edges all have
/// other undecided walls too, as of a cube among cubes, goes to the solid that lacks a face all
/// round it; the wall left over is then a face like any other. Which of a pair goes to which
/// solid is free: they lie on each other, and neither is sewn to anything.
///
/// Walls of different sizes that lie on each other are no pair. Each goes where the places say
/// that a face is lacking ([`join_what_is_lacking`]), and a pair with such walls at some of its
/// edges is given by the others: which of the pair goes to which side is free.
fn sort_out(sets: &mut Sets, round_edges: &[Vec<usize>], twins: &[[usize; 2]]) -> bool {
    let mut undecided: BTreeSet<usize> = twins.iter().flatten().copied().collect();
    let mut at_face: BTreeMap<usize, Vec<&Vec<usize>>> = BTreeMap::new();
    for round in round_edges {
        for face in round.iter().filter(|f| undecided.contains(f)) {
            at_face.entry(*face).or_default().push(round);
        }
    }
    let mut left = twins.to_vec();
    loop {
        let mut moved = true;
        while moved {
            moved = false;
            for round in round_edges {
                if round.iter().any(|f| undecided.contains(f)) {
                    continue;
                }
                let lack: Vec<usize> = lacking(sets, round, &undecided).into_iter().collect();
                if let [x, y] = lack.as_slice() {
                    sets.join(*x, *y);
                    moved = true;
                }
            }
        }
        if left.is_empty() {
            if join_what_is_lacking(sets, round_edges, &undecided) {
                continue;
            }
            return true;
        }
        // What the edges say of each wall left: at each of them, the solids that lack a face.
        let says = |sets: &Sets, undecided: &BTreeSet<usize>, &[x, y]: &[usize; 2]| {
            at_face
                .get(&x)
                .into_iter()
                .flatten()
                .filter(|round| {
                    round
                        .iter()
                        .all(|f| *f == x || *f == y || !undecided.contains(f))
                })
                .map(|round| lacking(sets, round, undecided).into_iter().collect())
                .collect::<Vec<Vec<usize>>>()
        };
        let before = left.len();
        let give =
            |sets: &mut Sets, undecided: &mut BTreeSet<usize>, pair: &[usize; 2], some: bool| {
                let Some(sides) = two_sides(&says(sets, undecided, pair), some) else {
                    return false;
                };
                for (wall, side) in pair.iter().zip(sides) {
                    for solid in side {
                        sets.join(*wall, solid);
                    }
                    undecided.remove(wall);
                }
                true
            };
        left.retain(|pair| !give(sets, &mut undecided, pair, false));
        if left.len() < before {
            continue;
        }
        // Where other walls are undecided at the same edges, the solid that lacks a face all
        // round this one.
        left.retain(|&[x, y]| {
            let mut round = at_face.get(&x).into_iter().flatten();
            let Some(first) = round.next() else {
                return true;
            };
            let mut all_round = lacking(sets, first, &undecided);
            for other in round {
                let here = lacking(sets, other, &undecided);
                all_round.retain(|solid| here.contains(solid));
            }
            let solids: Vec<usize> = all_round.into_iter().collect();
            match solids.as_slice() {
                [one] => sets.join(x, *one),
                [one, other] => {
                    sets.join(x, *one);
                    sets.join(y, *other);
                }
                _ => return true,
            }
            undecided.remove(&x);
            undecided.remove(&y);
            false
        });
        if left.len() < before || join_what_is_lacking(sets, round_edges, &undecided) {
            continue;
        }
        // One pair at a time: what it settles may say more of the others.
        let mut given = false;
        left.retain(|pair| {
            if !given && give(sets, &mut undecided, pair, true) {
                given = true;
                return false;
            }
            true
        });
        if !given {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts `sort_out` gives `n` faces, by the faces of each; `None` where a wall is left.
    fn parts(n: usize, round: &[&[usize]], twins: &[[usize; 2]]) -> Option<Vec<Vec<usize>>> {
        let mut sets = Sets::new(n);
        let round: Vec<Vec<usize>> = round.iter().map(|r| r.to_vec()).collect();
        sort_out(&mut sets, &round, twins).then(|| {
            let mut lists: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for i in 0..n {
                lists.entry(sets.root(i)).or_default().push(i);
            }
            lists.into_values().collect()
        })
    }

    /// Two tubes that share a cylinder: inner (0 its inside, 1 and 2 its ends, 3 the wall) and
    /// outer (4 the wall, 5 and 6 its ends, 7 its outside). Each wall goes with one of them.
    #[test]
    fn a_wall_two_tubes_share_goes_once_to_each() {
        let round: [&[usize]; 6] = [
            &[0, 1],
            &[0, 2],
            &[1, 3, 4, 5],
            &[2, 3, 4, 6],
            &[5, 7],
            &[6, 7],
        ];
        let parts = parts(8, &round, &[[3, 4]]).unwrap();
        assert_eq!(parts, [vec![0, 1, 2, 3], vec![4, 5, 6, 7]]);
    }

    /// A rod in a tube: the rod's ends (0 and 1) meet nothing but walls (2 the rod's, 3 the
    /// tube's) and the tube's ends (4 and 5, joined by its outside, 6), so only their place
    /// opposite the tube says that they are of one solid.
    #[test]
    fn ends_joined_by_a_shared_wall_alone_are_one_solid() {
        let round: [&[usize]; 4] = [&[0, 2, 3, 4], &[1, 2, 3, 5], &[4, 6], &[5, 6]];
        let parts = parts(7, &round, &[[2, 3]]).unwrap();
        let mut sizes: Vec<(usize, bool)> = parts
            .iter()
            .map(|p| (p.len(), p.contains(&0) && p.contains(&1)))
            .collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [(3, true), (4, false)], "{parts:?}");
    }

    /// A box (0 to 4, its side 5) beside two stacked ones: the lower (6 to 9, its top 10, its side
    /// 11) and the upper (12 to 15, its bottom 16, its side 17). The side 5 lies against both 11
    /// and 17, and only the walls between the two boxes are a pair. Each side goes to its own box.
    #[test]
    fn a_wall_against_two_smaller_ones_goes_to_its_own_solid() {
        let round: [&[usize]; 26] = [
            &[0, 1],
            &[1, 2],
            &[0, 3],
            &[1, 3],
            &[2, 3],
            &[0, 4],
            &[1, 4],
            &[2, 4],
            &[0, 5, 6, 11],
            &[2, 5, 8, 11],
            &[3, 5, 9, 11],
            &[0, 5, 12, 17],
            &[2, 5, 14, 17],
            &[4, 5, 15, 17],
            &[6, 7],
            &[7, 8],
            &[6, 9],
            &[7, 9],
            &[8, 9],
            &[12, 13],
            &[13, 14],
            &[12, 15],
            &[13, 15],
            &[14, 15],
            &[11, 10, 16, 17],
            &[6, 10, 16, 12],
        ];
        let mut round = round.to_vec();
        round.extend([&[7, 10, 16, 13][..], &[8, 10, 16, 14][..]]);
        let parts = parts(18, &round, &[[10, 16]]).unwrap();
        let boxes = [
            (0..6).collect(),
            (6..12).collect(),
            (12..18).collect::<Vec<usize>>(),
        ];
        assert_eq!(parts, boxes);
    }

    /// Four faces round one circle, as a disc and a dome on two open ends: any two fit each other,
    /// so nothing is guessed.
    #[test]
    fn faces_that_fit_more_than_one_other_are_not_guessed() {
        let round: [&[usize]; 1] = [&[0, 1, 2, 3]];
        let parts = parts(4, &round, &[]).unwrap();
        assert_eq!(parts.len(), 4, "{parts:?}");
    }

    /// Two walls with nothing round them but each other, as two copies of one closed shell: no
    /// edge says which goes with which, and nothing is guessed.
    #[test]
    fn walls_with_only_walls_round_them_stay_undecided() {
        let round: [&[usize]; 1] = [&[0, 1, 2, 3]];
        assert_eq!(parts(4, &round, &[[0, 1], [2, 3]]), None);
    }
}
