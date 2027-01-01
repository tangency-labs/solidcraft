//! The scans of `join_touching` and `validate_profiles` as they were before their pre-filters
//! ([`super::scan`]), kept as the reference: the answers must match them bit for bit (the same
//! order, the same first piece found, the same errors), on random inputs and on the edges of the
//! tolerance, with doublons, degenerate segments and numbers that are not finite or are huge. The
//! counts of the work each does are printed by the ignored bench.

use super::scan::{self, count};
use super::*;
use cad_geom::det::DetMath;
use solidcraft_math::numbered::number_regions;
use solidcraft_math::prelude::*;
use std::fmt::Debug;

// ---------------------------------------------------------------------------------------------
// The scans as they were (their counting aside).
// ---------------------------------------------------------------------------------------------

fn join_touching_old(regions: Vec<NumberedRegion>, tol: f64) -> Result<(Vec<NumberedRegion>, bool)> {
    use solidcraft_math::numbered::NumberedLoop as NL;
    let mut pieces: Vec<(Seg2, Vec<usize>)> = Vec::new();
    for lp in regions.iter().flat_map(NumberedRegion::loops) {
        pieces.extend(lp.lp.segs.iter().copied().zip(lp.from.iter().cloned()));
    }
    if pieces.len() > 8192 {
        return Ok((regions, false));
    }
    let ends: Vec<Vec2> = pieces.iter().filter(|(s, _)| matches!(s, Seg2::Line { .. })).flat_map(|(s, _)| [s.start(), s.end()]).collect();
    let mut cut: Vec<(Seg2, Vec<usize>)> = Vec::new();
    for (seg, from) in &pieces {
        let Seg2::Line { a, b } = *seg else {
            cut.push((*seg, from.clone()));
            continue;
        };
        let d = b - a;
        let ts = scan::along(a, b, &ends, tol);
        let mut last = a;
        for t in ts.into_iter().chain(std::iter::once(1.0)) {
            let next = if t >= 1.0 { b } else { a + d * t };
            cut.push((Seg2::Line { a: last, b: next }, from.clone()));
            last = next;
        }
    }
    let same = |s: &Seg2, t: &Seg2| match (s, t) {
        (Seg2::Line { .. }, Seg2::Line { .. }) => s.start().dist(t.end()) <= tol && s.end().dist(t.start()) <= tol,
        (Seg2::Arc { center: c, radius: r, .. }, Seg2::Arc { center: c2, radius: r2, .. }) => {
            c.dist(*c2) <= tol && (r - r2).abs() <= tol && s.start().dist(t.end()) <= tol && s.end().dist(t.start()) <= tol
        }
        _ => match (curve_controls(s), curve_controls(t)) {
            (Some((p, w)), Some((q, w2))) => {
                p.len() == q.len() && (w - w2).abs() <= 1e-9 && p.iter().zip(q.iter().rev()).all(|(a, b)| a.dist(*b) <= tol)
            }
            _ => false,
        },
    };
    let counted = |s: &Seg2, t: &Seg2| {
        count::bump(|c| c.same_pairs += 1);
        same(s, t)
    };
    let mut gone = vec![false; cut.len()];
    for i in 0..cut.len() {
        for j in i + 1..cut.len() {
            if gone[i] || gone[j] {
                continue;
            }
            if let (Some((s, _)), Some((t, _))) = (cut.get(i), cut.get(j))
                && counted(s, t)
                && let (Some(gi), Some(gj)) = (gone.get(i).copied(), gone.get(j).copied())
                && !gi
                && !gj
            {
                gone[i] = true;
                gone[j] = true;
            }
        }
    }
    if !gone.iter().any(|g| *g) {
        return Ok((regions, false));
    }
    let rest: Vec<(Seg2, Vec<usize>)> = cut.into_iter().zip(gone).filter_map(|(p, g)| (!g).then_some(p)).collect();
    let mut used = vec![false; rest.len()];
    let mut loops: Vec<NL> = Vec::new();
    for k in 0..rest.len() {
        if used[k] {
            continue;
        }
        used[k] = true;
        let Some((seg, from)) = rest.get(k) else { continue };
        let (start, mut end) = (seg.start(), seg.end());
        let mut lp = NL { lp: Loop2 { segs: vec![*seg] }, from: vec![from.clone()] };
        while end.dist(start) > tol {
            let next = (0..rest.len()).find(|j| {
                if used[*j] {
                    return false;
                }
                count::bump(|c| c.close_probes += 1);
                rest.get(*j).is_some_and(|(s, _)| s.start().dist(end) <= tol)
            });
            let Some(j) = next else { return Err(fail("touching profiles do not close into outlines")) };
            used[j] = true;
            let Some((s, f)) = rest.get(j) else { continue };
            end = s.end();
            lp.lp.segs.push(*s);
            lp.from.push(f.clone());
            if lp.lp.segs.len() > 8192 {
                return Err(fail("touching profiles are too detailed"));
            }
        }
        loops.push(lp.merged_lines(solidcraft_math::numbered::continues_straight));
    }
    let (outers, holes): (Vec<NL>, Vec<NL>) = loops.into_iter().partition(|l| l.lp.signed_area() > 0.0);
    let mut joined: Vec<NumberedRegion> = outers.into_iter().map(|outer| NumberedRegion { outer, holes: Vec::new() }).collect();
    for hole in holes {
        let probe = hole.lp.segs.first().map(|s| s.start()).ok_or_else(|| fail("empty hole"))?;
        let owner = joined
            .iter_mut()
            .filter(|r| scan::loop_contains(&r.outer.lp, probe))
            .min_by(|a, b| a.outer.lp.signed_area().total_cmp(&b.outer.lp.signed_area()))
            .ok_or_else(|| fail("a hole of touching profiles lies outside them"))?;
        owner.holes.push(hole);
    }
    Ok((joined, true))
}

