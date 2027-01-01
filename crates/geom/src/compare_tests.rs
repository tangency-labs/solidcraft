use super::*;

/// An axis-aligned box as a closed mesh (each side two triangles, counter-clockwise from outside).
fn cuboid(lo: Vec3, hi: Vec3) -> Mesh {
    let v = |x: bool, y: bool, z: bool| Vec3::new(if x { hi.x } else { lo.x }, if y { hi.y } else { lo.y }, if z { hi.z } else { lo.z });
    let quads = [
        [v(false, false, false), v(false, true, false), v(true, true, false), v(true, false, false)],
        [v(false, false, true), v(true, false, true), v(true, true, true), v(false, true, true)],
        [v(false, false, false), v(true, false, false), v(true, false, true), v(false, false, true)],
        [v(false, true, false), v(false, true, true), v(true, true, true), v(true, true, false)],
        [v(false, false, false), v(false, false, true), v(false, true, true), v(false, true, false)],
        [v(true, false, false), v(true, true, false), v(true, true, true), v(true, false, true)],
    ];
    let mut m = Mesh::default();
    for (f, q) in quads.iter().enumerate() {
        let base = m.positions.len() as u32;
        m.positions.extend_from_slice(q);
        m.normals.extend_from_slice(&[Vec3::Z; 4]);
        m.triangles.push([base, base + 1, base + 2]);
        m.triangles.push([base, base + 2, base + 3]);
        m.tri_face.extend([f as u32, f as u32]);
    }
    m
}

#[test]
fn the_tree_finds_the_nearest_point_as_a_search_of_every_triangle_does() {
    // A crumpled sheet of triangles from a fixed pseudo-random sequence.
    let mut seed = 12345u64;
    let mut rnd = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut m = Mesh::default();
    for _ in 0..500 {
        let c = Vec3::new(rnd() * 100.0, rnd() * 50.0, rnd() * 20.0);
        let base = m.positions.len() as u32;
        for _ in 0..3 {
            m.positions.push(c + Vec3::new(rnd() * 6.0 - 3.0, rnd() * 6.0 - 3.0, rnd() * 6.0 - 3.0));
        }
        m.triangles.push([base, base + 1, base + 2]);
    }
    let tree = TriangleTree::new(&m);
    assert_eq!(tree.len(), 500);
    for _ in 0..300 {
        let p = Vec3::new(rnd() * 140.0 - 20.0, rnd() * 90.0 - 20.0, rnd() * 60.0 - 20.0);
        let brute =
            m.triangles.iter().filter_map(|t| m.tri(t)).map(|[a, b, c]| closest_on_triangle(p, a, b, c).dist(p)).fold(f64::INFINITY, f64::min);
        let (d, i) = tree.nearest(p).unwrap();
        assert!((d - brute).abs() < 1e-12, "{d} vs {brute}");
        let [a, b, c] = m.tri(&m.triangles[i as usize]).unwrap();
        assert!((closest_on_triangle(p, a, b, c).dist(p) - d).abs() < 1e-12);
    }
    assert!(TriangleTree::new(&Mesh::default()).nearest(Vec3::ZERO).is_none());
}

fn parallel(n: usize, job: &(dyn Fn(usize) + Sync)) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let workers = std::thread::available_parallelism().map_or(2, |c| c.get()).min(8).min(n).max(1);
    if workers <= 1 {
        for i in 0..n {
            job(i);
        }
        return;
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    job(i);
                }
            });
        }
    });
}

#[test]
fn a_mesh_and_its_copy_are_identical() {
    let a = cuboid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0));
    let c = compare(&a, &a.clone(), &CompareOptions::default(), &serial);
    assert!(c.regions.is_empty(), "{:?}", c.regions);
    // The same triangles: nothing but rounding apart.
    assert!(c.a_to_b.max < 1e-9 && c.b_to_a.max < 1e-9, "{} {}", c.a_to_b.max, c.b_to_a.max);
    // Sampled at the requested spacing: the whole surface, and nothing beyond the tolerance.
    assert!((c.a_to_b.area - 2.0 * (1200.0 + 400.0 + 300.0)).abs() < 1e-6, "{}", c.a_to_b.area);
    assert_eq!(c.a_to_b.beyond_area, 0.0);
    assert_eq!(c.spacing, 0.5);
}

