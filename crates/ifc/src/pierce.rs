//! Openings taken out of straight extrusions here, without a CAD kernel:
//! a wall with its doorways and window holes, a slab with its shafts.
//!
//! Only the plain cases are worked out, and they are most of what a
//! building has: a box with boxes right through it along one of its axes
//! (whatever is left is a prism along that axis), and any straight
//! extrusion with holes right through it along its own sweep. Anything
//! else is left to the CAD's solids and cuts.

use std::collections::HashMap;

use crate::faceted_exchange::geometry::signed_area as area;
use crate::geometry::{Extrusion, Placement};

type V3 = [f64; 3];
type V2 = [f64; 2];

/// Numeric coincidence tolerance in millimetres, not a minimum material thickness.
const SLACK: f64 = 1e-6;
/// How far an opening may lie off the box or the hole it is cut as (mm): the import's
/// positional tolerance, the one corners are welded within. One turned further is no plain case.
const ALIGNED: f64 = 1e-3;
const MAX_GRID_WORK: usize = 1_000_000;
const WORK_LIMIT: &str = "opening grid work limit exceeded";
/// Pairs of edges compared to see that the holes of an extrusion lie inside it and apart: many
/// round shafts through one slab are within it, outlines of many thousand corners each are not.
const MAX_CONTAINMENT_WORK: usize = 50_000_000;
const CONTAINMENT_LIMIT: &str = "opening outline comparison limit exceeded";

struct Work<'a> {
    left: usize,
    watch: &'a dyn crate::watch::Watch,
}

impl Work<'_> {
    fn spend(&mut self, count: usize) -> Result<(), &'static str> {
        if self.watch.cancelled() {
            return Err(crate::watch::CANCELLED);
        }
        self.left = match self.left.checked_sub(count) {
            Some(left) => left,
            None => {
                self.left = 0;
                return Err(WORK_LIMIT);
            }
        };
        Ok(())
    }
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: V3) -> Option<V3> {
    let length = dot(a, a).sqrt();
    (length > 1e-9).then(|| [a[0] / length, a[1] / length, a[2] / length])
}

fn parallel(a: V3, b: V3) -> bool {
    dot(a, b).abs() > 0.9999
}

/// A box in the world: a corner, three unit axes at right angles
/// (right-handed) and its size along each.
struct Block {
    origin: V3,
    axes: [V3; 3],
    size: [f64; 3],
}

/// The sweep of a straight extrusion as a unit vector in the world.
fn sweep(solid: &Extrusion) -> Option<V3> {
    let down = solid.is_straight()?;
    let z = unit(solid.placement.z_axis)?;
    Some(if down { [-z[0], -z[1], -z[2]] } else { z })
}

/// The box that a straight extrusion of a rectangle is.
fn block(solid: &Extrusion) -> Option<Block> {
    let w = sweep(solid)?;
    if solid.profile.len() != 4 || !solid.holes.is_empty() || !(solid.depth_mm > 0.0) {
        return None;
    }
    let corner = |k: usize| solid.placement.transform_point([solid.profile[k][0], solid.profile[k][1], 0.0]);
    let (a, edge1, edge2) = (corner(0), sub(corner(1), corner(0)), sub(corner(3), corner(0)));
    let (l1, l2) = (dot(edge1, edge1).sqrt(), dot(edge2, edge2).sqrt());
    let (u, v) = (unit(edge1)?, unit(edge2)?);
    // Its corners at right angles, the third where the two edges put it.
    let third = sub(sub(corner(2), a), [edge1[0] + edge2[0], edge1[1] + edge2[1], edge1[2] + edge2[2]]);
    if dot(u, v).abs() > 1e-4 || dot(third, third).sqrt() > 1e-3 * (l1 + l2) {
        return None;
    }
    Some(if dot(cross(u, v), w) > 0.0 {
        Block { origin: a, axes: [u, v, w], size: [l1, l2, solid.depth_mm] }
    } else {
        Block { origin: a, axes: [v, u, w], size: [l2, l1, solid.depth_mm] }
    })
}

impl Block {
    /// Where another box lies along this one's axes, lowest and highest,
    /// if the two are turned the same way: each of its edges along one of
    /// this box's axes, over its whole length within [`ALIGNED`], so that
    /// the span is the box itself and not one around it.
    fn span_of(&self, other: &Block) -> Option<([f64; 3], [f64; 3])> {
        if !other.axes.iter().all(|axis| self.axes.iter().any(|own| parallel(*own, *axis))) {
            return None;
        }
        let turned = other.axes.iter().zip(other.size).any(|(axis, size)| {
            let mut along = self.axes.map(|own| (dot(*axis, own) * size).abs());
            along.sort_by(f64::total_cmp);
            along[0].hypot(along[1]) > ALIGNED
        });
        if turned {
            return None;
        }
        let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for corner in 0..8 {
            let mut point = other.origin;
            for (k, axis) in other.axes.iter().enumerate() {
                if corner >> k & 1 == 1 {
                    point = [point[0] + axis[0] * other.size[k], point[1] + axis[1] * other.size[k], point[2] + axis[2] * other.size[k]];
                }
            }
            let from = sub(point, self.origin);
            for k in 0..3 {
                let at = dot(from, self.axes[k]);
                (low[k], high[k]) = (low[k].min(at), high[k].max(at));
            }
        }
        Some((low, high))
    }
}

