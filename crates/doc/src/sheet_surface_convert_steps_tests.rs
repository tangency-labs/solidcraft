//! `strip_steps`, which reads an edge's points once and only for a pair its cheap tests keep,
//! against the original pair loop of `read_surfaces` kept below, which read both edges' points
//! for every pair before testing anything.
//!
//! `strip_steps_bench` (ignored; run with `--ignored --nocapture`) prints the edge readings each
//! one makes on a plate face with holes, on a strip step, and on the seeded random cases.
use super::*;
use std::cell::Cell;

type Found = Vec<(usize, usize, usize, usize)>;

/// The original pair loop of `read_surfaces`, its closures passed in as `strip_steps` takes them
/// (`level` with the plane face already given): both edges' points read for every pair, then
/// every test.
fn strip_steps_old<P>(
    meets: &[(usize, usize)],
    level: impl Fn(usize) -> Option<P>,
    joined: impl Fn(usize, usize) -> bool,
    beside: impl Fn(usize, usize) -> bool,
    along: impl Fn(usize) -> Option<Vec<Vec3>>,
    low: impl Fn(&P, &Vec3) -> bool,
    on: impl Fn(usize, &[Vec3]) -> bool,
) -> Found {
    let mut found = Vec::new();
    for (i, &(ex, gx)) in meets.iter().enumerate() {
        for &(ey, gy) in meets.iter().skip(i + 1) {
            let is_joined = joined(gx, gy);
            let (Some(p1), Some(_), Some(px), Some(py)) = (level(gx), level(gy), along(ex), along(ey)) else { continue };
            let is_low = px.iter().chain(&py).all(|p| low(&p1, p));
            if is_joined || !beside(gx, gy) || !is_low {
                continue;
            }
            if on(ex, &py) {
                found.push((ex, gx, ey, gy));
            } else if on(ey, &px) {
                found.push((ey, gy, ex, gx));
            }
        }
    }
    found
}

/// One plane face's edges and what each test answers. A face's `level` is the depth its points
/// must lie within (`low`: `|z| <= level`); an edge lies `on` another when every point's `y` is at
/// most the other's `reach`.
#[derive(Clone, Debug, Default)]
struct Case {
    meets: Vec<(usize, usize)>,
    level: Vec<Option<f64>>,
    joined: Vec<(usize, usize)>,
    beside: Vec<Vec<bool>>,
    points: Vec<Option<Vec<Vec3>>>,
    reach: Vec<f64>,
}

/// How often each test ran.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Counts {
    along: usize,
    beside: usize,
    on: usize,
}

/// `case` through `strip_steps` (or, `old`, the original), with how often each test ran.
fn run(case: &Case, old: bool) -> (Found, Counts) {
    let (along_n, beside_n, on_n) = (Cell::new(0), Cell::new(0), Cell::new(0));
    let level = |g: usize| case.level.get(g).copied().flatten();
    let joined = |gx: usize, gy: usize| case.joined.iter().any(|&(a, b)| (a, b) == (gx, gy) || (a, b) == (gy, gx));
    let beside = |gx: usize, gy: usize| {
        beside_n.set(beside_n.get() + 1);
        case.beside.get(gx).and_then(|row| row.get(gy)).copied().unwrap_or(false)
    };
    let along = |e: usize| {
        along_n.set(along_n.get() + 1);
        case.points.get(e).cloned().flatten()
    };
    let low = |t: &f64, p: &Vec3| p.z.abs() <= *t;
    let on = |e: usize, ps: &[Vec3]| {
        on_n.set(on_n.get() + 1);
        case.reach.get(e).is_some_and(|r| ps.iter().all(|p| p.y <= *r))
    };
    let found = if old {
        strip_steps_old(&case.meets, level, joined, beside, along, low, on)
    } else {
        strip_steps(&case.meets, level, joined, beside, along, low, on)
    };
    (found, Counts { along: along_n.get(), beside: beside_n.get(), on: on_n.get() })
}

/// Both, checked to agree: the same steps in the same order, and `on` asked the same number of
/// times. The new one reads each edge of `meets` at most once.
fn both(case: &Case) -> (Found, Counts, Counts) {
    let (old, before) = run(case, true);
    let (new, after) = run(case, false);
    assert_eq!(new, old, "{case:?}");
    assert_eq!(after.on, before.on, "{case:?}");
    assert!(after.along <= case.meets.len() && after.along <= before.along, "{case:?}: {before:?} → {after:?}");
    (new, before, after)
}

