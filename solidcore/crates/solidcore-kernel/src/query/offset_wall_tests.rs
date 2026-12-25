//! [`super::read_wall`], [`super::wall_candidates`], [`super::wall_holds`] and [`super::spread`]
//! on bodies made here: a plate, a tube, a plate with a closed void, and hostile inputs. Every
//! expected value is the body's own size; none is read from a run.

use std::cell::Cell;

use super::*;
use crate::boolean::api_brep::boolean_difference;
use crate::geom::extent3d::Extent3d;
use crate::kernel::UpstreamFixes;
use crate::primitive::api_primitives::{create_box, create_cylinder};
use crate::surface::offset_wall::Relation;

thread_local! {
    /// The searches for a ball [`ball_at`] has made on this thread.
    pub(super) static BALLS: Cell<usize> = const { Cell::new(0) };
    /// The grids [`grid_uvs`] has laid over a face on this thread.
    pub(super) static GRIDS: Cell<usize> = const { Cell::new(0) };
}

/// How far `count` rises over `work`, and what `work` gives.
fn counted<T>(
    count: &'static std::thread::LocalKey<Cell<usize>>,
    work: impl FnOnce() -> T,
) -> (usize, T) {
    let before = count.with(Cell::get);
    let out = work();
    (count.with(Cell::get) - before, out)
}

fn kernel() -> Kernel {
    Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    }
}

fn make_box(k: &mut Kernel, min: [f64; 3], size: [f64; 3]) -> Brep {
    create_box(
        k,
        Point3::new(min[0], min[1], min[2]),
        size[0],
        size[1],
        size[2],
    )
    .unwrap()
}

const LIMITS: WallLimits = WallLimits {
    min_thickness: 0.1,
    max_thickness: 10.0,
    max_draft_degrees: 10.0,
    slack: 1e-6,
    tolerance: 0.05,
    tolerance_share: 0.01,
};

/// The faces of `b` with their tight boxes.
fn faces_with_boxes(k: &Kernel, b: &Brep) -> Vec<(FaceId, Extent3d)> {
    bp1::faces(b, None)
        .unwrap()
        .into_iter()
        .map(|f| (f, face_bounding_box(k, b, f, true).unwrap()))
        .collect()
}

/// The face of `b` that lies flat at height `z` (its box no thicker than 1e-6 there) and spans
/// x from `x0` to `x1`.
fn flat_at(k: &Kernel, b: &Brep, z: f64, x0: f64, x1: f64) -> FaceId {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    faces_with_boxes(k, b)
        .into_iter()
        .find(|(_, e)| {
            near(e.min.z, z) && near(e.max.z, z) && near(e.min.x, x0) && near(e.max.x, x1)
        })
        .map(|(f, _)| f)
        .unwrap()
}

/// A 20 × 20 plate 2 thick, its bottom at z = 0: (the plate, its top face, its bottom face).
fn plate(k: &mut Kernel) -> (Brep, FaceId, FaceId) {
    let b = make_box(k, [0.0, 0.0, 0.0], [20.0, 20.0, 2.0]);
    let top = flat_at(k, &b, 2.0, 0.0, 20.0);
    let bottom = flat_at(k, &b, 0.0, 0.0, 20.0);
    (b, top, bottom)
}

#[test]
fn spread_keeps_at_most_the_number_asked_spread_over_the_items() {
    let items: Vec<usize> = (0..10).collect();
    let three: Vec<usize> = spread(&items, 3).copied().collect();
    assert_eq!(three.len(), 3);
    // one in each third
    assert!(
        three[0] < 4 && (3..7).contains(&three[1]) && three[2] >= 6,
        "{three:?}"
    );
    assert_eq!(spread(&items, 20).count(), 10);
    assert_eq!(spread(&items, 10).count(), 10);
    assert_eq!(spread(&items, 0).count(), 0);
    assert_eq!(spread::<usize>(&[], 5).count(), 0);
}