fn inside(ring: &[V2], p: V2) -> bool {
    let mut odd = false;
    for k in 0..ring.len() {
        let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            odd = !odd;
        }
    }
    odd
}

/// What is left of the rectangle `size` with rectangles taken out of it:
/// each piece's outline, counter-clockwise, with the holes in it. `None`
/// where pieces or holes meet at a single point, which no extrusion says.
fn remains(size: V2, taken: &[(V2, V2)], work: &mut Work) -> Option<Vec<(Vec<V2>, Vec<Vec<V2>>)>> {
    work.spend(taken.len()).ok()?;
    // The lines the rectangles' sides lie on cut the whole into cells.
    let lines = |axis: usize| {
        let mut all = vec![0.0, size[axis]];
        for (low, high) in taken {
            all.extend([low[axis].clamp(0.0, size[axis]), high[axis].clamp(0.0, size[axis])]);
        }
        all.sort_by(f64::total_cmp);
        all.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        all
    };
    let (xs, ys) = (lines(0), lines(1));
    let (nx, ny) = (xs.len() - 1, ys.len() - 1);
    let cells = nx.checked_mul(ny)?;
    work.spend(cells.checked_mul(taken.len().checked_add(8)?)?).ok()?;
    let mut solid = vec![false; cells];
    for j in 0..ny {
        work.spend(0).ok()?;
        for i in 0..nx {
            let (x, y) = ((xs[i] + xs[i + 1]) / 2.0, (ys[j] + ys[j + 1]) / 2.0);
            solid[j * nx + i] = !taken.iter().any(|(low, high)| x > low[0] && x < high[0] && y > low[1] && y < high[1]);
        }
    }
    let is_solid = |i: isize, j: isize| i >= 0 && j >= 0 && (i as usize) < nx && (j as usize) < ny && solid[j as usize * nx + i as usize];
    // The sides of solid cells that have nothing solid beyond them, each
    // running with the solid on its left.
    let mut leaving: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::new();
    let mut sides = 0;
    for j in 0..ny {
        work.spend(0).ok()?;
        for i in 0..nx {
            if !solid[j * nx + i] {
                continue;
            }
            let (si, sj) = (i as isize, j as isize);
            let around = [
                (is_solid(si, sj - 1), (i, j), (i + 1, j)),
                (is_solid(si + 1, sj), (i + 1, j), (i + 1, j + 1)),
                (is_solid(si, sj + 1), (i + 1, j + 1), (i, j + 1)),
                (is_solid(si - 1, sj), (i, j + 1), (i, j)),
            ];
            for (_, from, to) in around.into_iter().filter(|(beyond, ..)| !beyond) {
                leaving.entry(from).or_default().push(to);
                sides += 1;
            }
        }
    }
    // Pieces or holes that meet at a single point: no extrusion says that.
    if leaving.values().any(|ends| ends.len() > 1) {
        return None;
    }
    let mut starts: Vec<(usize, usize)> = leaving.keys().copied().collect();
    starts.sort();
    let mut rings: Vec<Vec<V2>> = Vec::new();
    for start in starts {
        let Some(first) = leaving.get_mut(&start).and_then(Vec::pop) else { continue };
        let mut ring = vec![start];
        let mut at = first;
        while at != start {
            if ring.len() > sides {
                return None;
            }
            ring.push(at);
            at = leaving.get_mut(&at).and_then(Vec::pop)?;
        }
        // Corners only: a point on a straight run says nothing.
        let points: Vec<V2> = ring.iter().map(|(i, j)| [xs[*i], ys[*j]]).collect();
        let count = points.len();
        let corner = |k: &usize| {
            let (a, b, c) = (points[(k + count - 1) % count], points[*k], points[(k + 1) % count]);
            ((b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])).abs() > 1e-9
        };
        rings.push((0..count).filter(corner).map(|k| points[k]).collect());
    }
    let (outer, holes): (Vec<Vec<V2>>, Vec<Vec<V2>>) = rings.into_iter().filter(|ring| ring.len() >= 3).partition(|ring| area(ring) > 0.0);
    let mut pieces: Vec<(Vec<V2>, Vec<Vec<V2>>)> = outer.into_iter().map(|ring| (ring, Vec::new())).collect();
    for hole in holes {
        // A hole runs with the solid on its left: a point just to the
        // left of its first side lies in the piece it is a hole of.
        let (a, b) = (hole[0], hole[1]);
        let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let probe = [(a[0] + b[0]) / 2.0 - (b[1] - a[1]) / length * 1e-4, (a[1] + b[1]) / 2.0 + (b[0] - a[0]) / length * 1e-4];
        pieces.iter_mut().find(|(ring, _)| inside(ring, probe))?.1.push(hole);
    }
    Some(pieces)
}

