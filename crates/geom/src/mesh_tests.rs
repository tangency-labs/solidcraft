//! Tests of `mesh.rs`.
//!
//! [`InsideIndex`], the index behind [`MeshGeom::inside_index`] that the rib and `compare.rs`
//! ask, against the plain scan it stands for (#28136): the same count of crossings on every ray
//! and the same inside answer for every point, on random meshes and on the edge cases (corners,
//! edges and faces hit exactly, degenerate and non-finite triangles, points that are not finite,
//! huge and tiny coordinates), while testing far fewer triangles.

use super::*;

/// A small deterministic generator (the tests need no crate for randomness).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }
    fn vec(&mut self, r: f64) -> Vec3 {
        Vec3::new(self.range(-r, r), self.range(-r, r), self.range(-r, r))
    }
    fn within(&mut self, lo: Vec3, hi: Vec3) -> Vec3 {
        Vec3::new(self.range(lo.x, hi.x), self.range(lo.y, hi.y), self.range(lo.z, hi.z))
    }
}

/// The old answer: `Mesh::ray_crossings` as it was before #28136, copied, counting into `tested`
/// the triangles it tests.
fn scan_crossings(mesh: &Mesh, o: Vec3, dir: Vec3, tested: &mut usize) -> usize {
    mesh.triangles
        .iter()
        .filter_map(|t| mesh.tri(t))
        .filter(|&[a, b, c]| {
            *tested += 1;
            ray_crosses(a, b, c, o, dir)
        })
        .count()
}

/// The old answer: `Mesh::contains` as it was before #28136, copied (the majority of three skewed
/// rays).
fn scan_contains(mesh: &Mesh, p: Vec3, tested: &mut usize) -> bool {
    let dirs = [Vec3::new(0.5773, 0.5774, 0.5776), Vec3::new(-0.6123, 0.3141, 0.7254), Vec3::new(0.2718, -0.8414, 0.4673)];
    dirs.iter().filter(|d| scan_crossings(mesh, p, **d, tested) % 2 == 1).count() >= 2
}

/// `f`'s result, with the triangles and the boxes the trees tested meanwhile on this thread.
fn counted<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    TREE_TRIANGLES.with(|n| n.set(0));
    TREE_BOXES.with(|n| n.set(0));
    let out = f();
    (out, TREE_TRIANGLES.with(|n| n.get()), TREE_BOXES.with(|n| n.get()))
}

/// A closed box from `lo` to `hi`, each face cut into `k` × `k` squares of two triangles. Faces
/// meet on vertices with the same coordinates, so a ray through an edge or a corner is a ray
/// through triangles of two or three faces.
fn grid_box(lo: Vec3, hi: Vec3, k: u32) -> Mesh {
    let mut m = Mesh::default();
    let lerp = |a: f64, b: f64, i: u32| if i == k { b } else { a + (b - a) * (f64::from(i) / f64::from(k)) };
    for axis in 0..3 {
        for side in [lo, hi] {
            let base = m.positions.len() as u32;
            for j in 0..=k {
                for i in 0..=k {
                    m.positions.push(match axis {
                        0 => Vec3::new(side.x, lerp(lo.y, hi.y, i), lerp(lo.z, hi.z, j)),
                        1 => Vec3::new(lerp(lo.x, hi.x, i), side.y, lerp(lo.z, hi.z, j)),
                        _ => Vec3::new(lerp(lo.x, hi.x, i), lerp(lo.y, hi.y, j), side.z),
                    });
                }
            }
            let id = |i: u32, j: u32| base + j * (k + 1) + i;
            for j in 0..k {
                for i in 0..k {
                    m.triangles.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
                    m.triangles.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                }
            }
        }
    }
    m
}

/// `n` random triangles within `r` of the origin, every seventh one far smaller than the rest.
fn soup(n: u32, r: f64, rng: &mut Lcg) -> Mesh {
    let mut m = Mesh::default();
    for i in 0..n {
        let c = rng.vec(r);
        let size = if i.is_multiple_of(7) { r * 1e-9 } else { rng.range(0.01, 0.5) * r };
        m.positions.extend([c, c + rng.vec(size), c + rng.vec(size)]);
        m.triangles.push([3 * i, 3 * i + 1, 3 * i + 2]);
    }
    m
}