#[test]
fn a_plate_is_one_wall_its_thickness_exact() {
    let mut k = kernel();
    let (mut b, top, bottom) = plate(&mut k);
    let r = read_wall(&k, &mut b, top, bottom, &LIMITS)
        .unwrap()
        .unwrap();
    assert!(r.whole(), "{r:?}");
    let [mean, least, most] = r.thickness.unwrap();
    for t in [mean, least, most] {
        assert!((t - 2.0).abs() < 1e-9, "{t}");
    }
    assert_eq!(r.blocked, None);
    assert_eq!(r.holes, [0, 0]);
    assert!(!r.field.is_empty() && r.field.len() <= MAX_FIELD);
    // every ball's centre lies on the plane halfway, z = 1
    assert!(r
        .field
        .iter()
        .all(|(c, t)| (c.z - 1.0).abs() < 1e-9 && (t - 2.0).abs() < 1e-9));
    // the share: 1% of 2 is below the 0.05 cap
    assert!((r.tolerance - 0.02).abs() < 1e-12, "{}", r.tolerance);
    match r.relation {
        Relation::Exact { thickness, bound } => {
            assert!((thickness - 2.0).abs() < 1e-9 && bound <= 0.0);
        }
        other => panic!("{other:?}"),
    }
    let [a, c] = r.sides;
    assert!(
        a.interior > 0 && a.edges > 0 && c.interior > 0 && c.edges > 0,
        "{r:?}"
    );
}

#[test]
fn two_faces_square_to_each_other_are_no_wall() {
    let mut k = kernel();
    let (mut b, top, _) = plate(&mut k);
    let near = |a: f64, c: f64| (a - c).abs() < 1e-6;
    let side = faces_with_boxes(&k, &b)
        .into_iter()
        .find(|(_, e)| near(e.min.x, 0.0) && near(e.max.x, 0.0))
        .map(|(f, _)| f)
        .unwrap();
    let r = read_wall(&k, &mut b, top, side, &LIMITS).unwrap().unwrap();
    assert!(!r.whole());
    assert_eq!(r.thickness, None);
    assert_eq!(r.relation, Relation::Unproved);
    assert_eq!(r.sides[0].met + r.sides[1].met, 0, "{r:?}");
}

#[test]
fn a_tube_is_one_wall_between_its_cylinders() {
    let mut k = kernel();
    let outer = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
    let bore = create_cylinder(&mut k, Point3::new(0.0, 0.0, -2.0), 8.0, 24.0).unwrap();
    let mut b = boolean_difference(&mut k, outer, bore).unwrap();
    let round = |e: &Extent3d| e.max.z - e.min.z > 1.0 && e.max.x - e.min.x > 1.0;
    let all = faces_with_boxes(&k, &b);
    let (fo, eo) = all
        .iter()
        .find(|(_, e)| round(e) && (e.max.x.max(-e.min.x) - 10.0).abs() < 1e-3)
        .copied()
        .unwrap();
    // the inner face across: the one whose box is centred nearest the outer's
    let centre =
        |e: &Extent3d| Point3::new(0.5 * (e.min.x + e.max.x), 0.5 * (e.min.y + e.max.y), 0.0);
    let (fi, _) = all
        .iter()
        .filter(|(_, e)| round(e) && (e.max.x.max(-e.min.x) - 8.0).abs() < 1e-3)
        .min_by(|p, q| {
            centre(&p.1)
                .distance(centre(&eo))
                .total_cmp(&centre(&q.1).distance(centre(&eo)))
        })
        .copied()
        .unwrap();
    let r = read_wall(&k, &mut b, fo, fi, &LIMITS).unwrap().unwrap();
    let [mean, least, most] = r.thickness.unwrap();
    assert!(
        (mean - 2.0).abs() < 1e-6 && (least - 2.0).abs() < 1e-6 && (most - 2.0).abs() < 1e-6,
        "{r:?}"
    );
    assert_eq!(r.blocked, None);
    assert!(r
        .field
        .iter()
        .all(|(c, _)| ((c.x * c.x + c.y * c.y).sqrt() - 9.0).abs() < 1e-6));
    if r.whole() {
        assert!(
            matches!(r.relation, Relation::Exact { thickness, .. } if (thickness - 2.0).abs() < 1e-9),
            "{r:?}"
        );
    }
}