fn validate_profiles_old(regions: &[Region2], tol: f64) -> Result<()> {
    let loops: Vec<_> = regions.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).collect();
    let edges: Vec<_> = loops.iter().enumerate().flat_map(|(l, lp)| lp.segs.iter().enumerate().map(move |(i, s)| (l, i, *s))).collect();
    for (k, (l, i, s)) in edges.iter().enumerate() {
        for (ll, j, t) in edges.iter().skip(k + 1) {
            let len = loops.get(*l).map(|lp| lp.segs.len()).unwrap_or(0);
            if l == ll && ((*i + 1) % len == *j || (*j + 1) % len == *i) {
                continue;
            }
            count::bump(|c| c.edge_pairs += 1);
            let (a, b, c, d) = (s.start(), s.end(), t.start(), t.end());
            let ab = b - a;
            let cd = d - c;
            let cross = ab.cross(cd);
            let intersects = match (s, t) {
                (Seg2::Line { .. }, Seg2::Line { .. }) if cross.abs() > tol * tol => {
                    let u = (c - a).cross(cd) / cross;
                    let v = (c - a).cross(ab) / cross;
                    (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)
                }
                (Seg2::Line { .. }, Seg2::Line { .. }) => false,
                _ => {
                    count::bump(|c| c.meet_entries += 1);
                    let mut budget = 20_000usize;
                    segs_meet(*s, *t, tol, &mut budget)
                }
            };
            if intersects
                || [a, b].iter().any(|p| t.point_at(t.closest_param(*p)).dist(*p) < tol)
                || [c, d].iter().any(|p| s.point_at(s.closest_param(*p)).dist(*p) < tol)
            {
                return Err(fail("profile boundaries intersect or touch"));
            }
        }
    }
    for (i, r) in regions.iter().enumerate() {
        if r.area() <= tol * tol {
            return Err(fail("profile has no area"));
        }
        for (h, lp) in r.holes.iter().enumerate() {
            if !scan::loop_contains(&r.outer, lp.segs.first().ok_or_else(|| fail("empty hole"))?.start()) {
                return Err(fail("hole outside profile"));
            }
            for other in r.holes.iter().skip(h + 1) {
                if scan::loop_contains(lp, other.segs.first().ok_or_else(|| fail("empty hole"))?.start())
                    || scan::loop_contains(other, lp.segs.first().ok_or_else(|| fail("empty hole"))?.start())
                {
                    return Err(fail("nested profile holes"));
                }
            }
        }
        for other in regions.iter().skip(i + 1) {
            if scan::region_contains(r, other.outer.segs.first().ok_or_else(|| fail("empty profile"))?.start())
                || scan::region_contains(other, r.outer.segs.first().ok_or_else(|| fail("empty profile"))?.start())
            {
                return Err(fail("overlapping profiles"));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Inputs.
// ---------------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(0x1234_5678_9ABC_DEF1) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len())]
    }
}

fn up(x: f64) -> f64 {
    f64::from_bits(x.to_bits() + 1)
}
fn down(x: f64) -> f64 {
    f64::from_bits(x.to_bits() - 1)
}

/// A shift of a coordinate that lands on, just either side of, or well off the tolerance.
fn jitter(rng: &mut Rng, tol: f64) -> f64 {
    match rng.below(10) {
        0..=2 => 0.0,
        3 => tol,
        4 => -tol,
        5 => up(tol),
        6 => -down(tol),
        7 => 0.5 * tol,
        8 => 3.0 * tol,
        _ => (rng.unit() * 2.0 - 1.0) * 2.0 * tol,
    }
}

fn square(cx: f64, cy: f64, r: f64) -> Loop2 {
    Loop2::polygon(&[Vec2::new(cx - r, cy - r), Vec2::new(cx + r, cy - r), Vec2::new(cx + r, cy + r), Vec2::new(cx - r, cy + r)])
}

fn square_cw(cx: f64, cy: f64, r: f64) -> Loop2 {
    Loop2::polygon(&[Vec2::new(cx - r, cy - r), Vec2::new(cx - r, cy + r), Vec2::new(cx + r, cy + r), Vec2::new(cx + r, cy - r)])
}

fn blob(cx: f64, cy: f64, r: f64) -> Loop2 {
    let k = 0.5523 * r;
    let c = |x0: f64, y0: f64, x1: f64, y1: f64, x2: f64, y2: f64, x3: f64, y3: f64| Seg2::Cubic {
        p0: Vec2::new(cx + x0, cy + y0),
        p1: Vec2::new(cx + x1, cy + y1),
        p2: Vec2::new(cx + x2, cy + y2),
        p3: Vec2::new(cx + x3, cy + y3),
    };
    Loop2 {
        segs: vec![c(r, 0., r, k, k, r, 0., r), c(0., r, -k, r, -r, k, -r, 0.), c(-r, 0., -r, -k, -k, -r, 0., -r), c(0., -r, k, -r, r, -k, r, 0.)],
    }
}

/// A half disc with its other side a conic and a degree 5 piece, so every kind is there.
fn mixed(cx: f64, cy: f64, r: f64) -> Loop2 {
    let q = std::f64::consts::FRAC_PI_2;
    let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_DEGREE + 1];
    let rel = [(-1.0, 0.0), (-1.0, -0.3), (-0.9, -0.7), (-0.6, -1.0), (-0.3, -1.05), (0.0, -1.0)];
    for (slot, (x, y)) in p.iter_mut().zip(rel) {
        *slot = Vec2::new(cx + x * r, cy + y * r);
    }
    Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::new(cx, cy), radius: r, start: -q, sweep: std::f64::consts::PI },
            Seg2::Conic { a: Vec2::new(cx, cy + r), apex: Vec2::new(cx - r, cy + r), b: Vec2::new(cx - r, cy), w: 0.7 },
            Seg2::Bezier { n: 5, p },
        ],
    }
}

