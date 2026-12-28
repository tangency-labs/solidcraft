//! The chord tolerance over a face's finished triangulation, whatever layout made it. A grid
//! divides each parameter direction within the tolerance, but on a doubly curved surface the
//! two sags add up in the middle of a cell, along its diagonal; a patch blended from its sides
//! has no lines along the surface's own directions at all. Every triangle is checked against
//! the surface (at its centroid and at the middle of each side inside the face) and the sides
//! that leave it are split in two, both triangles on them together, so the face stays
//! conforming. Sides on the face's boundary are never split: they are the edges' own nodes,
//! which the neighbouring face shares.

use crate::vec::VecExt as _;
use crate::hash::BitsMap;

use solidcore::Vec3;

use super::rot3;
use super::size::ChordAt;
use solidcore::math::det;

type Sides = BitsMap<(u32, u32), Vec<u32>>;

fn triangle_sides(tris: &[[u32; 3]]) -> Sides {
    let mut sides = Sides::with_capacity_and_hasher(tris.len() * 2, std::hash::BuildHasherDefault::default());
    for (ti, t) in tris.iter().enumerate() {
        for [a, b, _] in (0..3).map(|k| rot3(*t, k)) {
            sides.entry(key(a, b)).or_default().push(ti as u32);
        }
    }
    sides
}

pub(crate) struct Refinement {
    pub(crate) capped: bool,
    pos: Vec<Vec3>,
    sides: Option<Sides>,
    displaced: Vec<bool>,
}

impl Refinement {
    pub(crate) fn flip(&mut self, s: &super::poles::Face, chord: impl ChordAt, poles: &Poles, uv: &[[f64; 2]], tris: &mut [[u32; 3]]) {
        flip_with_pos(s, chord, poles, &self.pos, uv, tris, self.sides.take());
    }

    /// Whether actual samples on triangles affected by a displaced held node miss the chord
    /// tolerance. Only those triangles need probing before deciding to measure the whole mesh.
    pub(crate) fn boundary_has_residual(&self, s: &super::poles::Face, chord: impl ChordAt, poles: &Poles, fixed: &[Vec3], uv: &[[f64; 2]], tris: &[[u32; 3]]) -> bool {
        if !self.displaced.contains(&true) {
            return false;
        }
        let at = |i: u32| fixed.get(i as usize).copied().or_else(|| point_at(s, *uv.get(i as usize)?));
        tris.iter().filter(|t| t.iter().any(|&i| self.displaced.get(i as usize) == Some(&true))).any(|t| {
            past(s, chord, poles, uv, t, &at)
        })
    }
}

/// Limits for the final refinement pass.
pub(crate) struct RefineLimits {
    pub(crate) points: usize,
    /// The mesh export path must keep distinct chart edges distinct when it welds the seam.
    pub(crate) seam_periods: [Option<f64>; 2],
}

