//! Conservative analytic boundary roles for associative face identity.
//! Endpoint walks exclude support centres. Crossings refuse before nesting; two loops may touch
//! at a shared vertex, tangent there or not, or where a round curve is tangent to a curve of the
//! other loop.
use super::{LCurve, curve_points};
use crate::{Shape, intersections};
use cad_geom::det::DetMath;
use cad_values::Vec2;
use solidcraft_geom::Aabb2;
use solidcraft_geom::prelude::*;
use std::f64::consts::TAU;

#[cfg(test)]
thread_local! {
    /// Sorts of an incoming loop's curves done by `roles` on this thread (tests count them).
    pub(super) static SORTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct Boundary {
    /// The loop's curves, those drawn twice ([`drawn_before`]) after the ones `shapes` holds.
    curves: Vec<usize>,
    shapes: Vec<Shape>,
    bounds: Aabb2,
    depth: usize,
    signature: [usize; 3],
}
pub(super) struct Roles {
    pub old: Vec<Vec<usize>>,
    pub fresh: Vec<Vec<usize>>,
    pub old_normal: Vec<Vec2>,
    pub fresh_normal: Vec<Vec2>,
    pub old_lines: Vec<Vec<Vec2>>,
    pub fresh_lines: Vec<Vec<Vec2>>,
    /// The directions the lines at each point leave it in (as `old_lines`, but with their sense):
    /// the two end corners of a thin arm have the same lines, leaving them opposite ways.
    pub old_leaving: Vec<Vec<Vec2>>,
    pub fresh_leaving: Vec<Vec<Vec2>>,
}

pub(super) fn same_lines(a: &[Vec2], b: &[Vec2]) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.iter().any(|y| x.dot(*y).abs() > 0.98))
}

