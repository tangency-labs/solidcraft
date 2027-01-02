//! Fillets and chamfers where a curved wall runs out into a flat face in a knife edge (#851).
use crate::services::tess::EvaluateMesh as _;
use crate::*;
use cad_geom::det::DetMath;
use solidcore_record::Vec3;
use solidcraft_geom::MeshGeom;
use std::f64::consts::PI;

const R_WALL: f64 = 21.0;
const HEIGHT: f64 = 10.0;
/// x of the knife edge: the arc wall's far end.
const TIP_X: f64 = 62.0 + 1.0 / 6.0;

/// A 41⅙ × 21 plate plus the corner a circle of radius 21 leaves, extruded 10 mm: the arc wall
/// meets the front face square and runs out into the back face (y = 0) in a knife edge at (TIP_X, 0).
fn part() -> Body {
    let x0 = TIP_X - R_WALL;
    let plate = box_solid(Vec3::new(0.0, -R_WALL, 0.0), Vec3::new(x0, 0.0, HEIGHT)).unwrap();
    let corner = box_solid(Vec3::new(x0, -R_WALL, 0.0), Vec3::new(TIP_X, 0.0, HEIGHT)).unwrap();
    let disc = cylinder(Vec3::new(TIP_X, -R_WALL, 0.0), Vec3::Z, R_WALL, HEIGHT).unwrap();
    let corner = boolean(&corner, &disc, BoolOp::Cut).unwrap().unwrap();
    boolean(&plate, &corner, BoolOp::Union).unwrap().unwrap()
}

/// Area a ball of radius `r` takes off the cusp: the quadrilateral tip–wall-contact–wall-centre–
/// ball-centre-contact, less the wall's sector and the ball's.
fn removed_area(r: f64) -> f64 {
    let beta = ((R_WALL - r) / (R_WALL + r)).det_acos();
    let o = (TIP_X - (4.0 * R_WALL * r).sqrt(), -r);
    let c = (TIP_X, -R_WALL);
    let tip = (TIP_X, 0.0);
    let t1 = (o.0, 0.0);
    // Shoelace over t1 → tip → c → o.
    let pts = [t1, tip, c, o];
    let quad: f64 = (0..4).map(|i| pts[i].0 * pts[(i + 1) % 4].1 - pts[(i + 1) % 4].0 * pts[i].1).sum::<f64>().abs() / 2.0;
    quad - 0.5 * R_WALL * R_WALL * beta - 0.5 * r * r * (PI - beta)
}

fn knife() -> Vec3 {
    Vec3::new(TIP_X, 0.0, HEIGHT / 2.0)
}

/// The same part with the corner joined first: its faces come in another order, so the plane
/// and the wall swap sides at the knife edge.
fn part_other_order() -> Body {
    let x0 = TIP_X - R_WALL;
    let plate = box_solid(Vec3::new(0.0, -R_WALL, 0.0), Vec3::new(x0, 0.0, HEIGHT)).unwrap();
    let corner = box_solid(Vec3::new(x0, -R_WALL, 0.0), Vec3::new(TIP_X, 0.0, HEIGHT)).unwrap();
    let disc = cylinder(Vec3::new(TIP_X, -R_WALL, 0.0), Vec3::Z, R_WALL, HEIGHT).unwrap();
    let both = boolean(&corner, &plate, BoolOp::Union).unwrap().unwrap();
    boolean(&both, &disc, BoolOp::Cut).unwrap().unwrap()
}

/// The same solid as one box less the wall's cylinder: the plane comes before the wall in the
/// shell, so the plane is side 1 at the knife edge.
fn part_cut_from_a_box() -> Body {
    let slab = box_solid(Vec3::new(0.0, -R_WALL, 0.0), Vec3::new(TIP_X, 0.0, HEIGHT)).unwrap();
    let disc = cylinder(Vec3::new(TIP_X, -R_WALL, 0.0), Vec3::Z, R_WALL, HEIGHT).unwrap();
    boolean(&slab, &disc, BoolOp::Cut).unwrap().unwrap()
}

