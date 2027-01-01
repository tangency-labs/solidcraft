use super::search::search;
use super::tree::Known;
use super::{cavities, Cavities, Cavity, Room, Verdict};
use crate::boolean::api_brep::boolean_difference;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::primitive::api_primitives::{
    create_box, create_cylinder, create_cylinder_on, create_sphere, create_torus,
};
use crate::topology::Brep;
use crate::Result;

/// A body made of blocks, each from its low to its high corner: its room is worked out by hand,
/// the distance to the nearest block.
struct Blocks(Vec<[[f64; 3]; 2]>);

impl Room for Blocks {
    fn at(&mut self, points: &[Point3]) -> Result<Vec<Known>> {
        let room = |p: &Point3| {
            let p = p.to_array();
            let off = |[lo, hi]: &[[f64; 3]; 2]| {
                let gaps = [0, 1, 2].map(|a| (lo[a] - p[a]).max(p[a] - hi[a]));
                let out = gaps.map(|g| g.max(0.0));
                let far = (out[0] * out[0] + out[1] * out[1] + out[2] * out[2]).sqrt();
                // (inside a block, no less deep than under its nearest side)
                if far > 0.0 {
                    far
                } else {
                    gaps[0].max(gaps[1]).max(gaps[2])
                }
            };
            self.0.iter().map(off).fold(f64::INFINITY, f64::min)
        };
        Ok(points.iter().map(|p| Known::Room(room(p))).collect())
    }

    fn closed_round(&mut self, _: Point3) -> Result<Option<usize>> {
        Ok(None)
    }
}

/// The parts of block `from` that are left without block `cut`.
fn without(from: [[f64; 3]; 2], cut: [[f64; 3]; 2]) -> Vec<[[f64; 3]; 2]> {
    let [mut lo, mut hi] = from;
    if (0..3).any(|a| cut[1][a] <= lo[a] || cut[0][a] >= hi[a]) {
        return vec![from];
    }
    let mut left = Vec::new();
    for a in 0..3 {
        if cut[0][a] > lo[a] {
            let mut part = hi;
            part[a] = cut[0][a];
            left.push([lo, part]);
            lo[a] = cut[0][a];
        }
        if cut[1][a] < hi[a] {
            let mut part = lo;
            part[a] = cut[1][a];
            left.push([part, hi]);
            hi[a] = cut[1][a];
        }
    }
    left
}

/// The hollows of a block of `size` without `cuts`, for a ball of `width`.
fn of_blocks(size: [f64; 3], cuts: &[[[f64; 3]; 2]], width: f64) -> Vec<Cavity> {
    let mut left = vec![[[0.0; 3], size]];
    for &cut in cuts {
        left = left.into_iter().flat_map(|b| without(b, cut)).collect();
    }
    let high = Point3::from_array(size);
    let found = search(
        &mut Blocks(left),
        Point3::ZERO,
        high,
        width / 2.0,
        3_000_000,
    )
    .unwrap();
    assert!(found.complete, "{cuts:?}");
    found.list
}

const CUBE: [f64; 3] = [30.0; 3];
/// The 20 mm hollow in the middle of the 30 mm cube.
const HOLLOW: [[f64; 3]; 2] = [[5.0; 3], [25.0; 3]];

/// The opening of `one` is `width` wide, to the thousandth of the asked 4 mm an opening is
/// measured to, and both bounds hold it in.
#[track_caller]
fn opens(one: &Cavity, width: f64, verdict: Verdict) -> Point3 {
    let opening = one.opening.unwrap();
    assert!((opening.width - width).abs() < 4e-3, "{one:?}");
    assert!(
        opening.at_least <= width + 4e-5 && opening.at_least > width - 0.012,
        "{one:?}"
    );
    let most = one.at_most.unwrap();
    assert!(most >= width - 1e-9 && most < width * 1.03, "{one:?}");
    assert_eq!(one.verdict, verdict, "{one:?}");
    opening.at
}