/// Whether the lines leave two points the same ways ([`Roles::old_leaving`]): each direction
/// of one point matches a different direction of the other. At a sharp corner two nearly
/// parallel directions must not both match one direction while the other line turned round.
/// A point with more than 8 lines is never matched: the search stays small.
pub(super) fn same_leaving(a: &[Vec2], b: &[Vec2]) -> bool {
    fn assign(a: &[Vec2], b: &[Vec2], used: &mut [bool]) -> bool {
        let Some((x, rest)) = a.split_first() else { return true };
        for (i, y) in b.iter().enumerate() {
            if used.get(i).copied().unwrap_or(true) || x.dot(*y) <= 0.98 {
                continue;
            }
            if let Some(slot) = used.get_mut(i) {
                *slot = true;
            }
            if assign(rest, b, used) {
                return true;
            }
            if let Some(slot) = used.get_mut(i) {
                *slot = false;
            }
        }
        false
    }
    a.len() == b.len() && a.len() <= 8 && assign(a, b, &mut vec![false; b.len()])
}
fn on(s: &Shape, p: Vec2, tol: f64) -> bool {
    match *s {
        Shape::Line { a, b } => {
            let d = b - a;
            let t = (p - a).dot(d) / d.len2().max(1e-30);
            t >= -tol / d.len().max(tol) && t <= 1.0 + tol / d.len().max(tol) && (a + d * t).dist(p) <= tol
        }
        Shape::Round { c, r, start, sweep } => {
            // A point a hair before the start reads as nearly a full turn past it (#38026).
            let past = ((p - c).angle() - start).rem_euclid(TAU);
            (p.dist(c) - r).abs() <= tol && (sweep >= TAU - 1e-12 || past <= sweep + tol / r || past >= TAU - tol / r)
        }
    }
}
fn endpoints(s: &Shape) -> [Vec2; 2] {
    let (_, end) = s.range();
    [s.point(0.0), s.point(end)]
}
fn stable_intersections(a: &Shape, b: &Shape, tol: f64) -> Vec<Vec2> {
    match (*a, *b) {
        (Shape::Line { a, b }, Shape::Round { c, r, .. }) | (Shape::Round { c, r, .. }, Shape::Line { a, b }) => {
            let Some(direction) = (b - a).normalized() else { return Vec::new() };
            // Work in the circle's local orthonormal frame. The world-coordinate
            // quadratic discriminant can lose every significant bit on long lines.
            let foot = a + direction * (c - a).dot(direction);
            let distance = foot.dist(c);
            if distance > r + tol {
                return Vec::new();
            }
            let half = ((r - distance).max(0.0) * (r + distance)).sqrt();
            vec![foot - direction * half, foot + direction * half]
        }
        (Shape::Round { c: ac, r: ar, .. }, Shape::Round { c: bc, r: br, .. }) => {
            let ((small, r), (large, radius)) = if ar <= br { ((ac, ar), (bc, br)) } else { ((bc, br), (ac, ar)) };
            let delta = large - small;
            let distance = delta.len();
            if distance <= tol || distance > radius + r + tol || distance < radius - r - tol {
                return Vec::new();
            }
            let direction = delta / distance;
            // Compute from the smaller circle; factoring d^2-R^2 avoids the
            // cancellation of R^2-a^2 for a small hole crossing a huge circle.
            let along = ((distance - radius) * (distance + radius) + r * r) / (2.0 * distance);
            let height = ((r - along).max(0.0) * (r + along).max(0.0)).sqrt();
            let foot = small + direction * along;
            vec![foot - direction.perp() * height, foot + direction.perp() * height]
        }
        _ => intersections(a, b),
    }
}
/// The one point where a round curve's circle only touches the line or circle of another curve,
/// tangent to it without crossing: a hole whose circle touches the straight outer edge of its
/// face (#34281). `None` when they are not tangent. The point can be off either curve's extent.
fn tangent_point(a: &Shape, b: &Shape, tol: f64) -> Option<Vec2> {
    match (*a, *b) {
        (Shape::Line { a, b }, Shape::Round { c, r, .. }) | (Shape::Round { c, r, .. }, Shape::Line { a, b }) => {
            cad_geom::sketch::line_touches_circle(a, b, c, r, tol)
        }
        (Shape::Round { c: ac, r: ar, .. }, Shape::Round { c: bc, r: br, .. }) => cad_geom::sketch::circles_touch(ac, ar, bc, br, tol),
        _ => None,
    }
}
/// Whether curves `a` and `b` of a face's boundary neither cross nor overlap. They may meet
/// at the points in `shared` (ends of both), also where they are tangent there. `touch`: curves
/// of two different loops, which may also meet at one point of tangency ([`tangent_point`]).
fn clear(a: &Shape, b: &Shape, shared: &[Vec2], tol: f64, touch: bool) -> bool {
    // A tangent pair meets nowhere else, and never overlaps: a line meets a circle twice at
    // most, two circles that are not concentric too, and both of those meetings lie where the
    // curves are less than `tol` apart. A sampled point of one curve that lies that close to the
    // other is then near the point of tangency, not on an overlap, even when it is a long way
    // from the point itself (a line's midpoint beside a nearly level hole).
    // Tangent curves that end at one point meet at that corner and nowhere else (#38026). Their
    // point of tangency is then the corner, give or take much more than `tol`: two circles that
    // cross by a rounding error meet up to about the root of radius times `tol` away from it.
    if let Some(p) = tangent_point(a, b, tol)
        && (!shared.is_empty() || (touch && on(a, p, tol) && on(b, p, tol)))
    {
        return true;
    }
    let allowed = |p: Vec2| {
        shared.iter().any(|q| {
            let joint_tol = 1e-7 + 128.0 * f64::EPSILON * (1.0 + p.len().max(q.len()));
            q.dist(p) <= joint_tol
        })
    };
    // Parallel coincident lines/circles have no isolated intersections.
    // Interior overlap is nevertheless ambiguous, including duplicate boundaries.
    for s in [a, b] {
        let other = if std::ptr::eq(s, a) { b } else { a };
        let (_, end) = s.range();
        for t in [0.0, 0.5 * end, end] {
            let p = s.point(t);
            if on(other, p, tol) && !allowed(p) {
                return false;
            }
        }
    }
    stable_intersections(a, b, tol).into_iter().all(|p| !on(a, p, tol) || !on(b, p, tol) || allowed(p))
}