#[test]
fn fillet_the_knife_edge() {
    let bodies: [(&str, Body, f64); 3] = [("plate first", part()), ("corner first", part_other_order()), ("cut from a box", part_cut_from_a_box())]
        .map(|(name, body)| {
            let before = measure(&body).unwrap().volume;
            (name, body, before)
        });
    let jobs: Vec<(usize, f64)> = (0..bodies.len()).flat_map(|bi| [0.5_f64, 2.0, 5.0].into_iter().map(move |r| (bi, r))).collect();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let bodies = &bodies;
                let jobs = &jobs;
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(bi, r)) = jobs.get(idx) else { break };
                            let (name, body, before) = &bodies[bi];
                            let rounded = fillet(body, &[knife()], r).unwrap_or_else(|e| panic!("{name} r={r}: {e}"));
                            assert!(rounded.validity().is_empty(), "{name} r={r}: {:?}", rounded.validity());
                            assert_eq!(rounded.face_count(), body.face_count() + 1, "{name} r={r}: one blend face");
                            let v = measure(&rounded).unwrap().volume;
                            let expected = before - HEIGHT * removed_area(r);
                            assert!((v - expected).abs() < 1e-3 * expected.abs(), "{name} r={r}: volume {v}, expected {expected}");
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

/// A ball that does not fit between the faces, and sizes at the ends of the range, are refused
/// or blended; they never panic or give an invalid solid.
#[test]
fn knife_edge_sizes_never_panic() {
    let body = part();
    for r in [1e-5, 1e-3, 10.0, 21.0, 40.0, 1e3, 1e6 - 1.0] {
        for round in [true, false] {
            let made = if round { fillet(&body, &[knife()], r) } else { chamfer(&body, &[knife()], r) };
            if let Ok(b) = made {
                assert!(b.validity().is_empty(), "r={r}: {:?}", b.validity());
            }
        }
    }
}

/// Mirrored parts reverse the edge and its faces' use of it: the blend is the same.
#[test]
fn knife_edge_blends_the_same_in_a_mirror() {
    let body = part();
    let reference = measure(&fillet(&body, &[knife()], 2.0).unwrap()).unwrap().volume;
    let mirror = |axis: usize| {
        let mut m = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        m[axis][axis] = -1.0;
        m
    };
    for (axis, at) in [(0, Vec3::new(-TIP_X, 0.0, 5.0)), (1, Vec3::new(TIP_X, 0.0, 5.0)), (2, Vec3::new(TIP_X, 0.0, -5.0))] {
        let mirrored = transform_matrix(&body, mirror(axis)).unwrap();
        let v = measure(&fillet(&mirrored, &[at], 2.0).unwrap()).unwrap().volume;
        assert!((v - reference).abs() < 1e-6, "mirror {axis}: volume {v}, expected {reference}");
    }
}

/// A point on the arc's top edge (half way round the wall).
fn arc_top() -> Vec3 {
    let (s, c) = (std::f64::consts::FRAC_PI_4.det_sin(), std::f64::consts::FRAC_PI_4.det_cos());
    Vec3::new(TIP_X - R_WALL * c, -R_WALL + R_WALL * s, HEIGHT)
}

/// Volume the arc's top edge takes off, by integrating the corner of the blend over the wall's
/// angle: the part of the sweep above the back face (y = 0) is not material. Rounds: the corner
/// between the wall and the top, less the ball's quarter disc; chamfers: its triangle.
fn arc_top_removed(size: f64, round: bool) -> f64 {
    let n = 2000;
    let step = size / f64::from(n);
    let mut total = 0.0;
    for i in 0..n {
        let rho = R_WALL + (f64::from(i) + 0.5) * step;
        for j in 0..n {
            let z = HEIGHT - size + (f64::from(j) + 0.5) * step;
            let inside = if round {
                (rho - (R_WALL + size)).det_powi(2) + (z - (HEIGHT - size)).det_powi(2) >= size * size
            } else {
                (rho - R_WALL) + (HEIGHT - z) <= size
            };
            if inside {
                total += rho * (R_WALL / rho).det_asin() * step * step;
            }
        }
    }
    total
}