/// A square hole lets a ball as wide as its sides through.
#[test]
fn a_square_hole_is_as_wide_as_its_sides() {
    for (side, verdict) in [
        (1.0, Verdict::TooNarrow),
        (3.9, Verdict::TooNarrow),
        (4.0, Verdict::WideEnough),
        (4.1, Verdict::WideEnough),
        (10.0, Verdict::WideEnough),
    ] {
        let (a, b) = (15.0 - side / 2.0, 15.0 + side / 2.0);
        let found = of_blocks(CUBE, &[HOLLOW, [[a, a, -1.0], [b, b, 6.0]]], 4.0);
        let [one] = found.as_slice() else {
            panic!("{found:?}")
        };
        let at = opens(one, side, verdict);
        assert!(
            (at.x - 15.0).abs() < 0.1 && (at.y - 15.0).abs() < 0.1,
            "{at:?}"
        );
        assert!(at.z > 0.0 && at.z < 5.0 + side, "{at:?}");
        let (middle, ball) = one.ball.unwrap();
        assert!(
            (ball - 20.0).abs() < 1e-2 && middle.distance(Point3::new(15.0, 15.0, 15.0)) < 1.5,
            "{one:?}"
        );
    }
}

/// The narrowest place counts wherever on the way it is: the hollow's end, the middle, the mouth.
#[test]
fn the_throat_counts_and_not_the_mouth() {
    let hole = |half: f64, low: f64, high: f64| {
        [
            [15.0 - half, 15.0 - half, low],
            [15.0 + half, 15.0 + half, high],
        ]
    };
    for (low, high) in [(-1.0, 1.0), (2.0, 3.0), (4.0, 6.0)] {
        // (a gap of 1 mm between the wide parts, where the narrow one is)
        let cuts = [
            HOLLOW,
            hole(1.0, -1.0, 6.0),
            hole(3.0, -1.0, low),
            hole(3.0, high, 6.0),
        ];
        let found = of_blocks(CUBE, &cuts, 4.0);
        let [one] = found.as_slice() else {
            panic!("{found:?}")
        };
        let at = opens(one, 2.0, Verdict::TooNarrow);
        assert!(at.z > low - 0.5 && at.z < high + 0.5, "{at:?}");
    }
}

/// Of several ways the widest counts, a slot is as wide as its short side, a bent way as wide as
/// each part.
#[test]
fn the_widest_way_counts() {
    let hole = |x: f64, side: f64| [[x, 10.0, -1.0], [x + side, 10.0 + side, 6.0]];
    let slot = |wide: f64| [[6.0, 10.0, -1.0], [24.0, 10.0 + wide, 6.0]];
    let down = [[13.5, 13.5, 1.0], [16.5, 16.5, 6.0]];
    let along = [[13.5, 13.5, 1.0], [31.0, 16.5, 4.0]];
    for (cuts, width) in [
        (
            vec![HOLLOW, hole(6.0, 1.0), hole(10.0, 2.5), hole(18.0, 2.0)],
            2.5,
        ),
        (vec![HOLLOW, slot(3.0)], 3.0),
        (vec![HOLLOW, down, along], 3.0),
    ] {
        let found = of_blocks(CUBE, &cuts, 4.0);
        let [one] = found.as_slice() else {
            panic!("{found:?}")
        };
        opens(one, width, Verdict::TooNarrow);
    }
}

/// The way out of a chamber behind another is as wide as the narrower of the two passages.
#[test]
fn a_chamber_behind_another() {
    let (first, second) = (
        [[3.0; 3], [13.0; 3]],
        [[17.0, 3.0, 3.0], [27.0, 13.0, 13.0]],
    );
    let hole = |side: f64| [[5.0, 5.0, -1.0], [5.0 + side, 5.0 + side, 4.0]];
    let between = |side: f64| [[12.0, 5.0, 5.0], [18.0, 5.0 + side, 5.0 + side]];
    for (out, link) in [(5.0, 2.0), (2.0, 5.0)] {
        let found = of_blocks(
            [30.0, 16.0, 16.0],
            &[first, second, hole(out), between(link)],
            4.0,
        );
        let [a, b] = found.as_slice() else {
            panic!("{found:?}")
        };
        let left = |c: &&Cavity| c.ball.unwrap().0.x < 15.0;
        let (Some(near), Some(far)) = (
            [a, b].into_iter().find(left),
            [a, b].into_iter().find(|c| !left(c)),
        ) else {
            panic!("{found:?}")
        };
        opens(
            near,
            out,
            if out < 4.0 {
                Verdict::TooNarrow
            } else {
                Verdict::WideEnough
            },
        );
        opens(far, 2.0, Verdict::TooNarrow);
    }
}

