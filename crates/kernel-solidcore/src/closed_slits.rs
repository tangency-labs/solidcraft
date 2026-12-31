//! Slits of no width, closed: edges doubled on each other, or lying partly on each other, with
//! nothing between them but faces of no area.
//!
//! A file whose writer cut a groove and lost its width leaves two walls on the same place, facing
//! each other, two edges where the part has one, and slivers for the groove's floor and ends.
//! SMLib's check fails such a part (`SmFace::Test #33/#34`, `SmLoop::Test #2`), and no tolerance
//! heals it: the two edges are the same curve. Here the two become one, and the walls and slivers
//! between them go.
//!
//! Only what is closer together than the kernel tells points apart (1e-5 mm), and than the edges'
//! own tolerance, is taken as the same place: a wider groove stays, however loosely its edges are
//! held. No tolerance grows, and no surface moves:
//! corners that become one stand midway between the ones they were. [`close`] refuses, with why,
//! whatever does not come out as a boundary each edge of which joins two faces.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::brep::{self as b, Brep, Curve2};

use solidcore_record::Vec3;
use solidcraft_geom::{Aabb3, Bvh};
use solidcraft_kernel_api::op_values::SlitHeal;

use crate::body::Body;
use crate::retrim::{NewUse, cross, distance, dot, middle, most_repaired, place, sub, with_loops};
use crate::tolerance_heal::stopped;
use crate::{CheckFailure, HealFailure, KernelError, Result as KernelResult};

/// The tolerance a record gives the edges of a part the kernel makes (mm).
const FINEST: f64 = 2e-5;

/// A record with its closed slits gone.
pub(crate) struct Closed {
    pub(crate) record: Brep,
    /// For each face, the face of the record given it is.
    pub(crate) face_source: Vec<usize>,
    /// Edges that lay on another and are now one with it.
    pub(crate) joined_edges: usize,
    /// Faces removed: walls facing each other on the same place, and slivers.
    pub(crate) dropped_faces: usize,
    /// The farthest apart two corners now one were (mm).
    pub(crate) widest: f64,
}

/// `body` with its slits of no width closed ([`close`]), when SMLib's check of it then fails fewer
/// tests, no kind of test more often, and its volume (an open body's area) is the same to how much
/// there is between the walls. A slit that cannot be closed, or spoils the part, does not keep the
/// others. `None` when none is closed; with it each slit left, by where it is, and why. `own` is
/// the check of `body` where it has been run.
///
/// # Errors
/// SMLib's check stopped or broken.
pub(crate) fn heal_closed_slits(body: &Body, own: Option<&CheckFailure>) -> KernelResult<(Option<(Body, SlitHeal)>, Vec<String>)> {
    let r = body.record();
    let stop = || KernelError::Heal(HealFailure::Stopped);
    let slits = match slits(r) {
        Ok(slits) => slits,
        Err(_) if stopped() => return Err(stop()),
        Err(why) => {
            log::debug!(target: "repair", "slits of no width not looked for: {why}");
            return Ok((None, Vec::new()));
        }
    };
    if slits.is_empty() {
        return Ok((None, Vec::new()));
    }
    // known already where the check has run on this body
    let checked = if own.is_none() { crate::validation::failing_check(body)?.into_failure() } else { None };
    let Some(own) = own.or(checked.as_ref()) else { return Ok((None, Vec::new())) };
    let around: f64 = r.edges.iter().map(reach).filter(|l| l.is_finite()).sum();
    let repaired = most_repaired(slits.len(), |some| {
        let only: BTreeSet<usize> = some.iter().filter_map(|&k| slits.get(k)).flat_map(|s| s.edges.iter().copied()).collect();
        let closed = match close(r, Some(&only)) {
            Ok(Some(closed)) => closed,
            Ok(None) => return Ok(Err("no slit is left once its edges are looked at alone".to_owned())),
            Err(_) if stopped() => return Err(stop()),
            Err(why) => return Ok(Err(why)),
        };
        let widest = closed.widest.max(1e-9);
        let slack = |m: &crate::BodyMeasure| [m.area * widest, 4.0 * around * widest];
        let kept = crate::tolerance_heal::kept_if_better(body, Some(own), closed.record, "closing slits of no width", slack)?;
        Ok(kept.map(|(out, failed, check)| {
            let heal = SlitHeal {
                joined_edges: closed.joined_edges,
                dropped_faces: closed.dropped_faces,
                widest: closed.widest,
                failed,
                face_source: closed.face_source,
                check,
            };
            ((out, heal), failed[1])
        }))
    })?;
    let left = repaired.left.into_iter().filter_map(|(k, why)| Some(format!("the slit at {}: {why}", place(slits.get(k)?.at))));
    Ok((repaired.best, left.collect()))
}

/// How far apart two points of an edge of tolerance `t` may be and still be one place: what the
/// kernel holds an edge to, half the tolerance its record gives, and never more than it holds an
/// edge of a part it makes to. An edge held more loosely than that says nothing about how wide the
/// groove beside it is: a real one of 3e-4 mm with edges held to 6e-4 stays, and has its
/// tolerances tightened.
fn same_place(t: f64) -> f64 {
    0.5 * t.min(FINEST) * (1.0 + 1e-6)
}

fn root(up: &mut [usize], mut k: usize) -> usize {
    while let Some(&p) = up.get(k) {
        if p == k {
            break;
        }
        let g = up.get(p).copied().unwrap_or(p);
        if let Some(slot) = up.get_mut(k) {
            *slot = g;
        }
        k = g;
    }
    k
}

fn at<T>(list: &[T], k: usize) -> Result<&T, String> {
    list.get(k).ok_or_else(|| format!("no item {k} in the record"))
}

fn index(k: usize) -> Result<u32, String> {
    u32::try_from(k).map_err(|_| "too many items".to_string())
}