fn numbered(regions: &[Region2]) -> Vec<NumberedRegion> {
    number_regions(regions).iter().map(NumberedRegion::oriented).collect()
}

/// Tiles on a lattice, some twice as wide, some a triangle, some bulging into the tile above that
/// then runs back over the bulge; their corners shifted by `jit`. Neighbours share edges, which
/// join them; with the shifts, the joins land on the edge of the tolerance.
fn mosaic(rng: &mut Rng, w: usize, h: usize, cell: f64, tol: f64, jit: bool) -> Vec<Region2> {
    let mut out = Vec::new();
    let mut taken = vec![false; w * h];
    let shift = |rng: &mut Rng| if jit { jitter(rng, tol) } else { 0.0 };
    let corner = |rng: &mut Rng, px: f64, py: f64| Vec2::new(px + shift(rng), py + shift(rng));
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    for y in 0..h {
        for x in 0..w {
            if taken[y * w + x] || !rng.chance(0.7) {
                continue;
            }
            let wide = x + 1 < w && !taken[y * w + x + 1] && rng.chance(0.2);
            taken[y * w + x] = true;
            if wide {
                taken[y * w + x + 1] = true;
            }
            let (x0, y0) = (x as f64 * cell, y as f64 * cell);
            let (x1, y1) = (x0 + cell * if wide { 2.0 } else { 1.0 }, y0 + cell);
            let (c00, c10, c11, c01) = (corner(rng, x0, y0), corner(rng, x1, y0), corner(rng, x1, y1), corner(rng, x0, y1));
            let above_free = y + 1 < h && !taken[(y + 1) * w + x] && (!wide || !taken[(y + 1) * w + x + 1]);
            match rng.below(7) {
                4 => out.push(Region2 { outer: Loop2 { segs: vec![line(c00, c10), line(c10, c01), line(c01, c00)] }, holes: vec![] }),
                5 | 6 if above_free => {
                    // A bulge on the top edge, and the tile above with the same bulge run back.
                    let bulge = rng.unit() * cell * 0.5;
                    let (a, b) = (corner(rng, x1 - cell / 3., y1 + bulge), corner(rng, x0 + cell / 3., y1 + bulge));
                    let cubic = Seg2::Cubic { p0: c11, p1: a, p2: b, p3: c01 };
                    out.push(Region2 { outer: Loop2 { segs: vec![line(c00, c10), line(c10, c11), cubic, line(c01, c00)] }, holes: vec![] });
                    taken[(y + 1) * w + x] = true;
                    if wide {
                        taken[(y + 1) * w + x + 1] = true;
                    }
                    let (u00, u10) = (corner(rng, x0, y1), corner(rng, x1, y1));
                    let (u11, u01) = (corner(rng, x1, y1 + cell), corner(rng, x0, y1 + cell));
                    let (a2, b2) = (Vec2::new(a.x + shift(rng), a.y + shift(rng)), Vec2::new(b.x + shift(rng), b.y + shift(rng)));
                    let back = Seg2::Cubic { p0: u00, p1: b2, p2: a2, p3: u10 };
                    out.push(Region2 { outer: Loop2 { segs: vec![back, line(u10, u11), line(u11, u01), line(u01, u00)] }, holes: vec![] });
                }
                _ => out.push(Region2 { outer: Loop2 { segs: vec![line(c00, c10), line(c10, c11), line(c11, c01), line(c01, c00)] }, holes: vec![] }),
            }
        }
    }
    // Now and then a disc and a cap over it that runs back over its arc.
    if rng.chance(0.5) {
        let (cx, cy, r) = (-4.0 * cell, -4.0 * cell, cell);
        let arc = Seg2::Arc { center: Vec2::new(cx, cy), radius: r, start: 0.0, sweep: std::f64::consts::PI };
        let (e0, e1) = (Vec2::new(cx + r, cy), Vec2::new(cx - r, cy));
        out.push(Region2 { outer: Loop2 { segs: vec![arc, Seg2::Line { a: e1, b: e0 }] }, holes: vec![] });
        let back = Seg2::Arc {
            center: Vec2::new(cx + shift(rng), cy + shift(rng)),
            radius: r + shift(rng),
            start: std::f64::consts::PI,
            sweep: -std::f64::consts::PI,
        };
        let top = cy + 1.5 * r;
        out.push(Region2 {
            outer: Loop2 {
                segs: vec![
                    back,
                    Seg2::Line { a: e0, b: Vec2::new(cx + r, top) },
                    Seg2::Line { a: Vec2::new(cx + r, top), b: Vec2::new(cx - r, top) },
                    Seg2::Line { a: Vec2::new(cx - r, top), b: e1 },
                ],
            },
            holes: vec![],
        });
    }
    out
}

