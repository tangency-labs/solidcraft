//! Conservative, metered certificate of a single-valued graph of retained
//! binary32 triangles. One Cartesian projection must be consistently wound,
//! nonoverlapping and conforming. No geometric repair or renderer state.
type V3 = [f32; 3];
type V2 = [f64; 2];

/// No cyclic repair or invented area: the unchanged packed normal must
/// agree with original captured geometry, using the existing 12.5% vector rule.
pub fn winding_matches([p, q, r]: [[f64; 3]; 3], packed_normal: [f32; 3]) -> bool {
    let [px, py, pz] = p;
    let [qx, qy, qz] = q;
    let [rx, ry, rz] = r;
    let [ax, ay, az] = [qx - px, qy - py, qz - pz];
    let [bx, by, bz] = [rx - px, ry - py, rz - pz];
    let n = [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx];
    let area: f64 = n.iter().map(|x| x * x).sum();
    let err: f64 = n
        .iter()
        .zip(packed_normal)
        .map(|(x, y)| {
            let d = x - f64::from(y);
            d * d
        })
        .sum();
    area.is_finite() && area > 1e-20 && err.is_finite() && err < area / 64.0
}

// Bound robust's expansion arithmetic away from f64 under/overflow.
// Unqualified coordinates simply receive no certificate; this is not
// an admission cap. A binary64 coordinate in [2^-200,2^200] has a
// dyadic quantum >=2^-252; triple determinants are multiples of
// 2^-756, and their magnitude and splitter intermediates fit f64.
fn exact_plane_range(triangle: [[f64; 3]; 3]) -> bool {
    // Exact powers of two: binary64 exponent fields 1023 - 200 and 1023 + 200.
    const MIN: f64 = f64::from_bits(0x3370_0000_0000_0000);
    const MAX: f64 = f64::from_bits(0x4c70_0000_0000_0000);
    triangle
        .into_iter()
        .flatten()
        .all(|v| v == 0.0 || (MIN..=MAX).contains(&v.abs()))
}

/// Exact inclusion in a nondegenerate reference plane. Call after checking
/// winding and nondegeneracy of the source and retained triangles. An
/// out-of-range expansion never certifies a plane.
pub fn plane_contains(plane: [[f64; 3]; 3], triangle: [[f64; 3]; 3]) -> bool {
    if !exact_plane_range(plane) || !exact_plane_range(triangle) {
        return false;
    }
    let point = |[x, y, z]: [f64; 3]| robust::Coord3D { x, y, z };
    let [a, b, c] = plane.map(point);
    triangle
        .into_iter()
        .all(|v| robust::orient3d(a, b, c, point(v)) == 0.0)
}