#[test]
fn a_void_inside_a_plate_blocks_its_wall() {
    let mut k = kernel();
    let slab = make_box(&mut k, [0.0, 0.0, 0.0], [20.0, 20.0, 6.0]);
    let void = make_box(&mut k, [5.0, 5.0, 2.0], [10.0, 10.0, 2.0]);
    let mut b = boolean_difference(&mut k, slab, void).unwrap();
    let top = flat_at(&k, &b, 6.0, 0.0, 20.0);
    let bottom = flat_at(&k, &b, 0.0, 0.0, 20.0);
    let r = read_wall(&k, &mut b, top, bottom, &LIMITS)
        .unwrap()
        .unwrap();
    let (_, at) = r.blocked.unwrap();
    // a face of the void, inside its box
    assert!(
        (5.0..=15.0).contains(&at.x) && (5.0..=15.0).contains(&at.y),
        "{at:?}"
    );
    assert!(!r.whole());
    assert_eq!(r.relation, Relation::Unproved);
}

#[test]
fn a_plates_top_and_bottom_are_candidates_and_far_faces_are_not() {
    let mut k = kernel();
    let (b, top, bottom) = plate(&mut k);
    let faces = bp1::faces(&b, None).unwrap();
    let at = |f: FaceId| faces.iter().position(|g| *g == f).unwrap();
    let (i, j) = (at(top).min(at(bottom)), at(top).max(at(bottom)));
    let pairs = wall_candidates(&k, &b, &faces, 3.0).unwrap();
    assert!(pairs.contains(&[i, j]), "{pairs:?}");
    assert!(pairs.iter().all(|[p, q]| p < q));
    // two opposite sides of the plate are 20 apart: not within a reach of 3
    let near = |a: f64, c: f64| (a - c).abs() < 1e-6;
    let side = |x: f64| {
        faces
            .iter()
            .position(|f| {
                let e = face_bounding_box(&k, &b, *f, true).unwrap();
                near(e.min.x, x) && near(e.max.x, x)
            })
            .unwrap()
    };
    let (l, r) = (side(0.0), side(20.0));
    assert!(!pairs.contains(&[l.min(r), l.max(r)]), "{pairs:?}");
    assert!(wall_candidates(&k, &b, &faces, f64::NAN).is_err());
    assert!(wall_candidates(&k, &b, &faces, -1.0).is_err());
}

#[test]
fn points_inside_a_plate_lie_in_its_wall_and_points_outside_do_not() {
    let mut k = kernel();
    let (mut b, top, bottom) = plate(&mut k);
    let faces = [top, bottom];
    let inside = [Point3::new(10.0, 10.0, 1.0), Point3::new(3.0, 17.0, 0.5)];
    assert!(wall_holds(&k, &mut b, faces, 2.0, &inside, 1e-6).unwrap());
    let above = [Point3::new(10.0, 10.0, 1.0), Point3::new(10.0, 10.0, 5.0)];
    assert!(!wall_holds(&k, &mut b, faces, 2.0, &above, 1e-6).unwrap());
    // beside the plate, between its planes: 5 past its side, more than a wall's thickness
    let beside = [Point3::new(25.0, 10.0, 1.0)];
    assert!(!wall_holds(&k, &mut b, faces, 2.0, &beside, 1e-6).unwrap());
    // on its side face, at the rim: in the wall
    let rim = [Point3::new(20.0, 10.0, 1.0)];
    assert!(wall_holds(&k, &mut b, faces, 2.0, &rim, 1e-6).unwrap());
    assert!(wall_holds(&k, &mut b, faces, 2.0, &[], 1e-6).unwrap());
    for (t, s) in [
        (0.0, 1e-6),
        (f64::NAN, 1e-6),
        (2.0, 0.0),
        (2.0, f64::INFINITY),
    ] {
        assert!(
            wall_holds(&k, &mut b, faces, t, &inside, s).is_err(),
            "{t} {s}"
        );
    }
}