/// What is as wide at its mouth as inside is no hollow: a plain hole, a blind one, a groove, a step.
#[test]
fn an_open_shape_is_no_hollow() {
    for cut in [
        [[10.0, 10.0, -1.0], [15.0, 15.0, 31.0]],
        [[10.0, 10.0, 10.0], [15.0, 15.0, 31.0]],
        [[10.0, -1.0, 24.0], [15.0, 31.0, 31.0]],
        [[-1.0, -1.0, 20.0], [20.0, 31.0, 31.0]],
        [[10.0, 10.0, 10.0], [12.0, 12.0, 31.0]],
    ] {
        assert_eq!(of_blocks(CUBE, &[cut], 4.0), Vec::new(), "{cut:?}");
    }
    assert_eq!(of_blocks(CUBE, &[], 4.0), Vec::new());
}

/// A search that may measure few points says that it did not come to its end.
#[test]
fn too_few_points_leave_it_open() {
    let found = search(
        &mut Blocks(without([[0.0; 3], CUBE], HOLLOW)),
        Point3::ZERO,
        Point3::from_array(CUBE),
        2.0,
        5000,
    );
    assert!(!found.unwrap().complete);
}

/// A hole across the middle of the cube's floor: `side` wide, but `narrow` from `z` on for `high`.
fn holed(side: f64, narrow: f64, z: f64, high: f64) -> Vec<[[f64; 3]; 2]> {
    let part = |side: f64, low: f64, high: f64| {
        let (a, b) = (15.0 - side / 2.0, 15.0 + side / 2.0);
        [[a, a, low], [b, b, high]]
    };
    vec![
        HOLLOW,
        part(narrow, -1.0, 6.0),
        part(side, -1.0, z),
        part(side, z + high, 6.0),
    ]
}

/// The bounds over the way decide, not a place beside its narrowest: with 4 mm asked and 3.996 mm
/// enough, a hole of 3.9964 mm that is 3.9955 mm wide for 0.1 mm is not wide enough. A plain hole
/// close to that width is told apart on both sides of it.
#[test]
fn the_bounds_decide_and_not_a_place_near_the_narrowest() {
    for (side, narrow, verdict) in [
        (3.9964, 3.9955, Verdict::TooNarrow),
        (3.9955, 3.9955, Verdict::TooNarrow),
        (3.994, 3.994, Verdict::TooNarrow),
        (3.9965, 3.9965, Verdict::WideEnough),
        (3.998, 3.998, Verdict::WideEnough),
    ] {
        let found = of_blocks(CUBE, &holed(side, narrow, 0.1, 0.1), 4.0);
        let [one] = found.as_slice() else {
            panic!("{found:?}")
        };
        opens(one, narrow, verdict);
    }
    // just at what is enough the bounds can't part: that is said, and the bounds hold the width
    let found = of_blocks(CUBE, &holed(3.996, 3.996, 0.1, 0.1), 4.0);
    assert_eq!(found.len(), 1);
    opens(&found[0], 3.996, Verdict::Unknown);
}

/// A ball as wide as asked that fits into a place and can't leave it is never passed over, wherever
/// the cubes of the search lie: a passage 4.3 mm wide between two walls 0.02 mm thick, each with a
/// hole of 3.9 mm in it.
#[test]
fn a_ball_held_between_thin_walls_is_listed() {
    for i in 0..12 {
        let at = 11.0 + 0.137 * f64::from(i);
        let part = |side: f64, low: f64, high: f64| {
            let (a, b) = (15.03 - side / 2.0, 15.03 + side / 2.0);
            [[a, a, low], [b, b, high]]
        };
        let cuts = [
            part(3.9, -1.0, 31.0),
            part(4.3, -1.0, at),
            part(4.3, at + 0.02, at + 4.7),
            part(4.3, at + 4.72, 31.0),
        ];
        let found = of_blocks(CUBE, &cuts, 4.0);
        let [one] = found.as_slice() else {
            panic!("{at}: {found:?}")
        };
        let place = opens(one, 3.9, Verdict::TooNarrow);
        assert!(place.z > at - 0.1 && place.z < at + 4.8, "{place:?}");
    }
}

/// [`Blocks`] that leaves out what it knows of some points: nothing for 2, the side for 1.
struct Unsure(Blocks, fn(&Point3) -> u8);