/// Profiles like glyphs on a grid with `gap` between neighbours, now and then one that breaks a
/// rule: touching, overlapping, a hole outside, a hole in a hole.
fn glyphs(rng: &mut Rng, n: usize, gaps: &[f64], mischief: f64) -> Vec<Region2> {
    let cols = (n as f64).sqrt().ceil() as usize + 1;
    let (mut out, mut y) = (Vec::new(), 0.0);
    let mut placed = 0;
    while placed < n {
        let mut x = 0.0;
        let mut row = 0.0f64;
        for _ in 0..cols {
            if placed >= n {
                break;
            }
            let r = 2.0 + rng.unit() * 2.0;
            let (cx, cy) = (x + r, y + r);
            let bad = rng.chance(mischief);
            let kind = rng.below(if bad { 12 } else { 6 });
            let region = match kind {
                0 => Region2 { outer: square(cx, cy, r), holes: vec![] },
                1 => Region2 { outer: blob(cx, cy, r), holes: vec![] },
                2 => Region2 { outer: Loop2::circle(Vec2::new(cx, cy), r), holes: vec![] },
                3 => Region2 { outer: square(cx, cy, r), holes: vec![square_cw(cx, cy, r * 0.4)] },
                4 => Region2 { outer: mixed(cx, cy, r), holes: vec![] },
                5 => Region2 {
                    outer: blob(cx, cy, r),
                    holes: vec![Loop2 { segs: blob(cx, cy, r * 0.3).segs.iter().rev().map(Seg2::reversed).collect() }],
                },
                // A plate with a run of holes, which a hole outside or in another spoils.
                6 | 7 => {
                    let k = 3 + rng.below(40);
                    let mut holes = Vec::new();
                    for q in 0..k {
                        let (hx, hy) = (cx - r + 0.4 + (q % 8) as f64 * r * 0.24, cy - r + 0.4 + (q / 8) as f64 * r * 0.24);
                        holes.push(square_cw(hx, hy, r * 0.05));
                    }
                    if kind == 7 && rng.chance(0.5) {
                        holes.push(square_cw(cx + 3.0 * r, cy, 0.2));
                    }
                    Region2 { outer: square(cx, cy, r), holes }
                }
                8 => Region2 { outer: square(cx, cy, r), holes: vec![square_cw(cx, cy, r * 0.6), square_cw(cx, cy, r * 0.3)] },
                9 => Region2 { outer: square(cx, cy, r), holes: vec![] },
                10 => Region2 { outer: square(cx, cy, r), holes: vec![square_cw(cx + r * 2.0, cy, r * 0.3)] },
                _ => Region2 { outer: square(cx, cy, r), holes: vec![blob(cx, cy, r * 0.3).ccw_reversed()] },
            };
            out.push(region);
            if bad && kind == 9 {
                // Another inside it.
                out.push(Region2 { outer: square(cx, cy, r * 0.3), holes: vec![] });
                placed += 1;
            }
            placed += 1;
            row = row.max(2.0 * r);
            x += 2.0 * r + rng.pick(gaps);
        }
        y += row + rng.pick(gaps);
    }
    out
}

trait Reversed {
    fn ccw_reversed(&self) -> Loop2;
}
impl Reversed for Loop2 {
    fn ccw_reversed(&self) -> Loop2 {
        Loop2 { segs: self.segs.iter().rev().map(Seg2::reversed).collect() }
    }
}

fn outcome<T: Debug>(r: Result<T>) -> String {
    match r {
        Ok(v) => format!("ok {v:?}"),
        Err(e) => format!("err {e}"),
    }
}

/// What `f` answers, or that it panicked (an input that is not a number can panic a scan, and
/// the filtered scan must then too).
fn guarded(f: impl FnOnce() -> String) -> String {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| "panic".to_string())
}

fn join_pair(regions: &[Region2], tol: f64) -> (String, String) {
    let old = guarded(|| outcome(join_touching_old(numbered(regions), tol)));
    let new = guarded(|| outcome(join_touching(numbered(regions), tol)));
    (old, new)
}

fn validate_pair(regions: &[Region2], tol: f64) -> (String, String) {
    let old = guarded(|| outcome(validate_profiles_old(regions, tol)));
    let new = guarded(|| outcome(validate_profiles(regions, tol)));
    (old, new)
}

/// The counts of the work `f` does.
fn counted<T>(f: impl FnOnce() -> T) -> (T, count::Counts) {
    count::take();
    let v = f();
    (v, count::take())
}

// ---------------------------------------------------------------------------------------------
// Parity.
// ---------------------------------------------------------------------------------------------

#[test]
fn join_touching_matches_the_old_scan_on_random_mosaics() {
    let (mut joined, mut refused, mut untouched) = (0, 0, 0);
    for seed in 0..160u64 {
        let mut rng = Rng::new(seed);
        let (w, h) = (3 + rng.below(8), 3 + rng.below(8));
        // 0.25 and a unit lattice: shifts of 0.25 land exactly on the tolerance.
        let (tol, cell) = rng.pick(&[(1e-7, 4.0), (0.01, 1.0), (0.25, 1.0), (0.25, 4.0), (1e-3, 0.05)]);
        let regions = mosaic(&mut rng, w, h, cell, tol, seed % 4 != 0);
        let (old, new) = join_pair(&regions, tol);
        assert_eq!(old, new, "seed {seed}, tol {tol}");
        if old.starts_with("err") {
            refused += 1;
        } else if old.ends_with("true)") {
            joined += 1;
        } else {
            untouched += 1;
        }
    }
    assert!(joined > 20 && refused > 0, "joined {joined}, refused {refused}, untouched {untouched}");
}