/// A plate 2 thick with a hole 8 across: the hole's centre, halfway up, lies between the plate's
/// planes but over the opening, 4 from the material, so not in the wall.
#[test]
fn a_point_over_an_opening_wider_than_the_wall_is_not_in_it() {
    let mut k = kernel();
    let slab = make_box(&mut k, [0.0, 0.0, 0.0], [20.0, 20.0, 2.0]);
    let bore = create_cylinder(&mut k, Point3::new(10.0, 10.0, -1.0), 4.0, 4.0).unwrap();
    let mut b = boolean_difference(&mut k, slab, bore).unwrap();
    let top = flat_at(&k, &b, 2.0, 0.0, 20.0);
    let bottom = flat_at(&k, &b, 0.0, 0.0, 20.0);
    let faces = [top, bottom];
    assert!(!wall_holds(
        &k,
        &mut b,
        faces,
        2.0,
        &[Point3::new(10.0, 10.0, 1.0)],
        1e-6
    )
    .unwrap());
    assert!(wall_holds(&k, &mut b, faces, 2.0, &[Point3::new(2.0, 2.0, 1.0)], 1e-6).unwrap());
    // the plate's wall is whole: each face's hole lies across from the other's
    let r = read_wall(&k, &mut b, top, bottom, &LIMITS)
        .unwrap()
        .unwrap();
    assert_eq!(r.holes, [1, 1]);
    assert!(r.whole(), "{r:?}");
}

/// The same plate with the hole through the top face only, 1 deep, and another through the
/// bottom only, 1 deep, elsewhere: one hole each, but not across from each other, so the hole
/// edges meet the other face's material and the wall is not whole.
#[test]
fn openings_that_do_not_lie_across_from_each_other_are_not_one_wall() {
    let mut k = kernel();
    let slab = make_box(&mut k, [0.0, 0.0, 0.0], [20.0, 20.0, 2.0]);
    let up = create_cylinder(&mut k, Point3::new(6.0, 6.0, 1.0), 2.0, 2.0).unwrap();
    let down = create_cylinder(&mut k, Point3::new(14.0, 14.0, -1.0), 2.0, 2.0).unwrap();
    let once = boolean_difference(&mut k, slab, up).unwrap();
    let mut b = boolean_difference(&mut k, once, down).unwrap();
    let top = flat_at(&k, &b, 2.0, 0.0, 20.0);
    let bottom = flat_at(&k, &b, 0.0, 0.0, 20.0);
    let r = read_wall(&k, &mut b, top, bottom, &LIMITS)
        .unwrap()
        .unwrap();
    assert_eq!(r.holes, [1, 1]);
    assert!(!r.whole(), "{r:?}");
    let [a, c] = r.sides;
    assert!(a.edges_met < a.edges && c.edges_met < c.edges, "{r:?}");
}

#[test]
fn hostile_limits_and_one_face_twice_are_refused() {
    let mut k = kernel();
    let (mut b, top, bottom) = plate(&mut k);
    assert!(read_wall(&k, &mut b, top, top, &LIMITS).is_err());
    let bad = [
        WallLimits {
            min_thickness: -1.0,
            ..LIMITS
        },
        WallLimits {
            max_thickness: 0.0,
            ..LIMITS
        },
        WallLimits {
            min_thickness: 20.0,
            ..LIMITS
        },
        WallLimits {
            max_draft_degrees: 90.0,
            ..LIMITS
        },
        WallLimits {
            slack: 0.0,
            ..LIMITS
        },
        WallLimits {
            tolerance: f64::NAN,
            ..LIMITS
        },
        WallLimits {
            tolerance_share: -0.1,
            ..LIMITS
        },
    ];
    for limits in bad {
        assert!(
            read_wall(&k, &mut b, top, bottom, &limits).is_err(),
            "{limits:?}"
        );
    }
}

/// The ball halfway through a plate is proved clear of the face across; the same centre with a
/// radius past the gap is not.
#[test]
fn a_ball_in_a_plate_is_proved_clear_of_the_face_across() {
    let mut k = kernel();
    let (b, top, bottom) = plate(&mut k);
    let (ft, ot) = wall_face(&k, &b, top).unwrap().unwrap();
    let (fb, ob) = wall_face(&k, &b, bottom).unwrap().unwrap();
    let (st, sb) = (
        Side {
            face: &ft,
            outward: ot,
        },
        Side {
            face: &fb,
            outward: ob,
        },
    );
    let mid = ft.uv_domain.mid();
    let ball = medial_ball(&k, &st, [mid.x, mid.y], &sb, [0.0, 0.0], 10.0, 1e-9)
        .unwrap()
        .unwrap();
    assert!((ball.radius - 1.0).abs() < 1e-9 && ball.square, "{ball:?}");
    assert!(ball_clear_of(&k, &ball, &sb, 1e-6).unwrap());
    let too_big = Ball {
        radius: 1.5,
        ..ball
    };
    assert!(!ball_clear_of(&k, &too_big, &sb, 1e-6).unwrap());
}