#[test]
fn a_box_moved_up_has_material_only_it_has_on_top_and_none_below() {
    // b is a moved 0.3 up: a slab 40 x 30 x 0.3 of each side.
    let a = cuboid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0));
    let b = cuboid(Vec3::new(0.0, 0.0, 0.3), Vec3::new(40.0, 30.0, 10.3));
    let c = compare(&a, &b, &CompareOptions::default(), &parallel);
    assert_eq!(c.regions.len(), 2, "{:?}", c.regions);
    assert!((c.a_to_b.max - 0.3).abs() < 1e-9 && (c.b_to_a.max - 0.3).abs() < 1e-9);
    for r in &c.regions {
        // Integrated along lines 0.18 mm apart: the slab's rim falls between them.
        assert!((r.volume - 360.0).abs() < 360.0 * 0.01, "{r:?}");
        assert_eq!(r.lines.axis, 2);
        assert_eq!(r.lines.skipped, 0);
        let z = if r.side == Side::OnlyInA { 0.15 } else { 10.15 };
        assert!(r.center.dist(Vec3::new(20.0, 15.0, z)) < 0.1, "{r:?}");
        assert!((r.bbox.min.z - (z - 0.15)).abs() < 1e-9 && (r.bbox.max.z - (z + 0.15)).abs() < 1e-9, "{r:?}");
        // Each slab is bounded by the bottom (top) of both meshes, and by the 0.3 mm of the sides
        // of the one that reaches further, less what lies within the tolerance of the other.
        let (outer, inner) = if r.side == Side::OnlyInA { (r.area_a, r.area_b) } else { (r.area_b, r.area_a) };
        assert!((outer - (1200.0 + 140.0 * 0.29)).abs() < 2.0 && (inner - 39.98 * 29.98).abs() < 2.0, "{r:?}");
    }
    let sides: Vec<Side> = c.regions.iter().map(|r| r.side).collect();
    assert!(sides.contains(&Side::OnlyInA) && sides.contains(&Side::OnlyInB));
}

#[test]
fn a_box_inside_another_is_material_only_the_outer_one_has() {
    // No surface of one is near the other's: one region, the shell between them.
    let a = cuboid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
    let b = cuboid(Vec3::new(5.0, 5.0, 5.0), Vec3::new(15.0, 15.0, 15.0));
    let c = compare(&a, &b, &CompareOptions::default(), &parallel);
    assert_eq!(c.regions.len(), 1, "{:?}", c.regions);
    let r = &c.regions[0];
    assert_eq!(r.side, Side::OnlyInA);
    assert!((r.volume - 7000.0).abs() < 7000.0 * 0.01, "{}", r.volume);
    assert!(r.center.dist(Vec3::new(10.0, 10.0, 10.0)) < 1e-2, "{:?}", r.center);
    assert_eq!(r.faces_a.len(), 6);
    assert_eq!(r.faces_b.len(), 6);
}

#[test]
fn a_tight_budget_coarsens_the_spacing() {
    let a = cuboid(Vec3::ZERO, Vec3::new(400.0, 300.0, 100.0));
    let o = CompareOptions { max_points: 20_000, ..CompareOptions::default() };
    let c = compare(&a, &a, &o, &serial);
    assert!(c.spacing > 0.5, "{}", c.spacing);
    assert!((5_000..=24_000).contains(&c.a_to_b.points), "{}", c.a_to_b.points);
    assert!(c.regions.is_empty());
}

#[test]
fn compare_until_stops_without_running_unstarted_work() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let a = cuboid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0));
    let b = cuboid(Vec3::new(0.0, 0.0, 0.5), Vec3::new(40.0, 30.0, 10.5));
    let checks = AtomicUsize::new(0);
    let ran = AtomicUsize::new(0);
    let each = |n: usize, job: &(dyn Fn(usize) + Sync)| {
        for i in 0..n {
            ran.fetch_add(1, Ordering::Relaxed);
            job(i);
        }
    };
    let res = compare_until(&a, &b, &CompareOptions::default(), &each, &|| checks.fetch_add(1, Ordering::Relaxed) >= 4);
    assert!(res.is_none());
    // Stopped before scheduling later passes (deviate/sided/region_volume): well below full 6+ jobs.
    assert!(ran.load(Ordering::Relaxed) <= 3, "ran {} jobs", ran.load(Ordering::Relaxed));
}

