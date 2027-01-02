//! The chord tolerance over a face's finished triangulation, whatever layout made it. A grid
//! divides each parameter direction within the tolerance, but on a doubly curved surface the
//! two sags add up in the middle of a cell, along its diagonal; a patch blended from its sides
//! has no lines along the surface's own directions at all. Every triangle is checked against
//! the surface (at its centroid and at the middle of each side inside the face) and the sides
//! that leave it are split in two, both triangles on them together, so the face stays
//! conforming. Sides on the face's boundary are never split: they are the edges' own nodes,
//! which the neighbouring face shares.
//!
//! Faces are planned beside each other, so a plan takes as long as its slowest face, and on a
//! long thread that is one flank with a few hundred thousand triangles. Measuring a triangle or
//! a side needs nothing of its neighbours, so a face with at least [`crate::par::SHARED`]
//! triangles has them all measured on the worker pool first ([`refine`], [`flip_with_pos`],
//! [`worst`]). The splits and the flips themselves are then made one after another, in the same
//! order as without the pool, and look again only at the triangles that changed: the mesh is the
//! same whichever way it was measured.

use crate::vec::VecExt as _;
use crate::hash::BitsMap;

use solidcore::Vec3;

use super::rot3;
use super::size::ChordAt;
use solidcore::math::det;

pub(crate) struct Refinement {
    pub(crate) capped: bool,
    pos: Vec<Vec3>,
    displaced: Vec<bool>,
    /// The triangles on every side of the refined triangulation, until [`Refinement::flip`] takes
    /// them.
    sides: Option<Sides>,
}

/// The triangles on one side of a triangulation.
#[derive(Clone, Copy, Default)]
struct Side {
    /// The first two of them. A side with more (where a face touches itself) is neither split nor
    /// flipped, so only their number is kept.
    on: [u32; 2],
    count: u32,
    /// The surface's distance from the middle of the side, where [`refine`] measured it ahead.
    sag: Option<f64>,
}

impl Side {
    /// One more triangle on the side.
    fn put(&mut self, t: u32) {
        if let Some(slot) = self.on.get_mut(self.count as usize) {
            *slot = t;
        }
        self.count = self.count.saturating_add(1);
    }

    /// Its two triangles, where the side lies inside the face.
    fn pair(&self) -> Option<[u32; 2]> {
        (self.count == 2).then_some(self.on)
    }
}

/// Every side of a triangulation, by its two nodes, the lower first.
type Sides = BitsMap<(u32, u32), Side>;

/// The sides of `tris`, each with its triangles in their order.
fn triangle_sides(tris: &[[u32; 3]]) -> Sides {
    let mut sides = Sides::with_capacity_and_hasher(tris.len() * 2, std::hash::BuildHasherDefault::default());
    for (ti, t) in tris.iter().enumerate() {
        for [a, b, _] in (0..3).map(|k| rot3(*t, k)) {
            sides.entry(key(a, b)).or_default().put(ti as u32);
        }
    }
    sides
}

/// Which parameter directions are collapsed at a node, asked by its number and its parameters.
trait PoleFlags {
    fn flags(&self, node: u32, q: [f64; 2]) -> [bool; 2];
}

/// The answers for every node of a triangulation, by its number, for the threads that measure it:
/// [`Poles`] keeps its answers where only one thread may look.
struct KnownPoles(Vec<[bool; 2]>);

impl PoleFlags for KnownPoles {
    fn flags(&self, node: u32, _: [f64; 2]) -> [bool; 2] {
        self.0.get(node as usize).copied().unwrap_or_default()
    }
}

impl PoleFlags for Poles<'_> {
    fn flags(&self, _: u32, q: [f64; 2]) -> [bool; 2] {
        self.at(q)
    }
}

/// The mean of the parameters of `nodes`, as the surface point between them: at a pole the
/// parameter along the degenerate direction is free (the pole copy carries a neighbour's), so
/// there the mean takes it from the other points alone.
fn mean<const N: usize>(poles: &impl PoleFlags, nodes: [(u32, [f64; 2]); N]) -> [f64; 2] {
    let mut free_sum = [0.0; 2];
    let mut free_cnt = [0usize; 2];
    let mut all_sum = [0.0; 2];
    for (i, q) in nodes {
        let flags = poles.flags(i, q);
        for (((all, sum), cnt), (x, pole)) in all_sum.iter_mut().zip(&mut free_sum).zip(&mut free_cnt).zip(q.into_iter().zip(flags)) {
            *all += x;
            if !pole {
                *sum += x;
                *cnt += 1;
            }
        }
    }
    let n = N.max(1) as f64;
    [
        if free_cnt[0] > 0 { free_sum[0] / free_cnt[0] as f64 } else { all_sum[0] / n },
        if free_cnt[1] > 0 { free_sum[1] / free_cnt[1] as f64 } else { all_sum[1] / n },
    ]
}

impl Refinement {
    /// [`flip`] on what [`refine`] left: its evaluated 3D positions and its sides, which it takes.
    pub(crate) fn flip(&mut self, s: &super::poles::Face, chord: impl ChordAt + Sync, poles: &Poles, uv: &[[f64; 2]], tris: &mut [[u32; 3]]) {
        flip_with_pos(s, chord, poles, &self.pos, uv, tris, self.sides.take(), None);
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

/// A face's nodes as its curvature is measured: where the surface lies at each node's parameters
/// for the first ones (the boundary's, whose held positions may lie off it), the node itself for
/// the rest.
struct Nodes<'a, C: ChordAt> {
    s: &'a super::poles::Face,
    surface_boundary: &'a [Vec3],
    uv: &'a [[f64; 2]],
    pos: &'a [Vec3],
    chord: C,
    /// No side is split below this length.
    shortest: f64,
}

impl<C: ChordAt> Nodes<'_, C> {
    /// Node `i`: its position, and its parameters.
    fn node(&self, i: u32) -> Option<(Vec3, [f64; 2])> {
        self.pos.get(i as usize).copied().zip(self.uv.get(i as usize).copied())
    }

    /// The surface at node `i`, which lies at `actual`.
    fn on_surface(&self, i: u32, actual: Vec3) -> Vec3 {
        self.surface_boundary.get(i as usize).copied().unwrap_or(actual)
    }

    /// How far the flat point `c` lies from the surface, measured along the normal at the surface
    /// point of the same parameters: those parameters need not be the nearest (a straight line in
    /// the parameters is no geodesic near a pole), and only the departure across the surface
    /// counts. Where the normal is undefined (a pole), the whole distance.
    fn off(&self, q: [f64; 2], c: Vec3) -> f64 {
        match self.s.derivs(q[0], q[1]).map(crate::vec::k3) {
            Some((p, su, sv)) => su.cross(sv).normalized().map_or_else(|| p.dist(c), |n| (p - c).dot(n).abs()),
            None => Vec3::ZERO.dist(c),
        }
    }