#[test]
fn join_touching_matches_the_old_scan_on_large_mosaics() {
    for seed in 0..6u64 {
        let mut rng = Rng::new(1000 + seed);
        let tol = rng.pick(&[1e-7, 1e-3]);
        let regions = mosaic(&mut rng, 22, 22, 1.0, tol, seed % 2 == 0);
        let (old, new) = join_pair(&regions, tol);
        assert_eq!(old, new, "seed {seed}");
    }
}

#[test]
fn join_touching_matches_with_doublons_and_degenerate_pieces() {
    for seed in 0..60u64 {
        let mut rng = Rng::new(2000 + seed);
        let tol = rng.pick(&[1e-7, 0.25]);
        let mut regions = mosaic(&mut rng, 6, 6, 1.0, tol, seed % 3 != 0);
        // The same profile twice or three times over.
        let copies = regions.clone();
        for r in copies.iter().take(1 + rng.below(6)) {
            for _ in 0..1 + rng.below(2) {
                regions.push(r.clone());
            }
        }
        // Lines of no length, loops of one piece, an empty loop.
        for _ in 0..rng.below(4) {
            let p = Vec2::new(rng.below(6) as f64, rng.below(6) as f64);
            regions.push(Region2 { outer: Loop2 { segs: vec![Seg2::Line { a: p, b: p }] }, holes: vec![] });
        }
        if rng.chance(0.3) {
            regions.push(Region2 { outer: Loop2 { segs: vec![] }, holes: vec![] });
        }
        let (old, new) = join_pair(&regions, tol);
        assert_eq!(old, new, "seed {seed}");
    }
}

/// Sets one coordinate of one segment to something that is not an ordinary number.
fn poison(rng: &mut Rng, regions: &mut [Region2]) {
    let bad = rng.pick(&[f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, f64::MAX, 1e15]);
    let k = rng.below(regions.len().max(1));
    let Some(region) = regions.get_mut(k) else { return };
    let n = region.outer.segs.len();
    let Some(seg) = region.outer.segs.get_mut(rng.below(n.max(1))) else { return };
    let pick = rng.below(2) == 0;
    *seg = match *seg {
        Seg2::Line { a, b } => {
            if pick {
                Seg2::Line { a: Vec2::new(bad, a.y), b }
            } else {
                Seg2::Line { a, b: Vec2::new(b.x, bad) }
            }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0, p1: Vec2::new(bad, p1.y), p2, p3 },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius: if pick { bad } else { radius }, start, sweep },
        other => other,
    };
}

#[test]
fn join_touching_matches_with_numbers_that_are_not_finite_or_are_huge() {
    for seed in 0..80u64 {
        let mut rng = Rng::new(3000 + seed);
        let tol = rng.pick(&[1e-7, 0.25]);
        let mut regions = mosaic(&mut rng, 6, 6, 1.0, tol, seed % 2 == 0);
        for _ in 0..1 + rng.below(2) {
            poison(&mut rng, &mut regions);
        }
        let (old, new) = join_pair(&regions, tol);
        assert_eq!(old, new, "seed {seed}");
        // And a tolerance that is no number.
        let bad = rng.pick(&[f64::NAN, f64::INFINITY, -1.0, 1e300, 0.0]);
        let regions = mosaic(&mut rng, 5, 5, 1.0, 1e-7, true);
        let (old, new) = join_pair(&regions, bad);
        assert_eq!(old, new, "seed {seed}, tol {bad}");
    }
}

#[test]
fn validate_profiles_matches_the_old_scan_on_random_glyphs() {
    let workers = std::thread::available_parallelism().map_or(2, usize::from).clamp(1, 8);
    let next = std::sync::atomic::AtomicU64::new(0);
    let mut answers = std::collections::BTreeMap::<String, usize>::new();
    let partials: Vec<std::collections::BTreeMap<String, usize>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let mut local = std::collections::BTreeMap::<String, usize>::new();
                        loop {
                            let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if seed >= 220 {
                                break;
                            }
                            let mut rng = Rng::new(4000 + seed);
                            let tol = rng.pick(&[1e-7, 1e-3, 0.25]);
                            // Half the sets keep their neighbours well apart, the others now and then bring one to the tolerance.
                            let gaps: Vec<f64> = if seed.is_multiple_of(2) {
                                vec![5.0, 1.0, 3.0]
                            } else {
                                let mut g = vec![0.0, 0.5 * tol, tol, up(tol), down(tol), 2.0 * tol];
                                g.extend([5.0; 30]);
                                g
                            };
                            let n = [4, 10, 18, 30][rng.below(4)];
                            let mischief = rng.pick(&[0.0, 0.0, 0.05, 0.3]);
                            let regions = glyphs(&mut rng, n, &gaps, mischief);
                            let (old, new) = validate_pair(&regions, tol);
                            assert_eq!(old, new, "seed {seed}, tol {tol}");
                            *local.entry(old.chars().take(40).collect()).or_default() += 1;
                        }
                        local
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for local in partials {
        for (k, v) in local {
            *answers.entry(k).or_default() += v;
        }
    }
    assert!(answers.len() >= 4, "{answers:?}");
    assert!(answers.get("ok ()").copied().unwrap_or(0) > 10, "{answers:?}");
}