/// Lines through a region measure the material only one body has from where they cross the two:
/// a 10 mm cube `a` and a box `b` on the same footprint 8 high. In the region's box from z 7 to 11
/// (its shortest side, so the lines run along Z), every line is in `a` from 0 to 10 and in `b`
/// from 0 to 8, so it holds `a`'s material from 8 to 10: 10 × 10 × 2 = 200 mm³, and nothing only
/// `b` has. The 400 lines are 0.5 apart, each at its cell's [`LINE_OFFSET`] across (not its
/// middle), so their centre is (5 + 0.5 (0.51372 − 0.5), 5 + 0.5 (0.52718 − 0.5), 9).
#[test]
fn line_volume_measures_what_the_crossings_bound() {
    let region = Aabb3 { min: Vec3::new(0.0, 0.0, 7.0), max: Vec3::new(10.0, 10.0, 11.0) };
    let through = |at: &[Vec3], top: f64| -> Vec<Crossed> {
        let within = |p: &Vec3| (0.0..=10.0).contains(&p.x) && (0.0..=10.0).contains(&p.y);
        at.iter().map(|p| Some(if within(p) { vec![(0.0, 1), (top, -1)] } else { Vec::new() })).collect()
    };
    let crossings = |at: &[Vec3], axis: usize| -> Option<[Vec<Crossed>; 2]> {
        assert_eq!(axis, 2);
        Some([through(at, 10.0), through(at, 8.0)])
    };
    let a = line_volume(&region, Side::OnlyInA, 400, &|| false, &crossings).unwrap();
    assert!((a.volume - 200.0).abs() < 1e-9, "{a:?}");
    let centre = Vec3::new(5.0 + 0.5 * (LINE_OFFSET[0] - 0.5), 5.0 + 0.5 * (LINE_OFFSET[1] - 0.5), 9.0);
    assert!((a.center - centre).len() < 1e-9, "{a:?}");
    assert_eq!((a.lines.axis, a.lines.count, a.lines.skipped), (2, 400, 0), "{a:?}");
    let b = line_volume(&region, Side::OnlyInB, 400, &|| false, &crossings).unwrap();
    assert_eq!(b.volume, 0.0, "{b:?}");
    // A line the crossings cannot follow is left out and counted.
    let half = |at: &[Vec3], axis: usize| {
        let [mut a, b] = crossings(at, axis)?;
        a.iter_mut().zip(at).filter(|(_, p)| p.x < 5.0).for_each(|(line, _)| *line = None);
        Some([a, b])
    };
    let lost = line_volume(&region, Side::OnlyInA, 400, &|| false, &half).unwrap();
    assert!((lost.volume - 100.0).abs() < 1e-9 && lost.lines.skipped == 200, "{lost:?}");
    assert!(line_volume(&region, Side::OnlyInA, 400, &|| true, &crossings).is_none());
    assert!(line_volume(&region, Side::OnlyInA, 400, &|| false, &|_, _| None).is_none());
}

/// A line along each axis enters a box through its low side and leaves through its high side, and
/// a line beside the box does not meet it.
#[test]
fn a_line_enters_a_mesh_on_one_side_and_leaves_on_the_other() {
    let (lo, hi) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(11.0, 22.0, 33.0));
    let tree = TriangleTree::new(&cuboid(lo, hi));
    let at = Vec3::new(4.0, 5.0, 7.0);
    for (axis, ends) in [(0, (1.0, 11.0)), (1, (2.0, 22.0)), (2, (3.0, 33.0))] {
        let mut met = tree.crossings(at, axis);
        met.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(met, [(ends.0, 1), (ends.1, -1)], "axis {axis}");
    }
    assert!(tree.crossings(Vec3::new(0.0, 5.0, 7.0), 2).is_empty());
}

