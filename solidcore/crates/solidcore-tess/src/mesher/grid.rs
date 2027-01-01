//! Structured meshing of a face whose boundary runs along its parameter box: a grid of
//! interior lines (spaced by the surface's own curvature), joined to the shared edge nodes on
//! each side by a zipped strip (after Cadium's structured and zipped grids: the larger side
//! fans into the smaller one, so the edge nodes are used exactly as they are).

use solidcore::Vec3;

/// Most grid points of one trimmed or blended face (`coons`, `cut_grid`).
pub(crate) const MAX_FACE_GRID: usize = 150_000;

/// Most grid points of a structured four-sided parameter-box quad (`grid::structured`),
/// so long high-aspect-ratio swept faces (such as multi-turn helical pipes) hold fine chords
/// without letting trimmed/Coons faces expand past [`MAX_FACE_GRID`].
pub(crate) const MAX_STRUCTURED_GRID: usize = 750_000;

/// Keep at most `cap` grid points (`us` × `vs`) by taking evenly spaced lines in both
/// directions, the ends kept.
pub(crate) fn thin(us: &mut Vec<f64>, vs: &mut Vec<f64>, cap: usize) {
    let total = us.len().saturating_mul(vs.len());
    if total <= cap {
        return;
    }
    let f = (total as f64 / cap.max(4) as f64).sqrt();
    // At least the two ends in each direction (never more lines than there are).
    let keep = |len: usize| ((len as f64 / f).floor() as usize).max(2).min(len);
    let (mut nu, mut nv) = (keep(us.len()), keep(vs.len()));
    // Rounding can leave the product a little over: the longer direction gives up the rest.
    while nu.saturating_mul(nv) > cap.max(4) {
        if nu >= nv && nu > 2 {
            nu -= 1;
        } else if nv > 2 {
            nv -= 1;
        } else {
            break;
        }
    }
    let pick = |d: &mut Vec<f64>, n: usize| {
        if d.len() > n && n >= 2 {
            let len = d.len();
            *d = (0..n).filter_map(|i| d.get(i * (len - 1) / (n - 1)).copied()).collect();
        }
    };
    pick(us, nu);
    pick(vs, nv);
}

/// The four sides of a parameter box, in counter-clockwise order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    VMin,
    UMax,
    VMax,
    UMin,
}

const SIDES: [Side; 4] = [Side::VMin, Side::UMax, Side::VMax, Side::UMin];

impl Side {
    /// Bit in a node's side mask.
    fn bit(self) -> u8 {
        match self {
            Side::VMin => 1,
            Side::UMax => 2,
            Side::VMax => 4,
            Side::UMin => 8,
        }
    }
    /// The parameter that runs along this side.
    fn along(self) -> usize {
        match self {
            Side::VMin | Side::VMax => 0,
            Side::UMax | Side::UMin => 1,
        }
    }
}

/// A face's boundary split into its four sides: for each side (in [`SIDES`] order) the
/// boundary vertex indices along it, ordered by increasing `along` parameter, corners included.
pub(crate) struct Quad {
    sides: [Vec<u32>; 4],
    bbox: [(f64, f64); 2],
}

