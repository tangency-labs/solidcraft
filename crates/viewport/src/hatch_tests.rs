//! Tests of the section hatch: the neighbour search is compared with the loops it replaced, kept
//! below as the reference.

use super::*;

// ---- the reference: `touching` as it was, every pair of parts and every pair of segments of a cell

mod reference {
    use super::super::*;

    pub(super) fn touching(parts: &[CutPart], normal: Vec3) -> (HashMap<usize, Vec<usize>>, Counts) {
        let mut counts = Counts::default();
        let u = normal.any_perp();
        let v = normal.cross(u).normalized().unwrap_or(Vec3::Y);
        let flat = |p: Vec3| Vec2::new(p.dot(u), p.dot(v));
        let cuts: Vec<Vec<(Vec2, Vec2)>> = parts
            .iter()
            .map(|p| p.segments.iter().map(|(a, b)| (flat(*a), flat(*b))).filter(|(a, b)| a.is_finite() && b.is_finite()).collect())
            .collect();
        let boxes: Vec<Option<(Vec2, Vec2)>> = cuts.iter().map(|c| bounds(c)).collect();
        let Some((lo, hi)) = boxes.iter().flatten().copied().reduce(|(a, b), (c, d)| (min2(a, c), max2(b, d))) else {
            return (HashMap::new(), counts);
        };
        let extent = (hi - lo).len();
        if !(extent.is_finite() && extent > 0.0) {
            return (HashMap::new(), counts);
        }
        let eps = extent * TOUCH;
        let mut pairs: HashSet<(usize, usize)> = HashSet::new();
        // Outlines closer than `eps`: through a grid of cells at least `eps` wide, each holding the
        // pieces of segments (no longer than a cell) whose box, grown by half of `eps`, reaches it.
        let cell = eps.max(extent / 1024.0);
        let mut grid: HashMap<(i64, i64), Vec<(usize, usize)>> = HashMap::new();
        let at = |x: f64, o: f64| ((x - o) / cell).floor() as i64;
        for (pi, cut) in cuts.iter().enumerate() {
            for (si, (a, b)) in cut.iter().enumerate() {
                let pieces = ((*b - *a).len() / cell).ceil().clamp(1.0, 4096.0) as usize;
                let mut last = None;
                for k in 0..pieces {
                    let (p, q) = (a.lerp(*b, k as f64 / pieces as f64), a.lerp(*b, (k + 1) as f64 / pieces as f64));
                    let (x0, x1) = (at(p.x.min(q.x) - eps / 2.0, lo.x), at(p.x.max(q.x) + eps / 2.0, lo.x));
                    let (y0, y1) = (at(p.y.min(q.y) - eps / 2.0, lo.y), at(p.y.max(q.y) + eps / 2.0, lo.y));
                    for x in x0..=x1 {
                        for y in y0..=y1 {
                            // Consecutive pieces share cells: the segment goes in each cell once.
                            if last.is_some_and(|(lx0, lx1, ly0, ly1)| (lx0..=lx1).contains(&x) && (ly0..=ly1).contains(&y)) {
                                continue;
                            }
                            grid.entry((x, y)).or_default().push((pi, si));
                        }
                    }
                    last = Some((x0, x1, y0, y1));
                }
            }
        }
        for list in grid.values() {
            for (k, &(pa, sa)) in list.iter().enumerate() {
                for &(pb, sb) in list.iter().skip(k + 1) {
                    let pair = (pa.min(pb), pa.max(pb));
                    if pa == pb || pairs.contains(&pair) {
                        continue;
                    }
                    counts.grid_pairs += 1;
                    let seg = |p: usize, s: usize| cuts.get(p).and_then(|c| c.get(s)).copied();
                    if let (Some(x), Some(y)) = (seg(pa, sa), seg(pb, sb))
                        && {
                            counts.distance += 1;
                            segment_distance(x, y) <= eps
                        }
                    {
                        pairs.insert(pair);
                    }
                }
            }
        }
        // Overlap without outlines that meet: one part's cut lies inside the other's material.
        let mut rows: HashMap<usize, Rows> = HashMap::new();
        for a in 0..cuts.len() {
            for b in a + 1..cuts.len() {
                if pairs.contains(&(a, b)) {
                    continue;
                }
                counts.overlap_pairs += 1;
                let (Some(Some(ba)), Some(Some(bb))) = (boxes.get(a), boxes.get(b)) else { continue };
                if ba.1.x < bb.0.x || bb.1.x < ba.0.x || ba.1.y < bb.0.y || bb.1.y < ba.0.y {
                    continue;
                }
                let mut inside = |outer: usize, inner: usize, rows: &mut HashMap<usize, Rows>| {
                    let (Some(o), Some(Some(first))) = (cuts.get(outer), cuts.get(inner).map(|c| c.first())) else { return false };
                    let r = rows.entry(outer).or_insert_with(|| Rows::new(o));
                    counts.contains += 1;
                    r.contains(o, first.0.lerp(first.1, 0.5))
                };
                if inside(a, b, &mut rows) || inside(b, a, &mut rows) {
                    pairs.insert((a, b));
                }
            }
        }
        let mut out: HashMap<usize, Vec<usize>> = HashMap::new();
        for (a, b) in pairs {
            out.entry(a).or_default().push(b);
            out.entry(b).or_default().push(a);
        }
        (out, counts)
    }
}