fn contains(boundary: &Boundary, p: Vec2, tol: f64) -> Option<bool> {
    let mut crossings = 0;
    for shape in &boundary.shapes {
        // Avoid ray/vertex coincidences rather than guessing a half-open arc rule. A full
        // circle's seam is no vertex: the ray meets it like any other point (#21213).
        let seam_only = matches!(*shape, Shape::Round { sweep, .. } if sweep >= TAU - 1e-12);
        if !seam_only && endpoints(shape).iter().any(|q| (q.y - p.y).abs() <= tol) {
            return None;
        }
        match *shape {
            Shape::Line { a, b } => {
                if (a.y > p.y) != (b.y > p.y) {
                    let x = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
                    if (x - p.x).abs() <= tol {
                        return None;
                    }
                    crossings += usize::from(x > p.x);
                }
            }
            Shape::Round { c, r, start, sweep } => {
                let y = (p.y - c.y) / r;
                if (y.abs() - 1.0).abs() <= tol / r {
                    return None;
                }
                if y.abs() < 1.0 {
                    let angle = y.det_asin();
                    for theta in [angle, std::f64::consts::PI - angle] {
                        let off = (theta - start).rem_euclid(TAU);
                        if seam_only || off < sweep {
                            let x = c.x + r * theta.det_cos();
                            if (x - p.x).abs() <= tol {
                                return None;
                            }
                            crossings += usize::from(x > p.x);
                        }
                    }
                }
            }
        }
    }
    Some(crossings % 2 == 1)
}
/// For each round shape, the earlier one it lies on from end to end. A round wall seen along its
/// axis projects both of its rims to one circle (#29732), which the link holds twice. The earlier
/// one is never a copy itself: a shape within the tolerance of a copy alone stands for itself.
fn drawn_before(shapes: &[Shape]) -> Vec<Option<usize>> {
    let same = |a: &Shape, b: &Shape| match (*a, *b) {
        (Shape::Round { c, r, sweep, .. }, Shape::Round { c: d, r: s, sweep: other, .. }) => {
            let tol = (r * 1e-10).max(1e-7);
            c.dist(d) <= tol
                && (r - s).abs() <= tol
                && (sweep - other).abs() * r <= tol
                && (sweep >= TAU - 1e-12 || endpoints(a).iter().zip(endpoints(b)).all(|(p, q)| p.dist(q) <= tol))
        }
        _ => false,
    };
    // Projected faces have at most a few hundred curves; the search stays small.
    if shapes.len() > 4096 {
        return vec![None; shapes.len()];
    }
    let mut copies: Vec<Option<usize>> = Vec::new();
    for shape in shapes {
        let first = shapes.iter().zip(&copies).position(|(earlier, copy)| copy.is_none() && same(shape, earlier));
        copies.push(first);
    }
    copies
}
fn boundaries(curves: &[LCurve], pts: &[Vec2]) -> Option<Vec<Boundary>> {
    let get = |i| pts.get(i).copied();
    let mut shapes = Vec::new();
    let mut ends = Vec::new();
    let mut incidence = vec![Vec::new(); pts.len()];
    for curve in curves {
        let (shape, ep) = match *curve {
            LCurve::Line(a, b) => (Shape::Line { a: get(a)?, b: get(b)? }, Some((a, b))),
            LCurve::Arc(c, a, b) => {
                let (c, a_pos, b_pos) = (get(c)?, get(a)?, get(b)?);
                let sweep = ((b_pos - c).angle() - (a_pos - c).angle()).rem_euclid(TAU);
                (Shape::Round { c, r: c.dist(a_pos), start: (a_pos - c).angle(), sweep }, Some((a, b)))
            }
            LCurve::Circle(c, r) => (Shape::Round { c: get(c)?, r, start: 0.0, sweep: TAU }, None),
            // Existing free-form identity matching remains conservative and unchanged.
            _ => return None,
        };
        shapes.push(shape);
        ends.push(ep);
    }
    // A curve drawn twice bounds the face once: only its first copy is walked and compared.
    let copies = drawn_before(&shapes);
    let mut again: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, copy) in copies.iter().enumerate() {
        if let Some(first) = copy {
            again.entry(*first).or_default().push(i);
        }
    }
    for (i, (ep, copy)) in ends.iter().zip(&copies).enumerate() {
        if let (Some((a, b)), None) = (*ep, copy) {
            incidence.get_mut(a)?.push(i);
            incidence.get_mut(b)?.push(i);
        }
    }
    // Two loops that meet at one vertex share that point: four curves end there. That is a
    // valid solid's face (two joined features touching at a corner), so an even count is read
    // as loops touching, not as an ambiguous boundary. Crossings still refuse in `clear`.
    if incidence.iter().any(|v| !v.is_empty() && (v.len() != 2 && v.len() != 4)) {
        return None;
    }
    let mut visited = vec![false; curves.len()];
    let mut out = Vec::new();
    for first in 0..curves.len() {
        if *visited.get(first)? || copies.get(first)?.is_some() {
            continue;
        }
        let mut members = Vec::new();
        let mut pending = vec![first];
        while let Some(i) = pending.pop() {
            if *visited.get(i)? {
                continue;
            }
            *visited.get_mut(i)? = true;
            members.push(i);
            if let Some((a, b)) = *ends.get(i)? {
                pending.extend(incidence.get(a)?);
                pending.extend(incidence.get(b)?);
            }
        }
        let mut bounds = Aabb2::EMPTY;
        let mut signature = [0; 3];
        let mut bound_shapes = Vec::new();
        for i in &members {
            let shape = *shapes.get(*i)?;
            let mut candidates = endpoints(&shape).to_vec();
            if let Shape::Round { c, r, .. } = shape {
                for angle in [0.0, std::f64::consts::FRAC_PI_2, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2] {
                    let p = c + Vec2::from_angle(angle) * r;
                    if on(&shape, p, 1e-7) {
                        candidates.push(p);
                    }
                }
            }
            bounds.extend(candidates);
            signature[match curves.get(*i)? {
                LCurve::Line(..) => 0,
                LCurve::Arc(..) => 1,
                _ => 2,
            }] += 1;
            bound_shapes.push(shape);
        }
        let mut twice: Vec<usize> = members.iter().filter_map(|i| again.get(i)).flatten().copied().collect();
        twice.sort_unstable();
        members.extend(twice);
        out.push(Boundary { curves: members, shapes: bound_shapes, bounds, depth: 0, signature });
    }
    let scale = out.iter().map(|b| b.bounds.diagonal()).fold(1.0, f64::max);
    let tol = (scale * 1e-10).max(1e-7);
    let mut work = 0usize;
    for i in 0..out.len() {
        for j in i..out.len() {
            for (a_i, a) in out.get(i)?.shapes.iter().enumerate() {
                for (b_i, b) in out.get(j)?.shapes.iter().enumerate() {
                    if i == j && a_i >= b_i {
                        continue;
                    }
                    work += 1;
                    if work > 262_144 {
                        return None;
                    }
                    let mut shared = Vec::new();
                    if i == j {
                        let ai = *out.get(i)?.curves.get(a_i)?;
                        let bi = *out.get(j)?.curves.get(b_i)?;
                        if let (Some((a0, a1)), Some((b0, b1))) = (*ends.get(ai)?, *ends.get(bi)?) {
                            for point in [a0, a1] {
                                if point == b0 || point == b1 {
                                    shared.push(get(point)?);
                                }
                            }
                        }
                    }
                    if !clear(a, b, &shared, tol, i != j) {
                        return None;
                    }
                }
            }
        }
    }
    for i in 0..out.len() {
        let mut depth = 0;
        for j in 0..out.len() {
            if i == j {
                continue;
            }
            // The first point of loop `i` the ray test decides: a point level with a vertex of
            // loop `j` is ambiguous, so the other curves of loop `i` are tried too (#21213).
            let other = out.get(j)?;
            let inside = out
                .get(i)?
                .shapes
                .iter()
                .flat_map(|shape| {
                    let (_, end) = shape.range();
                    [0.317, 0.613, 0.823].map(|t| shape.point(end * t))
                })
                .find_map(|p| contains(other, p, tol))?;
            depth += usize::from(inside);
        }
        out.get_mut(i)?.depth = depth;
    }
    Some(out)
}

