//! Parity of the prefiltered search with the scan it replaced, and its counts.

use std::cell::Cell;

use cad_values::Vec3;
use solidcraft_geom::{Aabb3, UnitVec3};

use super::{Probes, S};
use crate::eval::kernel;

/// The scan `new_surface_faces` ran before: every old surface against the candidate.
fn old_any(olds: &[Option<S>], candidate: &S, same: impl Fn(&S, &S) -> bool) -> bool {
    olds.iter().any(|o| o.as_ref().is_some_and(|o| same(o, candidate)))
}

struct Rng(u64);
impl Rng {
    fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn pick(&mut self, n: usize) -> usize {
        ((self.uniform() * n as f64) as usize).min(n - 1)
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.uniform()
    }
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}
fn unit(x: f64, y: f64, z: f64) -> UnitVec3 {
    UnitVec3::new(v(x, y, z)).unwrap()
}
fn region(half: f64) -> Aabb3 {
    Aabb3 { min: v(-half, -half, -half), max: v(half, half, half) }
}
fn plane(n: [f64; 3], d: f64) -> S {
    let u = unit(n[0], n[1], n[2]);
    S::Plane { normal: u, point: u.vec() * d }
}

fn random_surface(r: &mut Rng, span: f64) -> S {
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0]];
    let a = axes[r.pick(4)];
    let tilt = if r.pick(3) == 0 { r.range(-1e-6, 1e-6) } else { 0.0 };
    let (at, axis, hair) = (v(r.pick(3) as f64, 0.0, 0.0), unit(a[0], a[1], a[2]), r.range(-2e-5, 2e-5));
    match r.pick(6) {
        0 | 1 => plane([a[0] + tilt, a[1], a[2] - tilt], (r.pick(8) as f64 - 4.0) * span / 8.0 + hair),
        2 => S::Cylinder { origin: at, axis, radius: [0.0, 1.0, 2.0][r.pick(3)] + hair },
        3 => S::Cone { apex: at, axis, half_angle: [0.0, 0.3][r.pick(2)] + hair },
        4 => S::Sphere { center: at, radius: 2.0 + hair },
        _ => S::Torus { center: at, axis, major: [0.0, 1e-7, 1e-5, 3.0][r.pick(4)], minor: [1.0, 2.0][r.pick(2)] },
    }
}

/// Moves a surface by `d` along its own offset, as a cut leaves a face a hair off.
fn nudge(s: &S, d: f64) -> S {
    match *s {
        S::Plane { normal, point } => S::Plane { normal, point: point + normal.vec() * d },
        S::Cylinder { origin, axis, radius } => S::Cylinder { origin, axis, radius: radius + d },
        S::Cone { apex, axis, half_angle } => S::Cone { apex, axis, half_angle: half_angle + d },
        S::Sphere { center, radius } => S::Sphere { center, radius: radius + d },
        S::Torus { center, axis, major, minor } => S::Torus { center, axis, major, minor: minor + d },
    }
}

fn check(olds: &[Option<S>], candidates: &[S], tol: f64, region: &Aabb3) {
    let probes = Probes::new(olds, tol, region);
    let same = |a: &S, b: &S| kernel::same_surface(a, b, tol, region);
    for c in candidates {
        assert_eq!(probes.any_same(c, same), old_any(olds, c, same), "{c:?}");
    }
}

#[test]
fn random_scenes_match_the_old_scan() {
    let mut r = Rng(0x5eed);
    let (tol, reg) = (1e-5, region(50.0));
    for _ in 0..40 {
        let olds: Vec<Option<S>> = (0..60).map(|_| if r.pick(10) == 0 { None } else { Some(random_surface(&mut r, 100.0)) }).collect();
        let mut candidates: Vec<S> = (0..60).map(|_| random_surface(&mut r, 100.0)).collect();
        for o in olds.iter().flatten().take(30) {
            for d in [0.0, 0.5e-5, 1e-5, 2e-5, 1e-3] {
                candidates.push(nudge(o, d));
                candidates.push(nudge(o, -d));
            }
        }
        check(&olds, &candidates, tol, &reg);
    }
}

#[test]
fn values_at_the_tolerance_and_duplicates() {
    let (tol, reg) = (1e-5, region(10.0));
    let base = plane([0.0, 0.0, 1.0], 3.0);
    let olds = [Some(base), Some(base), Some(plane([1.0, 0.0, 0.0], 0.0))];
    let mut candidates = Vec::new();
    for f in [0.0, 0.5, 0.999999, 1.0, 1.000001, 1.5, 2.0, 1e3] {
        candidates.push(nudge(&base, tol * f));
        candidates.push(nudge(&base, -tol * f));
        // a tilt whose far corner moves by `f * tol`
        let t = tol * f / 10.0;
        candidates.push(plane([t, 0.0, 1.0], 3.0));
    }
    check(&olds, &candidates, tol, &reg);
    // a plane given by the opposite normal is the same plane
    check(&olds, &[plane([0.0, 0.0, -1.0], -3.0)], tol, &reg);
}

/// The kinds the predicate compares as one: a sphere and a torus with no hole, a cylinder and a
/// cone of slope 0, a torus whose major radius is at the tolerance.
#[test]
fn kinds_the_predicate_takes_as_one() {
    let (tol, reg) = (1e-5, region(10.0));
    let z = unit(0.0, 0.0, 1.0);
    let ball = S::Sphere { center: v(1.0, 0.0, 0.0), radius: 2.0 };
    let tori = [0.0, 0.5 * tol, tol, 2.0 * tol, 3.0].map(|major| S::Torus { center: v(1.0, 0.0, 0.0), axis: z, major, minor: 2.0 });
    let line = S::Cylinder { origin: v(0.0, 0.0, 0.0), axis: z, radius: 0.0 };
    let flat = S::Cone { apex: v(0.0, 0.0, 0.0), axis: z, half_angle: 0.0 };
    let all: Vec<S> = [ball, line, flat].into_iter().chain(tori).collect();
    let olds: Vec<Option<S>> = all.iter().copied().map(Some).collect();
    check(&olds, &all, tol, &reg);
    for o in &all {
        check(&[Some(*o)], &all, tol, &reg);
    }
    assert!(kernel::same_surface(&ball, &tori[0], tol, &reg), "a torus with no hole is its sphere");
}