/// A bound on how far from its start an edge goes: the length of its line or arc, or of its
/// control polygon.
fn reach(e: &b::Edge) -> f64 {
    let polygon = |p: &[[f64; 3]]| p.windows(2).map(|w| if let [a, z] = w { distance(*a, *z) } else { 0.0 }).sum::<f64>();
    let span = (e.interval[1] - e.interval[0]).abs();
    match e.parameters() {
        b::Curve::Line { start, end } => distance(*start, *end) * span,
        b::Curve::Circle { radius, .. } => radius.abs() * span,
        b::Curve::Ellipse { radii, .. } => radii[0].abs().max(radii[1].abs()) * span,
        b::Curve::Polyline { points } | b::Curve::Spline { points, .. } => polygon(points),
        b::Curve::RationalSpline { homogeneous, .. } => {
            let points: Vec<[f64; 3]> = homogeneous.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]).collect();
            if homogeneous.iter().all(|h| h[3] > 0.0) { polygon(&points) } else { f64::INFINITY }
        }
        b::Curve::SurfaceIntersection { .. } => f64::INFINITY,
    }
}

/// Whether edges `p` and `q`, whose ends are the same places, run the same way (`true`) or
/// against each other (`false`), when all of one lies within `tol` of the other. `None` when that
/// is not proved: they are then two edges.
pub(crate) fn along(p: &b::Edge, q: &b::Edge, ends: ([[f64; 3]; 2], [[f64; 3]; 2]), closed: bool, tol: f64) -> Option<bool> {
    let ([p0, p1], [q0, q1]) = ends;
    let straight = |same: bool| {
        let (a, z) = if same { (q0, q1) } else { (q1, q0) };
        distance(p0, a) <= tol && distance(p1, z) <= tol
    };
    match (&p.curve, &q.curve) {
        (b::Curve::Line { .. }, b::Curve::Line { .. }) => [true, false].into_iter().find(|&s| straight(s)),
        (b::Curve::Circle { frame: f, radius: r }, b::Curve::Circle { frame: g, radius: s }) => {
            let [n, m] = [cross(f.x_axis, f.y_axis), cross(g.x_axis, g.y_axis)];
            let tilt = cross(n, m);
            let off = distance(f.origin, g.origin) + (r - s).abs() + r * dot(tilt, tilt).sqrt();
            let same = dot(n, m) > 0.0;
            if off > tol {
                return None;
            }
            if closed {
                return Some(same);
            }
            // the same circle: one arc of it, not the one that makes up the rest
            let mid = |e: &b::Edge| ExactCurve::read(e.parameters()).ok()?.point(0.5 * (e.interval[0] + e.interval[1])).map(<[f64; 3]>::from);
            (straight(same) && distance(mid(p)?, mid(q)?) <= 4.0 * tol.max(1e-9) + 1e-3 * r).then_some(same)
        }
        _ => {
            let (p, q) = (net(p)?, net(q)?);
            [true, false].into_iter().find(|&same| if same { apart_at_most(&p, &q) <= tol } else { apart_at_most(&p, &turned(&q)) <= tol })
        }
    }
}

/// A spline run the other way.
fn turned((knots, points): &Net) -> Net {
    (knots.iter().rev().map(|k| 1.0 - k).collect(), points.iter().rev().copied().collect())
}

/// A bound on how far apart two splines are at any one parameter, infinite where they have not as
/// many knots and points. One becomes the other in three steps:
/// - Its knots move. A curve moves with one knot by no more than the longest leg between two
///   control points next to each other over the knots that leg spans, times how far the knot moves.
///   A rational curve is taken with its weights as a fourth coordinate.
/// - Its weights change. With each by a share of at most `s` (beside one share common to all, which
///   changes nothing), the points' shares in the curve change by `2 s / (1 - s)` in all, each over
///   no more than the net's reach.
/// - Its points move: the curve by no more than the farthest of them.
fn apart_at_most((kp, cp): &Net, (kq, cq): &Net) -> f64 {
    let (Some(first), Some(other)) = (cp.first(), cq.first()) else { return f64::INFINITY };
    if kp.len() != kq.len() || cp.len() != cq.len() || cp.iter().chain(cq).any(|c| !(c[3] > 0.0)) {
        return f64::INFINITY;
    }
    let at = |c: &[f64; 4]| [c[0], c[1], c[2]];
    let reach = cp.iter().map(|c| distance(at(c), at(first))).fold(0.0, f64::max);
    let mut apart = cp.iter().zip(cq).map(|(a, b)| distance(at(a), at(b))).fold(0.0, f64::max);

    let share = cp.iter().zip(cq).map(|(a, b)| ((b[3] / a[3]) / (other[3] / first[3]) - 1.0).abs()).fold(0.0, f64::max);
    if share > 0.0 {
        apart += if share < 1.0 { 2.0 * share / (1.0 - share) * reach } else { f64::INFINITY };
    }

    let moved: f64 = kp.iter().zip(kq).map(|(a, b)| (a - b).abs()).sum();
    if moved > 0.0 {
        let Some(degree) = kp.len().checked_sub(cp.len() + 1) else { return f64::INFINITY };
        let least = cp.iter().map(|c| c[3]).fold(f64::INFINITY, f64::min);
        // each leg over the narrower of what it spans before and after
        let steepest = cp.windows(2).enumerate().map(|(i, w)| {
            let [a, b] = w else { return 0.0 };
            let span = |k: &[f64]| Some(k.get(i + 1 + degree)? - k.get(i + 1)?);
            let (Some(before), Some(after)) = (span(kp), span(kq)) else { return f64::INFINITY };
            let lifted = |c: &[f64; 4]| sub(at(c), at(first)).map(|x| c[3] * x);
            let leg = (distance(lifted(a), lifted(b)) + reach * (a[3] - b[3]).abs()) / least;
            let narrow = before.min(after);
            if leg == 0.0 {
                0.0
            } else if narrow > 0.0 {
                leg / narrow
            } else {
                f64::INFINITY
            }
        });
        apart += moved * steepest.fold(0.0, f64::max);
    }
    if apart.is_nan() { f64::INFINITY } else { apart }
}

/// A spline's knots on 0..1 and its control points with their weights.
type Net = (Vec<f64>, Vec<[f64; 4]>);

/// A spline edge's knots on 0..1 and its control points with their weights, when the edge is all
/// of the spline.
fn net(e: &b::Edge) -> Option<Net> {
    let (knots, points): (&[f64], Vec<[f64; 4]>) = match e.parameters() {
        b::Curve::Spline { knots, points } => (knots, points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()),
        b::Curve::RationalSpline { knots, homogeneous } => {
            let w0 = homogeneous.first()?[3];
            let points = homogeneous.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3] / w0]).collect::<Vec<_>>();
            (knots, points)
        }
        _ => return None,
    };
    let (&k0, &k1) = (knots.first()?, knots.last()?);
    if !(k1 > k0) || [k0, k1] != e.interval || points.iter().flatten().any(|x| !x.is_finite()) {
        return None;
    }
    Some((knots.iter().map(|k| (k - k0) / (k1 - k0)).collect(), points))
}