fn orient(a: V2, b: V2, c: V2) -> f64 {
    let point = |[x, y]: V2| robust::Coord { x, y };
    robust::orient2d(point(a), point(b), point(c))
}
fn project(p: V3, axis: usize) -> V2 {
    let [x, y, z] = p.map(f64::from);
    match axis {
        0 => [y, z],
        1 => [z, x],
        _ => [x, y],
    }
}
fn segment_contains(a: V2, b: V2, p: V2) -> bool {
    a.into_iter()
        .zip(b)
        .zip(p)
        .all(|((lo, hi), v)| lo.min(hi) <= v && v <= lo.max(hi))
}
fn edge_conflict(a: V2, b: V2, c: V2, d: V2) -> bool {
    // Shared full edges are legal; consistently wound triangles must
    // approach them from opposite sides, checked by the pair interior test.
    if (a == c && b == d) || (a == d && b == c) {
        return false;
    }
    let [u, v, w, x] = [
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    ];
    if u.signum() != v.signum()
        && u != 0.0
        && v != 0.0
        && w.signum() != x.signum()
        && w != 0.0
        && x != 0.0
    {
        return true;
    }
    // T-junctions and partial collinear overlap fail; only an exact shared
    // endpoint can be a zero-area contact here.
    [(u, a, b, c), (v, a, b, d), (w, c, d, a), (x, c, d, b)]
        .into_iter()
        .any(|(s, l, r, p)| s == 0.0 && segment_contains(l, r, p) && p != l && p != r)
}
fn strict_inside(p: V2, t: [V2; 3]) -> bool {
    let [a, b, c] = t;
    let s = [orient(a, b, p), orient(b, c, p), orient(c, a, p)];
    s.iter().all(|v| *v > 0.0) || s.iter().all(|v| *v < 0.0)
}
fn edges<T: Copy>([a, b, c]: [T; 3]) -> [[T; 2]; 3] {
    [[a, b], [b, c], [c, a]]
}
fn compatible(a: [V3; 3], b: [V3; 3], axis: usize) -> bool {
    let x = a.map(|p| project(p, axis));
    let y = b.map(|p| project(p, axis));
    let span = |t: [V2; 3], k: usize| {
        t.into_iter()
            .map(|[x, y]| if k == 0 { x } else { y })
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[l, h], v| {
                [l.min(v), h.max(v)]
            })
    };
    if (0..2).any(|k| {
        let [l, h] = span(x, k);
        let [u, v] = span(y, k);
        h < u || v < l
    }) {
        return true;
    }
    let mut shared = 0;
    for (p, av) in x.into_iter().zip(a) {
        for (q, bv) in y.into_iter().zip(b) {
            if p == q {
                if av != bv {
                    return false;
                }
                shared += 1;
            }
        }
    }
    if shared == 3 {
        return false;
    }
    if shared == 2 {
        // With identical projected winding, an edge must be oppositely
        // directed. A same-direction duplicate edge proves overlapping area.
        for [a, b] in edges(x) {
            for [c, d] in edges(y) {
                if a == c && b == d {
                    return false;
                }
            }
        }
    }
    if x.into_iter().any(|p| strict_inside(p, y)) || y.into_iter().any(|p| strict_inside(p, x)) {
        return false;
    }
    for [a, b] in edges(x) {
        for [c, d] in edges(y) {
            if edge_conflict(a, b, c, d) {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Refusal from the bounded graph certificate. No input geometry is changed.
pub enum CertificateError {
    /// Scratch allocation or representable size exceeded.
    AllocationFailed,
    /// Deterministic work budget exhausted.
    WorkLimit,
    /// A finite, consistently wound nonoverlapping graph could not be established.
    InvalidGeometry(&'static str),
    /// Cancellation callback requested stop.
    Cancelled,
}
impl std::fmt::Display for CertificateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::AllocationFailed => "projected triangle graph exceeds certificate scratch budget",
            Self::WorkLimit => "projected triangle graph exhausted certificate work budget",
            Self::InvalidGeometry(reason) => reason,
            Self::Cancelled => "cancelled",
        })
    }
}
const MEMORY: CertificateError = CertificateError::AllocationFailed;
const WORK: CertificateError = CertificateError::WorkLimit;
const INVALID: CertificateError = CertificateError::InvalidGeometry(
    "projected triangle graph requires finite nonempty triangles",
);
const CONFLICT: CertificateError = CertificateError::InvalidGeometry(
    "projected triangle graph has overlapping, folded or nonconforming triangles",
);

struct Meter<'a, F> {
    remaining: &'a mut u64,
    cancelled: F,
    until_poll: usize,
}
impl<F: FnMut() -> bool> Meter<'_, F> {
    fn step(&mut self) -> Result<(), CertificateError> {
        if self.until_poll == 0 {
            self.poll()?;
            self.until_poll = 1024;
        }
        *self.remaining = self.remaining.checked_sub(1).ok_or(WORK)?;
        self.until_poll -= 1;
        Ok(())
    }
    fn poll(&mut self) -> Result<(), CertificateError> {
        if (self.cancelled)() {
            Err(CertificateError::Cancelled)
        } else {
            Ok(())
        }
    }
}

fn graph_axis(
    triangles: &[[V3; 3]],
    meter: &mut Meter<'_, impl FnMut() -> bool>,
) -> Result<usize, CertificateError> {
    if triangles.is_empty() {
        return Err(INVALID);
    }
    for t in triangles {
        meter.step()?;
        if t.iter().flatten().any(|v| !v.is_finite()) {
            return Err(INVALID);
        }
    }
    for axis in 0..3 {
        meter.step()?;
        let [a, b, c] = triangles
            .first()
            .copied()
            .ok_or(INVALID)?
            .map(|p| project(p, axis));
        let orientation = orient(a, b, c).signum();
        if orient(a, b, c) == 0.0 {
            continue;
        }
        let mut valid = true;
        for t in triangles {
            meter.step()?;
            let [a, b, c] = t.map(|p| project(p, axis));
            let s = orient(a, b, c);
            if s == 0.0 || s.signum() != orientation {
                valid = false;
                break;
            }
        }
        if valid {
            return Ok(axis);
        }
    }
    Err(CertificateError::InvalidGeometry(
        "projected triangle graph must form a consistently wound single-valued surface",
    ))
}

