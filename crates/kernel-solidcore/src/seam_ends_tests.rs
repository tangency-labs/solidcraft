//! A seam that ends partway along a surface's edge, set apart, blended and rejoined
//! ([`crate::seam_ends_set_apart`], [`crate::seam_ends_rejoined`]).
use crate::*;
use cad_geom::det::DetMath;
use cad_geom::plane_geom::PlaneGeom;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel_api::FirstFace;
use std::f64::consts::PI;

fn rect(plane: &Plane, u0: f64, v0: f64, u1: f64, v1: f64) -> Body {
    let outer = Loop2::polygon(&[Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]);
    patch_region(plane, &Region2 { outer, holes: vec![] }).unwrap()
}

/// A wall in the plane y = 0 (x `x0..x1`, z 0..10) sewn to a floor at z = 0 (x `f0..f1`, y 0..30).
fn wall_on_floor(x0: f64, x1: f64, f0: f64, f1: f64) -> Body {
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let xy = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    stitch(&[&rect(&xz, x0, 0.0, x1, 10.0), &rect(&xy, f0, 0.0, f1, 30.0)], 0.0).unwrap()
}

fn area(b: &Body) -> f64 {
    measure(b).unwrap().area
}

/// The seam of `sewn` (along y = 0, through x = 10) rounded with radius 2 by setting its ends
/// apart: the rejoined body, which SMLib refuses to round as it is.
fn rounded(sewn: &Body) -> Body {
    let picks = [Vec3::new(10.0, 0.0, 0.0)];
    assert!(fillet_removing(sewn, &picks, 2.0, FilletTurn::Mitre).is_err(), "the seam rounds as it is");
    let apart = seam_ends_set_apart(sewn).unwrap().expect("a face runs on past the seam's end");
    let (blended, _) = fillet_removing(&apart.kept, &picks, 2.0, FilletTurn::Mitre).unwrap();
    seam_ends_rejoined(&apart, &blended).unwrap()
}

/// One surface body of three faces (the wall, the round and the floor), `want` in area, which
/// comes apart into the wall and floor each with the round between ([`rounded_parts`]).
fn three_faces(b: &Body, want: f64) {
    assert!(b.is_surface());
    assert_eq!(b.shell_count(), 1);
    assert_eq!(b.face_count(), 3);
    assert!((area(b) - want).abs() < 1e-6 * want, "{} vs {want}", area(b));
    let (wall, rounds) = rounded_parts(b, Vec3::new(10.0, 0.0, 6.0), Vec3::new(10.0, 10.0, 0.0)).unwrap();
    assert_eq!(wall.face_count(), 1);
    assert_eq!(rounds.len(), 1);
    assert!((area(&rounds[0]) - 20.0 * PI).abs() < 1e-6, "{}", area(&rounds[0]));
}

/// A wall (x 0..20) on a floor running on past both its ends (x -5..30): the round of radius 2,
/// a quarter cylinder 20 long (20 pi), ends square at x = 0 and x = 20, the wall keeps 20 x 8
/// above it and the floor its 35 x 30 less the 20 x 2 strip the round stands on, in one face.
#[test]
fn a_wall_ending_inside_its_floor_is_rounded_to_its_ends() {
    let b = rounded(&wall_on_floor(0.0, 20.0, -5.0, 30.0));
    three_faces(&b, 160.0 + 1010.0 + 20.0 * PI);
}

/// The floor running on past one end only (x 0..30): 20 x 8 of wall, 30 x 30 less 20 x 2 of
/// floor.
#[test]
fn a_floor_running_on_past_one_end_of_the_wall_is_rounded() {
    let b = rounded(&wall_on_floor(0.0, 20.0, 0.0, 30.0));
    three_faces(&b, 160.0 + 860.0 + 20.0 * PI);
}

/// The wall running on past the floor's ends instead (wall x -5..30, floor x 0..20): the wall
/// keeps its 35 x 10 less the 20 x 2 strip under the round, the floor 20 x 28.
#[test]
fn a_wall_running_on_past_its_floor_is_rounded() {
    let b = rounded(&wall_on_floor(-5.0, 30.0, 0.0, 20.0));
    three_faces(&b, 310.0 + 560.0 + 20.0 * PI);
}