/// The two ends of an edge's own curve.
fn ends(e: &b::Edge) -> Result<[[f64; 3]; 2], String> {
    if let b::Curve::Line { start, end } = e.parameters() {
        let p = |t: f64| std::array::from_fn(|k| start[k] + t * (end[k] - start[k]));
        return Ok([p(e.interval[0]), p(e.interval[1])]);
    }
    let c = ExactCurve::read(e.parameters()).map_err(|x| x.to_string())?;
    let p = |t: f64| c.point(t).map(<[f64; 3]>::from).ok_or_else(|| "a curve has no point there".to_owned());
    Ok([p(e.interval[0])?, p(e.interval[1])?])
}

/// For a corner, by its vertex, the points of other edges cut there.
type Feet = BTreeMap<usize, Vec<[f64; 3]>>;

/// The edges of a record cut at each other's corners.
struct Cut {
    feet: Feet,
    /// The edge each edge is, or is a piece of.
    origin: Vec<usize>,
    /// An edge cut, and the edge whose corner it is cut at.
    links: Vec<[usize; 2]>,
}

/// An error in place of the next step once the work is stopped: the caller sees that it is.
fn going() -> Result<(), String> {
    if stopped() { Err("stopped".into()) } else { Ok(()) }
}

/// Straight edges cut where a corner of another straight edge that lies on them stands, so that
/// edges lying partly on each other become edges lying wholly on each other and the rest. Only
/// edges in `only` cut or are cut, and a piece of one is put in it too.
fn cut_where_partly_on(r: &mut Brep, only: &mut Vec<bool>) -> Result<Cut, String> {
    let mut cut = Cut { feet: Feet::new(), origin: (0..r.edges.len()).collect(), links: Vec::new() };
    let mut lines = Vec::new();
    let mut boxes = Vec::new();
    for (e, edge) in r.edges.iter().enumerate() {
        if !matches!(edge.curve, b::Curve::Line { .. }) || edge.nurbs.is_some() || !only.get(e).copied().unwrap_or(false) {
            continue;
        }
        let ends = ends(edge)?;
        let t = same_place(edge.tolerance);
        lines.push((e, ends, t));
        boxes.push(ends.into_iter().map(vec3).collect::<Aabb3>().inflated(t));
    }
    let near = Bvh::try_new(&boxes).map_err(|e| e.to_string())?;
    // for each edge, the corners to cut it at and how far along it they are
    let mut cuts: BTreeMap<usize, Vec<(f64, u32)>> = BTreeMap::new();
    for (k, short) in lines.iter().enumerate() {
        if k % 1024 == 0 {
            going()?;
        }
        // an edge is cut only where a corner of the other is on it
        let mut longs = BTreeSet::new();
        for p in short.1.map(vec3) {
            near.visit(
                |b| b.contains(p),
                |l| {
                    if l as usize != k && boxes.get(l as usize).is_some_and(|b| b.contains(p)) {
                        longs.insert(l as usize);
                    }
                },
            );
        }
        for l in longs {
            let long = at(&lines, l)?;
            let tol = long.2.min(short.2);
            let [a, z] = long.1;
            let d = sub(z, a);
            let len2 = dot(d, d);
            if len2 <= tol * tol {
                continue;
            }
            let foot = |x: [f64; 3]| {
                let s = dot(sub(x, a), d) / len2;
                (s, distance(x, std::array::from_fn(|i| a[i] + s * d[i])))
            };
            let [f0, f1] = short.1.map(foot);
            // both ends of the other on this one's line, over more than a point of this one
            let over = f0.0.max(f1.0).min(1.0) - f0.0.min(f1.0).max(0.0);
            if f0.1 > tol || f1.1 > tol || over * len2.sqrt() <= 4.0 * tol {
                continue;
            }
            let corners = at(&r.edges, short.0)?.vertices;
            for ((s, _), v) in [f0, f1].into_iter().zip(corners) {
                let inside = 4.0 * tol / len2.sqrt();
                if s > inside && s < 1.0 - inside {
                    cuts.entry(long.0).or_default().push((s, v));
                    cut.links.push([long.0, short.0]);
                }
            }
        }
    }
    if cuts.is_empty() {
        return Ok(cut);
    }
    let mut pieces: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (e, mut list) in cuts {
        list.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
        let edge = at(&r.edges, e)?.clone();
        let near = 4.0 * same_place(edge.tolerance) / reach(&edge);
        list.dedup_by(|p, q| (p.0 - q.0).abs() <= near);
        let [a, z] = ends(&edge)?;
        let mut from = (a, edge.vertices[0]);
        let mut made = Vec::with_capacity(list.len() + 1);
        for (s, v) in list.into_iter().chain([(1.0, edge.vertices[1])]) {
            let to: [f64; 3] = if s < 1.0 { std::array::from_fn(|i| a[i] + s * (z[i] - a[i])) } else { z };
            let piece = b::Edge {
                curve: b::Curve::Line { start: from.0, end: to },
                nurbs: None,
                interval: [0.0, 1.0],
                vertices: [from.1, v],
                tolerance: edge.tolerance,
                uses: Vec::new(),
            };
            if s < 1.0 {
                cut.feet.entry(v as usize).or_default().push(to);
            }
            from = (to, v);
            made.push(index(r.edges.len())?);
            r.edges.push(piece);
            cut.origin.push(e);
            only.push(true);
        }
        pieces.insert(index(e)?, made);
    }
    for f in 0..r.faces.len() {
        let face = at(&r.faces, f)?;
        let split = |l: &b::Loop| matches!(l, b::Loop::Edges { edges } if edges.iter().any(|u| pieces.contains_key(&u.edge)));
        if !face.loops.iter().any(split) {
            continue;
        }
        let mut loops = Vec::with_capacity(face.loops.len());
        for l in &face.loops {
            let b::Loop::Edges { edges } = l else { continue };
            let mut uses = Vec::with_capacity(edges.len());
            for u in edges {
                match pieces.get(&u.edge) {
                    None => uses.push(NewUse::kept(u)),
                    Some(list) => {
                        let mut list = list.clone();
                        if !u.forward {
                            list.reverse();
                        }
                        uses.extend(list.into_iter().map(|edge| NewUse { edge, forward: u.forward, pcurve: None }));
                    }
                }
            }
            loops.push(uses);
        }
        let made = with_loops(r, f, loops)?;
        if let Some(slot) = r.faces.get_mut(f) {
            *slot = made;
        }
    }
    Ok(cut)
}

