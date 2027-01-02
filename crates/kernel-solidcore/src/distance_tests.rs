//! Bodies whose nearest points lie where two features run nearly side by side: a rod beside a
//! rod, on a plate, in a bore. The gap is far smaller than the radius, so moving the points in
//! turn onto the faces hardly turns them towards the line the bodies face each other along.

use cad_geom::det::DetMath;

use super::*;
use crate::{box_solid, cylinder, display_tolerance, sphere, torus};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The distance between two bodies, on their display meshes and then their exact faces.
fn measured(a: &Body, b: &Body) -> BodyDistance {
    measured_by(a, b, Search::WithCores)
}

fn measured_by(a: &Body, b: &Body, search: Search) -> BodyDistance {
    let (ta, tb) = (display_tolerance(a.size()), display_tolerance(b.size()));
    let (ma, mb) = (a.mesh(&ta).unwrap(), b.mesh(&tb).unwrap());
    let (sa, sb) = (DistanceShape::new(a, &ma, ta.chord), DistanceShape::new(b, &mb, tb.chord));
    let nearest = sa.mesh_closest(&sb, f64::INFINITY).unwrap();
    distance_from_mesh(&sa, &sb, nearest, search).unwrap()
}

/// `a` and `b` are `want` mm apart to `1e-9` of their size, asked in either order, and the points
/// given are that far apart. A gap no wider than the bodies' tolerance may also read as less: a
/// point that far off a face counts as on it, so one body's end cap can reach the other's side.
fn assert_apart(a: &Body, b: &Body, want: f64, what: &str) {
    let tol = 1e-9 * a.size().max(b.size()).max(1.0);
    for (x, y, order) in [(a, b, "a to b"), (b, a, "b to a")] {
        let d = measured(x, y);
        assert!(d.exact, "{what}, {order}: measured on the meshes");
        let contact = want <= a.tolerance().max(b.tolerance()) && d.distance < want;
        assert!(contact || (d.distance - want).abs() <= tol, "{what}, {order}: {} against {want}", d.distance);
        assert!((d.from.dist(d.to) - d.distance).abs() <= tol, "{what}, {order}: the points are {} apart", d.from.dist(d.to));
    }
}

/// Directions a rod lies along: the Z axis, and one square to no axis (a 2-3-6-7 triple).
fn axes() -> [(Vec3, Vec3); 2] {
    [(v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0)), (v(2.0, 3.0, 6.0) * (1.0 / 7.0), v(3.0, -6.0, 2.0) * (1.0 / 7.0))]
}

const GAPS: [f64; 6] = [0.0, 1e-5, 2e-5, 1e-4, 1e-2, 0.5];

/// Two parallel rods of radius `r` a gap apart, the second one's facing side turned to every part
/// of the mesh, at three sizes and far from the origin.
#[test]
fn parallel_rods_are_as_far_apart_as_their_sides() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dirs = [(1.0_f64, 0.0_f64), (0.6, 0.8), (-0.8, 0.6), (0.28, -0.96), (-0.96, -0.28), (0.0, 1.0)];
    let mut groups = Vec::new();
    for (axis, side) in axes() {
        let up = axis.cross(side);
        for r in [0.05_f64, 5.0, 5000.0] {
            for far in [v(0.0, 0.0, 0.0), v(100.0, -200.0, 50.0) * (20.0 * r)] {
                groups.push((axis, side, up, r, far));
            }
        }
    }
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |w| w.get()).min(groups.len());
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next = &next;
            let groups = &groups;
            handles.push(
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, Ordering::Relaxed);
                            if idx >= groups.len() {
                                break;
                            }
                            let (axis, side, up, r, far) = groups[idx];
                            let rod = cylinder(far, axis, r, 4.0 * r).unwrap();
                            let ta = display_tolerance(rod.size());
                            let ma = rod.mesh(&ta).unwrap();
                            let sa = DistanceShape::new(&rod, &ma, ta.chord);
                            for (gap, (c, s)) in GAPS.into_iter().zip(dirs) {
                                let towards = side * c + up * s;
                                let other = cylinder(far + towards * (2.0 * r + gap) + axis * r, axis, r, 4.0 * r).unwrap();
                                let tb = display_tolerance(other.size());
                                let mb = other.mesh(&tb).unwrap();
                                let sb = DistanceShape::new(&other, &mb, tb.chord);
                                let what = format!("rods of radius {r}, gap {gap}, at {far:?}");
                                let tol = 1e-9 * rod.size().max(other.size()).max(1.0);
                                let body_tol = rod.tolerance().max(other.tolerance());
                                for (x, y, order) in [(&sa, &sb, "a to b"), (&sb, &sa, "b to a")] {
                                    let nearest = x.mesh_closest(y, f64::INFINITY).unwrap();
                                    let d = distance_from_mesh(x, y, nearest, Search::WithCores).unwrap();
                                    assert!(d.exact, "{what}, {order}: measured on the meshes");
                                    let contact = gap <= body_tol && d.distance < gap;
                                    assert!(contact || (d.distance - gap).abs() <= tol, "{what}, {order}: {} against {gap}", d.distance);
                                    assert!(
                                        (d.from.dist(d.to) - d.distance).abs() <= tol,
                                        "{what}, {order}: the points are {} apart",
                                        d.from.dist(d.to)
                                    );
                                }
                            }
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// A rod lying a gap above a plate.
#[test]
fn a_rod_along_a_plate_is_as_far_as_its_lowest_line() {
    for k in [0.01, 1.0, 1000.0] {
        let plate = box_solid(v(0.0, 0.0, 0.0), v(60.0, 40.0, 25.0) * k).unwrap();
        for gap in GAPS {
            let rod = cylinder(v(15.0 * k, 20.0 * k, 30.0 * k + gap), v(1.0, 0.0, 0.0), 5.0 * k, 30.0 * k).unwrap();
            assert_apart(&plate, &rod, gap, &format!("a rod {gap} above a plate, scale {k}"));
        }
    }
}

