//! Finding a cell edge's twin (#28138): [`Twins::shared`] goes through the lines that start in the
//! nine squares round the edge's end, where `solid_of` went through every edge of every other
//! cell. The old closure is kept here as the reference: both give the same answers, ask `at` for
//! the same points in the same order and fail alike, on random flats, on edges at the tolerance,
//! across the squares' sides, past their reach and not finite, and on a folded bracket.

use super::*;
use solidcraft_feature_sheet_metal::{Anchor, Bend, Datum, Joint, JointKind, Panel, Relief, Sheet, Tail, ZoneEnds, develop, fold};
use std::cell::RefCell;
use std::time::Instant;

thread_local! {
    /// How many pairs of edges [`shared_before`] has tested on this thread.
    static PAIRS_BEFORE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The `shared` closure of `solid_of` before #28138, as it was, with `f.at(piece, p, 0.0)` as
/// `at`, counting the pairs of edges it tests.
fn shared_before(cells: &[Cell], at: impl Fn(Piece, Vec2) -> Result<Vec3>, ci: usize, me: &Cell, e: &Seg2) -> Result<bool> {
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
    let here = at(me.piece, e.point_at(0.5))?;
    for (cj, c) in cells.iter().enumerate() {
        if cj == ci {
            continue;
        }
        for g in c.loops().flatten() {
            PAIRS_BEFORE.set(PAIRS_BEFORE.get() + 1);
            let twin = near(g.start(), e.end()) && near(g.end(), e.start()) && matches!((g, e), (Seg2::Line { .. }, Seg2::Line { .. }));
            if twin && at(c.piece, g.point_at(0.5))?.dist(here) < 1e-6 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// For every edge of every cell, in order: the answer (an error by its message) and the points
/// `at` was asked for, by their bits.
type Answers = Vec<(std::result::Result<bool, String>, Vec<(Piece, [u64; 2])>)>;

/// The answers of the reference (`after` false) or of [`Twins::shared`] (`after` true).
fn answers(cells: &[Cell], at: &dyn Fn(Piece, Vec2) -> Result<Vec3>, after: bool) -> Answers {
    let twins = Twins::new(cells);
    let mut out = Vec::new();
    for (ci, me) in cells.iter().enumerate() {
        for e in me.loops().flatten() {
            let asked = RefCell::new(Vec::new());
            let logged = |piece: Piece, p: Vec2| {
                asked.borrow_mut().push((piece, [p.x.to_bits(), p.y.to_bits()]));
                at(piece, p)
            };
            let got = if after { twins.shared(logged, ci, me, e) } else { shared_before(cells, logged, ci, me, e) };
            out.push((got.map_err(|e| e.to_string()), asked.into_inner()));
        }
    }
    out
}

/// Both ways' answers, checked equal; the first edge's answer.
fn first(cells: &[Cell]) -> std::result::Result<bool, String> {
    let (before, after) = (answers(cells, &place, false), answers(cells, &place, true));
    assert_eq!(before, after);
    after.first().map(|(got, _)| got.clone()).expect("an edge")
}

/// Where the test flats' pieces land: a panel and zone 0 where the flat has them, a tab 1 mm
/// along x per its panel, zone 1 exactly [`TWIN_TOL`] above the flat (its twins with a panel land
/// just too far apart), and the other zones nowhere.
fn place(piece: Piece, p: Vec2) -> Result<Vec3> {
    match piece {
        Piece::Panel(_) | Piece::Zone(0) => Ok(Vec3::new(p.x, p.y, 0.0)),
        Piece::Zone(1) => Ok(Vec3::new(p.x, p.y, 1e-6)),
        Piece::Tab(_, i) => Ok(Vec3::new(p.x + i as f64, p.y, 0.0)),
        Piece::Zone(_) => Err(DocError::Invalid("a piece of the flat pattern has no place on the folded sheet".into())),
    }
}

fn cell(piece: Piece, outer: Vec<Seg2>, holes: Vec<Vec<Seg2>>, open: Vec<Vec<Seg2>>) -> Cell {
    Cell { piece, outer, holes, open, origins: RegionOrigins { outer: Vec::new(), holes: Vec::new() }, perforations: Vec::new() }
}

fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
    Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }
}

/// Cells of one line each: the first `e`, on panel 0, then each of `others` on its piece.
fn flat(e: Seg2, others: &[(Piece, Seg2)]) -> Vec<Cell> {
    std::iter::once(cell(Piece::Panel(0), vec![e], Vec::new(), Vec::new()))
        .chain(others.iter().map(|&(piece, g)| cell(piece, vec![g], Vec::new(), Vec::new())))
        .collect()
}

/// An `n` × `n` grid of 1 mm square panels, each its own cell, its outline counter-clockwise from
/// its lower left corner: each inner side is two twins.
fn squares(n: usize) -> Vec<Cell> {
    (0..n * n)
        .map(|k| {
            let (x, y) = ((k % n) as f64, (k / n) as f64);
            let pts = [[x, y], [x + 1.0, y], [x + 1.0, y + 1.0], [x, y + 1.0]];
            let outer = (0..4).map(|i| line(pts[i], pts[(i + 1) % 4])).collect();
            cell(Piece::Panel(k), outer, Vec::new(), Vec::new())
        })
        .collect()
}

/// SplitMix64: random flats from a fixed seed, with no dependency.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }

    fn pick(&mut self, from: &[f64]) -> f64 {
        from[self.below(from.len())]
    }
}

/// A point of a 4 × 4 lattice 0.5 mm apart (its points on the squares' sides), moved by up to
/// about the tolerance, either way; `wild`, one coordinate in six far off or not finite.
fn point(rng: &mut Rng, wild: bool) -> Vec2 {
    fn coord(rng: &mut Rng, wild: bool) -> f64 {
        const MOVES: [f64; 9] = [0.0, 0.0, 0.0, 1e-6, -1e-6, 9.99e-7, -5e-7, -1e-7, 1.0 / 1024.0];
        const WILD: [f64; 8] = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, 1e12, -1e12, 2e12];
        if wild && rng.below(6) == 0 { rng.pick(&WILD) } else { rng.below(4) as f64 * 0.5 + rng.pick(&MOVES) }
    }
    let x = coord(rng, wild);
    Vec2::new(x, coord(rng, wild))
}