impl Room for Unsure {
    fn at(&mut self, points: &[Point3]) -> Result<Vec<Known>> {
        let known = self.0.at(points)?;
        let less = |(k, p): (Known, &Point3)| match (k, (self.1)(p)) {
            (_, 2) => Known::Nothing,
            (Known::Room(r), 1) => Known::Apart(r.abs()),
            _ => k,
        };
        Ok(known.into_iter().zip(points).map(less).collect())
    }

    fn closed_round(&mut self, _: Point3) -> Result<Option<usize>> {
        Ok(None)
    }
}

/// A hollow whose points have no side is not passed over in silence: the search is then not complete.
/// Where the points beside tell it, it is found as ever.
#[test]
fn points_without_a_side_hide_no_hollow() {
    fn inside(p: &Point3) -> bool {
        p.to_array().iter().all(|x| (5.0..=25.0).contains(x))
    }
    let mut left = vec![[[0.0; 3], CUBE]];
    for cut in holed(2.0, 2.0, 1.0, 1.0) {
        left = left.into_iter().flat_map(|b| without(b, cut)).collect();
    }
    let found = |told: fn(&Point3) -> u8| {
        let mut room = Unsure(Blocks(left.clone()), told);
        let high = Point3::from_array(CUBE);
        search(&mut room, Point3::ZERO, high, 2.0, 3_000_000).unwrap()
    };
    assert!(!found(|p| u8::from(inside(p))).complete);
    assert!(!found(|p| 2 * u8::from(inside(p))).complete);
    // (every second point, without any order, and all between 20 and 25 mm up)
    let half = found(|p| {
        let mixed = |all: u64, x: f64| (all ^ x.to_bits()).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mixed = p.to_array().into_iter().fold(0, mixed);
        u8::from(mixed >> 63 == 0 || (20.0..25.0).contains(&p.z))
    });
    assert!(half.complete);
    let [one] = half.list.as_slice() else {
        panic!("{:?}", half.list)
    };
    // (where no side is told at all the bound below stays wide: the others hold the hole's width)
    assert_eq!(one.verdict, Verdict::TooNarrow, "{one:?}");
    let opening = one.opening.unwrap();
    assert!((opening.width - 2.0).abs() < 4e-3, "{one:?}");
    assert!(
        opening.at_least <= 2.0 + 4e-5 && one.at_most.unwrap() >= 2.0 - 1e-9,
        "{one:?}"
    );
}

fn block(k: &mut Kernel, at: [f64; 3], size: [f64; 3]) -> Brep {
    create_box(k, Point3::from_array(at), size[0], size[1], size[2]).unwrap()
}

/// A rod down along Z from `base`.
fn rod(k: &mut Kernel, base: [f64; 3], radius: f64, height: f64) -> Brep {
    create_cylinder(k, Point3::from_array(base), radius, height).unwrap()
}

fn cut(k: &mut Kernel, mut b: Brep, cuts: Vec<Brep>) -> Brep {
    for cut in cuts {
        b = boolean_difference(k, b, cut).unwrap();
    }
    b
}

/// The 30 mm cube with the 20 mm hollow, without `cuts`.
fn hollow_cube(k: &mut Kernel, mut cuts: Vec<Brep>) -> Brep {
    let b = block(k, [0.0; 3], CUBE);
    cuts.insert(0, block(k, [5.0; 3], [20.0; 3]));
    cut(k, b, cuts)
}

fn asked(k: &mut Kernel, b: &mut Brep, width: f64) -> Vec<Cavity> {
    let Cavities { list, complete, .. } = cavities(k, b, width).unwrap();
    assert!(complete);
    list
}