/// Only the deviating samples are kept, and of many of those every second, fourth, ... standing
/// for the ones dropped: 1000 samples of 0.5 mm² each, 900 of them 3 from the other body, taken
/// 77 at a time with room for 100. 900 fit at every 16th (57 of them; every 8th are 113), each
/// standing for 8 mm²; the sums stay those of all the samples.
#[test]
fn deviating_samples_past_the_most_kept_stand_for_those_dropped() {
    let samples: Vec<Sample> = (0..1000)
        .map(|i| {
            let distance = if i % 10 == 0 { 0.0 } else { 3.0 };
            Sample { point: Vec3::new(f64::from(i), 0.0, 0.0), area: 0.5, face: 7, distance, inside: Some(false) }
        })
        .collect();
    let mut some = Taken { most: 100, ..Taken::new(&CompareOptions::default()) };
    samples.chunks(77).for_each(|part| some.add(part));
    assert_eq!((some.points(), some.every, some.part.off.len()), (1000, 16, 57));
    assert!(some.part.off.iter().all(|o| o.w == 8.0 && o.d == 3.0));
    assert_eq!((some.part.beyond, some.part.weight, some.part.sum, some.part.max), (450.0, 500.0, 1350.0, 3.0));
    // With room for all, all are kept.
    let mut all = Taken::new(&CompareOptions::default());
    all.add(&samples);
    assert_eq!((all.every, all.part.off.len()), (1, 900));
}

/// A mesh's samples come in parts of the size asked for, the last one shorter, and are the same
/// in any: a 10 mm cube at 1 mm.
#[test]
fn mesh_samples_in_parts_are_those_given_at_once() {
    let mesh = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
    let taken = |about: usize| {
        let mut parts: Vec<Vec<Sample>> = Vec::new();
        mesh_samples(&mesh, 1.0, about, &|| false, &mut |part| {
            parts.push(part);
            Some(())
        })
        .unwrap();
        parts
    };
    let whole = taken(usize::MAX);
    assert_eq!(whole.len(), 1);
    let area: f64 = whole[0].iter().map(|s| s.area).sum();
    assert!((area - 600.0).abs() < 1e-9, "{area}");
    let parts = taken(100);
    assert!(parts.len() > 2 && parts[..parts.len() - 1].iter().all(|p| p.len() == 100), "{}", parts.len());
    let at = |s: &Sample| (s.point, s.area, s.face);
    assert_eq!(parts.iter().flatten().map(at).collect::<Vec<_>>(), whole[0].iter().map(at).collect::<Vec<_>>());
    // One that takes no more ends it.
    assert!(mesh_samples(&mesh, 1.0, 100, &|| false, &mut |_| None).is_none());
}