/// A box with boxes taken out of it, each turned as the box is.
///
/// Along one of its axes the box is cut into layers where the openings
/// begin and end; in each layer the openings that are there go right
/// through it, and what is left of the layer is a prism. A wall's layers
/// lie across its thickness: a window that is wider on the inside than on
/// the outside makes two of them, a plain doorway one.
fn pierce_block(host: &Extrusion, openings: &[Extrusion], work: &mut Work) -> Result<Vec<Extrusion>, &'static str> {
    work.spend(openings.len())?;
    let body = block(host).ok_or("the host is no box")?;
    let mut spans = Vec::new();
    for opening in openings {
        work.spend(1)?;
        let (mut low, mut high) = body.span_of(&block(opening).ok_or("an opening is no box")?).ok_or("an opening is turned against the host")?;
        // One that misses the host takes nothing out of it.
        if !(0..3).all(|k| high[k] > SLACK && low[k] < body.size[k] - SLACK) {
            continue;
        }
        // Within the slack of a face is at the face: no slivers are left.
        for k in 0..3 {
            low[k] = if low[k] <= SLACK { 0.0 } else { low[k] };
            high[k] = if high[k] >= body.size[k] - SLACK { body.size[k] } else { high[k] };
        }
        spans.push((low, high));
    }
    if spans.is_empty() {
        return Ok(vec![host.clone()]);
    }
    // The layers lie along the axis all openings go right through, if
    // there is one; else across the box's thinnest side.
    let whole = |k: &usize| spans.iter().all(|(low, high)| low[*k] == 0.0 && high[*k] == body.size[*k]);
    let thinnest = (0..3).min_by(|a, b| body.size[*a].total_cmp(&body.size[*b])).unwrap_or(0);
    let through = (0..3).find(whole).unwrap_or(thinnest);
    let (p, q) = ((through + 1) % 3, (through + 2) % 3);
    let mut levels: Vec<f64> = spans.iter().flat_map(|(low, high)| [low[through], high[through]]).chain([0.0, body.size[through]]).collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    // Each layer with the rectangles taken out of it; layers that lose
    // the same are one.
    type Taken = Vec<(V2, V2)>;
    let mut layers: Vec<(f64, f64, Taken)> = Vec::new();
    for pair in levels.windows(2) {
        work.spend(spans.len())?;
        let (from, to) = (pair[0], pair[1]);
        let mut taken: Taken = spans
            .iter()
            .filter(|(low, high)| low[through] <= from + 1e-6 && high[through] >= to - 1e-6)
            .map(|(low, high)| ([low[p], low[q]], [high[p], high[q]]))
            .collect();
        taken.sort_by(|a, b| {
            a.0[0].total_cmp(&b.0[0]).then(a.0[1].total_cmp(&b.0[1])).then(a.1[0].total_cmp(&b.1[0])).then(a.1[1].total_cmp(&b.1[1]))
        });
        taken.dedup();
        match layers.last_mut() {
            Some((_, end, before)) if *before == taken => *end = to,
            _ => layers.push((from, to, taken)),
        }
    }
    let mut pieces = Vec::new();
    for (from, to, taken) in layers {
        let axis = body.axes[through];
        let origin = [0, 1, 2].map(|k| body.origin[k] + axis[k] * from);
        let placement = Placement { origin, x_axis: body.axes[p], z_axis: axis };
        for (profile, holes) in
            remains([body.size[p], body.size[q]], &taken, work).ok_or("opening grid limit exceeded or openings meet at a point")?
        {
            pieces.push(Extrusion {
                profile,
                holes,
                analytic_rings: Vec::new(),
                depth_mm: to - from,
                direction: [0.0, 0.0, 1.0],
                placement: placement.clone(),
            });
        }
    }
    Ok(pieces)
}

/// The part of a ring on the side of a line where `dot(p, normal) <= at`.
/// For rings that bulge nowhere inwards.
fn clip(ring: &[V2], normal: V2, at: f64) -> Vec<V2> {
    let mut kept = Vec::new();
    for k in 0..ring.len() {
        let (p, q) = (ring[k], ring[(k + 1) % ring.len()]);
        let (fp, fq) = (p[0] * normal[0] + p[1] * normal[1] - at, q[0] * normal[0] + q[1] * normal[1] - at);
        if fp <= 0.0 {
            kept.push(p);
        }
        if (fp < 0.0 && fq > 0.0) || (fp > 0.0 && fq < 0.0) {
            let s = fp / (fp - fq);
            kept.push([p[0] + (q[0] - p[0]) * s, p[1] + (q[1] - p[1]) * s]);
        }
    }
    kept
}

