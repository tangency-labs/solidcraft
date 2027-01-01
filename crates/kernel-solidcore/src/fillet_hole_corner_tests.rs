//! Rounds picked together with a window corner whose floor has a hole coming up under the round.

use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

use crate::{
    Body, BoolOp, FilletTurn,
    build::{box_solid, cylinder, extrude},
    fillet, fillet_removing, measure,
    ops::boolean,
};

/// A plate 200 x 20 x 120 with a window through its 20 (x 40 to 170, z 25 to 100), and a 6.8 mm
/// hole coming up from below through the window's floor, its axis 5.54 from the floor's left
/// corner, where a round of 16 lies over it.
fn plate_with_hole_by_a_corner() -> Body {
    let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(200.0, 20.0, 120.0)).unwrap();
    let window = box_solid(Vec3::new(40.0, -1.0, 25.0), Vec3::new(170.0, 21.0, 100.0)).unwrap();
    let framed = boolean(&plate, &window, BoolOp::Cut).unwrap().unwrap();
    let bore = cylinder(Vec3::new(45.54, 10.0, -1.0), Vec3::Z, 3.4, 27.0).unwrap();
    boolean(&framed, &bore, BoolOp::Cut).unwrap().unwrap()
}

/// The same plate and hole with the window's left side leaning inward from (40, 25) to (60, 100),
/// so the corner over the hole at (40, 25) is acute (~75 deg).
fn plate_with_hole_by_an_acute_corner() -> Body {
    let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(200.0, 20.0, 120.0)).unwrap();
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let outline = [Vec2::new(40.0, 25.0), Vec2::new(170.0, 25.0), Vec2::new(170.0, 100.0), Vec2::new(60.0, 100.0)];
    let window = extrude(&xz, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], -21.0, 1.0).unwrap().pop().unwrap();
    let framed = boolean(&plate, &window, BoolOp::Cut).unwrap().unwrap();
    let bore = cylinder(Vec3::new(45.54, 10.0, -1.0), Vec3::Z, 3.4, 27.0).unwrap();
    boolean(&framed, &bore, BoolOp::Cut).unwrap().unwrap()
}

/// SMLib refuses every round picked with that corner ("trim_leaks": the floor under the round has
/// an opening), though the corner alone builds (carried on past its floor) and so does each other
/// corner alone. Picked together, the window's floor corners, and its four corners, build as each
/// does alone: the corner by the hole adds what it adds alone, and each other corner a whole
/// round, 16^2 (1 - pi/4) over the plate's 20.
#[test]
fn rounds_picked_with_a_corner_over_a_hole_build_as_each_alone() {
    let body = plate_with_hole_by_a_corner();
    let r = 16.0;
    let by_hole = Vec3::new(40.0, 5.0, 25.0);
    let before = measure(&body).unwrap().volume;
    let others = [Vec3::new(170.0, 5.0, 25.0), Vec3::new(40.0, 5.0, 100.0), Vec3::new(170.0, 5.0, 100.0)];
    let (hole_corner, results) = std::thread::scope(|scope| {
        let body = &body;
        let h_alone = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, move || {
                let (alone, gone) = fillet_removing(body, &[by_hole], r, FilletTurn::Mitre).unwrap();
                assert!(gone.is_empty());
                measure(&alone).unwrap().volume - before
            })
            .unwrap();
        let handles: Vec<_> = [(1usize, 1.0_f64), (3, 3.0)]
            .into_iter()
            .map(|(n, rounds)| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let mut picks = vec![by_hole];
                        picks.extend(others.iter().take(n));
                        let (raw_err, (out, gone)) = std::thread::scope(|inner| {
                            let h_raw =
                                std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(inner, || fillet(body, &picks, r).is_err()).unwrap();
                            let rem = fillet_removing(body, &picks, r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("{n}: {e}"));
                            (h_raw.join().unwrap(), rem)
                        });
                        assert!(raw_err, "{n}: SMLib refuses them together");
                        assert!(gone.is_empty(), "{n}: {gone:?}");
                        assert!(out.validity().is_empty(), "{n}: {:?}", out.validity());
                        let m = measure(&out).unwrap();
                        (n, rounds, m)
                    })
                    .unwrap()
            })
            .collect();
        let hole_corner = h_alone.join().unwrap();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        (hole_corner, results)
    });
    let whole = (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 20.0;
    // the hole carries on up through the round: less than a whole round
    assert!(hole_corner > 0.5 * whole && hole_corner < whole - 1.0, "{hole_corner} of {whole}");
    for (n, rounds, m) in results {
        let added = m.volume - before;
        let expected = hole_corner + whole * rounds;
        assert!(m.shells == 1 && (expected - added).abs() < 1e-6 * m.volume, "{n}: added {added}, expected {expected}");
    }
}

