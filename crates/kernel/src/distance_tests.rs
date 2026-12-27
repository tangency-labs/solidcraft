//! Bodies whose nearest points lie where two features run nearly side by side: a rod beside a
//! rod, on a plate, in a bore. The gap is far smaller than the radius, so moving the points in
//! turn onto the faces hardly turns them towards the line the bodies face each other along.

use super::*;
use crate::{box_solid, cylinder, display_tolerance, sphere, torus};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The distance between two bodies, on their display meshes and then their exact faces.
fn measured(a: &Body, b: &Body) -> BodyDistance {
    let (ta, tb) = (display_tolerance(a.size()), display_tolerance(b.size()));
    let (ma, mb) = (a.mesh(&ta).unwrap(), b.mesh(&tb).unwrap());
    let (sa, sb) = (DistanceShape::new(a, &ma, ta.chord), DistanceShape::new(b, &mb, tb.chord));
    body_distance(&sa, &sb, f64::INFINITY).unwrap().unwrap()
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
/// side. (Main also compares the answer with its own search's rounds alone, solidcore's internals.)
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
                let d = measured(a, b);
                let what = format!("a tube of radius {outer} coped {gap} off: {}", d.distance);
                assert!(d.exact, "{what}");
                assert!((d.distance - gap).abs() < 5e-6, "{what}");
            }
        }
    }
}

/// Two linked rings, the tube of one through the hole of the other: every point of the second
/// ring's spine is the first's major radius from the first's spine, so their nearest points form a
/// whole circle. scx's certified search closes that only cell by cell, and spent the whole 240 s
/// of a measurement on it. Past a measurement's budget ([`CERTIFY_WORK`]) the gap is the sampled
/// walk's: the same number, on the exact faces.
#[test]
fn linked_rings_are_measured_within_a_measurements_budget() {
    let ring = torus(v(0.0, 0.0, 0.0), 30.0, 8.0).unwrap();
    for gap in [14.0, 0.1] {
        let other = torus(v(0.0, 0.0, 0.0), 30.0, 22.0 - gap).unwrap();
        let other = crate::transform(&other, v(30.0, 0.0, 0.0), v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), std::f64::consts::FRAC_PI_2).unwrap();
        for (a, b) in [(&ring, &other), (&other, &ring)] {
            let (ta, tb) = (display_tolerance(a.size()), display_tolerance(b.size()));
            let (ma, mb) = (a.mesh(&ta).unwrap(), b.mesh(&tb).unwrap());
            let (sa, sb) = (DistanceShape::new(a, &ma, ta.chord), DistanceShape::new(b, &mb, tb.chord));
            let d = body_distance_measured(&sa, &sb, f64::INFINITY).unwrap().unwrap();
            assert!((d.distance - gap).abs() < 1e-6, "gap {gap}: {d:?}");
            assert!((d.from.dist(d.to) - d.distance).abs() < 1e-9, "gap {gap}: {d:?}");
            assert_ne!(interiors_disjoint_measured(a, b), Some(false), "gap {gap}");
        }
    }
}

/// scx PF6864 (its `pin_in_hole` case): a pin of radius 3, chamfered 0.5, through a hole of
/// radius 3 whose axis is `off` beside it, in a plate 20 x 20 x 5. Below the resolution (1e-5)
/// they touch; past it they overlap. At the resolution itself scx can't tell the shared crescent
/// from nothing and may refuse: that is no proof of clearance, so the interiors are not said to be
/// disjoint and the depth is not said to be 0.
#[test]
fn a_pin_exactly_the_resolution_off_its_hole_is_not_said_to_be_clear() {
    let up = v(0.0, 0.0, 1.0);
    let drill = cylinder(v(0.0, 0.0, -2.0), up, 3.0, 9.0).unwrap();
    let plate = crate::boolean(&box_solid(v(-10.0, -10.0, 0.0), v(10.0, 10.0, 5.0)).unwrap(), &drill, crate::BoolOp::Cut).unwrap().unwrap();
    let still = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    for (off, clear) in [(1e-6, true), (1e-5, false), (1e-2, false)] {
        let pin = cylinder(v(off, 0.0, -2.0), up, 3.0, 9.0).unwrap();
        let pin = crate::chamfer(&pin, &[v(off + 3.0, 0.0, 7.0)], 0.5).unwrap();
        let disjoint = interiors_disjoint(&plate, &pin);
        assert_eq!(disjoint == Some(true), clear, "{off}: {disjoint:?}");
        let depth = penetration_at(&plate, &still, &pin, &still, 1e-4, &mut 1).unwrap();
        assert_eq!(matches!(depth, Penetration::Bracket([_, 0.0])), clear, "{off}: {depth:?}");
    }
}