/// A wall whose plan is not a rectangle (its ends are cut at a slant to
/// meet its neighbours) with upright boxes through it. Where the openings
/// are, between its two faces, it is a box like any other; its ends stay
/// as they are, as pieces beside that box.
fn pierce_prism(host: &Extrusion, openings: &[Extrusion], work: &mut Work) -> Result<Vec<Extrusion>, &'static str> {
    let w = sweep(host).ok_or("the host is pulled at a slant")?;
    if !host.holes.is_empty() || host.profile.len() < 3 {
        return Err("the host's plan has holes");
    }
    let mut plan = host.profile.clone();
    if area(&plan) < 0.0 {
        plan.reverse();
    }
    let turn = |k: usize| {
        let (a, b, c) = (plan[k], plan[(k + 1) % plan.len()], plan[(k + 2) % plan.len()]);
        (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
    };
    if (0..plan.len()).any(|k| turn(k) < -1e-6) {
        return Err("the host's plan bulges inwards");
    }
    let (x, y) = (unit(host.placement.x_axis).ok_or("the host has no plane")?, unit(host.placement.y_axis()).ok_or("the host has no plane")?);
    let flat = |p: V3| -> V2 { [dot(p, x), dot(p, y)] };
    // Each opening as it lies in the host's plan: a corner, its two sides.
    let mut boxes: Vec<(V2, [V2; 2], V2)> = Vec::new();
    for opening in openings {
        let body = block(opening).ok_or("an opening is no box")?;
        let upright = (0..3).find(|k| parallel(body.axes[*k], w)).ok_or("an opening is turned against the host")?;
        let foot = dot(sub(body.origin, host.placement.origin), w);
        let head = foot + dot(body.axes[upright], w) * body.size[upright];
        // One wholly above or below the host takes nothing out of it.
        if foot.max(head) <= SLACK || foot.min(head) >= host.depth_mm - SLACK {
            continue;
        }
        let (h1, h2) = ((upright + 1) % 3, (upright + 2) % 3);
        boxes.push((flat(sub(body.origin, host.placement.origin)), [flat(body.axes[h1]), flat(body.axes[h2])], [body.size[h1], body.size[h2]]));
    }
    let Some(first) = boxes.first() else { return Ok(vec![host.clone()]) };
    // Along the wall and through it: one of the first opening's sides each.
    let ways = [(first.1[0], first.1[1]), (first.1[1], first.1[0])];
    ways.into_iter()
        .find_map(|(along, through)| pierce_strip(host, &plan, openings, &boxes, along, through, work))
        .ok_or("the openings are not where the host is a plain wall")
}

/// [`pierce_prism`] with the directions along the wall and through it
/// given, in the host's plan.
fn pierce_strip(
    host: &Extrusion,
    plan: &[V2],
    openings: &[Extrusion],
    boxes: &[(V2, [V2; 2], V2)],
    along: V2,
    through: V2,
    work: &mut Work,
) -> Option<Vec<Extrusion>> {
    let on = |p: V2, way: V2| p[0] * way[0] + p[1] * way[1];
    let extent =
        |ring: &[V2], way: V2| ring.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), p| (low.min(on(*p, way)), high.max(on(*p, way))));
    let (start, end) = extent(plan, along);
    // The stretch of the wall the openings take up.
    let mut stretch: Option<(f64, f64)> = None;
    for (corner, sides, size) in boxes {
        if !sides.iter().all(|side| on(*side, along).abs() > 0.9999 || on(*side, through).abs() > 0.9999) {
            return None;
        }
        let corners: Vec<V2> = (0..4)
            .map(|k| {
                [
                    corner[0] + sides[0][0] * size[0] * (k & 1) as f64 + sides[1][0] * size[1] * (k >> 1) as f64,
                    corner[1] + sides[0][1] * size[0] * (k & 1) as f64 + sides[1][1] * size[1] * (k >> 1) as f64,
                ]
            })
            .collect();
        let (a, b) = extent(&corners, along);
        // One beside the wall's end takes nothing out of it.
        if b <= start + SLACK || a >= end - SLACK {
            continue;
        }
        stretch = Some(stretch.map_or((a, b), |(low, high): (f64, f64)| (low.min(a), high.max(b))));
    }
    let Some((a, b)) = stretch else { return Some(vec![host.clone()]) };
    let (a, b) = (a.max(start), b.min(end));
    // There the wall has to be a plain one: a rectangle between its faces.
    let core = clip(&clip(plan, along, b), [-along[0], -along[1]], -a);
    let (near, far) = extent(&core, through);
    let full = (b - a) * (far - near);
    if core.len() < 4 || (area(&core) - full).abs() > full * 1e-6 + 1e-3 {
        return None;
    }
    let at = |l: f64, t: f64| -> V2 { [along[0] * l + through[0] * t, along[1] * l + through[1] * t] };
    let core =
        Extrusion { profile: vec![at(a, near), at(b, near), at(b, far), at(a, far)], holes: Vec::new(), analytic_rings: Vec::new(), ..host.clone() };
    let mut pieces = pierce_block(&core, openings, work).ok()?;
    for (normal, limit) in [(along, a), ([-along[0], -along[1]], -b)] {
        let end = clip(plan, normal, limit);
        if end.len() >= 3 && area(&end).abs() > 1.0 {
            pieces.push(Extrusion { profile: end, holes: Vec::new(), analytic_rings: Vec::new(), ..host.clone() });
        }
    }
    Some(pieces)
}

fn segments_meet(a: V2, b: V2, c: V2, d: V2) -> bool {
    let side = |p: V2, q: V2, r: V2| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2, d3, d4) = (side(a, b, c), side(a, b, d), side(c, d, a), side(c, d, b));
    // Touching counts: a hole that touches is not a plain hole.
    d1 * d2 <= 0.0 && d3 * d4 <= 0.0
}

/// Whether ring `a` lies wholly inside ring `b` (`Some(true)`), wholly
/// apart from it (`Some(false)`), or neither. Each pair of edges compared is
/// charged to `work`, which is asked whether to stop at each edge of `a`.
fn within(a: &[V2], b: &[V2], work: &mut Work) -> Result<Option<bool>, &'static str> {
    for k in 0..a.len() {
        work.spend(b.len())?;
        for m in 0..b.len() {
            if segments_meet(a[k], a[(k + 1) % a.len()], b[m], b[(m + 1) % b.len()]) {
                return Ok(None);
            }
        }
    }
    work.spend(a.len() + b.len())?;
    Ok(match (inside(b, a[0]), inside(a, b[0])) {
        (true, _) => Some(true),
        (false, false) => Some(false),
        (false, true) => None,
    })
}