/// Whether more than two curves end at one point of the layout: loops of the boundary touch
/// there (two inner outlines of a face that meet at a corner, #20619).
pub(super) fn meets_at_corner(curves: &[LCurve], points: usize) -> bool {
    let mut ends = vec![0usize; points];
    for curve in curves {
        if let LCurve::Line(a, b) | LCurve::Arc(_, a, b) = *curve {
            for p in [a, b] {
                if let Some(n) = ends.get_mut(p) {
                    *n += 1;
                }
            }
        }
    }
    ends.iter().any(|n| *n > 2)
}

/// How deep the loop each curve of a face's boundary is on lies: 0 for the outer loop, 1 for a
/// hole. `None` when the loops can't be told apart. One loop alone is the outer one whatever its
/// curves are, also the free-form ones [`boundaries`] does not read.
pub(super) fn depths(curves: &[LCurve], pts: &[Vec2]) -> Option<Vec<usize>> {
    let mut depths = vec![0; curves.len()];
    if let Some(loops) = boundaries(curves, pts) {
        for loop_ in &loops {
            for i in &loop_.curves {
                *depths.get_mut(*i)? = loop_.depth;
            }
        }
        return Some(depths);
    }
    one_chain(curves, pts.len()).then_some(depths)
}

/// Whether the curves hang together end to end. A circle or an ellipse has no ends, so it is a
/// loop of its own.
fn one_chain(curves: &[LCurve], points: usize) -> bool {
    let ends = |curve: &LCurve| match *curve {
        LCurve::Line(a, b) | LCurve::Arc(_, a, b) | LCurve::Conic(a, b, ..) | LCurve::Spline(a, b, _, _, _, _, false, _) => Some([a, b]),
        LCurve::Circle(..) | LCurve::Ellipse(..) | LCurve::Spline(.., true, _) => None,
    };
    let mut at = vec![Vec::new(); points];
    for (i, curve) in curves.iter().enumerate() {
        for p in ends(curve).into_iter().flatten() {
            if let Some(here) = at.get_mut(p) {
                here.push(i);
            }
        }
    }
    let mut reached = vec![false; curves.len()];
    let mut pending = vec![0];
    while let Some(i) = pending.pop() {
        let (Some(seen), Some(curve)) = (reached.get_mut(i), curves.get(i)) else { continue };
        if !std::mem::replace(seen, true) {
            // Each point hands on its curves once.
            for p in ends(curve).into_iter().flatten() {
                pending.extend(at.get_mut(p).map(std::mem::take).unwrap_or_default());
            }
        }
    }
    reached.iter().all(|seen| *seen)
}