/// The boundary as four sides on its parameter box, when it is one: every node on the box,
/// exactly four corner nodes, and the chains between consecutive corners each on one side.
pub(crate) fn quad(boundary: &[[f64; 2]]) -> Option<Quad> {
    let n = boundary.len();
    if n < 4 {
        return None;
    }
    let mut bbox = [(f64::MAX, f64::MIN); 2];
    for p in boundary {
        for (bb, x) in bbox.iter_mut().zip(p) {
            *bb = (bb.0.min(*x), bb.1.max(*x));
        }
    }
    let ext = [bbox[0].1 - bbox[0].0, bbox[1].1 - bbox[1].0];
    if !(ext[0] > 0.0 && ext[1] > 0.0) || !(ext[0].is_finite() && ext[1].is_finite()) {
        return None;
    }
    let eps = [ext[0] * 1e-7, ext[1] * 1e-7];
    let mask = |p: &[f64; 2]| {
        let mut m = 0u8;
        if (p[1] - bbox[1].0).abs() <= eps[1] {
            m |= Side::VMin.bit();
        }
        if (p[0] - bbox[0].1).abs() <= eps[0] {
            m |= Side::UMax.bit();
        }
        if (p[1] - bbox[1].1).abs() <= eps[1] {
            m |= Side::VMax.bit();
        }
        if (p[0] - bbox[0].0).abs() <= eps[0] {
            m |= Side::UMin.bit();
        }
        m
    };
    let masks: Vec<u8> = boundary.iter().map(mask).collect();
    if masks.contains(&0) {
        return None;
    }
    let corners: Vec<usize> = (0..n).filter(|&i| masks.get(i).is_some_and(|m| m.count_ones() == 2)).collect();
    if corners.len() != 4 {
        return None;
    }
    let mut sides: [Vec<u32>; 4] = Default::default();
    let mut seen = 0u8;
    for (k, &c0) in corners.iter().enumerate() {
        let c1 = *corners.get((k + 1) % 4)?;
        let len = (c1 + n - c0) % n;
        let chain: Vec<usize> = (0..=len).map(|i| (c0 + i) % n).collect();
        let common = chain.iter().fold(0xFu8, |m, &i| m & masks.get(i).copied().unwrap_or(0));
        let side = SIDES.into_iter().find(|s| common & s.bit() != 0)?;
        if seen & side.bit() != 0 {
            return None;
        }
        seen |= side.bit();
        let d = side.along();
        let mut chain: Vec<u32> = chain.into_iter().map(|i| i as u32).collect();
        let coord = |i: &u32| boundary.get(*i as usize).and_then(|p| p.get(d)).map_or(0.0, |x| *x);
        if chain.first().map(coord) > chain.last().map(coord) {
            chain.reverse();
        }
        // The edge nodes must advance along the side.
        if chain.windows(2).any(|w| matches!(w, [a, b] if coord(a) >= coord(b))) && chain.len() > 2 {
            return None;
        }
        let slot = SIDES.iter().position(|s| *s == side)?;
        *sides.get_mut(slot)? = chain;
    }
    Some(Quad { sides, bbox })
}

/// A face straight along direction `1 − d` (an extruded side, the spline along `d`) as its
/// columns: each node of one side along `d` joined straight to the node at the same parameter on
/// the other, so no triangle reaches past one segment of the edges. Returns the interior
/// parameters (none unless the sides across have nodes of their own) and the triangles, `None`
/// where the boundary is no such box or its two sides along `d` differ. `fixed`: as
/// [`structured`] takes it.
pub(crate) fn columns(boundary: &[[f64; 2]], fixed: &[Vec3], d: usize) -> Option<(Vec<[f64; 2]>, Vec<[u32; 3]>)> {
    let q = quad(boundary)?;
    let along = aligned_lines(boundary, &q, d)?;
    if let Some(t) = strip(boundary, &q, d) {
        return Some((Vec::new(), t));
    }
    let e = 1 - d;
    let across = aligned_lines(boundary, &q, e).unwrap_or_default();
    let (along, across) = (interior(along, *q.bbox.get(d)?), interior(across, *q.bbox.get(e)?));
    let (us, vs) = if d == 0 { (along, across) } else { (across, along) };
    structured(boundary, fixed, &q, &us, &vs)
}

/// What the two sides of a parameter box running along `d` lack of each other's nodes, so that
/// with them put in both carry the same ([`columns`]): for each such node the segment of the other
/// side it falls in, as its two boundary nodes, and the fraction along it from the first. None
/// where the sides agree, to the rounding [`aligned_lines`] allows, or the boundary is no box.
pub(crate) fn unmatched(boundary: &[[f64; 2]], d: usize) -> Vec<(usize, usize, f64)> {
    let mut out = Vec::new();
    let Some(q) = quad(boundary) else { return out };
    let Some(eps) = tie(&q, d) else { return out };
    let [vmin, umax, vmax, umin] = &q.sides;
    let (a, b) = if d == 0 { (vmin, vmax) } else { (umax, umin) };
    let at = |i: &u32| boundary.get(*i as usize).and_then(|p| p.get(d)).copied();
    for (own, other) in [(a, b), (b, a)] {
        let mut k = 0;
        for x in other.iter().filter_map(at) {
            // The last node of the side at or before `x`: both sides run up along `d`.
            while own.get(k + 1).and_then(at).is_some_and(|y| y <= x + eps) {
                k += 1;
            }
            let (Some(i), Some(j)) = (own.get(k), own.get(k + 1)) else { continue };
            let (Some(from), Some(to)) = (at(i), at(j)) else { continue };
            if x - from > eps {
                out.push((*i as usize, *j as usize, (x - from) / (to - from)));
            }
        }
    }
    out
}