/// A straight extrusion with holes taken right through it along its own
/// sweep: each opening's outline becomes a hole in the profile. `None` when
/// that is not the case; the reason when `work` runs out or is cancelled.
fn pierce_along(host: &Extrusion, openings: &[Extrusion], work: &mut Work) -> Result<Option<Vec<Extrusion>>, &'static str> {
    let (Some(w), Some(x), Some(y)) = (sweep(host), unit(host.placement.x_axis), unit(host.placement.y_axis())) else { return Ok(None) };
    let mut pierced = host.clone();
    for opening in openings {
        work.spend(1)?;
        let Some(o) = sweep(opening).filter(|o| opening.holes.is_empty() && parallel(*o, w)) else { return Ok(None) };
        // Its hole is its outline taken straight through: one pulled at a slant drifts off it.
        let drift = dot(cross(o, w), cross(o, w)).sqrt() * host.depth_mm / dot(o, w).abs();
        if drift > ALIGNED {
            return Ok(None);
        }
        // Its outline in the host's plane, and how far it reaches along
        // the host's sweep.
        let base = sub(opening.placement.transform_point([0.0, 0.0, 0.0]), host.placement.origin);
        let reach = [dot(base, w), dot(base, w) + dot(o, w) * opening.depth_mm];
        let (low, high) = (reach[0].min(reach[1]), reach[0].max(reach[1]));
        let ring: Vec<V2> = opening
            .profile
            .iter()
            .map(|p| {
                let from = sub(opening.placement.transform_point([p[0], p[1], 0.0]), host.placement.origin);
                [dot(from, x), dot(from, y)]
            })
            .collect();
        if ring.len() < 3 {
            return Ok(None);
        }
        match within(&ring, &host.profile, work)? {
            None => return Ok(None),
            // Beside the host: nothing is taken out of it.
            Some(false) => continue,
            Some(true) if high <= SLACK || low >= host.depth_mm - SLACK => continue,
            Some(true) => {}
        }
        if low > SLACK || high < host.depth_mm - SLACK {
            return Ok(None);
        }
        // Clear of every hole there is already.
        for hole in &pierced.holes {
            if within(&ring, hole, work)? != Some(false) {
                return Ok(None);
            }
        }
        pierced.holes.push(ring);
        pierced.analytic_rings.resize(pierced.holes.len(), false);
        pierced.analytic_rings.push(opening.analytic_rings.first().copied().unwrap_or(false));
    }
    Ok(Some(vec![pierced]))
}

/// What is left of a straight extrusion with the openings taken out of
/// it, as extrusions again: one, or the pieces an opening parts it into,
/// or none when nothing is left. `None` when the case is not one of the
/// plain ones this works out: a CAD's solids and cuts are needed then.
pub fn pierce(host: &Extrusion, openings: &[Extrusion]) -> Option<Vec<Extrusion>> {
    try_pierce(host, openings).ok()
}

/// As [`pierce`], saying why a case is not a plain one.
pub fn try_pierce(host: &Extrusion, openings: &[Extrusion]) -> Result<Vec<Extrusion>, &'static str> {
    try_pierce_watched(host, openings, &crate::watch::Unwatched)
}

