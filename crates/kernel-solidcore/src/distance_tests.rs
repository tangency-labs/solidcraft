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
        assert_eq!(first_overlap(&[&a, &b]).unwrap(), share.then_some([0, 1]), "{what}");
        assert_eq!(first_overlap(&[&b, &a]).unwrap(), share.then_some([0, 1]), "{what}, swapped");
    }
    let far = block(200.0, 0.0, 30.0);
    assert_eq!(first_overlap(&[&far, &a, &block(30.0, 0.0, 30.0), &rod(15.0, 4.0)]).unwrap(), Some([1, 3]));
    // A body in two pieces counts as one, by its place in the list, whichever piece is met.
    let two = crate::join_apart(&[a.clone(), far.clone()]).unwrap().unwrap();
    assert_eq!(first_overlap(&[&two, &block(30.0, 0.0, 30.0), &rod(215.0, 4.0)]).unwrap(), Some([0, 2]));
    assert_eq!(first_overlap(&[&two, &block(30.0, 0.0, 30.0)]).unwrap(), None);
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
        assert!(!pieces_overlap(&sewn).unwrap(), "{what}");
        if what == "a box" {
            assert_eq!(first_overlap(&[&sewn, &cube(12.0, 2.0)]).unwrap(), None);
            assert_eq!(first_overlap(&[&sewn, &cube(24.0, 2.0)]).unwrap(), Some([0, 1]));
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
            let why = misread(&whole(&part), first, second);
            assert_eq!(why.is_none(), theirs, "{what}: {why:?}");
        }
    }
}
