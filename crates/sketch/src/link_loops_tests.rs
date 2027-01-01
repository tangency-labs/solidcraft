//! Parity of `roles` (sorted incoming curves computed once, a `used` table instead of a
//! linear `mapping.contains`) with the code it replaced, kept below as `reference_roles`.
use super::*;
use crate::tests::Lcg;
use std::cell::Cell;

thread_local! {
    static OLD_SORTS: Cell<usize> = const { Cell::new(0) };
    static OLD_PROBES: Cell<usize> = const { Cell::new(0) };
}

struct Scene {
    curves: Vec<LCurve>,
    pts: Vec<Vec2>,
}

/// Loops on a grid: a square (4 lines) or a circle per cell, `nested` wraps them in a big square.
/// `half` scales every loop; `noise` moves the sizes and centres a little.
fn scene(kinds: &[bool], nested: bool, noise: f64, rng: &mut Lcg) -> Scene {
    let g = (kinds.len() as f64).sqrt().ceil() as usize;
    let (mut curves, mut pts) = (Vec::new(), Vec::new());
    let square = |cx: f64, cy: f64, h: f64, curves: &mut Vec<LCurve>, pts: &mut Vec<Vec2>| {
        let base = pts.len();
        pts.extend([Vec2::new(cx - h, cy - h), Vec2::new(cx + h, cy - h), Vec2::new(cx + h, cy + h), Vec2::new(cx - h, cy + h)]);
        curves.extend((0..4).map(|k| LCurve::Line(base + k, base + (k + 1) % 4)));
    };
    if nested {
        square(g as f64 * 5.0, g as f64 * 5.0, g as f64 * 5.0 + 5.0, &mut curves, &mut pts);
    }
    for (k, circle) in kinds.iter().enumerate() {
        let (cx, cy) = ((k % g) as f64 * 10.0 + 5.0 + noise * rng.range(-1.0, 1.0), (k / g) as f64 * 10.0 + 5.0 + noise * rng.range(-1.0, 1.0));
        let h = 3.0 + noise * rng.range(-1.0, 1.0);
        if *circle {
            curves.push(LCurve::Circle(pts.len(), h));
            pts.push(Vec2::new(cx, cy));
        } else {
            square(cx, cy, h, &mut curves, &mut pts);
        }
    }
    Scene { curves, pts }
}

/// The curve slots of the loops, in order: `(start, len)`.
fn blocks(s: &Scene) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < s.curves.len() {
        let len = if matches!(s.curves[at], LCurve::Circle(..)) { 1 } else { 4 };
        out.push((at, len));
        at += len;
    }
    out
}

/// The same loops with whole blocks of equal length moved to other slots (a different pairing).
fn shuffled(s: &Scene, rng: &mut Lcg) -> Scene {
    let b = blocks(s);
    let mut order: Vec<usize> = (0..b.len()).collect();
    for i in (1..order.len()).rev() {
        let j = (rng.next() * (i + 1) as f64) as usize % (i + 1);
        if b[order[i]].1 == b[order[j]].1 {
            order.swap(i, j);
        }
    }
    let mut curves = s.curves.clone();
    for (slot, src) in order.iter().enumerate() {
        for k in 0..b[slot].1 {
            curves[b[slot].0 + k] = s.curves[b[*src].0 + k].clone();
        }
    }
    Scene { curves, pts: s.pts.clone() }
}

/// Reversing the blocks of equal length: every match is found late.
fn reversed(s: &Scene) -> Scene {
    let b = blocks(s);
    let mut curves = s.curves.clone();
    for (slot, (start, len)) in b.iter().enumerate() {
        let (src, _) = b[b.len() - 1 - slot];
        if b[b.len() - 1 - slot].1 == *len {
            curves[*start..start + len].clone_from_slice(&s.curves[src..src + len]);
        }
    }
    Scene { curves, pts: s.pts.clone() }
}