#[test]
fn degenerate_inputs_fall_back_to_the_predicate() {
    let tol = 1e-5;
    let z = unit(0.0, 0.0, 1.0);
    let far = S::Plane { normal: z, point: v(1e300, 0.0, 1e300) };
    let nan = S::Plane { normal: z, point: v(f64::NAN, 0.0, 0.0) };
    let inf = S::Plane { normal: z, point: v(0.0, f64::INFINITY, 0.0) };
    let ok = plane([0.0, 0.0, 1.0], 0.0);
    let odd = S::Sphere { center: v(0.0, 0.0, f64::NAN), radius: 1.0 };
    // a half-angle of a right angle or more, which the predicate refuses
    let wide = S::Cone { apex: v(0.0, 0.0, 0.0), axis: z, half_angle: 2.0 };
    let olds = [Some(far), Some(nan), Some(inf), Some(ok), Some(odd), Some(wide)];
    let candidates = [far, nan, inf, ok, odd, nudge(&ok, 1e-6), wide];
    let nan_box = Aabb3 { min: v(f64::NAN, 0.0, 0.0), max: v(1.0, 1.0, 1.0) };
    for reg in [region(10.0), region(1e300), region(0.0), Aabb3::EMPTY, nan_box] {
        check(&olds, &candidates, tol, &reg);
    }
    for tol in [0.0, f64::NAN, f64::INFINITY, -1.0] {
        check(&olds, &candidates, tol, &region(10.0));
    }
    check(&[], &candidates, tol, &region(10.0));
}

/// A box far from the origin and one unit in the last place wide, whose middle and half sizes
/// give it only up to their rounding: a plane the predicate keeps by less than that is kept.
#[test]
fn a_far_thin_box_keeps_the_rounding_of_its_middle() {
    let (lo, ulp) = (1e6, 2f64.powi(-33));
    let reg = Aabb3 { min: v(lo, lo, lo), max: v(lo + ulp, lo + ulp, lo + ulp) };
    let a = 49600.0 * ulp;
    let old = S::Plane { normal: unit(-1.0, -1.0, -1.0), point: v(lo + a, lo + a, lo + a) };
    let candidate = S::Plane { normal: unit(1.0, -1.0, 0.0), point: v(lo, lo, lo) };
    let mut kept = 0;
    for j in 0..200 {
        let tol = 3f64.sqrt() * a + (j as f64 - 50.0) * 1e-12;
        kept += usize::from(kernel::same_surface(&old, &candidate, tol, &reg));
        check(&[Some(old)], &[candidate], tol, &reg);
    }
    assert!((1..200).contains(&kept), "{kept}");
}

/// A body with `n` planes in three directions and `n / 10` cylinders, and `n` faces after a cut:
/// every other one on a plane of the body, the rest on planes of their own.
fn scene(n: usize) -> (Vec<Option<S>>, Vec<S>) {
    let dirs = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let at = |i: usize, shift: f64| plane(dirs[i % 3], (i / 3) as f64 * 2.0 + 1.0 + shift);
    let mut olds: Vec<Option<S>> = (0..n).map(|i| Some(at(i, 0.0))).collect();
    let z = unit(0.0, 0.0, 1.0);
    olds.extend((0..n / 10).map(|i| Some(S::Cylinder { origin: v(0.0, 0.0, 0.0), axis: z, radius: 0.5 + i as f64 })));
    let cands = (0..n).map(|i| at(i, if i % 2 == 0 { 0.0 } else { 0.5 })).collect();
    (olds, cands)
}

/// The predicate's calls by the old scan and by the prefiltered search, their answers equal.
fn counts(n: usize) -> (usize, usize) {
    let (olds, cands) = scene(n);
    let (tol, reg) = (1e-5, region(n as f64));
    let calls = Cell::new(0);
    let same = |a: &S, b: &S| {
        calls.set(calls.get() + 1);
        kernel::same_surface(a, b, tol, &reg)
    };
    let probes = Probes::new(&olds, tol, &reg);
    let after: Vec<bool> = cands.iter().map(|c| probes.any_same(c, same)).collect();
    let after_calls = calls.replace(0);
    let before: Vec<bool> = cands.iter().map(|c| old_any(&olds, c, same)).collect();
    assert_eq!(before, after);
    assert_eq!(after.iter().filter(|m| **m).count(), n / 2, "every other face lies on a plane of the body");
    (calls.get(), after_calls)
}

#[test]
fn the_prefilter_cuts_the_predicate_calls() {
    let (before, after) = counts(300);
    assert!(before >= 300 * 300 / 2, "{before}");
    assert!(after >= 150 && after * 20 <= before, "{before} -> {after}");
}

#[test]
#[ignore = "prints the counts"]
fn bench_counts() {
    println!("| Scenario | Before | After | Speedup |\n|---|---|---|---|");
    for n in [100, 300, 1000] {
        let (before, after) = counts(n);
        let speedup = before as f64 / after.max(1) as f64;
        println!("| {n} planes + {} cylinders, {n} new faces, half on old planes | {before} | {after} | x{speedup:.1} |", n / 10);
    }
}