#[derive(Clone, Copy, Debug)]
struct Box2 {
    lo: V2,
    hi: V2,
}
impl Box2 {
    fn new(t: [V3; 3], axis: usize) -> Self {
        let [[ax, ay], [bx, by], [cx, cy]] = t.map(|p| project(p, axis));
        Self {
            lo: [ax.min(bx).min(cx), ay.min(by).min(cy)],
            hi: [ax.max(bx).max(cx), ay.max(by).max(cy)],
        }
    }
    fn join(self, b: Self) -> Self {
        let [x, y] = self.lo;
        let [u, v] = b.lo;
        let [xx, yy] = self.hi;
        let [uu, vv] = b.hi;
        Self {
            lo: [x.min(u), y.min(v)],
            hi: [xx.max(uu), yy.max(vv)],
        }
    }
    fn overlaps(self, b: Self) -> bool {
        // Strict separation only: exact edge/vertex contact must reach compatible.
        !self
            .hi
            .into_iter()
            .zip(b.lo)
            .zip(b.hi.into_iter().zip(self.lo))
            .any(|((h, l), (v, u))| h < l || v < u)
    }
}
#[derive(Clone, Copy)]
struct Item {
    bounds: Box2,
    index: usize,
}
#[derive(Clone, Copy)]
struct Node {
    bounds: Box2,
    min_index: usize,
    first: usize,
    second: usize,
}
// Leaf uses second == usize::MAX; first is the original triangle ordinal.
#[derive(Clone, Copy)]
struct BuildTask {
    first: usize,
    end: usize,
    node: usize,
}
fn depth(n: usize) -> Option<usize> {
    Some((usize::BITS - (n.checked_sub(1)?).leading_zeros()) as usize + 1)
}
fn nodes_for(n: usize) -> Option<usize> {
    n.checked_mul(2)?.checked_sub(1)
}

/// Peak requested certificate heap payload (conservative sum of both separate
/// DFS stacks); excludes caller-owned input geometry and allocator overhead.
/// All lengths and byte counts must be representable by Vec on this platform.
pub fn scratch_bytes(n: usize) -> Option<usize> {
    let d = depth(n)?;
    let bytes = n
        .checked_mul(size_of::<Item>())?
        .checked_add(nodes_for(n)?.checked_mul(size_of::<Node>())?)?
        .checked_add(d.checked_mul(size_of::<BuildTask>())?)?
        .checked_add(d.checked_mul(size_of::<usize>())?)?;
    isize::try_from(bytes).is_ok().then_some(bytes)
}
/// Conservative work units, derived from actual count, not a triangle cap.
/// A node of m items scans at most m items and its fallible selection uses
/// at most m*(m+1)/2 partition units. Balanced children halve m. Across
/// the tree this is bounded by 3*n*n (including small node overhead).
/// Queries visit <= n*(2*n-1) nodes, exact tests <= n*(n-1)/2.
/// The linear term covers scans of three projection axes, input and dispatch.
pub fn work_bound(n: usize) -> Option<u64> {
    let n = u64::try_from(n).ok()?;
    if n == 0 {
        return None;
    }
    n.checked_mul(n)?
        .checked_mul(8)?
        .checked_add(n.checked_mul(16)?)
}

fn reserved<T>(n: usize) -> Result<Vec<T>, CertificateError> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| MEMORY)?;
    Ok(v)
}
fn less(a: Item, b: Item, axis: usize) -> bool {
    // f64 sums of finite f32 endpoints cannot overflow. Ordinal tie-break
    // removes ambiguous ordering even for coincident projected centers.
    let key = |x: Item| {
        let [lx, ly] = x.bounds.lo;
        let [hx, hy] = x.bounds.hi;
        if axis == 0 { lx + hx } else { ly + hy }
    };
    key(a)
        .total_cmp(&key(b))
        .then(a.index.cmp(&b.index))
        .is_lt()
}

