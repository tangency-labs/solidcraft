//! A face that curves both ways laid flat onto a plane, with the stretch it takes: its triangles
//! spread out ([`spread`](crate::develop::spread::spread)), one point and one direction put where
//! the caller wants them ([`Board`]), and its edges read off as smooth curves.
//!
//! The mesh comes from the caller, one vertex per parameter pair: a full round is therefore cut
//! open at its seam. Where the face runs over a pole (a ball's, a cone's tip) the seam is joined
//! again, since such a face is a cap and opens at its rim.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust          | Upstream |
//! |---------------|----------|
//! | [`FaceMesh`]  | (none)   |
//! | [`Laid`]      | (none)   |
//! | [`lay`]       | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion.
// Every index is of a vertex checked in [`lay`], of a row as long as the loop over it, or fixed.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use std::collections::BTreeMap;

use crate::develop::edge::FlatSpan;
use crate::develop::onto::{joined, Board, Joined, Stand};
use crate::develop::spread::{disc, outlines, spread, SpreadFailure};
use crate::math::{det, Point2, Point3, Vec2, Vec3};

/// A face's triangles, each counter-clockwise seen from the side the flat is seen from.
#[derive(Clone, Copy, Debug)]
pub struct FaceMesh<'a> {
    /// The vertices, apart where their surface parameters are.
    pub points: &'a [Point3],
    /// The face's unit normal at each vertex, all to one side.
    pub normals: &'a [Vec3],
    /// The triangles, by vertex.
    pub triangles: &'a [[usize; 3]],
    /// The nodes of the edges the face may have, each node a vertex' position to the bit.
    pub edges: &'a [Vec<Point3>],
}

/// A face laid flat with stretch.
#[derive(Clone, Debug)]
pub struct Laid {
    /// The curves of each outline in turn, the longest outline first.
    pub loops: Vec<Vec<Joined>>,
    /// The flat's triangles, by corner, in the plane.
    pub triangles: Vec<[Point2; 3]>,
    /// The face's triangle, by vertex of the mesh given, that each of them is.
    pub from: Vec<[usize; 3]>,
    /// Each triangle's largest and smallest length ratio, flat over face: 1.02 is 2 % longer.
    pub stretch: Vec<[f64; 2]>,
    /// The flat's area over the face's.
    pub area: f64,
}

/// The most pieces an edge's curve is made of.
const PIECES: usize = 64;

/// The angle between a side and the face at its ends up to which the side's length on the face is told
/// from it.
const STEEP: f64 = 0.6;

/// How near two corners of a triangle are one point, over the largest distance from the origin.
const POLE: f64 = 1e-12;