/// An arch (radius 5 about z = 1, y 2…8, both feet at z = 0) standing on a floor under it with a
/// corner missing (x 0…√24, y 5…8): the seam under the foot at x = −√24 runs the arch's whole
/// width, the one at x = √24 stops at y = 5, where the arch runs on. The cut there would part
/// the first seam too, so the arch is split between its feet first. Rounded by 0.5 inside, the
/// ball touches the arch at β = asin(1/9) below its axis and the floor at x = ±√20: the arch
/// keeps 30 (π + 2β) and, past y = 5, 5 (asin(1/5) − β) × 3; the rounds are 0.5 (π/2 − β) for
/// each of their 6 + 3 of length, and the floor keeps √20 × 6 + √20 × 3. Four faces, the arch one
/// of them again.
#[test]
fn an_arch_with_one_foot_running_on_past_its_seam_is_rounded_under_both() {
    let (s, beta) = (0.2_f64.det_asin(), (1.0_f64 / 9.0).det_asin());
    let (foot, rail) = (24.0_f64.sqrt(), 20.0_f64.sqrt());
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let arc = vec![solidcore_record::Seg2::Arc { center: Vec2::new(0.0, 1.0), radius: 5.0, start: -s, sweep: PI + 2.0 * s }];
    let arch = extrude_sheet(&xz, &[arc], -8.0, -2.0).unwrap();
    let xy = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let corners = [(-foot, 2.0), (foot, 2.0), (foot, 5.0), (0.0, 5.0), (0.0, 8.0), (-foot, 8.0)].map(|(x, y)| Vec2::new(x, y));
    let floor = patch_region(&xy, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap();
    let sewn = stitch(&[&arch, &floor], 0.0).unwrap();
    let seams = sewn_seams(&sewn).unwrap();
    assert_eq!(seams.len(), 2, "{seams:?}");
    let picks: Vec<Vec3> = seams.concat().into_iter().map(|e| edge_middle(&sewn, e).unwrap().unwrap()).collect();
    let apart = seam_ends_set_apart(&sewn).unwrap().expect("the arch runs on past one seam's end");
    let (blended, _) = fillet_removing(&apart.kept, &picks, 0.5, FilletTurn::Mitre).unwrap();
    let b = seam_ends_rejoined(&apart, &blended).unwrap();
    assert!(b.is_surface() && b.shell_count() == 1);
    assert_eq!(b.face_count(), 4);
    let want = 30.0 * (PI + 2.0 * beta) + 15.0 * (s - beta) + 4.5 * (PI / 2.0 - beta) + 9.0 * rail;
    assert!((area(&b) - want).abs() < 1e-6 * want, "{} vs {want}", area(&b));
}

/// A floor that ends where the wall does has nothing to set apart.
#[test]
fn a_seam_ending_on_open_edges_has_nothing_to_set_apart() {
    assert!(seam_ends_set_apart(&wall_on_floor(0.0, 20.0, 0.0, 20.0)).unwrap().is_none());
}

/// Whether `b` has a vertex at `p`.
fn corner_at(b: &Body, p: Vec3) -> bool {
    b.record().vertices.iter().any(|v| Vec3::new(v.point[0], v.point[1], v.point[2]).dist(p) < 1e-6)
}

/// #38421: a floor (y 0..30) and the wall under its edge (z -10..0), cut by each other and sewn,
/// lean alike halfway between their normals. A two-sided chamfer along that direction, off by its
/// last digits, has its 3 along the surface sewn first and its 1.5 along the other, with `flip` the
/// other way round, at whatever angle about x the two were drawn: also where the floor runs on past
/// the wall's ends, so that they are set apart. The seam's own first face changes with that angle.
#[test]
fn a_tied_chamfer_has_its_first_distance_along_the_surface_sewn_first_however_it_was_drawn() {
    let half = 0.5f64.sqrt();
    let angles = [0.0, -15.0, 30.0, -80.0, 45.0, 100.0, 180.0, 250.0];
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8).min(angles.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if idx >= angles.len() {
                            break;
                        }
                        let drawn = angles[idx];
                        let (s, c) = (f64::to_radians(drawn).det_sin(), f64::to_radians(drawn).det_cos());
                        let at = |x: f64, y: f64, z: f64| Vec3::new(x, c * y - s * z, s * y + c * z);
                        let plane = |y: Vec3| Plane::new(Vec3::ZERO, Vec3::X, y).unwrap();
                        for past in [0.0, 5.0] {
                            // Each reaches 15 past the other; a wall that ends inside the floor does not cut it.
                            let over = if past > 0.0 { 0.0 } else { 15.0 };
                            let floor = rect(&plane(at(0.0, 1.0, 0.0)), -past, -over, 20.0 + past, 30.0);
                            let wall = rect(&plane(at(0.0, 0.0, 1.0)), 0.0, -10.0, 20.0, over);
                            let (floor, wall) = if past > 0.0 {
                                (floor, wall)
                            } else {
                                mutual_trim(&floor, &wall, TrimKeep::Side(at(10.0, 20.0, 0.0)), TrimKeep::Side(at(10.0, 0.0, -8.0)), false).unwrap()
                            };
                            for floor_first in [true, false] {
                                let sewn = stitch(&if floor_first { [&floor, &wall] } else { [&wall, &floor] }, 0.0).unwrap();
                                let apart = seam_ends_set_apart(&sewn).unwrap();
                                assert_eq!(apart.is_some(), past > 0.0);
                                let body = apart.as_ref().map_or(&sewn, |a| &a.kept);
                                let seam = [Vec3::new(10.0, 0.0, 0.0)];
                                for (flip, off) in [false, true].into_iter().flat_map(|flip| [0.0, 3e-16, -3e-16].map(|off| (flip, off))) {
                                    let what = format!("drawn at {drawn}, {past} past, floor first {floor_first}, flip {flip}, {off:e} off");
                                    let first = FirstFace { along: Some(at(0.0, -half + off, half)), flip, sewn_from: None };
                                    let b = chamfer_sides_carrying_face(body, &seam, 3.0, ChamferSide::Distance(1.5), first)
                                        .unwrap_or_else(|e| panic!("{what}: {e}"));
                                    let (on_floor, on_wall) = if floor_first == flip { (1.5, 3.0) } else { (3.0, 1.5) };
                                    assert!(corner_at(&b, at(0.0, on_floor, 0.0)) && corner_at(&b, at(0.0, 0.0, -on_wall)), "{what}");
                                }
                            }
                        }
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #32436: a chamfer of 3 and 1.5 along the surface it names, on a floor (y 0..30) that runs on past
/// the ends of the wall under its edge (z -10..0), so that the seam's ends are set apart: the kept
/// faces still say which surface each is from.
#[test]
fn a_chamfer_along_the_surface_it_names_finds_it_with_the_seams_ends_set_apart() {
    let plane = |y: Vec3| Plane::new(Vec3::ZERO, Vec3::X, y).unwrap();
    let (floor, wall) = (rect(&plane(Vec3::Y), -5.0, 0.0, 25.0, 30.0), rect(&plane(Vec3::Z), 0.0, -10.0, 20.0, 0.0));
    for floor_first in [true, false] {
        let sewn = stitch(&if floor_first { [&floor, &wall] } else { [&wall, &floor] }, 0.0).unwrap();
        let apart = seam_ends_set_apart(&sewn).unwrap().expect("the floor runs on past the wall's ends");
        for (surface, flip) in [(0, false), (0, true), (1, false), (1, true)] {
            let what = format!("floor first {floor_first}, along surface {surface}, flip {flip}");
            let first = FirstFace { along: None, flip, sewn_from: Some(surface) };
            let b = chamfer_sides_carrying_face(&apart.kept, &[Vec3::new(10.0, 0.0, 0.0)], 3.0, ChamferSide::Distance(1.5), first)
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            let (on_floor, on_wall) = if ((surface == 0) == floor_first) != flip { (3.0, 1.5) } else { (1.5, 3.0) };
            assert!(corner_at(&b, Vec3::new(0.0, on_floor, 0.0)) && corner_at(&b, Vec3::new(0.0, 0.0, -on_wall)), "{what}");
        }
    }
}

/// #38421: along a seam across two faces of a wall (y = 0 and x = 20, on the floor z = 0) a tie goes
/// with the rest of the seam. Sewn, the three face out of the corner they make: -z, -y and +x. Along
/// (0, 1, 1) the floor and the front wall lean alike and the right wall more than the floor: the
/// walls have the 3 on both edges, whichever was sewn first; along (0, -1, -1) the floor has. Along
/// (-1, 1, 1) all three lean alike: the surface sewn first has it. `flip` swaps the two.
#[test]
fn a_tie_goes_with_the_rest_of_its_seam() {
    let xy = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let line = |a, b| Seg2::Line { a, b };
    let corner = [Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0)];
    let wall = extrude_sheet(&xy, &[vec![line(corner[0], corner[1]), line(corner[1], corner[2])]], 0.0, 10.0).unwrap();
    let floor = rect(&xy, 0.0, 0.0, 20.0, 20.0);
    let seam = vec![Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 0.0)];
    for floor_first in [true, false] {
        let sewn = stitch(&if floor_first { [&floor, &wall] } else { [&wall, &floor] }, 0.0).unwrap();
        for (along, floors) in [(Vec3::new(0.0, 1.0, 1.0), false), (Vec3::new(0.0, -1.0, -1.0), true), (Vec3::new(-1.0, 1.0, 1.0), floor_first)] {
            for flip in [false, true] {
                let what = format!("floor first {floor_first}, along {along:?}, flip {flip}");
                let first = FirstFace { along: Some(along), flip, sewn_from: None };
                assert_eq!(sewn_seam_changing_chamfer_side(&sewn, std::slice::from_ref(&seam), first).unwrap(), None, "{what}");
                let b = chamfer_sides_carrying_face(&sewn, &seam, 3.0, ChamferSide::Distance(1.5), first).unwrap_or_else(|e| panic!("{what}: {e}"));
                let (on_floor, on_wall) = if floors == flip { (1.5, 3.0) } else { (3.0, 1.5) };
                assert!(corner_at(&b, Vec3::new(20.0 - on_floor, on_floor, 0.0)) && corner_at(&b, Vec3::new(20.0, 0.0, on_wall)), "{what}");
            }
        }
    }
}