/// Split triangles whose curvature takes them farther than `chord` from the surface, adding
/// at most the point limit; in the box of a plan finer there, those that turn more than its facet
/// angle too ([`ChordAt::turn_over`]). For the curvature comparison use the surface point at each corner's
/// parameters where it evaluates. Held positions still determine side lengths and shape.
pub(crate) fn refine(s: &super::poles::Face, chord: impl ChordAt, poles: &Poles, fixed: &[Vec3], uv: &mut Vec<[f64; 2]>, tris: &mut Vec<[u32; 3]>, limits: RefineLimits) -> Refinement {
    let tol = chord.finest();
    let at = |q: [f64; 2]| s.derivs(q[0], q[1]).map(crate::vec::k3).map_or(Vec3::ZERO, |d| d.0);
    if !(tol.is_finite() && tol > 0.0) || tris.is_empty() {
        let pos = uv.iter().enumerate().map(|(i, q)| fixed.get(i).copied().unwrap_or_else(|| at(*q))).collect();
        return Refinement { capped: false, pos, displaced: Vec::new(), sides: None };
    }
    let mut displaced = Vec::with_capacity(fixed.len());
    let surface_boundary: Vec<Vec3> = uv.iter().zip(fixed).map(|(&q, &held)| {
        // A changed chart or a degenerate node need not evaluate here. Its held position
        // still gives the existing comparison and the mesh is not refused for this probe.
        let point = point_at(s, q).unwrap_or(held);
        displaced.push(point != held);
        point
    }).collect();
    let surface_corner = |i: u32, actual| surface_boundary.get(i as usize).copied().unwrap_or(actual);
    let mean = |qs: &[[f64; 2]]| poles.mean(qs);
    // How far the flat point `c` lies from the surface, measured along the normal at the surface
    // point of the same parameters: those parameters need not be the nearest (a straight line in
    // the parameters is no geodesic near a pole), and only the departure across the surface
    // counts. Where the normal is undefined (a pole), the whole distance.
    let off = |q: [f64; 2], c: Vec3| match s.derivs(q[0], q[1]).map(crate::vec::k3) {
        Some((p, su, sv)) => su.cross(sv).normalized().map_or_else(|| p.dist(c), |n| (p - c).dot(n).abs()),
        None => Vec3::ZERO.dist(c),
    };
    let mut pos: Vec<Vec3> = uv.iter().enumerate().map(|(i, q)| fixed.get(i).copied().unwrap_or_else(|| at(*q))).collect();
    // No side is split below this length: a surface whose parameters bend sharply (at a pole) is
    // not chased to the last bit.
    let shortest = tol * 1e-3;
    let mut sides = triangle_sides(tris);
    let initial_nodes = uv.len();
    let mut sag_of: BitsMap<(u32, u32), f64> = BitsMap::default();
    let mut quarter_sag_of: BitsMap<(u32, u32), f64> = BitsMap::default();
    let limit = uv.len().saturating_add(limits.points);
    for edge in overlapping_seam_edges(uv, fixed, &sides, poles, limits.seam_periods) {
        let Some((a, b)) = uv.get(edge.0 as usize).zip(uv.get(edge.1 as usize)) else { continue };
        // Sample the midpoint of this lift in the chart. The short route around the seam
        // can have the same endpoints, so the straight 3D chord does not choose the route.
        let middle = [a[0].midpoint(b[0]), a[1].midpoint(b[1])];
        let Some(point) = point_at(s, middle) else { continue };
        let Ok(vertex) = u32::try_from(uv.len()) else { return Refinement { capped: true, pos, displaced, sides: None } };
        if uv.len() >= limit {
            return Refinement { capped: true, pos, displaced, sides: None };
        }
        uv.push(middle);
        pos.push(point);
        split_side(tris, &mut sides, edge, vertex);
    }
    let mut queue: Vec<u32> = (0..tris.len() as u32).rev().collect();
    // Where the tolerance depends on the place, what is held to the finest first: what the limit on
    // points then leaves undivided lies out of the view the finer tolerance is for.
    if chord.varies() {
        queue.sort_by_cached_key(|&ti| {
            let [Some(a), Some(b), Some(c)] = tris.get(ti as usize)?.map(|i| pos.get(i as usize).copied()) else { return None };
            Some(chord.over([a, b, c]) <= tol)
        });
    }
    while let Some(ti) = queue.pop() {
        if uv.len() >= limit {
            return Refinement { capped: true, pos, displaced, sides: None };
        }
        let Some(&t) = tris.get(ti as usize) else { continue };
        let p = |i: u32| pos.get(i as usize).copied();
        let q = |i: u32| uv.get(i as usize).copied();
        let (Some(pa), Some(pb), Some(pc), Some(qa), Some(qb), Some(qc)) = (p(t[0]), p(t[1]), p(t[2]), q(t[0]), q(t[1]), q(t[2])) else {
            continue;
        };
        // Where the finer tolerance of a box holds, the lines the triangle was made from may be those
        // of the rest of the face: a section with an inflection passes through the middle of its
        // chord there, so the quarters of a side are looked at too. Pinned by
        // `an_inflection_in_the_box_is_divided`.
        let quarters = chord.finer_than_lines([pa, pb, pc]);
        // Sides inside the face (two triangles on them), long enough to split, with their sag.
        let mut inner: Vec<(f64, f64, (u32, u32))> = Vec::with_capacity(3);
        for [a, b, _] in (0..3).map(|k| rot3(t, k)) {
            let e = key(a, b);
            if sides.get(&e).is_none_or(|ts| ts.len() != 2) {
                continue;
            }
            let (Some(xa), Some(xb), Some(ua), Some(ub)) = (p(a), p(b), q(a), q(b)) else { continue };
            let len = xa.dist(xb);
            if len <= shortest {
                continue;
            }
            let sag = *sag_of.entry(e).or_insert_with(|| {
                off(mean(&[ua, ub]), (surface_corner(a, xa) + surface_corner(b, xb)) * 0.5)
            });
            let sag = if quarters {
                sag.max(*quarter_sag_of.entry(e).or_insert_with(|| {
                    quarter_sag(&off, &mean, [ua, ub], [surface_corner(a, xa), surface_corner(b, xb)])
                }))
            } else {
                sag
            };
            inner.push((sag, len, e));
        }
        // The surface's departure from a flat triangle is about quadratic over it: at the
        // centroid it is 4/9 of the sum of the sags at the sides' middles, which splitting a side
        // inside the face divides by four. A triangle whose middle is off splits its side inside
        // the face that sags most, while that side still contributes; what is left comes from
        // its boundary sides, which the edges' own sampling keeps within the tolerance.
        // A triangle whose corners lie on one line in (u, v) bounds no part of the face: its
        // sides' middles lie on that line too, so its children would lie on it as well and stay
        // as far off the surface, split round after round, each round a node, until the bound of
        // points (a sphere's face along a parameter line, a long helical pipe's wall: the meshes
        // of brep-bench's chain-of-three-balls-halved and helical-pipe-forty-turns did not close,
        // their triangles repeated thousands of times at one place). It is not split.
        if flat_in_uv(qa, qb, qc) {
            continue;
        }
        let tol = chord.over([pa, pb, pc]);
        // The side that turns most of those that turn more than the facet angle, where the lines the
        // triangle was made from do not hold it. Halving a side halves its turn.
        // The middle of a section with an inflection may lie on its chord, so a side that turns too
        // much and does not sag at its middle is asked at its quarters. Pinned by
        // `an_inflection_that_turns_too_much_is_divided`.
        let turned = || {
            let turn = chord.turn_over([pa, pb, pc])?;
            let over = inner.iter().filter_map(|&(sag, _, e)| {
                let (ua, ub) = (q(e.0)?, q(e.1)?);
                let angle = side_turn(s, ua, ub)?;
                let sag = if turn.exceeds(angle, sag) || !turn.exceeds(angle, f64::INFINITY) {
                    sag
                } else {
                    let (xa, xb) = (surface_corner(e.0, p(e.0)?), surface_corner(e.1, p(e.1)?));
                    *quarter_sag_of.entry(e).or_insert_with(|| quarter_sag(&off, &mean, [ua, ub], [xa, xb]))
                };
                turn.exceeds(angle, sag).then_some((angle, e))
            });
            over.max_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, e)| e)
        };
        let worst = inner.iter().max_by(|x, y| x.0.total_cmp(&y.0)).copied();
        let by_sag = match worst {
            Some((sag, _, e)) if sag > tol => Some(e),
            Some((sag, _, e)) if sag > 0.25 * tol => {
                let centroid = mean(&[qa, qb, qc]);
                let [a, b, c] = t;
                let center = (surface_corner(a, pa) + surface_corner(b, pb) + surface_corner(c, pc)) * (1.0 / 3.0);
                (off(centroid, center) > tol).then_some(e)
            }
            _ => None,
        };
        let Some(split) = by_sag.or_else(turned) else { continue };
        // Splitting a triangle's shorter side leaves a child with its long side and a wider
        // angle, and where the long side's middle lies on the surface (a section with an
        // inflection) the children flatten toward it without end. So a triangle flattened onto its
        // longest side (its widest angle past 150 degrees) splits that side, and a split never
        // goes across an obtuse triangle's shorter side: that triangle's longest side is split
        // first, and so on along the path (Rivara's longest-edge propagation, its lengths growing,
        // so it ends). Only sides inside the face are split.
        let mut split = flat_long_side(&t, &pos, &sides, shortest, 150.0).unwrap_or(split);
        let mut from = ti;
        while let Some(&across) = sides.get(&split).and_then(|ts| ts.iter().find(|&&o| o != from)) {
            match tris.get(across as usize).and_then(|o| flat_long_side(o, &pos, &sides, shortest, 90.0)) {
                Some(long) if long != split => (split, from) = (long, across),
                _ => break,
            }
        }
        // The triangle is looked at again when the split was another's, on its way.
        if from != ti {
            queue.push(ti);
        }
        let (Some(ua), Some(ub)) = (q(split.0), q(split.1)) else { continue };
        let m = mean(&[ua, ub]);
        let mi = uv.len() as u32;
        uv.push(m);
        pos.push(at(m));
        sag_of.remove(&split);
        quarter_sag_of.remove(&split);
        queue.extend(split_side(tris, &mut sides, split, mi));
    }
    // Every split appends a node and can retag sides out of triangle order.
    // Flipping needs that order, so pass the table on only if no split ran.
    Refinement { capped: false, pos, displaced, sides: (uv.len() == initial_nodes).then_some(sides) }
}