    /// How far the surface leaves the middle of side `e`, and the side's length; none for a side
    /// too short to split.
    fn side(&self, e: (u32, u32), known: Option<f64>, poles: &impl PoleFlags) -> Option<(f64, f64)> {
        let ((xa, ua), (xb, ub)) = self.node(e.0).zip(self.node(e.1))?;
        let len = xa.dist(xb);
        if len <= self.shortest {
            return None;
        }
        let sag = known.unwrap_or_else(|| {
            self.off(mean(poles, [(e.0, ua), (e.1, ub)]), (self.on_surface(e.0, xa) + self.on_surface(e.1, xb)) * 0.5)
        });
        Some((sag, len))
    }

    /// How far the surface leaves side `e` at its quarters ([`quarter_sag`]).
    fn side_quarters(&self, e: (u32, u32), poles: &impl PoleFlags) -> f64 {
        let ends = self.node(e.0).zip(self.node(e.1));
        ends.map_or(0.0, |((xa, ua), (xb, ub))| {
            quarter_sag(&|q, c| self.off(q, c), poles, [(e.0, ua), (e.1, ub)], [self.on_surface(e.0, xa), self.on_surface(e.1, xb)])
        })
    }

    /// The side of triangle `t` to split, where the surface leaves the triangle past the tolerance, or
    /// where one turns more than the facet angle ([`ChordAt::turn_over`]). `sag_of` gives a side's sag and length
    /// ([`Self::side`]), `quarter` its sag at its quarters ([`Self::side_quarters`]).
    fn split(&self, t: [u32; 3], sides: &Sides, poles: &impl PoleFlags, mut sag_of: impl FnMut((u32, u32), &Side) -> Option<(f64, f64)>, mut quarter: impl FnMut((u32, u32)) -> f64) -> Option<(u32, u32)> {
        let [(pa, qa), (pb, qb), (pc, qc)] = [self.node(t[0])?, self.node(t[1])?, self.node(t[2])?];
        // A triangle whose corners lie on one line in (u, v) bounds no part of the face: its
        // sides' middles lie on that line too, so its children would lie on it as well and stay
        // as far off the surface, split round after round, each round a node, until the bound of
        // points (a sphere's face along a parameter line, a long helical pipe's wall: the meshes
        // of brep-bench's chain-of-three-balls-halved and helical-pipe-forty-turns did not close,
        // their triangles repeated thousands of times at one place). It is not split.
        if flat_in_uv(qa, qb, qc) {
            return None;
        }
        // Where the finer tolerance of a box holds, the lines the triangle was made from may be those
        // of the rest of the face: a section with an inflection passes through the middle of its
        // chord there, so the quarters of a side are looked at too. Pinned by
        // `an_inflection_in_the_box_is_divided`.
        let quarters = self.chord.finer_than_lines([pa, pb, pc]);
        // The sides inside the face (two triangles on them), long enough to split, with their sag.
        let mut inner: [Option<(f64, (u32, u32))>; 3] = [None; 3];
        for (slot, k) in inner.iter_mut().zip(0..3) {
            let [a, b, _] = rot3(t, k);
            let e = key(a, b);
            let Some(side) = sides.get(&e).filter(|side| side.pair().is_some()) else { continue };
            *slot = sag_of(e, side).map(|(sag, _)| (if quarters { sag.max(quarter(e)) } else { sag }, e));
        }
        let tol = self.chord.over([pa, pb, pc]);
        // The surface's departure from a flat triangle is about quadratic over it: at the
        // centroid it is 4/9 of the sum of the sags at the sides' middles, which splitting a side
        // inside the face divides by four. A triangle whose middle is off splits its side inside
        // the face that sags most, while that side still contributes; what is left comes from
        // its boundary sides, which the edges' own sampling keeps within the tolerance.
        // (the last of equals)
        let worst = inner.iter().flatten().max_by(|x, y| x.0.total_cmp(&y.0)).copied();
        let by_sag = match worst {
            Some((sag, e)) if sag > tol => Some(e),
            Some((sag, e)) if sag > 0.25 * tol => {
                let [a, b, c] = t;
                let centroid = mean(poles, [(a, qa), (b, qb), (c, qc)]);
                let center = (self.on_surface(a, pa) + self.on_surface(b, pb) + self.on_surface(c, pc)) * (1.0 / 3.0);
                (self.off(centroid, center) > tol).then_some(e)
            }
            _ => None,
        };
        // The side that turns most of those that turn more than the facet angle, where the lines the
        // triangle was made from do not hold it. Halving a side halves its turn.
        // The middle of a section with an inflection may lie on its chord, so a side that turns too
        // much and does not sag at its middle is asked at its quarters. Pinned by
        // `an_inflection_that_turns_too_much_is_divided`.
        by_sag.or_else(|| {
            let turn = self.chord.turn_over([pa, pb, pc])?;
            let over = inner.iter().flatten().filter_map(|&(sag, e)| {
                let angle = side_turn(self.s, self.node(e.0)?.1, self.node(e.1)?.1)?;
                let sag = if turn.exceeds(angle, sag) || !turn.exceeds(angle, f64::INFINITY) { sag } else { quarter(e) };
                turn.exceeds(angle, sag).then_some((angle, e))
            });
            over.max_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, e)| e)
        })
    }
}

