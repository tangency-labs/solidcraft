//! #1080: fillets and chamfers that would run past the faces beside their edge. A convex blend
//! running over a face's far edge into a pocket or a hole (a cliff) is built as if its faces went
//! on and what it removes is cut from the body, so it never bridges the opening (the owner's
//! blend-overflow decision, 237f0ae74); blends that would cross each other are refused as too
//! large, and the largest size that fits is found by searching ([`crate::fillet_max`],
//! [`crate::chamfer_max`]).

use cad_geom::det::DetMath;
use solidcore_record::Vec3;

use crate::{Body, BoolOp, ChamferSide, KernelError, build::box_solid, ops::boolean};

fn cut(a: &Body, lo: [f64; 3], hi: [f64; 3]) -> Body {
    let t = box_solid(Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2])).unwrap();
    boolean(a, &t, BoolOp::Cut).unwrap().unwrap()
}

/// A 40 × 20 × 20 block with a 10 × 10 pocket, 10 deep, 4 mm in from its top edge at x = 40.
fn pocketed() -> Body {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 20.0, 20.0)).unwrap();
    cut(&b, [26.0, 5.0, 10.0], [36.0, 15.0, 20.0])
}

const EDGE: Vec3 = Vec3 { x: 40.0, y: 10.0, z: 20.0 };

fn too_large(r: crate::Result<Body>) -> String {
    match r {
        Err(KernelError::TooLarge(m)) => m,
        Err(e) => panic!("refused, but not as too large: {e}"),
        Ok(_) => panic!("a blend that runs into another was accepted"),
    }
}

/// The pocketed block's volume: 16000 less the 1000 mm³ pocket.
const POCKETED: f64 = 15000.0;

/// The 6 mm chamfer runs 2 mm past the pocket's rim at x = 36: its triangle
/// (40 − x) + (20 − z) <= 6, area 18 along the 20 mm edge, less its part over the pocket
/// (x in [34, 36], z >= 54 − x: area 2, along the pocket's 10 mm), is cut away: 360 − 20.
#[test]
fn chamfer_into_a_pocket_is_cut_by_it() {
    let p = pocketed();
    let b = crate::chamfer(&p, &[EDGE], 6.0).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    let v = crate::measure(&b).unwrap().volume;
    assert!((v - (POCKETED - 340.0)).abs() < 1e-6, "{v}");
    // Up to the pocket's rim it builds: the triangle along the 20 mm edge.
    for s in [2.0, 4.0] {
        let b = crate::chamfer(&p, &[EDGE], s).unwrap();
        let v = b.volume_at(0.01).unwrap();
        assert!((p.volume_at(0.01).unwrap() - v - 0.5 * s * s * 20.0).abs() < 1e-6, "{s}: {v}");
    }
    // Unequal sides, 6 along the top and 2 down the side: the triangle
    // (40 − x) / 6 + (20 − z) / 2 <= 1, area 6 along 20, less its part over the pocket
    // (x in [34, 36], a triangle 2 by 2/3), along 10: 120 − 20/3. The other way round it stays
    // clear of the pocket: 120.
    let b = crate::chamfer_sides(&p, &[EDGE], 6.0, ChamferSide::Distance(2.0), false).unwrap();
    let v = crate::measure(&b).unwrap().volume;
    assert!((v - (POCKETED - (120.0 - 20.0 / 3.0))).abs() < 1e-6, "{v}");
    let b = crate::chamfer_sides(&p, &[EDGE], 2.0, ChamferSide::Distance(6.0), false).unwrap();
    let v = crate::measure(&b).unwrap().volume;
    assert!((v - (POCKETED - 120.0)).abs() < 1e-6, "{v}");
}

/// R5 runs 1 mm past the pocket's rim: the round's section (1 − π/4)·25 along 20, less its part
/// over the pocket, the square [35, 36] × [15, 20] outside the circle about (35, 15) of radius 5,
/// ∫₀¹ (5 − √(25 − t²)) dt = 5 − (√24 / 2 + (25/2)·asin(1/5)), along 10.
#[test]
fn fillet_into_a_pocket_is_cut_by_it_and_one_that_fits_builds() {
    let p = pocketed();
    let over = 5.0 - (24f64.sqrt() / 2.0 + 12.5 * (0.2f64).det_asin());
    let want = POCKETED - ((1.0 - std::f64::consts::FRAC_PI_4) * 25.0 * 20.0 - over * 10.0);
    let b = crate::fillet(&p, &[EDGE], 5.0).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    let v = crate::measure(&b).unwrap().volume;
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    let b = crate::fillet(&p, &[EDGE], 3.0).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    assert_eq!(b.face_count(), p.face_count() + 1);
}