/// Chart edges that become an interior edge with extra triangle uses when the seam is welded.
fn overlapping_seam_edges(
    uv: &[[f64; 2]],
    fixed: &[Vec3],
    sides: &BitsMap<(u32, u32), Vec<u32>>,
    poles: &Poles<'_>,
    periods: [Option<f64>; 2],
) -> Vec<(u32, u32)> {
    if periods.iter().all(Option::is_none) {
        return Vec::new();
    }
    let mut by_point = BitsMap::default();
    let mut copies = BitsMap::default();
    let mut shared = crate::hash::BitsSet::default();
    let span = |a: [f64; 2], b: [f64; 2]| {
        [(a[0] - b[0]).abs(), (a[1] - b[1]).abs()]
    };
    let same_seam = |a: [f64; 2], b: [f64; 2]| {
        let turns = span(a, b).into_iter().zip(periods).map(|(delta, period)| match period {
            Some(period) => (delta / period, true),
            None => (delta, false),
        });
        let mut wrapped = false;
        for (axis, (gap, periodic)) in turns.enumerate() {
            if gap <= 1e-7 {
                continue;
            }
            if !periodic || (gap - gap.round()).abs() > 1e-7
                || poles.at(a).get(axis) != Some(&false) || poles.at(b).get(axis) != Some(&false)
            {
                return false;
            }
            wrapped = true;
        }
        wrapped
    };
    for (i, (&p, &q)) in fixed.iter().zip(uv).enumerate() {
        let Ok(i) = u32::try_from(i) else { break };
        let point = [p.x, p.y, p.z].map(|x| (x + 0.0).to_bits());
        let (first, at) = *by_point.entry(point).or_insert((i, q));
        if i != first && same_seam(q, at) {
            copies.insert(i, first);
            shared.insert(first);
        }
    }
    if shared.is_empty() {
        return Vec::new();
    }
    let mut by_ends = std::collections::BTreeMap::<_, (bool, Vec<_>)>::new();
    for (&(a, b), on) in sides {
        let (pa, pb) = (copies.get(&a).copied().unwrap_or(a), copies.get(&b).copied().unwrap_or(b));
        if pa == pb || !(shared.contains(&pa) || shared.contains(&pb)) {
            continue;
        }
        let (boundary, interior) = by_ends.entry(key(pa, pb)).or_default();
        if on.len() == 2 {
            interior.push((a, b));
        } else {
            *boundary = true;
        }
    }
    let turns = |(a, b): (u32, u32)| {
        uv.get(a as usize).zip(uv.get(b as usize)).map_or(0.0, |(&a, &b)| {
            span(a, b).into_iter().zip(periods).filter_map(|(delta, period)| Some(delta / period?)).sum::<f64>()
        })
    };
    let mut split = Vec::new();
    for (boundary, mut inner) in by_ends.into_values() {
        // Leave boundary edges shared by their neighbouring face or the other seam copy.
        // When all lifts are interior, keep the shortest lift and split the others.
        let keep = usize::from(!boundary);
        if inner.len() > keep {
            inner.sort_unstable_by(|&a, &b| turns(a).total_cmp(&turns(b)).then_with(|| a.cmp(&b)));
            split.extend(inner.into_iter().skip(keep));
        }
    }
    split
}

/// The larger distance from the surface of the two quarter points of the side from `x[0]` to `x[1]`,
/// whose ends lie at `q`, as `off` measures it.
fn quarter_sag(off: &impl Fn([f64; 2], Vec3) -> f64, mean: &impl Fn(&[[f64; 2]]) -> [f64; 2], q: [[f64; 2]; 2], x: [Vec3; 2]) -> f64 {
    let ([ua, ub], [xa, xb]) = (q, x);
    let middle = mean(&[ua, ub]);
    off(mean(&[ua, middle]), xa * 0.75 + xb * 0.25).max(off(mean(&[middle, ub]), xa * 0.25 + xb * 0.75))
}

/// How much the surface's normal turns from `a` to `b`: `None` where either end has none (a pole).
fn side_turn(s: &super::poles::Face, a: [f64; 2], b: [f64; 2]) -> Option<f64> {
    let normal = |q: [f64; 2]| {
        let (_, su, sv) = s.derivs(q[0], q[1]).map(crate::vec::k3)?;
        su.cross(sv).normalized()
    };
    let (a, b) = (normal(a)?, normal(b)?);
    Some(det::atan2(a.cross(b).len(), a.dot(b)))
}

/// Finite surface point at `q`, which may lack a regular normal at a pole.
fn point_at(s: &super::poles::Face, q: [f64; 2]) -> Option<Vec3> {
    s.derivs(q[0], q[1]).map(crate::vec::k3).map(|(p, _, _)| p).filter(|p| p.is_finite())
}

/// The farthest the finished triangles lie from the surface (mm) at their middles and their
/// sides' middles, along the surface normal there, using the held boundary positions. Also
/// counts how many of those middles could not be measured (a shared side counts twice).
pub(crate) fn worst(s: &super::poles::Face, poles: &Poles, fixed: &[Vec3], uv: &[[f64; 2]], tris: &[[u32; 3]]) -> (f64, usize) {
    let pos: Vec<Option<Vec3>> = uv.iter().enumerate().map(|(i, q)| fixed.get(i).copied().or_else(|| point_at(s, *q))).collect();
    let at = |i: u32| pos.get(i as usize).copied().flatten();
    let (mut worst, mut unmeasured) = (0.0f64, 0usize);
    for t in tris {
        for d in triangle_sag(s, poles, uv, t, &at) {
            match d {
                Some(d) => worst = worst.max(d),
                None => unmeasured += 1,
            }
        }
    }
    (worst, unmeasured)
}

/// Whether a middle of triangle `t` lies farther from the surface than `chord` allows there, or
/// cannot be measured.
fn past(s: &super::poles::Face, chord: impl ChordAt, poles: &Poles, uv: &[[f64; 2]], t: &[u32; 3], at: &impl Fn(u32) -> Option<Vec3>) -> bool {
    let [Some(a), Some(b), Some(c)] = t.map(at) else { return true };
    let tol = chord.over([a, b, c]);
    triangle_sag(s, poles, uv, t, at).into_iter().any(|d| d.is_none_or(|d| d > tol))
}

