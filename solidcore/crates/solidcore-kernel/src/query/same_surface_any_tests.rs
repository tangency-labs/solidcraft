//! `any_same_surface` against the scan it stands for, `same_surface` asked of every pair, and
//! the comparisons it saves.

use core::cell::Cell;

use super::*;

/// The scan `any_same_surface` answers for: every old surface against the candidate, the first
/// one `same_surface` takes as one.
fn old_scan(olds: &[Analytic], candidate: &Analytic, tol: f64, region: &Extent3d) -> Option<usize> {
    olds.iter()
        .position(|o| matches!(same_surface(o, candidate, tol, region), Ok(true)))
}

/// The surface the prefiltered search stops at, and how often it asked `same_surface`.
fn prefiltered(
    olds: &[Analytic],
    candidate: &Analytic,
    tol: f64,
    region: &Extent3d,
) -> (Option<Analytic>, usize) {
    let (calls, winner) = (Cell::new(0), Cell::new(None));
    let any = any_same_surface_by(olds.iter().copied(), candidate, tol, region, |o, c| {
        calls.set(calls.get() + 1);
        let one = matches!(same_surface(o, c, tol, region), Ok(true));
        if one {
            winner.set(Some(*o));
        }
        one
    });
    assert_eq!(any, winner.get().is_some());
    (winner.get(), calls.get())
}

/// The prefiltered search gives the scan's answer and stops at its surface, for every
/// candidate; the public entry gives it too.
fn check(olds: &[Analytic], candidates: &[Analytic], tol: f64, region: &Extent3d) {
    for c in candidates {
        let first = old_scan(olds, c, tol, region);
        let (winner, _) = prefiltered(olds, c, tol, region);
        assert_eq!(winner, first.map(|i| olds[i]), "{c:?} tol {tol} {region:?}");
        assert_eq!(
            any_same_surface(olds.iter().copied(), c, tol, region),
            first.is_some(),
            "{c:?}"
        );
    }
}

struct Rng(u64);

impl Rng {
    fn uniform(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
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

fn cube(half: f64) -> Extent3d {
    Extent3d::from_bounds(-half, -half, -half, half, half, half)
}

/// The plane at signed distance `d` from the origin along the unit `n`.
fn plane(n: [f64; 3], d: f64) -> Analytic {
    let normal = v(n[0], n[1], n[2]);
    let unit = normal * (1.0 / normal.length());
    Analytic::Plane {
        point: unit * d,
        normal,
    }
}

fn random_surface(r: &mut Rng, span: f64) -> Analytic {
    let axes = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 1.0, 0.0],
    ];
    let a = axes[r.pick(4)];
    let tilt = if r.pick(3) == 0 {
        r.range(-1e-6, 1e-6)
    } else {
        0.0
    };
    let at = v(r.pick(3) as f64, 0.0, 0.0);
    let axis = v(a[0], a[1], a[2]);
    let hair = r.range(-2e-5, 2e-5);
    match r.pick(6) {
        0 | 1 => plane(
            [a[0] + tilt, a[1], a[2] - tilt],
            (r.pick(8) as f64 - 4.0) * span / 8.0 + hair,
        ),
        2 => Analytic::Cylinder {
            origin: at,
            axis,
            radius: [0.0, 1.0, 2.0][r.pick(3)] + hair,
        },
        3 => Analytic::Cone {
            apex: at,
            axis,
            half_angle: [0.0, 0.3][r.pick(2)] + hair,
        },
        4 => Analytic::Sphere {
            centre: at,
            radius: 2.0 + hair,
        },
        _ => Analytic::Torus {
            centre: at,
            axis,
            major: [0.0, 1e-7, 1e-5, 3.0][r.pick(4)],
            minor: [1.0, 2.0][r.pick(2)],
        },
    }
}

/// `s` moved by `d` along its own offset, as a cut leaves a face a hair off.
fn nudge(s: &Analytic, d: f64) -> Analytic {
    match *s {
        Analytic::Plane { point, normal } => Analytic::Plane {
            point: point + normal * (d / normal.length()),
            normal,
        },
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        } => Analytic::Cylinder {
            origin,
            axis,
            radius: radius + d,
        },
        Analytic::Cone {
            apex,
            axis,
            half_angle,
        } => Analytic::Cone {
            apex,
            axis,
            half_angle: half_angle + d,
        },
        Analytic::Sphere { centre, radius } => Analytic::Sphere {
            centre,
            radius: radius + d,
        },
        Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        } => Analytic::Torus {
            centre,
            axis,
            major,
            minor: minor + d,
        },
    }
}

#[test]
fn random_scenes_match_the_old_scan() {
    let mut r = Rng(0x5eed);
    let (tol, region) = (1e-5, cube(50.0));
    for _ in 0..40 {
        let olds: Vec<Analytic> = (0..60).map(|_| random_surface(&mut r, 100.0)).collect();
        let mut candidates: Vec<Analytic> =
            (0..60).map(|_| random_surface(&mut r, 100.0)).collect();
        for o in olds.iter().take(30) {
            for d in [0.0, 0.5e-5, 1e-5, 2e-5, 1e-3] {
                candidates.push(nudge(o, d));
                candidates.push(nudge(o, -d));
            }
        }
        check(&olds, &candidates, tol, &region);
    }
}