/// `mesh` laid flat in the plane `board`: the point nearest `at` comes to the plane's point nearest
/// `at`, and `along` there takes the plane's +x (as [`Board::heading`]). An edge's curve runs within
/// `target` of its vertices' places.
///
/// # Errors
/// [`SpreadFailure`]; [`SpreadFailure::Direction`] for a direction square to the face.
pub fn lay(
    mesh: &FaceMesh<'_>,
    board: &Board,
    at: Point3,
    along: Option<Vec3>,
    target: f64,
) -> Result<Laid, SpreadFailure> {
    if mesh.normals.len() != mesh.points.len()
        || mesh
            .triangles
            .iter()
            .flatten()
            .any(|v| *v >= mesh.points.len())
    {
        return Err(SpreadFailure::Input);
    }
    let Welded {
        points,
        triangles,
        sides,
        from,
    } = welded(mesh);
    let places: Vec<[f64; 3]> = points.iter().map(|p| p.to_array()).collect();
    let made = spread(&sides, &triangles, &disc(&places, &triangles)?)?;
    let flat: Vec<Point2> = made.flat.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    // The point and the direction followed into the flat.
    let near = nearest(&points, &triangles, at).ok_or(SpreadFailure::Input)?;
    let corners = |t: &[usize; 3]| t.map(|v| points.get(v).copied().unwrap_or(Vec3::ZERO));
    let images = |t: &[usize; 3]| t.map(|v| flat.get(v).copied().unwrap_or(Vec2::ZERO));
    let (t, part) = near;
    let (p, q) = (corners(t), images(t));
    let normal = (p[1] - p[0]).cross(p[2] - p[0]);
    let (way, heading) = board
        .heading(normal, along)
        .map_err(|_| SpreadFailure::Direction)?;
    let direction = {
        // `way`'s part in the triangle's plane by its sides, and the same of the flat's sides.
        let (e, f) = (p[1] - p[0], p[2] - p[0]);
        let n = normal.dot(normal);
        let (a, b) = (way.cross(f).dot(normal) / n, e.cross(way).dot(normal) / n);
        (q[1] - q[0]) * a + (q[2] - q[0]) * b
    };
    let length = direction.length();
    if !(length > 0.0 && length.is_finite()) {
        return Err(SpreadFailure::Direction);
    }
    let stand = Stand {
        point: q[0] * part[0] + q[1] * part[1] + q[2] * part[2],
        direction: direction * (1.0 / length),
    };
    let motion = stand.laid_at(false, board.foot(at), heading);
    let flat: Vec<Point2> = flat.iter().map(|p| motion.point(*p)).collect();

    let mut loops = outlines(points.len(), &triangles).ok_or(SpreadFailure::NoOutline)?;
    let long = |l: &Vec<usize>| -> f64 {
        let next = l.iter().cycle().skip(1);
        l.iter()
            .zip(next)
            .filter_map(|(a, b)| Some((*points.get(*a)? - *points.get(*b)?).length()))
            .sum()
    };
    loops.sort_by(|a, b| long(b).total_cmp(&long(a)));
    let owner = owners(mesh.edges);
    let loops = loops
        .iter()
        .map(|l| {
            runs(l, &points, &owner)
                .iter()
                .map(|run| {
                    curve(
                        &run.iter()
                            .filter_map(|v| flat.get(*v).copied())
                            .collect::<Vec<_>>(),
                        target,
                    )
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(SpreadFailure::Input)?;
    let images = |t: &[usize; 3]| t.map(|v| flat.get(v).copied().unwrap_or(Vec2::ZERO));
    Ok(Laid {
        loops,
        triangles: triangles.iter().map(images).collect(),
        from,
        stretch: made.stretch,
        area: made.area,
    })
}

/// A position to the bit, -0 as 0.
fn bits(p: Point3) -> [u64; 3] {
    p.to_array().map(|x| (x + 0.0).to_bits())
}

/// The root of `v`, with its path halved.
fn root(up: &mut [usize], mut v: usize) -> usize {
    while let Some(&next) = up.get(v).filter(|n| **n != v) {
        let over = up.get(next).copied().unwrap_or(next);
        if let Some(own) = up.get_mut(v) {
            *own = over;
        }
        v = over;
    }
    v
}

/// A mesh with vertices joined ([`welded`]).
#[derive(Default)]
struct Welded {
    points: Vec<Point3>,
    triangles: Vec<[usize; 3]>,
    /// Each triangle's side lengths on the face.
    sides: Vec<[f64; 3]>,
    /// Each triangle by the vertices it had.
    from: Vec<[usize; 3]>,
}

/// The side lengths of a triangle on the curved face it stands for, from the first corner to the
/// second and on round: of the flat triangle as near the face's piece as one goes, so that a fine
/// mesh is not needed for the flat to have the face's size.
fn on_face(p: [Point3; 3], n: [Vec3; 3]) -> [f64; 3] {
    let side = |a: usize, b: usize| {
        let d = p[b] - p[a];
        let chord = d.length();
        // How steeply the face leaves the chord at each end; of the cubic with these slopes, the
        // length beyond the chord. A corner without one normal (a sharp tip) keeps the chord.
        let slope = |n: Vec3| det::asin((d.dot(n) / chord).clamp(-1.0, 1.0));
        let (s, t) = (slope(n[a]), slope(n[b]));
        if s.abs() < STEEP && t.abs() < STEEP {
            chord * (1.0 + (2.0 * (s * s + t * t) - s * t) / 30.0)
        } else {
            chord
        }
    };
    let sides = [side(0, 1), side(1, 2), side(2, 0)];
    // A piece curved both ways has more area (a saddle less) than the flat triangle of its sides:
    // by its Gaussian curvature, the area its normals span over its own, times the sides' squares
    // over 24.
    let own = (p[1] - p[0]).cross(p[2] - p[0]);
    let curvature = (n[1] - n[0]).cross(n[2] - n[0]).dot(own) / own.dot(own);
    let more = curvature * sides.iter().map(|s| s * s).sum::<f64>() / 48.0;
    if more.abs() < STEEP * STEEP / 8.0 {
        sides.map(|s| s * (1.0 + more))
    } else {
        sides
    }
}

/// The mesh with the vertices of a pole as one (a mesher may give every triangle there its own), and
/// then, where it has a pole, its seam joined unless that closes it; only the vertices its triangles
/// use.
fn welded(mesh: &FaceMesh<'_>) -> Welded {
    let place = |v: usize| mesh.points.get(v).copied().map(bits);
    // Two nodes of a pole stand apart by no more than the rounding of their places.
    let reach = POLE * mesh.points.iter().map(|p| p.length()).fold(0.0, f64::max);
    let one = |a: usize, b: usize| match (mesh.points.get(a), mesh.points.get(b)) {
        (Some(p), Some(q)) => (*p - *q).length() <= reach,
        _ => false,
    };
    let mut near = vec![Vec::new(); mesh.points.len()];
    for t in mesh.triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            near[a].push(b);
            near[b].push(a);
        }
    }
    let mut up: Vec<usize> = (0..mesh.points.len()).collect();
    let mut pole = false;
    // Two neighbours of one vertex at one place are nodes of a pole; a seam's two sides have none in
    // common, a round apart as they are.
    for (a, b) in near.iter().flat_map(|n| {
        n.iter()
            .enumerate()
            .flat_map(move |(i, a)| n.iter().skip(i + 1).map(move |b| (*a, *b)))
    }) {
        if a != b && one(a, b) {
            pole = true;
            let (a, b) = (root(&mut up, a), root(&mut up, b));
            up[a] = b;
        }
    }
    let cut = joined_by(mesh, &mut up.clone());
    if !pole {
        return cut;
    }
    let mut first = BTreeMap::new();
    for v in 0..mesh.points.len() {
        let one = *first.entry(place(v)).or_insert(v);
        let (a, b) = (root(&mut up, v), root(&mut up, one));
        if let Some(own) = up.get_mut(a) {
            *own = b;
        }
    }
    let whole = joined_by(mesh, &mut up);
    if outlines(whole.points.len(), &whole.triangles).is_some() {
        whole
    } else {
        cut
    }
}

/// The mesh with every vertex as its root in `up`, triangles that lose a side left out.
fn joined_by(mesh: &FaceMesh<'_>, up: &mut [usize]) -> Welded {
    let mut number = BTreeMap::new();
    let mut made = Welded::default();
    for t in mesh.triangles {
        let r = t.map(|v| root(up, v));
        if r[0] == r[1] || r[1] == r[2] || r[2] == r[0] {
            continue;
        }
        made.from.push(*t);
        made.sides.push(on_face(
            t.map(|v| mesh.points[v]),
            t.map(|v| mesh.normals[v]),
        ));
        made.triangles.push(r.map(|v| {
            *number.entry(v).or_insert_with(|| {
                made.points
                    .push(mesh.points.get(v).copied().unwrap_or(Vec3::ZERO));
                made.points.len() - 1
            })
        }));
    }
    made
}

/// The triangle nearest `at` and the parts of its corners in its point nearest `at`.
fn nearest<'a>(
    points: &[Point3],
    triangles: &'a [[usize; 3]],
    at: Point3,
) -> Option<(&'a [usize; 3], [f64; 3])> {
    let mut best: Option<(f64, &[usize; 3], [f64; 3])> = None;
    for t in triangles {
        let (a, b, c) = (*points.get(t[0])?, *points.get(t[1])?, *points.get(t[2])?);
        let part = foot(a, b, c, at);
        let d = (a * part[0] + b * part[1] + c * part[2] - at).length();
        if best.is_none_or(|(least, _, _)| d < least) {
            best = Some((d, t, part));
        }
    }
    best.map(|(_, t, part)| (t, part))
}

/// The parts of the corners in the point of the triangle `a`, `b`, `c` nearest `p`.
fn foot(a: Point3, b: Point3, c: Point3, p: Point3) -> [f64; 3] {
    let n = (b - a).cross(c - a);
    let nn = n.dot(n);
    let part = [
        (b - p).cross(c - p).dot(n) / nn,
        (c - p).cross(a - p).dot(n) / nn,
        (a - p).cross(b - p).dot(n) / nn,
    ];
    if part.iter().all(|x| *x >= 0.0) {
        return part;
    }
    // Outside: on the nearest side.
    let side = |a: Point3, b: Point3| {
        let e = b - a;
        let k = ((p - a).dot(e) / e.dot(e)).clamp(0.0, 1.0);
        ((a + e * k - p).length(), k)
    };
    let ((ab, k), (bc, l), (ca, m)) = (side(a, b), side(b, c), side(c, a));
    if ab <= bc && ab <= ca {
        [1.0 - k, k, 0.0]
    } else if bc <= ca {
        [0.0, 1.0 - l, l]
    } else {
        [m, 0.0, 1.0 - m]
    }
}

/// Which edge each pair of neighbouring nodes belongs to, either way round.
fn owners(edges: &[Vec<Point3>]) -> BTreeMap<[[u64; 3]; 2], usize> {
    let mut of = BTreeMap::new();
    for (i, e) in edges.iter().enumerate() {
        for (a, b) in e.iter().zip(e.iter().skip(1)) {
            let (a, b) = (bits(*a), bits(*b));
            of.insert([a, b], i);
            of.insert([b, a], i);
        }
    }
    of
}

/// An outline as the runs of its edges, each from its first vertex to its last. An edge that comes
/// back along itself (a slit's two sides) is parted where it turns.
fn runs(l: &[usize], points: &[Point3], owner: &BTreeMap<[[u64; 3]; 2], usize>) -> Vec<Vec<usize>> {
    let at = |v: usize| points.get(v).copied().map(bits);
    let n = l.len();
    let vertex = |i: usize| l.get(i % n.max(1)).copied().unwrap_or(0);
    let of =
        |i: usize| -> Option<usize> { owner.get(&[at(vertex(i))?, at(vertex(i + 1))?]).copied() };
    // Vertex i parts the runs where the sides before and after it are of two edges, or are one.
    let parts = |i: usize| {
        of(i + n - 1) != of(i) || of(i).is_none() || at(vertex(i + n - 1)) == at(vertex(i + 1))
    };
    let Some(start) = (0..n).find(|i| parts(*i)) else {
        // One closed edge: from its own end, wherever that is on the loop.
        let mut whole: Vec<usize> = l.to_vec();
        whole.extend(l.first());
        return vec![whole];
    };
    let mut out: Vec<Vec<usize>> = Vec::new();
    for i in start..start + n {
        if i == start || parts(i) {
            out.push(vec![vertex(i)]);
        }
        if let Some(run) = out.last_mut() {
            run.push(vertex(i + 1));
        }
    }
    out
}

/// The smooth curve through some of `through`, in order, that passes within `target` of the others:
/// a line where that does, else a cubic spline of the fewest pieces of 2, 4, 8 and so on.
fn curve(through: &[Point2], target: f64) -> Option<Joined> {
    let mut t = vec![0.0];
    for (a, b) in through.iter().zip(through.iter().skip(1)) {
        t.push(t.last()? + (*b - *a).length());
    }
    let last = through.len().checked_sub(1).filter(|n| *n > 0)?;
    if !(*t.last()? > 0.0) {
        return None;
    }
    let closed = through.first() == through.last();
    let mut pieces = if closed { 4 } else { 1 };
    loop {
        let n = pieces.min(last);
        let picked: Vec<usize> = (0..=n).map(|i| i * last / n).collect();
        let nodes: Vec<(f64, Point2)> = picked
            .iter()
            .filter_map(|i| Some((*t.get(*i)?, *through.get(*i)?)))
            .collect();
        let spans = smooth(&nodes, closed, target)?;
        let near = spans
            .iter()
            .zip(picked.iter().zip(picked.iter().skip(1)))
            .all(|(s, (a, b))| {
                (*a..=*b).all(|i| match (t.get(i), through.get(i)) {
                    (Some(t), Some(p)) => (on(s, *t) - *p).length() <= target,
                    _ => false,
                })
            });
        if near || n == last || n >= PIECES {
            return joined(&spans, target);
        }
        pieces *= 2;
    }
}

/// The span's point at `t`.
fn on(s: &FlatSpan, t: f64) -> Point2 {
    let h = s.t[1] - s.t[0];
    let x = (t - s.t[0]) / h;
    let y = 1.0 - x;
    let (q, r) = (s.p[0] + s.d[0] * (h / 3.0), s.p[1] - s.d[1] * (h / 3.0));
    s.p[0] * (y * y * y) + q * (3.0 * x * y * y) + r * (3.0 * x * x * y) + s.p[1] * (x * x * x)
}

/// The cubic spline with continuous curvature through `nodes`; at its ends it keeps the third
/// derivative of the span beside them, or closes on itself as smoothly where `closed`.
fn smooth(nodes: &[(f64, Point2)], closed: bool, target: f64) -> Option<Vec<FlatSpan>> {
    let n = nodes.len().checked_sub(1)?;
    let (h, slope): (Vec<f64>, Vec<Vec2>) = nodes
        .iter()
        .zip(nodes.iter().skip(1))
        .map(|((s, p), (t, q))| (t - s, (*q - *p) * (1.0 / (t - s))))
        .unzip();
    if h.iter().any(|h| !(*h > 0.0)) {
        return None;
    }
    let rates = match n {
        0 => return None,
        1 => vec![slope[0]; 2],
        2 if !closed => {
            // The parabola through three points.
            let mid = (slope[0] * h[1] + slope[1] * h[0]) * (1.0 / (h[0] + h[1]));
            vec![slope[0] * 2.0 - mid, mid, slope[1] * 2.0 - mid]
        }
        _ => {
            // The rates m: h1 m0 + 2 (h0 + h1) m1 + h0 m2 = 3 (h1 s0 + h0 s1) at each inner node,
            // by Gauss-Seidel: the diagonal outweighs the rest two to one, so 60 rounds settle it.
            let mut m: Vec<Vec2> = (0..=n).map(|i| slope[i.min(n - 1)]).collect();
            for _ in 0..60 {
                for i in 0..=n {
                    let inner = |before: usize, after: usize, prev: Vec2, next: Vec2| {
                        let (a, b) = (h[before], h[after]);
                        ((slope[before] * b + slope[after] * a) * 3.0 - prev * b - next * a)
                            * (0.5 / (a + b))
                    };
                    m[i] = if i > 0 && i < n {
                        inner(i - 1, i, m[i - 1], m[i + 1])
                    } else if closed {
                        inner(n - 1, 0, m[n - 1], m[1])
                    } else if i == 0 {
                        end([h[0], h[1]], [slope[0], slope[1]], m[1])
                    } else {
                        end([h[n - 1], h[n - 2]], [slope[n - 1], slope[n - 2]], m[n - 1])
                    };
                }
            }
            m
        }
    };
    Some(
        (0..n)
            .map(|i| FlatSpan {
                t: [nodes[i].0, nodes[i + 1].0],
                p: [nodes[i].1, nodes[i + 1].1],
                d: [rates[i], rates[i + 1]],
                bound: target,
            })
            .collect(),
    )
}

/// The rate at an end from the first two spans' lengths and slopes and the rate between them: that of
/// the cubic with the same third derivative on both.
fn end(h: [f64; 2], s: [Vec2; 2], between: Vec2) -> Vec2 {
    // Not-a-knot: h1 m0 + (h0 + h1) m1 = ((2 (h0 + h1) + h0) h1 s0 + h0^2 s1) / (h0 + h1).
    let w = h[0] + h[1];
    ((s[0] * ((2.0 * w + h[0]) * h[1]) + s[1] * (h[0] * h[0])) * (1.0 / w) - between * w)
        * (1.0 / h[1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    const BOARD: Board = Board {
        origin: Vec3::ZERO,
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 1.0, 0.0),
    };

    struct Made {
        points: Vec<Point3>,
        normals: Vec<Vec3>,
        triangles: Vec<[usize; 3]>,
        edges: Vec<Vec<Point3>>,
    }

    /// `f`, a place and the normal there, over n by m cells of the unit square, its four sides as edges.
    fn grid(n: usize, m: usize, f: impl Fn(f64, f64) -> [Vec3; 2]) -> Made {
        let at = |i: usize, j: usize| f(i as f64 / n as f64, j as f64 / m as f64);
        let (points, normals) = (0..=m)
            .flat_map(|j| (0..=n).map(move |i| (i, j)))
            .map(|(i, j)| at(i, j).into())
            .unzip();
        let v = |i: usize, j: usize| j * (n + 1) + i;
        let triangles = (0..m)
            .flat_map(|j| (0..n).map(move |i| (i, j)))
            .flat_map(|(i, j)| {
                [
                    [v(i, j), v(i + 1, j), v(i + 1, j + 1)],
                    [v(i, j), v(i + 1, j + 1), v(i, j + 1)],
                ]
            })
            .collect();
        let edges = vec![
            (0..=n).map(|i| at(i, 0)[0]).collect(),
            (0..=n).map(|i| at(i, m)[0]).collect(),
            (0..=m).map(|j| at(0, j)[0]).collect(),
            (0..=m).map(|j| at(n, j)[0]).collect(),
        ];
        Made {
            points,
            normals,
            triangles,
            edges,
        }
    }

    fn laid(m: &Made, at: Point3, along: Vec3) -> Laid {
        let mesh = FaceMesh {
            points: &m.points,
            normals: &m.normals,
            triangles: &m.triangles,
            edges: &m.edges,
        };
        lay(&mesh, &BOARD, at, Some(along), 1e-3).unwrap()
    }

    fn range(l: &Laid) -> [f64; 2] {
        l.stretch.iter().fold([f64::INFINITY, 0.0], |[lo, hi], s| {
            [lo.min(s[1]), hi.max(s[0])]
        })
    }

    /// Round a ball of radius 10 at (0, 0, 30) from height angle `v0` to `v1`; a pole is one position.
    fn ball(n: usize, m: usize, v0: f64, v1: f64) -> Made {
        grid(n, m, |u, v| {
            let (s, c) = det::sin_cos(if u == 1.0 { 0.0 } else { u * TAU });
            let v = v0 + (v1 - v0) * v;
            let (sv, cv) = if v == 0.5 * PI {
                (1.0, 0.0)
            } else {
                det::sin_cos(v)
            };
            let out = Vec3::new(cv * c + 0.0, cv * s + 0.0, sv);
            [Vec3::new(0.0, 0.0, 30.0) + out * 10.0, out]
        })
    }

    #[test]
    fn a_round_pipe_opens_at_its_seam_to_its_rectangle() {
        let m = grid(96, 20, |u, v| {
            let (s, c) = det::sin_cos(if u == 1.0 { 0.0 } else { u * TAU });
            [
                Vec3::new(10.0 * c, 10.0 * s, 40.0 * v),
                Vec3::new(c, s, 0.0),
            ]
        });
        let l = laid(&m, Vec3::new(-10.0, 0.0, 20.0), Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(l.loops.len(), 1);
        assert_eq!(l.loops[0].len(), 4, "{:?}", l.loops);
        let [lo, hi] = range(&l);
        assert!(lo > 0.9999 && hi < 1.0001, "{lo} {hi}");
        // The point keeps its foot, (-10, 0), and the axis runs along x: 40 by the round itself, not
        // the polygon's.
        let round = 10.0 * TAU;
        let ends: Vec<Point2> = l.loops[0]
            .iter()
            .map(|c| match c {
                Joined::Line(crate::prism::profile::Seg2::Line { a, .. }) => *a,
                other => panic!("not a line: {other:?}"),
            })
            .collect();
        for x in [-30.0, 10.0] {
            for y in [-0.5 * round, 0.5 * round] {
                assert!(
                    ends.iter().any(|p| (*p - Vec2::new(x, y)).length() < 1e-2),
                    "{x} {y} of {ends:?}"
                );
            }
        }
    }

    #[test]
    fn a_dome_opens_at_its_rim_not_along_its_seam() {
        let l = laid(
            &ball(48, 12, PI / 4.0, PI / 2.0),
            Vec3::new(0.0, 0.0, 40.0),
            Vec3::new(1.0, 0.0, 0.0),
        );
        assert_eq!((l.loops.len(), l.loops[0].len()), (1, 1));
        let Joined::Spline(crate::eval::Curve2::Spline { points, .. }) = &l.loops[0][0] else {
            panic!("not a spline");
        };
        assert_eq!(points.first(), points.last());
        // A round cap spreads to a disc about the point, its rim between its own length's radius and
        // its meridian's.
        let r = l
            .triangles
            .iter()
            .flatten()
            .map(|p| p.length())
            .fold(0.0, f64::max);
        assert!(r > 10.0 * det::sin(PI / 4.0) && r < 10.0 * PI / 4.0, "{r}");
        let rim = Vec2::new(points[0][0], points[0][1]).length();
        assert!((rim - r).abs() < 0.02, "{rim} {r}");
        let [lo, hi] = range(&l);
        assert!(lo > 0.9 && lo < 0.99 && hi > 1.02 && hi < 1.2, "{lo} {hi}");
    }

    /// The same dome with a node of its own at the pole for every triangle there, none sharing a side.
    #[test]
    fn a_poles_nodes_are_one_however_the_mesh_has_them() {
        let m = ball(48, 12, PI / 4.0, PI / 2.0);
        let top = 12 * 49;
        let mut apart = Made {
            points: m.points.clone(),
            normals: m.normals.clone(),
            triangles: Vec::new(),
            edges: m.edges.clone(),
        };
        for t in &m.triangles {
            if t.iter().filter(|v| **v >= top).count() == 1 {
                let own = apart.points.len();
                apart.points.push(Vec3::new(0.0, 0.0, 40.0));
                apart.normals.push(Vec3::new(0.0, 0.0, 1.0));
                apart
                    .triangles
                    .push(t.map(|v| if v >= top { own } else { v }));
            } else if t.iter().all(|v| *v < top) {
                apart.triangles.push(*t);
            }
        }
        let l = laid(&apart, Vec3::new(0.0, 0.0, 40.0), Vec3::new(1.0, 0.0, 0.0));
        assert_eq!((l.loops.len(), l.loops[0].len()), (1, 1));
        // Each piece of the flat is a triangle of the mesh as it was given.
        assert_eq!(l.from.len(), l.triangles.len());
        assert!(l.from.iter().all(|t| apart.triangles.contains(t)));
    }

    #[test]
    fn a_band_of_a_ball_and_a_whole_ball_open_at_the_seam() {
        let band = laid(
            &ball(48, 8, -0.3, 0.3),
            Vec3::new(-10.0, 0.0, 30.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        assert_eq!((band.loops.len(), band.loops[0].len()), (1, 4));
        let whole = laid(
            &ball(32, 16, -0.5 * PI, 0.5 * PI),
            Vec3::new(-10.0, 0.0, 30.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        assert_eq!((whole.loops.len(), whole.loops[0].len()), (1, 2));
    }

    /// The triangles of a coarse mesh stand for the face's own lengths and area, not for their own: a
    /// whole ball of 24 by 12 cells, which has no rim, has its area far nearer than by its flat
    /// triangles, a saddle too.
    #[test]
    fn a_coarse_mesh_has_the_faces_size() {
        let area = |m: &Made, own: bool| -> f64 {
            m.triangles
                .iter()
                .map(|t| {
                    let p = t.map(|v| m.points[v]);
                    let [a, b, c] = if own {
                        on_face(p, t.map(|v| m.normals[v]))
                    } else {
                        [p[1] - p[0], p[2] - p[1], p[0] - p[2]].map(|s| s.length())
                    };
                    let half = 0.5 * (a + b + c);
                    (half * (half - a) * (half - b) * (half - c)).sqrt()
                })
                .sum()
        };
        let whole = 4.0 * PI * 100.0;
        let round = ball(24, 12, -0.5 * PI, 0.5 * PI);
        let (told, flat) = (area(&round, true), area(&round, false));
        assert!((told / whole - 1.0).abs() < 2e-4, "{told} {whole}");
        assert!(flat / whole < 0.99, "{flat} {whole}");
        // z = x y over the unit square, against the same in 200 by 200 cells.
        let saddle = |n: usize| {
            grid(n, n, |x, y| {
                let out = Vec3::new(-y, -x, 1.0);
                [Vec3::new(x, y, x * y), out * (1.0 / out.length())]
            })
        };
        let whole = area(&saddle(200), false);
        let (told, flat) = (area(&saddle(4), true), area(&saddle(4), false));
        assert!(
            (told / whole - 1.0).abs() < 0.2 * (flat / whole - 1.0).abs(),
            "{told} {flat} {whole}"
        );
    }

    #[test]
    fn a_direction_square_to_the_face_is_refused() {
        let m = ball(48, 12, PI / 4.0, PI / 2.0);
        let mesh = FaceMesh {
            points: &m.points,
            normals: &m.normals,
            triangles: &m.triangles,
            edges: &m.edges,
        };
        let flat = Made {
            points: vec![
                Vec3::ZERO,
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            normals: vec![Vec3::new(0.0, 0.0, 1.0); 3],
            triangles: vec![[0, 1, 2]],
            edges: Vec::new(),
        };
        let one = FaceMesh {
            points: &flat.points,
            normals: &flat.normals,
            triangles: &flat.triangles,
            edges: &flat.edges,
        };
        assert_eq!(
            lay(
                &one,
                &BOARD,
                Vec3::ZERO,
                Some(Vec3::new(0.0, 0.0, 1.0)),
                1e-3
            )
            .unwrap_err(),
            SpreadFailure::Direction
        );
        assert!(lay(&mesh, &BOARD, Vec3::ZERO, None, 1e-3).is_ok());
    }
}