/// Split triangles whose curvature takes them farther than `chord` from the surface, adding
/// at most the point limit; in the box of a plan finer there, those that turn more than its facet
/// angle too ([`ChordAt::turn_over`]). For the curvature comparison use the surface point at each corner's
/// parameters where it evaluates. Held positions still determine side lengths and shape.
pub(crate) fn refine(s: &super::poles::Face, chord: impl ChordAt + Sync, poles: &Poles, fixed: &[Vec3], uv: &mut Vec<[f64; 2]>, tris: &mut Vec<[u32; 3]>, limits: RefineLimits) -> Refinement {
    let tol = chord.finest();
    let at = |q: [f64; 2]| s.derivs(q[0], q[1]).map(crate::vec::k3).map_or(Vec3::ZERO, |d| d.0);
    let mut pos: Vec<Vec3> = crate::par::runs("node positions", uv.len(), |run| {
        run.map(|i| fixed.get(i).copied().or_else(|| uv.get(i).map(|q| at(*q))).unwrap_or(Vec3::ZERO)).collect::<Vec<_>>()
    })
    .concat();
    if !(tol.is_finite() && tol > 0.0) || tris.is_empty() {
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
    // No side is split below this length: a surface whose parameters bend sharply (at a pole) is
    // not chased to the last bit.
    let shortest = tol * 1e-3;
    let mut sides = triangle_sides(tris);
    let limit = uv.len().saturating_add(limits.points);
    for edge in overlapping_seam_edges(uv, fixed, &sides, poles, limits.seam_periods) {
        let Some((a, b)) = uv.get(edge.0 as usize).zip(uv.get(edge.1 as usize)) else { continue };
        // Sample the midpoint of this lift in the chart. The short route around the seam
        // can have the same endpoints, so the straight 3D chord does not choose the route.
        let middle = [a[0].midpoint(b[0]), a[1].midpoint(b[1])];
        let Some(point) = point_at(s, middle) else { continue };
        let Ok(vertex) = u32::try_from(uv.len()) else { return Refinement { capped: true, pos, displaced, sides: Some(sides) } };
        if uv.len() >= limit {
            return Refinement { capped: true, pos, displaced, sides: Some(sides) };
        }
        uv.push(middle);
        pos.push(point);
        split_side(tris, &mut sides, edge, vertex);
    }
    // On a big face every side and every triangle is measured here, on the pool: `settled` holds
    // whether a triangle needs no split, until a split changes it.
    let mut settled: Vec<bool> = Vec::new();
    if let Some(known) = poles.known(uv, tris) {
        let nodes = Nodes { s, surface_boundary: &surface_boundary, uv: uv.as_slice(), pos: &pos, chord, shortest };
        let mut inside: Vec<((u32, u32), &mut Side)> = sides.iter_mut().filter(|(_, side)| side.pair().is_some()).map(|(e, side)| (*e, side)).collect();
        let sags = crate::par::runs("side sags", inside.len(), |run| {
            inside.get(run).unwrap_or_default().iter().map(|(e, _)| nodes.side(*e, None, &known).map(|(sag, _)| sag)).collect::<Vec<_>>()
        });
        for ((_, side), sag) in inside.iter_mut().zip(sags.into_iter().flatten()) {
            side.sag = sag;
        }
        settled = crate::par::runs("triangle sags", tris.len(), |run| {
            let split = |t: &[u32; 3]| nodes.split(*t, &sides, &known, |e, side| nodes.side(e, side.sag, &known), |e| nodes.side_quarters(e, &known));
            tris.get(run).unwrap_or_default().iter().map(|t| split(t).is_none()).collect::<Vec<_>>()
        })
        .concat();
    }
    let mut sag_of: BitsMap<(u32, u32), f64> = BitsMap::default();
    let mut quarter_sag_of: BitsMap<(u32, u32), f64> = BitsMap::default();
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
            return Refinement { capped: true, pos, displaced, sides: Some(sides) };
        }
        if settled.get(ti as usize) == Some(&true) {
            continue;
        }
        let Some(&t) = tris.get(ti as usize) else { continue };
        let nodes = Nodes { s, surface_boundary: &surface_boundary, uv: uv.as_slice(), pos: &pos, chord, shortest };
        #[cfg(test)]
        poles.looks.set(poles.looks.get() + 1);
        let split = nodes.split(t, &sides, poles, |e, side| {
            let known = side.sag.or_else(|| sag_of.get(&e).copied());
            let measured = nodes.side(e, known, poles)?;
            if known.is_none() {
                sag_of.insert(e, measured.0);
            }
            Some(measured)
        }, |e| *quarter_sag_of.entry(e).or_insert_with(|| nodes.side_quarters(e, poles)));
        let Some(split) = split else { continue };
        // Splitting a triangle's shorter side leaves a child with its long side and a wider
        // angle, and where the long side's middle lies on the surface (a section with an
        // inflection) the children flatten toward it without end. So a triangle flattened onto its
        // longest side (its widest angle past 150 degrees) splits that side, and a split never
        // goes across an obtuse triangle's shorter side: that triangle's longest side is split
        // first, and so on along the path (Rivara's longest-edge propagation, its lengths growing,
        // so it ends). Only sides inside the face are split.
        let mut split = flat_long_side(&t, &pos, &sides, shortest, 150.0).unwrap_or(split);
        let mut from = ti;
        while let Some(across) = sides.get(&split).and_then(|side| side.pair()?.into_iter().find(|&o| o != from)) {
            match tris.get(across as usize).and_then(|o| flat_long_side(o, &pos, &sides, shortest, 90.0)) {
                Some(long) if long != split => (split, from) = (long, across),
                _ => break,
            }
        }
        // The triangle is looked at again when the split was another's, on its way.
        if from != ti {
            queue.push(ti);
        }
        let (Some(&ua), Some(&ub)) = (uv.get(split.0 as usize), uv.get(split.1 as usize)) else { continue };
        let m = mean(poles, [(split.0, ua), (split.1, ub)]);
        let mi = uv.len() as u32;
        uv.push(m);
        pos.push(at(m));
        sag_of.remove(&split);
        quarter_sag_of.remove(&split);
        let changed = split_side(tris, &mut sides, split, mi);
        for t in &changed {
            if let Some(done) = settled.get_mut(*t as usize) {
                *done = false;
            }
        }
        queue.extend(changed);
    }
    Refinement { capped: false, pos, displaced, sides: Some(sides) }
}