/// A line (mostly), an arc or a cubic, its start or its end `wild` (see [`point`]).
fn seg(rng: &mut Rng, wild_start: bool, wild_end: bool) -> Seg2 {
    match rng.below(10) {
        0 | 1 => Seg2::Arc { center: point(rng, false), radius: 0.5, start: rng.pick(&[0.0, 1.0, 3.0]), sweep: rng.pick(&[1.5, -1.5]) },
        2 => Seg2::Cubic { p0: point(rng, wild_start), p1: point(rng, false), p2: point(rng, false), p3: point(rng, wild_end) },
        _ => Seg2::Line { a: point(rng, wild_start), b: point(rng, wild_end) },
    }
}

/// Up to eight cells of random pieces and loops, some of their lines other cells' lines the other
/// way, their start moved by up to about the tolerance. One flat in four has far or not finite
/// starts (the lines are gone through one by one), one in four far or not finite ends only.
fn random_flat(seed: u64) -> Vec<Cell> {
    const JITTER: [f64; 6] = [0.0, 0.0, 5e-7, 7e-7, -7.1e-7, 1e-6];
    let mut rng = Rng(seed);
    let (wild_start, wild_end) = (seed.is_multiple_of(4), seed % 4 == 1);
    let mut cells: Vec<Cell> = Vec::new();
    for _ in 0..1 + rng.below(8) {
        let piece = match rng.below(4) {
            0 | 1 => Piece::Panel(rng.below(2)),
            2 => Piece::Zone(rng.below(3)),
            _ => Piece::Tab(0, rng.below(2)),
        };
        let mut loops: Vec<Vec<Seg2>> = Vec::new();
        for _ in 0..1 + rng.below(4) {
            let mut l = Vec::new();
            for _ in 0..1 + rng.below(4) {
                l.push(seg(&mut rng, wild_start, wild_end));
            }
            loops.push(l);
        }
        let earlier: Vec<Seg2> = cells.iter().flat_map(|c| c.loops().flatten().copied()).filter(|g| matches!(g, Seg2::Line { .. })).collect();
        for _ in 0..rng.below(4) {
            if let Some(&Seg2::Line { a, b }) = earlier.get(rng.below(earlier.len())) {
                let d = rng.pick(&JITTER);
                let k = rng.below(loops.len());
                loops[k].push(Seg2::Line { a: b + Vec2::new(d, -d), b: a });
            }
        }
        let outer = loops.remove(0);
        let open = if rng.below(2) == 0 { loops.pop().into_iter().collect() } else { Vec::new() };
        cells.push(cell(piece, outer, loops, open));
    }
    cells
}