/// A ray direction: axis-aligned, in a coordinate plane, zero or skewed.
fn direction(k: usize, rng: &mut Lcg) -> Vec3 {
    match k % 6 {
        0 => [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)][(k / 6) % 3],
        1 => Vec3::new(rng.range(-1.0, 1.0), 0.0, rng.range(-1.0, 1.0)),
        2 if k % 60 == 2 => Vec3::ZERO,
        _ => rng.vec(1.0),
    }
}

/// Asserts the tree's crossings and inside answer are the scan's for `p`, along `dir` too.
fn assert_same(mesh: &Mesh, tree: &InsideIndex<'_>, p: Vec3, dir: Vec3, what: &str) {
    let mut tested = 0;
    let want = scan_contains(mesh, p, &mut tested);
    assert_eq!(mesh.contains(p), want, "{what}: the scan copy is `Mesh::contains`, at {p:?}");
    assert_eq!(tree.contains(p), want, "{what}: inside at {p:?}");
    if p.is_finite()
        && dir.is_finite()
        && let Some(t) = tree.tree.as_ref()
    {
        let want = scan_crossings(mesh, p, dir, &mut tested);
        assert_eq!(mesh.ray_crossings(p, dir), want, "{what}: the scan copy is `Mesh::ray_crossings`, from {p:?} along {dir:?}");
        assert_eq!(tree.crossings(t, p, &[dir]), [want], "{what}: crossings from {p:?} along {dir:?}");
        // Several rays in one walk: each counts as it does alone.
        let dirs = [dir, RAY_DIRS[1], -dir];
        let want = dirs.map(|d| scan_crossings(mesh, p, d, &mut tested));
        assert_eq!(tree.crossings(t, p, &dirs), want, "{what}: crossings in one walk from {p:?} along {dirs:?}");
    }
}