/// Volume through the display planner (the mesh the app draws): closed and exact where the
/// legacy mesher behind `measure` can leak at a zero-angle corner like the one at the tip.
pub(crate) fn planned_volume(b: &Body) -> f64 {
    let mesh = b.mesh_plan(&crate::MeshTolerance::chord(2e-4)).unwrap().evaluate_mesh();
    let key = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    let mut uses: std::collections::HashMap<([u64; 3], [u64; 3]), i32> = std::collections::HashMap::new();
    for t in &mesh.triangles {
        let [a, b, c] = mesh.tri(t).unwrap();
        for (p, q) in [(a, b), (b, c), (c, a)] {
            *uses.entry((key(p), key(q))).or_default() += 1;
            *uses.entry((key(q), key(p))).or_default() -= 1;
        }
    }
    assert!(uses.values().all(|n| *n == 0), "the mesh has cracks");
    mesh.measure().volume
}

/// The arc's top edge runs out tangent to the back face at the knife edge's top: the blend is cut
/// by that face along a curve that touches the wall's contact at the tip.
#[test]
fn fillet_and_chamfer_the_arc_top_edge() {
    let parts: [(&str, Body, f64); 3] = std::thread::scope(|scope| {
        let h1 = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || {
                let b = part_other_order();
                let v = planned_volume(&b);
                ("corner first", b, v)
            })
            .unwrap();
        let h2 = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || {
                let b = part_cut_from_a_box();
                let v = planned_volume(&b);
                ("cut from a box", b, v)
            })
            .unwrap();
        let b0 = part();
        let v0 = planned_volume(&b0);
        [("plate first", b0, v0), h1.join().unwrap(), h2.join().unwrap()]
    });
    let mut jobs: Vec<(usize, f64, bool)> = Vec::with_capacity(24);
    for pi in 0..parts.len() {
        for r in [0.5_f64, 2.0, 4.0, 8.0] {
            for round in [true, false] {
                jobs.push((pi, r, round));
            }
        }
    }
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let ji = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(pi, r, round)) = jobs.get(ji) else { break };
                            let (name, ref body, before) = parts[pi];
                            let what = if round { "fillet" } else { "chamfer" };
                            let made = if round { fillet(body, &[arc_top()], r) } else { chamfer(body, &[arc_top()], r) };
                            let made = made.unwrap_or_else(|e| panic!("{name} {what} r={r}: {e}"));
                            assert!(made.validity().is_empty(), "{name} {what} r={r}: {:?}", made.validity());
                            assert_eq!(made.face_count(), body.face_count() + 1, "{name} {what} r={r}: one blend face");
                            let removed = before - planned_volume(&made);
                            let expected = arc_top_removed(r, round);
                            assert!(
                                (removed - expected).abs() < 0.01 * expected + 0.01,
                                "{name} {what} r={r}: removed {removed}, expected {expected}"
                            );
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

/// Mirrored parts take the edge the other way round and the tip at the other end of the chain.
#[test]
fn the_arc_top_edge_blends_the_same_in_a_mirror() {
    let body = part();
    let mirror = |axis: usize| {
        let mut m = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        m[axis][axis] = -1.0;
        m
    };
    let at = arc_top();
    let (reference, vols) = std::thread::scope(|scope| {
        let body = &body;
        let h_ref =
            std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, move || planned_volume(&fillet(body, &[at], 2.0).unwrap())).unwrap();
        let handles: Vec<_> = [(0usize, Vec3::new(-at.x, at.y, at.z)), (1, Vec3::new(at.x, -at.y, at.z)), (2, Vec3::new(at.x, at.y, -at.z))]
            .into_iter()
            .map(|(axis, p)| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let mirrored = transform_matrix(body, mirror(axis)).unwrap();
                        (axis, planned_volume(&fillet(&mirrored, &[p], 2.0).unwrap_or_else(|e| panic!("mirror {axis}: {e}"))))
                    })
                    .unwrap()
            })
            .collect();
        (h_ref.join().unwrap(), handles.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>())
    });
    for (axis, v) in vols {
        assert!((v - reference).abs() < 1e-4 * reference, "mirror {axis}: volume {v}, expected {reference}");
    }
}

