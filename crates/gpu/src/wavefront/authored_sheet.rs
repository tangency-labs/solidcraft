//! Conservative proof for explicitly authored smooth thin optical walls.
//! One projection axis must make this body a non-overlapping graph. A
//! folded or multi-valued lens needs a different certificate; never drop it.
type V3 = [f32; 3];
type V2 = [f64; 2];

/// No cyclic repair or invented area: the unchanged packed normal must
/// agree with original captured geometry, using the existing 12.5% vector rule.
pub(super) fn winding_matches(source: [[f64; 3]; 3], packed_normal: [f32; 3]) -> bool {
    let a: [f64; 3] = std::array::from_fn(|i| source[1][i] - source[0][i]);
    let b: [f64; 3] = std::array::from_fn(|i| source[2][i] - source[0][i]);
    let n = std::array::from_fn::<_, 3, _>(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]);
    let area: f64 = n.iter().map(|x| x * x).sum();
    let err: f64 = n.iter().zip(packed_normal).map(|(x, y)| (x - f64::from(y)).powi(2)).sum();
    area.is_finite() && area > 1e-20 && err.is_finite() && err < area / 64.0
}

fn orient(a: V2, b: V2, c: V2) -> f64 {
    let point = |p: V2| robust::Coord { x: p[0], y: p[1] };
    robust::orient2d(point(a), point(b), point(c))
}
fn project(p: V3, axis: usize) -> V2 {
    [f64::from(p[(axis + 1) % 3]), f64::from(p[(axis + 2) % 3])]
}
fn segment_contains(a: V2, b: V2, p: V2) -> bool {
    (0..2).all(|i| a[i].min(b[i]) <= p[i] && p[i] <= a[i].max(b[i]))
}
fn edge_conflict(a: V2, b: V2, c: V2, d: V2) -> bool {
    // Shared full edges are legal; consistently wound triangles must
    // approach them from opposite sides, checked by the pair interior test.
    if (a == c && b == d) || (a == d && b == c) {
        return false;
    }
    let [u, v, w, x] = [orient(a, b, c), orient(a, b, d), orient(c, d, a), orient(c, d, b)];
    if u.signum() != v.signum() && u != 0.0 && v != 0.0 && w.signum() != x.signum() && w != 0.0 && x != 0.0 {
        return true;
    }
    // T-junctions and partial collinear overlap fail; only an exact shared
    // endpoint can be a zero-area contact here.
    [(u, a, b, c), (v, a, b, d), (w, c, d, a), (x, c, d, b)].into_iter().any(|(s, l, r, p)| s == 0.0 && segment_contains(l, r, p) && p != l && p != r)
}
fn strict_inside(p: V2, t: [V2; 3]) -> bool {
    let s = [orient(t[0], t[1], p), orient(t[1], t[2], p), orient(t[2], t[0], p)];
    s.iter().all(|v| *v > 0.0) || s.iter().all(|v| *v < 0.0)
}
fn compatible(a: [V3; 3], b: [V3; 3], axis: usize) -> bool {
    let x = a.map(|p| project(p, axis));
    let y = b.map(|p| project(p, axis));
    if (0..2).any(|k| {
        let span = |t: [V2; 3]| t.into_iter().map(|p| p[k]).fold([f64::INFINITY, f64::NEG_INFINITY], |[l, h], v| [l.min(v), h.max(v)]);
        let [l, h] = span(x);
        let [u, v] = span(y);
        h < u || v < l
    }) {
        return true;
    }
    let mut shared = 0;
    for (i, p) in x.into_iter().enumerate() {
        for (j, q) in y.into_iter().enumerate() {
            if p == q {
                if a[i] != b[j] {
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
        for i in 0..3 {
            for j in 0..3 {
                if x[i] == y[j] && x[(i + 1) % 3] == y[(j + 1) % 3] {
                    return false;
                }
            }
        }
    }
    if x.into_iter().any(|p| strict_inside(p, y)) || y.into_iter().any(|p| strict_inside(p, x)) {
        return false;
    }
    for i in 0..3 {
        for j in 0..3 {
            if edge_conflict(x[i], x[(i + 1) % 3], y[j], y[(j + 1) % 3]) {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CertificateError {
    AllocationFailed,
    WorkLimit,
    InvalidGeometry(&'static str),
    Cancelled,
}
impl std::fmt::Display for CertificateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::AllocationFailed => "Penumbra authored sheet exceeds certificate scratch budget",
            Self::WorkLimit => "Penumbra authored sheet exhausted certificate work budget",
            Self::InvalidGeometry(reason) => reason,
            Self::Cancelled => "cancelled",
        })
    }
}
const MEMORY: CertificateError = CertificateError::AllocationFailed;
const WORK: CertificateError = CertificateError::WorkLimit;
const INVALID: CertificateError = CertificateError::InvalidGeometry("Penumbra authored sheet requires finite nonempty triangles");
const CONFLICT: CertificateError = CertificateError::InvalidGeometry("Penumbra authored sheet has overlapping, folded or nonconforming triangles");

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
        if (self.cancelled)() { Err(CertificateError::Cancelled) } else { Ok(()) }
    }
}

fn graph_axis(triangles: &[[V3; 3]], meter: &mut Meter<'_, impl FnMut() -> bool>) -> Result<usize, CertificateError> {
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
        let first = triangles[0].map(|p| project(p, axis));
        let orientation = orient(first[0], first[1], first[2]).signum();
        if orient(first[0], first[1], first[2]) == 0.0 {
            continue;
        }
        let mut valid = true;
        for t in triangles {
            meter.step()?;
            let p = t.map(|p| project(p, axis));
            let s = orient(p[0], p[1], p[2]);
            if s == 0.0 || s.signum() != orientation {
                valid = false;
                break;
            }
        }
        if valid {
            return Ok(axis);
        }
    }
    Err(CertificateError::InvalidGeometry("Penumbra authored sheet must form a consistently wound single-valued surface"))
}

#[derive(Clone, Copy, Debug)]
struct Box2 {
    lo: V2,
    hi: V2,
}
impl Box2 {
    fn new(t: [V3; 3], axis: usize) -> Self {
        let p = t.map(|p| project(p, axis));
        Self { lo: std::array::from_fn(|k| p[0][k].min(p[1][k]).min(p[2][k])), hi: std::array::from_fn(|k| p[0][k].max(p[1][k]).max(p[2][k])) }
    }
    fn join(self, b: Self) -> Self {
        Self { lo: std::array::from_fn(|k| self.lo[k].min(b.lo[k])), hi: std::array::from_fn(|k| self.hi[k].max(b.hi[k])) }
    }
    fn overlaps(self, b: Self) -> bool {
        // Strict separation only: exact edge/vertex contact must reach compatible.
        !(0..2).any(|k| self.hi[k] < b.lo[k] || b.hi[k] < self.lo[k])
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
pub(super) fn scratch_bytes(n: usize) -> Option<usize> {
    let d = depth(n)?;
    let bytes = n
        .checked_mul(std::mem::size_of::<Item>())?
        .checked_add(nodes_for(n)?.checked_mul(std::mem::size_of::<Node>())?)?
        .checked_add(d.checked_mul(std::mem::size_of::<BuildTask>())?)?
        .checked_add(d.checked_mul(std::mem::size_of::<usize>())?)?;
    (bytes <= isize::MAX as usize).then_some(bytes)
}
/// Conservative work units, derived from actual count, not a triangle cap.
/// A node of m items scans at most m items and its fallible selection uses
/// at most m*(m+1)/2 partition units. Balanced children halve m. Across
/// the tree this is bounded by 3*n*n (including small node overhead).
/// Queries visit <= n*(2*n-1) nodes, exact tests <= n*(n-1)/2.
/// The linear term covers scans of three projection axes, input and dispatch.
pub(super) fn work_bound(n: usize) -> Option<u64> {
    let n = u64::try_from(n).ok()?;
    if n == 0 {
        return None;
    }
    n.checked_mul(n)?.checked_mul(8)?.checked_add(n.checked_mul(16)?)
}

fn reserved<T>(n: usize) -> Result<Vec<T>, CertificateError> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| MEMORY)?;
    Ok(v)
}
fn less(a: Item, b: Item, axis: usize) -> bool {
    // f64 sums of finite f32 endpoints cannot overflow. Ordinal tie-break
    // removes ambiguous ordering even for coincident projected centers.
    let key = |x: Item| x.bounds.lo[axis] + x.bounds.hi[axis];
    key(a).total_cmp(&key(b)).then(a.index.cmp(&b.index)).is_lt()
}

// Fallible deterministic middle-pivot selection. Unlike a library sort, this
// can stop inside the partition loop. No extra storage. Bad partitions consume
// metered work too. Final proof does not depend on tree ordering/quality.
fn select_mid(items: &mut [Item], mid: usize, axis: usize, meter: &mut Meter<'_, impl FnMut() -> bool>) -> Result<(), CertificateError> {
    let (mut lo, mut hi) = (0, items.len());
    while hi - lo > 1 {
        meter.step()?;
        let pivot = lo + (hi - lo) / 2;
        let last = hi - 1;
        items.swap(pivot, last);
        let value = items[last];
        let mut split = lo;
        for j in lo..last {
            meter.step()?;
            if less(items[j], value, axis) {
                items.swap(split, j);
                split += 1;
            }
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
        items.push(Item { index, bounds: Box2::new(*t, axis) });
    }
    let mut nodes = reserved(nodes_for(n).ok_or(MEMORY)?)?;
    let placeholder = Node { bounds: items[0].bounds, min_index: 0, first: 0, second: usize::MAX };
    nodes.push(placeholder);
    let mut build = reserved(depth(n).ok_or(MEMORY)?)?;
    build.push(BuildTask { first: 0, end: n, node: 0 });
    while let Some(task) = build.pop() {
        meter.step()?;
        let group = &mut items[task.first..task.end];
        let mut bounds = group[0].bounds;
        let mut min_index = group[0].index;
        for i in &group[1..] {
            meter.step()?;
            bounds = bounds.join(i.bounds);
            min_index = min_index.min(i.index);
        }
        let mut node = Node { bounds, min_index, first: group[0].index, second: usize::MAX };
        if group.len() > 1 {
            let k = usize::from(bounds.hi[1] - bounds.lo[1] > bounds.hi[0] - bounds.lo[0]);
            let mid = group.len() / 2;
            select_mid(group, mid, k, meter)?;
            node.first = nodes.len();
            nodes.push(placeholder);
            node.second = nodes.len();
            nodes.push(placeholder);
            let cut = task.first + mid;
            build.push(BuildTask { first: cut, end: task.end, node: node.second });
            build.push(BuildTask { first: task.first, end: cut, node: node.first });
        }
        nodes[task.node] = node;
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
            let node = nodes[idx];
            if !bounds.overlaps(node.bounds) {
                continue;
            }
            if node.second != usize::MAX {
                if nodes[node.first].min_index <= nodes[node.second].min_index {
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

pub(super) fn certify(
    triangles: &[[V3; 3]],
    scratch_budget_bytes: usize,
    work_budget: &mut u64,
    cancelled: impl FnMut() -> bool,
) -> Result<(), CertificateError> {
    let mut meter = Meter { remaining: work_budget, cancelled, until_poll: 0 };
    meter.poll()?;
    if triangles.is_empty() {
        return Err(INVALID);
    }
    let scratch = scratch_bytes(triangles.len()).ok_or(MEMORY)?;
    if scratch > scratch_budget_bytes {
        return Err(MEMORY);
    }
    let axis = graph_axis(triangles, &mut meter)?;
    candidates(triangles, axis, scratch_budget_bytes, &mut meter, |i, j| compatible(triangles[i], triangles[j], axis)).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn qualify(t: &[[V3; 3]], cancel: impl FnMut() -> bool) -> Result<(), CertificateError> {
        certify(t, scratch_bytes(t.len()).unwrap(), &mut work_bound(t.len()).unwrap(), cancel)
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
        let mut meter = Meter { remaining: &mut rem, cancelled: || false, until_poll: 0 };
        let mut order = Vec::new();
        candidates(t, axis, scratch_bytes(t.len()).unwrap(), &mut meter, |i, j| {
            order.push((i, j));
            true
        })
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
                    let span =
                        |a: [V2; 3], k: usize| a.into_iter().map(|p| p[k]).fold([f64::INFINITY, f64::NEG_INFINITY], |[l, h], v| [l.min(v), h.max(v)]);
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
            let mut meter = Meter { remaining: &mut rem, cancelled: || false, until_poll: 0 };
            assert_eq!(candidates(t, axis, scratch_bytes(t.len()).unwrap(), &mut meter, |i, j| compatible(t[i], t[j], axis)).is_ok(), all);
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
        let one_ulp_gap = [[f32::from_bits(1.0f32.to_bits() + 1), 0., 0.], [2., 0., 0.], [1.5, 0.5, 0.]];
        let m = f32::MAX;
        let huge = [[-m, -m, 0.], [m, -m, 0.], [0., m, 0.]];
        let tiny = [[0., 0., 0.], [f32::from_bits(1), 0., 0.], [0., f32::from_bits(1), 0.]];
        for t in [vec![a, b], vec![a, point], vec![a, b, folded], vec![a, junction], vec![a, one_ulp_gap], vec![huge, tiny], vec![a, a]] {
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
        assert_eq!(certify(&t, scratch - 1, &mut remaining, || false), Err(MEMORY));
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
        assert_eq!(certify(&[nan], scratch, &mut remaining, || false), Err(INVALID));
        assert_eq!(certify(&[], scratch, &mut remaining, || false), Err(INVALID));
    }
    #[test]
    fn work_units_are_independent_of_32_bit_address_width() {
        let n = 40_000u32;
        // A 32-bit process could represent this length and allocate the
        // conservative heap payload. The worst-case WORK bound, however,
        // needs more than 32 bits. Do not truncate or reject it.
        assert!(scratch_bytes(n as usize).unwrap() as u64 <= i32::MAX as u64);
        let work = work_bound(n as usize).unwrap();
        assert_eq!(work, 12_800_640_000u64);
        assert!(work > u32::MAX as u64);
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
        assert_eq!(work_bound(lo as usize), Some(u64::try_from(8 * m * m + 16 * m).unwrap()));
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
        let mut meter = Meter { remaining: &mut rem, cancelled: || false, until_poll: 0 };
        assert_eq!(candidates(&repeated, axis, scratch_bytes(repeated.len()).unwrap(), &mut meter, |_, _| true), Err(WORK));
        let mut rem = work_bound(repeated.len()).unwrap();
        assert_eq!(certify(&repeated, scratch_bytes(repeated.len()).unwrap(), &mut rem, || false), Err(CONFLICT));
    }
    #[test]
    fn hardware_capacity_counts_and_shared_budget() {
        let specs = [(32usize, 64usize, 4096usize), (96, 96, 18186), (90, 90, 15908), (142, 141, 40000)];
        // This is a conservative phase budget derived from actual counts,
        // not a renderer limit or a GPU admission simulation.
        let mut rem = specs.iter().map(|(_, _, n)| work_bound(*n).unwrap()).try_fold(0u64, u64::checked_add).unwrap();
        let shared_scratch = specs.iter().map(|(_, _, n)| scratch_bytes(*n).unwrap()).max().unwrap();
        for (w, h, n) in specs {
            let t = curve(w, h, n);
            assert_eq!(t.len(), n);
            let mut local = work_bound(n).unwrap();
            let start = Instant::now();
            let mut meter = Meter { remaining: &mut local, cancelled: || false, until_poll: 0 };
            let axis = graph_axis(&t, &mut meter).unwrap();
            let stats = candidates(&t, axis, scratch_bytes(n).unwrap(), &mut meter, |i, j| compatible(t[i], t[j], axis)).unwrap();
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