#[test]
fn the_tree_counts_the_crossings_and_answers_inside_as_the_scan_on_random_meshes() {
    let mut rng = Lcg(28136);
    let lo = Vec3::new(-3.0, -2.0, -1.0);
    let hi = Vec3::new(4.0, 2.5, 1.5);
    let meshes = [grid_box(lo, hi, 6), soup(300, 5.0, &mut rng), soup(40, 1e-3, &mut rng)];
    let cases: Vec<Vec<(usize, Vec3, Vec3)>> = meshes
        .iter()
        .map(|m| {
            (0..3000)
                .map(|k| {
                    let p = match k % 4 {
                        0 => rng.vec(6.0),
                        1 => rng.vec(2e-3),
                        // On a vertex.
                        2 => m.positions[k % m.positions.len()],
                        _ => rng.within(lo, hi),
                    };
                    (k, p, direction(k, &mut rng))
                })
                .collect()
        })
        .collect();
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    for (n, (m, pts)) in meshes.iter().zip(&cases).enumerate() {
        let tree = m.inside_index();
        assert!(tree.tree.is_some() && tree.loose.is_empty(), "mesh {n}: every triangle is in the hierarchy");
        let chunk = pts.len().div_ceil(workers);
        let tree_ref = &tree;
        let inside: usize = std::thread::scope(|s| {
            let handles: Vec<_> = pts
                .chunks(chunk)
                .map(|slice| {
                    s.spawn(move || {
                        let mut count = 0usize;
                        for &(k, p, d) in slice {
                            assert_same(m, tree_ref, p, d, &format!("mesh {n}, point {k}"));
                            count += usize::from(tree_ref.contains(p));
                        }
                        count
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).sum()
        });
        assert!(n != 0 || (inside > 500 && inside < 2500), "the box has points inside and outside: {inside}");
    }
}

#[test]
fn points_on_the_corners_edges_and_faces_of_a_box_answer_as_the_scan() {
    let m = grid_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 4.0, 4.0), 4);
    let tree = m.inside_index();
    let mut rng = Lcg(7);
    let mut points: Vec<Vec3> = m.positions.clone();
    for t in &m.triangles {
        let [a, b, c] = t.map(|i| m.positions[i as usize]);
        points.extend([(a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5, (a + b + c) * (1.0 / 3.0)]);
    }
    // A hair either side of each, and the signed zeros.
    let near: Vec<Vec3> = points
        .iter()
        .flat_map(|p| {
            let up = Vec3::new(p.x.next_up(), p.y, p.z.next_up());
            let down = Vec3::new(p.x, p.y.next_down(), p.z.next_down());
            let signed = Vec3::new(if p.x == 0.0 { -0.0 } else { p.x }, if p.y == 0.0 { -0.0 } else { p.y }, p.z);
            [up, down, signed]
        })
        .collect();
    points.extend(near);
    let cases: Vec<(usize, Vec3, Vec3)> = points.into_iter().enumerate().map(|(k, p)| (k, p, direction(k, &mut rng))).collect();
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    let chunk = cases.len().div_ceil(workers);
    let (m_ref, tree_ref) = (&m, &tree);
    std::thread::scope(|s| {
        let handles: Vec<_> = cases
            .chunks(chunk)
            .map(|slice| {
                s.spawn(move || {
                    for &(k, p, d) in slice {
                        assert_same(m_ref, tree_ref, p, d, &format!("point {k}"));
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

#[test]
fn degenerate_and_non_finite_triangles_and_points_answer_as_the_scan() {
    let mut m = grid_box(Vec3::new(-1.0, -1.0, -1.0), Vec3::new(1.0, 1.0, 1.0), 3);
    let first = m.positions.len() as u32;
    let extra = [
        // A point, a sliver along a line, and a sliver lying across the box.
        [Vec3::new(0.2, 0.3, 0.4); 3],
        [Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.5, 0.0, 0.0)],
        [Vec3::new(-2.0, -2.0, 0.1), Vec3::new(2.0, 2.0, 0.1), Vec3::new(2.0, 2.0, 0.1 + 1e-15)],
        // Corners that are not finite: the hierarchy leaves these three out.
        [Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(0.5, 0.5, 0.0), Vec3::new(0.0, 0.5, 0.5)],
        [Vec3::new(f64::INFINITY, 0.0, 0.0), Vec3::new(0.5, -0.5, 0.0), Vec3::new(0.0, 0.5, -0.5)],
        [Vec3::new(0.0, f64::NEG_INFINITY, 0.0), Vec3::new(-0.5, 0.5, 0.0), Vec3::new(0.0, -0.5, 0.5)],
        // Huge, and below the normal range.
        [Vec3::new(1e300, 0.0, 0.0), Vec3::new(-1e300, 1e300, 0.0), Vec3::new(0.0, -1e300, 1e300)],
        [Vec3::new(1e-310, 0.0, 0.0), Vec3::new(0.0, 1e-310, 0.0), Vec3::new(0.0, 0.0, 1e-310)],
    ];
    for (i, corners) in extra.iter().enumerate() {
        m.positions.extend(corners);
        let b = first + 3 * i as u32;
        m.triangles.push([b, b + 1, b + 2]);
    }
    // A corner that is not in the mesh: the scan skips the triangle, and so does the tree.
    m.triangles.push([0, 1, u32::MAX]);
    let tree = m.inside_index();
    assert_eq!(tree.loose.len(), 3, "the triangles with a corner that is not finite are tested on every ray");
    let mut rng = Lcg(11);
    let mut points = vec![
        Vec3::new(f64::NAN, 0.0, 0.0),
        Vec3::new(0.0, f64::INFINITY, 0.0),
        Vec3::new(0.0, 0.0, f64::NEG_INFINITY),
        Vec3::new(1e300, 1e300, 1e300),
        Vec3::new(-1e300, 0.0, 1e300),
        Vec3::new(1e-310, -1e-310, 0.0),
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(-0.0, -0.0, -0.0),
        Vec3::new(0.2, 0.3, 0.4),
        Vec3::new(0.0, 0.0, 0.1),
    ];
    points.extend((0..2000).map(|_| rng.vec(1.5)));
    points.extend((0..200).map(|_| rng.vec(1e300)));
    let cases: Vec<(usize, Vec3, Vec3)> = points.into_iter().enumerate().map(|(k, p)| (k, p, direction(k, &mut rng))).collect();
    // A box of huge coordinates, and one of tiny ones.
    let huge = (Vec3::new(1e300, 1e300, 1e300), Vec3::new(1.5e300, 1.2e300, 1.7e300));
    let tiny = (Vec3::new(1e-300, 0.0, 2e-300), Vec3::new(3e-300, 1e-300, 4e-300));
    let scaled: Vec<(Mesh, Vec<(usize, Vec3, Vec3)>)> = [huge, tiny]
        .into_iter()
        .map(|(lo, hi)| {
            let sm = grid_box(lo, hi, 3);
            let sc: Vec<_> = (0..1000usize)
                .map(|k| {
                    let p = if k.is_multiple_of(2) { rng.within(lo, hi) } else { rng.within(lo * 0.5, hi * 2.0) };
                    (k, p, direction(k, &mut rng))
                })
                .collect();
            (sm, sc)
        })
        .collect();
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    let chunk = cases.len().div_ceil(workers);
    let (m_ref, tree_ref) = (&m, &tree);
    std::thread::scope(|s| {
        let handles: Vec<_> = cases
            .chunks(chunk)
            .map(|slice| {
                s.spawn(move || {
                    for &(k, p, d) in slice {
                        assert_same(m_ref, tree_ref, p, d, &format!("point {k}"));
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    for (sm, sc) in &scaled {
        let stree = sm.inside_index();
        let stree_ref = &stree;
        let schunk = sc.len().div_ceil(workers);
        std::thread::scope(|s| {
            let handles: Vec<_> = sc
                .chunks(schunk)
                .map(|slice| {
                    s.spawn(move || {
                        for &(k, p, d) in slice {
                            assert_same(sm, stree_ref, p, d, &format!("scaled box, point {k}"));
                        }
                    })
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        });
    }
    // No triangles at all.
    let empty = Mesh::default();
    let tree = empty.inside_index();
    assert_same(&empty, &tree, Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), "an empty mesh");
}

#[test]
fn a_tree_that_could_not_be_built_answers_by_the_scan() {
    let m = grid_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 1.0), 5);
    let fallback = InsideIndex { mesh: &m, tree: None, loose: Vec::new() };
    let mut rng = Lcg(3);
    for k in 0..500 {
        let p = rng.within(Vec3::new(-1.0, -1.0, -1.0), Vec3::new(3.0, 4.0, 2.0));
        let (answer, triangles, boxes) = counted(|| fallback.contains(p));
        assert_eq!(answer, m.contains(p), "point {k}: {p:?}");
        assert_eq!((triangles, boxes), (0, 0), "point {k}: the plain scan answered");
    }
}

/// Points about a box as a rib's samples are: in it, and in the air around it.
fn rib_points(lo: Vec3, hi: Vec3, n: usize, rng: &mut Lcg) -> Vec<Vec3> {
    let pad = (hi - lo) * 0.1;
    (0..n).map(|k| if k.is_multiple_of(3) { rng.within(lo - pad, hi + pad) } else { rng.within(lo, hi) }).collect()
}

/// For `points` against `mesh`: the triangles the scan tests, and the triangles and boxes the tree
/// tests, after checking they answer alike.
fn work(mesh: &Mesh, points: &[Vec3]) -> (usize, usize, usize) {
    let tree = mesh.inside_index();
    let mut scanned = 0;
    let mut want = Vec::new();
    for p in points {
        want.push(scan_contains(mesh, *p, &mut scanned));
    }
    let (got, triangles, boxes) = counted(|| points.iter().map(|p| tree.contains(*p)).collect::<Vec<_>>());
    assert_eq!(got, want, "the tree answers as the scan");
    (scanned, triangles, boxes)
}

#[test]
fn the_tree_tests_far_fewer_triangles_than_the_scan() {
    let (lo, hi) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 60.0, 20.0));
    let m = grid_box(lo, hi, 12);
    let points = rib_points(lo, hi, 400, &mut Lcg(28136));
    let (scanned, triangles, boxes) = work(&m, &points);
    assert_eq!(scanned, 400 * 3 * m.triangles.len(), "the scan tests every triangle on each of three rays");
    assert!(scanned >= 20 * triangles, "triangles tested: scan {scanned}, tree {triangles}");
    assert!(scanned >= 4 * (triangles + boxes), "triangles and boxes tested: scan {scanned}, tree {triangles} + {boxes}");
}

#[test]
#[ignore = "bench: cargo test -p solidcraft-geom --lib mesh::tests::bench -- --ignored --nocapture"]
fn bench() {
    let (lo, hi) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 60.0, 20.0));
    let mut rng = Lcg(28136);
    let boxed = grid_box(lo, hi, 24);
    let soup_mesh = soup(2000, 50.0, &mut rng);
    let scenarios = [
        ("rib samples in and about a box, 6912 triangles, 1000 points", &boxed, rib_points(lo, hi, 1000, &mut rng)),
        ("random points in a soup of 2000 triangles, 1000 points", &soup_mesh, (0..1000).map(|_| rng.vec(50.0)).collect()),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, mesh, points) in &scenarios {
        let start = std::time::Instant::now();
        let (scanned, triangles, boxes) = work(mesh, points);
        let after = triangles + boxes;
        println!(
            "| {name} (triangles tested; after: {triangles} triangles + {boxes} boxes) | {scanned} | {after} | {:.1}x |",
            scanned as f64 / after.max(1) as f64
        );
        println!("(both runs with checks: {:?})", start.elapsed());
    }
}
