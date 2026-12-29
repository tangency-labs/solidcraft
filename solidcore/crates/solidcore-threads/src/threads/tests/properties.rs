//! Properties every thread must have by the nature of screw threads and of its standard, checked without the
//! database's csv files: over every thread and class of every family, and over grids of sizes for the functions
//! that work beyond the tables. Each property says why it must hold; a property a standard does not promise is
//! named in a comment with where that was checked.
//!
//! The grids of the free functions span each function's whole accepted range (every diameter and pitch it takes
//! without an `OutOfRange` error), since a function refuses what is not a thread: every `Ok` it gives must have
//! the properties, and the guards an earlier review needed to keep its grids where the results were threads are
//! gone. The findings of that review are named where a grid reaches them (U1, U2, M1, M3, A1, B1, H1, S1, W1, L1,
//! L2), and each grid counts its refusals, so that a grid that stopped reaching the refused region is noticed.

use std::collections::{BTreeMap, BTreeSet};

use crate::math::det;
use crate::threads::{
    acme, buttress, hose, knuckle, metric, pg, pipe, square, sti, tap_drills, trapezoidal, unified,
    unj, whitworth,
};
use crate::threads::{Limits, Side};

/// Collects the violations of a property and fails with the first ones.
#[derive(Default)]
struct Report {
    bad: Vec<String>,
    checked: usize,
}

impl Report {
    fn check(&mut self, ok: bool, what: impl FnOnce() -> String) {
        self.checked += 1;
        if !ok {
            self.bad.push(what());
        }
    }

