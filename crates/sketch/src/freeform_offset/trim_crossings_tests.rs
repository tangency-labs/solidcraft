//! `crossings` with its sweep over chunk boxes against the full scan it replaced (kept here
//! as the reference), on random and hostile samples and on both budgets.
use super::*;

thread_local! {
    /// Box pairs the reference scan counted and tested.
    static OLD_BOX_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `crossings` as it was: every pair of chunk boxes is looked at.
fn old_crossings(raw: &Raw, us: &[f64], pts: &[Vec2]) -> Result<Vec<Crossing>> {
    let segments = pts.len().saturating_sub(1);
    const CHUNK: usize = 8;
    let boxes: Vec<(Vec2, Vec2)> = (0..segments.div_ceil(CHUNK))
        .map(|c| {
            let slice = pts.get(c * CHUNK..((c + 1) * CHUNK + 1).min(pts.len())).unwrap_or(&[]);
            bounds(slice)
        })
        .collect();
    let mut found: Vec<Crossing> = Vec::new();
    let mut work = 0usize;
    for (ca, a) in boxes.iter().enumerate() {
        for (cb, b) in boxes.iter().enumerate().skip(ca) {
            work += 1;
            OLD_BOX_TESTS.with(|n| n.set(n.get() + 1));
            if work > MAX_PAIR_WORK {
                return Err(bad("offset crossing search work limit exceeded"));
            }
            if a.1.x < b.0.x || b.1.x < a.0.x || a.1.y < b.0.y || b.1.y < a.0.y {
                continue;
            }
            for j in ca * CHUNK..((ca + 1) * CHUNK).min(segments) {
                for k in (cb * CHUNK).max(j + 2)..((cb + 1) * CHUNK).min(segments) {
                    if raw.closed && j == 0 && k + 1 == segments {
                        continue;
                    }
                    let (Some(a0), Some(a1), Some(b0), Some(b1)) = (pts.get(j), pts.get(j + 1), pts.get(k), pts.get(k + 1)) else { continue };
                    let Some((s, t)) = segment_crossing(*a0, *a1, *b0, *b1) else { continue };
                    let (Some(uj), Some(uj1), Some(uk), Some(uk1)) = (us.get(j), us.get(j + 1), us.get(k), us.get(k + 1)) else { continue };
                    let crossing = match refine_crossing(raw, uj + (uj1 - uj) * s, uk + (uk1 - uk) * t) {
                        Ok(crossing) if raw.gap(crossing.u, crossing.w) >= 1e-4 => crossing,
                        _ => continue,
                    };
                    if !found.iter().any(|c| same_crossing(raw, c, &crossing)) {
                        if found.len() >= MAX_CROSSINGS {
                            return Err(bad("the offset crosses itself too many times"));
                        }
                        found.push(crossing);
                    }
                }
            }
        }
    }
    let n = raw.span();
    for (index, piece) in raw.pieces.iter().enumerate() {
        let Src::Corner { sweep, .. } = piece else { continue };
        if !(raw.d * sweep > 0.0) || (!raw.closed && (index == 0 || index + 1 >= raw.pieces.len())) {
            continue;
        }
        let (before, after) = (index as f64, index as f64 + 1.0);
        let near = |u: f64, w: f64| raw.gap(u, before) < 1.0 && raw.gap(w, after) < 1.0;
        if found.iter().any(|c| near(c.u, c.w) || near(c.w, c.u)) {
            continue;
        }
        for eps in [1e-7, 1e-5, 1e-3, 1e-1] {
            let start = if raw.closed { (before - eps).rem_euclid(n) } else { (before - eps).max(0.0) };
            let Ok(crossing) = refine_crossing(raw, start, after + eps) else { continue };
            let (u, w) = (crossing.u.rem_euclid(n), crossing.w.rem_euclid(n));
            if raw.gap(u, before) < 1.0 && raw.gap(w, after) < 1.0 && raw.gap(u, before) > 0.0 && raw.gap(w, after) > 0.0 {
                let (Ok((pu, _)), Ok((pw, _))) = (raw.locate(u), raw.locate(w)) else { continue };
                if found.iter().any(|c| same_crossing(raw, c, &crossing)) {
                    break;
                }
                if pu != index && pw != index {
                    if found.len() >= MAX_CROSSINGS {
                        return Err(bad("the offset crosses itself too many times"));
                    }
                    found.push(crossing);
                    break;
                }
            }
        }
    }
    Ok(found)
}

/// Bit-exact view of an outcome: the crossings in order, or the error.
fn key(result: &Result<Vec<Crossing>>) -> std::result::Result<Vec<[u64; 4]>, String> {
    match result {
        Ok(list) => Ok(list.iter().map(|c| [c.u.to_bits(), c.w.to_bits(), c.at.x.to_bits(), c.at.y.to_bits()]).collect()),
        Err(error) => Err(format!("{error:?}")),
    }
}

/// Both versions on the same input; they must agree to the bit. Returns the outcome with the
/// box tests the old and the new version made.
fn parity(raw: &Raw, us: &[f64], pts: &[Vec2]) -> (std::result::Result<Vec<[u64; 4]>, String>, usize, usize) {
    OLD_BOX_TESTS.with(|n| n.set(0));
    BOX_TESTS.with(|n| n.set(0));
    let old = key(&old_crossings(raw, us, pts));
    let new = key(&crossings(raw, us, pts));
    assert_eq!(old, new, "{} samples", pts.len());
    (old, OLD_BOX_TESTS.with(|n| n.get()), BOX_TESTS.with(|n| n.get()))
}

fn rng(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn spline_raw(coords: &[(f64, f64)], periodic: bool, distance: f64) -> Result<Raw> {
    let mut sk = Sketch::new();
    let pts = coords.iter().map(|(x, y)| sk.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
    let source = sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic, nurbs: None, handles: Vec::new() }, None)?;
    Raw::chain(&sk, &[(source, true)], distance)
}

/// `n` evenly spaced parameters over the whole offset.
fn linspace(raw: &Raw, n: usize) -> Vec<f64> {
    (0..n).map(|i| raw.span() * i as f64 / (n - 1) as f64).collect()
}

fn samples_of(raw: &Raw, us: &[f64]) -> Vec<Vec2> {
    us.iter().map(|u| raw.point(*u).unwrap()).collect()
}

/// A wavy open spline that runs along `x`, like a long outline.
fn long_wave(count: usize, seed: u64) -> Vec<(f64, f64)> {
    let mut state = seed;
    (0..count).map(|i| (i as f64 * 10.0, (rng(&mut state) % 200) as f64 / 100.0)).collect()
}

#[test]
fn sweep_matches_the_full_scan_on_random_offsets() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    for case in 0..40 {
        let count = 4 + (rng(&mut state) % 12) as usize;
        let coords: Vec<(f64, f64)> = (0..count).map(|_| ((rng(&mut state) % 400) as f64 / 10.0, (rng(&mut state) % 400) as f64 / 10.0)).collect();
        let distance = [0.5, 3.0, 9.0, -4.0, -12.0][case % 5];
        let Ok(raw) = spline_raw(&coords, case % 3 == 0, distance) else { continue };
        let us = samples(&raw);
        let pts = samples_of(&raw, &us);
        let _ = parity(&raw, &us, &pts);
        for n in [9, 64, 1000, 3001] {
            let us = linspace(&raw, n);
            let pts = samples_of(&raw, &us);
            let _ = parity(&raw, &us, &pts);
        }
    }
}