/// A rod's top rim against the rim of a rod standing 0.5 mm above it. A metre from the origin the
/// coordinates round too coarsely for the width asked for, so scx ends the search there, with the
/// bracket as narrow as that rounding allows: the distance is as exact as at the origin, where the
/// search is met. A search out of work is not, wherever the rims are: the budget here is too small
/// for it, as no rims this simple use up the real one.
#[test]
fn an_edge_distance_is_exact_to_the_coordinates_rounding_and_not_when_cut_short() {
    let up = v(0.0, 0.0, 1.0);
    for (at, met) in [(v(0.0, 0.0, 0.0), true), (v(500.0, -1000.0, 250.0), false)] {
        let rod = cylinder(at, up, 5.0, 20.0).unwrap();
        let above = cylinder(at + up * 20.5, up, 5.0, 5.0).unwrap();
        let rim = |b: &Body, z: f64| {
            let on = |k: &usize| crate::datum::edge_circle(b, *k).is_ok_and(|(c, _, _)| (c.z - z).abs() < 1e-6);
            (0..b.edge_count()).find(on).unwrap()
        };
        let (low, high) = (rim(&rod, at.z + 20.0), rim(&above, at.z + 20.5));
        let (ra, rb) = (exact_body(&rod).unwrap().unwrap(), exact_body(&above).unwrap().unwrap());
        let Some(EdgeShape::Curve { curve, interval }) = ra.edge(rod.edge_id(low).unwrap()).map(|e| e.shape()) else { panic!("a rim") };
        let (size, stop) = (rod.size().max(above.size()), crate::scx::call_stop());
        let search = |work: u64| {
            let on = [above.edge_id(high).unwrap()];
            reached(scx_bodyq::curve_contact(curve, *interval, rb, &[], &on, aim(size), &mut Budget::new(work), &stop)).unwrap()
        };
        let (gap, short) = search(WORK);
        assert_eq!(short, (!met).then_some(scx_surface::Short::Precision), "at {at:?}");
        let d = edges_closest(&rod, &[low], &above, Members::Edges(&[high])).unwrap().unwrap();
        assert!((d.distance - 0.5).abs() < 1e-9 && d.exact, "at {at:?}: {d:?}");

        // The gap is 0.5 to the last bit at both places, 270.5 - 270: it lies in the bracket, and the
        // distance told is within scx's finest width for these coordinates of the bracket's lower end.
        let scale = || largest_coordinate(&[&rod, &above]);
        assert!((scale() - if met { 25.5 } else { 1005.0 }).abs() < 1e-6, "{}", scale());
        let scx_surface::Aim::Width(finest) = scx_surface::Aim::finest(scale()) else { panic!("a width") };
        let (lower, upper) = (gap.gap.lower(), gap.gap.upper());
        assert!(lower <= 0.5 && 0.5 <= upper && d.distance - lower <= finest, "at {at:?}: {lower} to {upper}, {finest}");
        let (gap, short) = search(1);
        assert!(matches!(short, Some(scx_surface::Short::Exhausted(_))), "at {at:?}: {short:?}");
        assert!(!proved(short, gap.gap.lower(), 0.5, &scale), "at {at:?}");
        // However narrow the bracket was when the work ran out.
        assert!(!proved(short, 0.5, 0.5, &scale) && !proved(Some(scx_surface::Short::Stopped), 0.5, 0.5, &scale));
        // Nor where it could cut no finer, but far from what the rounding allows.
        let ended = Some(scx_surface::Short::Precision);
        assert!(proved(ended, 0.5 - finest / 2.0, 0.5, &scale) && !proved(ended, 0.5 - 2.0 * finest, 0.5, &scale));
    }
}