#[test]
fn random_flats_find_the_same_twins_with_the_same_calls() {
    let (mut twins, mut refused, mut scanned, mut filed) = (0, 0, 0, 0);
    for seed in 0..400u64 {
        let cells = random_flat(seed);
        let (before, after) = (answers(&cells, &place, false), answers(&cells, &place, true));
        assert_eq!(before, after, "seed {seed}");
        twins += after.iter().filter(|(got, _)| *got == Ok(true)).count();
        refused += after.iter().filter(|(got, _)| got.is_err()).count();
        if Twins::new(&cells).starts.is_some() {
            filed += 1;
        } else {
            scanned += 1;
        }
    }
    // The flats reach every way through: twins found and refused, squares and the plain scan.
    assert!(twins > 50 && refused > 50 && scanned > 10 && filed >= 200, "{twins} twins, {refused} refused, {scanned} scanned, {filed} filed");
}

#[test]
fn ends_at_the_tolerance_are_twins_only_under_it() {
    let e = line([0.0, 0.0], [1.0, 0.0]);
    assert_eq!(first(&flat(e, &[(Piece::Panel(1), line([1.0, 1e-6], [0.0, 0.0]))])), Ok(false));
    assert_eq!(first(&flat(e, &[(Piece::Panel(1), line([1.0, 0.0], [0.0, -1e-6]))])), Ok(false));
    assert_eq!(first(&flat(e, &[(Piece::Panel(1), line([1.0, 9.99e-7], [0.0, 0.0]))])), Ok(true));
    assert_eq!(first(&flat(e, &[(Piece::Panel(1), line([1.0, 0.0], [0.0, 0.0]))])), Ok(true));
    // Landing exactly the tolerance apart (zone 1), or 1 mm (a tab), is not landing together.
    assert_eq!(first(&flat(e, &[(Piece::Zone(1), line([1.0, 0.0], [0.0, 0.0]))])), Ok(false));
    assert_eq!(first(&flat(e, &[(Piece::Tab(0, 1), line([1.0, 0.0], [0.0, 0.0]))])), Ok(false));
    // A twin of its own cell does not count, nor a curve with the same ends.
    let own = [cell(Piece::Panel(0), vec![e, line([1.0, 0.0], [0.0, 0.0])], Vec::new(), Vec::new())];
    assert_eq!(first(&own), Ok(false));
    let cubic = Seg2::Cubic { p0: Vec2::new(1.0, 0.0), p1: Vec2::new(0.6, 0.0), p2: Vec2::new(0.3, 0.0), p3: Vec2::ZERO };
    assert_eq!(first(&flat(e, &[(Piece::Panel(1), cubic)])), Ok(false));
    // Lines of no length at one point are twins.
    assert_eq!(first(&flat(line([1.0, 1.0], [1.0, 1.0]), &[(Piece::Panel(1), line([1.0, 1.0], [1.0, 1.0]))])), Ok(true));
}