pub(super) fn valid(curves: &[LCurve], points: &[Vec2]) -> bool {
    boundaries(curves, points).is_some()
}

/// How many of the loops lie in no other: a face has one, pieces of a face have one each. `None`
/// for curves that are no closed loops, or that this module does not read.
pub(super) fn outlines(curves: &[LCurve], points: &[Vec2]) -> Option<usize> {
    Some(boundaries(curves, points)?.iter().filter(|b| b.depth == 0).count())
}

/// Which loop of the boundary each point is on, before and now, and where on it. `now` says for each
/// old curve which fresh one it is, where that is known: a loop with all its curves known is told by
/// them, any other by where it lies in the outline and how large it is there.
pub(super) fn roles(old_curves: &[LCurve], a: &[Vec2], fresh_curves: &[LCurve], b: &[Vec2], now: &[Option<usize>]) -> Option<Roles> {
    let (previous, incoming) = (boundaries(old_curves, a)?, boundaries(fresh_curves, b)?);
    if previous.len() != incoming.len() {
        return None;
    }
    let bounds = |loops: &[Boundary]| loops.iter().fold(Aabb2::EMPTY, |a, x| a.union(&x.bounds));
    let (outer_a, outer_b) = (bounds(&previous), bounds(&incoming));
    let mut mapping = Vec::new();
    let mut used = vec![false; incoming.len()];
    let mut sorted: Vec<Option<Vec<usize>>> = vec![None; incoming.len()];
    for x in &previous {
        let known: Option<Vec<usize>> = x.curves.iter().map(|k| now.get(*k).copied().flatten()).collect();
        let i = if let Some(mut x_curves) = known {
            // Curves are already in 1-to-1 persistent edge-name order (#18711, #25219), or are the
            // halves of a hole that was found again (#45331): each loop keeps its identity across
            // arbitrary parameter resizes or hole moves as long as the same edges still form a
            // loop at the same nesting depth.
            x_curves.sort_unstable();
            let mut found = None;
            for (i, y) in incoming.iter().enumerate() {
                if x.depth != y.depth || x.signature != y.signature || x.curves.len() != y.curves.len() {
                    continue;
                }
                // Each incoming loop's sorted curves are computed once, on first need.
                let y_curves = sorted.get_mut(i)?.get_or_insert_with(|| {
                    #[cfg(test)]
                    SORTS.with(|n| n.set(n.get() + 1));
                    let mut y_curves = y.curves.clone();
                    y_curves.sort_unstable();
                    y_curves
                });
                if x_curves == *y_curves {
                    found = Some(i);
                    break;
                }
            }
            let i = found?;
            if *used.get(i)? {
                return None;
            }
            i
        } else {
            let mut candidates: Vec<_> = incoming
                .iter()
                .enumerate()
                .filter(|(_, y)| x.depth == y.depth && x.signature == y.signature)
                .map(|(i, y)| (i, outer_a.relative(x.bounds.center()).dist(outer_b.relative(y.bounds.center()))))
                .collect();
            candidates.sort_by(|x, y| x.1.total_cmp(&y.1));
            let (i, d) = *candidates.first()?;
            if *used.get(i)? || (candidates.len() > 1 && (d >= 0.1 || candidates.get(1).is_some_and(|(_, second)| d >= second * 0.5))) {
                return None;
            }
            let y = incoming.get(i)?;
            // Preserve the conservative bound on relative boundary changes. This does
            // not mistake a stationary hole's coordinates for the outer loop's scaling.
            let old_size = outer_a.relative(x.bounds.max) - outer_a.relative(x.bounds.min);
            let new_size = outer_b.relative(y.bounds.max) - outer_b.relative(y.bounds.min);
            if old_size.dist(new_size) >= 0.1 {
                return None;
            }
            i
        };
        *used.get_mut(i)? = true;
        mapping.push(i);
    }
    let membership = |loops: &[Boundary], curves: &[LCurve], pts: &[Vec2], remap: Option<&[usize]>| -> Option<(Vec<Vec<usize>>, Vec<Vec2>)> {
        let mut roles = vec![Vec::new(); pts.len()];
        let mut coordinates = vec![Vec2::ZERO; pts.len()];
        for (i, loop_) in loops.iter().enumerate() {
            let target = remap.and_then(|m| m.get(i)).copied().unwrap_or(i);
            for curve in &loop_.curves {
                for p in curve_points(curves.get(*curve)?) {
                    if !roles.get(p)?.contains(&target) {
                        roles.get_mut(p)?.push(target);
                        *coordinates.get_mut(p)? += loop_.bounds.relative(*pts.get(p)?);
                    }
                }
            }
        }
        for (role, coordinate) in roles.iter_mut().zip(&mut coordinates) {
            if role.is_empty() {
                return None;
            }
            role.sort_unstable();
            *coordinate = *coordinate / role.len() as f64;
        }
        Some((roles, coordinates))
    };
    let ((old, old_normal), (fresh, fresh_normal)) =
        (membership(&previous, old_curves, a, Some(&mapping))?, membership(&incoming, fresh_curves, b, None)?);
    type Lines = Vec<Vec<Vec2>>;
    let line_roles = |loops: &[Boundary], curves: &[LCurve], pts: &[Vec2]| -> Option<(Lines, Lines)> {
        let mut roles = vec![Vec::new(); pts.len()];
        let mut leaving = vec![Vec::new(); pts.len()];
        for loop_ in loops {
            let size = loop_.bounds.max - loop_.bounds.min;
            for i in &loop_.curves {
                if let LCurve::Line(a, b) = *curves.get(*i)? {
                    let d = *pts.get(b)? - *pts.get(a)?;
                    let direction = Vec2::new(d.x / size.x.max(1e-9), d.y / size.y.max(1e-9)).normalized()?;
                    roles.get_mut(a)?.push(direction);
                    roles.get_mut(b)?.push(direction);
                    leaving.get_mut(a)?.push(direction);
                    leaving.get_mut(b)?.push(direction * -1.0);
                }
            }
        }
        Some((roles, leaving))
    };
    let (old_lines, old_leaving) = line_roles(&previous, old_curves, a)?;
    let (fresh_lines, fresh_leaving) = line_roles(&incoming, fresh_curves, b)?;
    Some(Roles { old, fresh, old_normal, fresh_normal, old_lines, fresh_lines, old_leaving, fresh_leaving })
}

#[cfg(test)]
#[path = "link_loops_tests.rs"]
mod tests;