/// Several edges, one of whose searches stopped short: the least distance is proved only when that
/// one could not have come nearer still. A finished 1 beside a search that reached 2 but leaves
/// 0.25 possible is not proved, whichever comes first; one that leaves only 1 or more is.
#[test]
fn a_losing_search_that_stopped_short_leaves_the_least_distance_unproved() {
    let searched = |distance: f64, exact: bool, at_least: f64| Searched {
        nearest: BodyDistance { distance, from: Vec3::ZERO, to: v(distance, 0.0, 0.0), exact },
        at_least,
    };
    let done = searched(1.0, true, 1.0);
    for (short, exact) in [
        (searched(2.0, false, 0.25), false),
        (searched(1.0, false, 0.25), false),
        (searched(2.0, false, 1.0), true),
        (searched(2.0, false, 1.5), true),
    ] {
        for found in [[done, short], [short, done]] {
            let d = least_of(&found).unwrap();
            assert_eq!((d.distance, d.exact), (1.0, exact), "{found:?}");
        }
    }
    // One that stopped is never proved by itself, also where nothing could be nearer, and neither
    // where it wins; an exact one as near as it is.
    for short in [searched(2.0, false, 0.25), searched(0.0, false, 0.0), searched(0.5, false, 0.5)] {
        let alone = least_of(&[short]).unwrap();
        assert_eq!((alone.distance, alone.exact), (short.nearest.distance, false));
    }
    for (short, exact) in [(searched(0.5, false, 0.5), false), (searched(1.0, false, 1.0), true)] {
        for found in [[done, short], [short, done]] {
            assert_eq!(least_of(&found).unwrap().exact, exact, "{found:?}");
        }
    }
    assert!(least_of(&[]).is_none());
}

/// The gap of two placed solids (#36159): a ball of radius 3 turned and moved beside a box is
/// `gap` from its side, near the origin and 100 m from it, to the precision asked for, with a
/// point of each that far apart. Past the cutoff it is Apart, inside or into each other it is 0,
/// and with no work left it is not decided.
#[test]
fn the_gap_of_two_placed_solids_is_measured_where_they_stand() {
    let (block, ball) = (box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0)).unwrap(), sphere(v(0.0, 0.0, 0.0), 3.0).unwrap());
    // Rows are the axes' images, a quarter turn about z for the ball, then the translation.
    let placed = |at: Vec3| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [at.x, at.y, at.z, 1.0]];
    let turned = |at: Vec3| [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [at.x, at.y, at.z, 1.0]];
    let work = 1 << 20;
    for far in [v(0.0, 0.0, 0.0), v(100_000.0, -50_000.0, 20_000.0)] {
        for gap in [0.25, 2.0] {
            let (fa, fb) = (placed(far), turned(far + v(13.0 + gap, 5.0, 5.0)));
            let found = solid_gap_at((&block, &fa), (&ball, &fb), 1e-3, f64::INFINITY, &mut work.clone()).unwrap();
            let BodyGap::Within { distance, error, at: [p, q] } = found else { panic!("{far:?}, {gap}: {found:?}") };
            assert!(error <= 1.1e-3 && (distance - gap).abs() <= error + 1e-9, "{far:?}, {gap}: {distance} to {error}");
            assert!((p.dist(q) - distance).abs() < 1e-6, "{far:?}, {gap}: the points are {} apart", p.dist(q));
            assert!((p.x - far.x - 10.0).abs() < 0.2 && (q.x - far.x - 10.0 - gap).abs() < 0.2, "{far:?}, {gap}: {p:?}, {q:?}");
            for (cutoff, apart) in [(0.5 * gap, true), (2.0 * gap, false)] {
                let found = solid_gap_at((&block, &fa), (&ball, &fb), 1e-3, cutoff, &mut work.clone()).unwrap();
                assert_eq!(found == BodyGap::Apart, apart, "{far:?}, {gap} within {cutoff}: {found:?}");
            }
            assert_eq!(solid_gap_at((&block, &fa), (&ball, &fb), 1e-3, f64::INFINITY, &mut 0).unwrap(), BodyGap::WorkLimit);
        }
        // Inside the box, and through its side.
        for x in [5.0, 11.0] {
            let found = solid_gap_at((&block, &placed(far)), (&ball, &turned(far + v(x, 5.0, 5.0))), 1e-3, 1.0, &mut work.clone()).unwrap();
            assert!(matches!(found, BodyGap::Within { distance: 0.0, .. }), "{far:?}, ball at {x}: {found:?}");
        }
    }
    for (precision, cutoff) in [(0.0, 1.0), (f64::NAN, 1.0), (1e-3, -1.0), (1e-3, f64::NAN)] {
        let still = placed(v(0.0, 0.0, 0.0));
        assert!(matches!(solid_gap_at((&block, &still), (&ball, &still), precision, cutoff, &mut work.clone()), Err(KernelError::Invalid(_))));
    }
}