#[test]
fn twins_across_the_side_or_the_corner_of_a_square_are_found() {
    let side = 3.0 / 1024.0;
    let e = line([0.0, 0.0], [side, 0.0]);
    for start in [[side - 5e-7, 0.0], [side, -5e-7], [side - 5e-7, -5e-7], [side + 7e-7, 7e-7]] {
        assert!(twin_square(Vec2::new(start[0], start[1])).is_some());
        assert_eq!(first(&flat(e, &[(Piece::Panel(1), line(start, [0.0, 0.0]))])), Ok(true), "{start:?}");
    }
    assert_eq!(twin_square(Vec2::new(side - 5e-7, -5e-7)), Some((2, -1)));
    assert_eq!(twin_square(Vec2::new(side, 0.0)), Some((3, 0)));
}

#[test]
fn the_first_twin_in_the_cells_order_answers_even_from_another_square() {
    let side = 3.0 / 1024.0;
    let e = line([0.0, 0.0], [side, 0.0]);
    // The square of the second cell's twin comes first, but its cell does not.
    let (later, sooner) = (line([side + 5e-7, 0.0], [0.0, 0.0]), line([side - 5e-7, 0.0], [0.0, 0.0]));
    let refused = "a piece of the flat pattern has no place on the folded sheet".to_string();
    assert_eq!(first(&flat(e, &[(Piece::Zone(2), later), (Piece::Panel(1), sooner)])), Err(refused.clone()));
    assert_eq!(first(&flat(e, &[(Piece::Panel(1), later), (Piece::Zone(2), sooner)])), Ok(true));
    assert_eq!(first(&flat(e, &[(Piece::Tab(0, 1), later), (Piece::Panel(1), sooner)])), Ok(true));
    // Where the edge itself has no place it is refused first, line or not.
    let nowhere = [cell(Piece::Zone(2), vec![e], Vec::new(), Vec::new()), cell(Piece::Panel(1), vec![later], Vec::new(), Vec::new())];
    assert_eq!(first(&nowhere), Err(refused.clone()));
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: 1.0 };
    let nowhere = [cell(Piece::Zone(2), vec![arc], Vec::new(), Vec::new())];
    assert_eq!(first(&nowhere), Err(refused));
}

#[test]
fn far_and_not_finite_ends_are_gone_through_one_by_one() {
    let e = line([0.0, 0.0], [1.0, 0.0]);
    for wild in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, 2e12] {
        // A start out of reach: no squares at all.
        let cells = flat(e, &[(Piece::Panel(1), line([wild, 0.0], [5.0, 5.0])), (Piece::Panel(2), line([1.0, 0.0], [0.0, 0.0]))]);
        assert!(Twins::new(&cells).starts.is_none(), "{wild}");
        assert_eq!(first(&cells), Ok(true), "{wild}");
        // Only an end out of reach: the squares, and that end's edge gone through one by one.
        let ends_only = flat(line([0.0, 0.0], [wild, 1.0]), &[(Piece::Panel(1), line([3.0, 3.0], [wild, 0.0]))]);
        assert!(Twins::new(&ends_only).starts.is_some(), "{wild}");
        assert_eq!(first(&ends_only), Ok(false), "{wild}");
        // A twin out of reach is found where its ends are equal and finite.
        let cells = flat(line([0.0, 0.0], [wild, 1.0]), &[(Piece::Panel(1), line([wild, 1.0], [0.0, 0.0]))]);
        assert!(Twins::new(&cells).starts.is_none(), "{wild}");
        assert_eq!(first(&cells), Ok(wild.is_finite()), "{wild}");
    }
    // The reach itself is still filed.
    assert_eq!(twin_square(Vec2::new(1e12, -1e12)), Some((1_024_000_000_000_000, -1_024_000_000_000_000)));
    assert_eq!(twin_square(Vec2::new(2e12, 0.0)), None);
    assert!(Twins::new(&[]).lines.is_empty());
}