#[test]
fn validate_profiles_matches_with_numbers_that_are_not_finite_or_are_huge() {
    let workers = std::thread::available_parallelism().map_or(2, usize::from).clamp(1, 4);
    let next = std::sync::atomic::AtomicU64::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(1 << 29)
                    .spawn_scoped(scope, move || {
                        loop {
                            let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if seed >= 40 {
                                break;
                            }
                            let mut rng = Rng::new(5000 + seed);
                            let tol = rng.pick(&[1e-7, 1e-3]);
                            let mut regions = glyphs(&mut rng, 20, &[5.0], 0.0);
                            for _ in 0..1 + rng.below(2) {
                                poison(&mut rng, &mut regions);
                            }
                            let (old, new) = validate_pair(&regions, tol);
                            assert_eq!(old, new, "seed {seed}");
                            let bad = rng.pick(&[f64::NAN, f64::INFINITY, -1.0, 1e300, 0.0]);
                            let regions = glyphs(&mut rng, 20, &[5.0], 0.0);
                            let (old, new) = validate_pair(&regions, bad);
                            assert_eq!(old, new, "seed {seed}, tol {bad}");
                        }
                    })
                    .expect("thread")
            })
            .collect();
        for h in handles {
            h.join().expect("the test thread panicked");
        }
    });
}

/// The segments that touch, by the test of `validate_profiles`, among `segs`: all pairs.
fn touching_pairs_all(segs: &[Seg2], tol: f64) -> Vec<(usize, usize)> {
    let edges: Vec<(usize, usize, Seg2)> = segs.iter().enumerate().map(|(k, s)| (k, 0, *s)).collect();
    let mut out = Vec::new();
    for k in 0..segs.len() {
        for m in k + 1..segs.len() {
            if edge_pair_hit(&[], &edges[k], &edges[m], tol) {
                out.push((k, m));
            }
        }
    }
    out
}

/// The same from the pairs the filter hands to the test.
fn touching_pairs_filtered(segs: &[Seg2], tol: f64) -> (Vec<(usize, usize)>, usize) {
    let edges: Vec<(usize, usize, Seg2)> = segs.iter().enumerate().map(|(k, s)| (k, 0, *s)).collect();
    let (mut out, mut tried) = (Vec::new(), 0);
    let rest = scan::any_edge_pair(segs, tol, |k, m| {
        tried += 1;
        if edge_pair_hit(&[], &edges[k], &edges[m], tol) {
            out.push((k, m));
        }
        false
    });
    assert!(!rest);
    out.sort_unstable();
    (out, tried)
}

/// Lines nearly along one another, short of the length that keeps the filter on, one after the
/// other, crossing, apart by less than the tolerance, with directions off by a rounding or more.
fn near_parallel(rng: &mut Rng, n: usize, tol: f64, longest: f64, reach: f64) -> Vec<Seg2> {
    let mut segs = Vec::new();
    while segs.len() < n {
        let angle = rng.unit() * std::f64::consts::PI;
        let (dx, dy) = (angle.det_cos(), angle.det_sin());
        let (mut px, mut py) = ((rng.unit() - 0.5) * 2.0 * reach, (rng.unit() - 0.5) * 2.0 * reach);
        let family = 2 + rng.below(8);
        for _ in 0..family {
            let len = longest * (0.1 + 0.9 * rng.unit());
            let turn: f64 = rng.pick(&[0.0, 1e-16, 1e-15, 1e-14, 1e-13, 1e-12, 1e-9, 1e-6, 1e-3]) * if rng.chance(0.5) { 1.0 } else { -1.0 };
            let (c, s) = (turn.det_cos(), turn.det_sin());
            let (ux, uy) = (dx * c - dy * s, dx * s + dy * c);
            let off = rng.pick(&[0.0, 1e-12, 1e-9, 0.5 * tol, tol, 2.0 * tol, 1e-3]);
            let (ax, ay) = (px - uy * off, py + ux * off);
            segs.push(Seg2::Line { a: Vec2::new(ax, ay), b: Vec2::new(ax + ux * len, ay + uy * len) });
            // The next along: touching, a rounding short of it, a tolerance past it, or well apart.
            let gap = rng.pick(&[0.0, -tol, -2.0 * tol, 1e-12, 0.5 * tol, tol, 2.0 * tol, 1e-3, 0.05, 0.4, 2.0]);
            px = ax + ux * (len + gap);
            py = ay + uy * (len + gap);
        }
    }
    segs
}

#[test]
fn the_filtered_edge_pairs_hold_every_pair_the_test_calls_touching() {
    let workers = std::thread::available_parallelism().map_or(2, usize::from).clamp(1, 8);
    let next = std::sync::atomic::AtomicU64::new(0);
    let touching: usize = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let mut local = 0usize;
                        loop {
                            let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if seed >= 60 {
                                break;
                            }
                            let mut rng = Rng::new(6000 + seed);
                            // The tolerance of a body of about 100, lines of up to a few units: the filter is on.
                            let tol = rng.pick(&[1e-5, 1e-4]);
                            let n = 150 + rng.below(150);
                            let mut segs = near_parallel(&mut rng, n, tol, 3.0, 100.0);
                            // Curves among them.
                            for _ in 0..rng.below(30) {
                                let (cx, cy) = ((rng.unit() - 0.5) * 200.0, (rng.unit() - 0.5) * 200.0);
                                segs.extend(blob(cx, cy, 1.0 + rng.unit()).segs);
                            }
                            let all = touching_pairs_all(&segs, tol);
                            let (filtered, tried) = touching_pairs_filtered(&segs, tol);
                            assert_eq!(all, filtered, "seed {seed}");
                            assert!(tried < segs.len() * (segs.len() - 1) / 2, "seed {seed}: nothing filtered");
                            local += all.len();
                        }
                        local
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).sum()
    });
    assert!(touching > 100, "{touching} touching pairs in all");
}