fn show(r: &Option<Roles>) -> String {
    match r {
        None => "none".into(),
        Some(r) => {
            format!("{:?}", (&r.old, &r.fresh, &r.old_normal, &r.fresh_normal, &r.old_lines, &r.fresh_lines, &r.old_leaving, &r.fresh_leaving))
        }
    }
}

/// Runs both implementations and asserts the same answer; returns whether there was one.
fn same(old: &Scene, fresh: &Scene, named: bool) -> bool {
    let want = reference_roles(&old.curves, &old.pts, &fresh.curves, &fresh.pts, named);
    let now: Vec<Option<usize>> = if named { (0..old.curves.len()).map(Some).collect() } else { Vec::new() };
    let got = roles(&old.curves, &old.pts, &fresh.curves, &fresh.pts, &now);
    assert_eq!(show(&want), show(&got), "named_order={named}");
    got.is_some()
}

#[test]
fn random_scenes_give_the_reference_answer() {
    let mut rng = Lcg(20240607);
    let cases: Vec<(Scene, Scene)> = (0..160)
        .map(|case| {
            let n = 1 + (rng.next() * 30.0) as usize;
            let kinds: Vec<bool> = (0..n).map(|_| rng.next() < 0.3).collect();
            let nested = rng.next() < 0.4;
            let old = scene(&kinds, nested, 0.0, &mut rng);
            let noise = [0.0, 0.01, 0.2][case % 3];
            let moved = scene(&kinds, nested, noise, &mut rng);
            let fresh = match case % 4 {
                0 => moved,
                1 => shuffled(&moved, &mut rng),
                2 => reversed(&moved),
                _ => {
                    // One curve slot swapped between two loops: no loop keeps its curves.
                    let mut f = shuffled(&moved, &mut rng);
                    let last = f.curves.len() - 1;
                    f.curves.swap(0, last);
                    f
                }
            };
            (old, fresh)
        })
        .collect();
    let idx = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    let (some, none) = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let (mut local_some, mut local_none) = (0usize, 0usize);
                    while let Some((old, fresh)) = cases.get(idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        for named in [true, false] {
                            if same(old, fresh, named) {
                                local_some += 1;
                            } else {
                                local_none += 1;
                            }
                        }
                    }
                    (local_some, local_none)
                })
            })
            .collect();
        handles.into_iter().fold((0usize, 0usize), |(s0, n0), h| {
            let (s1, n1) = h.join().unwrap();
            (s0 + s1, n0 + n1)
        })
    });
    assert!(some > 10 && none > 10, "{some} answers, {none} refusals");
}

#[test]
fn edge_scenes_give_the_reference_answer() {
    let mut rng = Lcg(7);
    let base = scene(&[false, true, false, false], true, 0.0, &mut rng);
    // Empty and single-loop layouts.
    let empty = Scene { curves: Vec::new(), pts: Vec::new() };
    same(&empty, &empty, true);
    let one = scene(&[false], false, 0.0, &mut rng);
    assert!(same(&one, &one, true));
    // Nesting depth changes, a loop dropped, and a different number of loops.
    let flat = scene(&[false, true, false, false], false, 0.0, &mut rng);
    same(&base, &flat, true);
    same(&base, &flat, false);
    same(&base, &one, true);
    // Duplicated (overlapping) loops, degenerate loops, and non-finite coordinates.
    let twin = Scene { curves: [base.curves.clone(), base.curves.clone()].concat(), pts: base.pts.clone() };
    same(&twin, &twin, true);
    for bad in [f64::NAN, f64::INFINITY, -f64::INFINITY, 1e300, 0.0] {
        let mut moved = scene(&[false, true, false, false], true, 0.0, &mut rng);
        for p in moved.pts.iter_mut().skip(6) {
            *p = Vec2::new(bad, p.y);
        }
        for named in [true, false] {
            same(&base, &moved, named);
            same(&moved, &moved, named);
        }
    }
    // The pair budget of `boundaries` is reached: both refuse.
    let big = scene(&vec![false; 400], false, 0.0, &mut rng);
    assert!(!same(&big, &big, true));
}