// ---- inputs

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

type Seg = (Vec3, Vec3);

fn p(x: f64, y: f64) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

fn polygon(points: &[(f64, f64)]) -> Vec<Seg> {
    (0..points.len()).map(|i| (p(points[i].0, points[i].1), p(points[(i + 1) % points.len()].0, points[(i + 1) % points.len()].1))).collect()
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Seg> {
    polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
}

fn ring(cx: f64, cy: f64, r: f64, n: usize) -> Vec<Seg> {
    let at = |i: usize| {
        let t = std::f64::consts::TAU * (i % n) as f64 / n as f64;
        (cx + r * t.cos(), cy + r * t.sin())
    };
    (0..n).map(|i| (p(at(i).0, at(i).1), p(at(i + 1).0, at(i + 1).1))).collect()
}

fn parts_of<'a>(shapes: &'a [Vec<Seg>]) -> Vec<CutPart<'a>> {
    shapes.iter().enumerate().map(|(i, s)| CutPart { seed: seed(&format!("part{i}")), segments: s }).collect()
}

fn sorted(mut m: HashMap<usize, Vec<usize>>) -> Vec<(usize, Vec<usize>)> {
    let mut v: Vec<_> = m
        .drain()
        .map(|(k, mut l)| {
            l.sort_unstable();
            (k, l)
        })
        .collect();
    v.sort();
    v
}

/// The neighbours of the new and the old search, which must be the same sets (the order of a list
/// follows the iteration of a hash set, which is not the same from one run to the next), and the
/// hatches, which must be the same.
fn same(shapes: &[Vec<Seg>], normal: Vec3) -> (Counts, Counts) {
    let parts = parts_of(shapes);
    COUNTS.with(|c| c.set(Counts::default()));
    let new = touching(&parts, normal);
    let new_counts = COUNTS.with(|c| c.get());
    let (old, old_counts) = reference::touching(&parts, normal);
    assert_eq!(sorted(new), sorted(old.clone()));
    assert_eq!(hatches(&parts, normal), assign(&parts, &old));
    (old_counts, new_counts)
}

fn random_shapes(rng: &mut Rng, count: usize, span: f64) -> Vec<Vec<Seg>> {
    (0..count)
        .map(|_| {
            let (x, y) = (rng.unit() * span, rng.unit() * span);
            match rng.below(4) {
                0 => rect(x, y, x + rng.unit() * span / 4.0, y + rng.unit() * span / 4.0),
                1 => ring(x, y, rng.unit() * span / 5.0, 3 + rng.below(40)),
                2 => (0..1 + rng.below(30))
                    .map(|_| (p(x + rng.unit() * span / 6.0, y + rng.unit() * span / 6.0), p(x + rng.unit() * span / 6.0, y)))
                    .collect(),
                _ => Vec::new(),
            }
        })
        .collect()
}