/// Whether any triangle is [`past`] the tolerance of its own place.
pub(crate) fn any_past(s: &super::poles::Face, chord: impl ChordAt, poles: &Poles, fixed: &[Vec3], uv: &[[f64; 2]], tris: &[[u32; 3]]) -> bool {
    let at = |i: u32| fixed.get(i as usize).copied().or_else(|| point_at(s, *uv.get(i as usize)?));
    tris.iter().any(|t| past(s, chord, poles, uv, t, &at))
}

fn triangle_sag(s: &super::poles::Face, poles: &Poles, uv: &[[f64; 2]], t: &[u32; 3], at: &impl Fn(u32) -> Option<Vec3>) -> [Option<f64>; 4] {
    let corner = |i: u32| Some((at(i)?, *uv.get(i as usize)?));
    let [Some((a, qa)), Some((b, qb)), Some((c, qc))] = t.map(corner) else { return [None; 4] };
    let off = |q: [f64; 2], x: Vec3| {
        let (p, su, sv) = s.derivs(q[0], q[1]).map(crate::vec::k3)?;
        let d = su.cross(sv).normalized().map_or_else(|| p.dist(x), |n| (p - x).dot(n).abs());
        d.is_finite().then_some(d)
    };
    [
        off(poles.mean(&[qa, qb, qc]), (a + b + c) * (1.0 / 3.0)),
        off(poles.mean(&[qa, qb]), (a + b) * 0.5),
        off(poles.mean(&[qb, qc]), (b + c) * 0.5),
        off(poles.mean(&[qc, qa]), (c + a) * 0.5),
    ]
}

/// Which parameter directions the surface is collapsed along at each node of a face's
/// triangulation (within `reach`): a property of the node's parameters, so it is asked once per
/// node however many triangles, sides and rounds of refinement and flipping look at it. Ported
/// from #13559, which did the same for solidcore-tess's own planner; the question itself is the
/// kernel's classifier's, asked once per iso-line ([`super::poles::Face::pole`]).
pub(crate) struct Poles<'a> {
    s: &'a super::poles::Face,
    reach: f64,
    /// The answers so far, by the node's parameters bit for bit.
    flags: std::cell::RefCell<BitsMap<[u64; 2], [bool; 2]>>,
    /// Pole questions asked of the surface, for the tests.
    #[cfg(test)]
    pub(crate) asked: std::cell::Cell<usize>,
}