/// A small deterministic generator for seeded test data.
struct Lcg(u64);
impl Lcg {
    fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 11
    }
    fn below(&mut self, n: usize) -> usize {
        (self.bits() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, p: f64) -> bool {
        (self.bits() as f64 / (1u64 << 53) as f64) < p
    }
    /// Mostly within ±2, sometimes exactly at a depth or reach, not a number, infinite or huge.
    fn coord(&mut self) -> f64 {
        match self.below(20) {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => f64::NEG_INFINITY,
            3 => 1e300,
            4 => 1.0,
            5 => -1.0,
            6 => 0.5,
            _ => self.bits() as f64 / (1u64 << 53) as f64 * 4.0 - 2.0,
        }
    }
}

fn random_case(rng: &mut Lcg) -> Case {
    let (faces, edges) = (1 + rng.below(7), 1 + rng.below(12));
    let meets: Vec<(usize, usize)> = (0..rng.below(14)).map(|_| (rng.below(edges), rng.below(faces))).collect();
    let depths = [0.5, 1.0, 2.0, f64::NAN, f64::INFINITY];
    let level: Vec<Option<f64>> = (0..faces).map(|_| if rng.chance(0.75) { depths.get(rng.below(depths.len())).copied() } else { None }).collect();
    let joined: Vec<(usize, usize)> = (0..rng.below(3)).map(|_| (rng.below(faces), rng.below(faces))).collect();
    let beside: Vec<Vec<bool>> = (0..faces).map(|_| (0..faces).map(|_| rng.chance(0.6)).collect::<Vec<bool>>()).collect();
    let points: Vec<Option<Vec<Vec3>>> = (0..edges)
        .map(|_| {
            if rng.chance(0.1) {
                return None;
            }
            Some((0..rng.below(5)).map(|_| Vec3::new(rng.coord(), rng.coord(), rng.coord() * 0.5)).collect())
        })
        .collect();
    let reach: Vec<f64> = (0..edges).map(|_| rng.coord()).collect();
    Case { meets, level, joined, beside, points, reach }
}

/// A plate's top face with `holes` round holes through it: its four sides, planes square to it,
/// and each hole's wall, a cylinder (no level), met along two half circles. No two sides are
/// beside each other (neighbours are square, opposite ones a plate's width apart).
fn plate(holes: usize) -> Case {
    let sides = 4;
    let faces = 1 + sides + holes;
    let mut case = Case { level: vec![None; faces], beside: vec![vec![false; faces]; faces], ..Case::default() };
    for s in 0..sides {
        case.meets.push((s, 1 + s));
        case.level[1 + s] = Some(1.0);
        case.points.push(Some(vec![Vec3::new(s as f64, 0.0, 0.0), Vec3::new(s as f64 + 1.0, 0.0, 0.0)]));
    }
    for h in 0..holes {
        for _ in 0..2 {
            case.meets.push((case.points.len(), 1 + sides + h));
            case.points.push(Some((0..16).map(|k| Vec3::new(h as f64, k as f64, 0.0)).collect()));
        }
    }
    case.reach = vec![0.0; case.points.len()];
    case
}

/// A wall's end (the plane face) with four edges round it: to faces 1 and 3, level with each
/// other and beside each other, along edges 0 and 2, which lie low and one along the other, and
/// to faces 2 and 4 across its ends.
fn strip() -> Case {
    let mut beside = vec![vec![false; 5]; 5];
    beside[1][3] = true;
    beside[3][1] = true;
    let line = |z: f64| Some(vec![Vec3::new(0.0, 0.0, z), Vec3::new(10.0, 0.0, z)]);
    Case {
        meets: vec![(0, 1), (1, 2), (2, 3), (3, 4)],
        level: vec![None, Some(1.0), Some(1.0), Some(1.0), Some(1.0)],
        joined: Vec::new(),
        beside,
        points: vec![line(0.0), line(5.0), line(0.0), line(5.0)],
        reach: vec![0.0; 4],
    }
}