/// What a chamfer `d` takes off the rim of a ball's pocket of radius `r` centred in a plate's
/// top, `gap` from the plate's side. At the depth `z` the chamfer's cone has the radius `r + d`
/// on the top falling to `r cos(t)` at `r sin(t)`, the chord `d` from the rim round the ball
/// (`t = 2 asin(d / 2r)`), and the ball `sqrt(r² − z²)`: their discs, both cut off at the side,
/// summed over the depth by Simpson's rule.
fn open_pocket_chamfer(r: f64, gap: f64, d: f64) -> f64 {
    let disc = |rho: f64| {
        let past = if rho > gap { rho * rho * (gap / rho).det_acos() - gap * (rho * rho - gap * gap).sqrt() } else { 0.0 };
        std::f64::consts::PI * rho * rho - past
    };
    let (sin, cos) = (2.0 * (d / (2.0 * r)).det_asin()).det_sin_cos();
    let n = 20_000;
    let step = r * sin / f64::from(n);
    (0..=n)
        .map(|i| {
            let weight = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            let z = step * f64::from(i);
            let cone = r + d + (r * cos - r - d) * z / (r * sin);
            weight * step / 3.0 * (disc(cone) - disc((r * r - z * z).sqrt()))
        })
        .sum()
}

/// A plate 60 × 40 × 20 with a ball's pocket in its top, `gap` from each side of it in turn,
/// the rim chamfered at each of `sizes`: every one is a valid solid with as many faces as a
/// chamfer of 1, and takes off the closed form ([`open_pocket_chamfer`]).
fn chamfers_of_open_pockets(configs: &[(f64, f64, &[f64])]) {
    let plate = box_solid(Vec3::new(-30.0, -20.0, 0.0), Vec3::new(30.0, 20.0, 20.0)).unwrap();
    let sides = [(1.0_f64, 0.0_f64), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];
    let mut part_specs: Vec<(f64, f64, f64, f64, &[f64])> = Vec::new();
    for &(r, gap, sizes) in configs {
        for (x, y) in sides {
            part_specs.push((r, gap, x, y, sizes));
        }
    }
    let workers = std::thread::available_parallelism().map_or(2, usize::from).clamp(1, 8);
    let base_slots: Vec<std::sync::Mutex<Option<(Body, Vec<Vec3>, usize, f64)>>> =
        (0..part_specs.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers.min(part_specs.len()))
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(r, gap, x, y, _)) = part_specs.get(i) else { break };
                            let c = Vec3::new(x * (30.0 - gap), y * (20.0 - gap), 20.0);
                            let pocketed = boolean(&plate, &crate::build::sphere(c, r).unwrap(), BoolOp::Cut).unwrap().unwrap();
                            // a pick every 20 degrees takes each of the arcs the rim is split into
                            let rim: Vec<Vec3> = (0..18)
                                .map(|k| {
                                    let (sin, cos) = (f64::from(k) * 20.0 + 7.0).to_radians().det_sin_cos();
                                    c + Vec3::new(r * cos, r * sin, 0.0)
                                })
                                .filter(|p| p.x.abs() < 30.0 && p.y.abs() < 20.0)
                                .collect();
                            let faces = crate::chamfer(&pocketed, &rim, 1.0).unwrap().face_count();
                            let before = crate::measure(&pocketed).unwrap().volume;
                            *base_slots[i].lock().unwrap() = Some((pocketed, rim, faces, before));
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    let bases: Vec<(Body, Vec<Vec3>, usize, f64)> = base_slots.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect();

    let mut jobs: Vec<(usize, f64)> = Vec::new();
    for (pi, &(_, _, _, _, sizes)) in part_specs.iter().enumerate() {
        for &d in sizes {
            jobs.push((pi, d));
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers.min(jobs.len()))
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let ji = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(pi, d)) = jobs.get(ji) else { break };
                            let (r, gap, x, y, _) = part_specs[pi];
                            let (ref pocketed, ref rim, faces, before) = bases[pi];
                            let case = format!("ball {r}, {gap} from the side at ({x}, {y}), chamfer {d}");
                            let b = crate::chamfer(pocketed, rim, d).unwrap_or_else(|e| panic!("{case}: {e}"));
                            assert!(b.validity().is_empty(), "{case}: {:?}", b.validity());
                            let (v, want) = (crate::measure(&b).unwrap().volume, before - open_pocket_chamfer(r, gap, d));
                            assert!((v - want).abs() < 1e-5, "{case}: {v} vs {want}");
                            assert_eq!(b.face_count(), faces, "{case}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #32020: the rim of a ball's pocket that opens through a plate's side, chamfered so wide that
/// the chamfer's edge on the ball no longer reaches the side while the ball still does. The
/// chamfer takes the whole edge between the ball and the side; a thin piece of wall stayed, or
/// one of no thickness, between two flat faces at the side.
#[test]
fn a_chamfer_past_a_ball_pocket_s_opening_leaves_no_wall_in_it() {
    chamfers_of_open_pockets(&[(5.0, 4.0, &[3.1, 3.3, 3.5, 3.8]), (6.0, 4.8, &[4.2]), (10.0, 8.0, &[7.0, 7.5])]);
}

/// A rib 4 mm wide: chamfers of its two top edges meet in the middle of its top face at 2 mm;
/// past that they would cross each other. Neither reaches the far side's face below 4 mm,
/// so only the two blends clash: refused as too large, and the largest that fits is 2 mm.
#[test]
fn chamfers_crossing_each_other_are_refused() {
    let rib = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 4.0, 20.0)).unwrap();
    let edges = [Vec3::new(20.0, 0.0, 20.0), Vec3::new(20.0, 4.0, 20.0)];
    too_large(crate::chamfer(&rib, &edges, 3.0));
    too_large(crate::fillet(&rib, &edges, 3.0));
    assert_eq!(crate::chamfer_max(&rib, &edges, 3.0).unwrap().map(|x| x.0), Some(2.0));
    assert_eq!(crate::fillet_max(&rib, &edges, 3.0, crate::FilletTurn::Mitre).unwrap().map(|x| x.0), Some(2.0));
    // Below half the width both build.
    let b = crate::chamfer(&rib, &edges, 1.5).unwrap();
    assert!((b.volume_at(0.01).unwrap() - (3200.0 - 2.0 * 0.5 * 1.5 * 1.5 * 40.0)).abs() < 1e-6);
    // Two rounds of radius 1.5 along 40: each removes (1 − π/4)·1.5² of section.
    let b = crate::fillet(&rib, &edges, 1.5).unwrap();
    let want = 3200.0 - 2.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 2.25 * 40.0;
    let v = crate::measure(&b).unwrap().volume;
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
}

