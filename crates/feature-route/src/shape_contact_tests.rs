//! Parity of the box-pruned `Shape::closest_contact` with the all-pairs scan it replaced, and
//! counts of the segment distances each one evaluates.

use super::*;
use cad_geom::det::DetMath;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// Unpruned reference: measure travel between the two closest points, not
/// between the midpoints of their segments (which can be arbitrarily far apart).
fn old_closest_contact(shape: &Shape, diameter: f64) -> (Option<Contact>, usize) {
    if !diameter.is_finite() || diameter <= 0.0 {
        return (None, 0);
    }
    let mut segments = Vec::new();
    let mut along = 0.0;
    for (s, span) in shape.spans.iter().enumerate() {
        for (i, pair) in span.points.windows(2).enumerate() {
            segments.push(((s, i), pair[0], pair[1], along));
            along += (pair[1] - pair[0]).len();
        }
    }
    let mut calls = 0;
    let mut best: Option<Contact> = None;
    for (k, &(first, a0, a1, sa)) in segments.iter().enumerate() {
        for &(second, b0, b1, sb) in segments.iter().skip(k + 1) {
            if sb + (b1 - b0).len() - sa <= 2.0 * diameter {
                continue;
            }
            calls += 1;
            let (distance, at) = segment_distance(a0, a1, b0, b1, 2.0 * diameter - (sb - sa));
            if distance < diameter && best.as_ref().is_none_or(|c| distance < c.distance_mm) {
                best = Some(Contact { first, second, distance_mm: distance, at });
            }
        }
    }
    (best, calls)
}

/// A cable of one span through `points`, its length the polyline's.
fn cable(points: Vec<Vec3>) -> Shape {
    let length_mm = points.windows(2).map(|p| (p[1] - p[0]).len()).sum();
    let tangents = vec![v(1.0, 0.0, 0.0); points.len().saturating_sub(1)];
    Shape { spans: vec![SpanShape { force: Vec3::ZERO, length_mm, points, tangents }], energy: 0.0, iterations: 0, taut: false }
}

fn key(c: &Option<Contact>) -> Option<(usize, usize, usize, usize, [u64; 4])> {
    c.as_ref()
        .map(|c| (c.first.0, c.first.1, c.second.0, c.second.1, [c.distance_mm.to_bits(), c.at.x.to_bits(), c.at.y.to_bits(), c.at.z.to_bits()]))
}

/// The new answer and the number of segment distances it took.
fn new_closest_contact(shape: &Shape, diameter: f64) -> (Option<Contact>, usize) {
    PREDICATE_CALLS.with(|c| c.set(0));
    let found = shape.closest_contact(diameter);
    (found, PREDICATE_CALLS.with(|c| c.get()))
}

fn same(shape: &Shape, diameter: f64) -> Option<Contact> {
    let (old, old_calls) = old_closest_contact(shape, diameter);
    let (new, new_calls) = new_closest_contact(shape, diameter);
    assert_eq!(key(&old), key(&new), "diameter {diameter}");
    assert!(new_calls <= old_calls);
    new
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn walk(rng: &mut Rng, n: usize, step: f64, snap: f64) -> Vec<Vec3> {
    let mut p = v(0.0, 0.0, 0.0);
    let mut points = vec![p];
    for _ in 0..n {
        p += v(rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5) * (2.0 * step);
        if snap > 0.0 {
            p = v((p.x / snap).round() * snap, (p.y / snap).round() * snap, (p.z / snap).round() * snap);
        }
        points.push(p);
    }
    points
}

#[test]
fn a_sharp_fold_can_touch_either_side_of_the_shared_vertex() {
    // Each side is 10 mm. Backing up and going on 2.5 mm gives 5 mm of
    // travel and a separation sqrt(0.5²+1.5²) < OD2. The unconstrained
    // minimum at the shared vertex is *not* a contact.
    let sh = cable(vec![v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0), v(2.0, 6.0, 0.0)]);
    let c = sh.closest_contact(2.0).unwrap();
    assert!((c.distance_mm - 4.0 / 10.0_f64.sqrt()).abs() < 1e-9);
}

#[test]
fn random_cables_give_the_scans_contact_bit_for_bit() {
    let mut rng = Rng(7);
    let mut touching = 0;
    for case in 0..400 {
        let snap = if case % 2 == 0 { 0.5 } else { 0.0 };
        let n = 5 + (rng.next() * 120.0) as usize;
        let step = 0.5 + 2.5 * rng.next();
        let shape = cable(walk(&mut rng, n, step, snap));
        let diameter = 0.5 + 5.5 * rng.next();
        touching += usize::from(same(&shape, diameter).is_some());
    }
    assert!(touching > 50, "only {touching} cables touch themselves");
}

