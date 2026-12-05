//! Original: Ramer-Douglas-Peucker thinning of an over-sampled paper polyline to a chord
//! tolerance; no implementation is ported from another product.

/// The distance between two paper points.
fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    (dx * dx + dy * dy).sqrt()
}

/// Perpendicular distance from `p` to the finite segment `a..b`.
pub fn point_to_segment_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    if len2 <= 0.0 {
        return dist(p, a);
    }
    let t = (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0);
    dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

/// The indices of the points of `pts` that an iterative Ramer-Douglas-Peucker pass keeps within
/// `tol` mm, in order. It always keeps the first and last points; a closed loop (first and last
/// within `eps`) is split at its vertex farthest from the start first, so it never collapses to a
/// single point.
pub fn kept(pts: &[[f64; 2]], tol: f64, eps: f64) -> Vec<usize> {
    if pts.len() <= 2 {
        return (0..pts.len()).collect();
    }
    let last = pts.len() - 1;
    let mut keep = vec![false; pts.len()];
    if let Some(slot) = keep.first_mut() {
        *slot = true;
    }
    if let Some(slot) = keep.get_mut(last) {
        *slot = true;
    }
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let closed_loop = pts.first().zip(pts.get(last)).is_some_and(|(a, b)| dist(*a, *b) <= eps);
    match pts.first() {
        Some(&start) if closed_loop && pts.len() >= 4 => {
            let mut best_i = 1usize;
            let mut best_d = -1.0f64;
            for (i, &p) in pts.iter().enumerate().take(last).skip(1) {
                let d = dist(start, p);
                if d > best_d {
                    best_d = d;
                    best_i = i;
                }
            }
            if let Some(slot) = keep.get_mut(best_i) {
                *slot = true;
            }
            stack.push((0, best_i));
            stack.push((best_i, last));
        }
        _ => stack.push((0, last)),
    }
    while let Some((lo, hi)) = stack.pop() {
        if hi <= lo + 1 {
            continue;
        }
        let (Some(&a), Some(&b)) = (pts.get(lo), pts.get(hi)) else { continue };
        let mut best_i = lo;
        let mut best_d = -1.0f64;
        for (i, &p) in pts.iter().enumerate().take(hi).skip(lo + 1) {
            let d = point_to_segment_dist(p, a, b);
            if d > best_d {
                best_d = d;
                best_i = i;
            }
        }
        if best_d > tol && best_i > lo && best_i < hi {
            if let Some(slot) = keep.get_mut(best_i) {
                *slot = true;
            }
            stack.push((lo, best_i));
            stack.push((best_i, hi));
        }
    }
    keep.iter().enumerate().filter_map(|(i, &k)| k.then_some(i)).collect()
}