#[test]
fn values_at_the_tolerance_and_duplicates() {
    let (tol, region) = (1e-5, cube(10.0));
    let base = plane([0.0, 0.0, 1.0], 3.0);
    let olds = [base, base, plane([1.0, 0.0, 0.0], 0.0), base];
    let mut candidates = Vec::new();
    for f in [0.0, 0.5, 0.999_999, 1.0, 1.000_001, 1.5, 2.0, 1e3] {
        candidates.push(nudge(&base, tol * f));
        candidates.push(nudge(&base, -tol * f));
        // a tilt whose farthest corner moves by about `f * tol`
        candidates.push(plane([tol * f / 10.0, 0.0, 1.0], 3.0));
    }
    // the same plane by the opposite normal, by another point of it, and by a longer normal
    candidates.push(Analytic::Plane {
        point: v(0.0, 0.0, 3.0),
        normal: v(0.0, 0.0, -1.0),
    });
    candidates.push(Analytic::Plane {
        point: v(4.0, -2.0, 3.0),
        normal: v(0.0, 0.0, 7.0),
    });
    check(&olds, &candidates, tol, &region);
    // identical surfaces are one at a tolerance of 0, where the plane test alone fails them
    let tilted = Analytic::Plane {
        point: v(0.3, 0.7, 0.1),
        normal: v(1.0, 2.0, 3.0),
    };
    for tol in [0.0, 1e-300] {
        check(&[tilted, base], &[tilted, base], tol, &region);
        assert!(prefiltered(&[base, tilted], &tilted, tol, &region)
            .0
            .is_some());
    }
}

/// The kinds the comparison takes as one: a sphere and a torus with no hole, a cylinder and a
/// cone of slope 0, a torus whose major radius is at the tolerance.
#[test]
fn kinds_the_comparison_takes_as_one() {
    let (tol, region) = (1e-5, cube(10.0));
    let z = v(0.0, 0.0, 1.0);
    let ball = Analytic::Sphere {
        centre: v(1.0, 0.0, 0.0),
        radius: 2.0,
    };
    let tori = [0.0, 0.5 * tol, tol, 2.0 * tol, 3.0].map(|major| Analytic::Torus {
        centre: v(1.0, 0.0, 0.0),
        axis: z,
        major,
        minor: 2.0,
    });
    let line = Analytic::Cylinder {
        origin: v(0.0, 0.0, 0.0),
        axis: z,
        radius: 0.0,
    };
    let flat = Analytic::Cone {
        apex: v(0.0, 0.0, 0.0),
        axis: z,
        half_angle: 0.0,
    };
    let all: Vec<Analytic> = [ball, line, flat].into_iter().chain(tori).collect();
    check(&all, &all, tol, &region);
    for o in &all {
        check(&[*o], &all, tol, &region);
    }
    assert_eq!(
        same_surface(&ball, &tori[0], tol, &region).ok(),
        Some(true),
        "a torus with no hole is its sphere"
    );
}

/// Numbers that are not finite or out of range, refused tolerances and boxes: the answer is
/// still the scan's.
#[test]
fn refused_and_non_finite_inputs_give_the_scans_answer() {
    let tol = 1e-5;
    let z = v(0.0, 0.0, 1.0);
    let far = Analytic::Plane {
        point: v(1e300, 0.0, 1e300),
        normal: z,
    };
    let nan = Analytic::Plane {
        point: v(f64::NAN, 0.0, 0.0),
        normal: z,
    };
    let inf = Analytic::Plane {
        point: v(0.0, f64::INFINITY, 0.0),
        normal: z,
    };
    let no_normal = Analytic::Plane {
        point: v(0.0, 0.0, 0.0),
        normal: v(0.0, 0.0, 0.0),
    };
    let huge_normal = Analytic::Plane {
        point: v(0.0, 0.0, 0.0),
        normal: v(0.0, 0.0, 1e300),
    };
    let ok = plane([0.0, 0.0, 1.0], 0.0);
    let odd = Analytic::Sphere {
        centre: v(0.0, 0.0, f64::NAN),
        radius: 1.0,
    };
    // a half-angle of a right angle or more, which the comparison refuses
    let wide = Analytic::Cone {
        apex: v(0.0, 0.0, 0.0),
        axis: z,
        half_angle: 2.0,
    };
    let nan_torus = Analytic::Torus {
        centre: v(0.0, 0.0, 0.0),
        axis: z,
        major: f64::NAN,
        minor: 1.0,
    };
    let olds = [
        far,
        nan,
        inf,
        no_normal,
        huge_normal,
        ok,
        odd,
        wide,
        nan_torus,
    ];
    let candidates = [
        far,
        nan,
        inf,
        no_normal,
        huge_normal,
        ok,
        odd,
        nudge(&ok, 1e-6),
        wide,
        nan_torus,
    ];
    let nan_box = Extent3d::from_bounds(f64::NAN, 0.0, 0.0, 1.0, 1.0, 1.0);
    let inf_box = Extent3d::from_bounds(0.0, 0.0, 0.0, f64::INFINITY, 1.0, 1.0);
    let flat_box = Extent3d::from_bounds(-1.0, -1.0, 0.0, 1.0, 1.0, 0.0);
    for region in [
        cube(10.0),
        cube(1e300),
        cube(0.0),
        Extent3d::new(),
        nan_box,
        inf_box,
        flat_box,
    ] {
        check(&olds, &candidates, tol, &region);
    }
    for tol in [0.0, f64::NAN, f64::INFINITY, -1.0, f64::MIN_POSITIVE] {
        check(&olds, &candidates, tol, &cube(10.0));
    }
    check(&[], &candidates, tol, &cube(10.0));
}