/// Same sort count and probe count as before on a layout with many alike loops, matches found late.
fn counts(n: usize) -> ((usize, usize), usize) {
    let mut rng = Lcg(1);
    let old = scene(&vec![false; n], false, 0.0, &mut rng);
    let fresh = reversed(&old);
    OLD_SORTS.with(|c| c.set(0));
    OLD_PROBES.with(|c| c.set(0));
    SORTS.with(|c| c.set(0));
    assert!(same(&old, &fresh, true));
    ((OLD_SORTS.with(Cell::get), OLD_PROBES.with(Cell::get)), SORTS.with(Cell::get))
}

#[test]
fn many_alike_loops_sort_each_curve_list_once() {
    let ((old_sorts, old_probes), new_sorts) = counts(144);
    assert_eq!(new_sorts, 144);
    assert!(old_sorts > 20 * new_sorts, "{old_sorts} before, {new_sorts} after");
    assert!(old_probes > 5000, "{old_probes}");
}

#[test]
#[ignore = "measurement: run with --ignored --nocapture"]
fn bench_counts() {
    for n in [16, 64, 144] {
        let ((old_sorts, old_probes), new_sorts) = counts(n);
        println!("loops={n} incoming-curve sorts: before={old_sorts} after={new_sorts}; mapping probes before={old_probes} after=0");
    }
}