/// Sizes from tiny to larger than the wall: blended, or refused, never a panic or a broken solid.
#[test]
fn arc_top_edge_sizes_never_panic() {
    let body = part();
    let jobs: Vec<(f64, bool)> = [1e-5, 1e-3, 6.0, 10.0, 21.0, 40.0, 1e3].into_iter().flat_map(|r| [(r, true), (r, false)]).collect();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let body = &body;
                let jobs = &jobs;
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(r, round)) = jobs.get(idx) else { break };
                            let made = if round { fillet(body, &[arc_top()], r) } else { chamfer(body, &[arc_top()], r) };
                            if let Ok(b) = made {
                                assert!(b.validity().is_empty(), "r={r}: {:?}", b.validity());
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

fn tf() -> Vec3 {
    Vec3::new(20.0, -R_WALL, HEIGHT)
}
fn fl() -> Vec3 {
    Vec3::new(0.0, -R_WALL, HEIGHT / 2.0)
}
fn fu() -> Vec3 {
    Vec3::new(TIP_X - R_WALL, -R_WALL, HEIGHT / 2.0)
}

/// Volume two blends take off together: each alone, less the corner both would take.
fn removed_together(body: &Body, picks: &[Vec3], r: f64, overlap: f64) -> f64 {
    let before = planned_volume(body);
    picks.iter().map(|p| before - planned_volume(&fillet(body, &[*p], r).unwrap())).sum::<f64>() - overlap
}

/// The front's top edge and its left upright meet at a box corner; the edge's far end runs into
/// the curved wall. In either order, and picked together, the rounds end in each other where
/// they meet: the body is the one both would make (the two corner regions overlap by the
/// volume integrated over the box corner).
#[test]
fn fillet_the_top_front_edge_and_the_front_left_upright() {
    let body = part();
    let (before, r) = (planned_volume(&body), 2.0);
    // Compute first, second, and together concurrently — reusing `first` and `second` for both
    // `want` and the sequential second-step fillets instead of building each single-edge fillet twice.
    let (first, second, together) = std::thread::scope(|scope| {
        let h1 = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, || fillet(&body, &[tf()], r).unwrap()).unwrap();
        let h2 = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, || fillet(&body, &[fl()], r).unwrap()).unwrap();
        let together = fillet(&body, &[tf(), fl()], r);
        (h1.join().unwrap(), h2.join().unwrap(), together)
    });
    let (v_first, v_second, seq1, seq2) = std::thread::scope(|scope| {
        let h_v1 = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, || planned_volume(&first)).unwrap();
        let h_v2 = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, || planned_volume(&second)).unwrap();
        let h_s1 = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, || fillet(&first, &[fl()], r)).unwrap();
        let seq2 = fillet(&second, &[tf()], r);
        (h_v1.join().unwrap(), h_v2.join().unwrap(), h_s1.join().unwrap(), seq2)
    });
    let want = (before - v_first) + (before - v_second) - 0.766_957;
    let check = |name: &str, made: Result<Body>| {
        let made = made.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(made.validity().is_empty(), "{name}: {:?}", made.validity());
        let removed = before - planned_volume(&made);
        assert!((removed - want).abs() < 0.02, "{name}: removed {removed}, expected {want}");
        made.face_count()
    };
    let faces = std::thread::scope(|scope| {
        let h1 = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, || check("top front, then the upright", seq1)).unwrap();
        let h2 = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, || check("upright, then the top front", seq2)).unwrap();
        let f3 = check("together", together);
        [h1.join().unwrap(), h2.join().unwrap(), f3]
    });
    assert!(faces.iter().all(|f| *f == faces[0]), "face counts {faces:?}");
}

/// The front's top edge and the front upright at the arc meet at the wall: the round of the one
/// ends in the other. Either way round and picked together, the body is the one both make: each
/// alone, less the corner both would take.
#[test]
fn fillet_the_top_front_edge_and_the_front_upright_at_the_arc() {
    let body = part();
    let (before, r) = (planned_volume(&body), 2.0);
    let want = removed_together(&body, &[tf(), fu()], r, 0.699_134);
    let check = |name: &str, made: Result<Body>| {
        let made = made.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(made.validity().is_empty(), "{name}: {:?}", made.validity());
        let removed = before - planned_volume(&made);
        assert!((removed - want).abs() < 0.02, "{name}: removed {removed}, expected {want}");
    };
    let first = fillet(&body, &[tf()], r).unwrap();
    check("top front, then the upright", fillet(&first, &[fu()], r));
    check("together", fillet(&body, &[tf(), fu()], r));
    check("together, the other way", fillet(&body, &[fu(), tf()], r));
}