#[test]
fn long_lines_and_oddities_try_every_pair_and_still_agree() {
    for seed in 0..30u64 {
        let mut rng = Rng::new(7000 + seed);
        let tol = rng.pick(&[1e-7, 1e-5]);
        // Lines too long for the margin, then numbers that are no numbers.
        let mut segs = near_parallel(&mut rng, 60, tol, 90.0, 50.0);
        if seed % 2 == 0 {
            let k = rng.below(segs.len());
            segs[k] = Seg2::Line { a: Vec2::new(f64::NAN, 0.0), b: Vec2::new(1.0, 1.0) };
        } else if seed % 3 == 0 {
            segs.push(Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(1e300, 1.0) });
        }
        let all = guarded(|| format!("{:?}", touching_pairs_all(&segs, tol)));
        let filtered = guarded(|| format!("{:?}", touching_pairs_filtered(&segs, tol).0));
        assert_eq!(all, filtered, "seed {seed}");
    }
}

#[test]
fn the_cuts_found_near_a_line_are_those_the_kernel_finds_among_all_the_ends() {
    for seed in 0..80u64 {
        let mut rng = Rng::new(8000 + seed);
        let tol = rng.pick(&[1e-7, 1e-3, 0.25]);
        let step = rng.pick(&[1.0, 0.25, 4.0]);
        let mut ends: Vec<Vec2> = (0..40 + rng.below(200))
            .map(|_| {
                Vec2::new(
                    rng.below(12) as f64 * step + jitter(&mut rng, tol) * rng.below(2) as f64,
                    rng.below(12) as f64 * step + jitter(&mut rng, tol) * rng.below(2) as f64,
                )
            })
            .collect();
        if seed % 5 == 0 {
            let k = rng.below(ends.len());
            ends[k] = Vec2::new(rng.pick(&[f64::NAN, f64::INFINITY, 1e300]), 1.0);
        }
        let finder = scan::Ends::new(&ends, tol);
        let (mut near, mut picked) = (Vec::new(), Vec::new());
        for _ in 0..40 {
            let (a, b) = (ends[rng.below(ends.len())], ends[rng.below(ends.len())]);
            let want = solidcraft_kernel::affine::points_along_segment(a, b, &ends, tol);
            let got = finder.along(a, b, tol, &mut near, &mut picked);
            let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&want), bits(&got), "seed {seed}: {a:?} {b:?}");
        }
    }
}

/// Pieces of every kind laid on a lattice, with the shifts and reversals that make `same` true
/// or false by a hair.
fn pieces(rng: &mut Rng, n: usize, tol: f64) -> Vec<(Seg2, Vec<usize>)> {
    let pt = |rng: &mut Rng| Vec2::new(rng.below(4) as f64, rng.below(4) as f64);
    let near = |rng: &mut Rng, p: Vec2| Vec2::new(p.x + jitter(rng, tol), p.y + jitter(rng, tol));
    let mut out: Vec<(Seg2, Vec<usize>)> = Vec::new();
    while out.len() < n {
        let (a, b) = (pt(rng), pt(rng));
        let seg = match rng.below(6) {
            0 | 1 => Seg2::Line { a, b },
            2 => Seg2::Arc { center: a, radius: 1.0 + rng.below(2) as f64 * tol, start: 0.5 * rng.below(4) as f64, sweep: 1.0 },
            3 => Seg2::Cubic { p0: a, p1: pt(rng), p2: pt(rng), p3: b },
            4 => Seg2::Conic { a, apex: pt(rng), b, w: 0.5 + 0.25 * rng.below(3) as f64 },
            _ => {
                let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_DEGREE + 1];
                for slot in p.iter_mut().take(5) {
                    *slot = pt(rng);
                }
                Seg2::Bezier { n: 4, p }
            }
        };
        let k = out.len();
        out.push((seg, vec![k]));
        // Often the same piece run back, shifted.
        if rng.chance(0.5) && out.len() < n {
            let back = match seg {
                Seg2::Line { a, b } => Seg2::Line { a: near(rng, b), b: near(rng, a) },
                Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: near(rng, center), radius, start: start + sweep, sweep: -sweep },
                Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: near(rng, p3), p1: near(rng, p2), p2: near(rng, p1), p3: near(rng, p0) },
                Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: near(rng, b), apex: near(rng, apex), b: near(rng, a), w },
                Seg2::Bezier { n, p } => {
                    let mut q = p;
                    for k in 0..=usize::from(n) {
                        q[k] = near(rng, p[usize::from(n) - k]);
                    }
                    Seg2::Bezier { n, p: q }
                }
            };
            out.push((back, vec![k + 1]));
        }
    }
    out
}