// The code `roles` had before, with counters (named branch: sorts and `mapping.contains` probes).
fn reference_roles(old_curves: &[LCurve], a: &[Vec2], fresh_curves: &[LCurve], b: &[Vec2], named_order: bool) -> Option<Roles> {
    let (previous, incoming) = (boundaries(old_curves, a)?, boundaries(fresh_curves, b)?);
    if previous.len() != incoming.len() {
        return None;
    }
    let bounds = |loops: &[Boundary]| loops.iter().fold(Aabb2::EMPTY, |a, x| a.union(&x.bounds));
    let (outer_a, outer_b) = (bounds(&previous), bounds(&incoming));
    let mut mapping = Vec::new();
    for x in &previous {
        let i = if named_order {
            // Curves are already in 1-to-1 persistent edge-name order (#18711, #25219):
            // each loop keeps its identity across arbitrary parameter resizes or hole moves
            // as long as the same named edges still form a loop at the same nesting depth.
            let mut x_curves = x.curves.clone();
            x_curves.sort_unstable();
            let i = incoming.iter().enumerate().find_map(|(i, y)| {
                if x.depth != y.depth || x.signature != y.signature || x.curves.len() != y.curves.len() {
                    return None;
                }
                OLD_SORTS.with(|n| n.set(n.get() + 1));
                let mut y_curves = y.curves.clone();
                y_curves.sort_unstable();
                (x_curves == y_curves).then_some(i)
            })?;
            OLD_PROBES.with(|n| n.set(n.get() + mapping.len()));
            if mapping.contains(&i) {
                return None;
            }
            i
        } else {
            let mut candidates: Vec<_> = incoming
                .iter()
                .enumerate()
                .filter(|(_, y)| x.depth == y.depth && x.signature == y.signature)
                .map(|(i, y)| (i, outer_a.relative(x.bounds.center()).dist(outer_b.relative(y.bounds.center()))))
                .collect();
            candidates.sort_by(|x, y| x.1.total_cmp(&y.1));
            let (i, d) = *candidates.first()?;
            if mapping.contains(&i) || (candidates.len() > 1 && (d >= 0.1 || candidates.get(1).is_some_and(|(_, second)| d >= second * 0.5))) {
                return None;
            }
            let y = incoming.get(i)?;
            // Preserve the conservative bound on relative boundary changes. This does
            // not mistake a stationary hole's coordinates for the outer loop's scaling.
            let old_size = outer_a.relative(x.bounds.max) - outer_a.relative(x.bounds.min);
            let new_size = outer_b.relative(y.bounds.max) - outer_b.relative(y.bounds.min);
            if old_size.dist(new_size) >= 0.1 {
                return None;
            }
            i
        };
        mapping.push(i);
    }
    let membership = |loops: &[Boundary], curves: &[LCurve], pts: &[Vec2], remap: Option<&[usize]>| -> Option<(Vec<Vec<usize>>, Vec<Vec2>)> {
        let mut roles = vec![Vec::new(); pts.len()];
        let mut coordinates = vec![Vec2::ZERO; pts.len()];
        for (i, loop_) in loops.iter().enumerate() {
            let target = remap.and_then(|m| m.get(i)).copied().unwrap_or(i);
            for curve in &loop_.curves {
                for p in curve_points(curves.get(*curve)?) {
                    if !roles.get(p)?.contains(&target) {
                        roles.get_mut(p)?.push(target);
                        *coordinates.get_mut(p)? += loop_.bounds.relative(*pts.get(p)?);
                    }
                }
            }
        }
        for (role, coordinate) in roles.iter_mut().zip(&mut coordinates) {
            if role.is_empty() {
                return None;
            }
            role.sort_unstable();
            *coordinate = *coordinate / role.len() as f64;
        }
        Some((roles, coordinates))
    };
    let ((old, old_normal), (fresh, fresh_normal)) =
        (membership(&previous, old_curves, a, Some(&mapping))?, membership(&incoming, fresh_curves, b, None)?);
    type Lines = Vec<Vec<Vec2>>;
    let line_roles = |loops: &[Boundary], curves: &[LCurve], pts: &[Vec2]| -> Option<(Lines, Lines)> {
        let mut roles = vec![Vec::new(); pts.len()];
        let mut leaving = vec![Vec::new(); pts.len()];
        for loop_ in loops {
            let size = loop_.bounds.max - loop_.bounds.min;
            for i in &loop_.curves {
                if let LCurve::Line(a, b) = *curves.get(*i)? {
                    let d = *pts.get(b)? - *pts.get(a)?;
                    let direction = Vec2::new(d.x / size.x.max(1e-9), d.y / size.y.max(1e-9)).normalized()?;
                    roles.get_mut(a)?.push(direction);
                    roles.get_mut(b)?.push(direction);
                    leaving.get_mut(a)?.push(direction);
                    leaving.get_mut(b)?.push(direction * -1.0);
                }
            }
        }
        Some((roles, leaving))
    };
    let (old_lines, old_leaving) = line_roles(&previous, old_curves, a)?;
    let (fresh_lines, fresh_leaving) = line_roles(&incoming, fresh_curves, b)?;
    Some(Roles { old, fresh, old_normal, fresh_normal, old_lines, fresh_lines, old_leaving, fresh_leaving })
}

/// Three rims a hair apart, the last within the tolerance of the second only: that one is a copy
/// already, so the last stands for itself, and every curve is on a boundary.
#[test]
fn a_rim_near_a_copy_alone_is_a_rim_of_its_own() {
    let curves: Vec<LCurve> = [4.0, 4.000000075, 4.00000015].into_iter().map(|r| LCurve::Circle(0, r)).collect();
    let round = |r: f64| Shape::Round { c: Vec2::ZERO, r, start: 0.0, sweep: TAU };
    assert_eq!(drawn_before(&[round(4.0), round(4.000000075), round(4.00000015)]), [None, Some(0), None]);
    let loops = boundaries(&curves, &[Vec2::ZERO]).expect("two circles, one inside the other");
    let mut held: Vec<usize> = loops.iter().flat_map(|b| b.curves.iter().copied()).collect();
    held.sort_unstable();
    assert_eq!(held, [0, 1, 2]);
}
