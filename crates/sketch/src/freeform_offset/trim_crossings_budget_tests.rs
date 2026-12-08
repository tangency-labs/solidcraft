//! The budgets of `crossings`: which one fails first must not change, and past the pair budget
//! the sweep tests and holds no more box pairs than the full scan it replaced (the reference
//! here is a copy of `crossings_tests`' one).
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

/// The vertices of the star polygon `{n/k}` of radius 100, in drawing order. The closed spline
/// through them stays within a few hundredths of the circle, which it winds round `k` times,
/// each winding's nodes shifted from the others': every two windings cross twice per span,
/// about `n (k - 1)` times in all, all along its length.
fn star(n: usize, k: usize) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            let angle = std::f64::consts::TAU * (i * k % n) as f64 / n as f64;
            (100.0 * angle.cos(), 100.0 * angle.sin())
        })
        .collect()
}

/// The fit points of a closed spline: a periodic fit spline ends on its closing point, a copy
/// of the first, and is refused without it.
fn closed(mut coords: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    if let Some(&first) = coords.first() {
        coords.push(first);
    }
    coords
}

/// Which budget is hit first (the crossings' or the pairs') depends on where the crossing
/// pairs lie in the scan order, and must not change. Dense offsets of wild splines run into
/// the pair budget; offsets of stars, which cross themselves hundreds of times, run into the
/// crossing budget, also past the pair budget, where both would fail.
#[test]
fn the_crossing_and_work_budgets_keep_their_precedence() {
    let mut state = 0x0123_4567_89AB_CDEF_u64;
    // Fit points, closed, distance, and whether the source must make an offset (a star must).
    let mut sources: Vec<(Vec<(f64, f64)>, bool, f64, bool)> = (0..30)
        .map(|case| {
            let coords: Vec<(f64, f64)> = (0..30).map(|_| ((rng(&mut state) % 600) as f64 / 10.0, (rng(&mut state) % 600) as f64 / 10.0)).collect();
            let periodic = case % 2 == 0;
            (if periodic { closed(coords) } else { coords }, periodic, [6.0, -6.0, 15.0, -15.0][case % 4], false)
        })
        .collect();
    sources.extend([(closed(star(149, 9)), true, 1.0, true), (closed(star(211, 15)), true, -1.0, true)]);
    // Ok, crossing budget, pair budget, and crossing budget where the pair budget is exceeded too.
    let mut outcomes = [0usize; 4];
    for (coords, periodic, distance, required) in &sources {
        let raw = match spline_raw(coords, *periodic, *distance) {
            Ok(raw) => raw,
            Err(error) => {
                assert!(!required, "{} fit points: {error:?}", coords.len());
                continue;
            }
        };
        for boxes in [200, 1000, 2000, 2827, 2828, 3000, 4096] {
            let us = linspace(&raw, boxes * 8 + 1);
            let pts = samples_of(&raw, &us);
            let (outcome, ..) = parity(&raw, &us, &pts);
            match outcome {
                Ok(_) => outcomes[0] += 1,
                Err(message) if message.contains("too many times") => {
                    outcomes[1] += 1;
                    if boxes * (boxes + 1) / 2 > MAX_PAIR_WORK {
                        outcomes[3] += 1;
                    }
                }
                Err(_) => outcomes[2] += 1,
            }
        }
    }
    eprintln!("ok / crossings budget / pairs budget / crossings past the pair budget: {outcomes:?}");
    assert!(outcomes.iter().all(|&count| count > 0), "{outcomes:?}");
}

/// Chunk boxes that all overlap (the worst case, a tightly wound offset): within the pair
/// budget the sweep tests every pair, as the full scan did; past it (5120 boxes, about the
/// most `samples` makes) the error is the old one, and no more pairs are tested than the
/// budget allows, as before. The sweep only holds pairs it has tested, so it holds no more
/// either. Before the sweep was bounded, it tested and held all 13 109 760 pairs of 5120 boxes
/// before failing on the budget.
#[test]
fn boxes_that_all_overlap_past_the_budget_fail_as_before() {
    let raw = spline_raw(&[(0.0, 0.0), (10.0, 5.0), (20.0, -5.0), (30.0, 0.0)], false, 1.0).unwrap();
    for (boxes, fails) in [(2827, false), (5120, true)] {
        let n = boxes * 8 + 1;
        let us = linspace(&raw, n);
        // A zigzag along one line: every box is [0, 10] x [0, 0], and collinear segments never cross.
        let pts: Vec<Vec2> = (0..n).map(|i| Vec2::new((i % 2) as f64 * 10.0, 0.0)).collect();
        let (outcome, old, new) = parity(&raw, &us, &pts);
        assert_eq!(outcome.is_err(), fails, "{boxes} boxes");
        if fails {
            assert!(outcome.is_err_and(|message| message.contains("work limit")), "{boxes} boxes");
        }
        assert!(new <= MAX_PAIR_WORK && new <= old, "{boxes} boxes: {old} box pairs tested before, {new} after");
    }
}