#[test]
fn a_grid_of_panels_tests_a_few_pairs_per_edge_instead_of_every_edge() {
    let cells = squares(12);
    PAIRS_BEFORE.set(0);
    TWIN_PAIRS.set(0);
    let (before, after) = (answers(&cells, &place, false), answers(&cells, &place, true));
    assert_eq!(before, after);
    // Each of the 2 x 12 x 11 inner sides is two twins.
    assert_eq!(after.iter().filter(|(got, _)| *got == Ok(true)).count(), 528);
    assert_eq!((PAIRS_BEFORE.get(), TWIN_PAIRS.get()), (178_728, 1_056));
}

/// The bracket of `tests` (copied): a 100 × 60 base and a 20 mm flange, joined along x by a 90°
/// bend (2 mm sheet, inside radius 2, K 0.5) toward the material.
fn bracket() -> Sheet {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
        let pts = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
        Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() }
    };
    let bend = Bend {
        angle: std::f64::consts::FRAC_PI_2,
        radius: 2.0,
        toward_material: true,
        datum: Datum::Sharp,
        length: 100.0,
        ends: ZoneEnds { near: (0.0, 100.0), far: (0.0, 100.0) },
        tails: (Tail::Keep, Tail::Trim),
        relief: (Relief::None, Relief::None),
    };
    Sheet {
        thickness: 2.0,
        k_factor: 0.5,
        panels: vec![
            Panel { name: "base".into(), region: rect(0.0, 0.0, 100.0, 60.0), ..Panel::default() },
            Panel { name: "flange".into(), region: rect(0.0, -20.0, 100.0, 0.0), ..Panel::default() },
        ],
        joints: vec![Joint {
            a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
            b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::X },
            kind: JointKind::Bend(bend),
        }],
        corners: Vec::new(),
        cuts: Vec::new(),
    }
}

#[test]
fn the_folded_brackets_cells_share_the_same_edges() {
    let sheet = bracket();
    let dev = develop(&sheet, &[(0, solidcraft_feature_sheet_metal::Rigid2::IDENTITY)]).expect("the bracket develops");
    let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).expect("the bracket folds");
    let pieces = crate::sheet_surface::pieces(&dev, &[], &[], &mut FlatWork::new()).expect("the bracket's flat has pieces");
    for f in [Folded { dev: &dev, fold: Some(&folded), flat: None, t: 2.0 }, Folded { dev: &dev, fold: None, flat: Some(Rigid3::IDENTITY), t: 2.0 }] {
        let cells = cells(&f, pieces.geometry.clone(), &pieces.origins, &mut FlatWork::new()).expect("the bracket's cells");
        let at = |piece: Piece, p: Vec2| f.at(piece, p, 0.0);
        let (before, after) = (answers(&cells, &at, false), answers(&cells, &at, true));
        assert_eq!(before, after);
        // The zone's sides along the base and the flange, each from both sides.
        let shared = after.iter().filter(|(got, _)| *got == Ok(true)).count();
        assert!(shared >= 4, "{shared} shared edges");
    }
}

#[test]
#[ignore = "bench: prints the pairs of edges tested before and after #28138"]
fn bench_twins_pairs_tested() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for n in [10, 20, 40] {
        let cells = squares(n);
        PAIRS_BEFORE.set(0);
        TWIN_PAIRS.set(0);
        let start = Instant::now();
        let before = answers(&cells, &place, false);
        let slow = start.elapsed();
        let start = Instant::now();
        let after = answers(&cells, &place, true);
        let quick = start.elapsed();
        assert_eq!(before, after);
        let (b, a) = (PAIRS_BEFORE.get(), TWIN_PAIRS.get());
        println!("| {n} x {n} panels, pairs of edges tested | {b} | {a} | {:.1}x |", b as f64 / a.max(1) as f64);
        println!("| {n} x {n} panels, time (indicative) | {slow:?} | {quick:?} | {:.1}x |", slow.as_secs_f64() / quick.as_secs_f64().max(1e-9));
    }
}