#[test]
fn the_pieces_cancelled_are_those_the_old_double_loop_cancels() {
    for seed in 0..120u64 {
        let mut rng = Rng::new(9000 + seed);
        let tol = rng.pick(&[1e-7, 1e-3, 0.25]);
        let n = [5, 20, 60, 200, 500][rng.below(5)];
        let mut cut = pieces(&mut rng, n, tol);
        if seed % 6 == 0 {
            let k = rng.below(cut.len());
            cut[k].0 = Seg2::Line { a: Vec2::new(f64::NAN, 1.0), b: Vec2::new(2.0, 1e300) };
        }
        let same = |s: &Seg2, t: &Seg2| match (s, t) {
            (Seg2::Line { .. }, Seg2::Line { .. }) => s.start().dist(t.end()) <= tol && s.end().dist(t.start()) <= tol,
            (Seg2::Arc { center: c, radius: r, .. }, Seg2::Arc { center: c2, radius: r2, .. }) => {
                c.dist(*c2) <= tol && (r - r2).abs() <= tol && s.start().dist(t.end()) <= tol && s.end().dist(t.start()) <= tol
            }
            _ => match (curve_controls(s), curve_controls(t)) {
                (Some((p, w)), Some((q, w2))) => {
                    p.len() == q.len() && (w - w2).abs() <= 1e-9 && p.iter().zip(q.iter().rev()).all(|(a, b)| a.dist(*b) <= tol)
                }
                _ => false,
            },
        };
        let mut want = vec![false; cut.len()];
        for i in 0..cut.len() {
            if want[i] {
                continue;
            }
            if let Some(j) = (i + 1..cut.len()).find(|&j| !want[j] && same(&cut[i].0, &cut[j].0)) {
                want[i] = true;
                want[j] = true;
            }
        }
        assert_eq!(want, scan::cancel_pairs(&cut, tol, &same), "seed {seed}");
    }
}

// ---------------------------------------------------------------------------------------------
// Counts.
// ---------------------------------------------------------------------------------------------

fn show(name: &str, old: &count::Counts, new: &count::Counts) {
    let row = |what: &str, a: u64, b: u64| println!("  {name:<22}{what:<16}{a:>14}{b:>14}");
    row("edge pairs", old.edge_pairs, new.edge_pairs);
    row("meet entries", old.meet_entries, new.meet_entries);
    row("segs_meet calls", old.segs_meet, new.segs_meet);
    row("along calls", old.along_calls, new.along_calls);
    row("along points", old.along_points, new.along_points);
    row("same pairs", old.same_pairs, new.same_pairs);
    row("close probes", old.close_probes, new.close_probes);
    row("contains calls", old.contains_calls, new.contains_calls);
}

#[test]
fn the_filters_do_far_less_work_than_the_scans_on_a_modest_input() {
    let mut rng = Rng::new(42);
    let regions = mosaic(&mut rng, 20, 20, 1.0, 1e-7, false);
    let ((old, old_counts), (new, new_counts)) =
        (counted(|| outcome(join_touching_old(numbered(&regions), 1e-7))), counted(|| outcome(join_touching(numbered(&regions), 1e-7))));
    assert_eq!(old, new);
    assert!(new_counts.along_points * 20 < old_counts.along_points, "{new_counts:?} {old_counts:?}");
    assert!(new_counts.same_pairs * 20 < old_counts.same_pairs, "{new_counts:?} {old_counts:?}");
    assert!(new_counts.close_probes <= old_counts.close_probes, "{new_counts:?} {old_counts:?}");
    let profiles = glyphs(&mut Rng::new(43), 60, &[5.0], 0.0);
    let ((old, old_counts), (new, new_counts)) =
        (counted(|| outcome(validate_profiles_old(&profiles, 1e-5))), counted(|| outcome(validate_profiles(&profiles, 1e-5))));
    assert_eq!(old, new);
    assert_eq!(old, "ok ()");
    assert!(new_counts.edge_pairs * 20 < old_counts.edge_pairs, "{new_counts:?} {old_counts:?}");
    assert!(new_counts.contains_calls <= old_counts.contains_calls, "{new_counts:?} {old_counts:?}");
}

/// `cargo test --offline -j 4 -p solidcraft-feature-plastic --profile profiling --lib bench_counts -- --ignored --nocapture`
#[test]
#[ignore = "prints counts; run by hand"]
fn bench_counts() {
    println!("  {:<22}{:<16}{:>14}{:>14}", "input", "count", "before", "after");
    for (w, h) in [(16, 16), (24, 24), (36, 36)] {
        let mut rng = Rng::new(7);
        let regions = mosaic(&mut rng, w, h, 1.0, 1e-7, false);
        let pieces: usize = regions.iter().map(|r| r.outer.segs.len()).sum();
        let ((old, before), (new, after)) =
            (counted(|| outcome(join_touching_old(numbered(&regions), 1e-7))), counted(|| outcome(join_touching(numbered(&regions), 1e-7))));
        assert_eq!(old, new);
        show(&format!("join {w}x{h} ({pieces} pcs)"), &before, &after);
    }
    for n in [50, 100, 200] {
        let regions = glyphs(&mut Rng::new(11), n, &[5.0], 0.0);
        let edges: usize = regions.iter().flat_map(Region2::loops).map(|l| l.segs.len()).sum();
        let ((old, before), (new, after)) =
            (counted(|| outcome(validate_profiles_old(&regions, 1e-5))), counted(|| outcome(validate_profiles(&regions, 1e-5))));
        assert_eq!(old, new);
        assert_eq!(old, "ok ()");
        show(&format!("validate {n} ({edges} edges)"), &before, &after);
    }
    for n in [400, 800] {
        let regions = glyphs(&mut Rng::new(11), n, &[5.0], 0.0);
        let edges: usize = regions.iter().flat_map(Region2::loops).map(|l| l.segs.len()).sum();
        let (new, after) = counted(|| outcome(validate_profiles(&regions, 1e-5)));
        assert_eq!(new, "ok ()");
        show(&format!("validate {n} ({edges} edges)"), &count::Counts::default(), &after);
    }
}