/// A blend of the edge nearest `p` (round or flat), size `r`.
fn blend_one_edge(body: &Body, p: Vec3, r: f64, round: bool) -> Result<Body> {
    if round { fillet(body, &[p], r) } else { chamfer(body, &[p], r) }
}

/// The arc's top edge and the front's top edge meet at the wall, where the wall's edge with the
/// front stays sharp: the blend of each ends in the other. Either way round, picked together or
/// one after the other, the body is each alone less the corner the two take together (volumes
/// integrated over the swept corners).
#[test]
fn blend_the_arc_top_edge_and_the_top_front_edge() {
    let body = part();
    let before = planned_volume(&body);
    let specs = [("fillet", true, 0.759), ("chamfer", false, 2.69)];
    let singles: Vec<(Body, Body, Result<Body>, Result<Body>)> = std::thread::scope(|scope| {
        let body = &body;
        let handles: Vec<_> = specs
            .into_iter()
            .map(|(_, round, _)| {
                let ha = std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || blend_one_edge(body, arc_top(), 2.0, round).unwrap())
                    .unwrap();
                let ht = std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || blend_one_edge(body, tf(), 2.0, round).unwrap())
                    .unwrap();
                let hb1 = std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || if round { fillet(body, &[tf(), arc_top()], 2.0) } else { chamfer(body, &[tf(), arc_top()], 2.0) })
                    .unwrap();
                let hb2 = std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || if round { fillet(body, &[arc_top(), tf()], 2.0) } else { chamfer(body, &[arc_top(), tf()], 2.0) })
                    .unwrap();
                (ha, ht, hb1, hb2)
            })
            .collect();
        handles.into_iter().map(|(ha, ht, hb1, hb2)| (ha.join().unwrap(), ht.join().unwrap(), hb1.join().unwrap(), hb2.join().unwrap())).collect()
    });
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for ((name, round, overlap), (a, t, both1, both2)) in specs.into_iter().zip(&singles) {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let want = (before - planned_volume(t)) + (before - planned_volume(a)) - overlap;
                        let (a_then_t, t_then_a) = std::thread::scope(|s2| {
                            let h1 = std::thread::Builder::new()
                                .stack_size(16 * 1024 * 1024)
                                .spawn_scoped(s2, move || blend_one_edge(a, tf(), 2.0, round))
                                .unwrap();
                            let h2 = std::thread::Builder::new()
                                .stack_size(16 * 1024 * 1024)
                                .spawn_scoped(s2, move || blend_one_edge(t, arc_top(), 2.0, round))
                                .unwrap();
                            (h1.join().unwrap(), h2.join().unwrap())
                        });
                        let check_body = |how: &str, made: &Result<Body>| {
                            let made = made.as_ref().unwrap_or_else(|e| panic!("{name} {how}: {e}"));
                            assert!(made.validity().is_empty(), "{name} {how}: {:?}", made.validity());
                            let removed = before - planned_volume(made);
                            assert!((removed - want).abs() < 0.06, "{name} {how}: removed {removed}, expected {want}");
                        };
                        check_body("arc, then the front", &a_then_t);
                        check_body("front, then the arc", &t_then_a);
                        check_body("together", both1);
                        check_body("together, the other way", both2);
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The arc's top edge and the front upright at the arc meet at the same corner, with the front's
/// top edge sharp: again the body is each alone less the corner both take.
#[test]
fn fillet_the_arc_top_edge_and_the_front_upright_at_the_arc() {
    let body = part();
    let (before, r) = (planned_volume(&body), 2.0);
    let alone = |p: Vec3| before - planned_volume(&fillet(&body, &[p], r).unwrap());
    let want = alone(arc_top()) + alone(fu()) - 0.682_379;
    let check = |how: &str, made: Result<Body>| {
        let made = made.unwrap_or_else(|e| panic!("{how}: {e}"));
        assert!(made.validity().is_empty(), "{how}: {:?}", made.validity());
        let removed = before - planned_volume(&made);
        assert!((removed - want).abs() < 0.06, "{how}: removed {removed}, expected {want}");
    };
    // (The upright first, then the arc as a feature of its own, is not supported yet: the arc's
    // blend would run on over the upright's round, past the crease where the two meet.)
    let a = fillet(&body, &[arc_top()], r).unwrap();
    check("arc, then the upright", fillet(&a, &[fu()], r));
    check("together", fillet(&body, &[arc_top(), fu()], r));
    check("together, the other way", fillet(&body, &[fu(), arc_top()], r));
}

/// The three edges at the arc's front corner (the front's top edge, the arc's top edge and the
/// front upright at the arc) end in a sphere of the rounds' radius. The volume is the three
/// rounds, each cut where the ball that touches the three faces ends it, and the corner beyond
/// those cuts less the ball's part of it (integrated over the swept corners and the sphere's
/// wedge).
#[test]
fn fillet_the_three_edges_at_the_arcs_front_corner() {
    let body = part();
    let before = planned_volume(&body);
    let want = 67.05;
    std::thread::scope(|scope| {
        let body = &body;
        let handles: Vec<_> =
            [("as picked", [tf(), arc_top(), fu()]), ("another order", [fu(), tf(), arc_top()]), ("a third", [arc_top(), fu(), tf()])]
                .into_iter()
                .map(|(name, picks)| {
                    std::thread::Builder::new()
                        .stack_size(16 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            let made = fillet(body, &picks, 2.0).unwrap_or_else(|e| panic!("{name}: {e}"));
                            assert!(made.validity().is_empty(), "{name}: {:?}", made.validity());
                            // The body's six faces, the three rounds and the sphere's patch.
                            assert_eq!(made.face_count(), 10, "{name}");
                            let removed = before - planned_volume(&made);
                            assert!((removed - want).abs() < 0.12, "{name}: removed {removed}, expected {want}");
                        })
                        .unwrap()
                })
                .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #1263: check the unfilleted input separately from the three-edge result.
/// The circular wall's tessellation differs from its analytic volume by at most
/// its arc length times the chord tolerance times the height.
#[test]
fn unfilleted_knife_edge_input_has_a_closed_display_plan() {
    let want = HEIGHT * ((TIP_X - R_WALL) * R_WALL + R_WALL * R_WALL * (1.0 - PI / 4.0));
    for (name, body) in [("plate first", part()), ("corner first", part_other_order()), ("cut from a box", part_cut_from_a_box())] {
        let volume = planned_volume(&body);
        let tolerance = 0.5 * PI * R_WALL * 2e-4 * HEIGHT;
        assert!((volume - want).abs() < tolerance, "{name}: volume {volume}, expected {want}");
    }
}

/// Sizes at the ends of the range at a ball vertex: rounded or refused, never a panic.
#[test]
fn rounds_ending_in_a_sphere_of_any_size_never_panic() {
    let body = part();
    let radii = [1e-5, 1e-3, 5.0, 9.0, 10.0, 21.0, 1e3];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(radii.len());
    std::thread::scope(|scope| {
        let body = &body;
        let radii = &radii;
        let next = &next;
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if i >= radii.len() {
                                break;
                            }
                            let r = radii[i];
                            if let Ok(b) = fillet(body, &[tf(), arc_top(), fu()], r) {
                                assert!(b.validity().is_empty(), "r={r}: {:?}", b.validity());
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

/// The front's top edge rounded r 2, then the edge between that round and the arc wall (the
/// middle of the arc top edge's tangent chain) at the round's own radius: the ball sits on the
/// round's axis, fixed, and the plane square to the edge at its top end misses that centre, so
/// no round ends there. solidcore refuses it as a collapsed offset (`NoRoomReason::
/// OffsetCollapses`, solidcore#2431), naming 2 less its fit margin; the refusal says why.
#[test]
fn a_ball_as_wide_as_the_round_it_rolls_on_is_refused_saying_why() {
    let rounded = fillet(&part(), &[tf()], 2.0).unwrap();
    let middle = Vec3::new(41.17486688363082, -20.41321806796856, 9.415188112149071);
    let why = match fillet(&rounded, &[middle], 2.0) {
        Err(KernelError::TooLarge(why)) => why,
        other => panic!("{:?}", other.map(|b| b.face_count())),
    };
    assert!(why.contains("the ball is as wide as a face it rolls on, so its centre stays put and the round cannot end at the edge's end"), "{why}");
    // 2 less solidcore's fit margin, to three digits, as a radius solidcore built the round at.
    assert!(why.contains("it builds at a radius of "), "{why}");
    let largest = crate::named_fit(&why).unwrap_or_else(|| panic!("{why}"));
    assert!(largest < 2.0 && largest > 1.9, "{why}");
}

/// A round of radius 1000 on the three edges at the arc's front corner: no corner geometry is
/// found where they meet ("Unable to Compute Geometry"), which solidcore refuses as too large,
/// naming no size, so a fillet with `fit: reduce` searches for a radius that builds rather than
/// failing (it builds at 2, 5 and 9 and fails from 10).
#[test]
fn a_corner_failure_of_a_huge_round_is_too_large_and_a_reduced_one_builds() {
    let body = part();
    let picks = [tf(), arc_top(), fu()];
    let (e, reduced) = std::thread::scope(|scope| {
        let h_huge = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, || fillet(&body, &picks, 1000.0).map(|b| b.face_count()).unwrap_err())
            .unwrap();
        let reduced = fillet_max_each(&body, &picks, 1000.0, FilletTurn::Mitre, None).unwrap().unwrap_or_else(|| panic!("nothing builds"));
        (h_huge.join().unwrap(), reduced)
    });
    let KernelError::TooLarge(why) = &e else { panic!("{e:?}") };
    assert!(why.contains("no corner where its rounds meet could be built at this size"), "{why}");
    assert!(crate::named_fit(why).is_none(), "{why}");
    let (radii, made) = reduced;
    assert!(radii.iter().all(|r| *r > 2.0 && *r < 10.0), "{radii:?}");
    assert!(made.validity().is_empty(), "{:?}", made.validity());
}

/// #10843: the slab 40 x 3 x 10 ending in a drum of radius 4 about (40, 1.5), its front top edge
/// rounded. Past 3 the round's top rail leaves the strip 3 wide. At 5.5 the corner's edge where
/// the round meets the drum's side face is not computed (`SmFilletEdge::CalcFilletIntSideFace`),
/// which was refused naming no size, while 3.5, 5 and 5.9 name one. The app's fillet now names a radius
/// for each, after the refusal's own words, and that radius builds, as the app keeps it. On the old
/// code 5.5 names no size.
#[test]
fn a_round_whose_corner_edge_misses_the_drum_names_a_radius_that_builds() {
    let slab = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 3.0, 10.0)).unwrap();
    let drum = cylinder(Vec3::new(40.0, 1.5, 0.0), Vec3::Z, 4.0, 10.0).unwrap();
    let body = boolean(&slab, &drum, BoolOp::Union).unwrap().unwrap();
    let edge = [Vec3::new(10.0, 0.0, 10.0)];
    let rounded = |r: f64| crate::fillet_removing(&body, &edge, r, crate::FilletTurn::Mitre).map(|(b, _)| b);
    for r in [3.5, 5.0, 5.5, 5.9] {
        let e = rounded(r).map(|b| b.face_count()).unwrap_err();
        let KernelError::TooLarge(why) = &e else { panic!("r {r}: {e:?}") };
        let fit = crate::named_fit(why).unwrap_or_else(|| panic!("r {r}: names no size: {why}"));
        assert!(fit > 2.9 && fit <= 3.0, "r {r}: {why}");
        let made = rounded(fit).unwrap_or_else(|e| panic!("r {r}: {fit} does not build: {e:?}"));
        assert!(made.validity().is_empty(), "r {r}: {:?}", made.validity());
    }
}