/// Lines along direction `d` taken from the boundary, when the two sides running along `d`
/// carry the same parameters (as opposite iso-lines of one surface sampled alike do): the grid
/// then meets both sides node for node. Interior values only.
pub(crate) fn aligned_lines(boundary: &[[f64; 2]], q: &Quad, d: usize) -> Option<Vec<f64>> {
    let (a, b) = if d == 0 { (q.sides.first()?, q.sides.get(2)?) } else { (q.sides.get(1)?, q.sides.get(3)?) };
    if a.len() != b.len() || a.len() < 3 {
        return None;
    }
    let (lo, hi) = q.bbox.get(d).copied()?;
    let eps = (hi - lo) * 1e-9;
    let mut lines = Vec::with_capacity(a.len());
    for (i, j) in a.iter().zip(b) {
        let (x, y) = (*boundary.get(*i as usize)?.get(d)?, *boundary.get(*j as usize)?.get(d)?);
        if (x - y).abs() > eps {
            return None;
        }
        if x > lo + eps && x < hi - eps {
            lines.push(x);
        }
    }
    Some(lines)
}

/// A face straight across direction `1 − d` (no interior lines there, as a cylinder wall along
/// its axis): the two sides running along `d` zipped straight to each other, when the other two
/// sides are single segments. Triangles counter-clockwise, or `None`.
pub(crate) fn strip(boundary: &[[f64; 2]], q: &Quad, d: usize) -> Option<Vec<[u32; 3]>> {
    // Sides along u are VMin (low) and VMax (high); along v, UMax (high) and UMin (low).
    let (low, high, cross) = if d == 0 { (0, 2, [1, 3]) } else { (3, 1, [0, 2]) };
    if cross.iter().any(|&k| q.sides.get(k).is_none_or(|c| c.len() != 2)) {
        return None;
    }
    let mut tris = Vec::new();
    zip(boundary, q.sides.get(low)?, q.sides.get(high)?, d, tie(q, d)?, false, d == 1, &mut tris)?;
    for t in &tris {
        if !(signed_area(boundary, *t)? > 0.0) {
            return None;
        }
    }
    Some(tris)
}

/// The interior lines of a structured face: `us`, `vs` strictly inside the box. Each
/// direction gets at least one line so every side has an inner chain to zip to.
pub(crate) fn interior(lines: Vec<f64>, (a, b): (f64, f64)) -> Vec<f64> {
    let inner: Vec<f64> = lines.into_iter().filter(|x| *x > a && *x < b).collect();
    if inner.is_empty() { vec![0.5 * (a + b)] } else { inner }
}

/// Triangulate a [`Quad`] face: boundary vertices are `0..boundary.len()`; the interior grid
/// (`us` × `vs`, strictly inside the box) follows, row by row. Returns the interior
/// parameters and the triangles (counter-clockwise in (u, v)), or `None` if a strip would
/// fold over. `fixed`: the boundary vertices in space, by which a side is a pole.
pub(crate) fn structured(boundary: &[[f64; 2]], fixed: &[Vec3], q: &Quad, us: &[f64], vs: &[f64]) -> Option<(Vec<[f64; 2]>, Vec<[u32; 3]>)> {
    let (nu, nv) = (us.len(), vs.len());
    if nu == 0 || nv == 0 || nu.checked_mul(nv)? > MAX_STRUCTURED_GRID {
        return None;
    }
    let n = u32::try_from(boundary.len()).ok()?;
    let g = |i: usize, j: usize| n + (j * nu + i) as u32;
    let mut uv: Vec<[f64; 2]> = boundary.to_vec();
    for &v in vs {
        for &u in us {
            uv.push([u, v]);
        }
    }
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(2 * (nu + 1) * (nv + 1) + 2 * boundary.len());
    for j in 0..nv.saturating_sub(1) {
        for i in 0..nu.saturating_sub(1) {
            let (a, b, c, d) = (g(i, j), g(i + 1, j), g(i + 1, j + 1), g(i, j + 1));
            tris.push([a, b, c]);
            tris.push([a, c, d]);
        }
    }
    for (slot, side) in SIDES.iter().enumerate() {
        let outer = q.sides.get(slot)?;
        let inner: Vec<u32> = match side {
            Side::VMin => (0..nu).map(|i| g(i, 0)).collect(),
            Side::VMax => (0..nu).map(|i| g(i, nv - 1)).collect(),
            Side::UMin => (0..nv).map(|j| g(0, j)).collect(),
            Side::UMax => (0..nv).map(|j| g(nu - 1, j)).collect(),
        };
        // The strip lies inside the box from its side: below the top and left of the right
        // side its triangles come out clockwise.
        let flip = matches!(side, Side::VMax | Side::UMin);
        // The side both strips of this direction start from, one point in space where it is a pole.
        let start = q.sides.get(if side.along() == 0 { 3 } else { 0 })?;
        let from_pole = start.windows(2).all(|w| matches!(w, [a, b] if fixed.get(*a as usize) == fixed.get(*b as usize)));
        zip(&uv, outer, &inner, side.along(), tie(q, side.along())?, from_pole, flip, &mut tris)?;
    }
    // Every triangle counter-clockwise: one that is not has folded over.
    for t in &tris {
        if !(signed_area(&uv, *t)? > 0.0) {
            return None;
        }
    }
    let extra = uv.split_off(boundary.len());
    Some((extra, tris))
}