/// A box far from the origin and one unit in the last place wide, the tolerance swept across
/// the gap the plane test finds there: the comparison keeps some and not others, and the
/// prefilter agrees with it at every step.
#[test]
fn a_far_thin_box_at_the_tolerance() {
    // 2^-33, a unit in the last place of 1e6
    let (lo, ulp) = (1e6, 1.0 / 8_589_934_592.0);
    let region = Extent3d::from_bounds(lo, lo, lo, lo + ulp, lo + ulp, lo + ulp);
    let a = 49600.0 * ulp;
    let old = Analytic::Plane {
        point: v(lo + a, lo + a, lo + a),
        normal: v(-1.0, -1.0, -1.0),
    };
    let candidate = Analytic::Plane {
        point: v(lo, lo, lo),
        normal: v(1.0, -1.0, 0.0),
    };
    let mut kept = 0;
    for j in 0..200 {
        let tol = 3f64.sqrt() * a + f64::from(j - 50) * 1e-12;
        kept += usize::from(matches!(
            same_surface(&old, &candidate, tol, &region),
            Ok(true)
        ));
        check(&[old], &[candidate], tol, &region);
    }
    assert!((1..200).contains(&kept), "{kept}");
}

/// `class` reads every surface as the variant `kind` gives it, so the two cannot drift apart
/// unseen.
#[test]
fn the_class_is_the_kinds_variant() {
    let mut r = Rng(0xc1a55);
    let of_kind = |k: &Kind| match k {
        Kind::Plane { .. } => Class::Plane,
        Kind::Cone(..) => Class::Cone,
        Kind::Ball(..) => Class::Ball,
        Kind::Torus(..) => Class::Torus,
    };
    for tol in [0.0, 1e-7, 1e-5, 1e-3] {
        for _ in 0..500 {
            let s = random_surface(&mut r, 100.0);
            if let Ok(k) = kind(&s, tol) {
                assert_eq!(class(&s, tol), of_kind(&k), "{s:?} tol {tol}");
            }
        }
    }
}

/// A body with `n` planes in three directions and `n / 10` cylinders, and `n` faces after a cut:
/// every other one on a plane of the body, the rest on planes of their own.
fn scene(n: usize) -> (Vec<Analytic>, Vec<Analytic>) {
    let dirs = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let at = |i: usize, shift: f64| plane(dirs[i % 3], (i / 3) as f64 * 2.0 + 1.0 + shift);
    let mut olds: Vec<Analytic> = (0..n).map(|i| at(i, 0.0)).collect();
    olds.extend((0..n / 10).map(|i| Analytic::Cylinder {
        origin: v(0.0, 0.0, 0.0),
        axis: v(0.0, 0.0, 1.0),
        radius: 0.5 + i as f64,
    }));
    let candidates = (0..n)
        .map(|i| at(i, if i % 2 == 0 { 0.0 } else { 0.5 }))
        .collect();
    (olds, candidates)
}

/// The comparisons the scan and the prefiltered search ask, their answers checked equal.
fn counts(n: usize) -> (usize, usize) {
    let (olds, candidates) = scene(n);
    let (tol, region) = (1e-5, cube(n as f64));
    let (mut before, mut after, mut ones) = (0, 0, 0);
    for c in &candidates {
        let first = old_scan(&olds, c, tol, &region);
        before += first.map_or(olds.len(), |i| i + 1);
        let (winner, calls) = prefiltered(&olds, c, tol, &region);
        assert_eq!(winner, first.map(|i| olds[i]));
        after += calls;
        ones += usize::from(first.is_some());
    }
    assert_eq!(ones, n / 2, "every other face lies on a plane of the body");
    (before, after)
}

#[test]
fn the_prefilter_cuts_the_comparisons() {
    let (before, after) = counts(300);
    assert!(before >= 300 * 300 / 2, "{before}");
    assert!(after >= 150 && after * 20 <= before, "{before} -> {after}");
}

#[test]
#[ignore = "prints the counts"]
fn bench_counts() {
    println!("| Scenario | Before | After | Factor |\n|---|---|---|---|");
    for n in [100, 300, 1000] {
        let (before, after) = counts(n);
        let factor = before as f64 / after.max(1) as f64;
        println!(
            "| {n} planes + {} cylinders, {n} new faces, half on old planes | {before} | {after} | x{factor:.1} |",
            n / 10
        );
    }
}