    fn finish(self, name: &str) -> usize {
        assert!(
            self.bad.is_empty(),
            "{name}: {} of {} checks fail; first:\n{}",
            self.bad.len(),
            self.checked,
            self.bad
                .iter()
                .take(
                    std::env::var("SHOW")
                        .ok()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(25)
                )
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert!(self.checked > 0, "{name}: nothing was checked");
        self.checked
    }
}

/// The limits each side gives, as (major, pitch, minor) pairs of (max, min).
fn pairs(l: &Limits) -> [(&'static str, Option<f64>, Option<f64>); 3] {
    [
        ("major", l.major_max, l.major_min),
        ("pitch", l.pitch_max, l.pitch_min),
        ("minor", l.minor_max, l.minor_min),
    ]
}

/// The properties of one set of limits on its own:
///
/// - every limit given is finite and positive (a diameter);
/// - a largest diameter is not below its smallest (a tolerance zone has a positive or zero width);
/// - the major diameter is above the pitch diameter, which is above the minor diameter, compared end to end (the
///   largest with the largest, the smallest with the smallest): the pitch line lies between crest and root on
///   both members, so the diameters of one member keep their order at either end of their zones. Only ends both
///   given are compared: a largest pitch diameter above the smallest major diameter of a nut is not by itself a
///   contradiction (the nut's major diameter has no upper limit), though it shows a tolerance as deep as the
///   thread.
fn limits_sound(r: &mut Report, ctx: &str, l: &Limits) {
    passes_the_rule(r, ctx, l);
    for (name, v) in l.named() {
        if let Some(x) = v {
            r.check(x.is_finite() && x > 0.0, || {
                format!("{ctx}: {name} = {x} is not a positive finite diameter")
            });
        }
    }
    for (name, max, min) in pairs(l) {
        if let (Some(a), Some(b)) = (max, min) {
            r.check(a >= b, || format!("{ctx}: {name} max {a} < min {b}"));
        }
    }
    for (upper, lower, what) in [
        (l.major_max, l.pitch_max, "major above pitch (largest)"),
        (l.major_min, l.pitch_min, "major above pitch (smallest)"),
        (l.pitch_max, l.minor_max, "pitch above minor (largest)"),
        (l.pitch_min, l.minor_min, "pitch above minor (smallest)"),
    ] {
        if let (Some(u), Some(w)) = (upper, lower) {
            r.check(u > w, || format!("{ctx}: {what}: {u} <= {w}"));
        }
    }
}

/// The fit of an external thread with an internal one: the screw's largest major, pitch and minor diameters do
/// not exceed the nut's smallest (where both are given). That is what makes the two assemble at any sizes in
/// their limits.
fn fits(r: &mut Report, ctx: &str, ext: &Limits, int: &Limits) {
    for (name, e, i) in [
        ("major", ext.major_max, int.major_min),
        ("pitch", ext.pitch_max, int.pitch_min),
        ("minor", ext.minor_max, int.minor_min),
    ] {
        if let (Some(e), Some(i)) = (e, i) {
            r.check(e <= i, || {
                format!("{ctx}: external {name} max {e} > internal {name} min {i}")
            });
        }
    }
}

/// How far a limit may move for a tiny step in the diameter: the pitch, as the task of the review sets it.
fn no_jump(r: &mut Report, ctx: &str, a: &Limits, b: &Limits, pitch: f64) {
    for ((name, x), (_, y)) in a.named().into_iter().zip(b.named()) {
        match (x, y) {
            (Some(x), Some(y)) => {
                r.check((x - y).abs() <= pitch, || {
                    format!("{ctx}: {name} jumps {x} -> {y} (pitch {pitch})")
                });
            }
            (None, None) => {}
            _ => r.check(false, || {
                format!("{ctx}: {name} is given on one side of the step only")
            }),
        }
    }
}

fn width(max: Option<f64>, min: Option<f64>) -> Option<f64> {
    Some(max? - min?)
}

/// A dense grid from `lo` to `hi`, `n` points spaced evenly on a log scale, plus each bound and just inside it.
fn log_grid(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    let mut out: Vec<f64> = (0..=n)
        .map(|i| lo * det::powf(hi / lo, i as f64 / n as f64))
        .collect();
    out.push(lo * (1.0 + 1e-9));
    out.push(hi * (1.0 - 1e-12));
    out.push(hi);
    out.retain(|&x| x > 0.0 && x <= hi && x >= lo);
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

/// The crate's one rule of what makes a thread ([`Limits::checked_as_thread`]) holds for a result, besides the end
/// to end properties of [`limits_sound`].
fn passes_the_rule(r: &mut Report, ctx: &str, l: &Limits) {
    r.check(l.checked_as_thread().is_ok(), || {
        format!("{ctx}: {l:?} is not a thread by Limits::checked_as_thread")
    });
}

fn sorted_unique<K: Ord + Clone + std::fmt::Debug>(r: &mut Report, ctx: &str, keys: &[K]) {
    for w in keys.windows(2) {
        r.check(w[0] < w[1], || {
            format!("{ctx}: not sorted and unique: {:?} then {:?}", w[0], w[1])
        });
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Unified
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn unified_every_thread_and_class() {
    use unified::Class::{A1, A2, A3, B1, B2, B3};
    let mut r = Report::default();
    for t in unified::all_threads() {
        let ctx = t.designation();
        let b = t.basic().unwrap();
        // The basic dimensions are the form constants of the 60 degree form (H28 sec. 2).
        r.check(
            (b.pitch_diameter - (b.major - unified::K_PITCH * b.pitch)).abs() < 1e-12,
            || format!("{ctx}: basic pitch"),
        );
        r.check(
            b.major > b.pitch_diameter
                && b.pitch_diameter > b.minor_internal
                && b.minor_internal > b.minor_external,
            || format!("{ctx}: basic diameters out of order {b:?}"),
        );
        let mut got = BTreeMap::new();
        for c in t.classes() {
            let l = t.limits(c).unwrap();
            let cc = format!("{ctx} {c}");
            r.check(l.side == c.side(), || format!("{cc}: side"));
            limits_sound(&mut r, &cc, &l.limits);
            r.check(l.pitch_tolerance > 0.0, || {
                format!("{cc}: tolerance {}", l.pitch_tolerance)
            });
            // The pitch diameter tolerance is the width of the pitch diameter zone (sec. 2 par. 6).
            let w = width(l.limits.pitch_max, l.limits.pitch_min).unwrap();
            r.check((w - l.pitch_tolerance).abs() < 5e-9, || {
                format!(
                    "{cc}: pitch zone {w} is not the tolerance {}",
                    l.pitch_tolerance
                )
            });
            match c.side() {
                Side::External => {
                    let a = l.allowance.unwrap();
                    r.check(a >= 0.0, || format!("{cc}: allowance {a}"));
                    // 3A has no allowance; 1A and 2A have 0.3 T (sec. 2 par. 6.2).
                    r.check((c == A3) == (a == 0.0), || format!("{cc}: allowance {a}"));
                    // The largest major diameter is basic less the allowance.
                    r.check(
                        (l.limits.major_max.unwrap() - (t.diameter_in() - a)).abs() < 6e-5,
                        || format!("{cc}: major max"),
                    );
                }
                Side::Internal => {
                    r.check(l.allowance.is_none(), || {
                        format!("{cc}: internal allowance")
                    });
                    // The internal thread's smallest pitch diameter is basic (H28 table 2.21, "basic" sizes).
                    let e = (b.pitch_diameter * 10000.0).round() / 10000.0;
                    r.check((l.limits.pitch_min.unwrap() - e).abs() < 6e-5, || {
                        format!("{cc}: pitch min {:?} vs basic {e}", l.limits.pitch_min)
                    });
                }
            }
            got.insert(c, l);
        }
        // Fit: every A class goes with every B class (sec. 2 par. 4: "classes 1A, 2A and 3A ... 1B, 2B and 3B"
        // assemble with each other, the allowance being zero or positive).
        for (ce, le) in got.iter().filter(|(c, _)| c.side() == Side::External) {
            for (ci, li) in got.iter().filter(|(c, _)| c.side() == Side::Internal) {
                fits(&mut r, &format!("{ctx} {ce}/{ci}"), &le.limits, &li.limits);
            }
        }
        // Order of classes: the class factors are 1.5, 1.0, 0.75 (A) and 1.95, 1.3, 0.975 (B) times T, so a
        // closer class never has a wider tolerance, and every B tolerance is 1.3 times the A one of its number.
        let tol = |c| {
            got.get(&c)
                .map(|l: &unified::ClassLimits| l.pitch_tolerance)
        };
        for (close, loose) in [
            (A3, A2),
            (A2, A1),
            (B3, B2),
            (B2, B1),
            (A3, B3),
            (A2, B2),
            (A1, B1),
        ] {
            if let (Some(a), Some(b)) = (tol(close), tol(loose)) {
                r.check(a <= b, || {
                    format!("{ctx}: {close} tolerance {a} > {loose} tolerance {b}")
                });
            }
        }
        // Names: the designation gives the thread back, in both spellings, and `find` by numbers gives it.
        r.check(unified::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        let hy = t.designation_spelled(unified::Spelling::Hyphenated);
        r.check(unified::Thread::from_designation(&hy) == Ok(t), || {
            format!("{hy}: from_designation (hyphenated)")
        });
        r.check(
            unified::find_in(t.series(), t.diameter_in(), t.tpi()) == Ok(t),
            || format!("{ctx}: find_in"),
        );
        r.check(unified::find(t.diameter_in(), t.tpi()) == Ok(t), || {
            format!("{ctx}: find")
        });
    }
    eprintln!("unified: {} checks", r.finish("unified"));
}

#[test]
fn unified_series_sorted_and_designations_unique() {
    let mut r = Report::default();
    let mut seen = BTreeSet::new();
    for s in unified::Series::ALL {
        let keys: Vec<(u32, u32)> = s
            .threads()
            .iter()
            .map(|t| (t.size().ten_thousandths(), t.tpi_exact().halves()))
            .collect();
        sorted_unique(&mut r, s.name(), &keys);
        for t in s.threads() {
            r.check(seen.insert(t.designation()), || {
                format!("{} twice", t.designation())
            });
        }
    }
    r.finish("unified series");
}

/// Growth along a series: at one pitch the class 2A tolerance does not shrink as the diameter grows (each of the
/// three increments 0.0015 D^(1/3), 0.0015 Le^(1/2), 0.015 p^(2/3) is non-decreasing in D, and the diameter
/// "based on" steps up with the range), and at one diameter it does not shrink as the pitch coarsens. Checked on
/// the free function with the series fixed, since a series fixes the length of engagement.
#[test]
fn unified_tolerance_grows_with_diameter_and_pitch() {
    let mut r = Report::default();
    for series in [
        unified::Series::Unc,
        unified::Series::Unef,
        unified::Series::Uns,
    ] {
        for &n in &[80.0, 40.0, 28.0, 20.0, 16.0, 13.0, 8.0, 4.0] {
            let mut last: Option<(f64, f64)> = None;
            for d in log_grid(0.06, 40.0, 600) {
                let Ok(l) = unified::limits(
                    d,
                    n,
                    series,
                    unified::Class::A2,
                    unified::Options::default(),
                ) else {
                    continue;
                };
                if let Some((d0, t0)) = last {
                    r.check(l.pitch_tolerance >= t0, || {
                        format!(
                            "{series:?} {n} tpi: tolerance {t0} at {d0} > {} at {d}",
                            l.pitch_tolerance
                        )
                    });
                }
                last = Some((d, l.pitch_tolerance));
            }
        }
        for &d in &[0.25, 0.5, 1.0, 2.0, 6.0, 20.0] {
            let mut last: Option<(f64, f64)> = None;
            for n in log_grid(1.0, 200.0, 300).into_iter().rev() {
                let Ok(l) = unified::limits(
                    d,
                    n,
                    series,
                    unified::Class::A2,
                    unified::Options::default(),
                ) else {
                    continue;
                };
                if let Some((n0, t0)) = last {
                    r.check(l.pitch_tolerance >= t0, || {
                        format!(
                            "{series:?} d {d}: tolerance {t0} at {n0} tpi > {} at {n} tpi",
                            l.pitch_tolerance
                        )
                    });
                }
                last = Some((n, l.pitch_tolerance));
            }
        }
    }
    r.finish("unified growth");
}

#[test]
fn unified_beyond_the_tables() {
    let mut r = Report::default();
    // The whole accepted range: above 0 up to 1000 in and above 0 up to 1000 threads per inch (the handbook's
    // tables stop at 80). Just above the smallest diameter a pitch takes, the allowance would take the minor
    // diameter below zero (finding U1), and finer than about 370 threads per inch the three-place minor diameters
    // would cross the four-place ones and 3A would not fit 3B (U2): `limits` refuses both.
    let tpis = [
        0.001, 0.5, 1.0, 2.0, 4.5, 8.0, 13.0, 20.0, 32.0, 64.0, 80.0, 120.0, 200.0, 370.0, 564.0,
        1000.0,
    ];
    let (mut points, mut refused) = (0, 0);
    for series in unified::Series::ALL {
        for &n in &tpis {
            let p = 1.0 / n;
            for d in log_grid(1e-3, unified::MAX_DIAMETER_IN, 60) {
                for c in unified::Class::ALL {
                    let Ok(l) = unified::limits(d, n, series, c, unified::Options::default())
                    else {
                        refused += 1;
                        continue;
                    };
                    points += 1;
                    let ctx = format!("unified::limits({d}, {n}, {series:?}, {c})");
                    limits_sound(&mut r, &ctx, &l.limits);
                    r.check(l.pitch_tolerance > 0.0, || {
                        format!("{ctx}: tolerance {}", l.pitch_tolerance)
                    });
                    if let Some(a) = l.allowance {
                        r.check(a >= 0.0, || format!("{ctx}: allowance {a}"));
                    }
                    let d2 = d * (1.0 + 1e-9);
                    if let Ok(l2) = unified::limits(d2, n, series, c, unified::Options::default()) {
                        no_jump(&mut r, &ctx, &l.limits, &l2.limits, p);
                    }
                    if c.side() == Side::External {
                        if let Ok(li) = unified::limits(
                            d,
                            n,
                            series,
                            unified::Class::B3,
                            unified::Options::default(),
                        ) {
                            fits(&mut r, &ctx, &l.limits, &li.limits);
                        }
                    }
                }
            }
        }
    }
    // The review's grid points of findings U1 and U2, by name.
    for (d, n, c) in [
        (0.27384196342643613, 4.5, unified::Class::A1),
        (0.27384196342643613, 4.5, unified::Class::A2),
        (0.1778279410038923, 1000.0, unified::Class::B3),
        (0.2985382618917959, 1000.0, unified::Class::B2),
        (0.13837, 370.0, unified::Class::A3),
    ] {
        let got = unified::limits(d, n, unified::Series::Unc, c, unified::Options::default());
        r.check(got.is_err(), || {
            format!("unified::limits({d}, {n}, {c}) is {got:?}")
        });
    }
    eprintln!("unified grid points: {points}, refused {refused}");
    assert!(refused > 0);
    r.finish("unified beyond the tables");
}

// ---------------------------------------------------------------------------------------------------------------
// Metric (ISO 965, MJ)
// ---------------------------------------------------------------------------------------------------------------

fn metric_checks(r: &mut Report, ctx: &str, l: &metric::ClassLimits, d: f64, p: f64) {
    limits_sound(r, ctx, &l.limits);
    r.check(l.pitch_tolerance > 0.0 && l.crest_tolerance > 0.0, || {
        format!(
            "{ctx}: tolerances {} {}",
            l.pitch_tolerance, l.crest_tolerance
        )
    });
    // EI is zero or positive (G, H), es zero or negative (e, f, g, h): ISO 965-1 clause 6, figures 2 and 3.
    match l.side {
        Side::Internal => r.check(l.deviation >= 0.0, || format!("{ctx}: EI {}", l.deviation)),
        Side::External => r.check(l.deviation <= 0.0, || format!("{ctx}: es {}", l.deviation)),
    }
    // The width of the pitch diameter zone is TD2 or Td2, each end rounded to the micrometre.
    let w = width(l.limits.pitch_max, l.limits.pitch_min).unwrap();
    r.check((w * 1000.0 - l.pitch_tolerance).abs() <= 1.0 + 1e-6, || {
        format!("{ctx}: pitch zone {w} vs {} um", l.pitch_tolerance)
    });
    // The basic pitch diameter d2 = D - 0.649519 P plus the deviation is the end of the zone at the basic side.
    let d2 = d - metric::K_PITCH * p + l.deviation / 1000.0;
    let end = if l.side == Side::Internal {
        l.limits.pitch_min
    } else {
        l.limits.pitch_max
    }
    .unwrap();
    r.check((end - d2).abs() <= 0.0005 + 1e-9, || {
        format!("{ctx}: pitch end {end} vs d2 + deviation {d2}")
    });
}

#[test]
fn metric_every_thread_and_class() {
    let mut r = Report::default();
    let mut seen = BTreeSet::new();
    for s in metric::Series::ALL {
        let keys: Vec<(u32, u32)> = s
            .threads()
            .iter()
            .map(|t| (t.diameter_hundredths(), u32::MAX - t.pitch_hundredths()))
            .collect();
        sorted_unique(&mut r, s.name(), &keys);
    }
    for t in metric::all_threads() {
        let ctx = t.designation();
        r.check(seen.insert(ctx.clone()), || format!("{ctx} twice"));
        let b = t.basic().unwrap();
        r.check(
            b.major > b.pitch_diameter
                && b.pitch_diameter > b.minor_internal
                && b.minor_internal > b.minor_external,
            || format!("{ctx}: basic {b:?}"),
        );
        r.check(
            (b.pitch_diameter - (t.diameter() - metric::K_PITCH * t.pitch())).abs() < 1e-12,
            || format!("{ctx}: basic pitch"),
        );
        r.check(metric::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        r.check(
            metric::find_in(t.series(), t.diameter(), t.pitch()) == Ok(t),
            || format!("{ctx}: find_in"),
        );
        r.check(
            metric::find(t.profile(), t.diameter(), t.pitch()) == Ok(t),
            || format!("{ctx}: find"),
        );
        let classes = t.classes();
        r.check(!classes.is_empty(), || format!("{ctx}: no class"));
        let got: Vec<(metric::Class, metric::ClassLimits)> =
            classes.iter().map(|&c| (c, t.limits(c).unwrap())).collect();
        for (c, l) in &got {
            metric_checks(&mut r, &format!("{ctx} {c}"), l, t.diameter(), t.pitch());
        }
        // Fit: every internal class goes with every external one, since EI >= 0 >= es (ISO 965-1 clause 6).
        for (ce, le) in got.iter().filter(|(c, _)| c.side() == Side::External) {
            for (ci, li) in got.iter().filter(|(c, _)| c.side() == Side::Internal) {
                fits(&mut r, &format!("{ctx} {ce}/{ci}"), &le.limits, &li.limits);
            }
        }
        // Order of classes: at one side, a finer pitch diameter grade never has a wider TD2/Td2, and a finer
        // crest grade never a wider TD1/Td (ISO 965-1 tables 2 to 5: each grade a fixed factor of grade 6).
        for (c1, l1) in &got {
            for (c2, l2) in &got {
                if c1.side() == c2.side() && c1.pitch_grade() < c2.pitch_grade() {
                    r.check(l1.pitch_tolerance <= l2.pitch_tolerance, || {
                        format!(
                            "{ctx}: {c1} TD2 {} > {c2} {}",
                            l1.pitch_tolerance, l2.pitch_tolerance
                        )
                    });
                }
                if c1.side() == c2.side() && c1.crest_grade() < c2.crest_grade() {
                    r.check(l1.crest_tolerance <= l2.crest_tolerance, || {
                        format!(
                            "{ctx}: {c1} crest {} > {c2} {}",
                            l1.crest_tolerance, l2.crest_tolerance
                        )
                    });
                }
            }
        }
    }
    eprintln!("metric: {} checks", r.finish("metric"));
}

#[test]
fn metric_beyond_the_tables() {
    let mut r = Report::default();
    let mut points = 0;
    let mut refused = 0;
    // The whole accepted range: pitches above 0 up to 8 mm (the tables' span starts at 0.2), diameters over 0.99 up
    // to 355 mm. An MJ external thread just above the smallest diameter the MJ bound allows (d > 1.154701 P) would
    // get a negative smallest minor diameter (findings M1 of the second review, M3): `limits` refuses it.
    let mut pitches: Vec<f64> = (20..=800)
        .step_by(15)
        .map(|h| f64::from(h) / 100.0)
        .collect();
    pitches.extend([0.01, 0.1, 0.15, 0.19]);
    for c in metric::Class::ALL {
        for profile in [metric::Profile::M, metric::Profile::Mj] {
            for &p in &pitches {
                let mut last: Option<(f64, f64)> = None;
                for d in log_grid(
                    metric::iso965::DIAMETER_SPAN.0,
                    metric::iso965::DIAMETER_SPAN.1,
                    70,
                ) {
                    let Ok(l) = metric::limits(profile, d, p, c) else {
                        refused += 1;
                        continue;
                    };
                    points += 1;
                    let ctx = format!("metric::limits({profile:?}, {d}, {p}, {c})");
                    metric_checks(&mut r, &ctx, &l, d, p);
                    if let Ok(l2) = metric::limits(profile, d * (1.0 + 1e-9), p, c) {
                        no_jump(&mut r, &ctx, &l.limits, &l2.limits, p);
                    }
                    // TD2 grows with the diameter at one pitch (ISO 965-1 table 4: by ranges, d^0.1 in the rule).
                    if let Some((d0, t0)) = last {
                        r.check(l.pitch_tolerance >= t0, || {
                            format!("{ctx}: TD2 {t0} at {d0} > {} at {d}", l.pitch_tolerance)
                        });
                    }
                    last = Some((d, l.pitch_tolerance));
                }
            }
        }
    }
    for (d, p, c) in [(1.0, 0.8, "4h6h"), (2.5, 2.0, "4h6h"), (1.0, 0.8, "6h")] {
        let class = metric::Class::from_name(c).unwrap();
        let got = metric::limits(metric::Profile::Mj, d, p, class);
        r.check(got.is_err(), || {
            format!("metric::limits(Mj, {d}, {p}, {c}) is {got:?}")
        });
    }
    eprintln!("metric grid points: {points}, refused {refused}");
    assert!(refused > 0);
    r.finish("metric beyond the tables");
}

// ---------------------------------------------------------------------------------------------------------------
// Trapezoidal (ISO 2903)
// ---------------------------------------------------------------------------------------------------------------

fn trapezoidal_checks(r: &mut Report, ctx: &str, l: &trapezoidal::ClassLimits) {
    limits_sound(r, ctx, &l.limits);
    r.check(l.pitch_tolerance_um > 0 && l.crest_tolerance_um > 0, || {
        format!("{ctx}: tolerances")
    });
    let w = width(l.limits.pitch_max, l.limits.pitch_min).unwrap();
    r.check(
        (w * 1000.0 - f64::from(l.pitch_tolerance_um)).abs() < 1e-6,
        || format!("{ctx}: pitch zone {w}"),
    );
    match l.side {
        Side::Internal => r.check(l.deviation_um == 0, || {
            format!("{ctx}: EI {}", l.deviation_um)
        }),
        Side::External => r.check(l.deviation_um < 0, || {
            format!("{ctx}: es {}", l.deviation_um)
        }),
    }
}

#[test]
fn trapezoidal_every_thread_and_class() {
    let mut r = Report::default();
    let threads = trapezoidal::Series::Tr.threads();
    // By diameter, and at one diameter from the coarsest pitch (the order of ISO 2902's plan line).
    let keys: Vec<(u16, std::cmp::Reverse<trapezoidal::Pitch>)> = threads
        .iter()
        .map(|t| (t.diameter(), std::cmp::Reverse(t.pitch())))
        .collect();
    sorted_unique(&mut r, "Tr", &keys);
    for t in threads {
        let ctx = t.designation();
        let b = t.basic().unwrap();
        r.check(
            (b.pitch_diameter - (t.diameter_mm() - 0.5 * t.pitch().mm())).abs() < 1e-12,
            || format!("{ctx}: basic pitch {b:?}"),
        );
        r.check(trapezoidal::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        r.check(
            trapezoidal::find(t.diameter_mm(), t.pitch().mm()) == Ok(t),
            || format!("{ctx}: find"),
        );
        let got: Vec<(trapezoidal::Class, trapezoidal::ClassLimits)> = t
            .classes()
            .into_iter()
            .filter_map(|c| t.limits(c).ok().map(|l| (c, l)))
            .collect();
        for (c, l) in &got {
            trapezoidal_checks(&mut r, &format!("{ctx} {c}"), l);
        }
        // Fit: H nuts (EI = 0) with c and e bolts (es < 0), ISO 2903 clause 7.
        for (ce, le) in got.iter().filter(|(c, _)| c.side() == Side::External) {
            for (ci, li) in got.iter().filter(|(c, _)| c.side() == Side::Internal) {
                fits(&mut r, &format!("{ctx} {ce}/{ci}"), &le.limits, &li.limits);
            }
        }
        // Order: grade 7 < 8 < 9 on one side (ISO 2903: the grades are factors of grade 7).
        for (c1, l1) in &got {
            for (c2, l2) in &got {
                if c1.side() == c2.side() && c1.grade() < c2.grade() {
                    r.check(l1.pitch_tolerance_um <= l2.pitch_tolerance_um, || {
                        format!(
                            "{ctx}: {c1} {} > {c2} {}",
                            l1.pitch_tolerance_um, l2.pitch_tolerance_um
                        )
                    });
                }
            }
        }
    }
    eprintln!("trapezoidal: {} checks", r.finish("trapezoidal"));
}

#[test]
fn trapezoidal_beyond_the_tables() {
    let mut r = Report::default();
    let mut points = 0;
    for c in trapezoidal::Class::ALL {
        let (lo, hi) = c.diameters();
        for p in trapezoidal::Pitch::ALL {
            let mut last: Option<(f64, u32)> = None;
            let mut d_um = u32::from(lo) * 1000;
            while d_um <= u32::from(hi) * 1000 {
                let d = f64::from(d_um) / 1000.0;
                if let Ok(l) = trapezoidal::limits(d, p.mm(), c) {
                    points += 1;
                    let ctx = format!("trapezoidal::limits({d}, {}, {c})", p.mm());
                    trapezoidal_checks(&mut r, &ctx, &l);
                    if let Ok(l2) = trapezoidal::limits(d + 0.001, p.mm(), c) {
                        no_jump(&mut r, &ctx, &l.limits, &l2.limits, p.mm());
                    }
                    if let Some((d0, t0)) = last {
                        r.check(l.pitch_tolerance_um >= t0, || {
                            format!("{ctx}: Td2 {t0} at {d0} > {} at {d}", l.pitch_tolerance_um)
                        });
                    }
                    last = Some((d, l.pitch_tolerance_um));
                }
                d_um += 250;
            }
        }
    }
    eprintln!("trapezoidal grid points: {points}");
    r.finish("trapezoidal beyond the tables");
}

// ---------------------------------------------------------------------------------------------------------------
// Acme
// ---------------------------------------------------------------------------------------------------------------

fn acme_checks(r: &mut Report, ctx: &str, l: &acme::ClassLimits) {
    limits_sound(r, ctx, &l.limits);
    r.check(l.pitch_tolerance > 0.0, || {
        format!("{ctx}: tolerance {}", l.pitch_tolerance)
    });
    if let Some(a) = l.allowance {
        r.check(a >= 0.0, || format!("{ctx}: allowance {a}"));
    }
    let w = width(l.limits.pitch_max, l.limits.pitch_min).unwrap();
    r.check((w - l.pitch_tolerance).abs() < 1.5e-4, || {
        format!("{ctx}: pitch zone {w} vs {}", l.pitch_tolerance)
    });
}

fn acme_pairs(r: &mut Report, ctx: &str, got: &[(acme::Class, Side, acme::ClassLimits)]) {
    use acme::Class::{C2, C3, C4, C5, C6, G2, G3, G4};
    for (ce, _, le) in got.iter().filter(|g| g.1 == Side::External) {
        for (ci, _, li) in got.iter().filter(|g| g.1 == Side::Internal) {
            // Fit only for the pairs the handbook says go together (sec. XII, `Class::goes_with`).
            if ce.goes_with(*ci) {
                fits(r, &format!("{ctx} {ce}/{ci}"), &le.limits, &li.limits);
            }
        }
    }
    // Order: 4G <= 3G <= 2G, 4C <= 3C <= 2C, 6C <= 5C (tables XII.6 to XII.8: smaller increments).
    for (close, loose) in [(G4, G3), (G3, G2), (C4, C3), (C3, C2), (C6, C5)] {
        for side in [Side::External, Side::Internal] {
            let find = |c| {
                got.iter()
                    .find(|g| g.0 == c && g.1 == side)
                    .map(|g| g.2.pitch_tolerance)
            };
            if let (Some(a), Some(b)) = (find(close), find(loose)) {
                r.check(a <= b, || format!("{ctx}: {close} {a} > {loose} {b}"));
            }
        }
    }
}

#[test]
fn acme_every_thread_and_class() {
    let mut r = Report::default();
    for s in acme::Series::ALL {
        let keys: Vec<(u32, u16)> = s
            .threads()
            .iter()
            .map(|t| (t.ten_thousandths(), u16::MAX - t.tpi_whole()))
            .collect();
        sorted_unique(&mut r, s.name(), &keys);
    }
    for t in acme::all_threads() {
        let ctx = t.designation();
        r.check(acme::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        r.check(
            acme::find_in(t.series(), t.diameter_in(), t.tpi()) == Ok(t),
            || format!("{ctx}: find_in"),
        );
        let b = t.basic().unwrap();
        r.check(
            b.major > b.pitch_diameter && b.pitch_diameter > b.minor,
            || format!("{ctx}: basic {b:?}"),
        );
        r.check(
            (b.pitch_diameter - (b.major - b.height)).abs() < 1e-12,
            || format!("{ctx}: basic pitch"),
        );
        let mut got = Vec::new();
        for c in t.classes() {
            for side in [Side::External, Side::Internal] {
                let l = t.limits(c, side).unwrap();
                acme_checks(&mut r, &format!("{ctx} {c} {side}"), &l);
                got.push((c, side, l));
            }
        }
        acme_pairs(&mut r, &ctx, &got);
    }
    eprintln!("acme: {} checks", r.finish("acme"));
}

#[test]
fn acme_beyond_the_tables() {
    let mut r = Report::default();
    let mut points = 0;
    let mut refused = 0;
    // The whole accepted range: above 0 up to 5.5 in (100 in for the sanitary class), above 0 up to 1000 threads
    // per inch; the tables go from 16 to 1. Finer than about 60 (general purpose) and 36 (Stub Acme) the allowance
    // and tolerances would be deeper than the thread and the diameters would cross (finding A1): refused.
    let tpis = [
        0.01, 0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 12.0, 16.0, 20.0, 40.0, 60.0, 80.0, 200.0, 1000.0,
    ];
    for series in acme::Series::ALL {
        let hi = if series == acme::Series::SanitaryFitting {
            acme::MAX_SANITARY_DIAMETER_IN
        } else {
            acme::MAX_DIAMETER_IN
        };
        for &n in &tpis {
            for d in log_grid(0.001, hi, 90) {
                let mut got = Vec::new();
                for c in acme::Class::ALL.into_iter().filter(|c| c.in_series(series)) {
                    for side in [Side::External, Side::Internal] {
                        let Ok(l) = acme::limits(series, d, n, c, side) else {
                            refused += 1;
                            continue;
                        };
                        points += 1;
                        let ctx = format!("acme::limits({series:?}, {d}, {n}, {c}, {side})");
                        acme_checks(&mut r, &ctx, &l);
                        if let Ok(l2) = acme::limits(series, d * (1.0 + 1e-9), n, c, side) {
                            no_jump(&mut r, &ctx, &l.limits, &l2.limits, 1.0 / n);
                        }
                        got.push((c, side, l));
                    }
                }
                acme_pairs(&mut r, &format!("acme {series:?} {d} {n}"), &got);
            }
        }
    }
    for (series, d, n, c, side) in [
        (
            acme::Series::Stub,
            5.5,
            40.0,
            acme::Class::G2,
            Side::External,
        ),
        (
            acme::Series::GeneralPurpose,
            3.5,
            80.0,
            acme::Class::C2,
            Side::Internal,
        ),
        (
            acme::Series::GeneralPurpose,
            0.02,
            200.0,
            acme::Class::G4,
            Side::External,
        ),
    ] {
        let got = acme::limits(series, d, n, c, side);
        r.check(got.is_err(), || {
            format!("acme::limits({series:?}, {d}, {n}, {c}, {side}) is {got:?}")
        });
    }
    eprintln!("acme grid points: {points}, refused {refused}");
    assert!(refused > 0);
    r.finish("acme beyond the tables");
}

// ---------------------------------------------------------------------------------------------------------------
// Buttress
// ---------------------------------------------------------------------------------------------------------------

fn buttress_checks(r: &mut Report, ctx: &str, l: &buttress::ClassLimits) {
    limits_sound(r, ctx, &l.limits);
    let t = &l.tolerances;
    r.check(
        t.pitch_diameter > 0.0 && t.crest > 0.0 && t.allowance >= 0.0,
        || format!("{ctx}: tolerances {t:?}"),
    );
    let w = width(l.limits.pitch_max, l.limits.pitch_min).unwrap();
    r.check((w - t.pitch_diameter).abs() < 1.5e-4, || {
        format!("{ctx}: pitch zone {w}")
    });
}

fn buttress_pairs(
    r: &mut Report,
    ctx: &str,
    got: &[(buttress::Class, Side, buttress::ClassLimits)],
) {
    use buttress::Class::{C1, C2, C3};
    // Fit: every class with every class (par. 6: the allowance G, the class 3 tolerance, is taken off every
    // external thread, and the internal thread starts at basic).
    for (ce, _, le) in got.iter().filter(|g| g.1 == Side::External) {
        for (ci, _, li) in got.iter().filter(|g| g.1 == Side::Internal) {
            fits(r, &format!("{ctx} {ce}/{ci}"), &le.limits, &li.limits);
        }
    }
    // Order: class 3 = 2/3, class 1 = 3/2 of class 2 (par. 6 (a)).
    for (close, loose) in [(C3, C2), (C2, C1)] {
        let find = |c| {
            got.iter()
                .find(|g| g.0 == c)
                .map(|g| g.2.tolerances.pitch_diameter)
        };
        if let (Some(a), Some(b)) = (find(close), find(loose)) {
            r.check(a <= b, || format!("{ctx}: {close} {a} > {loose} {b}"));
        }
    }
}

#[test]
fn buttress_every_thread_and_class() {
    let mut r = Report::default();
    for t in buttress::all_threads() {
        let ctx = t.designation();
        r.check(buttress::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        let b = t.basic().unwrap();
        r.check(
            b.major > b.pitch_diameter
                && b.pitch_diameter > b.minor_internal
                && b.minor_internal > b.minor_external,
            || format!("{ctx}: basic {b:?}"),
        );
        let mut got = Vec::new();
        for c in t.classes() {
            for side in [Side::External, Side::Internal] {
                let l = t.limits(c, side).unwrap();
                buttress_checks(&mut r, &format!("{ctx} {c} {side}"), &l);
                got.push((c, side, l));
            }
        }
        buttress_pairs(&mut r, &ctx, &got);
    }
    eprintln!("buttress: {} checks", r.finish("buttress"));
}

#[test]
fn buttress_beyond_the_tables() {
    let mut r = Report::default();
    let mut points = 0;
    let mut refused = 0;
    // The whole accepted range: every preferred pitch on every diameter from 1/2 to 24 in, the pitches the
    // handbook suggests for the diameter's range (table XIV.1) and the others. A coarse pitch on a small diameter
    // would give negative minor diameters (findings H1, B1): `limits` refuses it, as `inch_basic` does.
    for tpi in buttress::Tpi::ALL {
        let n = tpi.value();
        for d in log_grid(0.5, 24.0, 200) {
            let mut got = Vec::new();
            for c in buttress::Class::ALL {
                for side in [Side::External, Side::Internal] {
                    let Ok(l) = buttress::limits(d, n, c, side) else {
                        refused += 1;
                        continue;
                    };
                    // The limits and the basic dimensions agree on what is a thread.
                    r.check(buttress::inch_basic(d, n).is_ok(), || {
                        format!("buttress::limits({d}, {n}) is Ok, inch_basic refuses")
                    });
                    points += 1;
                    let ctx = format!("buttress::limits({d}, {n}, {c}, {side})");
                    buttress_checks(&mut r, &ctx, &l);
                    if let Ok(l2) = buttress::limits(d * (1.0 + 1e-9), n, c, side) {
                        no_jump(&mut r, &ctx, &l.limits, &l2.limits, 1.0 / n);
                    }
                    got.push((c, side, l));
                }
            }
            buttress_pairs(&mut r, &format!("buttress {d} {n}"), &got);
        }
    }
    for (d, n, c, side) in [
        (0.5, 2.0, buttress::Class::C1, Side::External),
        (0.5, 1.0, buttress::Class::C1, Side::External),
        (1.0, 1.0, buttress::Class::C1, Side::External),
        (0.5, 2.5, buttress::Class::C2, Side::External),
    ] {
        let got = buttress::limits(d, n, c, side);
        r.check(got.is_err(), || {
            format!("buttress::limits({d}, {n}, {c}, {side}) is {got:?}")
        });
    }
    eprintln!("buttress grid points: {points}, refused {refused}");
    assert!(refused > 0);
    r.finish("buttress beyond the tables");
}

// ---------------------------------------------------------------------------------------------------------------
// Whitworth
// ---------------------------------------------------------------------------------------------------------------

fn whitworth_checks(r: &mut Report, ctx: &str, l: &whitworth::ClassLimits) {
    limits_sound(r, ctx, &l.limits);
    r.check(l.pitch_tolerance > 0.0, || format!("{ctx}: tolerance"));
    if let Some(a) = l.allowance {
        r.check(a >= 0.0, || format!("{ctx}: allowance {a}"));
    }
    let w = width(l.limits.pitch_max, l.limits.pitch_min).unwrap();
    r.check((w - l.pitch_tolerance).abs() < 1e-9, || {
        format!("{ctx}: pitch zone {w}")
    });
}

fn whitworth_pairs(r: &mut Report, ctx: &str, got: &[(whitworth::Class, whitworth::ClassLimits)]) {
    use whitworth::Fit::{Close, Free, Loose, Medium};
    // Fit: the screw's pitch diameter is at most basic, the nut's at least basic, in every fit (BS 84; H28 1944
    // appendix 4).
    for (ce, le) in got.iter().filter(|g| g.0.side() == Side::External) {
        for (ci, li) in got.iter().filter(|g| g.0.side() == Side::Internal) {
            fits(r, &format!("{ctx} {ce}/{ci}"), &le.limits, &li.limits);
        }
    }
    for (close, loose) in [(Close, Medium), (Medium, Free), (Free, Loose)] {
        for side in [Side::External, Side::Internal] {
            let find = |f| {
                got.iter()
                    .find(|g| g.0.fit() == f && g.0.side() == side)
                    .map(|g| g.1.pitch_tolerance)
            };
            if let (Some(a), Some(b)) = (find(close), find(loose)) {
                r.check(a <= b, || format!("{ctx}: {close} {a} > {loose} {b}"));
            }
        }
    }
}

#[test]
fn whitworth_every_thread_and_class() {
    let mut r = Report::default();
    for s in [whitworth::Series::Bsw, whitworth::Series::Bsf] {
        let keys: Vec<u16> = s
            .threads()
            .iter()
            .map(|t| t.thirty_seconds().unwrap())
            .collect();
        sorted_unique(&mut r, s.name(), &keys);
    }
    let ba: Vec<u8> = whitworth::Series::Ba
        .threads()
        .iter()
        .map(|t| t.ba_number().unwrap())
        .collect();
    sorted_unique(&mut r, "BA", &ba);
    for t in whitworth::all_threads() {
        let ctx = t.designation();
        r.check(whitworth::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        let b = t.basic().unwrap();
        r.check(
            b.major > b.pitch_diameter && b.pitch_diameter > b.minor,
            || format!("{ctx}: basic {b:?}"),
        );
        r.check(
            (b.pitch_diameter - (b.major - b.depth)).abs() < 1e-9
                && (b.minor - (b.major - 2.0 * b.depth)).abs() < 1e-9,
            || format!("{ctx}: basic {b:?}"),
        );
        if t.series() == whitworth::Series::Ba {
            r.check(whitworth::find_ba(b.major, b.pitch) == Ok(t), || {
                format!("{ctx}: find_ba")
            });
        } else {
            r.check(
                whitworth::find(t.diameter_in().unwrap(), t.tpi().unwrap()) == Ok(t),
                || format!("{ctx}: find"),
            );
            let mut got = Vec::new();
            for c in whitworth::Class::ALL {
                let l = t.limits_by_rule(c).unwrap();
                whitworth_checks(&mut r, &format!("{ctx} {c}"), &l);
                got.push((c, l));
            }
            whitworth_pairs(&mut r, &ctx, &got);
        }
    }
    // BA: the larger the number, the smaller the thread and the finer the pitch (BS 93's series rule).
    let ba: Vec<whitworth::Basic> = whitworth::Series::Ba
        .threads()
        .iter()
        .map(|t| t.basic().unwrap())
        .collect();
    for w in ba.windows(2) {
        r.check(w[0].major > w[1].major && w[0].pitch >= w[1].pitch, || {
            format!("BA not descending: {:?} then {:?}", w[0], w[1])
        });
    }
    eprintln!("whitworth: {} checks", r.finish("whitworth"));
}

#[test]
fn whitworth_beyond_the_tables() {
    let mut r = Report::default();
    let mut points = 0;
    let mut refused = 0;
    // The whole accepted range: above 0 up to 1000 in, multiples of 1/8 thread per inch above 0 up to 1000. From
    // about 135 threads per inch the nut's largest minor diameter would reach its largest pitch diameter
    // (finding W1): refused.
    let tpis = [
        0.125, 1.0, 2.5, 4.0, 4.5, 8.0, 12.0, 20.0, 26.0, 40.0, 100.0, 135.0, 200.0, 500.0, 1000.0,
    ];
    for &n in &tpis {
        let p = 1.0 / n;
        for d in log_grid(0.001, whitworth::MAX_DIAMETER_IN, 120) {
            let mut got = Vec::new();
            for c in whitworth::Class::ALL {
                let Ok(l) = whitworth::limits_by_rule(d, n, c) else {
                    refused += 1;
                    continue;
                };
                points += 1;
                let ctx = format!("whitworth::limits_by_rule({d}, {n}, {c})");
                whitworth_checks(&mut r, &ctx, &l);
                if let Ok(l2) = whitworth::limits_by_rule(d * (1.0 + 1e-9), n, c) {
                    no_jump(&mut r, &ctx, &l.limits, &l2.limits, p);
                }
                got.push((c, l));
            }
            whitworth_pairs(&mut r, &format!("whitworth {d} {n}"), &got);
        }
    }
    let close_nut = whitworth::Class::new(whitworth::Fit::Close, Side::Internal);
    for (d, n) in [(0.3, 1000.0), (0.01, 135.0)] {
        let got = whitworth::limits_by_rule(d, n, close_nut);
        r.check(got.is_err(), || {
            format!("whitworth::limits_by_rule({d}, {n}, {close_nut}) is {got:?}")
        });
    }
    eprintln!("whitworth grid points: {points}, refused {refused}");
    assert!(refused > 0);
    r.finish("whitworth beyond the tables");
}

// ---------------------------------------------------------------------------------------------------------------
// Hose coupling threads
// ---------------------------------------------------------------------------------------------------------------

fn hose_checks(r: &mut Report, ctx: &str, l: &hose::ClassLimits) {
    limits_sound(r, ctx, &l.limits);
    r.check(l.pitch_tolerance > 0.0 && l.allowance >= 0.0, || {
        format!(
            "{ctx}: tolerance {} allowance {}",
            l.pitch_tolerance, l.allowance
        )
    });
    let w = width(l.limits.pitch_max, l.limits.pitch_min).unwrap();
    r.check((w - l.pitch_tolerance).abs() < 1e-9, || {
        format!("{ctx}: pitch zone {w} vs {}", l.pitch_tolerance)
    });
    // Every limit is given on both members (module doc, "Limits").
    r.check(l.limits.named().iter().all(|(_, v)| v.is_some()), || {
        format!("{ctx}: a limit is missing")
    });
}

fn hose_pair(r: &mut Report, ctx: &str, n: &hose::ClassLimits, c: &hose::ClassLimits) {
    // Fit: the coupling's smallest sizes are the nipple's largest plus the allowance (section X par. 4 (a)).
    fits(r, ctx, &n.limits, &c.limits);
    for (name, e, i) in [
        ("major", n.limits.major_max, c.limits.major_min),
        ("pitch", n.limits.pitch_max, c.limits.pitch_min),
        ("minor", n.limits.minor_max, c.limits.minor_min),
    ] {
        let (e, i) = (e.unwrap(), i.unwrap());
        r.check((i - e - n.allowance).abs() < 1e-9, || {
            format!(
                "{ctx}: {name}: coupling min {i} - nipple max {e} is not the allowance {}",
                n.allowance
            )
        });
    }
}

#[test]
fn hose_every_thread_and_class() {
    let mut r = Report::default();
    let mut seen = BTreeSet::new();
    for t in hose::all_threads() {
        let ctx = t.designation();
        r.check(seen.insert(ctx.clone()), || format!("{ctx} twice"));
        r.check(hose::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        r.check(hose::find(t.hose_size().inches(), t.tpi()) == Ok(t), || {
            format!("{ctx}: find")
        });
        let b = t.basic().unwrap();
        r.check(
            b.major > b.pitch_diameter && b.pitch_diameter > b.minor,
            || format!("{ctx}: basic {b:?}"),
        );
        // The form constant: the basic height is 0.649519 p (section X, 2.3).
        r.check((b.height - 0.649519 * b.pitch).abs() < 1e-12, || {
            format!("{ctx}: height")
        });
        let got: Vec<hose::ClassLimits> = t
            .classes()
            .into_iter()
            .map(|c| t.limits(c).unwrap())
            .collect();
        for l in &got {
            hose_checks(&mut r, &format!("{ctx} {}", l.class), l);
        }
        if let [n, c] = got.as_slice() {
            hose_pair(&mut r, &ctx, n, c);
        }
    }
    eprintln!("hose: {} checks", r.finish("hose"));
}

#[test]
fn hose_beyond_the_tables() {
    let mut r = Report::default();
    let mut points = 0;
    let mut refused = 0;
    // The whole accepted range: a largest nipple major diameter above 0 up to 100 in, each pitch table X.6 has, an
    // allowance from 0 up to 1 in.
    for &n in &[4.0, 6.0, 7.5, 8.0, 9.0, 11.5, 14.0] {
        for &a in &[0.0, 0.01, 0.03, 0.08, 0.5, 1.0] {
            for d in log_grid(0.001, 100.0, 120) {
                let (Ok(ni), Ok(co)) = (
                    hose::limits(d, n, a, hose::Class::Nipple),
                    hose::limits(d, n, a, hose::Class::Coupling),
                ) else {
                    refused += 1;
                    continue;
                };
                points += 2;
                let ctx = format!("hose::limits({d}, {n}, {a})");
                hose_checks(&mut r, &ctx, &ni);
                hose_checks(&mut r, &ctx, &co);
                hose_pair(&mut r, &ctx, &ni, &co);
                if let Ok(n2) = hose::limits(d * (1.0 + 1e-9), n, a, hose::Class::Nipple) {
                    no_jump(&mut r, &ctx, &ni.limits, &n2.limits, 1.0 / n);
                }
            }
        }
    }
    // NPSH on every NPT size with allowances over the accepted range (the handbook gives none over 2 in).
    for size in pipe::Series::Npt.sizes() {
        for &a in &[0.0, 0.01, 0.1, 1.0] {
            for class in hose::Class::ALL {
                if hose::npsh_limits(size, a, class).is_err() {
                    refused += 1;
                }
            }
            let (Ok(ni), Ok(co)) = (
                hose::npsh_limits(size, a, hose::Class::Nipple),
                hose::npsh_limits(size, a, hose::Class::Coupling),
            ) else {
                continue;
            };
            points += 2;
            let ctx = format!("hose::npsh_limits({}, {a})", size.inches());
            hose_checks(&mut r, &ctx, &ni);
            hose_checks(&mut r, &ctx, &co);
            hose_pair(&mut r, &ctx, &ni, &co);
        }
    }
    eprintln!("hose grid points: {points}, refused {refused}");
    assert!(refused > 0);
    r.finish("hose beyond the tables");
}

// ---------------------------------------------------------------------------------------------------------------
// Pipe threads
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn pipe_every_thread_and_class() {
    let mut r = Report::default();
    for s in pipe::Series::ALL {
        let sizes: Vec<u32> = s.sizes().iter().map(|z| z.in_sixteenths()).collect();
        sorted_unique(&mut r, s.name(), &sizes);
    }
    let mut seen = BTreeSet::new();
    for t in pipe::all_threads() {
        let ctx = t.designation();
        r.check(seen.insert(ctx.clone()), || format!("{ctx} twice"));
        r.check(pipe::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        r.check(
            pipe::find(t.series(), t.size().inches(), t.tpi()) == Ok(t),
            || format!("{ctx}: find"),
        );
        match t.basic().unwrap() {
            pipe::Basic::Iso(b) => {
                // ISO 7-1 / ISO 228-1: d2 = d - h, d1 = d - 2h, h = 0.640327 P (to 0.001 mm).
                r.check(
                    b.major > b.pitch_diameter && b.pitch_diameter > b.minor,
                    || format!("{ctx}: basic {b:?}"),
                );
                r.check(
                    (b.pitch_diameter - (b.major - b.height)).abs() < 1e-9
                        && (b.minor - (b.major - 2.0 * b.height)).abs() < 1e-9,
                    || format!("{ctx}: basic {b:?}"),
                );
                r.check(
                    (b.height - 0.640327 * b.pitch_exact).abs() <= 0.0005 + 1e-9,
                    || format!("{ctx}: height {b:?}"),
                );
                r.check(
                    (b.pitch - 25.4 / f64::from(b.tpi)).abs() <= 0.0005 + 1e-9,
                    || format!("{ctx}: pitch {b:?}"),
                );
            }
            pipe::Basic::American(b) => {
                // NPT: E0 < E1 < E2 along the taper of 1 in 16, all below the outside diameter.
                r.check(
                    b.e0 < b.e1 && b.e1 < b.e2 && b.e2 < b.outside_diameter,
                    || format!("{ctx}: basic {b:?}"),
                );
                r.check((b.height - 0.8 / b.tpi).abs() < 1e-12, || {
                    format!("{ctx}: height")
                });
            }
        }
        let mut got = Vec::new();
        for c in t.classes() {
            if t.series().is_taper() {
                r.check(t.limits(c).is_err() && t.taper(c).is_ok(), || {
                    format!("{ctx} {c}: a taper thread has a taper tolerance, no limits")
                });
                continue;
            }
            let l = t.limits(c).unwrap();
            let cc = format!("{ctx} {c}");
            r.check(l.side == c.side(), || format!("{cc}: side"));
            limits_sound(&mut r, &cc, &l.limits);
            if let Some(a) = l.allowance {
                r.check(a >= 0.0, || format!("{cc}: allowance {a}"));
            }
            got.push((c, l));
        }
        // Fit: G A and B with the G internal thread (ISO 228-1: the external tolerances are below basic, the
        // internal above); NPSM 2A with 2B and NPSL external with internal (the allowance is the gap).
        for (ce, le) in got.iter().filter(|g| g.0.side() == Side::External) {
            for (ci, li) in got.iter().filter(|g| g.0.side() == Side::Internal) {
                fits(&mut r, &format!("{ctx} {ce}/{ci}"), &le.limits, &li.limits);
            }
        }
        // Order: G class A has the internal thread's pitch diameter tolerance, class B twice it (ISO 228-1).
        let zone = |c| {
            got.iter()
                .find(|g| g.0 == c)
                .and_then(|g| width(g.1.limits.pitch_max, g.1.limits.pitch_min))
        };
        if let (Some(a), Some(b)) = (zone(pipe::Class::A), zone(pipe::Class::B)) {
            r.check(a < b && (b - 2.0 * a).abs() <= 0.0011, || {
                format!("{ctx}: class A zone {a}, class B {b}")
            });
        }
    }
    eprintln!("pipe: {} checks", r.finish("pipe"));
}

// ---------------------------------------------------------------------------------------------------------------
// STI (helical coil insert tapped holes)
// ---------------------------------------------------------------------------------------------------------------

fn sti_checks(r: &mut Report, ctx: &str, l: &sti::ClassLimits) {
    limits_sound(r, ctx, &l.limits);
    r.check(
        l.screw_pitch_tolerance > l.amount_off && l.minor_tolerance > 0.0,
        || format!("{ctx}: tolerances {l:?}"),
    );
}

#[test]
fn sti_every_thread_and_class() {
    let mut r = Report::default();
    let mut seen = BTreeSet::new();
    for s in sti::Series::ALL {
        // By size, then by threads per inch (inch) or by pitch (metric), each ascending (`Series::threads`).
        let keys: Vec<(u64, u64)> = s
            .threads()
            .iter()
            .map(|t| {
                (
                    (t.nominal_diameter() * 1e4).round() as u64,
                    (t.tpi().unwrap_or_else(|| t.pitch()) * 1e4).round() as u64,
                )
            })
            .collect();
        sorted_unique(&mut r, s.name(), &keys);
    }
    for t in sti::all_threads() {
        let ctx = t.designation();
        r.check(seen.insert(ctx.clone()), || format!("{ctx} twice"));
        r.check(sti::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        let found = match t.tpi() {
            Some(n) => sti::find(t.nominal_diameter(), n),
            None => sti::find_metric(t.nominal_diameter(), t.pitch()),
        };
        r.check(found == Ok(t), || format!("{ctx}: find"));
        let b = t.basic().unwrap();
        // The STI thread is the 60 degree thread on a major diameter 1.299038 p above the screw's (MS33537).
        r.check(
            b.major > b.pitch_diameter && b.pitch_diameter > b.minor && b.minor > b.nominal,
            || format!("{ctx}: basic {b:?}"),
        );
        let mut got = Vec::new();
        for c in t.classes() {
            let l = t.limits(c).unwrap();
            let cc = format!("{ctx} {c}");
            sti_checks(&mut r, &cc, &l);
            // The smallest pitch diameter is the basic STI pitch diameter (to four places).
            r.check(
                (l.limits.pitch_min.unwrap() - b.pitch_diameter).abs() <= 1e-4 + 1e-9,
                || {
                    format!(
                        "{cc}: pitch min {:?} vs basic {}",
                        l.limits.pitch_min, b.pitch_diameter
                    )
                },
            );
            got.push((c, l));
        }
        // Order: the 3B pitch diameter zone is not wider than the 2B one (the unified class factors 0.975 and 1.3
        // less the same amount).
        if let [(_, l2), (_, l3)] = got.as_slice() {
            let (w2, w3) = (
                width(l2.limits.pitch_max, l2.limits.pitch_min).unwrap(),
                width(l3.limits.pitch_max, l3.limits.pitch_min).unwrap(),
            );
            r.check(w3 <= w2, || format!("{ctx}: 3B zone {w3} > 2B zone {w2}"));
        }
    }
    eprintln!("sti: {} checks", r.finish("sti"));
}

#[test]
fn sti_beyond_the_tables() {
    let mut r = Report::default();
    let mut points = 0;
    let mut refused = 0;
    // The whole accepted range: above 0 up to 1000 in and above 0 up to 1000 threads per inch (the sheet's sizes
    // run from 4 to 80). Class 2B's minor tolerance 0.25 p - 0.4 p^2 would not be above zero from about 1.6
    // threads per inch and coarser (findings S1, M1 of the first review): refused.
    for &n in &[
        0.01, 0.5, 1.0, 1.5, 2.0, 4.0, 7.0, 12.0, 13.0, 20.0, 32.0, 48.0, 80.0, 200.0, 1000.0,
    ] {
        for d in log_grid(0.001, sti::MAX_DIAMETER_IN, 120) {
            for c in sti::Class::ALL {
                let Ok(l) = sti::limits(d, n, c, sti::Options::default()) else {
                    refused += 1;
                    continue;
                };
                points += 1;
                let ctx = format!("sti::limits({d}, {n}, {c})");
                sti_checks(&mut r, &ctx, &l);
                if let Ok(l2) = sti::limits(d * (1.0 + 1e-9), n, c, sti::Options::default()) {
                    no_jump(&mut r, &ctx, &l.limits, &l2.limits, 1.0 / n);
                }
            }
        }
    }
    for (d, n) in [
        (1.0, 1.5),
        (0.82, 1.5),
        (4.0, 0.5),
        (6.0, 0.25),
        (10.0, 1.0),
        (10.0, 1.5),
    ] {
        let got = sti::limits(d, n, sti::Class::B2, sti::Options::default());
        r.check(got.is_err(), || {
            format!("sti::limits({d}, {n}, 2B) is {got:?}")
        });
    }
    eprintln!("sti grid points: {points}, refused {refused}");
    assert!(refused > 0);
    r.finish("sti beyond the tables");
}

// ---------------------------------------------------------------------------------------------------------------
// UNJ
// ---------------------------------------------------------------------------------------------------------------

fn unj_checks(r: &mut Report, ctx: &str, l: &unj::ClassLimits) {
    limits_sound(r, ctx, &l.limits);
    r.check(l.pitch_tolerance > 0.0, || format!("{ctx}: tolerance"));
    let w = width(l.limits.pitch_max, l.limits.pitch_min).unwrap();
    r.check((w - l.pitch_tolerance).abs() < 1.5e-4, || {
        format!("{ctx}: pitch zone {w} vs {}", l.pitch_tolerance)
    });
    if let (Some(a), Some(b)) = (l.root_radius_min, l.root_radius_max) {
        r.check(0.0 < a && a <= b, || format!("{ctx}: root radius {a} {b}"));
    }
}

#[test]
fn unj_every_thread_and_class() {
    let mut r = Report::default();
    let mut seen = BTreeSet::new();
    for s in unj::Series::ALL {
        let keys: Vec<(u32, u32)> = s
            .threads()
            .iter()
            .map(|t| (t.size().ten_thousandths(), t.tpi_exact().halves()))
            .collect();
        sorted_unique(&mut r, s.name(), &keys);
    }
    for t in unj::all_threads() {
        let ctx = t.designation();
        r.check(seen.insert(ctx.clone()), || format!("{ctx} twice"));
        r.check(unj::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        r.check(
            unj::find_in(t.series(), t.diameter_in(), t.tpi()) == Ok(t),
            || format!("{ctx}: find_in"),
        );
        r.check(unj::find(t.diameter_in(), t.tpi()) == Ok(t), || {
            format!("{ctx}: find")
        });
        let b = t.basic().unwrap();
        r.check(
            b.major > b.pitch_diameter
                && b.pitch_diameter > b.minor_internal
                && b.minor_internal > b.minor_external,
            || format!("{ctx}: basic {b:?}"),
        );
        let got: Vec<unj::ClassLimits> = t
            .classes()
            .into_iter()
            .map(|c| t.limits(c).unwrap())
            .collect();
        for l in &got {
            unj_checks(&mut r, &format!("{ctx} {}", l.class), l);
        }
        if let [a, b] = got.as_slice() {
            // Fit: 3A with 3B (MIL-S-8879C: no allowance, 3B starts at 3A's largest pitch diameter).
            fits(&mut r, &ctx, &a.limits, &b.limits);
            // Order: 0.75 T for 3A <= 0.975 T for 3B.
            r.check(a.pitch_tolerance <= b.pitch_tolerance, || {
                format!("{ctx}: 3A {} > 3B {}", a.pitch_tolerance, b.pitch_tolerance)
            });
        }
        // The UNJ thread takes the unified 3A/3B pitch diameter tolerance of its unified thread (table VIII).
        if let Some(u) = t.unified() {
            for (c, uc) in [
                (unj::Class::A3, unified::Class::A3),
                (unj::Class::B3, unified::Class::B3),
            ] {
                let (j, k) = (t.limits(c).unwrap(), u.limits(uc).unwrap());
                r.check(
                    (j.pitch_tolerance - k.pitch_tolerance).abs() <= 1e-4 + 1e-9,
                    || {
                        format!(
                            "{ctx} {c}: UNJ tolerance {} vs unified {}",
                            j.pitch_tolerance, k.pitch_tolerance
                        )
                    },
                );
            }
        }
    }
    eprintln!("unj: {} checks", r.finish("unj"));
}

#[test]
fn unj_beyond_the_tables() {
    let mut r = Report::default();
    let mut points = 0;
    let mut refused = 0;
    // The whole accepted range: above 0 up to 1000 in and above 0 up to 1000 threads per inch.
    for series in [
        unified::Series::Unc,
        unified::Series::Unef,
        unified::Series::Uns,
    ] {
        for &n in &[
            0.01, 1.0, 4.0, 8.0, 13.0, 20.0, 32.0, 64.0, 80.0, 200.0, 370.0, 1000.0,
        ] {
            for d in log_grid(0.001, unj::MAX_DIAMETER_IN, 100) {
                let (Ok(a), Ok(b)) = (
                    unj::limits(d, n, series, unj::Class::A3, unj::Options::default()),
                    unj::limits(d, n, series, unj::Class::B3, unj::Options::default()),
                ) else {
                    refused += 1;
                    continue;
                };
                points += 2;
                let ctx = format!("unj::limits({d}, {n}, {series:?})");
                unj_checks(&mut r, &ctx, &a);
                unj_checks(&mut r, &ctx, &b);
                fits(&mut r, &ctx, &a.limits, &b.limits);
                if let Ok(a2) = unj::limits(
                    d * (1.0 + 1e-9),
                    n,
                    series,
                    unj::Class::A3,
                    unj::Options::default(),
                ) {
                    no_jump(&mut r, &ctx, &a.limits, &a2.limits, 1.0 / n);
                }
            }
        }
    }
    eprintln!("unj grid points: {points}, refused {refused}");
    assert!(refused > 0);
    r.finish("unj beyond the tables");
}

// ---------------------------------------------------------------------------------------------------------------
// Tap drills
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn tap_drills_every_thread_and_class() {
    let mut r = Report::default();
    let mut drills = 0;
    for s in tap_drills::Series::ALL {
        for t in s.threads() {
            let ctx = format!("{} {}", s.name(), t.designation());
            let (dia, pt) = match t.of() {
                tap_drills::Of::Metric(m) => (m.diameter(), m.pitch()),
                tap_drills::Of::Unified(u) => (u.diameter_in(), u.tpi()),
                tap_drills::Of::Pipe(p) => (p.size().inches(), p.tpi()),
            };
            r.check(tap_drills::find(s, dia, pt) == Ok(t), || {
                format!("{ctx}: find")
            });
            r.check(tap_drills::Thread::new(s, t.of()) == Some(t), || {
                format!("{ctx}: new")
            });
            let b = t.basic().unwrap();
            for c in t.classes() {
                let ds = t.drills(c).unwrap();
                r.check(!ds.is_empty(), || format!("{ctx} {c}: no drill"));
                for w in ds.windows(2) {
                    r.check(w[0].diameter < w[1].diameter, || {
                        format!("{ctx} {c}: drills not smallest first")
                    });
                }
                for d in &ds {
                    drills += 1;
                    let cc = format!("{ctx} {c} drill {}", d.diameter);
                    // A tap drill is smaller than the thread's major diameter and leaves some thread.
                    r.check(d.diameter > 0.0 && d.diameter < b.major, || {
                        format!("{cc}: not below the major {}", b.major)
                    });
                    if let Some(pc) = d.percent_of_thread {
                        r.check(pc > 0 && pc <= 100, || {
                            format!("{cc}: percent of thread {pc}")
                        });
                    }
                    if let (Some(o), Some(h)) = (d.probable_oversize, d.probable_hole) {
                        r.check(o > 0.0 && h > d.diameter, || {
                            format!("{cc}: oversize {o} hole {h}")
                        });
                    }
                    // Millimetres and inches of one value agree within half a unit of the fourth place.
                    let mm = match d.unit {
                        tap_drills::Unit::Inch => d.diameter * 25.4,
                        tap_drills::Unit::Millimetre => d.diameter,
                    };
                    r.check((d.diameter_mm - mm).abs() <= 5e-5 + 1e-12, || {
                        format!("{cc}: {} mm vs {mm}", d.diameter_mm)
                    });
                    if let (Some(h), Some(hm)) = (d.probable_hole, d.probable_hole_mm) {
                        r.check((hm - h * 25.4).abs() <= 5e-5 + 1e-12, || {
                            format!("{cc}: hole {hm} mm vs {h} in")
                        });
                    }
                }
            }
        }
    }
    eprintln!(
        "tap drills: {drills} drills, {} checks",
        r.finish("tap drills")
    );
}

#[test]
fn tap_drill_free_functions() {
    let mut r = Report::default();
    let mut points = 0;
    // iso_metric_drill: D - P', P' the pitch, rounded to 0.1 mm from 0.5 mm up (ISO 2306 clause 3): the drill
    // is below the diameter, within 0.05 mm of D - P, and moves with the diameter one for one.
    for ph in (20..=800).step_by(5) {
        let p = f64::from(ph) / 100.0;
        let mut last: Option<(f64, f64)> = None;
        for dh in (100..=60000).step_by(7) {
            let d = f64::from(dh) / 100.0;
            let Ok(x) = tap_drills::iso_metric_drill(d, p) else {
                continue;
            };
            points += 1;
            let ctx = format!("iso_metric_drill({d}, {p})");
            r.check(x > 0.0 && x < d, || format!("{ctx} = {x}"));
            r.check((x - (d - p)).abs() <= 0.05 + 1e-9, || {
                format!("{ctx} = {x}, not within 0.05 of D - P")
            });
            if let Some((d0, x0)) = last {
                r.check(((x - x0) - (d - d0)).abs() < 1e-9, || {
                    format!("{ctx}: {x0} at {d0} -> {x}")
                });
            }
            last = Some((d, x));
        }
    }
    // percent_of_thread: (D - hole) / (1.299038 P), so it falls as the hole grows and is 100 at D - 1.299038 P.
    for &p in &[0.0125, 0.05, 0.1, 0.25, 1.0, 2.5] {
        for &major in &[0.1, 0.5, 2.0, 10.0, 100.0] {
            let full = major - tap_drills::FULL_THREAD * p;
            if full > 0.0 {
                let v = tap_drills::percent_of_thread(major, full, p).unwrap();
                r.check((v - 100.0).abs() < 1e-6, || {
                    format!("percent_of_thread({major}, {full}, {p}) = {v}")
                });
            }
            let mut last = f64::INFINITY;
            for i in 1..200 {
                let hole = major * f64::from(i) / 200.0;
                let Ok(v) = tap_drills::percent_of_thread(major, hole, p) else {
                    continue;
                };
                points += 1;
                r.check(
                    v.is_finite() && v > 0.0 && v <= 100.0 + 1e-9 && v < last,
                    || format!("percent_of_thread({major}, {hole}, {p}) = {v} after {last}"),
                );
                last = v;
            }
        }
    }
    // probable_oversize and probable_hole: a larger drill never has a smaller oversize (the handbook's table of
    // oversizes rises with the drill), and the hole is the drill plus the oversize.
    let mut last: Option<(f64, f64)> = None;
    for i in 1..=12000 {
        let drill = f64::from(i) / 10000.0;
        let o = tap_drills::probable_oversize(drill).unwrap();
        let h = tap_drills::probable_hole(drill).unwrap();
        points += 1;
        match (o, h) {
            (Some(o), Some(h)) => {
                r.check(o > 0.0 && (h - (drill + o)).abs() <= 5e-5 + 1e-12, || {
                    format!("probable_hole({drill}) = {h}, oversize {o}")
                });
                if let Some((d0, o0)) = last {
                    r.check(o >= o0, || {
                        format!("probable_oversize: {o0} at {d0} > {o} at {drill}")
                    });
                }
                last = Some((drill, o));
            }
            // None above the table's last step and below the smallest drill of the handbook's tables (L2).
            (None, None) => r.check(drill > 1.0625 || drill < 0.0465, || {
                format!("probable_oversize({drill}) is None")
            }),
            _ => r.check(false, || {
                format!("probable_hole and probable_oversize disagree at {drill}")
            }),
        }
    }
    r.check(
        tap_drills::probable_oversize(0.0465).unwrap().is_some(),
        || "probable_oversize(0.0465) is None".to_string(),
    );
    // The review's calls (L1, L2): a pitch below a hundredth is no pitch of 0, and absurd magnitudes are refused.
    for p in [1e-10, 5e-10] {
        let got = tap_drills::iso_metric_drill(10.0, p);
        r.check(got.is_err(), || {
            format!("iso_metric_drill(10, {p}) is {got:?}")
        });
    }
    for (major, hole, p) in [(10.0, 1e-9, 1.5), (10.0, 9.0, 1e-9), (1e-12, 5e-13, 1e-6)] {
        let got = tap_drills::percent_of_thread(major, hole, p);
        r.check(got.is_err(), || {
            format!("percent_of_thread({major}, {hole}, {p}) is {got:?}")
        });
    }
    r.check(tap_drills::probable_oversize(1e-9) == Ok(None), || {
        "probable_oversize(1e-9) is not None".to_string()
    });
    eprintln!("tap drill free function points: {points}");
    r.finish("tap drill free functions");
}

/// Every ISO 2306 drill is the rule's drill for its thread, and every handbook drill's percentage is the
/// percentage of thread its diameter leaves (to a whole number, half up) unless the cell is kept as printed.
#[test]
fn tap_drills_follow_their_rules() {
    let mut r = Report::default();
    for s in tap_drills::Series::ALL {
        for t in s.threads() {
            let b = t.basic().unwrap();
            for c in t.classes() {
                for d in t.drills(c).unwrap() {
                    let ctx = format!("{} {} {c} drill {}", s.name(), t.designation(), d.diameter);
                    if let tap_drills::Of::Metric(m) = t.of() {
                        let rule = tap_drills::iso_metric_drill(m.diameter(), m.pitch()).unwrap();
                        r.check(d.diameter == rule || !d.kept_as_printed.is_empty(), || {
                            format!("{ctx}: rule gives {rule}")
                        });
                    }
                    if let (Some(pc), tap_drills::Unit::Inch) = (d.percent_of_thread, d.unit) {
                        let v =
                            tap_drills::percent_of_thread(b.major, d.diameter, b.pitch).unwrap();
                        let kept = d
                            .kept_as_printed
                            .iter()
                            .any(|k| k.quantity == tap_drills::Quantity::PercentOfThread);
                        r.check(kept || (v + 0.5).floor() as i64 == pc, || {
                            format!("{ctx}: percent {pc}, rule {v}")
                        });
                    }
                }
            }
        }
    }
    r.finish("tap drill rules");
}

// ---------------------------------------------------------------------------------------------------------------
// Knuckle, Pg, square: sizes without classes
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn knuckle_pg_square_sizes() {
    let mut r = Report::default();
    let ks = knuckle::all_threads();
    sorted_unique(
        &mut r,
        "knuckle",
        &ks.iter().map(|t| t.diameter()).collect::<Vec<_>>(),
    );
    for t in ks {
        let ctx = t.designation();
        r.check(knuckle::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        r.check(
            knuckle::find(t.diameter_mm(), f64::from(t.tpi())) == Ok(t),
            || format!("{ctx}: find"),
        );
        let b = t.basic().unwrap();
        // DIN 405: d > D2 = d2 > D1 > d3, D4 > d; pitch 25.4 / n.
        r.check(
            b.major_diameter_internal > b.major
                && b.major > b.pitch_diameter
                && b.pitch_diameter > b.minor_diameter_internal
                && b.minor_diameter_internal > b.root_diameter_external
                && b.root_diameter_external > 0.0,
            || format!("{ctx}: basic {b:?}"),
        );
        r.check((b.pitch - 25.4 / f64::from(b.tpi)).abs() < 1e-12, || {
            format!("{ctx}: pitch")
        });
    }
    let ps = pg::Series::Pg.threads();
    sorted_unique(
        &mut r,
        "Pg",
        &ps.iter().map(|t| t.number_tenths()).collect::<Vec<_>>(),
    );
    sorted_unique(
        &mut r,
        "Pg diameters",
        &ps.iter().map(|t| t.diameter_tenths()).collect::<Vec<_>>(),
    );
    for t in ps {
        let ctx = t.designation();
        r.check(pg::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        r.check(
            pg::find(t.diameter_mm(), f64::from(t.tpi())) == Ok(t),
            || format!("{ctx}: find"),
        );
        let b = t.basic().unwrap();
        r.check(
            b.major > b.pitch_diameter
                && b.pitch_diameter > b.minor_diameter
                && b.minor_diameter > 0.0,
            || format!("{ctx}: basic {b:?}"),
        );
        // The depth is 0.477 P to 0.01 mm, d2 = d - H1, d1 = d - 2 H1, the drill d1 to 0.1 mm (DIN 40430 as read).
        r.check(
            (b.thread_depth - 0.477 * b.pitch).abs() <= 0.005 + 1e-9,
            || format!("{ctx}: depth {b:?}"),
        );
        r.check(
            (b.pitch_diameter - (b.major - b.thread_depth)).abs() < 1e-9
                && (b.minor_diameter - (b.major - 2.0 * b.thread_depth)).abs() < 1e-9,
            || format!("{ctx}: basic {b:?}"),
        );
        r.check(
            (b.tap_drill - b.minor_diameter).abs() <= 0.05 + 1e-9,
            || format!("{ctx}: drill {b:?}"),
        );
    }
    let ss = square::Series::Square.threads();
    sorted_unique(
        &mut r,
        "square",
        &ss.iter().map(|t| t.diameter()).collect::<Vec<_>>(),
    );
    for t in ss {
        let ctx = t.designation();
        r.check(square::Thread::from_designation(&ctx) == Ok(t), || {
            format!("{ctx}: from_designation")
        });
        r.check(square::find(t.diameter_mm(), t.pitch_mm()) == Ok(t), || {
            format!("{ctx}: find")
        });
        // The pitch is one of ISO 2902's pitches for the diameter (the middle one of its plan line).
        let line = trapezoidal::plan_line(t.diameter()).unwrap();
        r.check(line.pitches().contains(&t.pitch()), || {
            format!("{ctx}: pitch not on the plan line")
        });
        r.check(t.pitch_mm() < t.diameter_mm() / 2.0, || {
            format!("{ctx}: pitch {}", t.pitch_mm())
        });
    }
    r.finish("knuckle, pg, square");
}

// ---------------------------------------------------------------------------------------------------------------
// Names across the crate
// ---------------------------------------------------------------------------------------------------------------

/// No two threads of the crate share a designation, family against family: each family's designation carries
/// its symbol (UNC, UNJC, M, MJ, Tr, ACME, BSW, NH, NPT, STI, Rd, Pg, Sq, ...). The tap drill tables are left
/// out: they hold the threads of the metric, unified and pipe families under those families' own designations.
#[test]
fn designations_are_unique_across_the_crate() {
    let mut all: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut add = |family: &'static str, names: Vec<String>| {
        for n in names {
            all.entry(n.to_ascii_uppercase()).or_default().push(family);
        }
    };
    add(
        "unified",
        unified::all_threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "unj",
        unj::all_threads().iter().map(|t| t.designation()).collect(),
    );
    add(
        "metric",
        metric::all_threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "trapezoidal",
        trapezoidal::Series::Tr
            .threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "acme",
        acme::all_threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "buttress",
        buttress::all_threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "whitworth",
        whitworth::all_threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "hose",
        hose::all_threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "pipe",
        pipe::all_threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "sti",
        sti::all_threads().iter().map(|t| t.designation()).collect(),
    );
    add(
        "knuckle",
        knuckle::all_threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "pg",
        pg::Series::Pg
            .threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    add(
        "square",
        square::Series::Square
            .threads()
            .iter()
            .map(|t| t.designation())
            .collect(),
    );
    let twice: Vec<String> = all
        .iter()
        .filter(|(_, f)| f.len() > 1)
        .map(|(n, f)| format!("{n}: {f:?}"))
        .collect();
    assert!(twice.is_empty(), "designations shared: {twice:#?}");
    eprintln!("designations: {}", all.len());
}

/// Growth of TD2 and Td2 with the pitch at one diameter: T = 90 P^0.4 d^0.1 to its R40 step rises with P
/// (ISO 965-1 clause 8). The standard breaks it on two rows it prints one R40 step below the formula, committee
/// values (45 to 90 mm at P 5 and 2.8 to 5.6 mm at P 0.5, `iso965::PITCH_STEP_OFFSETS`), so a pitch just below
/// those (from the rule) has a wider tolerance than the printed row; and the 180 to 355 mm row at P 3, one step
/// above, is wider than the rule's just above it. Those pairs are left out; every other neighbour rises.
#[test]
fn metric_tolerance_grows_with_pitch() {
    let mut r = Report::default();
    let offsets: Vec<(u32, u32, u16)> = metric::iso965::PITCH_STEP_OFFSETS
        .iter()
        .filter_map(|o| o.range.map(|(a, b)| (a, b, o.pitch)))
        .collect();
    let committee = |d: f64, p: f64| {
        offsets.iter().any(|&(a, b, q)| {
            d * 100.0 > f64::from(a)
                && d * 100.0 <= f64::from(b)
                && (p * 100.0 - f64::from(q)).abs() < 1e-6
        })
    };
    // Every 0.13 mm of diameter up to 11.2 mm, where the ranges of ISO 965 are narrow, and every 3.89 mm above
    // (thinned from 0.97 mm everywhere to keep the file quick in a debug build; every range gets points).
    for dd in (100..1120).step_by(13).chain((1120..=35500).step_by(389)) {
        let d = f64::from(dd) / 100.0;
        for c in metric::Class::RECOMMENDED {
            let mut last: Option<(f64, f64)> = None;
            for h in (20..=800).step_by(5) {
                let p = f64::from(h) / 100.0;
                let Ok(l) = metric::limits(metric::Profile::M, d, p, c) else {
                    continue;
                };
                if let Some((p0, t0)) = last {
                    if !committee(d, p) && !committee(d, p0) {
                        r.check(l.pitch_tolerance >= t0, || {
                            format!(
                                "M{d} {c}: TD2 {t0} at P {p0} > {} at P {p}",
                                l.pitch_tolerance
                            )
                        });
                    }
                }
                last = Some((p, l.pitch_tolerance));
            }
        }
    }
    r.finish("metric growth with pitch");
}

/// Growth of the Whitworth tolerance: T = 0.002 D^(1/3) + 0.003 D^(1/2) + 0.005 p^(1/2) rises with D at one pitch
/// and with p at one diameter, and the class factors 2/3, 1, 3/2 keep the fits in order.
#[test]
fn whitworth_tolerance_grows() {
    let mut r = Report::default();
    for fit in whitworth::Fit::ALL {
        for &n in &[2.5, 4.0, 8.0, 12.0, 20.0, 40.0] {
            let mut last: Option<(f64, f64)> = None;
            for d in log_grid(0.1, 50.0, 400) {
                let Ok(t) = whitworth::pitch_tolerance(d, n, fit) else {
                    continue;
                };
                if let Some((d0, t0)) = last {
                    r.check(t >= t0, || {
                        format!("{fit} {n} tpi: {t0} at {d0} > {t} at {d}")
                    });
                }
                last = Some((d, t));
            }
        }
        for &d in &[0.25, 1.0, 4.0] {
            let mut last: Option<(f64, f64)> = None;
            for e in (8..=800).rev() {
                let n = f64::from(e) / 8.0;
                let Ok(t) = whitworth::pitch_tolerance(d, n, fit) else {
                    continue;
                };
                if let Some((n0, t0)) = last {
                    r.check(t >= t0, || {
                        format!("{fit} {d} in: {t0} at {n0} tpi > {t} at {n} tpi")
                    });
                }
                last = Some((n, t));
            }
        }
    }
    r.finish("whitworth growth");
}

/// Growth of the buttress tolerances with the diameter range at one pitch and with the pitch in one range:
/// table XIV.3's diameter and pitch increments both rise, and tables XIV.2 and XIV.4 are its 2/3 and 3/2.
#[test]
fn buttress_tolerance_grows() {
    let mut r = Report::default();
    for c in buttress::Class::ALL {
        for tpi in buttress::Tpi::ALL {
            let mut last: Option<(f64, f64)> = None;
            for d in log_grid(0.5, 24.0, 300) {
                let Ok(t) = buttress::tolerances(d, tpi.value(), c) else {
                    continue;
                };
                if let Some((d0, t0)) = last {
                    r.check(t.pitch_diameter >= t0, || {
                        format!(
                            "class {c} {} tpi: {t0} at {d0} > {} at {d}",
                            tpi.value(),
                            t.pitch_diameter
                        )
                    });
                }
                last = Some((d, t.pitch_diameter));
            }
        }
        for d in log_grid(0.5, 24.0, 60) {
            let mut last: Option<(f64, f64)> = None;
            // Tpi::ALL runs from the finest pitch (20) to the coarsest (1).
            for tpi in buttress::Tpi::ALL {
                let Ok(t) = buttress::tolerances(d, tpi.value(), c) else {
                    continue;
                };
                if let Some((n0, t0)) = last {
                    r.check(t.pitch_diameter >= t0, || {
                        format!(
                            "class {c} {d} in: {t0} at {n0} tpi > {} at {} tpi",
                            t.pitch_diameter,
                            tpi.value()
                        )
                    });
                }
                last = Some((tpi.value(), t.pitch_diameter));
            }
        }
    }
    r.finish("buttress growth");
}

/// Millimetres and inches of one value agree within half a unit of the last written place: every inch limit of
/// the inch families against its `to_mm_as_written`, written to four places of a millimetre.
#[test]
fn inch_limits_in_millimetres() {
    let mut r = Report::default();
    let mut each = |ctx: String, l: &Limits| {
        let mm = l.to_mm_as_written().unwrap();
        for ((name, i), (_, m)) in l.named().into_iter().zip(mm.named()) {
            match (i, m) {
                (Some(i), Some(m)) => {
                    r.check((m - i * 25.4).abs() <= 5e-5 + 1e-9, || {
                        format!("{ctx}: {name} {i} in is written {m} mm")
                    });
                }
                (None, None) => {}
                _ => r.check(false, || format!("{ctx}: {name} given in one unit only")),
            }
        }
    };
    for t in unified::all_threads() {
        for c in t.classes() {
            each(format!("{t} {c}"), &t.limits(c).unwrap().limits);
        }
    }
    for t in unj::all_threads() {
        for c in t.classes() {
            each(format!("{t} {c}"), &t.limits(c).unwrap().limits);
        }
    }
    for t in acme::all_threads() {
        for c in t.classes() {
            for side in [Side::External, Side::Internal] {
                each(
                    format!("{t} {c} {side}"),
                    &t.limits(c, side).unwrap().limits,
                );
            }
        }
    }
    for t in whitworth::all_threads()
        .into_iter()
        .filter(|t| t.series() != whitworth::Series::Ba)
    {
        for c in t.classes() {
            each(format!("{t} {c}"), &t.limits_by_rule(c).unwrap().limits);
        }
    }
    for t in hose::all_threads() {
        for c in t.classes() {
            each(format!("{t} {c}"), &t.limits(c).unwrap().limits);
        }
    }
    r.finish("inch limits in millimetres");
}

/// Every ISO 2306 drill of tables 1 and 2 lies in the minor diameter zone of class 6H of its thread (where ISO
/// 965 gives the thread a 6H class: not M1 to M1.2). ISO 2306 gives one drill for the thread's classes and prints
/// their minor diameter limits beside it; D - P' with P' the pitch to 0.1 mm stays inside 6H's D1 to D1 + TD1(6).
#[test]
fn iso_drills_lie_in_the_6h_minor_zone() {
    let mut r = Report::default();
    let six = metric::Class::from_name("6H").unwrap();
    for s in [
        tap_drills::Series::MetricCoarse,
        tap_drills::Series::MetricFine,
    ] {
        for t in s.threads() {
            let tap_drills::Of::Metric(m) = t.of() else {
                continue;
            };
            let Ok(l) = m.limits(six) else { continue };
            for d in t.drills(tap_drills::Class::Iso).unwrap() {
                let (lo, hi) = (l.limits.minor_min.unwrap(), l.limits.minor_max.unwrap());
                r.check(lo <= d.diameter && d.diameter <= hi, || {
                    format!(
                        "{}: drill {} outside 6H minor {lo} to {hi}",
                        t.designation(),
                        d.diameter
                    )
                });
            }
        }
    }
    r.finish("ISO drills in 6H");
}

/// Names of series and classes give the same series and class back, in every family.
#[test]
fn names_of_series_and_classes() {
    let mut r = Report::default();
    macro_rules! back {
        ($ty:path, $all:expr) => {
            for x in $all {
                r.check(<$ty>::from_name(&x.name()) == Some(x), || {
                    format!("{}: {} does not name itself", stringify!($ty), x.name())
                });
            }
        };
    }
    back!(unified::Series, unified::Series::ALL);
    back!(unified::Class, unified::Class::ALL);
    back!(unj::Series, unj::Series::ALL);
    back!(unj::Class, unj::Class::ALL);
    back!(metric::Series, metric::Series::ALL);
    back!(metric::Class, metric::Class::ALL);
    back!(trapezoidal::Series, trapezoidal::Series::ALL);
    back!(trapezoidal::Class, trapezoidal::Class::ALL);
    back!(acme::Series, acme::Series::ALL);
    back!(acme::Class, acme::Class::ALL);
    back!(buttress::Series, buttress::Series::ALL);
    back!(buttress::Class, buttress::Class::ALL);
    back!(whitworth::Series, whitworth::Series::ALL);
    back!(whitworth::Fit, whitworth::Fit::ALL);
    // A Whitworth class's name is its fit's (as the limits file writes it); the side is asked for apart, and the
    // Display form writes both.
    for x in whitworth::Class::ALL {
        r.check(
            whitworth::Class::from_name_and_side(x.name(), x.side()) == Some(x),
            || format!("whitworth::Class: {x}"),
        );
        r.check(
            whitworth::Class::from_name(&x.to_string()) == Some(x),
            || format!("whitworth::Class: {x} does not name itself"),
        );
    }
    back!(hose::Series, hose::Series::ALL);
    back!(hose::Class, hose::Class::ALL);
    back!(pipe::Series, pipe::Series::ALL);
    back!(pipe::Class, pipe::Class::ALL);
    back!(sti::Series, sti::Series::ALL);
    back!(sti::Class, sti::Class::ALL);
    back!(tap_drills::Series, tap_drills::Series::ALL);
    back!(tap_drills::Class, tap_drills::Class::ALL);
    back!(knuckle::Series, knuckle::Series::ALL);
    back!(pg::Series, pg::Series::ALL);
    back!(square::Series, square::Series::ALL);
    // A class's side is the side of the limits it gives (checked on the threads above) and of its name's letter.
    for c in metric::Class::ALL {
        let upper = c.name().chars().any(|ch| ch.is_ascii_uppercase());
        r.check(upper == (c.side() == Side::Internal), || {
            format!("metric {c}: side {:?}", c.side())
        });
    }
    r.finish("names");
}

/// The buttress thin-wall root limit (0.72542 p from the pitch diameter limit) is closer to the pitch diameter
/// than the adequate-wall one (0.80803 p): it narrows the root zones and changes nothing else (note to figure
/// XIV.1). The pitch diameter tolerance and the allowance of a class are the same on both sides of the thread.
#[test]
fn buttress_walls_and_sides() {
    let mut r = Report::default();
    for t in buttress::all_threads() {
        for c in t.classes() {
            let ctx = format!("{t} {c}");
            let (e, i) = (
                t.limits(c, Side::External).unwrap(),
                t.limits(c, Side::Internal).unwrap(),
            );
            r.check(e.tolerances == i.tolerances, || {
                format!("{ctx}: the sides have different tolerances")
            });
            let (et, it) = (
                t.limits_with(c, Side::External, buttress::Wall::ThinTubing)
                    .unwrap(),
                t.limits_with(c, Side::Internal, buttress::Wall::ThinTubing)
                    .unwrap(),
            );
            r.check(
                et.limits.minor_min.unwrap() >= e.limits.minor_min.unwrap(),
                || format!("{ctx}: thin wall external minor"),
            );
            r.check(
                it.limits.major_max.unwrap() <= i.limits.major_max.unwrap(),
                || format!("{ctx}: thin wall internal major"),
            );
            let same = |a: &Limits, b: &Limits, skip: &str| {
                a.named()
                    .into_iter()
                    .zip(b.named())
                    .all(|((n, x), (_, y))| n == skip || x == y)
            };
            r.check(
                same(&et.limits, &e.limits, "minor_min")
                    && same(&it.limits, &i.limits, "major_max"),
                || format!("{ctx}: thin wall changes another limit"),
            );
            limits_sound(&mut r, &ctx, &et.limits);
            limits_sound(&mut r, &ctx, &it.limits);
        }
    }
    // Acme: one pitch diameter tolerance for both members of a class (table XII.9).
    for t in acme::all_threads() {
        for c in t.classes() {
            let (e, i) = (
                t.limits(c, Side::External).unwrap(),
                t.limits(c, Side::Internal).unwrap(),
            );
            r.check(e.pitch_tolerance == i.pitch_tolerance, || {
                format!(
                    "{t} {c}: external {} internal {}",
                    e.pitch_tolerance, i.pitch_tolerance
                )
            });
        }
    }
    r.finish("buttress walls, acme sides");
}

/// The front door gives every class of every catalogue thread as a thread, in the unit of its standard and in
/// millimetres; a taper pipe thread has a taper tolerance instead.
#[test]
fn catalogue_every_thread_and_class() {
    let mut r = Report::default();
    let mut classes = 0;
    for t in crate::threads::catalogue::all() {
        for c in t.classes() {
            let ctx = format!("{t} {}", c.name());
            match t.limits(c) {
                Ok(l) => {
                    classes += 1;
                    limits_sound(&mut r, &ctx, &l.limits);
                    limits_sound(&mut r, &format!("{ctx} (mm)"), &l.limits_mm);
                }
                Err(e) => r.check(t.taper(c).is_ok(), || format!("{ctx}: {e}")),
            }
        }
    }
    eprintln!("catalogue: {classes} thread classes");
    r.finish("catalogue");
}

/// How much the file covers (printed with `--nocapture`).
#[test]
fn coverage_counts() {
    let mut threads = 0;
    let mut classes = 0;
    let mut add = |t: usize, c: usize| {
        threads += t;
        classes += c;
    };
    let u = unified::all_threads();
    add(u.len(), u.iter().map(|t| t.classes().len()).sum());
    let m = metric::all_threads();
    add(m.len(), m.iter().map(|t| t.classes().len()).sum());
    let j = unj::all_threads();
    add(j.len(), j.iter().map(|t| t.classes().len()).sum());
    let tr = trapezoidal::Series::Tr.threads();
    add(
        tr.len(),
        tr.iter()
            .map(|t| t.classes().iter().filter(|&&c| t.limits(c).is_ok()).count())
            .sum(),
    );
    let a = acme::all_threads();
    add(a.len(), a.iter().map(|t| 2 * t.classes().len()).sum());
    let b = buttress::all_threads();
    add(b.len(), b.iter().map(|t| 2 * t.classes().len()).sum());
    let w = whitworth::all_threads();
    add(
        w.len(),
        w.iter()
            .filter(|t| t.series() != whitworth::Series::Ba)
            .count()
            * whitworth::Class::ALL.len(),
    );
    let h = hose::all_threads();
    add(h.len(), h.iter().map(|t| t.classes().len()).sum());
    let p = pipe::all_threads();
    add(p.len(), p.iter().map(|t| t.classes().len()).sum());
    let s = sti::all_threads();
    add(s.len(), s.iter().map(|t| t.classes().len()).sum());
    let td: usize = tap_drills::Series::ALL
        .iter()
        .map(|s| s.threads().len())
        .sum();
    add(
        td,
        tap_drills::Series::ALL
            .iter()
            .flat_map(|s| s.threads())
            .map(|t| t.classes().len())
            .sum(),
    );
    add(
        knuckle::all_threads().len()
            + pg::Series::Pg.threads().len()
            + square::Series::Square.threads().len(),
        0,
    );
    eprintln!("threads {threads}, thread classes and sides {classes}");
    assert!(threads > 0 && classes > 0);
}