/// Edges meeting at a corner mitre: their chamfers overlap there and are not refused for it.
#[test]
fn chamfers_meeting_at_a_corner_still_build() {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
    let edges = [Vec3::new(10.0, 0.0, 20.0), Vec3::new(20.0, 10.0, 20.0), Vec3::new(10.0, 20.0, 20.0), Vec3::new(0.0, 10.0, 20.0)];
    // The chamfers leave the 20 x 20 x 15 block under a frustum from 20 x 20 to 10 x 10, 5 high:
    // 6000 + (5/3)(400 + 100 + √(400·100)).
    let v = crate::measure(&crate::chamfer(&b, &edges, 5.0).unwrap()).unwrap().volume;
    let want = 6000.0 + 5.0 / 3.0 * (400.0 + 100.0 + 200.0);
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    // The rounds: (1 − π/4)·25 of section along each edge's 10 mm between the corners, and in each
    // 5 mm corner cube the two cylinders' intersection is kept, ∫₀⁵ (25 − w²) dw = 250/3 of 125.
    let v = crate::measure(&crate::fillet(&b, &edges, 5.0).unwrap()).unwrap().volume;
    let want = 8000.0 - 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 25.0 * 10.0 - 4.0 * (125.0 - 250.0 / 3.0);
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
}