fn vec3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The edges of a record sorted into places: which corners are one, and which edges.
struct Places {
    /// Each vertex's place, named by one of its vertices.
    corner: Vec<usize>,
    /// The points of each place that is not one point already: its vertices, and where the edges
    /// cut at them were cut.
    shared: BTreeMap<usize, Vec<[f64; 3]>>,
    /// Each edge's class, named by its first edge, and whether it runs that one's way; `None` for
    /// an edge that is all in one place.
    class: Vec<Option<(usize, bool)>>,
    /// The classes of two edges or more, with how many.
    doubled: BTreeMap<usize, usize>,
    /// The edges all in one place.
    short: Vec<bool>,
    widest: f64,
    /// Why the corners taken as one place are not, where they are too far apart.
    too_wide: Option<String>,
}

/// The corners at an open end of a slit made one place in `up`: no short edge joins them, but
/// the edges from them to a corner, or a place, they share lie on each other. `whole` are the
/// edges to look at.
fn open_mouths(r: &Brep, whole: &[bool], up: &mut [usize], within: &mut [f64]) -> Result<(), String> {
    let mut at_corner: Vec<Vec<usize>> = vec![Vec::new(); r.vertices.len()];
    for (e, edge) in r.edges.iter().enumerate().filter(|(e, _)| whole.get(*e).copied().unwrap_or(false)) {
        for v in edge.vertices {
            if let Some(list) = at_corner.get_mut(v as usize) {
                list.push(e);
            }
        }
    }
    let widest = same_place(r.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max));
    if !(widest > 0.0) {
        return Ok(());
    }
    // the corners by the cube of space they are in: only those in cubes side by side are compared
    let cube = |v: usize| Ok::<_, String>(at(&r.vertices, v)?.point.map(|x| (x / widest).floor() as i64));
    let corners: Vec<usize> = at_corner.iter().enumerate().filter(|(_, list)| !list.is_empty()).map(|(v, _)| v).collect();
    let mut cubes: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for &v in &corners {
        cubes.entry(cube(v)?).or_default().push(v);
    }
    let mut near: Vec<[usize; 2]> = Vec::new();
    for (k, &v) in corners.iter().enumerate() {
        if k % 1024 == 0 {
            going()?;
        }
        let (p, c) = (at(&r.vertices, v)?.point, cube(v)?);
        for n in 0..27 {
            let beside = [n % 3 - 1, n / 3 % 3 - 1, n / 9 - 1];
            let beside = std::array::from_fn(|k| c[k].saturating_add(beside[k]));
            for &w in cubes.get(&beside).into_iter().flatten().filter(|w| **w > v) {
                if distance(p, at(&r.vertices, w)?.point) <= widest {
                    near.push([v, w]);
                }
            }
        }
    }
    for &[v, w] in &near {
        for &e in at(&at_corner, v)? {
            for &g in at(&at_corner, w)? {
                let (p, q) = (at(&r.edges, e)?, at(&r.edges, g)?);
                let far = |edge: &b::Edge, v: usize| edge.vertices.map(|x| x as usize).into_iter().find(|x| *x != v);
                let (Some(a), Some(z)) = (far(p, v), far(q, w)) else { continue };
                let tol = same_place(p.tolerance.min(q.tolerance));
                let apart = |a: usize, b: usize| Ok::<f64, String>(distance(at(&r.vertices, a)?.point, at(&r.vertices, b)?.point));
                if e == g || apart(v, w)? > tol || apart(a, z)? > tol || along(p, q, (ends(p)?, ends(q)?), false, tol).is_none() {
                    continue;
                }
                for [x, y] in [[v, w], [a, z]] {
                    let (i, j) = (root(up, x), root(up, y));
                    if let Some(slot) = up.get_mut(i) {
                        *slot = j;
                    }
                    for x in [x, y] {
                        if let Some(t) = within.get_mut(x) {
                            *t = t.max(p.tolerance.min(q.tolerance));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// `r`'s edges in `only` sorted into places; every other edge and its corners stay as they are.
fn places(r: &Brep, feet: &Feet, only: &[bool]) -> Result<Places, String> {
    let mut up: Vec<usize> = (0..r.vertices.len()).collect();
    let mut within = vec![0.0f64; r.vertices.len()];
    let short: Vec<bool> = r.edges.iter().zip(only).map(|(e, only)| *only && reach(e) <= same_place(e.tolerance)).collect();
    let whole: Vec<bool> = short.iter().zip(only).map(|(short, only)| *only && !short).collect();
    for (e, _) in r.edges.iter().zip(&short).filter(|(_, s)| **s) {
        let [p, q] = e.vertices.map(|v| root(&mut up, v as usize));
        if let Some(slot) = up.get_mut(p) {
            *slot = q;
        }
        for v in e.vertices {
            if let Some(w) = within.get_mut(v as usize) {
                *w = w.max(e.tolerance);
            }
        }
    }
    open_mouths(r, &whole, &mut up, &mut within)?;
    let corner: Vec<usize> = (0..r.vertices.len()).map(|v| root(&mut up, v)).collect();
    let mut shared: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (v, &c) in corner.iter().enumerate() {
        shared.entry(c).or_default().push(v);
    }
    let mut widest = 0.0f64;
    let mut too_wide = None;
    for list in shared.values() {
        for (k, &v) in list.iter().enumerate() {
            for &w in list.iter().skip(k + 1) {
                let apart = distance(at(&r.vertices, v)?.point, at(&r.vertices, w)?.point);
                if apart > same_place(at(&within, v)?.min(*at(&within, w)?)) {
                    too_wide = Some(format!("a run of short edges at it is {apart:.3e} mm across, wider than their tolerance"));
                }
                widest = widest.max(apart);
            }
        }
    }
    let mut points: BTreeMap<usize, Vec<[f64; 3]>> = BTreeMap::new();
    for (c, list) in shared {
        let cut: Vec<(usize, [f64; 3])> = list.iter().flat_map(|v| feet.get(v).into_iter().flatten().map(|p| (*v, *p))).collect();
        if list.len() + cut.len() < 2 {
            continue;
        }
        let mut here = list.iter().map(|&v| at(&r.vertices, v).map(|v| v.point)).collect::<Result<Vec<_>, _>>()?;
        for (v, p) in cut {
            widest = widest.max(distance(at(&r.vertices, v)?.point, p));
            here.push(p);
        }
        points.insert(c, here);
    }
    let mut by_ends: BTreeMap<[usize; 2], Vec<usize>> = BTreeMap::new();
    let mut class: Vec<Option<(usize, bool)>> = Vec::with_capacity(r.edges.len());
    let mut doubled: BTreeMap<usize, usize> = BTreeMap::new();
    for (e, edge) in r.edges.iter().enumerate() {
        if short.get(e).copied().unwrap_or(false) {
            class.push(None);
            continue;
        }
        if !only.get(e).copied().unwrap_or(false) {
            class.push(Some((e, true)));
            continue;
        }
        let [p, q] = edge.vertices.map(|v| corner.get(v as usize).copied().unwrap_or(usize::MAX));
        let list = by_ends.entry([p.min(q), p.max(q)]).or_default();
        let mut found = None;
        if !list.is_empty() {
            let mine = ends(edge)?;
            for &first in list.iter() {
                let other = at(&r.edges, first)?;
                let tol = same_place(edge.tolerance.min(other.tolerance));
                if let Some(same) = along(other, edge, (ends(other)?, mine), p == q, tol) {
                    found = Some((first, same));
                    break;
                }
            }
        }
        match found {
            Some((first, _)) => *doubled.entry(first).or_insert(1) += 1,
            None => list.push(e),
        }
        class.push(Some(found.unwrap_or((e, true))));
    }
    Ok(Places { corner, shared: points, class, doubled, short, widest, too_wide })
}

/// A face's boundary as how often, and which way, it runs along each class of edges.
type Chain = BTreeMap<usize, i32>;

fn chain_of(face: &b::Face, places: &Places) -> Chain {
    let mut chain = Chain::new();
    for l in &face.loops {
        let b::Loop::Edges { edges } = l else { continue };
        for u in edges {
            if let Some(Some((class, same))) = places.class.get(u.edge as usize) {
                *chain.entry(*class).or_insert(0) += if u.forward == *same { 1 } else { -1 };
            }
        }
    }
    chain.retain(|_, n| *n != 0);
    chain
}

/// Whether the surfaces of two faces with an edge in common are the same place, and if so whether
/// their natural normals point the same way. Two planes whose faces share a boundary, or cylinders
/// on one axis.
fn same_surface(p: &b::Surface, q: &b::Surface, tol: f64) -> Option<bool> {
    let normal = |s: &b::Surface| match s {
        b::Surface::Plane { u_axis, v_axis, .. } => Some(cross(*u_axis, *v_axis)),
        b::Surface::PlaneThrough { origin, u_point, v_point } => Some(cross(sub(*u_point, *origin), sub(*v_point, *origin))),
        _ => None,
    };
    if let (Some(n), Some(m)) = (normal(p), normal(q)) {
        let (nn, mm, nm) = (dot(n, n), dot(m, m), dot(n, m));
        // parallel to an angle no larger than a slit over a face's width makes; how far apart
        // they are is the caller's to look at
        return (nm * nm >= nn * mm * (1.0 - 1e-6) && nn > 0.0 && mm > 0.0).then_some(nm > 0.0);
    }
    match (p, q) {
        (b::Surface::Cylinder { frame: f, radius: r }, b::Surface::Cylinder { frame: g, radius: s }) => {
            let [n, m] = [cross(f.x_axis, f.y_axis), cross(g.x_axis, g.y_axis)];
            let tilt = cross(n, m);
            let d = sub(g.origin, f.origin);
            let aside = cross(d, n);
            ((r - s).abs() <= tol && dot(aside, aside).sqrt() <= tol && dot(tilt, tilt).sqrt() <= 1e-9).then_some(true)
        }
        _ => None,
    }
}

/// Whether flat faces `f` and `g` are the same place: every corner of one is on the other's
/// plane. The walls of a groove that is closed at the bottom and open at the top are not.
fn one_plane(r: &Brep, f: usize, g: usize) -> Result<bool, String> {
    let on = |f: usize, g: usize| {
        let Some((o, n)) = (match at(&r.faces, g)?.parameters() {
            b::Surface::Plane { origin, u_axis, v_axis, .. } => Some((*origin, cross(*u_axis, *v_axis))),
            b::Surface::PlaneThrough { origin, u_point, v_point } => Some((*origin, cross(sub(*u_point, *origin), sub(*v_point, *origin)))),
            _ => None,
        }) else {
            return Ok(false);
        };
        let len = dot(n, n).sqrt();
        for l in &at(&r.faces, f)?.loops {
            let b::Loop::Edges { edges } = l else { continue };
            for u in edges {
                for v in at(&r.edges, u.edge as usize)?.vertices {
                    let far = dot(sub(at(&r.vertices, v as usize)?.point, o), n).abs() / len;
                    if far > same_place(FINEST) {
                        return Ok(false);
                    }
                }
            }
        }
        Ok::<bool, String>(true)
    };
    Ok(on(f, g)? || on(g, f)?)
}

/// Whether faces `f` and `g` are two walls facing each other on the same place: `None` when they
/// are not, and otherwise whether their surfaces' own normals point the same way.
fn facing(r: &Brep, sides: &[bool], f: usize, g: usize) -> Result<Option<bool>, String> {
    let (face, other) = (at(&r.faces, f)?, at(&r.faces, g)?);
    let Some(same) = same_surface(&face.surface, &other.surface, same_place(r.tolerance)) else { return Ok(None) };
    let faces_same_way = (at(sides, f)? == at(sides, g)?) == same;
    if faces_same_way || (is_plane(face) && !one_plane(r, f, g)?) { Ok(None) } else { Ok(Some(same)) }
}

/// The faces of `chains` along each doubled class, in pairs.
fn pairs_across(chains: &[Chain], places: &Places) -> BTreeSet<[usize; 2]> {
    let mut on: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (f, chain) in chains.iter().enumerate() {
        for class in chain.keys().filter(|c| places.doubled.contains_key(c)) {
            on.entry(*class).or_default().push(f);
        }
    }
    on.values().flat_map(|list| list.iter().enumerate().flat_map(move |(k, &f)| list.iter().skip(k + 1).map(move |&g| [f, g]))).collect()
}

/// A slit of no width: the edges it is made of, by their place in the record, and a point of it.
pub(crate) struct Slit {
    pub(crate) edges: BTreeSet<usize>,
    pub(crate) at: [f64; 3],
}

/// The slits of no width `r` has: its edges lying on each other, those partly on each other and
/// those all in one place, each lot that hangs together by a corner or by a wall on its own.
///
/// # Errors
/// What of the record could not be read.
pub(crate) fn slits(r: &Brep) -> Result<Vec<Slit>, String> {
    let whole = r;
    let mut r = r.clone();
    let mut only = vec![true; r.edges.len()];
    let cut = cut_where_partly_on(&mut r, &mut only)?;
    let places = places(&r, &cut.feet, &only)?;
    if places.doubled.is_empty() {
        return Ok(Vec::new());
    }
    let mut up: Vec<usize> = (0..whole.edges.len()).collect();
    let mut tie = |p: usize, q: usize| {
        let (i, j) = (root(&mut up, p), root(&mut up, q));
        if let Some(slot) = up.get_mut(i.max(j)) {
            *slot = i.min(j);
        }
    };
    let origin = |e: usize| at(&cut.origin, e).copied();
    for [p, q] in &cut.links {
        tie(*p, *q);
    }
    let mut part_of_one: BTreeSet<usize> = cut.links.iter().flatten().copied().collect();
    let mut doubled_edges = Vec::new();
    let mut by_corner: BTreeMap<usize, usize> = BTreeMap::new();
    for (e, edge) in r.edges.iter().enumerate() {
        let class = places.class.get(e).copied().flatten().map(|(c, _)| c).filter(|c| places.doubled.contains_key(c));
        if class.is_none() && !places.short.get(e).copied().unwrap_or(false) {
            continue;
        }
        let own = origin(e)?;
        part_of_one.insert(own);
        if let Some(c) = class {
            doubled_edges.push(own);
            tie(own, origin(c)?);
        }
        for v in edge.vertices {
            let other = *by_corner.entry(*at(&places.corner, v as usize)?).or_insert(own);
            tie(own, other);
        }
    }
    // Two walls hang together by their edges, though no corner may join those (a round slit).
    let sides = crate::surfaces::face_sides(&r);
    let chains: Vec<Chain> = r.faces.iter().map(|f| chain_of(f, &places)).collect();
    for [f, g] in pairs_across(&chains, &places) {
        if facing(&r, &sides, f, g)?.is_none() {
            continue;
        }
        let (cf, cg) = (at(&chains, f)?, at(&chains, g)?);
        let mut shared = cf.keys().filter(|c| places.doubled.contains_key(c) && cg.contains_key(c));
        if let Some(&first) = shared.next() {
            for &c in shared {
                tie(origin(first)?, origin(c)?);
            }
        }
    }
    let mut out: BTreeMap<usize, Slit> = BTreeMap::new();
    for e in doubled_edges {
        let k = root(&mut up, e);
        if let std::collections::btree_map::Entry::Vacant(slot) = out.entry(k) {
            slot.insert(Slit { edges: BTreeSet::new(), at: middle(at(&whole.edges, e)?).ok_or("a curve has no point there")? });
        }
    }
    for e in part_of_one {
        if let Some(slit) = out.get_mut(&root(&mut up, e)) {
            slit.edges.insert(e);
        }
    }
    Ok(out.into_values().collect())
}

fn is_plane(face: &b::Face) -> bool {
    matches!(face.surface, b::Surface::Plane { .. } | b::Surface::PlaneThrough { .. })
}

/// The slits of no width of `r` closed, or `None` when it has none: all of them, or those made of
/// the edges `only`, by their place in the record.
///
/// # Errors
/// Why the slits it has cannot be closed.
pub(crate) fn close(r: &Brep, only: Option<&BTreeSet<usize>>) -> Result<Option<Closed>, String> {
    let mut r = r.clone();
    let mut only: Vec<bool> = (0..r.edges.len()).map(|e| only.is_none_or(|only| only.contains(&e))).collect();
    let feet = cut_where_partly_on(&mut r, &mut only)?.feet;
    let places = places(&r, &feet, &only)?;
    if places.doubled.is_empty() {
        return Ok(None);
    }
    if let Some(why) = &places.too_wide {
        return Err(why.clone());
    }
    let mut shell_of = vec![None; r.faces.len()];
    for (s, shell) in r.shells.iter().enumerate() {
        let b::Shell::Faces { faces, .. } = shell else { continue };
        for f in faces {
            if let Some(slot) = shell_of.get_mut(f.face as usize) {
                *slot = Some(s);
            }
        }
    }
    let sides = crate::surfaces::face_sides(&r);
    let mut chains: Vec<Chain> = r.faces.iter().map(|f| chain_of(f, &places)).collect();
    let mut dropped = vec![false; r.faces.len()];
    // Slivers: flat faces whose boundary runs back along itself.
    for (f, face) in r.faces.iter().enumerate() {
        let has_loop = face.loops.iter().any(|l| matches!(l, b::Loop::Edges { .. }));
        if is_plane(face)
            && has_loop
            && at(&chains, f)?.is_empty()
            && let Some(slot) = dropped.get_mut(f)
        {
            *slot = true;
        }
    }
    // Walls on the same place, facing each other: what of them lies on each other goes.
    let pairs = pairs_across(&chains, &places);
    let mut recut: BTreeSet<usize> = BTreeSet::new();
    for [f, g] in pairs {
        if *at(&dropped, f)? || *at(&dropped, g)? {
            continue;
        }
        let (face, other) = (at(&r.faces, f)?, at(&r.faces, g)?);
        let Some(same) = facing(&r, &sides, f, g)? else { continue };
        let s = if same { 1 } else { -1 };
        let (cf, cg) = (at(&chains, f)?.clone(), at(&chains, g)?.clone());
        // on the same side of an edge they share, they lie on each other there; on opposite sides
        // they are neighbours
        if !cf.iter().any(|(c, n)| places.doubled.contains_key(c) && cg.get(c).is_some_and(|m| (m * s).signum() == n.signum())) {
            continue;
        }
        if at(&shell_of, f)? != at(&shell_of, g)? {
            return Err("its walls belong to two solids that touch there, and closing it would make them one".into());
        }
        let mut rest = cf.clone();
        for (c, m) in &cg {
            *rest.entry(*c).or_insert(0) -= m * s;
        }
        rest.retain(|_, n| *n != 0);
        // the smaller wall goes, and the larger keeps what is not across from it
        let (gone, kept, sign) = if rest.is_empty() {
            for k in [f, g] {
                if let Some(slot) = dropped.get_mut(k) {
                    *slot = true;
                }
            }
            continue;
        } else if !(is_plane(face) && is_plane(other)) {
            return Err(format!("faces {} and {} lie partly on each other and are not flat", f + 1, g + 1));
        } else if boundary_length(&r, &cg)? <= boundary_length(&r, &cf)? {
            (g, f, 1)
        } else {
            (f, g, -s)
        };
        for n in rest.values_mut() {
            *n *= sign;
        }
        if let Some(slot) = dropped.get_mut(gone) {
            *slot = true;
        }
        if let Some(slot) = chains.get_mut(kept) {
            *slot = rest;
        }
        recut.insert(kept);
    }
    join(r, &places, &chains, &dropped, &recut)
}

/// How long a chain is, by its edges' ends.
fn boundary_length(r: &Brep, chain: &Chain) -> Result<f64, String> {
    let mut sum = 0.0;
    for (&c, n) in chain {
        sum += reach(at(&r.edges, c)?) * f64::from(n.unsigned_abs());
    }
    Ok(sum)
}

/// The record with each place one corner, each class one edge, the `dropped` faces gone and the
/// others' loops run along what is left.
fn join(mut r: Brep, places: &Places, chains: &[Chain], dropped: &[bool], recut: &BTreeSet<usize>) -> Result<Option<Closed>, String> {
    // Each place's corner, midway between the ones it was.
    for (&c, list) in &places.shared {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in list {
            for (k, x) in p.iter().copied().enumerate() {
                if let (Some(l), Some(h)) = (lo.get_mut(k), hi.get_mut(k)) {
                    *l = l.min(x);
                    *h = h.max(x);
                }
            }
        }
        if let Some(v) = r.vertices.get_mut(c) {
            v.point = std::array::from_fn(|k| 0.5 * (lo[k] + hi[k]));
        }
    }
    // Edges at a joined corner end there: a straight one runs to it, another is within its
    // tolerance of it already.
    let mut moved = vec![false; r.edges.len()];
    for (e, edge) in r.edges.iter_mut().enumerate() {
        if places.class.get(e).copied().flatten().is_none() {
            continue;
        }
        let was = edge.vertices;
        let now = was.map(|v| places.corner.get(v as usize).copied().unwrap_or(v as usize));
        let touched = now.iter().any(|c| places.shared.contains_key(c));
        edge.vertices = [index(now[0])?, index(now[1])?];
        if touched && let b::Curve::Line { .. } = edge.curve {
            let [Some(a), Some(z)] = now.map(|v| r.vertices.get(v).map(|v| v.point)) else { return Err("an edge without its corner".into()) };
            edge.curve = b::Curve::Line { start: a, end: z };
            edge.nurbs = None;
            edge.interval = [0.0, 1.0];
            if let Some(slot) = moved.get_mut(e) {
                *slot = true;
            }
        }
    }
    let mut used: BTreeMap<usize, usize> = BTreeMap::new();
    for f in 0..r.faces.len() {
        if *at(dropped, f)? {
            continue;
        }
        let face = at(&r.faces, f)?;
        let touched = |u: &b::OrientedEdge| match places.class.get(u.edge as usize).copied().flatten() {
            None => true,
            Some((c, _)) => places.doubled.contains_key(&c) || moved.get(u.edge as usize).copied().unwrap_or(false),
        };
        let any = face.loops.iter().any(|l| matches!(l, b::Loop::Edges { edges } if edges.iter().any(touched)));
        if any || recut.contains(&f) {
            let made = if is_plane(face) { retraced(&r, f, at(chains, f)?, &moved)? } else { rejoined(&r, f, places, &moved)? };
            if let Some(slot) = r.faces.get_mut(f) {
                *slot = made;
            }
        }
        for l in &at(&r.faces, f)?.loops {
            let b::Loop::Edges { edges } = l else { continue };
            for u in edges {
                *used.entry(u.edge as usize).or_insert(0) += 1;
            }
        }
    }
    for c in places.doubled.keys() {
        let n = used.get(c).copied().unwrap_or(0);
        if n != 0 && n != 2 {
            return Err(format!("joining the edges lying on each other leaves {n} faces at one of them, not two"));
        }
    }
    let joined_edges = places.doubled.values().map(|n| n - 1).sum();
    let dropped_faces = dropped.iter().filter(|d| **d).count();
    // The dropped faces out of their shells, and a shell or a void they leave empty out too.
    let mut gone = vec![false; r.shells.len()];
    for (s, shell) in r.shells.iter_mut().enumerate() {
        let b::Shell::Faces { faces, .. } = shell else { continue };
        if faces.is_empty() {
            continue;
        }
        faces.retain(|f| !dropped.get(f.face as usize).copied().unwrap_or(false));
        if faces.is_empty()
            && let Some(slot) = gone.get_mut(s)
        {
            *slot = true;
        }
    }
    for region in &mut r.regions {
        region.shells.retain(|&s| !gone.get(s as usize).copied().unwrap_or(false));
    }
    let regions = r.regions.len();
    let mut first = true;
    r.regions.retain(|region| std::mem::take(&mut first) || !region.shells.is_empty());
    if r.regions.len() < regions.min(2) || dropped_faces == r.faces.len() {
        return Err("nothing but faces of no width would be left".into());
    }
    let part = r.canonical().map_err(|e| e.to_string())?;
    Ok(Some(Closed {
        record: part.brep,
        face_source: part.faces.into_iter().map(|f| f as usize).collect(),
        joined_edges,
        dropped_faces,
        widest: places.widest,
    }))
}

/// A use of class `c` of edges on face `f`, run `forward`: with its trim where a use of the very
/// edge has one already and the edge has not moved.
fn use_of(face: &b::Face, c: usize, forward: bool, moved: &[bool]) -> Result<NewUse, String> {
    let edge = index(c)?;
    let known = || {
        face.loops.iter().find_map(|l| match l {
            b::Loop::Edges { edges } => edges.iter().find(|u| u.edge == edge).map(|u| (*u.pcurve).clone()),
            b::Loop::Vertex { .. } => None,
        })
    };
    let pcurve = if moved.get(c).copied().unwrap_or(false) { None } else { known() };
    Ok(NewUse { edge, forward, pcurve })
}

/// Flat face `f` with its loops traced anew along `chain`: the outer one first.
fn retraced(r: &Brep, f: usize, chain: &Chain, moved: &[bool]) -> Result<b::Face, String> {
    let face = at(&r.faces, f)?;
    let mut from: BTreeMap<u32, (usize, bool, u32)> = BTreeMap::new();
    for (&c, &n) in chain {
        if n.abs() != 1 {
            return Err(format!("face {} would run {} times along one edge", f + 1, n.abs()));
        }
        let [a, z] = at(&r.edges, c)?.vertices;
        let (a, z) = if n > 0 { (a, z) } else { (z, a) };
        if from.insert(a, (c, n > 0, z)).is_some() {
            return Err(format!("the boundary of face {} would touch itself at a corner", f + 1));
        }
    }
    let mut loops = Vec::new();
    while let Some((&start, _)) = from.first_key_value() {
        let mut uses = Vec::new();
        let mut here = start;
        loop {
            let Some((c, forward, next)) = from.remove(&here) else {
                return Err(format!("the boundary of face {} would not close", f + 1));
            };
            uses.push(use_of(face, c, forward, moved)?);
            here = next;
            if here == start {
                break;
            }
        }
        loops.push(uses);
    }
    if loops.is_empty() {
        return Err(format!("face {} would have no boundary", f + 1));
    }
    let mut made = with_loops(r, f, loops)?;
    let mut sized = Vec::with_capacity(made.loops.len());
    for l in std::mem::take(&mut made.loops) {
        let b::Loop::Edges { edges } = &l else {
            sized.push((0.0, l));
            continue;
        };
        sized.push((enclosed(r, edges)?, l));
    }
    if sized.iter().filter(|(a, _)| *a > 0.0).count() != 1 {
        return Err(format!("face {} would fall apart", f + 1));
    }
    sized.sort_by(|p, q| q.0.total_cmp(&p.0));
    made.loops = sized.into_iter().map(|(_, l)| l).collect();
    Ok(made)
}

/// The area a loop runs round on its face's plane, by points along its trims: more than 0 when it
/// runs round it the way an outer loop does.
fn enclosed(r: &Brep, uses: &[b::OrientedEdge]) -> Result<f64, String> {
    const POINTS: u32 = 32;
    let mut sum = 0.0;
    let mut before: Option<[f64; 2]> = None;
    let mut first = None;
    for u in uses {
        let [t0, t1] = at(&r.edges, u.edge as usize)?.interval;
        let lifted = match &*u.pcurve {
            Curve2::Spline { knots, points } => b::Curve::Spline { knots: knots.clone(), points: points.iter().map(|p| [p[0], p[1], 0.0]).collect() },
            Curve2::RationalSpline { knots, homogeneous } => {
                b::Curve::RationalSpline { knots: knots.clone(), homogeneous: homogeneous.iter().map(|h| [h[0], h[1], 0.0, h[2]]).collect() }
            }
        };
        let curve = ExactCurve::read(&lifted).map_err(|e| e.to_string())?;
        for k in 0..=POINTS {
            let s = f64::from(k) / f64::from(POINTS);
            let s = if u.forward { s } else { 1.0 - s };
            let p = curve.point(t0 + s * (t1 - t0)).map(<[f64; 3]>::from).ok_or("a curve has no point there")?;
            let o = *first.get_or_insert([p[0], p[1]]);
            let p = [p[0] - o[0], p[1] - o[1]];
            if let Some(q) = before {
                sum += 0.5 * (q[0] * p[1] - q[1] * p[0]);
            }
            before = Some(p);
        }
    }
    Ok(sum)
}

/// Curved face `f` with its loops as they were, less the edges all in one place and the runs along
/// a doubled edge and straight back.
fn rejoined(r: &Brep, f: usize, places: &Places, moved: &[bool]) -> Result<b::Face, String> {
    let face = at(&r.faces, f)?;
    let mut loops = Vec::with_capacity(face.loops.len());
    for l in &face.loops {
        let b::Loop::Edges { edges } = l else { continue };
        let mut uses: Vec<(usize, bool, u32)> = Vec::with_capacity(edges.len());
        for u in edges {
            if let Some((c, same)) = places.class.get(u.edge as usize).copied().flatten() {
                uses.push((c, u.forward == same, u.edge));
            }
        }
        // a run along one edge of a class and back along another
        let back = |p: &(usize, bool, u32), q: &(usize, bool, u32)| p.0 == q.0 && p.1 != q.1 && p.2 != q.2;
        let mut kept: Vec<(usize, bool, u32)> = Vec::with_capacity(uses.len());
        for u in uses {
            if kept.last().is_some_and(|p| back(p, &u)) {
                kept.pop();
            } else {
                kept.push(u);
            }
        }
        while kept.len() > 1 && matches!((kept.first(), kept.last()), (Some(p), Some(q)) if back(p, q)) {
            kept.pop();
            kept.remove(0);
        }
        if kept.is_empty() {
            continue;
        }
        let mut out = Vec::with_capacity(kept.len());
        for (c, forward, edge) in kept {
            // a seam's two uses have a trim each: only the use's own is taken for an edge kept
            let own = (edge as usize == c && !moved.get(c).copied().unwrap_or(false))
                .then(|| edges.iter().find(|u| u.edge == edge && u.forward == forward).map(|u| (*u.pcurve).clone()))
                .flatten();
            out.push(NewUse { edge: index(c)?, forward, pcurve: own });
        }
        loops.push(out);
    }
    if loops.is_empty() {
        return Err(format!("face {} would have no boundary", f + 1));
    }
    with_loops(r, f, loops)
}