/// A rod whose far end is raised by 1 in 10 000: its lower end's rim comes nearest the plate.
#[test]
fn a_tilted_rod_is_as_far_as_its_lower_rim() {
    let plate = box_solid(v(0.0, 0.0, 0.0), v(60.0, 40.0, 25.0)).unwrap();
    let axis = v(1.0, 0.0, 1e-4) * (1.0 / (1.0f64 + 1e-8).sqrt());
    for gap in GAPS {
        // The rim's lowest point is the base centre less the radius along the tilted normal.
        let rod = cylinder(v(15.0, 20.0, 25.0 + gap + 5.0 * axis.x), axis, 5.0, 30.0).unwrap();
        assert_apart(&plate, &rod, gap, &format!("a tilted rod {gap} above a plate"));
    }
}

/// A cone, or a part of one, from `base` along `axis`: radius `r0` there and `r1` at `height`.
fn cone(base: Vec3, axis: Vec3, [r0, r1]: [f64; 2], height: f64) -> Body {
    let mut side = vec![[0.0, 0.0], [r0, 0.0], [r1, height], [0.0, height]];
    side.dedup();
    let mut made = crate::revolve_about_axis(base, axis * -1.0, &side);
    assert_eq!(made.len(), 1);
    made.remove(0)
}

/// A rod whose lower rim, of radius 6, stands in a 45° cone wall of radius z at height z, leaning in
/// it. The rim's nearest point is `gap` from the wall along the wall's normal there. At that point
/// the rim runs along the wall, turned up it by `lean` from level, and bends in more than the wall's
/// level circle does: it comes no nearer. So the least is `gap`, in whichever direction, also with
/// the whole turned in space.
#[test]
fn a_rod_leaning_in_a_countersink_is_as_far_as_its_rim() {
    let half = 0.5f64.sqrt();
    for (axis, side) in axes() {
        let across = axis.cross(side);
        // Of the countersink's own directions, in space.
        let place = |p: Vec3| side * p.x + across * p.y + axis * p.z;
        let block = cylinder(axis, axis, 20.0, 9.0).unwrap();
        let sunk = crate::boolean(&block, &cone(axis * 0.5, axis, [0.5, 11.0], 10.5), crate::BoolOp::Cut).unwrap().unwrap();
        for ([x, y], lean, q) in [([0.8, 0.6], 0.01, 6.02), ([-0.6, 0.8], 0.05, 6.1), ([1.0, 0.0], -0.03, 6.05), ([0.28, -0.96], 0.0, 6.4)] {
            for gap in [1e-4, 1e-3, 0.01] {
                let nearest = v(q * x, q * y, q) + v(-x, -y, 1.0) * (half * gap);
                let along = (v(-y, x, 0.0) + v(x, y, 1.0) * (half * lean)) * (1.0 / (1.0 + lean * lean).sqrt());
                let inwards = v(-x, -y, 0.0) - along * v(-x, -y, 0.0).dot(along);
                let inwards = inwards * (1.0 / inwards.len());
                let rod = cylinder(place(nearest + inwards * 6.0), place(along.cross(inwards)), 6.0, 2.0).unwrap();
                assert_apart(&sunk, &rod, gap, &format!("a rod leaning by {lean} towards ({x}, {y}), {gap} from the wall"));
            }
        }
    }
}

/// Two cones side by side with their axes crossed. Each lies on its own side of the slab of width
/// `gap` between the planes that its line nearest the other lies in, so `gap` is the least. The
/// rounds run out on the way there, and at a small angle a rim is nearly as near as the lines.
#[test]
fn cones_with_crossed_axes_are_as_far_apart_as_their_sides() {
    // Each narrows from radius 6 by 1 in 5, to 4 at height 10 or on to its tip at 30: at height 5
    // its radius is 5.
    let slant = 26f64.sqrt();
    for (z, x) in axes() {
        let y = z.cross(x);
        for turn in [0.0f64, 0.01, 0.1, 0.5, 1.5] {
            for gap in [1e-4, 1e-3, 0.5] {
                // The cone's line nearest the other lies `turned` round z from x, its point at height
                // 5 at `up` z, the cone on the side `out` of it.
                let beside = |turned: f64, up: f64, out: Vec3, [top, height]: [f64; 2]| {
                    let (s, c) = turned.det_sin_cos();
                    let line = x * c + y * s;
                    let axis = (line * 5.0 - out) * (1.0 / slant);
                    let to_axis = (out * 5.0 + line) * (1.0 / slant);
                    cone(z * up + (to_axis - axis) * 5.0, axis, [6.0, top], height)
                };
                // Turned on from x, so that no edge of either lies along its nearest line.
                for (one, other) in [([4.0, 10.0], [4.0, 10.0]), ([0.0, 30.0], [4.0, 10.0]), ([0.0, 30.0], [0.0, 30.0])] {
                    let (a, b) = (beside(0.7, 0.0, z * -1.0, one), beside(0.7 + turn, gap, z, other));
                    assert_apart(&a, &b, gap, &format!("cones of {one:?} and {other:?} crossed by {turn}, {gap} apart"));
                }
            }
        }
    }
}