/// Integer samples: boxes that touch exactly (the overlap test is strict), repeated points,
/// zero-length segments, collinear runs.
#[test]
fn sweep_matches_the_full_scan_on_touching_and_degenerate_samples() {
    let raw = spline_raw(&[(0.0, 0.0), (10.0, 5.0), (20.0, -5.0), (30.0, 0.0)], false, 1.0).unwrap();
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    for case in 0..300 {
        let n = 2 + (rng(&mut state) % 120) as usize;
        let side = 1 + rng(&mut state) % 8;
        let us = linspace(&raw, n);
        let pts: Vec<Vec2> = (0..n).map(|_| Vec2::new((rng(&mut state) % side) as f64, (rng(&mut state) % side) as f64)).collect();
        let _ = parity(&raw, &us, &pts);
        // Pairs of boxes whose edges meet exactly, on a staircase.
        let stairs: Vec<Vec2> = (0..n).map(|i| Vec2::new((i / 8 * 8 + case % 3) as f64, (i % 8) as f64)).collect();
        let _ = parity(&raw, &us, &stairs);
    }
}

#[test]
fn non_finite_and_huge_samples_fall_back_to_the_full_scan() {
    let raw = spline_raw(&[(0.0, 0.0), (10.0, 5.0), (20.0, -5.0), (30.0, 0.0)], false, 1.0).unwrap();
    let mut state = 0xD1B5_4A32_D192_ED03_u64;
    let specials = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, f64::MAX, f64::MIN_POSITIVE, -0.0];
    for _ in 0..300 {
        let n = 2 + (rng(&mut state) % 90) as usize;
        let us = linspace(&raw, n);
        let mut pts: Vec<Vec2> = (0..n).map(|_| Vec2::new((rng(&mut state) % 6) as f64, (rng(&mut state) % 6) as f64)).collect();
        for _ in 0..1 + rng(&mut state) % 3 {
            let at = (rng(&mut state) % n as u64) as usize;
            let (sx, sy) = (specials[(rng(&mut state) % 8) as usize], specials[(rng(&mut state) % 8) as usize]);
            pts[at] = if rng(&mut state).is_multiple_of(2) { Vec2::new(sx, pts[at].y) } else { Vec2::new(pts[at].x, sy) };
        }
        let _ = parity(&raw, &us, &pts);
    }
}