/// Samples of two surfaces make the regions as meshes do: a 10 mm cube `a` sampled on its top, and
/// `b`, the cube with a 2 × 2 × 2 pocket at (3..5, 3..5) in its top, sampled on its top, the
/// pocket's floor and its four walls. `a`'s top over the pocket lies 2 from `b` (the floor) and
/// outside it; the floor lies 2 from `a` and a wall's point at height z lies 10 − z from it, both
/// inside `a`: one region of material only `a` has, deviating by 2, on `a`'s top (face 0, 4 mm²)
/// and `b`'s floor and walls (faces 1 and 2, 4 + 4 × 4 = 20 mm²); the rest is within the
/// tolerance.
#[test]
fn compare_samples_find_the_material_only_one_body_has() {
    // Points at the middles of 0.25 mm squares of a rectangle, `across` two axes.
    let patch = |from: Vec3, u: Vec3, v: Vec3, n: [usize; 2], face: u32, distance: &dyn Fn(Vec3) -> f64| -> Vec<Sample> {
        let mut out = Vec::new();
        for i in 0..n[0] {
            for j in 0..n[1] {
                let point = from + u * ((i as f64 + 0.5) * 0.25) + v * ((j as f64 + 0.5) * 0.25);
                out.push(Sample { point, area: 0.0625, face, distance: distance(point), inside: None });
            }
        }
        out
    };
    let top = |face: u32, distance: &dyn Fn(Vec3) -> f64| patch(Vec3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y, [40, 40], face, distance);
    let over_pocket = |p: Vec3| (3.0..=5.0).contains(&p.x) && (3.0..=5.0).contains(&p.y);
    let a = top(0, &|p| if over_pocket(p) { 2.0 } else { 0.0 });
    let mut b: Vec<Sample> = top(0, &|_| 0.0).into_iter().filter(|s| !over_pocket(s.point)).collect();
    b.extend(patch(Vec3::new(3.0, 3.0, 8.0), Vec3::X, Vec3::Y, [8, 8], 1, &|_| 2.0));
    for (from, along) in [
        (Vec3::new(3.0, 3.0, 8.0), Vec3::X),
        (Vec3::new(3.0, 3.0, 8.0), Vec3::Y),
        (Vec3::new(3.0, 5.0, 8.0), Vec3::X),
        (Vec3::new(5.0, 3.0, 8.0), Vec3::Y),
    ] {
        b.extend(patch(from, along, Vec3::Z, [8, 8], 2, &|p| 10.0 - p.z));
    }
    // `a`'s points that deviate lie outside `b`; `b`'s lie inside `a`.
    let inside = |from_a: bool, at: &[Vec3], _: &[f64]| Some(vec![Some(!from_a); at.len()]);
    // Taken in parts that end anywhere, as the caller hands them over.
    let taken = |samples: &[Sample]| {
        let mut out = Taken::new(&CompareOptions::default());
        samples.chunks(77).for_each(|part| out.add(part));
        out
    };
    let c = compare_samples(taken(&a), taken(&b), 0.25, &CompareOptions::default(), &serial, &|| false, &inside).unwrap();
    assert_eq!(c.regions.len(), 1, "{:?}", c.regions);
    let r = &c.regions[0];
    assert_eq!(r.side, Side::OnlyInA);
    assert_eq!(r.max_deviation, 2.0);
    assert!((r.area_a - 4.0).abs() < 1e-9 && (r.area_b - 20.0).abs() < 1e-9, "{r:?}");
    assert_eq!((r.faces_a.iter().map(|f| f.0).collect::<Vec<_>>(), r.faces_b.iter().map(|f| f.0).collect::<Vec<_>>()), (vec![0], vec![1, 2]));
    assert!(r.volume.is_nan(), "not measured here: {r:?}");
    assert_eq!((c.a_to_b.max, c.b_to_a.max, c.a_to_b.points, c.unlisted), (2.0, 2.0, 1600, 0));
    assert!((c.a_to_b.beyond_area - 4.0).abs() < 1e-9 && (c.a_to_b.area - 100.0).abs() < 1e-9, "{:?}", c.a_to_b);
    // The same surfaces, both within the tolerance everywhere: identical.
    let flat = top(0, &|_| 0.0);
    let same = compare_samples(taken(&flat), taken(&flat), 0.25, &CompareOptions::default(), &serial, &|| false, &inside).unwrap();
    assert!(same.regions.is_empty() && same.unlisted == 0);
    // Points whose side cannot be told deviate all the same: in no region, but counted. `a`'s
    // 64 points over the pocket, and `b`'s 64 on its floor and 4 × 64 on its walls.
    let untold = |_: bool, at: &[Vec3], _: &[f64]| Some(vec![None; at.len()]);
    let c = compare_samples(taken(&a), taken(&b), 0.25, &CompareOptions::default(), &serial, &|| false, &untold).unwrap();
    assert_eq!((c.regions.len(), c.unlisted, c.unplaced, c.a_to_b.max), (0, 0, 64 + 64 + 256, 2.0));
    // Points whose measure told their side are not asked about: with `a`'s told, `b`'s 320 are.
    let told: Vec<Sample> = a.iter().map(|s| Sample { inside: Some(false), ..*s }).collect();
    let c = compare_samples(taken(&told), taken(&b), 0.25, &CompareOptions::default(), &serial, &|| false, &untold).unwrap();
    assert_eq!((c.regions.len(), c.regions[0].side, c.unplaced), (1, Side::OnlyInA, 64 + 256));
    // A classification that gives up stops the comparison.
    assert!(compare_samples(taken(&a), taken(&b), 0.25, &CompareOptions::default(), &serial, &|| false, &|_, _, _| None).is_none());
}