// Fallible deterministic middle-pivot selection. Unlike a library sort, this
// can stop inside the partition loop. No extra storage. Bad partitions consume
// metered work too. Final proof does not depend on tree ordering/quality.
fn select_mid(
    items: &mut [Item],
    mid: usize,
    axis: usize,
    meter: &mut Meter<'_, impl FnMut() -> bool>,
) -> Result<(), CertificateError> {
    let (mut lo, mut hi) = (0, items.len());
    while hi - lo > 1 {
        meter.step()?;
        let pivot = lo + (hi - lo) / 2;
        let last = hi - 1;
        if pivot >= items.len() || last >= items.len() {
            return Err(INVALID);
        }
        items.swap(pivot, last);
        let value = *items.get(last).ok_or(INVALID)?;
        let mut split = lo;
        for j in lo..last {
            meter.step()?;
            if less(*items.get(j).ok_or(INVALID)?, value, axis) {
                if split >= items.len() || j >= items.len() {
                    return Err(INVALID);
                }
                items.swap(split, j);
                split += 1;
            }
        }
        if split >= items.len() || last >= items.len() {
            return Err(INVALID);
        }
        items.swap(split, last);
        if split == mid {
            return Ok(());
        }
        if split < mid {
            lo = split + 1;
        } else {
            hi = split;
        }
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Stats {
    visits: u64,
    pairs: u64,
}
fn candidates(
    triangles: &[[V3; 3]],
    axis: usize,
    scratch_budget_bytes: usize,
    meter: &mut Meter<'_, impl FnMut() -> bool>,
    mut accept: impl FnMut(usize, usize) -> bool,
) -> Result<Stats, CertificateError> {
    let n = triangles.len();
    let scratch = scratch_bytes(n).ok_or(MEMORY)?;
    if scratch > scratch_budget_bytes {
        return Err(MEMORY);
    }
    let mut items = reserved(n)?;
    for (index, t) in triangles.iter().enumerate() {
        meter.step()?;
        items.push(Item {
            index,
            bounds: Box2::new(*t, axis),
        });
    }
    let mut nodes = reserved(nodes_for(n).ok_or(MEMORY)?)?;
    let placeholder = Node {
        bounds: items.first().ok_or(INVALID)?.bounds,
        min_index: 0,
        first: 0,
        second: usize::MAX,
    };
    nodes.push(placeholder);
    let mut build = reserved(depth(n).ok_or(MEMORY)?)?;
    build.push(BuildTask {
        first: 0,
        end: n,
        node: 0,
    });
    while let Some(task) = build.pop() {
        meter.step()?;
        let group = items.get_mut(task.first..task.end).ok_or(INVALID)?;
        let first = *group.first().ok_or(INVALID)?;
        let mut bounds = first.bounds;
        let mut min_index = first.index;
        for i in group.iter().skip(1) {
            meter.step()?;
            bounds = bounds.join(i.bounds);
            min_index = min_index.min(i.index);
        }
        let mut node = Node {
            bounds,
            min_index,
            first: first.index,
            second: usize::MAX,
        };
        if group.len() > 1 {
            let [lx, ly] = bounds.lo;
            let [hx, hy] = bounds.hi;
            let k = usize::from(hy - ly > hx - lx);
            let mid = group.len() / 2;
            select_mid(group, mid, k, meter)?;
            node.first = nodes.len();
            nodes.push(placeholder);
            node.second = nodes.len();
            nodes.push(placeholder);
            let cut = task.first + mid;
            build.push(BuildTask {
                first: cut,
                end: task.end,
                node: node.second,
            });
            build.push(BuildTask {
                first: task.first,
                end: cut,
                node: node.first,
            });
        }
        *nodes.get_mut(task.node).ok_or(INVALID)? = node;
    }
    drop(build);
    drop(items);
    let mut stack = reserved(depth(n).ok_or(MEMORY)?)?;
    let mut stats = Stats::default();
    for (i, t) in triangles.iter().enumerate() {
        meter.step()?;
        let bounds = Box2::new(*t, axis);
        stack.push(0usize);
        while let Some(idx) = stack.pop() {
            meter.step()?;
            stats.visits = stats.visits.checked_add(1).ok_or(WORK)?;
            let node = *nodes.get(idx).ok_or(INVALID)?;
            if !bounds.overlaps(node.bounds) {
                continue;
            }
            if node.second != usize::MAX {
                if nodes.get(node.first).ok_or(INVALID)?.min_index
                    <= nodes.get(node.second).ok_or(INVALID)?.min_index
                {
                    stack.push(node.second);
                    stack.push(node.first);
                } else {
                    stack.push(node.first);
                    stack.push(node.second);
                }
            } else if i < node.first {
                meter.step()?;
                stats.pairs = stats.pairs.checked_add(1).ok_or(WORK)?;
                if !accept(i, node.first) {
                    return Err(CONFLICT);
                }
            }
        }
    }
    meter.poll()?;
    Ok(stats)
}

/// Certify the triangle graph without repairing it. The caller owns scratch and
/// work budgets, and can request cancellation through the supplied callback.
pub fn certify(
    triangles: &[[V3; 3]],
    scratch_budget_bytes: usize,
    work_budget: &mut u64,
    cancelled: impl FnMut() -> bool,
) -> Result<(), CertificateError> {
    certify_with_interior_edges(
        triangles,
        scratch_budget_bytes,
        work_budget,
        cancelled,
        |_, _, _, _| {},
    )
}

/// Also visit each full, oppositely wound shared edge once. Reports triangle
/// and edge ordinals (AB, BC, CA), lower triangle first. Discard all reports
/// if certification fails, including cancellation after an earlier pair.
pub fn certify_with_interior_edges(
    triangles: &[[V3; 3]],
    scratch_budget_bytes: usize,
    work_budget: &mut u64,
    cancelled: impl FnMut() -> bool,
    mut edge: impl FnMut(usize, usize, usize, usize),
) -> Result<(), CertificateError> {
    let mut meter = Meter {
        remaining: work_budget,
        cancelled,
        until_poll: 0,
    };
    meter.poll()?;
    if triangles.is_empty() {
        return Err(INVALID);
    }
    let scratch = scratch_bytes(triangles.len()).ok_or(MEMORY)?;
    if scratch > scratch_budget_bytes {
        return Err(MEMORY);
    }
    let axis = graph_axis(triangles, &mut meter)?;
    candidates(triangles, axis, scratch_budget_bytes, &mut meter, |i, j| {
        let Some((&a, &b)) = triangles.get(i).zip(triangles.get(j)) else {
            return false;
        };
        if !compatible(a, b, axis) {
            return false;
        }
        for (e, [u, v]) in edges(a).into_iter().enumerate() {
            for (f, pair) in edges(b).into_iter().enumerate() {
                if pair == [v, u] {
                    edge(i, e, j, f);
                }
            }
        }
        true
    })
    .map(|_| ())
}

/// Strict separating axis for already validated finite packed AABBs. Retains
/// binary32 subtraction and strict comparison, including exact threshold ties.
#[must_use]
pub fn packed_bounds_separated(
    lo: [f32; 3],
    hi: [f32; 3],
    other_lo: [f32; 3],
    other_hi: [f32; 3],
    gap: f32,
) -> bool {
    other_lo
        .into_iter()
        .zip(hi)
        .zip(lo.into_iter().zip(other_hi))
        .any(|((a, h), (l, z))| a - h > gap || l - z > gap)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_plane_refuses_real_curvature() {
        let p = [[0., 0., 0.], [2., 0., 1.], [2., 2., 2.]];
        let q = [[0., 0., 0.], [2., 2., 2.], [0., 2., 1.]];
        assert!(exact_plane_range(p) && exact_plane_range(q));
        assert!(plane_contains(p, q));
        assert!(plane_contains(q, p));
        let fan = [[1., 1., 1.], [2., 2., 2.], [0., 2., 1.]];
        assert!(plane_contains(p, fan));
        let curved = [[0., 0., 0.], [2., 2., 2.], [0., 2., 1.0 + f64::EPSILON]];
        assert!(!plane_contains(p, curved));
        assert!(!exact_plane_range([[0., 0., f64::MIN_POSITIVE]; 3]));
        assert!(!exact_plane_range([[0., 0., f64::MAX]; 3]));
    }

    #[test]
    fn packed_bounds_gap_is_strict_at_f32_threshold() {
        let gap = 0.001f32;
        let above = f32::from_bits(gap.to_bits() + 1);
        let below = f32::from_bits(gap.to_bits() - 1);
        let lo = [-1., -1., -1.];
        let hi = [0.; 3];
        for trial in [below, gap, above] {
            let other_lo = [trial, -1., -1.];
            let other_hi = [1., 1., 1.];
            assert_eq!(
                packed_bounds_separated(lo, hi, other_lo, other_hi, gap),
                trial > gap
            );
            assert_eq!(
                packed_bounds_separated(other_lo, other_hi, lo, hi, gap),
                trial > gap
            );
        }
    }
    fn qualify(t: &[[V3; 3]], cancel: impl FnMut() -> bool) -> Result<(), CertificateError> {
        certify(
            t,
            scratch_bytes(t.len()).unwrap(),
            &mut work_bound(t.len()).unwrap(),
            cancel,
        )
    }
    #[test]
    fn interior_edge_reports_only_opposite_full_pairs() {
        let (a, b, c, d) = ([0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]);
        let mesh = [[a, b, c], [a, c, d], [c, [2., 1., 0.], [1., 2., 0.]]];
        let mut pairs = Vec::new();
        let mut work = work_bound(mesh.len()).unwrap();
        certify_with_interior_edges(
            &mesh,
            scratch_bytes(mesh.len()).unwrap(),
            &mut work,
            || false,
            |i, e, j, f| pairs.push((i, e, j, f)),
        )
        .unwrap();
        assert_eq!(pairs, [(0, 2, 1, 0)]);
    }
    #[test]
    fn graph_certificate() {
        let a = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        let b = [[1., 0., 0.], [1., 1., 0.25], [0., 1., 0.]];
        assert!(qualify(&[a, b], || false).is_ok());
        let src = a.map(|p| p.map(f64::from));
        assert!(winding_matches(src, [0., 0., 1.]));
        assert!(!winding_matches(src, [0., 0., -1.]));
        assert!(!winding_matches(src, [0., 0., 0.]));
        assert!(!winding_matches(src, [0., 0., 0.8]));
        assert!(qualify(&[a, a], || false).is_err());
        let mut folded = b;
        folded[0][2] = 0.1;
        assert!(qualify(&[a, folded], || false).is_err());
        let inside = [[0.2, 0.2, 0.], [0.4, 0.2, 0.], [0.2, 0.4, 0.]];
        assert!(qualify(&[a, inside], || false).is_err());
        let junction = [[0.5, 0.5, 0.], [1.5, 0.5, 0.], [0.5, 1.5, 0.]];
        assert!(qualify(&[a, junction], || false).is_err());
        assert!(qualify(&[a, b], || true).is_err());
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;
    use std::{collections::BTreeSet, time::Instant};
    fn curve(w: usize, h: usize, n: usize) -> Vec<[V3; 3]> {
        let v = |i: usize, j: usize| {
            let x = (i as f32 - w as f32 * 0.5) * 0.25;
            let y = (j as f32 - h as f32 * 0.5) * 0.25;
            [x, y, 0.008 * (x * x + y * y)]
        };
        let mut out = Vec::new();
        for j in 0..h {
            for i in 0..w {
                let (a, b, c, d) = (v(i, j), v(i + 1, j), v(i, j + 1), v(i + 1, j + 1));
                out.push([a, b, c]);
                out.push([b, d, c]);
            }
        }
        out.truncate(n);
        out
    }
    fn capture(t: &[[V3; 3]], axis: usize) -> Vec<(usize, usize)> {
        let mut rem = work_bound(t.len()).unwrap();
        let mut meter = Meter {
            remaining: &mut rem,
            cancelled: || false,
            until_poll: 0,
        };
        let mut order = Vec::new();
        candidates(
            t,
            axis,
            scratch_bytes(t.len()).unwrap(),
            &mut meter,
            |i, j| {
                order.push((i, j));
                true
            },
        )
        .unwrap();
        order
    }
    fn exact_pairs(t: &[[V3; 3]]) {
        for axis in 0..3 {
            let order = capture(t, axis);
            assert_eq!(capture(t, axis), order);
            let actual: BTreeSet<_> = order.iter().copied().collect();
            assert_eq!(actual.len(), order.len());
            let mut expected = BTreeSet::new();
            for i in 0..t.len() {
                for j in i + 1..t.len() {
                    let x = t[i].map(|p| project(p, axis));
                    let y = t[j].map(|p| project(p, axis));
                    let span = |a: [V2; 3], k: usize| {
                        a.into_iter()
                            .map(|p| p[k])
                            .fold([f64::INFINITY, f64::NEG_INFINITY], |[l, h], v| {
                                [l.min(v), h.max(v)]
                            })
                    };
                    if !(0..2).any(|k| {
                        let [l, h] = span(x, k);
                        let [u, v] = span(y, k);
                        h < u || v < l
                    }) {
                        expected.insert((i, j));
                    }
                }
            }
            assert_eq!(actual, expected);
            let all = (0..t.len()).all(|i| (i + 1..t.len()).all(|j| compatible(t[i], t[j], axis)));
            let mut rem = work_bound(t.len()).unwrap();
            let mut meter = Meter {
                remaining: &mut rem,
                cancelled: || false,
                until_poll: 0,
            };
            assert_eq!(
                candidates(
                    t,
                    axis,
                    scratch_bytes(t.len()).unwrap(),
                    &mut meter,
                    |i, j| compatible(t[i], t[j], axis)
                )
                .is_ok(),
                all
            );
        }
    }
    #[test]
    fn exact_pairs_and_adversarial_contacts() {
        for (w, h) in [(1, 1), (3, 5), (11, 6), (20, 17)] {
            let mut t = curve(w, h, usize::MAX);
            exact_pairs(&t);
            t.reverse();
            exact_pairs(&t);
        }
        let a = [[0., -0., 0.], [1., 0., 0.], [0., 1., 0.]];
        let b = [[1., 0., 0.], [1., 1., 0.25], [0., 1., 0.]];
        let point = [[1., 1., 0.25], [2., 1., 0.], [1., 2., 0.]];
        let folded = [[1., 0., f32::from_bits(1)], [1., 1., 0.25], [0., 1., 0.]];
        let junction = [[0.5, 0.5, 0.], [1.5, 0.5, 0.], [0.5, 1.5, 0.]];
        let one_ulp_gap = [
            [f32::from_bits(1.0f32.to_bits() + 1), 0., 0.],
            [2., 0., 0.],
            [1.5, 0.5, 0.],
        ];
        let m = f32::MAX;
        let huge = [[-m, -m, 0.], [m, -m, 0.], [0., m, 0.]];
        let tiny = [
            [0., 0., 0.],
            [f32::from_bits(1), 0., 0.],
            [0., f32::from_bits(1), 0.],
        ];
        for t in [
            vec![a, b],
            vec![a, point],
            vec![a, b, folded],
            vec![a, junction],
            vec![a, one_ulp_gap],
            vec![huge, tiny],
            vec![a, a],
        ] {
            exact_pairs(&t);
        }
    }
    #[test]
    fn checked_dimensions_and_exact_budgets() {
        assert_eq!(scratch_bytes(0), None);
        assert_eq!(work_bound(0), None);
        assert_eq!(scratch_bytes(usize::MAX), None);
        assert_eq!(work_bound(usize::MAX), None);
        assert_eq!(scratch_bytes(isize::MAX as usize), None);
        let t = curve(9, 11, 173);
        let scratch = scratch_bytes(t.len()).unwrap();
        let mut remaining = work_bound(t.len()).unwrap();
        let before = remaining;
        assert_eq!(
            certify(&t, scratch - 1, &mut remaining, || false),
            Err(MEMORY)
        );
        assert_eq!(remaining, before);
        assert_eq!(certify(&t, scratch, &mut remaining, || false), Ok(()));
        let used = before - remaining;
        assert!(used > 0);
        let mut exact = used;
        assert_eq!(certify(&t, scratch, &mut exact, || false), Ok(()));
        assert_eq!(exact, 0);
        let mut short = used - 1;
        assert_eq!(certify(&t, scratch, &mut short, || false), Err(WORK));
        assert_eq!(short, 0);
        let mut nan = t[0];
        nan[0][0] = f32::NAN;
        assert_eq!(
            certify(&[nan], scratch, &mut remaining, || false),
            Err(INVALID)
        );
        assert_eq!(
            certify(&[], scratch, &mut remaining, || false),
            Err(INVALID)
        );
    }
    #[test]
    fn work_units_are_independent_of_32_bit_address_width() {
        let n = 40_000u32;
        // A 32-bit process could represent this length and allocate the
        // conservative heap payload. The worst-case WORK bound, however,
        // needs more than 32 bits. Do not truncate or reject it.
        assert!(i32::try_from(scratch_bytes(n as usize).unwrap()).is_ok());
        let work = work_bound(n as usize).unwrap();
        assert_eq!(work, 12_800_640_000u64);
        assert!(work > u64::from(u32::MAX));
        assert!(u32::try_from(work).is_err());
        let expected = 8u128 * u128::from(n).pow(2) + 16 * u128::from(n);
        assert_eq!(u128::from(work), expected);
        // Both n values fit u32. Find the precise 64-bit arithmetic boundary
        // with an independent u128 oracle, without allocating any geometry.
        let (mut lo, mut hi) = (0u32, u32::MAX);
        while u64::from(hi) - u64::from(lo) > 1 {
            let mid = lo + (hi - lo) / 2;
            let m = u128::from(mid);
            if 8 * m * m + 16 * m <= u128::from(u64::MAX) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let m = u128::from(lo);
        assert_eq!(
            work_bound(lo as usize),
            Some(u64::try_from(8 * m * m + 16 * m).unwrap())
        );
        assert!(work_bound(hi as usize).is_none());
        let max_work = work_bound(lo as usize).unwrap();
        assert_eq!(max_work.checked_add(u64::MAX - max_work), Some(u64::MAX));
        assert!(max_work.checked_add(u64::MAX - max_work + 1).is_none());
    }
    #[test]
    fn pathology_and_cancellation() {
        let t = curve(90, 90, 15908);
        let scratch = scratch_bytes(t.len()).unwrap();
        for stop in [1, 30, 60, 120] {
            let mut calls = 0;
            let mut rem = work_bound(t.len()).unwrap();
            assert_eq!(
                certify(&t, scratch, &mut rem, || {
                    calls += 1;
                    calls == stop
                }),
                Err(CertificateError::Cancelled)
            );
            assert_eq!(calls, stop);
        }
        let repeated = vec![t[0]; 1024];
        let axis = 2;
        let mut rem = 1024;
        let mut meter = Meter {
            remaining: &mut rem,
            cancelled: || false,
            until_poll: 0,
        };
        assert_eq!(
            candidates(
                &repeated,
                axis,
                scratch_bytes(repeated.len()).unwrap(),
                &mut meter,
                |_, _| true
            ),
            Err(WORK)
        );
        let mut rem = work_bound(repeated.len()).unwrap();
        assert_eq!(
            certify(
                &repeated,
                scratch_bytes(repeated.len()).unwrap(),
                &mut rem,
                || false
            ),
            Err(CONFLICT)
        );
    }
    #[test]
    fn hardware_capacity_counts_and_shared_budget() {
        let specs = [
            (32usize, 64usize, 4096usize),
            (96, 96, 18186),
            (90, 90, 15908),
            (142, 141, 40000),
        ];
        // This is a conservative phase budget derived from actual counts,
        // not a renderer limit or a GPU admission simulation.
        let mut rem = specs
            .iter()
            .map(|(_, _, n)| work_bound(*n).unwrap())
            .try_fold(0u64, u64::checked_add)
            .unwrap();
        let shared_scratch = specs
            .iter()
            .map(|(_, _, n)| scratch_bytes(*n).unwrap())
            .max()
            .unwrap();
        for (w, h, n) in specs {
            let t = curve(w, h, n);
            assert_eq!(t.len(), n);
            let mut local = work_bound(n).unwrap();
            let start = Instant::now();
            let mut meter = Meter {
                remaining: &mut local,
                cancelled: || false,
                until_poll: 0,
            };
            let axis = graph_axis(&t, &mut meter).unwrap();
            let stats = candidates(&t, axis, scratch_bytes(n).unwrap(), &mut meter, |i, j| {
                compatible(t[i], t[j], axis)
            })
            .unwrap();
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            let used = work_bound(n).unwrap() - local;
            let prev = rem;
            assert_eq!(certify(&t, shared_scratch, &mut rem, || false), Ok(()));
            assert_eq!(prev - rem, used);
            eprintln!(
                "n={n} scratch={} work_bound={} work_used={used} visits={} candidates={} elapsed_ms={elapsed:.3}",
                scratch_bytes(n).unwrap(),
                work_bound(n).unwrap(),
                stats.visits,
                stats.pairs
            );
            if n <= 18186 {
                assert!((0..n).all(|i| (i + 1..n).all(|j| compatible(t[i], t[j], axis))));
            }
        }
        assert!(rem > 0);
    }
}
