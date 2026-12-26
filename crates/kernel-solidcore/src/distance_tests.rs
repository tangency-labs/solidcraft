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
    for (axis, side) in axes() {
        let up = axis.cross(side);
        for r in [0.05, 5.0, 5000.0] {
            for far in [v(0.0, 0.0, 0.0), v(100.0, -200.0, 50.0) * (20.0 * r)] {
                let rod = cylinder(far, axis, r, 4.0 * r).unwrap();
                for (gap, (c, s)) in GAPS.into_iter().zip([(1.0, 0.0), (0.6, 0.8), (-0.8, 0.6), (0.28, -0.96), (-0.96, -0.28), (0.0, 1.0)]) {
                    let towards = side * c + up * s;
                    let other = cylinder(far + towards * (2.0 * r + gap) + axis * r, axis, r, 4.0 * r).unwrap();
                    assert_apart(&rod, &other, gap, &format!("rods of radius {r}, gap {gap}, at {far:?}"));
                }
            }
        }
    }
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

/// Two rods end to end along one line of their sides: their rims come nearest.
#[test]
fn rods_past_each_others_ends_are_as_far_as_their_rims() {
    for gap in [0.0, 1e-5, 1e-4, 1e-2] {
        for past in [1e-3, 1e-2, 0.5] {
            let a = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
            let reach = 10.0 + gap;
            let b = cylinder(v(0.6 * reach, 0.8 * reach, 20.0 + past), v(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
            assert_apart(&a, &b, (gap * gap + past * past).sqrt(), &format!("rims {gap} aside and {past} along"));
        }
    }
}

/// Two rods, and a rod and a plate, sharing a sliver thinner than the boolean's tolerance: their
/// faces cross, so they are no distance apart.
#[test]
fn bodies_overlapping_by_a_hair_are_no_distance_apart() {
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
    let plate = box_solid(v(0.0, 0.0, 0.0), v(60.0, 40.0, 25.0)).unwrap();
    for deep in [1e-6, 1e-5, 2e-5] {
        let reach = 10.0 - deep;
        let other = cylinder(v(0.6 * reach, 0.8 * reach, 0.0), v(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
        assert_apart(&rod, &other, 0.0, &format!("rods {deep} into each other"));
        let lying = cylinder(v(15.0, 20.0, 30.0 - deep), v(1.0, 0.0, 0.0), 5.0, 30.0).unwrap();
        assert_apart(&plate, &lying, 0.0, &format!("a rod {deep} into a plate"));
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
    for outer in [20.0, 12.0] {
        let into = tube(v(0.0, 0.0, 0.0), y, outer, 100.0);
        for gap in [2.0, 0.01] {
            let coped = cut(&into, &cylinder(v(-100.0, 0.0, 0.0), x, 20.0 + gap, 200.0).unwrap());
            for (a, b) in [(&across, &coped), (&coped, &across)] {
                let (d, rounds) = (measured(a, b), measured_by(a, b, Search::RoundsOnly));
                let what = format!("a tube of radius {outer} coped {gap} off: {} and {} by the rounds", d.distance, rounds.distance);
                assert!(d.exact && d.distance.to_bits() == rounds.distance.to_bits(), "{what}");
                assert!((d.distance - gap).abs() < 5e-6, "{what}");
            }
        }
    }
}