/// Chart edges that become an interior edge with extra triangle uses when the seam is welded.
fn overlapping_seam_edges(
    uv: &[[f64; 2]],
    fixed: &[Vec3],
    sides: &Sides,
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
        if on.pair().is_some() {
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
/// whose ends are the nodes `q`, as `off` measures it.
fn quarter_sag(off: &impl Fn([f64; 2], Vec3) -> f64, poles: &impl PoleFlags, q: [(u32, [f64; 2]); 2], x: [Vec3; 2]) -> f64 {
    let ([a, b], [xa, xb]) = (q, x);
    // The middle is no node, so its quarters are taken beside it: next to an end at a pole, along the
    // parameter that the middle has (the end's own is free there).
    let middle = mean(poles, [a, b]);
    let beside = |(i, q): (u32, [f64; 2])| {
        let free = poles.flags(i, q);
        let at = |d: usize| match (free.get(d), q.get(d), middle.get(d)) {
            (Some(false), Some(&end), Some(&m)) => end.midpoint(m),
            (_, _, m) => m.copied().unwrap_or_default(),
        };
        [at(0), at(1)]
    };
    off(beside(a), xa * 0.75 + xb * 0.25).max(off(beside(b), xa * 0.25 + xb * 0.75))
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
    let pos: Vec<Option<Vec3>> = crate::par::runs("node positions", uv.len(), |run| {
        run.map(|i| fixed.get(i).copied().or_else(|| point_at(s, *uv.get(i)?))).collect::<Vec<_>>()
    })
    .concat();
    let at = |i: u32| pos.get(i as usize).copied().flatten();
    let farthest = |(worst, unmeasured): (f64, usize), d: Option<f64>| match d {
        Some(d) => (worst.max(d), unmeasured),
        None => (worst, unmeasured + 1),
    };
    let Some(known) = poles.known(uv, tris) else {
        return tris.iter().flat_map(|t| triangle_sag(s, poles, uv, t, &at)).fold((0.0f64, 0usize), farthest);
    };
    crate::par::runs("finished sags", tris.len(), |run| {
        tris.get(run).unwrap_or_default().iter().flat_map(|t| triangle_sag(s, &known, uv, t, &at)).fold((0.0f64, 0usize), farthest)
    })
    .into_iter()
    .fold((0.0f64, 0usize), |(worst, unmeasured), (w, u)| (worst.max(w), unmeasured + u))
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

fn triangle_sag(s: &super::poles::Face, poles: &impl PoleFlags, uv: &[[f64; 2]], t: &[u32; 3], at: &impl Fn(u32) -> Option<Vec3>) -> [Option<f64>; 4] {
    let corner = |i: u32| Some((at(i)?, (i, *uv.get(i as usize)?)));
    let [Some((a, qa)), Some((b, qb)), Some((c, qc))] = t.map(corner) else { return [None; 4] };
    let off = |q: [f64; 2], x: Vec3| {
        let (p, su, sv) = s.derivs(q[0], q[1]).map(crate::vec::k3)?;
        let d = su.cross(sv).normalized().map_or_else(|| p.dist(x), |n| (p - x).dot(n).abs());
        d.is_finite().then_some(d)
    };
    [
        off(mean(poles, [qa, qb, qc]), (a + b + c) * (1.0 / 3.0)),
        off(mean(poles, [qa, qb]), (a + b) * 0.5),
        off(mean(poles, [qb, qc]), (b + c) * 0.5),
        off(mean(poles, [qc, qa]), (c + a) * 0.5),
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
    /// Triangles from which a face is measured ahead, on the worker pool.
    ahead: usize,
    /// Pole questions asked of the surface, for the tests.
    #[cfg(test)]
    pub(crate) asked: std::cell::Cell<usize>,
    /// Triangles and sides looked at one after another, for the tests.
    #[cfg(test)]
    looks: std::cell::Cell<usize>,
}

impl<'a> Poles<'a> {
    /// The poles of `s`, a node within `reach` mm of one taken as one.
    pub(crate) fn new(s: &'a super::poles::Face, reach: f64) -> Self {
        Poles { s, reach, flags: std::cell::RefCell::new(BitsMap::default()), ahead: crate::par::SHARED, #[cfg(test)] asked: std::cell::Cell::new(0), #[cfg(test)] looks: std::cell::Cell::new(0) }
    }

    /// Whether each direction is collapsed at the node of parameters `q`.
    fn at(&self, q: [f64; 2]) -> [bool; 2] {
        self.kept(q, || Some([0, 1].map(|d| self.s.pole(q, d, self.reach)))).unwrap_or_default()
    }

    /// The answers kept for the node of parameters `q`, or the ones `ask` gives, kept from then on.
    fn kept(&self, q: [f64; 2], ask: impl FnOnce() -> Option<[bool; 2]>) -> Option<[bool; 2]> {
        let key = q.map(|x| if x == 0.0 { 0 } else { x.to_bits() });
        if let Some(f) = self.flags.borrow().get(&key) {
            return Some(*f);
        }
        #[cfg(test)]
        self.asked.set(self.asked.get() + 2);
        let f = ask()?;
        self.flags.borrow_mut().insert(key, f);
        Some(f)
    }

    /// The answers for the nodes `uv` of the triangles `tris`, by their number, where there are
    /// enough triangles to measure them ahead. None as well where the kernel cannot tell at some
    /// node: a face is refused for such a node once a pass asks about it, so which ones are asked
    /// about is left to the passes themselves.
    fn known(&self, uv: &[[f64; 2]], tris: &[[u32; 3]]) -> Option<KnownPoles> {
        if tris.len() < self.ahead {
            return None;
        }
        let mut known: Vec<Option<[bool; 2]>> = vec![None; uv.len()];
        for &i in tris.iter().flatten() {
            let Some((slot, q)) = known.get_mut(i as usize).zip(uv.get(i as usize)) else { continue };
            if slot.is_none() {
                *slot = Some(self.kept(*q, || self.s.told(*q, self.reach))?);
            }
        }
        Some(KnownPoles(known.into_iter().map(Option::unwrap_or_default).collect()))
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
fn flat_long_side(t: &[u32; 3], pos: &[Vec3], sides: &Sides, shortest: f64, degrees: f64) -> Option<(u32, u32)> {
    let p = |i: u32| pos.get(i as usize).copied();
    let len = |i: u32, j: u32| p(i).zip(p(j)).map(|(a, b)| a.dist(b));
    let [t0, t1, t2] = *t;
    let lengths = [len(t0, t1)?, len(t1, t2)?, len(t2, t0)?];
    let k = lengths.iter().enumerate().max_by(|i, j| i.1.total_cmp(j.1))?.0;
    let [l, a, b] = rot3(lengths, k);
    let [ta, tb, _] = rot3(*t, k);
    let side = key(ta, tb);
    let inside = sides.get(&side).is_some_and(|on| on.pair().is_some()) && l > shortest;
    let flat = a > 0.0 && b > 0.0 && (a * a + b * b - l * l) / (2.0 * a * b) < det::cos(degrees.to_radians());
    (inside && flat).then_some(side)
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

/// Move triangle `from` to `to` in the list of side `(a, b)`.
fn retag(sides: &mut Sides, a: u32, b: u32, from: u32, to: u32) {
    if let Some(side) = sides.get_mut(&key(a, b)) {
        for t in side.on.iter_mut().zip(0..side.count).map(|(t, _)| t).filter(|t| **t == from) {
            *t = to;
        }
    }
}

/// Split side `e` at the new point `m`: each triangle on it becomes two, in its own winding.
/// The triangles touched, old and new.
fn split_side(tris: &mut Vec<[u32; 3]>, sides: &mut Sides, e: (u32, u32), m: u32) -> Vec<u32> {
    let on = sides.remove(&e).and_then(|side| side.pair());
    let mut touched = Vec::with_capacity(4);
    for ti in on.into_iter().flatten() {
        let Some(&t) = tris.get(ti as usize) else { continue };
        // Turn the triangle so the side comes first, as it winds: [a, b, c].
        let Some([a, b, c]) = (0..3).map(|k| rot3(t, k)).find(|[a, b, _]| key(*a, *b) == e) else { continue };
        let new = tris.len() as u32;
        if let Some(slot) = tris.get_mut(ti as usize) {
            *slot = [a, m, c];
        }
        tris.push([m, b, c]);
        retag(sides, b, c, ti, new);
        sides.entry(key(a, m)).or_default().put(ti);
        sides.entry(key(m, b)).or_default().put(new);
        let mc = sides.entry(key(m, c)).or_default();
        mc.put(ti);
        mc.put(new);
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
    flip_with_pos(s, tol, poles, &positions(s, fixed, uv), uv, tris, None, None);
}

/// Mend the triangles of a face with a pole that face against the surface, by [`flip`]'s own
/// flips and no others, before [`refine`] splits their sides. A side into the pole is a straight
/// line in (u, v) from one end of the pole's collapsed side, but in space it runs along the
/// parameter line of its other end. A node between the two lies on one side of it in (u, v) and on
/// the other in space, so its triangle is wound right in (u, v) and turned over in space. A split
/// of that side stands on the parameter line in space, past the node in (u, v) too, and leaves
/// triangles that no flip can mend. A face with no such triangle, or no pole, is left as it is.
pub(crate) fn unfold(s: &super::poles::Face, chord: impl ChordAt + Sync, poles: &Poles, fixed: &[Vec3], uv: &[[f64; 2]], tris: &mut [[u32; 3]]) {
    // Asked of the triangles at the pole alone: they are few, and the fold starts at one of them.
    let pole: Vec<bool> = fixed.iter().zip(uv).map(|(_, q)| poles.at(*q).contains(&true)).collect();
    if !pole.contains(&true) {
        return;
    }
    let at = |i: u32| fixed.get(i as usize).copied().or_else(|| point_at(s, *uv.get(i as usize)?));
    let turned = |&[a, b, c]: &[u32; 3]| -> Option<bool> {
        let (qa, qb, qc) = (*uv.get(a as usize)?, *uv.get(b as usize)?, *uv.get(c as usize)?);
        let area = (qb[0] - qa[0]) * (qc[1] - qa[1]) - (qb[1] - qa[1]) * (qc[0] - qa[0]);
        let m = mean(poles, [(a, qa), (b, qb), (c, qc)]);
        let (_, su, sv) = s.derivs(m[0], m[1]).map(crate::vec::k3)?;
        let (pa, pb, pc) = (at(a)?, at(b)?, at(c)?);
        Some((pb - pa).cross(pc - pa).dot(su.cross(sv)) * area < 0.0)
    };
    let at_pole = |t: &&[u32; 3]| t.iter().any(|&i| pole.get(i as usize) == Some(&true));
    let folds: Vec<(u32, u32)> =
        tris.iter().filter(at_pole).filter(|t| turned(t) == Some(true)).flat_map(|t| (0..3).map(|k| rot3(*t, k))).map(|[a, b, _]| key(a, b)).collect();
    if !folds.is_empty() {
        flip_with_pos(s, chord, poles, &positions(s, fixed, uv), uv, tris, None, Some(folds));
    }
}

/// Every node's point: the held ones, then the surface's at the node's parameters.
fn positions(s: &super::poles::Face, fixed: &[Vec3], uv: &[[f64; 2]]) -> Vec<Vec3> {
    uv.iter()
        .enumerate()
        .map(|(i, q)| fixed.get(i).copied().unwrap_or_else(|| s.derivs(q[0], q[1]).map(crate::vec::k3).map_or(Vec3::ZERO, |d| d.0)))
        .collect()
}

/// A triangle against the surface at its centroid, evaluated once per triangle.
#[derive(Clone, Copy)]
struct TriMetrics {
    /// The angle between its facet and the surface.
    dev: f64,
    /// Its facet's normal along the surface's, for its side of the surface.
    dot_n: Option<f64>,
    /// How far its centroid lies from the surface, along the normal there.
    off: f64,
}

/// Two triangles that would take the place of the two on a side.
struct Flipped {
    tris: [[u32; 3]; 2],
    metrics: [TriMetrics; 2],
}

/// What a flip is judged by: the nodes of the triangulation and the surface under it. No
/// question asks about any triangle but the ones given, so any thread can answer it.
struct Flips<'a, P: PoleFlags, C: ChordAt> {
    s: &'a super::poles::Face,
    chord: C,
    poles: &'a P,
    pos: &'a [Vec3],
    uv: &'a [[f64; 2]],
    /// Only a pair with a triangle facing against the surface is flipped ([`unfold`]).
    only_folds: bool,
}

impl<P: PoleFlags, C: ChordAt> Flips<'_, P, C> {
    fn p(&self, i: u32) -> Option<Vec3> {
        self.pos.get(i as usize).copied()
    }

    fn q(&self, i: u32) -> Option<[f64; 2]> {
        self.uv.get(i as usize).copied()
    }

    fn off(&self, m: [f64; 2], c: Vec3) -> f64 {
        match self.s.derivs(m[0], m[1]).map(crate::vec::k3) {
            Some((x, su, sv)) => su.cross(sv).normalized().map_or_else(|| x.dist(c), |n| (x - c).dot(n).abs()),
            None => Vec3::ZERO.dist(c),
        }
    }

    /// Twice the signed area in (u, v).
    fn area_uv(&self, t: [u32; 3]) -> f64 {
        match (self.q(t[0]), self.q(t[1]), self.q(t[2])) {
            (Some(a), Some(b), Some(c)) => (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]),
            _ => 0.0,
        }
    }

    /// The triangle's smallest angle in 3D.
    fn min_angle(&self, t: [u32; 3]) -> f64 {
        let (Some(a), Some(b), Some(c)) = (self.p(t[0]), self.p(t[1]), self.p(t[2])) else { return 0.0 };
        let angle = |o: Vec3, x: Vec3, y: Vec3| match ((x - o).normalized(), (y - o).normalized()) {
            (Some(u), Some(v)) => det::acos(u.dot(v).clamp(-1.0, 1.0)),
            _ => 0.0,
        };
        angle(a, b, c).min(angle(b, c, a)).min(angle(c, a, b))
    }

    fn metrics(&self, t: [u32; 3]) -> TriMetrics {
        let (Some(a), Some(b), Some(c), Some(qa), Some(qb), Some(qc)) = (self.p(t[0]), self.p(t[1]), self.p(t[2]), self.q(t[0]), self.q(t[1]), self.q(t[2])) else {
            return TriMetrics { dev: 0.0, dot_n: Some(0.0), off: f64::INFINITY };
        };
        let m = mean(self.poles, [(t[0], qa), (t[1], qb), (t[2], qc)]);
        let cross_f = (b - a).cross(c - a);
        let center = (a + b + c) * (1.0 / 3.0);
        match self.s.derivs(m[0], m[1]).map(crate::vec::k3) {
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
    }

    /// The flip of the side a-b between `ta` (a, b, c) and `tb` (b, a, d), where it is one that
    /// brings the pair closer along the surface. `of` gives the metrics of the first or the
    /// second triangle of the pair.
    fn flip(&self, [a, b, c, d]: [u32; 4], [ta, tb]: [[u32; 3]; 2], mut of: impl FnMut(usize) -> TriMetrics) -> Option<Flipped> {
        let (n1, n2) = ([a, d, c], [d, b, c]);
        let sign = self.area_uv(ta).signum();
        if sign == 0.0 || self.area_uv(tb).signum() != sign || self.area_uv(n1) * sign <= 0.0 || self.area_uv(n2) * sign <= 0.0 {
            return None;
        }
        // The pair the other way must lie closer along the surface (its facets turn less from
        // the surface normal), by more than a degree: a pair within a degree of the surface is
        // left as the layout made it.
        let (ma, mb) = (of(0), of(1));
        // A triangle facing against the surface (its corners on the surface, its facet turned
        // over: a sliver across a narrow band that the surface bends under) has folded onto its
        // neighbour, whatever its angle to the surface: any flip that turns both new triangles
        // the surface's way is better.
        let folded = |m: TriMetrics| m.dot_n.is_some_and(|v| v * sign < 0.0);
        let worse = if folded(ma) || folded(mb) { f64::INFINITY } else { ma.dev.max(mb.dev) };
        let degree = 1f64.to_radians();
        if worse < degree || (self.only_folds && worse.is_finite()) {
            return None;
        }
        let m1 = self.metrics(n1);
        if m1.dev >= worse - degree {
            return None;
        }
        let m2 = self.metrics(n2);
        if m2.dev >= worse - degree {
            return None;
        }
        // ... and have area in 3D (three corners on one line of a cone have none, however they
        // lie in (u, v)).
        if self.min_angle(n1).min(self.min_angle(n2)) < MIN_FLIP_ANGLE {
            return None;
        }
        if !(m1.dot_n.is_none_or(|v| v * sign > 0.0) && m2.dot_n.is_none_or(|v| v * sign > 0.0)) {
            return None;
        }
        let (pa, pb, pc, pd) = (self.p(a)?, self.p(b)?, self.p(c)?, self.p(d)?);
        let (qa, qb, qc, qd) = (self.q(a)?, self.q(b)?, self.q(c)?, self.q(d)?);
        // Held to what holds for any of the four: a new triangle may reach into the box of a finer
        // plan where neither old one does. Pinned by `an_inflection_that_turns_too_much_is_divided`.
        let four = [[pa, pb, pc], [pb, pa, pd], [pa, pd, pc], [pd, pb, pc]];
        let tol = four.iter().fold(f64::INFINITY, |least, &t| least.min(self.chord.over(t)));
        let allowed = tol.max(self.off(mean(self.poles, [(a, qa), (b, qb)]), (pa + pb) * 0.5)).max(ma.off).max(mb.off);
        let across = self.off(mean(self.poles, [(c, qc), (d, qd)]), (pc + pd) * 0.5);
        if across > allowed || m1.off > allowed || m2.off > allowed {
            return None;
        }
        // Nor a triangle held to a finer tolerance than its lines with a side that is off by more at a
        // quarter of its length, as [`refine`] asks: `allowed` takes the coarser old pair's distance.
        // (A pair folded over is still undone: that shows more than any sag.) Pinned by
        // `a_flip_into_the_box_keeps_the_quarters_of_its_sides`.
        let sag = |q: [(u32, [f64; 2]); 2], x: [Vec3; 2]| quarter_sag(&|q, c| self.off(q, c), self.poles, q, x);
        let (a, b, c, d) = ((a, qa), (b, qb), (c, qc), (d, qd));
        let quarters_pass = |x: [Vec3; 3], [qa, qb, qc]: [(u32, [f64; 2]); 3]| {
            let [xa, xb, xc] = x;
            !self.chord.finer_than_lines(x)
                || [([qa, qb], [xa, xb]), ([qb, qc], [xb, xc]), ([qc, qa], [xc, xa])]
                    .into_iter()
                    .all(|(q, x)| sag(q, x) <= self.chord.over([xa, xb, xc]))
        };
        if worse.is_finite() && !(quarters_pass([pa, pd, pc], [a, d, c]) && quarters_pass([pd, pb, pc], [d, b, c])) {
            return None;
        }
        // Nor a side that turns more than the facet angle that was held ([`refine`]).
        let turn = four.iter().find_map(|&t| self.chord.turn_over(t));
        if turn.is_some_and(|t| {
            side_turn(self.s, qc, qd).is_some_and(|angle| {
                t.exceeds(angle, f64::INFINITY) && (t.exceeds(angle, across) || t.exceeds(angle, sag([c, d], [pc, pd])))
            })
        }) {
            return None;
        }
        // Nor a side the pair keeps that turns more, where only the new triangle on it reaches into the
        // box: [`refine`] asked the old one nothing, and does not come back. Pinned by
        // `a_flip_into_the_box_keeps_the_turn_of_the_sides_it_leaves`.
        let turns_more = |new: [Vec3; 3], old: [Vec3; 3], q: [(u32, [f64; 2]); 2], x: [Vec3; 2]| {
            self.chord.turn_over(new).filter(|_| self.chord.turn_over(old).is_none()).is_some_and(|t| {
                side_turn(self.s, q[0].1, q[1].1).is_some_and(|angle| {
                    let middle = || self.off(mean(self.poles, q), (x[0] + x[1]) * 0.5);
                    t.exceeds(angle, f64::INFINITY) && (t.exceeds(angle, middle()) || t.exceeds(angle, sag(q, x)))
                })
            })
        };
        let [old1, old2, new1, new2] = four;
        if worse.is_finite()
            && turn.is_some()
            && (turns_more(new1, old1, [c, a], [pc, pa])
                || turns_more(new1, old2, [a, d], [pa, pd])
                || turns_more(new2, old2, [d, b], [pd, pb])
                || turns_more(new2, old1, [b, c], [pb, pc]))
        {
            return None;
        }
        Some(Flipped { tris: [n1, n2], metrics: [m1, m2] })
    }
}

/// The corners [a, b, c, d] of the two triangles on side `e`: [a, b, c] on one side of a -> b as
/// `ta` winds, [b, a, d] on the other.
fn corners(e: (u32, u32), ta: [u32; 3], tb: [u32; 3]) -> Option<[u32; 4]> {
    let [a, b, c] = (0..3).map(|k| rot3(ta, k)).find(|[a, b, _]| key(*a, *b) == e)?;
    let d = tb.into_iter().find(|&v| v != a && v != b)?;
    (c != d).then_some([a, b, c, d])
}

/// A side waiting for its first look, with the triangles it had when the flipping began.
struct Waiting {
    side: (u32, u32),
    on: [u32; 2],
    /// Judged ahead: it is not flipped while its triangles are those.
    settled: bool,
}

/// [`flip`] with the evaluated 3D vertex positions `pos`, and with the triangles on every side
/// where [`refine`] left them. `folds`: only the sides of triangles that face against the surface
/// are flipped ([`unfold`]), starting from these.
#[allow(clippy::too_many_arguments)] // the face, its triangulation and what is already known of it
fn flip_with_pos(
    s: &super::poles::Face,
    chord: impl ChordAt + Sync,
    poles: &Poles,
    pos: &[Vec3],
    uv: &[[f64; 2]],
    tris: &mut [[u32; 3]],
    sides: Option<Sides>,
    folds: Option<Vec<(u32, u32)>>,
) {
    let tol = chord.finest();
    if !(tol.is_finite() && tol > 0.0) || tris.len() < 2 {
        return;
    }
    let mut sides = sides.unwrap_or_else(|| triangle_sides(tris));
    // Each side's triangles in the order of the triangulation, which the splits leave mixed: which
    // of the two new triangles takes which place follows from it.
    for side in sides.values_mut().filter(|side| side.pair().is_some()) {
        side.on.sort_unstable();
    }
    let only_folds = folds.is_some();
    // The sides round a flip are looked at next, before the ones still waiting for a first look.
    let mut queue: Vec<(u32, u32)> = folds.unwrap_or_default();
    queue.sort_unstable();
    let mut waiting: Vec<Waiting> = if only_folds {
        Vec::new()
    } else {
        sides.iter().filter_map(|(e, side)| Some(Waiting { side: *e, on: side.pair()?, settled: false })).collect()
    };
    waiting.sort_unstable_by_key(|w| w.side);
    // Each triangle's centroid metrics, until it is flipped.
    let mut metrics_of: Vec<Option<TriMetrics>> = vec![None; tris.len()];
    // On a big face every triangle and every side is judged here, on the pool.
    if let Some(known) = (!only_folds).then(|| poles.known(uv, tris)).flatten() {
        let flips = Flips { s, chord, poles: &known, pos, uv, only_folds };
        metrics_of = crate::par::runs("triangle turns", tris.len(), |run| {
            tris.get(run).unwrap_or_default().iter().map(|t| Some(flips.metrics(*t))).collect::<Vec<_>>()
        })
        .concat();
        let settled = |w: &Waiting| {
            let (Some(&ta), Some(&tb)) = (tris.get(w.on[0] as usize), tris.get(w.on[1] as usize)) else { return true };
            let of = |k: usize| w.on.get(k).and_then(|&t| metrics_of.get(t as usize).copied().flatten()).unwrap_or_else(|| flips.metrics(if k == 0 { ta } else { tb }));
            corners(w.side, ta, tb).and_then(|quad| flips.flip(quad, [ta, tb], of)).is_none()
        };
        let judged = crate::par::runs("side flips", waiting.len(), |run| waiting.get(run).unwrap_or_default().iter().map(settled).collect::<Vec<_>>());
        for (w, settled) in waiting.iter_mut().zip(judged.into_iter().flatten()) {
            w.settled = settled;
        }
    }
    let flips = Flips { s, chord, poles, pos, uv, only_folds };
    let mut changed = vec![false; tris.len()];
    let mut budget = tris.len().saturating_mul(8);
    loop {
        let e = match queue.pop() {
            Some(e) => e,
            None => match waiting.pop() {
                Some(w) if w.settled && w.on.iter().all(|t| changed.get(*t as usize) == Some(&false)) => continue,
                Some(w) => w.side,
                None => break,
            },
        };
        if budget == 0 {
            break;
        }
        let Some([t1, t2]) = sides.get(&e).and_then(Side::pair) else { continue };
        let (Some(&ta), Some(&tb)) = (tris.get(t1 as usize), tris.get(t2 as usize)) else { continue };
        let Some([a, b, c, d]) = corners(e, ta, tb) else { continue };
        if sides.contains_key(&key(c, d)) {
            continue;
        }
        #[cfg(test)]
        poles.looks.set(poles.looks.get() + 1);
        let of = |k: usize| {
            let (ti, t) = if k == 0 { (t1, ta) } else { (t2, tb) };
            match metrics_of.get(ti as usize).copied().flatten() {
                Some(m) => m,
                None => {
                    let m = flips.metrics(t);
                    if let Some(slot) = metrics_of.get_mut(ti as usize) {
                        *slot = Some(m);
                    }
                    m
                }
            }
        };
        let Some(Flipped { tris: new, metrics }) = flips.flip([a, b, c, d], [ta, tb], of) else { continue };
        budget -= 1;
        for (ti, (t, m)) in [t1, t2].into_iter().zip(new.into_iter().zip(metrics)) {
            if let Some(slot) = metrics_of.get_mut(ti as usize) {
                *slot = Some(m);
            }
            if let Some(slot) = tris.get_mut(ti as usize) {
                *slot = t;
            }
            if let Some(slot) = changed.get_mut(ti as usize) {
                *slot = true;
            }
        }
        sides.remove(&e);
        sides.insert(key(c, d), Side { on: [t1, t2], count: 2, sag: None });
        // a-d moves from t2 to t1, b-c from t1 to t2.
        retag(&mut sides, a, d, t2, t1);
        retag(&mut sides, b, c, t1, t2);
        queue.extend([key(a, d), key(d, b), key(b, c), key(c, a)].into_iter().filter(|s| sides.get(s).is_some_and(|side| side.pair().is_some())));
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
        assert_eq!(result.sides.as_ref().unwrap()[&(0, 2)].pair(), Some([0, 1]));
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
                if sides[&key(a, b)].pair().is_none() {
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
            flip_with_pos(&face, &rules, &poles, &pos, &uv, &mut tris, None, None);
            tris != old
        };
        let mut everywhere = old;
        flip(&face, 0.005, &poles, &[], &uv, &mut everywhere);
        assert_ne!(everywhere, old, "one tolerance for all: flipped");
        assert!(flipped(0.02), "a box the quarters keep to");
        assert!(!flipped(0.005), "a box they do not");
    }

    /// (#42225 review) Two triangles on a cylinder of radius 10 about a side that turns 60 degrees, whose
    /// ends are 30 degrees from the other two corners: flipped to the side along the axis, which does not
    /// turn at all. Neither reaches the box, and the flipped one on the left does: it brings its sides of
    /// 30 degrees in, so it is made where the box takes 35 and not where it takes 20.
    #[test]
    fn a_flip_into_the_box_keeps_the_turn_of_the_sides_it_leaves() {
        use solidcore::eval::plan::EvalCurve;
        let s = EvalSurface::Revolved {
            profile: EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[10.0, 0.0, -5.0, 1.0], [10.0, 0.0, 5.0, 1.0]] },
            origin: (Vec3::ZERO).into(),
            axis: (Vec3::Z).into(),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            swap: false,
        };
        let face = super::super::poles::Face::new(s, 0.0);
        let poles = Poles::new(&face, 1e-9);
        let sixth = std::f64::consts::FRAC_PI_6;
        // The line x = 0, y = 10 of the cylinder stands at a quarter turn.
        let middle = std::f64::consts::FRAC_PI_2;
        let uv = [[0.5, middle + sixth], [0.5, middle - sixth], [0.0, middle], [1.0, middle]];
        let pos = uv.map(|q| point_at(&face, q).unwrap());
        assert!((pos[0] - Vec3::new(-5.0, 75f64.sqrt(), 0.0)).len() < 1e-9 && (pos[3] - Vec3::new(0.0, 10.0, 5.0)).len() < 1e-9, "{pos:?}");
        let old = [[0, 1, 2], [1, 0, 3]];
        let p = solidcore_record::Vec3::new;
        let within = cad_geom::Aabb3 { min: p(-8.0, 8.0, -1.0), max: p(-6.0, 11.0, 1.0) };
        let flipped = |degrees: f64| {
            let turn = Some(super::super::size::Turn { angle: degrees.to_radians(), floor: 0.001 });
            let focus = Some(super::super::size::Focus { within, tol: 0.01, turn: None });
            let rules = super::super::size::Rules { tol: 0.01, max_len: f64::INFINITY, turn, focus };
            let reaches = |t: [u32; 3]| (&rules).turn_over(t.map(|i| pos[i as usize])).is_some();
            assert_eq!([old[0], old[1], [0, 3, 2], [3, 1, 2]].map(reaches), [false, false, true, false]);
            let mut tris = old;
            flip_with_pos(&face, &rules, &poles, &pos, &uv, &mut tris, None, None);
            tris != old
        };
        assert!(flipped(35.0), "a box that takes the sides of 30 degrees");
        assert!(!flipped(20.0), "a box that does not");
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

    /// A vase turned round Z: its profile bends sharply at the neck and hardly elsewhere, so of a
    /// grid of equal cells only the ones there leave the surface past the tolerance.
    fn vase() -> super::super::poles::Face {
        use solidcore::eval::plan::EvalCurve;
        let profile = EvalCurve {
            degree: 3,
            knots: vec![0.0, 0.0, 0.0, 0.0, 0.45, 0.5, 0.55, 1.0, 1.0, 1.0, 1.0],
            ctrl: vec![[9.0, 0.0, 0.0, 1.0], [9.0, 0.0, 3.0, 1.0], [9.0, 0.0, 6.0, 1.0], [6.0, 0.0, 7.0, 1.0], [9.0, 0.0, 8.0, 1.0], [9.0, 0.0, 11.0, 1.0], [9.0, 0.0, 14.0, 1.0]],
        };
        let s = EvalSurface::Revolved { profile, origin: (Vec3::ZERO).into(), axis: (Vec3::Z).into(), transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], swap: false };
        super::super::poles::Face::new(s, 0.0)
    }

    /// The tolerance the vase is meshed to: over the sag of every side on the boundary of
    /// [`cells`]`(64)` (0.0264 mm at most), as an edge's own nodes keep it, and under the sag of the
    /// cells round the neck.
    const VASE_TOL: f64 = 0.027;

    /// `n` by `n` cells over the vase, each in two triangles. Every fourth row lies close above
    /// the one below it, its nodes half a cell on: the long, low triangles between the two stand
    /// across the surface, and are flipped to lie along it.
    fn cells(n: u32) -> (Vec<[f64; 2]>, Vec<[u32; 3]>) {
        let f = f64::from;
        let mut uv = Vec::new();
        for i in 0..=n {
            let low = i % 4 == 1;
            let u = if low { f(i - 1) + 0.02 } else { f(i) } / f(n);
            uv.extend((0..=n).map(|j| [u, 6.0 * (f(j) + if low && j > 0 && j < n { 0.5 } else { 0.0 }) / f(n)]));
        }
        let at = |i: u32, j: u32| i * (n + 1) + j;
        let tris = (0..n).flat_map(|i| (0..n).flat_map(move |j| [[at(i, j), at(i + 1, j), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i, j + 1)]])).collect();
        (uv, tris)
    }

    /// What a pass leaves: the nodes to the last bit, the triangles in their order, and how many
    /// triangles and sides it looked at one after another.
    type Left = (Vec<[u64; 2]>, Vec<[u32; 3]>, usize);

    /// The nodes and triangles a pass leaves in short: how many of each, and the FNV-1a sum of
    /// their bits, taken a number at a time in their order.
    fn marks((uv, tris, _): &Left) -> [u64; 4] {
        let sum = |numbers: &mut dyn Iterator<Item = u64>| numbers.fold(0xcbf2_9ce4_8422_2325, |h: u64, x| (h ^ x).wrapping_mul(0x0100_0000_01b3));
        [uv.len() as u64, sum(&mut uv.iter().flatten().copied()), tris.len() as u64, sum(&mut tris.iter().flatten().map(|&i| u64::from(i)))]
    }

    /// The [`marks`] of the vase's mesh after the splits and after the flips, as the code before the
    /// measuring ahead left them: worked out by the same two passes on 78fb01688d, the commit #33085's
    /// change starts from. A change that means to move this mesh has to say so and take them anew.
    const BEFORE: [[u64; 4]; 2] = [[4_382, 0x030c_326b_bf9f_a090, 8_506, 0xd9f3_0cda_0170_994f], [4_382, 0x030c_326b_bf9f_a090, 8_506, 0x1a3b_feee_3fe1_d0f7]];

    /// The vase refined, then flipped, as the mesher does it, or `alone`: nothing measured ahead.
    fn passes(alone: bool) -> [Left; 2] {
        let s = vase();
        let (mut uv, mut tris) = cells(64);
        assert!(tris.len() >= crate::par::SHARED);
        let mut poles = Poles::new(&s, 1e-9);
        if alone {
            poles.ahead = usize::MAX;
        }
        let bits = |uv: &[[f64; 2]]| uv.iter().map(|q| q.map(f64::to_bits)).collect::<Vec<_>>();
        let mut refined = refine(&s, VASE_TOL, &poles, &[], &mut uv, &mut tris, RefineLimits { points: 100_000, seam_periods: [None; 2] });
        assert!(!refined.capped);
        let split = (bits(&uv), tris.clone(), poles.looks.replace(0));
        refined.flip(&s, VASE_TOL, &poles, &uv, &mut tris);
        // The passes share what they learn of the poles, measured ahead or not.
        assert!(poles.asked.get() <= 2 * uv.len(), "{} questions for {} nodes", poles.asked.get(), uv.len());
        [split, (bits(&uv), tris, poles.looks.get())]
    }

    /// #33085: a big face is measured ahead on the worker pool, and its mesh is the one measured
    /// triangle after triangle: the same nodes to the last bit, and the same triangles in the same
    /// order, after the splits and after the flips. The passes themselves then look only at what
    /// they change. Without the measuring ahead (as before) they look at every triangle and at
    /// every side of the face, one after another, while the other threads wait for that face. It
    /// is also the mesh the code before gave ([`BEFORE`]): the two ways could move together.
    #[test]
    fn a_big_face_is_measured_ahead_and_meshes_the_same() {
        let (_, start) = cells(64);
        let ([split, flipped], [split_alone, flipped_alone]) = (passes(false), passes(true));
        let added = split.1.len() - start.len();
        assert!(added > 100 && added < start.len(), "{added} triangles added to {}", start.len());
        let turned = split.1.iter().zip(&flipped.1).filter(|(a, b)| a != b).count();
        assert!(turned > 100, "{turned} triangles flipped");
        assert_eq!((&split.0, &split.1), (&split_alone.0, &split_alone.1), "after the splits");
        assert_eq!((&flipped.0, &flipped.1), (&flipped_alone.0, &flipped_alone.1), "after the flips");
        assert_eq!([marks(&split), marks(&flipped)], BEFORE, "against the code before");
        // One after another: every triangle once, and every one a split made or changed.
        assert!(split_alone.2 >= start.len(), "{} looks", split_alone.2);
        assert!(split.2 <= 4 * added, "{} looks for {added} triangles added", split.2);
        assert!(flipped_alone.2 >= split.1.len(), "{} looks", flipped_alone.2);
        assert!(flipped.2 <= 5 * turned, "{} looks for {turned} triangles flipped", flipped.2);
    }

    /// The sag of a finished mesh is its farthest triangle's whichever run of triangles holds it:
    /// to the last bit the one found going through them one by one. And every triangle that cannot
    /// be measured is counted with its four places: three, in different runs, whose nodes are not
    /// there.
    #[test]
    fn the_worst_sag_of_a_big_face_is_found_in_any_run() {
        let s = vase();
        let (uv, mut tris) = cells(64);
        let poles = Poles::new(&s, 1e-9);
        let within = worst(&s, &poles, &[], &uv, &tris);
        assert_eq!(within.1, 0);
        // The same, triangle by triangle.
        let at = |i: u32| point_at(&s, uv[i as usize]);
        let direct = tris.iter().flat_map(|t| triangle_sag(&s, &poles, &uv, t, &at)).map(Option::unwrap).fold(0.0, f64::max);
        assert_eq!(within.0.to_bits(), direct.to_bits());
        let none = uv.len() as u32;
        let len = tris.len();
        for i in [0, 3000, len - 1] {
            tris[i] = [none; 3];
        }
        assert_eq!(worst(&s, &poles, &[], &uv, &tris).1, 12);
    }
}