/// A round that cuts through the wall above a closed cavity opens into it. The 40 × 20 × 20
/// block's cavity (x 30 to 38, y 2 to 18, z 10 to 18) has its corner edge 2 mm in from both faces
/// of the top edge at x = 40: in the section the round's centre is at (40 − r, 20 − r), and its arc
/// reaches the corner (38, 18) where (r − 2)² · 2 = r², r = 4 + 2√2 ≈ 6.83.
///
/// R 5 stays clear of it and removes (1 − π/4) r² of section along the 20 mm edge. R 7 passes it:
/// from its centre (33, 13) the cavity's corner is at (5, 5), 0.07 outside the arc, so of the
/// section the round removes, the part x, y <= 5 outside the circle is cavity already, along the
/// cavity's 16 mm: ∫ (5 − √(49 − x²)) dx over [√24, 5] = 5 (5 − √24) − (49/2) (asin(5/7) −
/// asin(√24/7)), the terms x √(49 − x²) / 2 at both ends being equal.
#[test]
fn a_round_through_the_wall_into_a_cavity_opens_into_it() {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 20.0, 20.0)).unwrap();
    let hollow = cut(&b, [30.0, 2.0, 10.0], [38.0, 18.0, 18.0]);
    let root = 24f64.sqrt();
    let over = 5.0 * (5.0 - root) - 24.5 * ((5.0f64 / 7.0).det_asin() - (root / 7.0).det_asin());
    for (r, open) in [(5.0, 0.0), (7.0, over * 16.0)] {
        let f = crate::fillet(&hollow, &[EDGE], r).unwrap();
        assert!(f.validity().is_empty(), "{r}: {:?}", f.validity());
        let want = 16000.0 - 8.0 * 16.0 * 8.0 - ((1.0 - std::f64::consts::FRAC_PI_4) * r * r * 20.0 - open);
        let v = crate::measure(&f).unwrap().volume;
        // well under what the opening gives back at R 7, 0.081 mm³
        assert!((v - want).abs() < 1e-6, "{r}: {v} vs {want}");
    }
}

/// A chamfer that cuts through the wall above the same cavity opens into it. With u and v the
/// distances in from the two faces of the edge, a chamfer of c takes u + v <= c, c² / 2 of section
/// along the 20 mm edge; the cavity (16 mm long) is u, v >= 2 there, its corner edge at u + v = 4.
/// 3 stays clear of it; 6 passes it by the triangle (6 − 4)² / 2 = 2, which was cavity already.
#[test]
fn a_chamfer_through_the_wall_into_a_cavity_opens_into_it() {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 20.0, 20.0)).unwrap();
    let hollow = cut(&b, [30.0, 2.0, 10.0], [38.0, 18.0, 18.0]);
    for (c, open) in [(3.0, 0.0), (6.0, 2.0 * 16.0)] {
        let f = crate::chamfer(&hollow, &[EDGE], c).unwrap();
        assert!(f.validity().is_empty(), "{c}: {:?}", f.validity());
        let want = 16000.0 - 8.0 * 16.0 * 8.0 - (0.5 * c * c * 20.0 - open);
        let v = crate::measure(&f).unwrap().volume;
        assert!((v - want).abs() < 1e-6, "{c}: {v} vs {want}");
    }
}

/// A chamfer at the foot of a ring standing on a plate (major radius 17, minor 3, its centre on
/// the plate's top): the largest that fits is 3 mm, where its line touches the ring at its foot
/// there. Every size above is refused and that one named, past the ring's top (4.243 mm from the
/// edge) as short of it: there it built with another size than the one asked (#31445).
#[test]
fn a_chamfer_past_a_ring_s_top_names_the_one_that_fits() {
    let plate = box_solid(Vec3::new(-35.0, -35.0, -10.0), Vec3::new(35.0, 35.0, 0.0)).unwrap();
    let ring = crate::build::torus(Vec3::ZERO, 17.0, 3.0).unwrap();
    let body = boolean(&plate, &ring, BoolOp::Union).unwrap().unwrap();
    let edge = [Vec3::new(20.0, 0.0, 0.0)];
    let ds = [4.0_f64, 4.3, 5.0, 6.0, 7.0];
    let jobs: Vec<(f64, bool)> = ds.into_iter().flat_map(|d| [(d, false), (d, true)]).collect();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let body = &body;
                let edge = &edge;
                let jobs = &jobs;
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= jobs.len() {
                                break;
                            }
                            let (d, is_max) = jobs[idx];
                            if is_max {
                                assert_eq!(crate::chamfer_max(body, edge, d).unwrap().map(|x| x.0), Some(3.0), "{d}");
                            } else {
                                assert!(crate::chamfer(body, edge, d).is_err(), "{d}");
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
}