#[test]
fn several_spans_duplicates_and_degenerate_segments_agree() {
    let mut rng = Rng(11);
    for _ in 0..100 {
        let mut points = walk(&mut rng, 40, 1.5, 1.0);
        let at = points[10];
        points[20] = at;
        points[21] = at;
        points.extend_from_slice(&points.clone());
        let mut shape = cable(points);
        let second = SpanShape { force: Vec3::ZERO, length_mm: 0.0, points: vec![v(0.0, 0.0, 0.0); 4], tangents: vec![v(1.0, 0.0, 0.0); 3] };
        shape.spans.push(second);
        shape.spans.push(cable(walk(&mut rng, 30, 1.0, 0.5)).spans.remove(0));
        same(&shape, 0.5 + 3.0 * rng.next());
    }
}

#[test]
fn a_long_step_meeting_its_neighbour_is_not_a_self_contact() {
    let straight = cable((0..=160).map(|i| v(10.0 * f64::from(i), 0.0, 0.0)).collect());
    assert!(same(&straight, 2.0).is_none());
    let folded = cable(vec![v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0), v(100.0, 1.0, 0.0), v(1.0, 1.0, 0.0)]);
    assert_eq!(same(&folded, 2.0).unwrap().distance_mm, 1.0);
}

#[test]
fn a_distance_exactly_the_diameter_is_no_contact() {
    let mut points: Vec<Vec3> = (0..=10).map(|i| v(5.0 * f64::from(i), 0.0, 0.0)).collect();
    points.extend((0..=10).map(|i| v(50.0 - 5.0 * f64::from(i), 4.0, 0.0)));
    let shape = cable(points);
    assert!(same(&shape, 4.0).is_none());
    assert!(same(&shape, 4.0 + 1e-9).is_some());
    assert!(same(&shape, 4.0 - 1e-9).is_none());
}

#[test]
fn non_finite_and_huge_values_fall_back_to_the_scan() {
    let mut rng = Rng(3);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
        for at in [0, 7, 30] {
            let mut points = walk(&mut rng, 40, 1.5, 0.5);
            points[at] = v(bad, points[at].y, points[at].z);
            same(&cable(points), 3.0);
        }
    }
    let mut shape = cable(walk(&mut rng, 40, 1.5, 0.5));
    shape.spans[0].length_mm = f64::NAN;
    same(&shape, 3.0);
    let shape = cable(walk(&mut rng, 40, 1.5, 0.5));
    for diameter in [f64::NAN, f64::INFINITY, 0.0, -1.0, 1e300] {
        same(&shape, diameter);
    }
}

#[test]
fn the_longest_cable_agrees() {
    let mut rng = Rng(5);
    let shape = cable(walk(&mut rng, MAX_SEGMENTS, 1.5, 0.0));
    same(&shape, 4.0);
}

/// A cable of `MAX_SEGMENTS` segments of about 3 mm, looped through a 200 x 160 x 120 mm box.
fn loose_coil() -> Shape {
    let n = MAX_SEGMENTS;
    let point = |i: usize| {
        let t = i as f64 * 0.011;
        v(100.0 * (3.0 * t).det_sin(), 80.0 * (5.0 * t + 1.0).det_sin(), 60.0 * (7.0 * t + 2.0).det_sin())
    };
    cable((0..=n).map(point).collect())
}

#[test]
fn pruning_cuts_the_segment_distances_a_great_deal() {
    let shape = loose_coil();
    let (old, before) = old_closest_contact(&shape, 4.0);
    let (new, after) = new_closest_contact(&shape, 4.0);
    assert_eq!(key(&old), key(&new));
    assert!(before > 500_000, "{before} pairs");
    assert!(after * 20 < before, "{after} of {before} segment distances");
}

#[test]
#[ignore = "prints the segment distances before and after"]
fn bench_counts() {
    let shape = loose_coil();
    for diameter in [1.0, 4.0, 8.0] {
        let (old, before) = old_closest_contact(&shape, diameter);
        let (new, after) = new_closest_contact(&shape, diameter);
        assert_eq!(key(&old), key(&new));
        println!("segments {MAX_SEGMENTS} diameter {diameter}: segment distances before {before}, after {after}, contact {}", new.is_some());
    }
}