/// `boxes` disjoint-in-x chunk boxes along a straight line: no pair to look at, so only the
/// work limit can fail, and it must fail at exactly the same box count.
fn line_of(boxes: usize) -> (Raw, Vec<f64>, Vec<Vec2>) {
    let raw = spline_raw(&[(0.0, 0.0), (10.0, 5.0), (20.0, -5.0), (30.0, 0.0)], false, 1.0).unwrap();
    let n = boxes * 8 + 1;
    let us = linspace(&raw, n);
    let pts = (0..n).map(|i| Vec2::new(i as f64 * 10.0, 0.0)).collect();
    (raw, us, pts)
}

#[test]
fn the_work_limit_fails_at_the_same_box_count() {
    // 2827 boxes make 3 997 378 pairs, 2828 make 4 000 206: the limit is 4 000 000.
    for (boxes, fails) in [(2826, false), (2827, false), (2828, true), (2829, true), (4096, true)] {
        let (raw, us, pts) = line_of(boxes);
        let (outcome, ..) = parity(&raw, &us, &pts);
        assert_eq!(outcome.is_err(), fails, "{boxes} boxes");
    }
}

/// Which budget is hit first (the crossings' or the pairs') depends on where the crossing
/// pairs lie in the scan order, and must not change. Dense offsets of wild splines run
/// into both budgets at different sizes.
#[test]
fn the_crossing_and_work_budgets_keep_their_precedence() {
    let mut state = 0x0123_4567_89AB_CDEF_u64;
    let mut outcomes = [0usize; 3];
    for case in 0..30 {
        let coords: Vec<(f64, f64)> = (0..30).map(|_| ((rng(&mut state) % 600) as f64 / 10.0, (rng(&mut state) % 600) as f64 / 10.0)).collect();
        let distance = [6.0, -6.0, 15.0, -15.0][case % 4];
        let Ok(raw) = spline_raw(&coords, case % 2 == 0, distance) else { continue };
        for boxes in [200, 1000, 2000, 2827, 2828, 3000, 4096] {
            let us = linspace(&raw, boxes * 8 + 1);
            let pts = samples_of(&raw, &us);
            let (outcome, ..) = parity(&raw, &us, &pts);
            match outcome {
                Ok(_) => outcomes[0] += 1,
                Err(message) if message.contains("too many times") => outcomes[1] += 1,
                Err(_) => outcomes[2] += 1,
            }
        }
    }
    eprintln!("ok / crossings budget / pairs budget: {outcomes:?}");
}

#[test]
fn the_sweep_tests_far_fewer_box_pairs_on_a_long_outline() {
    let raw = spline_raw(&long_wave(60, 7), false, 2.0).unwrap();
    let us = linspace(&raw, 2000 * 8 + 1);
    let pts = samples_of(&raw, &us);
    let (outcome, old, new) = parity(&raw, &us, &pts);
    assert!(outcome.is_ok());
    assert_eq!(old, 2000 * 2001 / 2);
    assert!(new * 20 < old, "{old} box pairs tested before, {new} after");
}

/// `cargo test -p solidcraft-sketch --lib --profile profiling -- --ignored --nocapture crossings_bench`
#[test]
#[ignore]
fn crossings_bench() {
    for (name, coords, boxes) in [
        ("long outline, 2000 boxes", long_wave(60, 7), 2000),
        ("long outline, 2800 boxes", long_wave(60, 11), 2800),
        ("long outline, 500 boxes", long_wave(30, 3), 500),
    ] {
        let raw = spline_raw(&coords, false, 2.0).unwrap();
        let us = linspace(&raw, boxes * 8 + 1);
        let pts = samples_of(&raw, &us);
        let (outcome, old, new) = parity(&raw, &us, &pts);
        eprintln!(
            "{name}: box pairs tested {old} before, {new} after ({:.0}x), crossings {:?}",
            old as f64 / new.max(1) as f64,
            outcome.map(|c| c.len())
        );
    }
}