/// The ball at the middle of a 20 × 20 × 2 plate's top reaches 10 at most, and the plate's side is
/// 10 away along the top: a ball of radius `r` there has its centre `(10, 10, 2 - r)` at least
/// `sqrt(10² + (r - 2)²)` from the side (for `r > 2`), more than `r` up to 10, so there is none,
/// from any start. Searched from the middle of the side, that is one search, and the nearest point
/// `(0, 10, 2)`, on the side's top edge and so not its middle, a second: the middle is not
/// searched again. From a corner of the side, the middle is a start of its own, and there are
/// three. A ball that touches square is found by its first search.
#[test]
fn a_ball_is_searched_once_from_each_start() {
    let mut k = kernel();
    let (b, top, bottom) = plate(&mut k);
    let near = |a: f64, c: f64| (a - c).abs() < 1e-6;
    let side = faces_with_boxes(&k, &b)
        .into_iter()
        .find(|(_, e)| near(e.min.x, 0.0) && near(e.max.x, 0.0))
        .map(|(f, _)| f)
        .unwrap();
    let [(ft, ot), (fs, os), (fb, ob)] =
        [top, side, bottom].map(|f| wall_face(&k, &b, f).unwrap().unwrap());
    let [st, ss, sb] =
        [(&ft, ot), (&fs, os), (&fb, ob)].map(|(face, outward)| Side { face, outward });
    let middle = |s: &Side<'_>| {
        let m = s.face.uv_domain.mid();
        [m.x, m.y]
    };
    let at = middle(&st);
    let search = |other: &Side<'_>, guess: [f64; 2]| {
        counted(&BALLS, || {
            ball_at(&k, &st, at, other, guess, &LIMITS).unwrap()
        })
    };
    assert_eq!(search(&ss, middle(&ss)), (2, None));
    let corner = [fs.uv_domain.u_min(), fs.uv_domain.v_min()];
    assert_eq!(search(&ss, corner), (3, None));
    let (searches, ball) = search(&sb, middle(&sb));
    let ball = ball.unwrap();
    assert!(
        searches == 1 && ball.square && (ball.radius - 1.0).abs() < 1e-9,
        "{searches}: {ball:?}"
    );
}

/// The six faces of a plate make 15 pairs. Each face's coarse grid is laid once and its fine one
/// once at most, 12 grids for all the pairs, where reading each pair alone lays 30 coarse grids
/// before any fine one; and every pair reads as it does alone.
#[test]
fn a_faces_points_are_found_once_for_all_its_pairs() {
    let mut k = kernel();
    let (mut b, ..) = plate(&mut k);
    let faces = bp1::faces(&b, None).unwrap();
    assert_eq!(faces.len(), 6);
    let mut pairs = Vec::new();
    for (i, &f) in faces.iter().enumerate() {
        pairs.extend(faces.iter().skip(i + 1).map(|&g| (f, g)));
    }
    assert_eq!(pairs.len(), 15);
    let (alone_grids, alone) = counted(&GRIDS, || {
        pairs
            .iter()
            .map(|&(f, g)| read_wall(&k, &mut b, f, g, &LIMITS).unwrap())
            .collect::<Vec<_>>()
    });
    let mut samples = FaceSamples::default();
    let (grids, together) = counted(&GRIDS, || {
        pairs
            .iter()
            .map(|&(f, g)| read_wall_with(&k, &mut b, f, g, &LIMITS, &mut samples).unwrap())
            .collect::<Vec<_>>()
    });
    assert!(alone_grids >= 30, "{alone_grids}");
    assert!(grids <= 12, "{grids}");
    assert_eq!(together, alone);
    // the points hold for the slack they were found with only
    let looser = WallLimits {
        slack: 1e-5,
        ..LIMITS
    };
    let (f, g) = pairs[0];
    let (again, _) = counted(&GRIDS, || {
        read_wall_with(&k, &mut b, f, g, &looser, &mut samples).unwrap()
    });
    assert!(again >= 2, "{again}");
}