/// Two cylinders crossed by a hundredth: neither axis keeps the search between it and the other's
/// side from creeping along them. The least is between the axes, square to both.
#[test]
fn rods_crossed_by_a_small_angle_are_as_far_as_where_they_cross() {
    for (axis, side) in axes() {
        for turn in [1e-3f64, 0.01] {
            for gap in [1e-4, 0.01, 0.5] {
                let (s, c) = turn.det_sin_cos();
                let turned = axis * c + axis.cross(side) * s;
                let rod = |middle: Vec3, along: Vec3, r: f64| cylinder(middle - along * 20.0, along, r, 47.0).unwrap();
                let (a, b) = (rod(v(0.0, 0.0, 0.0), axis, 5.0), rod(side * (8.0 + gap), turned, 3.0));
                assert_apart(&a, &b, gap, &format!("rods crossed by {turn}, {gap} apart"));
            }
        }
    }
}

/// A shaft lying to one side in a bore wider than it, in a plate.
#[test]
fn a_shaft_to_one_side_of_its_bore_is_as_far_as_the_near_wall() {
    let plate = box_solid(v(-20.0, -20.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let bored = crate::boolean(&plate, &cylinder(v(0.0, 0.0, -1.0), v(0.0, 0.0, 1.0), 5.2, 12.0).unwrap(), crate::BoolOp::Cut).unwrap().unwrap();
    for gap in [0.0, 1e-5, 2e-5, 1e-4, 1e-2, 0.1] {
        let off = 0.2 - gap;
        let shaft = cylinder(v(0.6 * off, 0.8 * off, -5.0), v(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
        assert_apart(&bored, &shaft, gap, &format!("a shaft {gap} from its bore's wall"));
    }
}

/// A ball above a plate and beside a rod, and a ring standing on a plate.
#[test]
fn balls_and_rings_are_as_far_as_their_nearest_point() {
    let plate = box_solid(v(-30.0, -20.0, -10.0), v(30.0, 20.0, 0.0)).unwrap();
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 40.0).unwrap();
    for gap in GAPS {
        let ball = sphere(v(3.3, 1.7, 7.0 + gap), 7.0).unwrap();
        assert_apart(&plate, &ball, gap, &format!("a ball {gap} above a plate"));
        let reach = 12.0 + gap;
        let beside = sphere(v(0.6 * reach, 0.8 * reach, 17.3), 7.0).unwrap();
        assert_apart(&rod, &beside, gap, &format!("a ball {gap} beside a rod"));
        let ring = torus(v(0.0, 0.0, 2.0 + gap), 12.0, 2.0).unwrap();
        assert_apart(&plate, &ring, gap, &format!("a ring {gap} above a plate"));
    }
}

/// A rod lying along the top of a ring, the way the ring runs there. The rod leaves the ring with
/// the fourth power of the way along it, so rounds between the two slow down without end. The
/// nearest points are over the ring's top, at `(major, 0)`.
#[test]
fn a_rod_along_the_top_of_a_ring_is_as_far_as_over_the_top() {
    for (major, minor, r) in [(300.0, 50.0, 50.0), (20.0, 5.0, 3.0), (100.0, 20.0, 10.0), (500.0, 200.0, 500.0)] {
        for k in [0.01, 1.0, 1000.0] {
            for far in [v(0.0, 0.0, 0.0), v(100.0, -200.0, 50.0) * (20.0 * k)] {
                let ring = torus(far, major * k, minor * k).unwrap();
                let long = 2.0 * (major + minor) * k;
                for gap in GAPS {
                    let base = far + v(major * k, -0.5 * long, (minor + r) * k + gap);
                    let rod = cylinder(base, v(0.0, 1.0, 0.0), r * k, long).unwrap();
                    let what = format!("a rod of radius {r} {gap} above a ring {major}/{minor}, scale {k}, at {far:?}");
                    assert_apart(&ring, &rod, gap, &what);
                    let off = measured(&ring, &rod).from.dist(far + v(major, 0.0, minor) * k);
                    assert!(off <= 0.01 * major * k, "{what}: the nearest point is {off} from the top");
                }
            }
        }
    }
}

/// A ring lying on a wider one, their tubes one above the other and running the same way at one
/// place: they part with the fourth power of the way from it too.
#[test]
fn a_ring_along_the_top_of_a_wider_ring_is_as_far_as_over_the_top() {
    let ring = torus(v(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
    for (major, minor) in [(30.0, 4.0), (50.0, 10.0)] {
        for gap in GAPS {
            let wider = torus(v(20.0 - major, 0.0, 5.0 + minor + gap), major, minor).unwrap();
            assert_apart(&ring, &wider, gap, &format!("a ring {major}/{minor} {gap} above a ring"));
        }
    }
}

/// Two rods end to end along one line of their sides: their rims come nearest.
#[test]
fn rods_past_each_others_ends_are_as_far_as_their_rims() {
    let a = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
    let jobs: Vec<(f64, f64)> =
        [0.0, 1e-5, 1e-4, 1e-2].into_iter().flat_map(|gap| [1e-3, 1e-2, 0.5].into_iter().map(move |past| (gap, past))).collect();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let a = &a;
                let jobs = &jobs;
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(gap, past)) = jobs.get(idx) else { break };
                            let reach = 10.0 + gap;
                            let b = cylinder(v(0.6 * reach, 0.8 * reach, 20.0 + past), v(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
                            assert_apart(a, &b, (gap * gap + past * past).sqrt(), &format!("rims {gap} aside and {past} along"));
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

/// Two rods, a rod and a plate, and a rod and a ring, sharing a sliver thinner than the boolean's
/// tolerance: their faces cross, so they are no distance apart.
#[test]
fn bodies_overlapping_by_a_hair_are_no_distance_apart() {
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
    let plate = box_solid(v(0.0, 0.0, 0.0), v(60.0, 40.0, 25.0)).unwrap();
    let ring = torus(v(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
    for deep in [1e-6, 1e-5, 2e-5] {
        let reach = 10.0 - deep;
        let other = cylinder(v(0.6 * reach, 0.8 * reach, 0.0), v(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
        assert_apart(&rod, &other, 0.0, &format!("rods {deep} into each other"));
        let lying = cylinder(v(15.0, 20.0, 30.0 - deep), v(1.0, 0.0, 0.0), 5.0, 30.0).unwrap();
        assert_apart(&plate, &lying, 0.0, &format!("a rod {deep} into a plate"));
        let along = cylinder(v(20.0, -25.0, 8.0 - deep), v(0.0, 1.0, 0.0), 3.0, 50.0).unwrap();
        assert_apart(&ring, &along, 0.0, &format!("a rod {deep} into the top of a ring"));
    }
}

/// A tube coped round another with a gap between them: its whole end is that far off the other's
/// side. The cope's rims are splines fitted to the curves the walls meet in, and the nearest point
/// of such a fit is nearer by its error, not by the bodies' shape: the answer is the rounds' own.
#[test]
fn a_tube_coped_round_another_stands_off_by_its_gap() {
    let x = v(1.0, 0.0, 0.0);
    let y = v(0.0, 1.0, 0.0);
    let cut = |a: &Body, b: &Body| crate::boolean(a, b, crate::BoolOp::Cut).unwrap().unwrap();
    let tube = |base: Vec3, axis: Vec3, outer: f64, long: f64| {
        cut(&cylinder(base, axis, outer, long).unwrap(), &cylinder(base - axis, axis, outer - 3.0, long + 2.0).unwrap())
    };
    let across = tube(v(-200.0, 0.0, 0.0), x, 20.0, 400.0);
    let cases = [(20.0_f64, 2.0_f64), (20.0, 0.01), (12.0, 2.0), (12.0, 0.01)];
    std::thread::scope(|scope| {
        let across = &across;
        let handles: Vec<_> = cases
            .iter()
            .map(|&(outer, gap)| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let into = tube(v(0.0, 0.0, 0.0), y, outer, 100.0);
                        let coped = cut(&into, &cylinder(v(-100.0, 0.0, 0.0), x, 20.0 + gap, 200.0).unwrap());
                        for (a, b) in [(across, &coped), (&coped, across)] {
                            let (d, rounds) = (measured(a, b), measured_by(a, b, Search::RoundsOnly));
                            let what = format!("a tube of radius {outer} coped {gap} off: {} and {} by the rounds", d.distance, rounds.distance);
                            assert!(d.exact && d.distance.to_bits() == rounds.distance.to_bits(), "{what}");
                            assert!((d.distance - gap).abs() < 5e-6, "{what}");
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

/// Where a measurement gives no answer, only a refusal is one a caller may go on without: a panic the
/// kernel caught and work that was stopped, by a cancel or its work limit, keep their kinds.
#[test]
fn a_measurement_that_failed_inside_the_kernel_or_was_stopped_is_no_refusal() {
    use solidcore_ops::Error;
    let internal = failed(&Error::Internal("closest_to_curve: boom".into()));
    assert_eq!(internal, KernelError::Internal("measure: closest_to_curve: boom".into()));
    for stop in [Error::Cancelled, Error::OutOfFuel { op: "closest_to_curve", spent: 3, limit: 2 }] {
        assert_eq!(failed(&stop), KernelError::Stopped(format!("measure: {stop}")));
    }
    for refused in [Error::Argument, Error::Degenerate, Error::Reentered] {
        assert_eq!(failed(&refused), KernelError::Failed(format!("measure: {refused}")));
    }

    let block = box_solid(v(0.0, 0.0, 0.0), v(2.0, 3.0, 4.0)).unwrap();
    let above = || point_closest(v(1.0, 1.0, 9.0), &block, Members::Faces(&[0, 1, 2, 3, 4, 5]));
    assert!((above().unwrap().unwrap().distance - 5.0).abs() < 1e-9);
    let token = solidcore_ops::cancel::CancelToken::new();
    token.cancel();
    let stopped = solidcore_ops::cancel::within(&token, above);
    assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
}

/// Why a part of this volume and centre can't be what `a` and `b` share, as Interference asks.
fn by_measures(volume: f64, centre: Vec3, a: &Body, b: &Body) -> Option<String> {
    let of = |body: &Body| crate::measure_mass(body).unwrap().volume;
    whole_body_overlap_contradicted(volume, centre, (of(a), of(b)), a, b)
}

/// A solid all but wholly in another that leaves out only a thin bore or a small void there shares
/// the rest with it, though its centre and the points taken in it may lie in just that part. A ball
/// of radius 10 less a bore of radius r through its centre is 4/3 π (100 - r²)^(3/2) mm³, a cube of
/// 20 less that bore 8000 - 20 π r², the ball less a void of radius 0.4 in it 4/3 π (1000 - 0.064).
#[test]
fn a_shared_part_that_leaves_out_a_thin_bore_is_an_overlap() {
    let pi = std::f64::consts::PI;
    let origin = v(0.0, 0.0, 0.0);
    let round = |r: f64| sphere(origin, r).unwrap();
    let cube = |half: f64| box_solid(v(-half, -half, -half), v(half, half, half)).unwrap();
    let less = |body: &Body, tool: &Body| crate::boolean(body, tool, crate::BoolOp::Cut).unwrap().unwrap();
    let bored = |body: &Body, axis: Vec3, r: f64| less(body, &cylinder(axis * -50.0, axis, r, 100.0).unwrap());
    let (x, y, z) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0));
    let ball_less = |r: f64| 4.0 / 3.0 * pi * (100.0 - r * r) * (100.0 - r * r).sqrt();
    for (what, outer, inner, want) in [
        ("a ball, bored along X", bored(&round(20.0), x, 0.05), round(10.0), ball_less(0.05)),
        ("a ball, bored along Y", bored(&round(20.0), y, 0.05), round(10.0), ball_less(0.05)),
        ("a ball, bored along Z", bored(&round(20.0), z, 0.05), round(10.0), ball_less(0.05)),
        ("a ball, bored wider", bored(&round(20.0), z, 0.2), round(10.0), ball_less(0.2)),
        ("a cube", bored(&cube(20.0), z, 0.05), cube(10.0), 8000.0 - 20.0 * pi * 0.0025),
        ("a ball about a void", less(&cube(20.0), &round(0.4)), round(10.0), 4.0 / 3.0 * pi * (1000.0 - 0.064)),
    ] {
        let shared = crate::boolean(&outer, &inner, crate::BoolOp::Intersect).unwrap().unwrap();
        let part = crate::measure_mass(&shared).unwrap();
        assert!((part.volume - want).abs() < 1e-6, "{what}: {} for {want}", part.volume);
        let all = crate::measure_mass(&inner).unwrap().volume;
        for (a, b) in [(&outer, &inner), (&inner, &outer)] {
            assert_eq!(misread(&part, &shared, a, b), None, "{what}");
            // By its measures alone too, but not all of the smaller solid: its centre lies in the bore.
            assert_eq!(by_measures(part.volume, part.centroid, a, b), None, "{what}");
            assert!(by_measures(all, part.centroid, a, b).is_some(), "{what}: the whole of it");
            assert_eq!(first_overlap(&[a, b], 0.0).unwrap(), Some([0, 1]), "{what}");
        }
    }
}

/// A misread boolean that hands back a solid seated in its bore or pocket (#21553), or a screw whose
/// head sits free in a counterbore, is still refused when the part measures 0.05 % (the screw:
/// 0.005 %) short of the whole, by its own material and by its measures alone. The centre of the
/// washer and of the tube lies in their hole. That of the offset tube lies 0.05 inside its wall: its
/// hole, 10 x 10 about x = 3.7875 in 20 x 20, puts it at -100 x 3.7875 / 300 = -1.2625, and the hole
/// starts at -1.2125. No face of the seat lies nearer, so it is not in a bore of the seat.
#[test]
fn a_misread_part_a_little_short_of_the_whole_is_not_an_overlap() {
    let rod = |z: f64, r: f64, h: f64| cylinder(v(0.0, 0.0, z), v(0.0, 0.0, 1.0), r, h).unwrap();
    let less = |body: &Body, tool: &Body| crate::boolean(body, tool, crate::BoolOp::Cut).unwrap().unwrap();
    // A block about the Z axis moved by `x`, from `z` up.
    let block = |x: f64, wide: f64, deep: f64, z: f64, high: f64| {
        box_solid(v(x - wide / 2.0, -deep / 2.0, z), v(x + wide / 2.0, deep / 2.0, z + high)).unwrap()
    };
    let plate = block(0.0, 40.0, 40.0, 0.0, 16.0);
    let screw = crate::boolean(&rod(2.0, 2.5, 8.0), &rod(10.0, 4.25, 5.0), crate::BoolOp::Union).unwrap().unwrap();
    let tapped = less(&less(&plate, &rod(-1.0, 2.1, 18.0)), &rod(10.0, 6.0, 7.0));
    let washer = less(&rod(10.0, 8.0, 1.6), &rod(9.0, 4.2, 4.0));
    let counterbored = less(&less(&plate, &rod(-1.0, 3.0, 18.0)), &rod(10.0, 8.5, 7.0));
    let tube = less(&block(0.0, 60.0, 25.0, 10.0, 238.0), &block(0.0, 55.0, 20.0, 9.0, 240.0));
    let sleeve = less(&block(0.0, 100.0, 60.0, 0.0, 260.0), &block(0.0, 61.0, 26.0, 10.0, 260.0));
    let offset_tube = less(&block(0.0, 20.0, 20.0, 5.0, 10.0), &block(3.7875, 10.0, 10.0, 4.0, 12.0));
    let pocketed = less(&plate, &block(0.0, 22.0, 22.0, 5.0, 12.0));
    for (what, body, seat, short) in [
        ("a pin", rod(3.0, 5.0, 10.0), less(&plate, &rod(-1.0, 5.0, 18.0)), 5e-4),
        ("a screw", screw, tapped, 5e-5),
        ("a washer", washer, counterbored, 5e-4),
        ("a tube", tube, sleeve, 5e-4),
        ("an offset tube", offset_tube, pocketed, 5e-4),
    ] {
        for share in [1.0, 1.0 - short] {
            let mut part = crate::measure_mass(&body).unwrap();
            part.volume *= share;
            for (a, b) in [(&seat, &body), (&body, &seat)] {
                assert!(misread(&part, &body, a, b).is_some(), "{what}, {share} of it");
                assert!(by_measures(part.volume, part.centroid, a, b).is_some(), "{what}, {share} of it by its measures");
            }
        }
    }
}

/// The first two solids sharing material are found by their positions in the list, whatever is
/// between them. Solids that touch, stand apart, or are into each other by a hair (1e-6 of 40 mm)
/// share none.
#[test]
fn the_first_solids_that_share_material_are_found() {
    let block = |x: f64, y: f64, long: f64| box_solid(v(x, y, 0.0), v(x + long, y + 20.0, 10.0)).unwrap();
    let a = block(0.0, 0.0, 30.0);
    let rod = |x: f64, r: f64| cylinder(v(x, 10.0, -5.0), v(0.0, 0.0, 1.0), r, 20.0).unwrap();
    for (what, b, share) in [
        ("beside it", block(30.0, 0.0, 30.0), false),
        ("at its edge", block(30.0, 20.0, 30.0), false),
        ("apart", block(31.0, 0.0, 30.0), false),
        ("a hair in", block(30.0 - 1e-6, 0.0, 30.0), false),
        ("0.01 in", block(29.99, 0.0, 30.0), true),
        ("the same", a.clone(), true),
        ("inside, flush with its ends", block(10.0, 0.0, 10.0), true),
        ("a rod along its side", rod(34.0, 4.0), false),
        ("a rod into its side", rod(33.0, 4.0), true),
        ("a rod through it", rod(15.0, 4.0), true),
        ("a ball inside", sphere(v(15.0, 10.0, 5.0), 3.0).unwrap(), true),
    ] {
        assert_eq!(first_overlap(&[&a, &b], 0.0).unwrap(), share.then_some([0, 1]), "{what}");
        assert_eq!(first_overlap(&[&b, &a], 0.0).unwrap(), share.then_some([0, 1]), "{what}, swapped");
    }
    let far = block(200.0, 0.0, 30.0);
    assert_eq!(first_overlap(&[&far, &a, &block(30.0, 0.0, 30.0), &rod(15.0, 4.0)], 0.0).unwrap(), Some([1, 3]));
    // A body in two pieces counts as one, by its place in the list, whichever piece is met.
    let two = crate::join_apart(&[a.clone(), far.clone()]).unwrap().unwrap();
    assert_eq!(first_overlap(&[&two, &block(30.0, 0.0, 30.0), &rod(215.0, 4.0)], 0.0).unwrap(), Some([0, 2]));
    assert_eq!(first_overlap(&[&two, &block(30.0, 0.0, 30.0)], 0.0).unwrap(), None);
}

/// Blocks that touch, and rods a few millimetres apart whose boxes touch, are proved apart within the
/// first look, and nothing more is done for them: no part they share is made.
#[test]
fn blocks_that_touch_are_settled_by_the_first_look() {
    let block = |x: f64, y: f64| box_solid(v(x, y, 0.0), v(x + 10.0, y + 10.0, 10.0)).unwrap();
    let rod = |x: f64, y: f64| cylinder(v(x, y, 0.0), v(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
    let mut wrong = Vec::new();
    for (what, a, b) in [
        ("blocks side by side", block(0.0, 0.0), block(10.0, 0.0)),
        ("blocks at an edge", block(0.0, 0.0), block(10.0, 10.0)),
        ("rods 4 mm apart", rod(0.0, 0.0), rod(10.0, 10.0)),
    ] {
        for (a, b) in [(&a, &b), (&b, &a)] {
            let look = polls(&mut || {
                assert_eq!(interiors_disjoint_within(a, b, Some(FIRST_LOOK_POLLS)), Some(Some(true)), "{what}");
            });
            let compared = polls(&mut || assert!(!share_material(a, b, 0.0).unwrap(), "{what}"));
            if compared == 0 || compared > look {
                wrong.push(format!("{what}: {compared} polls, the first look {look}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The kernel's count of its own work in `work`.
fn polls(work: &mut dyn FnMut()) -> u64 {
    let token = solidcore_ops::cancel::CancelToken::after_polls(u64::MAX);
    solidcore_ops::cancel::within(&token, work);
    token.polls().unwrap()
}

/// Two stars left between touching circles of radius 10, their tips a ten-millionth of a mm apart:
/// round walls that all but touch, where the certificate searches for seconds (#42836). They are
/// compared without all of it: under 10,000 polls, not 3.8 million. A star 2 mm into the other
/// (0.5 mm³) still overlaps it.
#[test]
fn solids_whose_round_walls_all_but_touch_are_compared_with_little_work() {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::f64::consts::FRAC_PI_2;
    let star = |x: f64| {
        let side = |(k, (dx, y)): (i32, (f64, f64))| Seg2::Arc {
            center: Vec2::new(x + dx, y),
            radius: 10.0,
            start: f64::from(3 + k) * FRAC_PI_2,
            sweep: -FRAC_PI_2,
        };
        let segs = (0..).zip([(10.0, 10.0), (-10.0, 10.0), (-10.0, -10.0), (10.0, -10.0)]).map(side).collect();
        crate::extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 8.0).unwrap().remove(0)
    };
    let (a, b) = (star(0.0), star(20.0 + 1e-7));
    for pair in [[&a, &b], [&b, &a]] {
        let compared = polls(&mut || assert_eq!(first_overlap(&pair, 0.0).unwrap(), None));
        assert!(compared < 10_000, "{compared} polls");
    }
    let c = star(18.0);
    for pair in [[&a, &c], [&c, &a]] {
        assert_eq!(first_overlap(&pair, 0.0).unwrap(), Some([0, 1]), "2 mm in");
    }
}

/// Solids into each other by so little that a stitch still gives the right volume only touch, whether
/// compared before or as pieces of one body. A post of radius 4, 20 long, sunk d into a plate of
/// 6000 mm³ shares 16π d, 0.05 mm³ for 0.001, and a hundred-thousandth of the two is 0.07. A wire of
/// radius 0.01 through the plate shares 0.003, but 5 deep; a sheet 0.001 thick in it 0.05, 5 deep. A
/// ball of radius 3 sunk d shares π d² (3 - d/3); a corner of a cube 0.05 into the plate's 0.05³.
#[test]
fn solids_into_each_other_by_a_hair_only_touch() {
    let up = v(0.0, 0.0, 1.0);
    let plate = box_solid(v(0.0, 0.0, 0.0), v(30.0, 20.0, 10.0)).unwrap();
    let post = |d: f64| cylinder(v(15.0, 10.0, 10.0 - d), up, 4.0, 20.0).unwrap();
    let ball = |d: f64| sphere(v(15.0, 10.0, 13.0 - d), 3.0).unwrap();
    let cube = |x: f64, y: f64, z: f64| box_solid(v(x, y, z), v(x + 10.0, y + 10.0, z + 10.0)).unwrap();
    let wire = cylinder(v(15.0, 10.0, -5.0), up, 0.01, 20.0).unwrap();
    let sheet = box_solid(v(5.0, 5.0, 5.0), v(15.0, 10.0, 5.001)).unwrap();
    for (what, b, tol, share) in [
        ("a post 0.0001 in", post(1e-4), 0.0, false),
        ("a post 0.0001 in, tolerance 0.01", post(1e-4), 0.01, false),
        ("a post 0.001 in: 0.05 mm³", post(1e-3), 0.0, false),
        ("a post 0.001 in, tolerance 0.0005", post(1e-3), 5e-4, false),
        ("a post 0.001 in, tolerance 0.01", post(1e-3), 0.01, false),
        ("a post 0.002 in: 0.1 mm³", post(0.002), 0.0, true),
        ("a post 0.002 in, tolerance 0.01", post(0.002), 0.01, true),
        ("a post 0.05 in, tolerance 0.1: 2.5 mm³", post(0.05), 0.1, true),
        ("a ball 0.003 in", ball(0.003), 0.0, false),
        ("a ball 0.02 in", ball(0.02), 0.0, true),
        ("a ball 0.02 in, tolerance 0.1", ball(0.02), 0.1, false),
        ("a corner 0.05 in", cube(29.95, 19.95, 9.95), 0.0, true),
        ("a corner 0.05 in, tolerance 0.1", cube(29.95, 19.95, 9.95), 0.1, false),
        ("a face 0.05 in, tolerance 0.1: 5 mm³", cube(29.95, 5.0, 0.0), 0.1, true),
        ("a wire through it", wire.clone(), 0.0, true),
        ("a wire through it, tolerance 0.1", wire, 0.1, true),
        ("a sheet in it, tolerance 0.1", sheet, 0.1, true),
    ] {
        assert_eq!(first_overlap(&[&plate, &b], tol).unwrap(), share.then_some([0, 1]), "{what}");
        assert_eq!(first_overlap(&[&b, &plate], tol).unwrap(), share.then_some([0, 1]), "{what}, swapped");
        let sewn = crate::stitch(&[&plate, &b], 0.0).unwrap();
        assert_eq!(pieces_overlap(&sewn, tol).unwrap(), share, "{what}, sewn");
    }
    // A pin of radius 0.5 through a plate 2 thick shares π/2 = 1.57 mm³ of 180000, under a
    // hundred-thousandth, and is no deeper than 1; it is no touch at a tolerance of 1 either.
    let thin = box_solid(v(0.0, 0.0, 0.0), v(300.0, 300.0, 2.0)).unwrap();
    let pin = cylinder(v(150.0, 150.0, -5.0), up, 0.5, 12.0).unwrap();
    for pair in [[&thin, &pin], [&pin, &thin]] {
        assert_eq!(first_overlap(&pair, 1.0).unwrap(), Some([0, 1]), "a pin through a thin plate");
    }
}

/// A stitched hollow solid's record lists its void's shell as a region of its own. Its pieces are
/// still the hollow solid, 6000 - 20 x 10 x 6 = 4800 mm³, and the cube of 2 loose in it: a cube
/// elsewhere in the void shares no material with it, one half in the wall does.
#[test]
fn the_pieces_of_a_stitched_hollow_solid_keep_their_voids() {
    let cube = |x: f64, size: f64| box_solid(v(x, 6.0, 3.0), v(x + size, 6.0 + size, 3.0 + size)).unwrap();
    let block = box_solid(v(0.0, 0.0, 0.0), v(30.0, 20.0, 10.0)).unwrap();
    let round = |r: f64| sphere(v(0.0, 0.0, 0.0), r).unwrap();
    let hollow = |outer: &Body, inner: &Body| crate::boolean(outer, inner, crate::BoolOp::Cut).unwrap().unwrap();
    let boxed = hollow(&block, &box_solid(v(5.0, 5.0, 2.0), v(25.0, 15.0, 8.0)).unwrap());
    let shell = 4.0 / 3.0 * std::f64::consts::PI * (1000.0 - 512.0);
    for (what, outer, inner, want) in
        [("a box", boxed, cube(6.0, 2.0), [8.0, 4800.0]), ("a ball", hollow(&round(10.0), &round(8.0)), round(1.0), [shell / 488.0, shell])]
    {
        let sewn = crate::stitch(&[&outer, &inner], 0.0).unwrap();
        let mut got: Vec<f64> =
            pieces_with_voids(&sewn).unwrap_or_else(|e| panic!("{what}: {e}")).iter().map(|p| crate::measure_mass(p).unwrap().volume).collect();
        got.sort_by(f64::total_cmp);
        assert!(got.len() == 2 && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6 * w), "{what}: {got:?} against {want:?}");
        assert!(!pieces_overlap(&sewn, 0.0).unwrap(), "{what}");
        if what == "a box" {
            assert_eq!(first_overlap(&[&sewn, &cube(12.0, 2.0)], 0.0).unwrap(), None);
            assert_eq!(first_overlap(&[&sewn, &cube(24.0, 2.0)], 0.0).unwrap(), Some([0, 1]));
        }
    }
}

/// A boolean that misreads solids that only touch hands back one of them whole (#21553). Such a part
/// is not taken for one the two share: outside where their boxes meet for a block on another's
/// side, and for a pin in its bore, whose box lies in the plate's, by points of the pin. What the
/// plate and a wider pin do share is taken: a ring of π (6² - 5²) 10 = 110π mm³.
#[test]
fn a_misread_shared_part_is_not_taken_for_an_overlap() {
    let whole = |body: &Body| crate::measure_mass(body).unwrap();
    let pin = |r: f64| cylinder(v(15.0, 10.0, 0.0), v(0.0, 0.0, 1.0), r, 10.0).unwrap();
    let block = |x: f64| box_solid(v(x, 0.0, 0.0), v(x + 30.0, 20.0, 10.0)).unwrap();
    let drill = cylinder(v(15.0, 10.0, -1.0), v(0.0, 0.0, 1.0), 5.0, 12.0).unwrap();
    let plate = crate::boolean(&block(0.0), &drill, crate::BoolOp::Cut).unwrap().unwrap();
    let ring = crate::boolean(&plate, &pin(6.0), crate::BoolOp::Intersect).unwrap().unwrap();
    assert!((whole(&ring).volume - 110.0 * std::f64::consts::PI).abs() < 1e-6, "{}", whole(&ring).volume);
    for (what, part, a, b, theirs) in [
        ("a block beside it", block(30.0), block(0.0), block(30.0), false),
        ("a pin in its bore", pin(5.0), plate.clone(), pin(5.0), false),
        ("the plate for that pin", plate.clone(), plate.clone(), pin(5.0), false),
        ("the ring of a wider pin", ring, plate.clone(), pin(6.0), true),
        ("a pin in full material", pin(5.0), block(0.0), pin(5.0), true),
    ] {
        for (first, second) in [(&a, &b), (&b, &a)] {
            let why = misread(&whole(&part), &part, first, second);
            assert_eq!(why.is_none(), theirs, "{what}: {why:?}");
        }
    }
}