// ---- parity

#[test]
fn random_cuts_give_the_same_neighbours_and_hatches() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let cases: Vec<(Vec<Vec<Seg>>, Vec3)> = (0..300)
        .map(|round| {
            let count = 1 + rng.below(14);
            let shapes = random_shapes(&mut rng, count, [10.0, 1000.0, 1e6][round % 3]);
            let normal = if round % 2 == 0 { Vec3::Z } else { Vec3::new(1.0, 2.0, 3.0) };
            (shapes, normal)
        })
        .collect();

    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(cases.len().max(1));
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some((shapes, normal)) = cases.get(idx) else {
                        break;
                    };
                    same(shapes, *normal);
                }
            });
        }
    });
}

#[test]
fn grid_aligned_cuts_with_shared_edges_give_the_same_neighbours() {
    let mut rng = Rng(7);
    for _ in 0..100 {
        let shapes: Vec<Vec<Seg>> = (0..2 + rng.below(10))
            .map(|_| {
                let (x, y) = (rng.below(5) as f64 * 10.0, rng.below(5) as f64 * 10.0);
                rect(x, y, x + 10.0, y + 10.0)
            })
            .collect();
        same(&shapes, Vec3::Z);
    }
}

#[test]
fn a_gap_at_the_tolerance_is_the_same_on_both_sides_of_it() {
    // A frame of 1000 by 1000 fixes the extent, so the tolerance is the same for all gaps.
    let extent = (Vec2::new(1000.0, 1000.0)).len();
    let eps = extent * TOUCH;
    for factor in [0.0, 0.5, 0.999_999, 1.0 - 1e-12, 1.0, 1.0 + 1e-12, 1.000_001, 2.0] {
        let gap = eps * factor;
        let shapes = vec![
            rect(0.0, 0.0, 1000.0, 1000.0),
            rect(100.0, 100.0, 200.0, 200.0),
            rect(200.0 + gap, 100.0, 300.0, 200.0),
            rect(100.0, 200.0 + gap, 150.0, 300.0),
        ];
        same(&shapes, Vec3::Z);
    }
}

#[test]
fn duplicates_and_degenerate_parts_give_the_same_neighbours() {
    let square = rect(0.0, 0.0, 10.0, 10.0);
    let point = vec![(p(5.0, 5.0), p(5.0, 5.0)); 3];
    let shapes =
        vec![square.clone(), square.clone(), point.clone(), point, Vec::new(), rect(2.0, 2.0, 3.0, 3.0), vec![(p(20.0, 20.0), p(20.0, 20.0))]];
    same(&shapes, Vec3::Z);
    same(std::slice::from_ref(&square), Vec3::Z);
    same(&[], Vec3::Z);
    same(&[Vec::new(), Vec::new()], Vec3::Z);
    same(&[vec![(p(1.0, 1.0), p(1.0, 1.0))], vec![(p(1.0, 1.0), p(1.0, 1.0))]], Vec3::Z);
}

#[test]
fn a_part_inside_another_without_touching_it_is_found() {
    let shapes = vec![rect(0.0, 0.0, 100.0, 100.0), rect(40.0, 40.0, 60.0, 60.0), rect(200.0, 0.0, 210.0, 10.0)];
    let parts = parts_of(&shapes);
    assert_eq!(sorted(touching(&parts, Vec3::Z)), vec![(0, vec![1]), (1, vec![0])]);
    same(&shapes, Vec3::Z);
}

