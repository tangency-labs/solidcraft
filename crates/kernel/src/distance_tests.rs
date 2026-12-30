//! Bodies whose nearest points lie where two features run nearly side by side: a rod beside a
//! rod, on a plate, in a bore. The gap is far smaller than the radius, so moving the points in
//! turn onto the faces hardly turns them towards the line the bodies face each other along.

use super::*;
use crate::{box_solid, cylinder, display_tolerance, sphere, torus};
use solidcraft_values::Plane;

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
        nearest: BodyDistance {
            distance,
            from: Vec3::ZERO,
            to: v(distance, 0.0, 0.0),
            exact,
            unproved: super::left_unproved(exact, distance, at_least),
        },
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
            assert_eq!(d.unproved, if exact { 0.0 } else { 0.75 }, "{found:?}");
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

/// Blocks that touch, and rods a few millimetres apart whose boxes touch, share nothing, whichever
/// comes first.
///
/// Test change: main counts the polls of solidcore's work. Here the answer has to come within scx's
/// budget for a first look ([`CERTIFY_WORK`]).
#[test]
fn blocks_that_touch_are_settled_by_the_first_look() {
    let block = |x: f64, y: f64| box_solid(v(x, y, 0.0), v(x + 10.0, y + 10.0, 10.0)).unwrap();
    let rod = |x: f64, y: f64| cylinder(v(x, y, 0.0), v(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
    for (what, a, b) in [
        ("blocks side by side", block(0.0, 0.0), block(10.0, 0.0)),
        ("blocks at an edge", block(0.0, 0.0), block(10.0, 10.0)),
        ("rods 4 mm apart", rod(0.0, 0.0), rod(10.0, 10.0)),
    ] {
        for (a, b) in [(&a, &b), (&b, &a)] {
            assert_eq!(interiors_disjoint_measured(a, b), Some(true), "{what}");
            assert!(!share_material(a, b, 0.0).unwrap(), "{what}");
        }
    }
}

/// Two stars left between touching circles of radius 10, their tips a ten-millionth of a mm apart:
/// round walls that all but touch, where solidcore's certificate searched for seconds (#42836). They
/// share nothing; a star 2 mm into the other (0.5 mm³) still overlaps it.
///
/// Test change: main counts the polls of solidcore's work. Here the answer has to come within scx's
/// budget for a first look ([`CERTIFY_WORK`]).
#[test]
fn solids_whose_round_walls_all_but_touch_are_compared_with_little_work() {
    use solidcraft_values::{Loop2, Region2, Seg2, Vec2};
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
        assert_eq!(interiors_disjoint_measured(pair[0], pair[1]), Some(true));
        assert_eq!(first_overlap(&pair, 0.0).unwrap(), None);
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

/// The pieces of a stitched hollow solid are the hollow solid, 6000 - 20 x 10 x 6 = 4800 mm³, and
/// the cube of 2 loose in it: a cube elsewhere in the void shares no material with it, one half in
/// the wall does.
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
            sewn.lumps().unwrap_or_else(|e| panic!("{what}: {e}")).iter().map(|p| crate::measure_mass(p).unwrap().volume).collect();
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

/// A rod of radius 10 about z, from a slanted foot in the plane through the origin with normal `n` up to z = 60.
fn rod_cut_on_a_slant(n: Vec3) -> Body {
    let below = crate::extrude(&Plane::from_normal(Vec3::ZERO, n).unwrap(), &[square_of(200.0)], -100.0, 0.0).unwrap().pop().unwrap();
    crate::boolean(&cylinder(v(0.0, 0.0, -40.0), Vec3::Z, 10.0, 100.0).unwrap(), &below, crate::BoolOp::Cut).unwrap().unwrap()
}

/// The square of `side` about a plane's origin.
fn square_of(side: f64) -> solidcraft_math::Region2 {
    let h = 0.5 * side;
    polygon(&[(-h, -h), (h, -h), (h, h), (-h, h)])
}

fn polygon(corners: &[(f64, f64)]) -> solidcraft_math::Region2 {
    let corners: Vec<_> = corners.iter().map(|&(x, y)| solidcraft_values::Vec2::new(x, y)).collect();
    solidcraft_math::Region2 { outer: solidcraft_math::Loop2::polygon(&corners), holes: vec![] }
}

fn all_faces(b: &Body) -> Vec<usize> {
    (0..b.face_count()).collect()
}

/// What [`parted_by_a_plane`] proves of all faces of two bodies, `found` their closest points.
fn parted(a: &Body, b: &Body, found: (Vec3, Vec3)) -> Option<f64> {
    let ids = |b: &Body| all_faces(b).into_iter().map(|f| b.face_id(f).unwrap()).collect::<Vec<_>>();
    let p = |v: Vec3| Point3::new(v.x, v.y, v.z);
    parted_by_a_plane((exact_body(a).unwrap().unwrap(), &ids(a)), (exact_body(b).unwrap().unwrap(), &ids(b)), (p(found.0), p(found.1)))
}

/// The foot of a rod cut parallel to a sloping face, `gap` above it: every point of the foot and of its rim is `gap`
/// from the face, and the rest of the rod lies farther up. The normals are 3-4-5 and 5-12-13 triples.
#[test]
fn a_foot_cut_along_a_slope_is_proved_as_far_from_it_as_the_gap() {
    for n in [v(-0.6, 0.0, 0.8), v(0.0, 5.0 / 13.0, 12.0 / 13.0)] {
        let rod = rod_cut_on_a_slant(n);
        for gap in [6.0, 0.5] {
            let slab = crate::extrude(&Plane::from_normal(n * -gap, n).unwrap(), &[square_of(80.0)], -20.0, 0.0).unwrap().pop().unwrap();
            for (a, b) in [(&rod, &slab), (&slab, &rod)] {
                let d = faces_closest(a, &all_faces(a), b, &all_faces(b)).unwrap().unwrap();
                assert!(d.exact && (d.distance - gap).abs() <= 1e-9, "{n:?}, {gap}: {d:?}");
                assert!((d.from.dist(d.to) - d.distance).abs() <= 1e-9, "{n:?}, {gap}: {d:?}");
            }
        }
    }
}

/// A plane proves nothing where a body reaches past it. A rod 6 mm above the floor of a channel whose sides rise 30 mm
/// past the floor, at y = 18 and -18, 8 mm from the rod: no plane along the floor has all of the channel below it. The
/// distance is 6, by the search alone.
#[test]
fn a_plane_a_body_reaches_past_proves_no_distance() {
    let section = polygon(&[(-28.0, -10.0), (28.0, -10.0), (28.0, 30.0), (18.0, 30.0), (18.0, 0.0), (-18.0, 0.0), (-18.0, 30.0), (-28.0, 30.0)]);
    let channel = crate::extrude(&Plane::YZ, &[section], -50.0, 50.0).unwrap().pop().unwrap();
    let rod = cylinder(v(0.0, 0.0, 6.0), Vec3::Z, 10.0, 60.0).unwrap();
    let found = (v(0.0, 0.0, 6.0), Vec3::ZERO);
    let said = parted(&rod, &channel, found);
    assert!(said.is_none_or(|gap| gap <= 0.0), "{said:?}");
    let d = faces_closest(&rod, &all_faces(&rod), &channel, &all_faces(&channel)).unwrap().unwrap();
    assert!(d.exact && (d.distance - 6.0).abs() <= 1e-9, "{d:?}");
}

/// Two bars on their edges (the plane XZ's y runs down), one along y with its top edge at z = 0, one along x with its lowest edge at z = 5: the
/// closest points are (0, 0, 0) and (0, 0, 5), and no flat face is square to the way between them.
#[test]
fn bars_whose_edges_cross_have_no_plane_and_are_measured_by_the_search() {
    let below = crate::extrude(&Plane::XZ, &[polygon(&[(0.0, 0.0), (10.0, 10.0), (0.0, 20.0), (-10.0, 10.0)])], -30.0, 30.0).unwrap().pop().unwrap();
    let above = crate::extrude(&Plane::YZ, &[polygon(&[(0.0, 5.0), (10.0, 15.0), (0.0, 25.0), (-10.0, 15.0)])], -30.0, 30.0).unwrap().pop().unwrap();
    assert_eq!(parted(&below, &above, (Vec3::ZERO, v(0.0, 0.0, 5.0))), None);
    let d = faces_closest(&below, &all_faces(&below), &above, &all_faces(&above)).unwrap().unwrap();
    assert!(d.exact && (d.distance - 5.0).abs() <= 1e-9, "{d:?}");
}

/// The edge of a turned bar over a flat plate, 4 mm above it (the plane XZ's y runs down): the plate's top is square to the way and parts the two.
#[test]
fn an_edge_over_a_plate_is_proved_by_the_plates_top() {
    let plate = box_solid(v(-50.0, -50.0, -10.0), v(50.0, 50.0, 0.0)).unwrap();
    let bar =
        crate::extrude(&Plane::XZ, &[polygon(&[(0.0, -4.0), (-10.0, -14.0), (0.0, -24.0), (10.0, -14.0)])], -30.0, 30.0).unwrap().pop().unwrap();
    let said = parted(&bar, &plate, (v(0.0, 0.0, 4.0), Vec3::ZERO)).unwrap();
    assert!((4.0 - 1e-9..=4.0).contains(&said), "{said}");
}