/// [`try_pierce`] with cancellation checkpoints, a shared bound on all grid work and one on the
/// edges compared to see that holes lie apart.
pub fn try_pierce_watched(host: &Extrusion, openings: &[Extrusion], watch: &dyn crate::watch::Watch) -> Result<Vec<Extrusion>, &'static str> {
    let mut work = Work { left: MAX_GRID_WORK, watch };
    work.spend(1)?;
    if openings.is_empty() {
        return Ok(vec![host.clone()]);
    }
    let boxes = pierce_block(host, openings, &mut work);
    match boxes {
        Ok(pieces) => Ok(pieces),
        Err(why) if why.contains("limit") || watch.cancelled() => Err(why),
        Err(why) => match pierce_prism(host, openings, &mut work) {
            Ok(pieces) => Ok(pieces),
            // Of the two reasons, the one about this host's own shape.
            Err(slanted) => {
                let mut compared = Work { left: MAX_CONTAINMENT_WORK, watch };
                match pierce_along(host, openings, &mut compared).map_err(|stop| if stop == WORK_LIMIT { CONTAINMENT_LIMIT } else { stop })? {
                    Some(pieces) => Ok(pieces),
                    None => Err(if why == "the host is no box" { slanted } else { why }),
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_grid_checks_total_work_before_allocation_and_cancels_inside_rows() {
        let taken = [([1.0, 1.0], [2.0, 2.0]), ([3.0, 3.0], [4.0, 4.0])];
        assert!(remains([5.0, 5.0], &taken, &mut Work { left: 1_000, watch: &crate::watch::Unwatched }).is_some());
        assert!(remains([5.0, 5.0], &taken, &mut Work { left: 10, watch: &crate::watch::Unwatched }).is_none());
        struct Stop(std::sync::atomic::AtomicUsize);
        impl crate::watch::Watch for Stop {
            fn cancelled(&self) -> bool {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 2
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let stop = Stop(0.into());
        assert!(remains([5.0, 5.0], &taken, &mut Work { left: 1_000, watch: &stop }).is_none());
        assert_eq!(stop.0.load(std::sync::atomic::Ordering::Relaxed), 3);
    }

    fn rectangle(x: f64, y: f64) -> Vec<V2> {
        vec![[0.0, 0.0], [x, 0.0], [x, y], [0.0, y]]
    }

    /// A wall 4000 long, 200 thick, 2700 high, standing on the XY plane
    /// along X; and an opening through it: from `at` along it, `sill` up.
    fn wall() -> Extrusion {
        Extrusion {
            profile: rectangle(4000.0, 200.0),
            holes: vec![],
            analytic_rings: Vec::new(),
            depth_mm: 2700.0,
            direction: [0.0, 0.0, 1.0],
            placement: Placement::default(),
        }
    }

    fn opening(at: f64, width: f64, sill: f64, height: f64) -> Extrusion {
        // As IFC has them: drawn upright in the wall's face, pushed
        // through the wall, with something to spare on either side.
        Extrusion {
            profile: rectangle(width, height),
            holes: vec![],
            analytic_rings: Vec::new(),
            depth_mm: 300.0,
            direction: [0.0, 0.0, 1.0],
            placement: Placement { origin: [at, 250.0, sill], x_axis: [1.0, 0.0, 0.0], z_axis: [0.0, -1.0, 0.0] },
        }
    }

    fn volume(pieces: &[Extrusion]) -> f64 {
        pieces.iter().map(|piece| piece.to_mesh().unwrap().volume_mm3()).sum()
    }

    #[test]
    fn a_wall_keeps_its_place_and_loses_its_doorway_and_its_window() {
        let pieces = pierce(&wall(), &[opening(500.0, 900.0, 0.0, 2100.0), opening(2000.0, 1200.0, 900.0, 1200.0)]).expect("a plain case");
        assert_eq!(pieces.len(), 1);
        // The doorway is a notch in the outline, the window a hole in it.
        assert_eq!((pieces[0].profile.len(), pieces[0].holes.len()), (8, 1));
        let mesh = pieces[0].to_mesh().unwrap();
        assert!(mesh.is_closed());
        let want = (4000.0 * 2700.0 - 900.0 * 2100.0 - 1200.0 * 1200.0) * 200.0;
        assert!((mesh.volume_mm3() - want).abs() < 1.0, "{} against {want}", mesh.volume_mm3());
        let (low, high) = mesh.bounds().unwrap();
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-6);
        assert!(near(low, [0.0, 0.0, 0.0]) && near(high, [4000.0, 200.0, 2700.0]), "{low:?} {high:?}");

        // A wall drawn anywhere, any way round, pulled downwards: the same.
        let turned = Placement { origin: [1000.0, 2000.0, 3000.0], x_axis: [0.0, 1.0, 0.0], z_axis: [0.0, 0.0, 1.0] };
        let host = Extrusion { direction: [0.0, 0.0, -1.0], placement: turned.clone(), ..wall() };
        let hole = Extrusion {
            profile: rectangle(900.0, 2100.0),
            holes: vec![],
            analytic_rings: Vec::new(),
            depth_mm: 400.0,
            direction: [0.0, 0.0, 1.0],
            // Upright in the turned wall's face, 500 along it, from its foot.
            placement: Placement { origin: [700.0, 2500.0, 300.0], x_axis: [0.0, 1.0, 0.0], z_axis: [1.0, 0.0, 0.0] },
        };
        let pieces = pierce(&host, &[hole]).expect("a plain case");
        assert!((volume(&pieces) - (4000.0 * 2700.0 - 900.0 * 2100.0) * 200.0).abs() < 1.0, "{}", volume(&pieces));
        let (low, high) = pieces[0].to_mesh().unwrap().bounds().unwrap();
        assert!(near(low, [800.0, 2000.0, 300.0]) && near(high, [1000.0, 6000.0, 3000.0]), "{low:?} {high:?}");
    }

    #[test]
    fn what_openings_do_to_a_wall_otherwise() {
        // From foot to head: the wall is two walls.
        let pieces = pierce(&wall(), &[opening(1000.0, 1000.0, -10.0, 2800.0)]).unwrap();
        assert_eq!(pieces.len(), 2);
        assert!((volume(&pieces) - 3000.0 * 200.0 * 2700.0).abs() < 1.0);
        // Two that overlap are one hole; one beside the wall is none.
        let pieces =
            pierce(&wall(), &[opening(1000.0, 800.0, 900.0, 1000.0), opening(1500.0, 800.0, 900.0, 1000.0), opening(9000.0, 800.0, 0.0, 2000.0)])
                .unwrap();
        assert_eq!((pieces.len(), pieces[0].holes.len()), (1, 1));
        assert!((volume(&pieces) - (4000.0 * 2700.0 - 1300.0 * 1000.0) * 200.0).abs() < 1.0);
        // All of it: nothing is left.
        assert_eq!(pierce(&wall(), &[opening(-100.0, 5000.0, -100.0, 5000.0)]).unwrap().len(), 0);

        // A recess that stops inside the wall: the wall in two layers
        // across its thickness, one whole, one with the recess out of it.
        let recess = Extrusion { depth_mm: 100.0, ..opening(500.0, 900.0, 900.0, 600.0) };
        let pieces = pierce(&wall(), &[recess]).expect("layers");
        assert_eq!(pieces.len(), 2);
        assert!((volume(&pieces) - (4000.0 * 2700.0 * 200.0 - 900.0 * 600.0 * 50.0)).abs() < 1.0, "{}", volume(&pieces));
        // An opening given in two parts, outer and inner, that together go
        // through: one layer, as if it were one.
        let outer = Extrusion { depth_mm: 130.0, ..opening(500.0, 900.0, 0.0, 2100.0) };
        let inner = Extrusion { placement: Placement { origin: [500.0, 120.0, 0.0], ..outer.placement.clone() }, depth_mm: 200.0, ..outer.clone() };
        let pieces = pierce(&wall(), &[outer.clone(), inner.clone()]).expect("one layer");
        assert_eq!(pieces.len(), 1);
        assert!((volume(&pieces) - (4000.0 * 2700.0 - 900.0 * 2100.0) * 200.0).abs() < 1.0, "{}", volume(&pieces));
        // The inner part wider than the outer (a window's reveal): two.
        let wider = Extrusion {
            profile: rectangle(1100.0, 2100.0),
            placement: Placement { origin: [400.0, 120.0, 0.0], ..outer.placement.clone() },
            ..inner
        };
        let pieces = pierce(&wall(), &[outer, wider]).expect("two layers");
        assert!((volume(&pieces) - (4000.0 * 2700.0 * 200.0 - 900.0 * 2100.0 * 80.0 - 1100.0 * 2100.0 * 120.0)).abs() < 1.0, "{}", volume(&pieces));

        // Not the plain case: an opening at a slant, a round one, two
        // that meet at a corner.
        let slant = Extrusion {
            placement: Placement { origin: [500.0, 250.0, 0.0], x_axis: [0.8, 0.0, 0.6], z_axis: [0.0, -1.0, 0.0] },
            ..opening(0.0, 900.0, 0.0, 600.0)
        };
        assert!(pierce(&wall(), &[slant]).is_none());
        let round = Extrusion {
            profile: (0..12)
                .map(|k| (k as f64 * std::f64::consts::FRAC_PI_6).sin_cos())
                .map(|(s, c)| [500.0 + 300.0 * c, 1500.0 + 300.0 * s])
                .collect(),
            ..opening(0.0, 1.0, 0.0, 1.0)
        };
        assert!(pierce(&wall(), &[round]).is_none());
        assert!(pierce(&wall(), &[opening(500.0, 500.0, 500.0, 500.0), opening(1000.0, 500.0, 1000.0, 500.0)]).is_none());
    }

    #[test]
    fn a_wall_cut_at_a_slant_at_its_ends_loses_its_openings_between_them() {
        // As walls meet at corners: the inner face shorter than the outer.
        let mitred = Extrusion { profile: vec![[0.0, 0.0], [4000.0, 0.0], [3800.0, 200.0], [200.0, 200.0]], ..wall() };
        let plan = (4000.0 + 3600.0) / 2.0 * 200.0;
        let pieces =
            pierce(&mitred, &[opening(500.0, 900.0, 0.0, 2100.0), opening(2000.0, 1200.0, 900.0, 1200.0)]).expect("a plain case between its ends");
        // The stretch with the openings, and the two ends beside it.
        assert_eq!(pieces.len(), 3);
        let want = plan * 2700.0 - (900.0 * 2100.0 + 1200.0 * 1200.0) * 200.0;
        assert!((volume(&pieces) - want).abs() < 1.0, "{} against {want}", volume(&pieces));
        assert!(pieces.iter().all(|piece| piece.to_mesh().unwrap().is_closed()));
        let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for piece in &pieces {
            let (l, h) = piece.to_mesh().unwrap().bounds().unwrap();
            (low, high) = ([0, 1, 2].map(|k| low[k].min(l[k])), [0, 1, 2].map(|k| high[k].max(h[k])));
        }
        assert!(
            (0..3).all(|k| (low[k] - [0.0, 0.0, 0.0][k]).abs() < 1e-6 && (high[k] - [4000.0, 200.0, 2700.0][k]).abs() < 1e-6),
            "{low:?} {high:?}"
        );
        // The same wall drawn the other way round and turned in the plane.
        let turned = Extrusion {
            profile: mitred.profile.iter().map(|p| [p[1], p[0]]).collect(),
            placement: Placement { origin: [0.0, 0.0, 0.0], x_axis: [0.0, 1.0, 0.0], z_axis: [0.0, 0.0, -1.0] },
            direction: [0.0, 0.0, -1.0],
            ..wall()
        };
        let pieces = pierce(&turned, &[opening(500.0, 900.0, 0.0, 2100.0)]).expect("a plain case between its ends");
        assert!((volume(&pieces) - (plan * 2700.0 - 900.0 * 2100.0 * 200.0)).abs() < 1.0, "{}", volume(&pieces));
        // An opening that reaches into the slanted end is for a CAD.
        assert!(pierce(&mitred, &[opening(100.0, 900.0, 0.0, 2100.0)]).is_none());
    }

    #[test]
    fn a_slab_loses_its_shafts_whatever_their_outline() {
        // An L-shaped floor 200 thick with a round shaft right through it.
        let floor = Extrusion {
            profile: vec![[0.0, 0.0], [6000.0, 0.0], [6000.0, 3000.0], [3000.0, 3000.0], [3000.0, 5000.0], [0.0, 5000.0]],
            holes: vec![],
            analytic_rings: Vec::new(),
            depth_mm: 200.0,
            direction: [0.0, 0.0, 1.0],
            placement: Placement { origin: [0.0, 0.0, 2800.0], ..Default::default() },
        };
        let circle: Vec<V2> = (0..24).map(|k| (k as f64 * std::f64::consts::TAU / 24.0).sin_cos()).map(|(s, c)| [300.0 * c, 300.0 * s]).collect();
        let shaft = |at: [f64; 2], from: f64, depth: f64| Extrusion {
            profile: circle.clone(),
            holes: vec![],
            analytic_rings: Vec::new(),
            depth_mm: depth,
            direction: [0.0, 0.0, 1.0],
            placement: Placement { origin: [at[0], at[1], from], ..Default::default() },
        };
        let pieces = pierce(&floor, &[shaft([1000.0, 1000.0], 2700.0, 400.0), shaft([20000.0, 0.0], 2700.0, 400.0)]).expect("a plain case");
        assert_eq!((pieces.len(), pieces[0].holes.len()), (1, 1));
        let round = area(&circle);
        assert!((volume(&pieces) - (6000.0 * 3000.0 + 3000.0 * 2000.0 - round) * 200.0).abs() < 1.0, "{}", volume(&pieces));
        assert!(pieces[0].to_mesh().unwrap().is_closed());
        // One that only dents the floor, one across its edge, two that
        // run into each other: for a CAD.
        assert!(pierce(&floor, &[shaft([1000.0, 1000.0], 2900.0, 400.0)]).is_none());
        assert!(pierce(&floor, &[shaft([0.0, 1000.0], 2700.0, 400.0)]).is_none());
        assert!(pierce(&floor, &[shaft([1000.0, 1000.0], 2700.0, 400.0), shaft([1300.0, 1000.0], 2700.0, 400.0)]).is_none());

        // A shaft pulled half a degree off the floor's sweep drifts 1.7 mm across it: not its
        // outline straight through, so for a CAD.
        let (s, c) = 0.5_f64.to_radians().sin_cos();
        let leaning = Extrusion {
            placement: Placement { origin: [1000.0, 1000.0, 2700.0], x_axis: [c, 0.0, -s], z_axis: [s, 0.0, c] },
            ..shaft([0.0, 0.0], 0.0, 400.0)
        };
        assert!(pierce(&floor, &[leaning]).is_none());

        // Comparing the outlines is charged, and asked whether to stop at each edge: too little
        // to compare with is the limit, not a case for a CAD; one asked to stop stops in the loop.
        let fine: Vec<V2> = (0..64).map(|k| (k as f64 * std::f64::consts::TAU / 64.0).sin_cos()).map(|(s, c)| [300.0 * c, 300.0 * s]).collect();
        let fine_shaft = |x: f64| Extrusion { profile: fine.clone(), ..shaft([x, 1000.0], 2700.0, 400.0) };
        let both = [fine_shaft(1000.0), fine_shaft(2000.0)];
        let plenty = pierce_along(&floor, &both, &mut Work { left: MAX_CONTAINMENT_WORK, watch: &crate::watch::Unwatched });
        assert_eq!(plenty.map(|pieces| pieces.map(|p| p[0].holes.len())), Ok(Some(2)));
        let short = pierce_along(&floor, &both, &mut Work { left: 100, watch: &crate::watch::Unwatched });
        assert_eq!(short.err(), Some(WORK_LIMIT));
        struct Stop(std::sync::atomic::AtomicUsize);
        impl crate::watch::Watch for Stop {
            fn cancelled(&self) -> bool {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 4
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let stop = Stop(0.into());
        let stopped = pierce_along(&floor, &both, &mut Work { left: MAX_CONTAINMENT_WORK, watch: &stop });
        assert_eq!(stopped.err(), Some(crate::watch::CANCELLED));
        assert_eq!(stop.0.load(std::sync::atomic::Ordering::Relaxed), 5, "stopped at the fourth edge of the first outline");
    }

    #[test]
    fn an_opening_turned_in_the_wall_is_cut_as_itself_not_the_box_around_it() {
        // Half a degree in the wall's face: its corners lie 10 mm off the box around it, which
        // would take that much more out of the wall.
        let turned = |angle: f64| {
            let (s, c) = angle.sin_cos();
            Extrusion {
                placement: Placement { origin: [1000.0, 250.0, 900.0], x_axis: [c, 0.0, s], z_axis: [0.0, -1.0, 0.0] },
                ..opening(0.0, 1200.0, 0.0, 1200.0)
            }
        };
        assert!(pierce(&wall(), &[turned(0.5_f64.to_radians())]).is_none());
        // Turned within the positional tolerance it is the plain case, off by at most that.
        let pieces = pierce(&wall(), &[turned(1e-7)]).expect("a plain case");
        let want = (4000.0 * 2700.0 - 1200.0 * 1200.0) * 200.0;
        assert!((volume(&pieces) - want).abs() < 4.0 * 1200.0 * ALIGNED * 200.0, "{} against {want}", volume(&pieces));
    }
}