#[test]
fn non_finite_and_huge_values_give_the_same_neighbours() {
    let nan = f64::NAN;
    let mut with_nan = rect(0.0, 0.0, 10.0, 10.0);
    with_nan.push((p(nan, 1.0), p(2.0, 2.0)));
    with_nan.push((p(1.0, f64::INFINITY), p(2.0, 2.0)));
    with_nan.push((p(f64::NEG_INFINITY, 0.0), p(2.0, 2.0)));
    same(&[with_nan.clone(), rect(10.0, 0.0, 20.0, 10.0)], Vec3::Z);
    same(&[vec![(p(nan, nan), p(nan, nan))], rect(0.0, 0.0, 1.0, 1.0)], Vec3::Z);
    same(&[rect(0.0, 0.0, 1e300, 1e300), rect(1e300, 0.0, 2e300, 1e300), rect(1.0, 1.0, 2.0, 2.0)], Vec3::Z);
    same(&[rect(-1e308, -1e308, 1e308, 1e308), rect(0.0, 0.0, 1.0, 1.0)], Vec3::Z);
    same(&[rect(1e15, 1e15, 1e15 + 10.0, 1e15 + 10.0), rect(1e15 + 10.0, 1e15, 1e15 + 20.0, 1e15 + 10.0)], Vec3::Z);
    same(&[rect(0.0, 0.0, 1.0, 1.0), rect(1.0, 0.0, 2.0, 1.0)], Vec3::new(f64::NAN, 0.0, 1.0));
}

#[test]
fn caps_on_cells_pieces_and_rows_are_reached_the_same_way() {
    // Many segments in one part (more than the rows it may have take), long segments over tiny
    // cells (the pieces of a segment are capped), and tiny parts beside a huge one.
    let big = ring(0.0, 0.0, 500.0, 6000);
    let long = vec![(p(-500.0, 0.0), p(500.0, 0.0)), (p(0.0, -500.0), p(0.0, 500.0))];
    let shapes = vec![big, long, ring(100.0, 100.0, 1e-4, 8), ring(100.0, 100.0 + 2e-4, 1e-4, 8), rect(-1e-3, -1e-3, 1e-3, 1e-3)];
    same(&shapes, Vec3::Z);
}

// ---- counts

/// A section of a plate with a grid of bores holding pins, as a realistic cut: every pin touches
/// its bore's plate (tessellated its own way), and a row of loose parts lies beside.
fn plate_with_pins(columns: usize, rows: usize) -> Vec<Vec<Seg>> {
    let mut shapes = vec![rect(0.0, 0.0, columns as f64 * 30.0, rows as f64 * 30.0)];
    for c in 0..columns {
        for r in 0..rows {
            let (x, y) = (15.0 + c as f64 * 30.0, 15.0 + r as f64 * 30.0);
            shapes.push(ring(x, y, 8.0, 48));
            shapes.push(ring(x, y, 8.0 - 1e-5, 31));
        }
    }
    shapes
}

/// Two combs of long parallel segments, the teeth of one a little farther than the tolerance from
/// the teeth of the other: they share many cells of the grid and never touch.
fn combs(teeth: usize) -> Vec<Vec<Seg>> {
    let comb = |shift: f64| (0..teeth).map(|k| (p(0.0, k as f64 * 2.4 + shift), p(1000.0, k as f64 * 2.4 + shift))).collect::<Vec<Seg>>();
    vec![comb(0.0), comb(1.2)]
}

#[test]
fn the_counts_fall_a_great_deal() {
    let (old, new) = same(&plate_with_pins(8, 6), Vec3::Z);
    assert!(new.overlap_pairs * 4 <= old.overlap_pairs, "pairs {old:?} -> {new:?}");
    assert!(new.contains <= old.contains, "contains {old:?} -> {new:?}");
    let (old, new) = same(&combs(20), Vec3::Z);
    assert!(old.distance >= 1000, "distances {old:?} -> {new:?}");
    assert!(new.distance * 4 <= old.distance, "distances {old:?} -> {new:?}");
}

#[test]
#[ignore = "prints the counts before and after on a realistic cut"]
fn bench_counts() {
    for (c, r) in [(4, 3), (8, 6), (16, 12)] {
        let (old, new) = same(&plate_with_pins(c, r), Vec3::Z);
        println!(
            "pins, {} parts: before {old:?}
                after  {new:?}",
            1 + 2 * c * r
        );
    }
    for teeth in [10, 20, 40] {
        let (old, new) = same(&combs(teeth), Vec3::Z);
        println!(
            "combs, {teeth} teeth: before {old:?}
                after  {new:?}"
        );
    }
}