fn signed_area(uv: &[[f64; 2]], t: [u32; 3]) -> Option<f64> {
    let (a, b, c) = (uv.get(t[0] as usize)?, uv.get(t[1] as usize)?, uv.get(t[2] as usize)?);
    Some((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))
}

/// How far apart two nodes may lie along direction `d` and still stand at the same parameter:
/// 1e-9 of the box, as [`aligned_lines`] takes it.
fn tie(q: &Quad, d: usize) -> Option<f64> {
    let (lo, hi) = q.bbox.get(d).copied()?;
    Some((hi - lo) * 1e-9)
}

/// Join a side's outer chain (edge nodes) to the inner chain (grid line), both ordered along
/// direction `d`: advance whichever chain's next node comes first along the side, so nodes at
/// the same parameter on both chains are joined straight across. Nodes less than `eps` apart
/// along the side stand at the same parameter, and the outer chain advances first there: the
/// two nodes of a moved copy differ in the last bits, and an exact comparison would then split
/// the quad they close along its other diagonal, as it does not on the original.
///
/// `from_pole`: the outer chain starts at a pole, and so does the one of the strip across the
/// face, at the other copy of the same point. The outer chain's first segment then goes first, so
/// the pole is joined to the inner chain's first node alone. Joined to more of them (a segment
/// longer than the inner lines' spacing), the pole's two copies would make the same triangles
/// both ways round, a fold with no area in space.
#[allow(clippy::too_many_arguments)] // two chains, how they run and where they start
fn zip(uv: &[[f64; 2]], outer: &[u32], inner: &[u32], d: usize, eps: f64, from_pole: bool, flip: bool, tris: &mut Vec<[u32; 3]>) -> Option<()> {
    let mut push = |a: u32, b: u32, c: u32| tris.push(if flip { [a, c, b] } else { [a, b, c] });
    let coord = |chain: &[u32], k: usize| chain.get(k).and_then(|i| uv.get(*i as usize)).and_then(|p| p.get(d).copied());
    let (mut a, mut b) = (0usize, 0usize);
    while a + 1 < outer.len() || b + 1 < inner.len() {
        let advance_outer = if a + 1 >= outer.len() {
            false
        } else if b + 1 >= inner.len() || (from_pole && a == 0) {
            true
        } else {
            coord(outer, a + 1)? <= coord(inner, b + 1)? + eps
        };
        if advance_outer {
            push(*outer.get(a)?, *outer.get(a + 1)?, *inner.get(b)?);
            a += 1;
        } else {
            push(*outer.get(a)?, *inner.get(b + 1)?, *inner.get(b)?);
            b += 1;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit square boundary with `k` nodes per side, counter-clockwise from (0, 0).
    fn square(k: usize) -> Vec<[f64; 2]> {
        let mut b = Vec::new();
        for i in 0..k {
            b.push([i as f64 / k as f64, 0.0]);
        }
        for i in 0..k {
            b.push([1.0, i as f64 / k as f64]);
        }
        for i in 0..k {
            b.push([1.0 - i as f64 / k as f64, 1.0]);
        }
        for i in 0..k {
            b.push([0.0, 1.0 - i as f64 / k as f64]);
        }
        b
    }

    /// The boundary's nodes in space, on the plane z = 0.
    fn flat(b: &[[f64; 2]]) -> Vec<Vec3> {
        b.iter().map(|p| Vec3::new(p[0], p[1], 0.0)).collect()
    }

    fn area(uv: &[[f64; 2]], tris: &[[u32; 3]]) -> f64 {
        tris.iter().map(|t| signed_area(uv, *t).unwrap_or(f64::NAN) * 0.5).sum()
    }

    #[test]
    fn grid_and_strips_tile_the_box_exactly() {
        for (k, us, vs) in [(1, vec![0.5], vec![0.5]), (5, vec![0.3, 0.6], vec![0.2, 0.4, 0.8]), (13, vec![0.5], vec![0.1, 0.9])] {
            let b = square(k);
            let Some(q) = quad(&b) else { panic!("a quad") };
            let Some((extra, tris)) = structured(&b, &flat(&b), &q, &us, &vs) else { panic!("meshes") };
            let mut uv = b.clone();
            uv.extend(extra);
            assert!((area(&uv, &tris) - 1.0).abs() < 1e-12, "k = {k}");
            assert!(tris.iter().all(|t| signed_area(&uv, *t).is_some_and(|a| a > 0.0)));
            // Every boundary segment is used by exactly one triangle (no node skipped).
            let n = b.len() as u32;
            for i in 0..n {
                let (p, q) = (i, (i + 1) % n);
                let uses = tris.iter().filter(|t| (0..3).any(|e| (t[e] == p && t[(e + 1) % 3] == q) || (t[e] == q && t[(e + 1) % 3] == p))).count();
                assert_eq!(uses, 1, "boundary segment {p}-{q}");
            }
        }
    }

    #[test]
    fn a_pole_side_is_a_two_node_chain() {
        // A triangle-like patch whose top side is a pole (two copies of one point in 3D).
        let b = vec![[0.0, 0.0], [0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let Some(q) = quad(&b) else { panic!("a quad") };
        let mut fixed = flat(&b);
        fixed[3] = fixed[4];
        let Some((extra, tris)) = structured(&b, &fixed, &q, &[0.5], &[0.5]) else { panic!("meshes") };
        // One grid node, (0.5, 0.5), fanned to each of the five boundary segments: one triangle
        // each, the pole's single segment among them, every one of positive area, tiling the box.
        assert_eq!(extra, [[0.5, 0.5]]);
        assert_eq!(tris.len(), 5);
        let mut uv = b.clone();
        uv.extend(extra);
        assert!(tris.iter().all(|t| signed_area(&uv, *t).is_some_and(|a| a > 0.0)));
        assert!((area(&uv, &tris) - 1.0).abs() < 1e-12);
    }

    /// The pole's two copies are joined to the first inner node alone, whichever side of the box
    /// is the pole, and each other side in space is shared by two triangles.
    #[test]
    fn a_pole_is_joined_to_the_nearest_inner_node_alone() {
        let b = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let Some(q) = quad(&b) else { panic!("a quad") };
        // Lines crowded towards the pole, which is the side between the nodes `i` and `j`.
        let (near_0, near_1) = (vec![0.125, 0.25, 0.5], vec![0.5, 0.75, 0.875]);
        for (i, j, us, vs) in
            [(0, 3, &near_0[..], &[0.5][..]), (1, 2, &near_1, &[0.5]), (0, 1, &[0.5], &near_0), (2, 3, &[0.5], &near_1)]
        {
            let mut fixed = flat(&b);
            fixed[j] = fixed[i];
            let Some((extra, tris)) = structured(&b, &fixed, &q, us, vs) else { panic!("meshes") };
            let mut uv = b.clone();
            uv.extend(extra);
            assert!((area(&uv, &tris) - 1.0).abs() < 1e-12, "pole {i}-{j}");
            // The second copy named as the first, triangles on both copies left out.
            let one = |k: u32| if k == j as u32 { i as u32 } else { k };
            let mut sides: std::collections::HashMap<(u32, u32), i32> = std::collections::HashMap::new();
            for t in tris.iter().map(|t| t.map(one)).filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]) {
                for e in 0..3 {
                    let (a, c) = (t[e], t[(e + 1) % 3]);
                    *sides.entry((a.min(c), a.max(c))).or_default() += 1;
                }
            }
            // The boundary's three other segments are sides of one triangle.
            assert_eq!(sides.values().filter(|n| **n == 1).count(), 3, "pole {i}-{j}: {sides:?}");
            assert!(sides.values().all(|n| *n <= 2), "pole {i}-{j}: {sides:?}");
        }
    }

    #[test]
    fn straight_faces_are_one_strip() {
        // Five nodes along the bottom, three along the top, single-segment ends.
        let b = vec![[0.0, 0.0], [0.25, 0.0], [0.5, 0.0], [0.75, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 1.0], [0.0, 1.0]];
        let Some(q) = quad(&b) else { panic!("a quad") };
        let Some(tris) = strip(&b, &q, 0) else { panic!("a strip") };
        assert_eq!(tris.len(), 6);
        assert!((area(&b, &tris) - 1.0).abs() < 1e-12);
        // Transposed: the long sides run along v.
        let t: Vec<[f64; 2]> = b.iter().map(|p| [p[1], p[0]]).rev().collect();
        let Some(q) = quad(&t) else { panic!("a quad") };
        let Some(tris) = strip(&t, &q, 1) else { panic!("a strip") };
        assert!((area(&t, &tris) - 1.0).abs() < 1e-12);
        assert!(strip(&b, &q, 0).is_none() || strip(&t, &q, 0).is_none());
    }

    /// #38082: two sides along the box with other nodes name what each lacks of the other, and
    /// with those put in they agree and the face is its columns.
    #[test]
    fn two_sides_with_other_nodes_take_each_others() {
        // The bottom at 0, 0.25, 0.5 and 1, the top at 0, 0.5, 0.75 and 1.
        let b = [[0.0, 0.0], [0.25, 0.0], [0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.75, 1.0], [0.5, 1.0], [0.0, 1.0]];
        assert!(columns(&b, &flat(&b), 0).is_none(), "the sides differ");
        // The top's 0.75 is half way from the bottom's 0.5 to 1; its 0.25 half way from the top's 0 to 0.5.
        assert_eq!(unmatched(&b, 0), [(2, 3, 0.5), (7, 6, 0.5)]);
        let turned: Vec<[f64; 2]> = b.iter().map(|p| [1.0 - p[1], p[0]]).collect();
        assert_eq!(unmatched(&turned, 1), [(2, 3, 0.5), (7, 6, 0.5)], "the sides along v");
        let both = [[0.0, 0.0], [0.25, 0.0], [0.5, 0.0], [0.75, 0.0], [1.0, 0.0], [1.0, 1.0], [0.75, 1.0], [0.5, 1.0], [0.25, 1.0], [0.0, 1.0]];
        assert!(unmatched(&both, 0).is_empty());
        let Some((inner, tris)) = columns(&both, &flat(&both), 0) else { panic!("columns") };
        assert!(inner.is_empty());
        assert_eq!(tris.len(), 8, "two to each of the four columns");
        assert!((area(&both, &tris) - 1.0).abs() < 1e-12);
    }

    /// A strip whose two long sides carry the same parameters (a cylinder wall along its axis)
    /// takes the same diagonals when one side's nodes are off by rounding, either way: a copy
    /// moved to another place meshes as the original (#16815).
    #[test]
    fn a_strip_splits_its_quads_alike_when_its_nodes_are_off_by_rounding() {
        // Six nodes along the bottom and the same six along the top, single-segment ends.
        let k = 6;
        let mut b: Vec<[f64; 2]> = (0..k).map(|i| [i as f64 / (k - 1) as f64, 0.0]).collect();
        b.extend((0..k).rev().map(|i| [i as f64 / (k - 1) as f64, 1.0]));
        let mesh = |b: &[[f64; 2]]| {
            let Some(q) = quad(b) else { panic!("a quad") };
            let Some(tris) = strip(b, &q, 0) else { panic!("a strip") };
            tris
        };
        let exact = mesh(&b);
        assert_eq!(exact.len(), 2 * (k - 1));
        for off in [-1e-14, 1e-14] {
            let mut moved = b.clone();
            // The top's inner nodes: its corners stay on the box.
            for p in moved.iter_mut().skip(k + 1).take(k - 2) {
                p[0] += off;
            }
            assert_eq!(mesh(&moved), exact, "top off by {off}");
        }
    }

    #[test]
    fn not_a_quad() {
        // A hole-like loop inside the box, and a five-cornered loop.
        assert!(quad(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]).is_none());
        let pentagon = [[0.0, 0.0], [1.0, 0.0], [1.0, 0.5], [0.5, 1.0], [0.0, 1.0]];
        assert!(quad(&pentagon).is_none());
    }
}