#[test]
fn seeded_random_faces_find_the_same_steps_in_the_same_order() {
    let mut rng = Lcg(0x2813_9000_5EED_0001);
    let (mut kept, mut several) = (0, 0);
    for _ in 0..4000 {
        let case = random_case(&mut rng);
        let (found, _, _) = both(&case);
        kept += usize::from(!found.is_empty());
        several += usize::from(found.len() > 1);
    }
    // Not vacuous: steps are found (1317 faces), and many faces find more than one (951), where
    // their order counts.
    assert!(kept > 1000 && several > 500, "{kept} faces with a step, {several} with more than one");
}

#[test]
fn no_pair_reads_nothing() {
    for meets in [vec![], vec![(0, 1)]] {
        let case = Case { meets, level: vec![None, Some(1.0)], beside: vec![vec![true; 2]; 2], points: vec![line_at(0.0)], ..Case::default() };
        let (found, before, after) = both(&case);
        assert!(found.is_empty());
        assert_eq!((before.along, after.along), (0, 0));
    }
}

fn line_at(z: f64) -> Option<Vec<Vec3>> {
    Some(vec![Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 0.0, z)])
}

/// The edge cases each test decides: points exactly at the depth (kept), just past it, not a
/// number or infinite (dropped); an edge whose points cannot be read (`None`); an edge read as no
/// points (`Some` of an empty list, which every `all` keeps); a joined pair; a level that is not a
/// number; one face met twice, and the same edge twice; faces not beside; an edge and a face that
/// are not there.
#[test]
fn edge_cases_match_the_original() {
    let base = || {
        let mut c = strip();
        c.beside = vec![vec![true; 5]; 5];
        c
    };
    let mut cases = Vec::new();
    for z in [1.0, 1.0 + f64::EPSILON, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300] {
        let mut c = base();
        c.points[2] = line_at(z);
        cases.push(c);
    }
    for reach in [0.0, -f64::MIN_POSITIVE, f64::NAN, f64::INFINITY] {
        let mut c = base();
        c.reach[0] = reach;
        cases.push(c);
    }
    let mut c = base();
    c.points[2] = None;
    cases.push(c);
    let mut c = base();
    c.points[1] = Some(Vec::new());
    cases.push(c);
    let mut c = base();
    c.joined = vec![(3, 1)];
    cases.push(c);
    let mut c = base();
    c.level[3] = Some(f64::NAN);
    cases.push(c);
    let mut c = base();
    c.meets = vec![(0, 1), (2, 1), (0, 1), (2, 3), (2, 3)];
    cases.push(c);
    let mut c = base();
    c.beside[1][3] = false;
    cases.push(c);
    let mut c = base();
    c.meets.push((7, 9));
    cases.push(c);
    let mut found_any = false;
    for c in &cases {
        found_any |= !both(c).0.is_empty();
    }
    assert!(found_any);
}

/// The plate face's pairs are all turned away by the cheap tests, so no edge is read, where the
/// original read both edges of every pair; the strip step reads only its own two edges.
#[test]
fn edges_are_read_only_for_pairs_the_cheap_tests_keep() {
    let (found, before, after) = both(&plate(40));
    assert!(found.is_empty());
    assert_eq!((before.along, after.along), (84 * 83, 0));
    assert_eq!(before.beside, after.beside);
    let (found, before, after) = both(&strip());
    assert_eq!(found, vec![(0, 1, 2, 3)]);
    assert_eq!((before.along, after.along), (12, 2));
    assert!(after.along * 6 <= before.along);
}

#[test]
#[ignore = "bench: prints the edge readings before and after"]
fn strip_steps_bench() {
    let mut rng = Lcg(0x2813_9000_5EED_0001);
    let random: Vec<Case> = (0..4000).map(|_| random_case(&mut rng)).collect();
    let rows = [
        ("plate face, 40 holes (84 edges)", vec![plate(40)]),
        ("wall's end strip step (4 edges)", vec![strip()]),
        ("4000 seeded random faces", random),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, cases) in rows {
        let (mut before, mut after) = (0, 0);
        for c in &cases {
            let (_, b, a) = both(c);
            before += b.along;
            after += a.along;
        }
        let speedup = if after == 0 { "no edge read".to_string() } else { format!("{:.1}x", before as f64 / after as f64) };
        println!("| {name}: edge readings | {before} | {after} | {speedup} |");
    }
}