/// Cancelling the watch or stop token during a lone-rounds retry propagates a cancellation error
/// instead of returning SMLib's original geometry refusal (with its failure code), while an
/// ordinary retry failure still returns the original refusal.
#[test]
fn cancelled_retry_returns_cancelled_not_original_refusal() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CancelAt {
        polls: AtomicUsize,
        limit: usize,
    }
    impl crate::watch::Watch for CancelAt {
        fn cancelled(&self) -> bool {
            self.polls.fetch_add(1, Ordering::Relaxed) >= self.limit
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }

    let body = plate_with_hole_by_a_corner();
    let r = 16.0;
    let picks = [Vec3::new(40.0, 5.0, 25.0), Vec3::new(170.0, 5.0, 25.0)];

    // Count watch polls across a full retry so we can cancel mid-retry and during the final step.
    let counter = Arc::new(CancelAt { polls: AtomicUsize::new(0), limit: usize::MAX });
    crate::watch::watching(counter.clone(), || fillet_removing(&body, &picks, r, FilletTurn::Mitre)).expect("uncancelled retry builds");
    let total = counter.polls.load(Ordering::Relaxed);
    assert!(total >= 2, "expected watch polls during retry, got {total}");

    let limits = [0, total / 2, total - 1];
    std::thread::scope(|scope| {
        let body = &body;
        let picks = &picks;
        let mut handles = Vec::new();
        for limit in limits {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        crate::failure::clear();
                        let watch = Arc::new(CancelAt { polls: AtomicUsize::new(0), limit });
                        let err = crate::watch::watching(watch, || fillet_removing(body, picks, r, FilletTurn::Mitre))
                            .expect_err("cancelled retry must return an error");
                        assert!(err.to_string().contains("cancelled"), "limit={limit}: {err}");
                        assert!(
                            crate::failure::code_for(&err).is_none(),
                            "limit={limit}: unexpected failure code {:?}",
                            crate::failure::code_for(&err)
                        );
                    })
                    .unwrap(),
            );
        }
        handles.push(
            std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn_scoped(scope, move || {
                    // A stopped SMLib stop token also surfaces cancellation rather than a geometry refusal.
                    crate::failure::clear();
                    let stop = solidcraft_smlib::stop::Stop::new();
                    stop.stop();
                    let err = stop.within(|| fillet_removing(body, picks, r, FilletTurn::Mitre)).expect_err("stopped call must fail");
                    assert!(err.to_string().contains("cancelled"), "stop: {err}");
                    assert!(crate::failure::code_for(&err).is_none(), "stop: unexpected failure code {:?}", crate::failure::code_for(&err));
                })
                .unwrap(),
        );
        // Ordinary failure without cancellation still keeps SMLib's refusal (80 mm exceeds the 75 mm window height).
        let err = fillet_removing(body, picks, 80.0, FilletTurn::Mitre).expect_err("oversized fillet must fail");
        assert!(!err.to_string().contains("cancelled"), "ordinary refusal should not look cancelled: {err}");
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The corner over the hole picked together with a far outer edge of the plate builds cleanly
/// (the convex outer edge rounds first, then the corner over the hole through the carried-face
/// fallback), with a net volume change equal to the corner's own plus that outer edge's round alone.
#[test]
fn corner_over_hole_with_far_outer_edge_builds_as_each_alone() {
    let body = plate_with_hole_by_a_corner();
    let r = 16.0;
    let by_hole = Vec3::new(40.0, 5.0, 25.0);
    let far_outer = Vec3::new(200.0, 10.0, 120.0);
    let before = measure(&body).unwrap().volume;

    let (hole_alone, gone) = fillet_removing(&body, &[by_hole], r, FilletTurn::Mitre).unwrap();
    assert!(gone.is_empty());
    let hole_delta = measure(&hole_alone).unwrap().volume - before;

    let (outer_alone, gone) = fillet_removing(&body, &[far_outer], r, FilletTurn::Mitre).unwrap();
    assert!(gone.is_empty());
    let outer_delta = measure(&outer_alone).unwrap().volume - before;
    let whole = (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 20.0;
    assert!((outer_delta + whole).abs() < 1e-6 * before, "outer_delta {outer_delta}, expected -{whole}");

    let picks = [by_hole, far_outer];
    assert!(fillet(&body, &picks, r).is_err(), "SMLib refuses them together");
    let (out, gone) = fillet_removing(&body, &picks, r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("far outer: {e}"));
    assert!(gone.is_empty(), "far outer: {gone:?}");
    assert!(out.validity().is_empty(), "far outer: {:?}", out.validity());
    let m = measure(&out).unwrap();
    let added = m.volume - before;
    let expected = hole_delta + outer_delta;
    assert!(m.shells == 1 && (expected - added).abs() < 1e-6 * m.volume, "far outer: added {added}, expected {expected}");
}

/// A leaning-side window (acute corner over the hole) picked together with another corner builds
/// cleanly with an added volume equal to the sum of what each corner adds alone.
#[test]
fn acute_corner_over_hole_picked_with_another_corner_builds_as_each_alone() {
    let body = plate_with_hole_by_an_acute_corner();
    let r = 16.0;
    let by_hole = Vec3::new(40.0, 5.0, 25.0);
    let other = Vec3::new(170.0, 5.0, 25.0);
    let before = measure(&body).unwrap().volume;

    let (hole_alone, gone) = fillet_removing(&body, &[by_hole], r, FilletTurn::Mitre).unwrap();
    assert!(gone.is_empty());
    assert!(hole_alone.validity().is_empty(), "acute alone: {:?}", hole_alone.validity());
    let hole_delta = measure(&hole_alone).unwrap().volume - before;
    let theta = cad_geom::det::atan2(75.0, 20.0);
    let acute_whole = (1.0 / cad_geom::det::tan(theta / 2.0) - (std::f64::consts::PI - theta) / 2.0) * r * r * 20.0;
    assert!(hole_delta > 0.5 * acute_whole && hole_delta < acute_whole - 1.0, "acute: {hole_delta} of {acute_whole}");

    let (other_alone, gone) = fillet_removing(&body, &[other], r, FilletTurn::Mitre).unwrap();
    assert!(gone.is_empty());
    assert!(other_alone.validity().is_empty(), "other alone: {:?}", other_alone.validity());
    let other_delta = measure(&other_alone).unwrap().volume - before;

    let picks = [by_hole, other];
    assert!(fillet(&body, &picks, r).is_err(), "SMLib refuses acute corner and other together");
    let (out, gone) = fillet_removing(&body, &picks, r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("acute: {e}"));
    assert!(gone.is_empty(), "acute: {gone:?}");
    assert!(out.validity().is_empty(), "acute: {:?}", out.validity());
    let m = measure(&out).unwrap();
    let added = m.volume - before;
    let expected = hole_delta + other_delta;
    assert!(m.shells == 1 && (expected - added).abs() < 1e-6 * m.volume, "acute: added {added}, expected {expected}");
}

/// #32351: a cone boss is bored first, with the bore's rim 0.000001 to 0.0001 mm inside the circle where the round of the
/// boss's top edge ends. The round is refused at no gap, and it takes off what it takes off the boss without the bore: it
/// ends outside the bore, so the bore removes its own cylinder, 32 mm long, from both.
#[test]
fn a_top_round_ending_just_outside_a_bore_builds_at_every_gap() {
    let top = [Vec3::new(8.76, 11.68, 32.0)];
    let plate = cylinder(Vec3::ZERO, Vec3::Z, 40.0, 8.0).unwrap();
    let section = [[0.0, 0.0], [20.0, 0.0], [14.6, 24.0], [0.0, 24.0]];
    let boss = crate::build::revolve_about_axis(Vec3::new(0.0, 0.0, 8.0), -Vec3::Z, &section).pop().unwrap();
    let whole = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
    let gaps = [1e-6_f64, 5e-6, 1e-5, 2e-5, 3e-5, 4e-5, 5e-5, 1e-4];
    // Compute the reference rounded boss and all 8 bored+filleted gaps in parallel.
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(gaps.len() + 1).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let rounded_vol = std::sync::Mutex::new(None::<f64>);
    let results: Vec<std::sync::Mutex<Option<(usize, f64)>>> = (0..gaps.len()).map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx == 0 {
                                *rounded_vol.lock().unwrap() = Some(measure(&fillet(&whole, &top, 3.0).unwrap()).unwrap().volume);
                            } else if idx <= gaps.len() {
                                let gi = idx - 1;
                                let gap = gaps[gi];
                                let radius = 12.2 - gap;
                                let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, radius, 34.0).unwrap();
                                let bored = boolean(&whole, &bore, BoolOp::Cut).unwrap().unwrap();
                                let out = fillet(&bored, &top, 3.0).unwrap_or_else(|e| panic!("gap {gap}: {e}"));
                                assert!(out.validity().is_empty(), "gap {gap}: {:?}", out.validity());
                                let m = measure(&out).unwrap();
                                *results[gi].lock().unwrap() = Some((m.shells, m.volume));
                            } else {
                                break;
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    let rounded = rounded_vol.into_inner().unwrap().unwrap();
    for (gi, gap) in gaps.into_iter().enumerate() {
        let radius = 12.2 - gap;
        let (shells, volume) = results[gi].lock().unwrap().unwrap();
        let expected = rounded - std::f64::consts::PI * radius * radius * 32.0;
        assert!(shells == 1 && (volume - expected).abs() < 1e-6 * expected, "gap {gap}: {volume} is not {expected}");
    }
}

/// A post with a boss out of its side: the boss's foot is rounded high enough to reach the bands
/// of the rounds on the post's two rims. Each rim's round leaves the post's wall beside the
/// foot's round, where the two surfaces cross at less than a thousandth of a radian. The part is
/// its own mirror image top to bottom, so one rim's round takes away what the other's does, and
/// the two together twice that.
#[test]
fn a_posts_rims_round_beside_the_round_of_a_boss_foot() {
    let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let volume = |b: &Body| measure(b).unwrap().volume;
    let build_footed = |boss: f64, foot: f64| -> (Body, f64) {
        let side = cylinder(Vec3::Z * 10.0, -Vec3::Y, boss, 20.0).unwrap();
        let joined = boolean(&post, &side, BoolOp::Union).unwrap().unwrap();
        let footed = fillet(&joined, &[Vec3::new(0.0, -10.0, 10.0 + boss)], foot).unwrap();
        let vol = volume(&footed);
        (footed, vol)
    };
    let (footed_5, footed_4) = std::thread::scope(|scope| {
        let h = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, || build_footed(4.0, 4.0)).unwrap();
        let f5 = build_footed(5.0, 4.0);
        (f5, h.join().unwrap())
    });
    let bases = [footed_5, footed_4];
    let cases = [(0usize, 5.0_f64, 4.0_f64, 1.5_f64), (0, 5.0, 4.0, 2.3), (1, 4.0, 4.0, 2.8)];
    let (top, bottom) = (Vec3::new(-8.0, 6.0, 20.0), Vec3::new(-8.0, 6.0, 0.0));
    let rim_sets: [&[Vec3]; 3] = [&[top], &[bottom], &[top, bottom]];
    // 3 cases x 3 rim sets = 9 independent rim-fillet jobs (heaviest both-rims jobs first).
    let mut jobs: Vec<(usize, usize)> = Vec::with_capacity(9);
    for rim_idx in [2usize, 0, 1] {
        for case_idx in 0..cases.len() {
            jobs.push((case_idx, rim_idx));
        }
    }
    let results: Vec<std::sync::Mutex<Option<f64>>> = (0..9).map(|_| std::sync::Mutex::new(None)).collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(case_idx, rim_idx)) = jobs.get(j) else { break };
                            let (base_idx, _, _, rim) = cases[case_idx];
                            let (ref footed, base_vol) = bases[base_idx];
                            let taken = base_vol - volume(&fillet(footed, rim_sets[rim_idx], rim).unwrap());
                            *results[case_idx * 3 + rim_idx].lock().unwrap() = Some(taken);
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    for (case_idx, &(_, boss, foot, rim)) in cases.iter().enumerate() {
        let one = results[case_idx * 3].lock().unwrap().unwrap();
        let other = results[case_idx * 3 + 1].lock().unwrap().unwrap();
        let both = results[case_idx * 3 + 2].lock().unwrap().unwrap();
        assert!(one > 0.0 && near(one, other) && near(both, 2.0 * one), "boss {boss}, foot {foot}, rim {rim}: {one}, {other}, {both}");
    }
}