/// Issue #45016's cube: closed, with a Ø2 hole, with a Ø6 one, and with a Ø6 mouth 2 mm deep over
/// the Ø2 hole.
#[test]
fn the_cube_of_the_issue() {
    let hole = [15.0, 15.0, -1.0];
    let mut k = Kernel::default();
    let mut b = hollow_cube(&mut k, Vec::new());
    let found = asked(&mut k, &mut b, 4.0);
    let [one] = found.as_slice() else {
        panic!("{found:?}")
    };
    assert_eq!(
        (one.verdict, one.opening, one.faces.len()),
        (Verdict::Sealed, None, 6)
    );
    assert!((one.ball.unwrap().1 - 20.0).abs() < 1e-3);
    for (radius, verdict) in [(1.0, Verdict::TooNarrow), (3.0, Verdict::WideEnough)] {
        let cuts = vec![rod(&mut k, hole, radius, 7.0)];
        let mut b = hollow_cube(&mut k, cuts);
        let found = asked(&mut k, &mut b, 4.0);
        let [one] = found.as_slice() else {
            panic!("{found:?}")
        };
        let at = opens(one, 2.0 * radius, verdict);
        assert!(
            (at.x - 15.0).abs() < 0.05 && (at.y - 15.0).abs() < 0.05 && at.z < 6.0,
            "{at:?}"
        );
    }
    let cuts = vec![rod(&mut k, hole, 1.0, 7.0), rod(&mut k, hole, 3.0, 3.0)];
    let mut b = hollow_cube(&mut k, cuts);
    let found = asked(&mut k, &mut b, 4.0);
    let [one] = found.as_slice() else {
        panic!("{found:?}")
    };
    let at = opens(one, 2.0, Verdict::TooNarrow);
    assert!(at.z > 2.0 && at.z < 5.0, "in the throat: {at:?}");
}

/// Two chambers, a hole in the first: the second stays closed, until a Ø3 link opens it to the first.
#[test]
fn two_chambers() {
    for closed in [true, false] {
        let mut k = Kernel::default();
        let mut cuts = vec![
            block(&mut k, [2.5; 3], [10.0; 3]),
            block(&mut k, [17.5, 2.5, 2.5], [10.0; 3]),
            rod(&mut k, [7.5, 7.5, -1.0], 3.0, 5.0),
        ];
        if !closed {
            let link = Axis2Placement::new(Point3::new(12.0, 7.5, 7.5), Vec3::Y, Vec3::Z);
            cuts.push(create_cylinder_on(&mut k, &link, 1.5, 6.0).unwrap());
        }
        let b = block(&mut k, [0.0; 3], [30.0, 15.0, 15.0]);
        let mut b = cut(&mut k, b, cuts);
        let found = asked(&mut k, &mut b, 4.0);
        assert_eq!(found.len(), 2, "{found:?}");
        let on = |right: bool| {
            found
                .iter()
                .find(|c| (c.ball.unwrap().0.x > 15.0) == right)
                .unwrap()
        };
        opens(on(false), 6.0, Verdict::WideEnough);
        if closed {
            assert_eq!(
                (on(true).verdict, on(true).opening),
                (Verdict::Sealed, None)
            );
        } else {
            let at = opens(on(true), 3.0, Verdict::TooNarrow);
            assert!(
                (at.x - 15.0).abs() < 4.0 && (at.z - 7.5).abs() < 0.05,
                "{at:?}"
            );
        }
    }
}

/// Round hollows: a ball R10 with a Ø8 hole, and a ring, tube Ø10, with a Ø3 hole.
#[test]
fn round_hollows() {
    let mut k = Kernel::default();
    let cuts = vec![
        create_sphere(&mut k, Point3::ZERO, 10.0).unwrap(),
        rod(&mut k, [0.0, 0.0, -20.0], 4.0, 15.0),
    ];
    let ball = create_sphere(&mut k, Point3::ZERO, 14.0).unwrap();
    let ball = cut(&mut k, ball, cuts);
    let cuts = vec![
        create_torus(&mut k, Point3::ZERO, 15.0, 5.0).unwrap(),
        rod(&mut k, [15.0, 0.0, -20.0], 1.5, 18.0),
    ];
    let ring = rod(&mut k, [0.0, 0.0, -8.0], 25.0, 16.0);
    let ring = cut(&mut k, ring, cuts);
    for (mut b, wide, width) in [(ball, 20.0, 8.0), (ring, 10.0, 3.0)] {
        let found = asked(&mut k, &mut b, 9.0);
        let [one] = found.as_slice() else {
            panic!("{found:?}")
        };
        assert!((one.ball.unwrap().1 - wide).abs() < 1e-2, "{one:?}");
        opens(one, width, Verdict::TooNarrow);
    }
}

#[test]
fn a_width_that_is_none_is_refused() {
    let mut k = Kernel::default();
    let mut b = block(&mut k, [0.0; 3], CUBE);
    for width in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(cavities(&mut k, &mut b, width).is_err(), "{width}");
    }
    // (no ball that wide has room anywhere)
    assert_eq!(asked(&mut k, &mut b, 1e300), Vec::new());
}