impl<'a> Poles<'a> {
    /// The poles of `s`, a node within `reach` mm of one taken as one.
    pub(crate) fn new(s: &'a super::poles::Face, reach: f64) -> Self {
        Poles { s, reach, flags: std::cell::RefCell::new(BitsMap::default()), #[cfg(test)] asked: std::cell::Cell::new(0) }
    }

    /// Whether each direction is collapsed at the node of parameters `q`.
    fn at(&self, q: [f64; 2]) -> [bool; 2] {
        let key = q.map(|x| if x == 0.0 { 0 } else { x.to_bits() });
        if let Some(f) = self.flags.borrow().get(&key) {
            return *f;
        }
        #[cfg(test)]
        self.asked.set(self.asked.get() + 2);
        let f = [0, 1].map(|d| self.s.pole(q, d, self.reach));
        self.flags.borrow_mut().insert(key, f);
        f
    }

    /// The mean of parameter points, as the surface point between them: at a pole the parameter
    /// along the degenerate direction is free (the pole copy carries a neighbour's), so there the
    /// mean takes it from the other points alone.
    fn mean(&self, qs: &[[f64; 2]]) -> [f64; 2] {
        let mut free_sum = [0.0; 2];
        let mut free_cnt = [0usize; 2];
        let mut all_sum = [0.0; 2];
        for &q in qs {
            let flags = self.at(q);
            for (((all, sum), cnt), (x, pole)) in all_sum.iter_mut().zip(&mut free_sum).zip(&mut free_cnt).zip(q.into_iter().zip(flags)) {
                *all += x;
                if !pole {
                    *sum += x;
                    *cnt += 1;
                }
            }
        }
        let n = qs.len().max(1) as f64;
        [
            if free_cnt[0] > 0 { free_sum[0] / free_cnt[0] as f64 } else { all_sum[0] / n },
            if free_cnt[1] > 0 { free_sum[1] / free_cnt[1] as f64 } else { all_sum[1] / n },
        ]
    }
}

/// How small a triangle's area in (u, v) may be, against the square of its longest side there,
/// before its corners count as on one line ([`flat_in_uv`]): far above rounding, far below any
/// triangle a layout makes.
const FLAT_IN_UV: f64 = 1e-9;

/// Whether the triangle with corners `a`, `b`, `c` in (u, v) is flat there: its corners on one
/// line, its area within [`FLAT_IN_UV`] of its longest side squared.
fn flat_in_uv(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let twice = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs();
    let side = |x: [f64; 2], y: [f64; 2]| (x[0] - y[0]) * (x[0] - y[0]) + (x[1] - y[1]) * (x[1] - y[1]);
    let longest = side(a, b).max(side(b, c)).max(side(c, a));
    !(twice > 2.0 * FLAT_IN_UV * longest)
}

/// The longest side of triangle `t` when the angle opposite it is past `degrees` and the side lies
/// inside the face (two triangles on it) and is long enough to split.
fn flat_long_side(t: &[u32; 3], pos: &[Vec3], sides: &BitsMap<(u32, u32), Vec<u32>>, shortest: f64, degrees: f64) -> Option<(u32, u32)> {
    let p = |i: u32| pos.get(i as usize).copied();
    let len = |i: u32, j: u32| p(i).zip(p(j)).map(|(a, b)| a.dist(b));
    let [t0, t1, t2] = *t;
    let lengths = [len(t0, t1)?, len(t1, t2)?, len(t2, t0)?];
    let k = lengths.iter().enumerate().max_by(|i, j| i.1.total_cmp(j.1))?.0;
    let [l, a, b] = rot3(lengths, k);
    let [ta, tb, _] = rot3(*t, k);
    let side = key(ta, tb);
    let inside = sides.get(&side).is_some_and(|ts| ts.len() == 2) && l > shortest;
    let flat = a > 0.0 && b > 0.0 && (a * a + b * b - l * l) / (2.0 * a * b) < det::cos(degrees.to_radians());
    (inside && flat).then_some(side)
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

/// Move triangle `from` to `to` in the list of side `(a, b)`.
fn retag(sides: &mut BitsMap<(u32, u32), Vec<u32>>, a: u32, b: u32, from: u32, to: u32) {
    if let Some(ts) = sides.get_mut(&key(a, b)) {
        for t in ts.iter_mut().filter(|t| **t == from) {
            *t = to;
        }
    }
}

/// Split side `e` at the new point `m`: each triangle on it becomes two, in its own winding.
/// The triangles touched, old and new.
fn split_side(tris: &mut Vec<[u32; 3]>, sides: &mut BitsMap<(u32, u32), Vec<u32>>, e: (u32, u32), m: u32) -> Vec<u32> {
    let on = sides.remove(&e).unwrap_or_default();
    let mut touched = Vec::with_capacity(4);
    for ti in on {
        let Some(&t) = tris.get(ti as usize) else { continue };
        // Turn the triangle so the side comes first, as it winds: [a, b, c].
        let Some([a, b, c]) = (0..3).map(|k| rot3(t, k)).find(|[a, b, _]| key(*a, *b) == e) else { continue };
        let new = tris.len() as u32;
        if let Some(slot) = tris.get_mut(ti as usize) {
            *slot = [a, m, c];
        }
        tris.push([m, b, c]);
        retag(sides, b, c, ti, new);
        sides.entry(key(a, m)).or_default().push(ti);
        sides.entry(key(m, b)).or_default().push(new);
        let mc = sides.entry(key(m, c)).or_default();
        mc.push(ti);
        mc.push(new);
        touched.extend([ti, new]);
    }
    touched
}

/// The sharpest corner (radians) a flip may make.
const MIN_FLIP_ANGLE: f64 = 1e-3;

/// Flip the sides inside a face's triangulation (as [`refine`] takes it) where the two triangles
/// on a side lie closer along the surface the other way: their facets turn less from the surface
/// normal. A layout can leave
/// slivers standing on their long side across the surface (their corners on it, their plane across
/// it), which count several times the area under them and which no split repairs; the flip lays
/// them down. A side is flipped only when both new triangles keep the orientation of the old ones
/// in (u, v) and against the surface normal (nothing folds), and the new side and the new
/// triangles' middles stay within `tol` of the surface, or no farther than the old side's middle.
/// Sides with one triangle (the face's boundary) are never flipped.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn flip(s: &super::poles::Face, tol: f64, poles: &Poles, fixed: &[Vec3], uv: &[[f64; 2]], tris: &mut [[u32; 3]]) {
    if !(tol.is_finite() && tol > 0.0) || tris.len() < 2 {
        return;
    }
    let pos: Vec<Vec3> = uv
        .iter()
        .enumerate()
        .map(|(i, q)| fixed.get(i).copied().unwrap_or_else(|| s.derivs(q[0], q[1]).map(crate::vec::k3).map_or(Vec3::ZERO, |d| d.0)))
        .collect();
    flip_with_pos(s, tol, poles, &pos, uv, tris, None);
}

/// [`flip`] reusing the evaluated 3D vertex positions `pos` already computed by [`refine`].
fn flip_with_pos(s: &super::poles::Face, chord: impl ChordAt, poles: &Poles, pos: &[Vec3], uv: &[[f64; 2]], tris: &mut [[u32; 3]], sides: Option<Sides>) {
    let tol = chord.finest();
    if !(tol.is_finite() && tol > 0.0) || tris.len() < 2 {
        return;
    }
    let mean = |qs: &[[f64; 2]]| poles.mean(qs);
    let p = |i: u32| pos.get(i as usize).copied();
    let q = |i: u32| uv.get(i as usize).copied();
    let off = |m: [f64; 2], c: Vec3| match s.derivs(m[0], m[1]).map(crate::vec::k3) {
        Some((x, su, sv)) => su.cross(sv).normalized().map_or_else(|| x.dist(c), |n| (x - c).dot(n).abs()),
        None => Vec3::ZERO.dist(c),
    };
    // Twice the signed area in (u, v).
    let area_uv = |t: [u32; 3]| match (q(t[0]), q(t[1]), q(t[2])) {
        (Some(a), Some(b), Some(c)) => (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]),
        _ => 0.0,
    };
    // The triangle's smallest angle in 3D.
    let min_angle = |t: [u32; 3]| -> f64 {
        let (Some(a), Some(b), Some(c)) = (p(t[0]), p(t[1]), p(t[2])) else { return 0.0 };
        let angle = |o: Vec3, x: Vec3, y: Vec3| match ((x - o).normalized(), (y - o).normalized()) {
            (Some(u), Some(v)) => det::acos(u.dot(v).clamp(-1.0, 1.0)),
            _ => 0.0,
        };
        angle(a, b, c).min(angle(b, c, a)).min(angle(c, a, b))
    };
    // Centroid surface evaluation computed once per triangle: facet normal deviation, alignment
    // with surface normal (for upright check), and normal sag at the centroid.
    #[derive(Clone, Copy)]
    struct TriMetrics {
        dev: f64,
        dot_n: Option<f64>,
        off: f64,
    }
    let metrics = |t: [u32; 3]| -> TriMetrics {
        let (Some(a), Some(b), Some(c), Some(qa), Some(qb), Some(qc)) = (p(t[0]), p(t[1]), p(t[2]), q(t[0]), q(t[1]), q(t[2])) else {
            return TriMetrics { dev: 0.0, dot_n: Some(0.0), off: f64::INFINITY };
        };
        let m = mean(&[qa, qb, qc]);
        let cross_f = (b - a).cross(c - a);
        let center = (a + b + c) * (1.0 / 3.0);
        match s.derivs(m[0], m[1]).map(crate::vec::k3) {
            Some((x, su, sv)) => {
                let sn = su.cross(sv);
                let dot_n = Some(cross_f.dot(sn));
                match sn.normalized() {
                    Some(n) => {
                        let dev = cross_f.normalized().map_or(0.0, |f| det::acos(f.dot(n).abs().clamp(0.0, 1.0)));
                        TriMetrics { dev, dot_n, off: (x - center).dot(n).abs() }
                    }
                    None => TriMetrics { dev: 0.0, dot_n, off: x.dist(center) },
                }
            }
            None => TriMetrics { dev: 0.0, dot_n: None, off: Vec3::ZERO.dist(center) },
        }
    };
    let mut sides = sides.unwrap_or_else(|| triangle_sides(tris));
    let mut queue: Vec<(u32, u32)> = sides.iter().filter(|(_, ts)| ts.len() == 2).map(|(e, _)| *e).collect();
    queue.sort_unstable();
    let mut budget = tris.len().saturating_mul(8);
    // Each triangle's centroid metrics, until it is flipped.
    let mut metrics_of: Vec<Option<TriMetrics>> = vec![None; tris.len()];
    while let Some(e) = queue.pop() {
        if budget == 0 {
            break;
        }
        let Some(&[t1, t2]) = sides.get(&e).map(|v| v.as_slice()) else { continue };
        let (Some(&ta), Some(&tb)) = (tris.get(t1 as usize), tris.get(t2 as usize)) else { continue };
        // [a, b, c] on one side of a -> b, [b, a, d] on the other.
        let Some([a, b, c]) = (0..3).map(|k| rot3(ta, k)).find(|[a, b, _]| key(*a, *b) == e) else { continue };
        let Some(d) = tb.iter().copied().find(|&v| v != a && v != b) else { continue };
        if c == d || sides.contains_key(&key(c, d)) {
            continue;
        }
        let (n1, n2) = ([a, d, c], [d, b, c]);
        let sign = area_uv(ta).signum();
        if sign == 0.0 || area_uv(tb).signum() != sign || area_uv(n1) * sign <= 0.0 || area_uv(n2) * sign <= 0.0 {
            continue;
        }
        // The pair the other way must lie closer along the surface (its facets turn less from
        // the surface normal), by more than a degree: a pair within a degree of the surface is
        // left as the layout made it.
        let mut cached = |ti: u32, t: [u32; 3]| match metrics_of.get(ti as usize).copied().flatten() {
            Some(m) => m,
            None => {
                let m = metrics(t);
                if let Some(slot) = metrics_of.get_mut(ti as usize) {
                    *slot = Some(m);
                }
                m
            }
        };
        let (ma, mb) = (cached(t1, ta), cached(t2, tb));
        // A triangle facing against the surface (its corners on the surface, its facet turned
        // over: a sliver across a narrow band that the surface bends under) has folded onto its
        // neighbour, whatever its angle to the surface: any flip that turns both new triangles
        // the surface's way is better.
        let folded = |m: TriMetrics| m.dot_n.is_some_and(|v| v * sign < 0.0);
        let worse = if folded(ma) || folded(mb) { f64::INFINITY } else { ma.dev.max(mb.dev) };
        let degree = 1f64.to_radians();
        if worse < degree {
            continue;
        }
        let m1 = metrics(n1);
        if m1.dev >= worse - degree {
            continue;
        }
        let m2 = metrics(n2);
        if m2.dev >= worse - degree {
            continue;
        }
        // ... and have area in 3D (three corners on one line of a cone have none, however they
        // lie in (u, v)).
        if min_angle(n1).min(min_angle(n2)) < MIN_FLIP_ANGLE {
            continue;
        }
        if !(m1.dot_n.is_none_or(|v| v * sign > 0.0) && m2.dot_n.is_none_or(|v| v * sign > 0.0)) {
            continue;
        }
        let (Some(pa), Some(pb), Some(pc), Some(pd), Some(qa), Some(qb), Some(qc), Some(qd)) = (p(a), p(b), p(c), p(d), q(a), q(b), q(c), q(d))
        else {
            continue;
        };
        // Held to what holds for any of the four: a new triangle may reach into the box of a finer
        // plan where neither old one does. Pinned by `an_inflection_that_turns_too_much_is_divided`.
        let four = [[pa, pb, pc], [pb, pa, pd], [pa, pd, pc], [pd, pb, pc]];
        let tol = four.iter().fold(f64::INFINITY, |least, &t| least.min(chord.over(t)));
        let allowed = tol.max(off(mean(&[qa, qb]), (pa + pb) * 0.5)).max(ma.off).max(mb.off);
        let across = off(mean(&[qc, qd]), (pc + pd) * 0.5);
        if across > allowed || m1.off > allowed || m2.off > allowed {
            continue;
        }
        // Nor a triangle held to a finer tolerance than its lines with a side that is off by more at a
        // quarter of its length, as [`refine`] asks: `allowed` takes the coarser old pair's distance.
        // (A pair folded over is still undone: that shows more than any sag.) Pinned by
        // `a_flip_into_the_box_keeps_the_quarters_of_its_sides`.
        let quarters_pass = |x: [Vec3; 3], [qa, qb, qc]: [[f64; 2]; 3]| {
            let [xa, xb, xc] = x;
            !chord.finer_than_lines(x)
                || [([qa, qb], [xa, xb]), ([qb, qc], [xb, xc]), ([qc, qa], [xc, xa])]
                    .into_iter()
                    .all(|(q, x)| quarter_sag(&off, &mean, q, x) <= chord.over([xa, xb, xc]))
        };
        if worse.is_finite() && !(quarters_pass([pa, pd, pc], [qa, qd, qc]) && quarters_pass([pd, pb, pc], [qd, qb, qc])) {
            continue;
        }
        // Nor a side that turns more than the facet angle that was held ([`refine`]).
        let turn = four.iter().find_map(|&t| chord.turn_over(t));
        if turn.is_some_and(|t| {
            side_turn(s, qc, qd).is_some_and(|angle| {
                t.exceeds(angle, f64::INFINITY) && (t.exceeds(angle, across) || t.exceeds(angle, quarter_sag(&off, &mean, [qc, qd], [pc, pd])))
            })
        }) {
            continue;
        }
        budget -= 1;
        if let Some(slot) = metrics_of.get_mut(t1 as usize) {
            *slot = Some(m1);
        }
        if let Some(slot) = metrics_of.get_mut(t2 as usize) {
            *slot = Some(m2);
        }
        if let Some(slot) = tris.get_mut(t1 as usize) {
            *slot = n1;
        }
        if let Some(slot) = tris.get_mut(t2 as usize) {
            *slot = n2;
        }
        sides.remove(&e);
        sides.insert(key(c, d), vec![t1, t2]);
        // a-d moves from t2 to t1, b-c from t1 to t2.
        retag(&mut sides, a, d, t2, t1);
        retag(&mut sides, b, c, t1, t2);
        queue.extend([key(a, d), key(d, b), key(b, c), key(c, a)].into_iter().filter(|s| sides.get(s).is_some_and(|ts| ts.len() == 2)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::eval::plan::EvalSurface;

    #[test]
    fn an_unsplit_patch_passes_its_ordered_sides_to_flip() {
        let plane = EvalSurface::Plane { origin: Vec3::ZERO.into(), du: Vec3::X.into(), dv: Vec3::Y.into() };
        let face = super::super::poles::Face::new(plane, 0.0);
        let poles = Poles::new(&face, 1e-9);
        let mut uv = vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        // Holding corner 1 above the plane makes the worst slope sqrt(2) on
        // diagonal 0-2, but only 1 on 1-3. Both are within the chord tolerance.
        let fixed = [Vec3::ZERO, Vec3::X + Vec3::Z, Vec3::X + Vec3::Y, Vec3::Y];
        let mut tris = vec![[0, 1, 2], [0, 2, 3]];
        let mut rebuilt = tris.clone();
        let limits = RefineLimits { points: 8, seam_periods: [None; 2] };
        let mut result = refine(&face, 1., &poles, &fixed, &mut uv, &mut tris, limits);
        assert_eq!(result.sides.as_ref().unwrap()[&(0, 2)], [0, 1]);
        result.flip(&face, 1., &poles, &uv, &mut tris);
        assert!(result.sides.is_none());
        flip(&face, 1., &poles, &fixed, &uv, &mut rebuilt);
        assert_eq!(tris, rebuilt);
        assert!(tris.iter().all(|t| t.contains(&1) && t.contains(&3)));
    }

    /// The cubic wall (u, 0.3 u (u - 1/2)(u - 1), v), 100 mm tall in ten rows, crosses the chord of its
    /// section at the middle, and its ends turn alike, so the outside tolerance of 0.1 mm takes one
    /// column. In a box round its middle, finer to 0.001875 mm, the triangles are divided until they
    /// follow it; on the sides' middles alone they stayed 0.011 mm off.
    #[test]
    fn an_inflection_in_the_box_is_divided() {
        let y = [0.0, 0.05, -0.05, 0.0];
        let ctrl = [0.0, 100.0].into_iter().flat_map(|v| (0..4).map(move |i| [i as f64 / 3.0, y[i], v, 1.0])).collect();
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 100.0, 100.0]];
        let face = super::super::poles::Face::new(EvalSurface::nurbs([3, 1], knots, [4, 2], ctrl), 0.0);
        let at = face.derivs(0.25, 30.0).unwrap().0;
        assert!((at.x - 0.25).abs() < 1e-12 && (at.z - 30.0).abs() < 1e-12, "the wall is laid out as meant: {at:?}");
        let poles = Poles::new(&face, 1e-9);
        let mut uv: Vec<[f64; 2]> = (0..=10).flat_map(|j| [[0.0, 10.0 * f64::from(j)], [1.0, 10.0 * f64::from(j)]]).collect();
        let mut tris: Vec<[u32; 3]> = (0..10u32).flat_map(|j| [[2 * j, 2 * j + 1, 2 * j + 3], [2 * j, 2 * j + 3, 2 * j + 2]]).collect();
        let p = solidcore_record::Vec3::new;
        let within = cad_geom::Aabb3 { min: p(-2.0, -2.0, 47.0), max: p(3.0, 2.0, 53.0) };
        let tol = 0.001875;
        let rules = super::super::size::Rules {
            tol,
            max_len: f64::INFINITY,
            turn: None,
            focus: Some(super::super::size::Focus { within, tol: 0.1, turn: None }),
        };
        let done = refine(&face, &rules, &poles, &[], &mut uv, &mut tris, RefineLimits { points: 5000, seam_periods: [None; 2] });
        assert!(!done.capped, "{} points", uv.len());
        let wall = |u: f64| 0.3 * u * (u - 0.5) * (u - 1.0);
        let (mut worst, mut in_box) = (0.0f64, 0);
        for t in &tris {
            let q = t.map(|i| uv[i as usize]);
            if !rules.finer_than_lines(t.map(|i| done.pos[i as usize])) {
                continue;
            }
            in_box += 1;
            for (i, j) in (0..=8).flat_map(|i| (0..=8 - i).map(move |j| (i, j))) {
                let w = [f64::from(i) / 8.0, f64::from(j) / 8.0, f64::from(8 - i - j) / 8.0];
                let sum = |f: &dyn Fn([f64; 2]) -> f64| w[0] * f(q[0]) + w[1] * f(q[1]) + w[2] * f(q[2]);
                worst = worst.max((wall(sum(&|q| q[0])) - sum(&|q| wall(q[0]))).abs());
            }
        }
        assert!(in_box > 2, "{in_box} triangles in the box");
        assert!(worst < 2.0 * tol, "{worst} mm off in the box");
        assert!(uv.len() < 500, "only the box is divided: {} points", uv.len());
    }

    /// (#42225 review) The wall (u, y(u), v) with y = 1.2 u (1 - u)^2 (1 - 2u), 100 mm tall in ten rows,
    /// has its middle on the chord of its section, while its normal turns by 50 degrees from one end
    /// to the other. In the box of a plan finer by its facet angle alone, 30 degrees, it is divided until
    /// no side inside the face turns more; asked at the sides' middles alone it kept its one column.
    #[test]
    fn an_inflection_that_turns_too_much_is_divided() {
        let y = [0.0, 0.3, -0.2, 0.0, 0.0];
        let ctrl = [0.0, 100.0].into_iter().flat_map(|v| (0..5).map(move |i| [i as f64 / 4.0, y[i], v, 1.0])).collect();
        let knots = [[[0.0; 5], [1.0; 5]].concat(), vec![0.0, 0.0, 100.0, 100.0]];
        let face = super::super::poles::Face::new(EvalSurface::nurbs([4, 1], knots, [5, 2], ctrl), 0.0);
        let at = face.derivs(0.25, 30.0).unwrap().0;
        assert!((at.x - 0.25).abs() < 1e-12 && (at.z - 30.0).abs() < 1e-12, "the wall is laid out as meant: {at:?}");
        let poles = Poles::new(&face, 1e-9);
        let mut uv: Vec<[f64; 2]> = (0..=10).flat_map(|j| [[0.0, 10.0 * f64::from(j)], [1.0, 10.0 * f64::from(j)]]).collect();
        let mut tris: Vec<[u32; 3]> = (0..10u32).flat_map(|j| [[2 * j, 2 * j + 1, 2 * j + 3], [2 * j, 2 * j + 3, 2 * j + 2]]).collect();
        assert!(side_turn(&face, uv[0], uv[1]).unwrap().to_degrees() > 50.0);
        let p = solidcore_record::Vec3::new;
        let within = cad_geom::Aabb3 { min: p(-2.0, -2.0, 47.0), max: p(3.0, 2.0, 53.0) };
        let turn = super::super::size::Turn { angle: std::f64::consts::PI / 6.0, floor: 0.001 };
        let rules = super::super::size::Rules {
            tol: 0.5,
            max_len: f64::INFINITY,
            turn: Some(turn),
            focus: Some(super::super::size::Focus { within, tol: 0.5, turn: None }),
        };
        let mut done = refine(&face, &rules, &poles, &[], &mut uv, &mut tris, RefineLimits { points: 5000, seam_periods: [None; 2] });
        assert!(!done.capped, "{} points", uv.len());
        done.flip(&face, &rules, &poles, &uv, &mut tris);
        let wall = |u: f64| 1.2 * u * (1.0 - u) * (1.0 - u) * (1.0 - 2.0 * u);
        let sides = triangle_sides(&tris);
        let mut held = 0;
        for t in &tris {
            if (&rules).turn_over(t.map(|i| done.pos[i as usize])).is_none() {
                continue;
            }
            for [a, b, _] in (0..3).map(|k| rot3(*t, k)) {
                if sides[&key(a, b)].len() != 2 {
                    continue;
                }
                let (qa, qb) = (uv[a as usize], uv[b as usize]);
                let sag = [0.25, 0.5, 0.75].map(|w| (wall(qa[0] + w * (qb[0] - qa[0])) - wall(qa[0]) - w * (wall(qb[0]) - wall(qa[0]))).abs());
                if sag.into_iter().fold(0.0, f64::max) < 2.0 * turn.floor {
                    continue;
                }
                held += 1;
                let angle = side_turn(&face, qa, qb).unwrap();
                assert!(angle <= turn.angle, "{} degrees from {qa:?} to {qb:?}", angle.to_degrees());
            }
        }
        assert!(held > 4, "{held} sides in the box");
        assert!(uv.len() > 22 && uv.len() < 200, "only the box is divided: {} points", uv.len());
    }

    /// (#42225 review) The wall (u, 3 w^3 (w^2 - 1/4), v), w = u - 1/2, is on its section's chord at
    /// u = 0, 1/2 and 1 and lies flat at the middle. Two triangles about the line u = 1/2 turn 3 degrees from
    /// it, and flipped to the side from u = 0 to 1 not at all, with the surface on that side's middle. So
    /// the side is flipped where one tolerance holds for all, and not in a box finer than 0.0088 mm, by
    /// which the surface leaves the new side at its quarters.
    #[test]
    fn a_flip_into_the_box_keeps_the_quarters_of_its_sides() {
        let y = [0.0, 0.075, -0.1125, 0.1125, -0.075, 0.0];
        let ctrl = [0.0, 100.0].into_iter().flat_map(|v| (0..6).map(move |i| [i as f64 / 5.0, y[i], v, 1.0])).collect();
        let knots = [[[0.0; 6], [1.0; 6]].concat(), vec![0.0, 0.0, 100.0, 100.0]];
        let face = super::super::poles::Face::new(EvalSurface::nurbs([5, 1], knots, [6, 2], ctrl), 0.0);
        let at = face.derivs(0.25, 30.0).unwrap().0;
        assert!((at.y - 0.008_789_062_5).abs() < 1e-12 && (at.z - 30.0).abs() < 1e-12, "the wall is laid out as meant: {at:?}");
        let poles = Poles::new(&face, 1e-9);
        let uv = [[0.5, 49.5], [0.5, 50.5], [0.0, 50.0], [1.0, 50.0]];
        let pos = uv.map(|[u, v]| Vec3::new(u, 0.0, v));
        let old = [[0, 1, 2], [1, 0, 3]];
        let p = solidcore_record::Vec3::new;
        let within = cad_geom::Aabb3 { min: p(-2.0, -2.0, 47.0), max: p(3.0, 2.0, 53.0) };
        let flipped = |tol: f64| {
            let rules = super::super::size::Rules {
                tol,
                max_len: f64::INFINITY,
                turn: None,
                focus: Some(super::super::size::Focus { within, tol: 0.1, turn: None }),
            };
            let mut tris = old;
            flip_with_pos(&face, &rules, &poles, &pos, &uv, &mut tris, None);
            tris != old
        };
        let mut everywhere = old;
        flip(&face, 0.005, &poles, &[], &uv, &mut everywhere);
        assert_ne!(everywhere, old, "one tolerance for all: flipped");
        assert!(flipped(0.02), "a box the quarters keep to");
        assert!(!flipped(0.005), "a box they do not");
    }

    /// Refining and flipping a coarse patch of a cylinder (every sag over the tolerance, so the
    /// nodes are looked at by many triangles, sides and rounds) asks the pole question once per
    /// node and direction, not once per look. Ported from #13559.
    #[test]
    fn the_pole_question_is_asked_once_per_node() {
        use solidcore::eval::plan::EvalCurve;
        let s = EvalSurface::Revolved {
            profile: EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[3.0, 0.0, 0.0, 1.0], [3.0, 0.0, 4.0, 1.0]] },
            origin: (Vec3::ZERO).into(),
            axis: (Vec3::Z).into(),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            swap: false,
        };
        let n = 6u32;
        let mut uv: Vec<[f64; 2]> = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                uv.push([f64::from(i) / f64::from(n), 3.0 * f64::from(j) / f64::from(n)]);
            }
        }
        let mut tris: Vec<[u32; 3]> = Vec::new();
        for i in 0..n {
            for j in 0..n {
                let a = i * (n + 1) + j;
                let (b, c, d) = (a + 1, a + n + 1, a + n + 2);
                tris.push([a, c, d]);
                tris.push([a, d, b]);
            }
        }
        let s = super::super::poles::Face::new(s, 0.0);
        let poles = Poles::new(&s, 1e-9);
        let start = uv.len();
        refine(&s, 5e-2, &poles, &[], &mut uv, &mut tris, RefineLimits { points: 300, seam_periods: [None; 2] });
        flip(&s, 5e-2, &poles, &[], &uv, &mut tris);
        assert!(uv.len() > 2 * start, "{} nodes: not refined", uv.len());
        assert!(poles.asked.get() > 0);
        assert!(poles.asked.get() <= 2 * uv.len(), "{} questions for {} nodes", poles.asked.get(), uv.len());
    }
}
